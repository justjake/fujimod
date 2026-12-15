//! Run an X-Processor 5 camera to REC from the firmware's located REC state.
//!
//! The firmware enters REC before it draws the shooting screen, and live view
//! keeps redrawing it, so a frame sequence never settles. The camera is at REC
//! once the located UI mode and system mode hold their REC values with no
//! pending mode change and no open menu, the stock code is intact, and a drawn
//! screen (more than one color) has been scanned out while that has held for
//! the firmware's settle time. The host reads these words and frames; it
//! writes and substitutes nothing.
use crate::RecReport;
use crate::rec_observation::{at_rec, drawn, read};
use fujimod_catalog::rec_readiness::RecReadiness;
use fujimod_emulator_session::Session;

/// Guest time between two observations.
const OBSERVE_EVERY_MILLISECONDS: u64 = 10;

/// Passive REC checks shared by automatic REC boots and fixed-budget runs.
#[derive(Default)]
pub(crate) struct Observer {
    held_since: Option<u64>,
    drawn_output: Option<usize>,
}

impl Observer {
    pub(crate) fn check(
        &mut self,
        session: &Session,
        readiness: &RecReadiness,
    ) -> Result<(), String> {
        if !session.powered_off() && at_rec(&session.board, readiness)? {
            self.held_since.get_or_insert_with(|| session.board.now());
        } else {
            self.held_since = None;
            self.drawn_output = None;
        }
        Ok(())
    }

    pub(crate) fn note_shooting_screen(&self, session: &Session) -> bool {
        let shooting = self.drawn_output.is_some();
        if shooting {
            session.board.note_shooting_screen();
        }
        shooting
    }

    pub(crate) fn frame(&mut self, output: usize, rgba: &[u8]) {
        if self.held_since.is_some() && drawn(rgba) {
            self.drawn_output = Some(self.drawn_output.map_or(output, |prior| prior.min(output)));
        }
    }

    fn settled_output(&self, now: u64, settle: u64) -> Option<usize> {
        self.drawn_output.filter(|_| {
            self.held_since
                .is_some_and(|since| now.saturating_sub(since) >= settle)
        })
    }
}

fn report(
    session: &Session,
    readiness: &RecReadiness,
    status: &str,
    scanout: Option<usize>,
) -> Result<RecReport, String> {
    let pending_mode = read(&session.board, readiness.pending_mode)?;
    let menu_active = read(&session.board, readiness.menu_active)?;
    Ok(RecReport {
        status: status.into(),
        powered_off: session.powered_off(),
        instructions: session.board.instruction_counts().iter().sum(),
        virtual_ticks: session.board.now(),
        ui_mode: read(&session.board, readiness.ui_mode)?,
        system_mode: read(&session.board, readiness.system_mode)?,
        menu_active,
        menu_node: 0,
        pending_mode,
        pending: pending_mode != 0 || menu_active != 0,
        setup_presses: 0,
        translation_cache_size_bytes: session.board.translation_cache_size_bytes(),
        scanout_instance: scanout,
        failure: None,
        discovery_callee_stubs: session.board.discovery_callee_stubs(),
    })
}

/// Inspect the current REC words, code identity and latest published image.
/// This is a single observation. Only a running boot can measure settling.
pub fn status(session: &Session, readiness: &RecReadiness) -> Result<RecReport, String> {
    let mut observer = Observer::default();
    observer.check(session, readiness)?;
    for frame in session.board.display_frames() {
        observer.frame(frame.output, &frame.rgba);
    }
    let state = if session.powered_off() {
        "powered-off"
    } else if observer.note_shooting_screen(session) {
        "rec"
    } else {
        "running"
    };
    report(session, readiness, state, observer.drawn_output)
}

/// Run the session until the firmware's REC state holds with a drawn screen,
/// or the instruction budget is spent.
pub fn to_rec(
    session: &mut Session,
    readiness: &RecReadiness,
    quantum: usize,
    ticks_per_second: u64,
    instruction_limit: u64,
) -> Result<RecReport, String> {
    let limits =
        crate::host::Limits::new(session, Some(instruction_limit), None, ticks_per_second)?;
    let window = ticks_per_second * OBSERVE_EVERY_MILLISECONDS / 1000;
    let settle = ticks_per_second.saturating_mul(readiness.settle_milliseconds) / 1000;
    let mut observer = Observer::default();
    loop {
        let now = session.board.now();
        observer.check(session, readiness)?;
        observer.note_shooting_screen(session);
        if let Some(output) = observer.settled_output(now, settle) {
            return report(session, readiness, "rec", Some(output));
        }
        if limits.reached(session) {
            return report(session, readiness, "instruction-limit", None);
        }
        // Discard any pre-REC image before accepting the first drawn frame.
        // Keep the latest image for passive status, screenshots and checkpoints.
        if observer.drawn_output.is_none() {
            session.board.take_frames();
        }
        let advanced = limits.step(session, quantum, None, Some(now.saturating_add(window)))?;
        for frame in session.board.display_frames() {
            observer.frame(frame.output, &frame.rgba);
        }
        if !advanced {
            let mut stopped = report(session, readiness, "quiescent", None)?;
            stopped.failure =
                Some("the board is quiescent without an input or device deadline".into());
            return Ok(stopped);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_frame_is_drawn_when_it_holds_more_than_one_color() {
        assert!(!super::drawn(&[0, 0, 0, 255, 0, 0, 0, 255]));
        assert!(super::drawn(&[0, 0, 0, 255, 9, 0, 0, 255]));
        assert!(!super::drawn(&[]));
    }
}
