//! The native session behind the emulator UI.
//!
//! A camera is served in a share [`Room`]: every controller, the desktop
//! window included, joins it over WebRTC, sends commands on a data channel
//! and receives the LCD as video. Guest execution stays on the host's session
//! thread; a [`Viewer`] applies the controllers' input to any [`Run`] between
//! guest slices.

pub mod launch;
pub mod log;
mod protocol;
mod server;
mod usb;

pub use server::{Endpoint, Room, Run, Viewer, serve};

use fujimod_emulator_boot::xp5::RunHost;

impl Run for RunHost {
    fn session(&self) -> &fujimod_emulator_session::Session {
        RunHost::session(self)
    }
    fn session_mut(&mut self) -> &mut fujimod_emulator_session::Session {
        RunHost::session_mut(self)
    }
    fn ticks_per_second(&self) -> u64 {
        RunHost::ticks_per_second(self)
    }
    fn step(&mut self) -> Result<(), String> {
        RunHost::step(self).map(drop)
    }
    fn settle(&mut self) -> Result<(), String> {
        RunHost::step(self).map(drop)
    }
    fn frames(
        &mut self,
    ) -> Result<Vec<fujimod_emulator_devices::graphics::scanout::Frame>, String> {
        Ok(self.take_frames())
    }
    fn finish(self) -> Result<serde_json::Value, String> {
        RunHost::finish(self, Ok(()))
    }
}

/// Shortest wall time between LCD reads, about 30 images a second.
const FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(33);

/// An opened camera of any processor, run live for its window.
pub struct Live {
    camera: fujimod_emulator_boot::Camera,
    selection: fujimod_catalog::reference::ResolvedSelection,
    read_at: std::time::Instant,
    /// The run's patch schedule, the guest tick its times count from and
    /// its next due tick.
    patches: fujimod_emulator_boot::patch::Schedule,
    patches_from: u64,
    next_patch: Option<u64>,
}

impl Live {
    pub fn new(
        camera: fujimod_emulator_boot::Camera,
        selection: fujimod_catalog::reference::ResolvedSelection,
    ) -> Self {
        let patches_from = camera.session.board.now();
        Self {
            camera,
            selection,
            read_at: std::time::Instant::now() - FRAME_INTERVAL,
            patches: fujimod_emulator_boot::patch::Schedule::default(),
            patches_from,
            next_patch: None,
        }
    }

    /// Apply `patches` while the window runs, their times counted from now.
    /// Patches due now apply at once, so one whose bytes differ refuses the
    /// window before it opens.
    pub fn with_patches(
        mut self,
        patches: fujimod_emulator_boot::patch::Schedule,
    ) -> Result<Self, String> {
        self.patches = patches;
        self.patches_from = self.camera.session.board.now();
        self.apply_due_patches()?;
        Ok(self)
    }

    fn apply_due_patches(&mut self) -> Result<(), String> {
        let board = &self.camera.session.board;
        self.next_patch = self.patches.advance(
            board,
            board.now(),
            self.patches_from,
            self.camera.ticks_per_second,
        )?;
        Ok(())
    }

    /// Run the guest `ticks` further, stopping at the next patch on the way.
    fn run_for(&mut self, ticks: u64) -> Result<(), String> {
        let session = &mut self.camera.session;
        let until = slice_end(session.board.now(), ticks, self.next_patch);
        session.run_window(u64::MAX, self.camera.quantum, None, Some(until))?;
        self.apply_due_patches()
    }
}

/// Note once in the session log which window controls reach the camera.
fn log_controls(
    session: &fujimod_emulator_session::Session,
    problems: &[fujimod_emulator_controls::Problem],
) {
    eprintln!("FUJIMOD controls connected");
    for problem in problems {
        eprintln!(
            "FUJIMOD control problem {}: {}",
            problem.control, problem.reason
        );
    }
    if let Ok(state) = session.control_state() {
        for input in state.inputs {
            if let Some(reason) = &input.unavailable {
                eprintln!("FUJIMOD control unavailable {}: {reason}", input.id);
            }
        }
    }
}

/// Where a slice of `ticks` from `now` ends: at least one tick on, and no
/// later than the next patch's tick.
fn slice_end(now: u64, ticks: u64, next_patch: Option<u64>) -> u64 {
    let end = now + ticks.max(1);
    next_patch.map_or(end, |at| end.min(at.max(now + 1)))
}

impl Run for Live {
    fn session(&self) -> &fujimod_emulator_session::Session {
        &self.camera.session
    }
    fn session_mut(&mut self) -> &mut fujimod_emulator_session::Session {
        &mut self.camera.session
    }
    fn ticks_per_second(&self) -> u64 {
        self.camera.ticks_per_second
    }
    fn step(&mut self) -> Result<(), String> {
        // About one LCD frame of guest time per slice keeps the window responsive.
        self.run_for(self.camera.ticks_per_second / 60)
    }
    fn settle(&mut self) -> Result<(), String> {
        self.run_for(self.camera.ticks_per_second / 1000)
    }
    fn frames(
        &mut self,
    ) -> Result<Vec<fujimod_emulator_devices::graphics::scanout::Frame>, String> {
        if self.read_at.elapsed() < FRAME_INTERVAL {
            return Ok(Vec::new());
        }
        self.read_at = std::time::Instant::now();
        if self.camera.session.powered_off() {
            return Ok(Vec::new());
        }
        // The wiring is located once the firmware has loaded its configuration.
        if self.camera.session.controls.is_none() {
            let connected = fujimod_emulator_controls::connect(
                &mut self.camera.session,
                &self.selection,
                self.camera.ticks_per_second,
            );
            if let Ok(problems) = connected {
                log_controls(&self.camera.session, &problems);
            }
        }
        fujimod_emulator_boot::lcd_frames(&mut self.camera.session)
    }
    fn finish(self) -> Result<serde_json::Value, String> {
        Ok(serde_json::json!({
            "guest_ticks": self.camera.session.board.now(),
            "instructions": self.camera.session.board.instruction_counts(),
            "powered_off": self.camera.session.powered_off(),
        }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_slice_stops_at_the_next_patch() {
        use super::slice_end;
        assert_eq!(slice_end(100, 50, None), 150);
        assert_eq!(slice_end(100, 0, None), 101);
        assert_eq!(slice_end(100, 50, Some(120)), 120);
        assert_eq!(slice_end(100, 50, Some(400)), 150);
        // A patch already due still moves the guest on.
        assert_eq!(slice_end(100, 50, Some(90)), 101);
    }
}
