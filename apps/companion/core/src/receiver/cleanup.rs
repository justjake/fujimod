use super::{Body, Result, Session, Shell, live_protocol};
use prost::Message;
use std::{
    io::{Read, Write},
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

const READY: u32 = 0x40000000;

fn reply(stream: &mut impl Read, session: &Session, record: u32) -> Result<Body> {
    let wire = live_protocol::read_frame(stream)?;
    session.verify(stream, record, &wire)?;
    live_protocol::Frame::decode(wire)?
        .body
        .ok_or("Missing cleanup result".into())
}

pub(super) fn review(
    stream: &mut (impl Read + Write),
    session: &Session,
    run: &str,
    camera: String,
    shell: &Shell<'_>,
) {
    let state = &shell.core.cleanup;
    if !matches!(reply(stream, session, READY), Ok(Body::CleanupReady(true))) {
        return;
    }
    let Some((answer, requests)) = state.open(run, camera) else {
        return;
    };
    shell.refresh();
    let start = Instant::now();
    let mut approved = false;
    while !shell.stopped() && start.elapsed() < Duration::from_secs(45) {
        match answer.recv_timeout(Duration::from_millis(200)) {
            Ok(choice) => {
                approved = choice;
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }
    state.respond(run, false);
    shell.refresh();
    let mut record = READY + 1;
    if approved {
        let mut deleted = 0;
        let mut uncertain = false;
        for request in &requests {
            if shell.stopped() {
                break;
            }
            let body = Body::EraseOriginal(request.to_vec().into());
            let result = session
                .send_control(stream, record, Some(body))
                .and_then(|_| reply(stream, session, record + 1));
            match result {
                Ok(Body::Erased(true)) => deleted += 1,
                Ok(Body::Erased(false)) => {}
                _ => {
                    uncertain = true;
                    break;
                }
            }
            record += 2;
        }
        let total = requests.len();
        state.report(Some(if uncertain {
            format!("Connection lost. The camera confirmed {deleted} of {total} deletions. Check the remaining photos on the camera.")
        } else if deleted == total {
            format!("Deleted {deleted} of {total} from the camera.")
        } else {
            format!("The camera confirmed {deleted} of {total} deletions. Check the remaining originals on the camera.")
        }));
        shell.refresh();
        if uncertain {
            return;
        }
    }
    let _ = session.send_control(stream, record, None);
}
