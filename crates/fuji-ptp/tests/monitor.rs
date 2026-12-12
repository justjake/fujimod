use fujimod_fuji_ptp::monitor::*;
use fujimod_ptp::*;
use futures_lite::future::block_on;
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
fn info(mode: u16) -> Vec<u8> {
    let mut b = vec![];
    b.extend(100u16.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend(0u16.to_le_bytes());
    b.push(0);
    b.extend(mode.to_le_bytes());
    for codes in [
        &[GET_DEVICE_PROP_DESC, GET_DEVICE_PROP_VALUE][..],
        &[],
        &[0x5001],
        &[],
        &[],
    ] {
        b.extend((codes.len() as u32).to_le_bytes());
        for c in codes {
            b.extend(c.to_le_bytes());
        }
    }
    b.extend([0; 4]);
    b
}
fn desc(current: u16, writable: u8) -> Vec<u8> {
    let mut b = vec![];
    b.extend(0x5001u16.to_le_bytes());
    b.extend(4u16.to_le_bytes());
    b.push(writable);
    b.extend(0u16.to_le_bytes());
    b.extend(current.to_le_bytes());
    b.push(0);
    b
}
struct Step {
    op: u16,
    data: Vec<u8>,
    response: u16,
}
fn step(op: u16, data: Vec<u8>) -> Step {
    Step {
        op,
        data,
        response: RESPONSE_OK,
    }
}
fn round(v: u16, mode: u16, w: u8) -> Vec<Step> {
    vec![
        step(GET_DEVICE_INFO, info(mode)),
        step(GET_DEVICE_PROP_DESC, desc(v, w)),
        step(GET_DEVICE_PROP_VALUE, v.to_le_bytes().to_vec()),
        step(GET_DEVICE_PROP_DESC, desc(v + 1, w)),
        step(GET_DEVICE_INFO, info(mode)),
    ]
}
struct Host {
    steps: VecDeque<Step>,
    cancel: Option<Arc<AtomicBool>>,
}
impl TransactionHandler for Host {
    async fn transact(
        &mut self,
        c: Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> Result<Vec<Container<Vec<u8>>>> {
        assert!(data.is_none());
        let t = self.steps.pop_front().expect("extra operation");
        assert_eq!(c.code, t.op);
        if let Some(flag) = &self.cancel {
            flag.store(true, Ordering::SeqCst);
        }
        let mut out = vec![];
        if t.response == RESPONSE_OK {
            out.push(Container {
                kind: ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload: t.data,
            });
        }
        out.push(Container {
            kind: ContainerKind::Response,
            code: t.response,
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(out)
    }
}
fn session(steps: Vec<Step>) -> Session<ManagedTransport<Host>> {
    Session::attached(
        ManagedTransport::new(Host {
            steps: steps.into(),
            cancel: None,
        }),
        1,
    )
}
#[test]
fn baseline_delta_context_and_schema_rebase_are_private() {
    block_on(async {
        let steps = [
            round(12345, 0, 0),
            round(12346, 0, 0),
            round(1, 1, 0),
            round(2, 1, 1),
        ]
        .concat_steps();
        let mut s = session(steps);
        let mut m = Monitor::new(&[0x5001]).unwrap();
        assert_eq!(m.poll(&mut s, || false).await.unwrap().kind, Kind::Baseline);
        let p = m.poll(&mut s, || false).await.unwrap();
        assert_eq!(p.kind, Kind::Changes);
        assert_eq!(p.deltas.len(), 1);
        assert_eq!(p.deltas[0].after, State::Value(Value::U16(12346)));
        assert!(!format!("{p:?} {m:?}").contains("12346"));
        assert_eq!(
            m.poll(&mut s, || false).await.unwrap().kind,
            Kind::RebasedContext
        );
        assert_eq!(
            m.poll(&mut s, || false).await.unwrap().kind,
            Kind::RebasedDescriptors
        );
    });
}
trait Steps {
    fn concat_steps(self) -> Vec<Step>;
}
impl<const N: usize> Steps for [Vec<Step>; N] {
    fn concat_steps(self) -> Vec<Step> {
        self.into_iter().flatten().collect()
    }
}
#[test]
fn failed_drift_and_cancellation_preserve_baseline() {
    block_on(async {
        let mut bad = round(2, 0, 0);
        bad[3] = step(GET_DEVICE_PROP_DESC, desc(2, 1));
        let mut s = session([round(1, 0, 0), bad, round(3, 0, 0)].concat_steps());
        let mut m = Monitor::new(&[0x5001]).unwrap();
        m.poll(&mut s, || false).await.unwrap();
        assert_eq!(
            m.poll(&mut s, || true).await.unwrap_err(),
            PollError::Canceled
        );
        assert_eq!(
            m.poll(&mut s, || false).await.unwrap_err(),
            PollError::DescriptorDrift
        ); // failed round leaves final info unconsumed
        s.into_inner();
        let mut s = session(round(3, 0, 0));
        let p = m.poll(&mut s, || false).await.unwrap();
        assert_eq!(p.deltas[0].before, State::Value(Value::U16(1)));
    });
}
#[test]
fn unsupported_opaque_and_refused_are_explicit() {
    block_on(async {
        let opaque = vec![1, 0x50, 0xff, 0xff];
        let mut s = session(vec![
            step(GET_DEVICE_INFO, info(0)),
            step(GET_DEVICE_PROP_DESC, opaque),
            step(GET_DEVICE_INFO, info(0)),
        ]);
        let mut m = Monitor::new(&[0x5001, 0x5002]).unwrap();
        let p = m.poll(&mut s, || false).await.unwrap();
        assert_eq!(p.states[&0x5001], State::Opaque);
        assert_eq!(p.states[&0x5002], State::Unsupported);
        let mut extended = desc(1, 0);
        extended.push(0x99);
        let mut s = session(vec![
            step(GET_DEVICE_INFO, info(0)),
            step(GET_DEVICE_PROP_DESC, extended),
            step(GET_DEVICE_INFO, info(0)),
        ]);
        assert_eq!(
            m.poll(&mut s, || false).await.unwrap().states[&0x5001],
            State::Opaque
        );
        let mut s = session(vec![
            step(GET_DEVICE_INFO, info(0)),
            Step {
                op: GET_DEVICE_PROP_DESC,
                data: vec![],
                response: DEVICE_PROP_NOT_SUPPORTED,
            },
            step(GET_DEVICE_INFO, info(0)),
        ]);
        assert_eq!(
            m.poll(&mut s, || false).await.unwrap().states[&0x5001],
            State::Refused(DEVICE_PROP_NOT_SUPPORTED)
        );
    });
}
#[test]
fn selection_bounds_and_midflight_cancel() {
    assert!(Monitor::new(&[]).is_err());
    assert!(Monitor::new(&[1, 1]).is_err());
    assert!(Monitor::new(&[0]).is_err());
    assert!(Monitor::new(&(1..=65).collect::<Vec<_>>()).is_err());
    block_on(async {
        let flag = Arc::new(AtomicBool::new(false));
        let mut s = Session::attached(
            ManagedTransport::new(Host {
                steps: vec![step(GET_DEVICE_INFO, info(0))].into(),
                cancel: Some(flag.clone()),
            }),
            1,
        );
        let mut m = Monitor::new(&[0x5001]).unwrap();
        assert_eq!(
            m.poll(&mut s, || flag.load(Ordering::SeqCst))
                .await
                .unwrap_err(),
            PollError::Canceled
        );
        let mut s = session(round(1, 0, 0));
        assert_eq!(m.poll(&mut s, || false).await.unwrap().kind, Kind::Baseline);
    });
}

#[test]
fn malformed_values_and_context_drift_do_not_commit() {
    block_on(async {
        let mut m = Monitor::new(&[0x5001]).unwrap();
        let mut s = session(round(7, 0, 0));
        m.poll(&mut s, || false).await.unwrap();
        let mut steps = round(8, 0, 0);
        steps[2].data = vec![0];
        let mut s = session(steps);
        assert_eq!(
            m.poll(&mut s, || false).await.unwrap_err(),
            PollError::InvalidReply
        );
        let mut steps = round(9, 0, 0);
        steps[4].data = info(1);
        let mut s = session(steps);
        assert_eq!(
            m.poll(&mut s, || false).await.unwrap_err(),
            PollError::ContextDrift
        );
        let mut s = session(round(10, 0, 0));
        let p = m.poll(&mut s, || false).await.unwrap();
        assert_eq!(p.deltas[0].before, State::Value(Value::U16(7)));
    });
}
#[test]
fn value_refusal_is_a_completed_status_observation() {
    block_on(async {
        let mut m = Monitor::new(&[0x5001]).unwrap();
        let mut s = session(round(7, 0, 0));
        m.poll(&mut s, || false).await.unwrap();
        let mut steps = round(8, 0, 0);
        steps[2].response = DEVICE_PROP_NOT_SUPPORTED;
        let mut s = session(steps);
        let p = m.poll(&mut s, || false).await.unwrap();
        assert_eq!(p.kind, Kind::Changes);
        assert_eq!(p.deltas[0].after, State::Refused(DEVICE_PROP_NOT_SUPPORTED));
    });
}

#[test]
fn transient_responses_never_advance_baseline() {
    block_on(async {
        let mut m = Monitor::new(&[0x5001]).unwrap();
        let mut s = session(round(7, 0, 0));
        m.poll(&mut s, || false).await.unwrap();
        for index in [1, 2] {
            for code in [0x2019, 0x2003, 0x2004] {
                let mut steps = round(8, 0, 0);
                steps[index].response = code;
                let mut s = session(steps);
                assert_eq!(
                    m.poll(&mut s, || false).await.unwrap_err(),
                    PollError::Communication
                );
            }
        }
        let mut s = session(round(9, 0, 0));
        assert_eq!(
            m.poll(&mut s, || false).await.unwrap().deltas[0].before,
            State::Value(Value::U16(7))
        );
    });
}
