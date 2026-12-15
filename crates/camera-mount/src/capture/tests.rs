use super::*;
use fujimod_usb::{
    ff80::framing::RequestKind,
    testing::{Peer, peer_session},
};
use futures_lite::future::block_on;
use std::sync::{Arc, Mutex};

const SAVE: u32 = 0x1000;
const TOKENS: u32 = 0x2000;

/// Answers ff80 memory reads. The save state reads `busy_reads` more times
/// as nonzero, then zero; addresses outside the mapped words refuse.
struct State {
    busy_reads: usize,
    reads: usize,
    reply: Vec<u8>,
}
struct Device(Arc<Mutex<State>>);
fn word(raw: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(raw[at..at + 4].try_into().unwrap())
}
impl Peer for Device {
    fn control(&mut self, kind: RequestKind, _: [u8; 12]) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        s.reply = match kind {
            RequestKind::Open => vec![0x34, 0x12, 0, 0, 0, 0, 1, 0],
            RequestKind::Close => vec![0, 0],
            _ => s.reply.clone(),
        };
        Ok(())
    }
    fn write(&mut self, raw: &[u8]) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        assert_eq!((word(raw, 0), word(raw, 16)), (0x200001, 2), "reads only");
        let (at, n) = (word(raw, 28), word(raw, 32));
        let mut reply = raw[..36].to_vec();
        match at {
            SAVE => {
                s.reads += 1;
                let busy = s.busy_reads > 0;
                s.busy_reads = s.busy_reads.saturating_sub(1);
                reply.extend(vec![u8::from(busy); n as usize]);
            }
            TOKENS => reply.extend(vec![0; n as usize]),
            _ => reply[4..12].copy_from_slice(&[1, 0, 0, 0, 0xff, 0xff, 0, 0]),
        }
        s.reply = reply;
        Ok(())
    }
    fn read(&mut self, maximum: usize) -> Result<Vec<u8>> {
        let s = self.0.lock().unwrap();
        assert!(s.reply.len() <= maximum);
        Ok(s.reply.clone())
    }
}
fn ranges() -> Vec<BusyRange> {
    vec![
        BusyRange {
            name: "save".into(),
            address: SAVE,
            size: 2,
        },
        BusyRange {
            name: "tokens".into(),
            address: TOKENS,
            size: 64,
        },
    ]
}
const FAST: Wait = Wait {
    limit: Duration::from_millis(200),
    interval: Duration::from_millis(1),
};
fn limits() -> DebugMemoryLimits {
    DebugMemoryLimits {
        read: NonZeroU32::new(256).unwrap(),
        write: NonZeroU32::new(256).unwrap(),
    }
}
fn run(busy_reads: usize, ranges: &[BusyRange], wait: Wait) -> (Result<()>, usize) {
    let state = Arc::new(Mutex::new(State {
        busy_reads,
        reads: 0,
        reply: vec![],
    }));
    let result = block_on(async {
        let mut session = peer_session(Device(state.clone()), 1 << 20, None)
            .await
            .unwrap();
        let result = wait_for_idle(&mut session, limits(), ranges, wait).await;
        session.close().await.unwrap();
        result
    });
    let reads = state.lock().unwrap().reads;
    (result, reads)
}

#[test]
fn a_capture_that_finishes_within_the_wait_proceeds() {
    let (result, reads) = run(3, &ranges(), FAST);
    result.unwrap();
    assert_eq!(reads, 4);
}

#[test]
fn a_capture_still_saving_after_the_wait_refuses() {
    let (result, reads) = run(usize::MAX, &ranges(), FAST);
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("still capturing, saving or changing mode"),
        "{error}"
    );
    assert!(error.contains("(save)"), "{error}");
    assert!(reads > 1);
}

#[test]
fn an_unreadable_capture_state_refuses_without_waiting() {
    let mut unreadable = ranges();
    unreadable[1].address = 0x3000;
    let (result, reads) = run(0, &unreadable, Wait::CAPTURE);
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("Cannot read the camera's capture state (tokens)"),
        "{error}"
    );
    assert_eq!(reads, 1);
}

#[test]
fn a_body_without_capture_state_reads_nothing() {
    let (result, reads) = run(usize::MAX, &[], FAST);
    result.unwrap();
    assert_eq!(reads, 0);
}
