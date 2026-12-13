//! The same public reconnect workflow runs over the portable handoff fixture
//! and the native adapter. Each fixture controls its own transport faults.
use fujimod::camera::bluetooth::{
    Error, FujiBle, Options,
    workflow::{
        BlePlatform, ConnectRequest, Phase, SavedCamera, WorkflowLimits, connect_registered,
    },
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attempt {
    Denied,
    Busy,
    Cancel,
    Timeout,
    Lost,
    Fresh,
}

pub const FAULTS: [Attempt; 5] = [
    Attempt::Denied,
    Attempt::Busy,
    Attempt::Cancel,
    Attempt::Timeout,
    Attempt::Lost,
];

pub async fn reconnect<P: BlePlatform>(adapter: &mut P, attempt: Attempt) {
    let saved = SavedCamera::Basic {
        local_name: b"TEST-CAMERA".to_vec(),
        token: [1, 2, 3, 4],
    };
    let request = ConnectRequest::Reconnect(saved.clone());
    let future = connect_registered(
        adapter,
        &request,
        "PC",
        Options::default(),
        WorkflowLimits {
            observations: 2,
            connection_attempts: 2,
            scan_timeout: Duration::from_secs(2),
            connect_timeout: Duration::from_secs(2),
        },
    );
    if attempt == Attempt::Cancel {
        // Fixtures stall at the first registration write.
        assert!(futures_lite::future::poll_once(future).await.is_none());
        return;
    }
    let result = future.await;
    let (phase, cause) = match attempt {
        Attempt::Denied => (Phase::Connect, Error::PermissionDenied),
        Attempt::Busy => (Phase::Connect, Error::Busy),
        Attempt::Lost => (Phase::Register, Error::Disconnected),
        Attempt::Timeout => (Phase::Register, Error::Timeout(FujiBle::BASIC_TOKEN)),
        Attempt::Fresh => {
            let (camera, identity) = result.unwrap().into_parts();
            assert_eq!(identity, saved);
            adapter.disconnect(&camera.into_transport()).await.unwrap();
            return;
        }
        Attempt::Cancel => unreachable!(),
    };
    let error = result.unwrap_err();
    assert_eq!(error.phase, phase);
    assert_eq!(error.cause, Some(cause));
    assert_eq!(error.cleanup_error, None);
}
