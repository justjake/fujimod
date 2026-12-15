use super::*;
use fujimod_fuji_wireless::{Error, Result};
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
struct Output {
    bytes: Vec<u8>,
    published: bool,
    dropped: bool,
    fail_write: bool,
}
struct Sink(Rc<RefCell<Output>>);
impl Drop for Sink {
    fn drop(&mut self) {
        self.0.borrow_mut().dropped = true;
    }
}
impl ResizedSink for Sink {
    type Output = u32;
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let mut out = self.0.borrow_mut();
        if out.fail_write {
            return Err(Error::Protocol("sink write failed".into()));
        }
        out.bytes.extend_from_slice(bytes);
        Ok(())
    }
    fn finish(self, bytes: u32) -> Result<u32> {
        self.0.borrow_mut().published = true;
        Ok(bytes)
    }
}
fn options(part_bytes: u32) -> ResizedOptions {
    ResizedOptions {
        rate: 2,
        max_bytes: 1000,
        part_bytes,
    }
}
fn cleanup() -> [Step; 2] {
    [
        set(COMPRESS_SMALL, vec![2, 0]),
        set(fujimod_fuji_wireless::CORRECT_FILE_SIZE, vec![0, 0]),
    ]
}
fn part(offset: u32, request: u32, bytes: Vec<u8>) -> Step {
    Step {
        code: fujimod_ptp::GET_PARTIAL_OBJECT,
        params: vec![0x10000009, offset, request],
        write: None,
        reply: bytes,
    }
}
#[test]
fn streamed_parser_accepts_every_chunk_boundary_and_never_delivers_padding() {
    block_on(async {
        let jpeg = jpeg();
        for size in 1..=jpeg.len() + 3 {
            let mut padded = jpeg.clone();
            padded.extend([9, 8, 7]);
            let mut steps = resize_steps();
            for offset in (0..jpeg.len()).step_by(size) {
                steps.push(part(
                    offset as u32,
                    size as u32,
                    padded[offset..(offset + size).min(padded.len())].to_vec(),
                ));
            }
            steps.extend(cleanup());
            let mut session = Session::attached(Script::new(steps), 1);
            let state = Rc::new(RefCell::new(Output::default()));
            let mut progress = Vec::new();
            let actual = download_resized_to(
                &mut session,
                0x10000009,
                options(size as u32),
                |info| {
                    assert_eq!(info.size, 1_000_000);
                    Ok(Sink(state.clone()))
                },
                |p| {
                    progress.push(p.bytes);
                    true
                },
            )
            .await
            .unwrap();
            assert_eq!(actual as usize, jpeg.len());
            assert_eq!(state.borrow().bytes, jpeg);
            assert!(state.borrow().published);
            assert!(progress.windows(2).all(|p| p[0] <= p[1]));
            assert_eq!(progress.last().copied(), Some(actual));
            session.into_inner().done();
        }
    });
}
#[test]
fn cancel_before_setup_before_partial_and_after_eoi_never_publishes() {
    block_on(async {
        for cancel_at in [1, 2, 3] {
            let mut steps = if cancel_at == 1 {
                vec![]
            } else {
                resize_steps()
            };
            if cancel_at == 3 {
                steps.push(part(0, 100, jpeg()));
            }
            if cancel_at != 1 {
                steps.extend(cleanup());
            }
            let mut session = Session::attached(Script::new(steps), 1);
            let state = Rc::new(RefCell::new(Output::default()));
            let mut calls = 0;
            let result = download_resized_to(
                &mut session,
                0x10000009,
                options(100),
                |_| Ok(Sink(state.clone())),
                |_| {
                    calls += 1;
                    calls != cancel_at
                },
            )
            .await;
            assert!(matches!(result, Err(Error::Canceled)));
            assert!(!state.borrow().published);
            assert_eq!(state.borrow().dropped, cancel_at != 1);
            session.into_inner().done();
        }
    });
}
#[test]
fn sink_failures_and_output_limit_reset_properties_without_publish() {
    block_on(async {
        for scenario in 0..3 {
            let mut steps = resize_steps();
            if scenario != 0 {
                steps.push(part(
                    0,
                    if scenario == 2 { 4 } else { 100 },
                    if scenario == 2 {
                        vec![255, 216, 255, 225]
                    } else {
                        jpeg()
                    },
                ));
            }
            steps.extend(cleanup());
            let mut session = Session::attached(Script::new(steps), 1);
            let state = Rc::new(RefCell::new(Output {
                fail_write: scenario == 1,
                ..Output::default()
            }));
            let mut limits = options(100);
            if scenario == 2 {
                limits.max_bytes = 4;
            }
            let result = download_resized_to(
                &mut session,
                0x10000009,
                limits,
                |_| {
                    if scenario == 0 {
                        Err(Error::Protocol("open failed".into()))
                    } else {
                        Ok(Sink(state.clone()))
                    }
                },
                |_| true,
            )
            .await;
            assert!(result.is_err());
            assert!(!state.borrow().published);
            session.into_inner().done();
        }
    });
}

struct CleanupFailure(Script);
impl Transport for CleanupFailure {
    async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
        if c.kind == ContainerKind::Command
            && c.code == SET_DEVICE_PROP_VALUE
            && self.0.steps.front().is_some_and(|s| {
                s.params == vec![COMPRESS_SMALL as u32] && s.write == Some(vec![2, 0])
            })
        {
            self.0.steps.pop_front();
            return Err(fujimod_ptp::Error::Protocol("cleanup failed".into()));
        }
        self.0.send(c).await
    }
    async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
        self.0.receive().await
    }
}
#[test]
fn failed_cleanup_does_not_publish_complete_jpeg() {
    block_on(async {
        let mut steps = resize_steps();
        steps.push(part(0, 100, jpeg()));
        steps.push(set(COMPRESS_SMALL, vec![2, 0]));
        let mut session = Session::attached(CleanupFailure(Script::new(steps)), 1);
        let state = Rc::new(RefCell::new(Output::default()));
        assert!(
            download_resized_to(
                &mut session,
                0x10000009,
                options(100),
                |_| Ok(Sink(state.clone())),
                |_| true
            )
            .await
            .is_err()
        );
        assert!(!state.borrow().published);
        assert!(state.borrow().dropped);
        session.into_inner().0.done();
    });
}
