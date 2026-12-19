//! One emulated camera, owned by its thread.
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use fujimod_camera::{
    CameraDescription, Library, Request as CameraOpenRequest, Stage, StateDir, open as open_camera,
    open_unbooted,
};
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator_boot as boot;
use fujimod_emulator_camera::input::{Button, Input};
use fujimod_emulator_session::{Session, checkpoint::Snapshot};
use serde_json::{Value, json};

use crate::{OpenParams, PressAction};

/// The `Send` part of a camera to open, moved to the camera's thread.
pub struct OpenRequest {
    camera: CameraDescription,
    /// Where relative paths in the request resolve from.
    base: PathBuf,
}

impl From<OpenParams> for OpenRequest {
    fn from(p: OpenParams) -> Self {
        Self {
            camera: p.camera,
            base: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        }
    }
}

impl OpenRequest {
    fn camera_request(&self) -> Result<CameraOpenRequest, String> {
        CameraOpenRequest::from_description(&self.camera, &self.base)
            .map_err(|error| error.to_string())
    }

    fn snapshot(&self) -> Option<PathBuf> {
        self.camera
            .snapshot
            .as_deref()
            .map(|path| fujimod_emulator_camera::description::resolve(&self.base, path))
    }
}

pub struct Camera {
    session: Session,
    resolved: Arc<ResolvedConfiguration>,
    quantum: usize,
    ticks_per_second: u64,
    checkpoints: BTreeMap<String, Snapshot>,
    profiling: bool,
    /// The last LCD image the camera showed.
    latest: Option<fujimod_emulator_devices::graphics::scanout::Frame>,
    /// The desktop window showing this camera; the guest runs live while it is open.
    shown: Option<Shown>,
}

struct Shown {
    viewer: fujimod_emulator_gui::Viewer,
    window: fujimod_emulator_gui::launch::Window,
    /// Why live running stopped; the window still shows the last image.
    stopped: Option<String>,
    /// When the LCD was last read for the window.
    read_at: std::time::Instant,
}

/// Shortest wall time between LCD reads for the window, about 30 images a second.
const WINDOW_FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(33);

/// The window's commands and images reach the camera between guest slices.
impl fujimod_emulator_gui::Run for Camera {
    fn session(&self) -> &Session {
        &self.session
    }
    fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }
    fn ticks_per_second(&self) -> u64 {
        self.ticks_per_second
    }
    fn step(&mut self) -> Result<(), String> {
        // About one LCD frame of guest time per slice keeps the window responsive.
        let until = self.session.board.now() + (self.ticks_per_second / 60).max(1);
        self.session
            .run_window(u64::MAX, self.quantum, None, Some(until))
    }
    fn settle(&mut self) -> Result<(), String> {
        let until = self.session.board.now() + (self.ticks_per_second / 1000).max(1);
        self.session
            .run_window(u64::MAX, self.quantum, None, Some(until))
    }
    fn frames(
        &mut self,
    ) -> Result<Vec<fujimod_emulator_devices::graphics::scanout::Frame>, String> {
        Ok(self.collect_frames())
    }
    fn finish(self) -> Result<Value, String> {
        Ok(Value::Null)
    }
}

impl Camera {
    pub fn open(request: OpenRequest) -> Result<(Self, (Value, Option<Vec<u8>>)), String> {
        let library = Library::from_env().map_err(|error| error.to_string())?;
        let state = StateDir::from_env();
        let started = std::time::Instant::now();
        let mut camera_request = request.camera_request()?;
        let mut policy = camera_request.camera.policy;
        let preset = camera_request.preset;
        let snapshot = request.snapshot();
        let opened = match &snapshot {
            Some(path) => {
                let snapshot = boot::SnapshotFile::read(path)?;
                camera_request.camera.cpu_backend = Some(snapshot.cpu_backend()?);
                policy = snapshot.execution_policy()?;
                camera_request.camera.policy = policy;
                let mut opened = open_unbooted(&library, &state, camera_request)
                    .map_err(|error| error.to_string())?;
                snapshot.restore(&mut opened.camera.camera.session)?;
                opened.camera.stage = match fujimod_emulator_camera::status(
                    &opened.camera.camera.session,
                    &opened.resolved,
                ) {
                    Ok(report) if report.status == "rec" => Stage::Rec,
                    _ => Stage::FirmwareLoaded,
                };
                opened
            }
            None => {
                open_camera(&library, &state, camera_request).map_err(|error| error.to_string())?
            }
        };
        let quantum = opened.camera.camera.quantum;
        let ticks_per_second = opened.camera.camera.ticks_per_second;
        let stage = opened.stage;
        let release = opened.release.clone();
        let opened_cached = opened.cached;
        let firmware = opened.firmware.clone();
        let rec_unobserved = opened.rec_unobserved.clone();
        let emulator_opened = opened.camera;
        let mut camera = Self {
            session: emulator_opened.camera.session,
            resolved: emulator_opened.resolved,
            quantum,
            ticks_per_second,
            checkpoints: BTreeMap::new(),
            profiling: false,
            shown: None,
            latest: None,
        };
        // Connect the controls now, so every checkpoint carries them and
        // restores into this camera. A boot that stopped before the firmware
        // loaded its configuration leaves them to connect on first use.
        let controls = camera.connect().err();
        camera.collect_frames();
        let (mut summary, png) = camera.observe(true)?;
        if let Some(error) = controls {
            summary["controls_error"] = json!(error);
        }
        summary["opened"] = json!({
            "body": request.camera.body.clone(),
            "firmware": firmware,
            "boot": preset.name(),
            "cached": opened_cached,
            "release": release,
            "snapshot": snapshot.as_ref().map(|path| path.display().to_string()),
            "execution_policy": policy.name(),
            "cpu_backend": camera.resolved.configuration.cpu_backend(),
            "stage": stage.name(),
            "rec_unobserved": rec_unobserved,
            "wall_seconds": started.elapsed().as_secs_f64(),
        });
        Ok((camera, (summary, png)))
    }

    /// Open the desktop window on this camera. Until it closes, the guest
    /// runs live between tool calls and the window's input reaches it.
    pub fn show(&mut self) -> Result<Value, String> {
        if self.shown.is_some() {
            return Err("this camera is already shown".into());
        }
        self.connect()?;
        let room = fujimod_emulator_gui::Room::loopback()?;
        let endpoint = room.endpoint().url.clone();
        let mut window = fujimod_emulator_gui::launch::connect(&endpoint)?;
        // The window has 30 seconds to join before the request gives up.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let joined = room.join(&mut || std::time::Instant::now() >= deadline || !window.open());
        let viewer = match joined {
            Ok(viewer) => viewer,
            Err(error) => {
                window.close();
                return Err(error);
            }
        };
        self.shown = Some(Shown {
            viewer,
            window,
            stopped: None,
            read_at: std::time::Instant::now(),
        });
        Ok(json!({ "endpoint": endpoint }))
    }

    /// The last published LCD image as PNG.
    fn latest_png(&self) -> Option<Vec<u8>> {
        let frame = self.latest.as_ref()?;
        let rgb: Vec<u8> = frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        fujimod_recording::Frame::rgb(frame.width, frame.height, rgb)
            .ok()?
            .png()
            .ok()
            .map(|png| png.to_vec())
    }

    /// Keep the newest LCD image the camera published.
    fn collect_frames(&mut self) -> Vec<fujimod_emulator_devices::graphics::scanout::Frame> {
        if self.session.powered_off() {
            self.latest = None;
            return Vec::new();
        }
        let frames = self.session.board.display_frames();
        let frames = if frames.is_empty() {
            boot::lcd_frames(&mut self.session).unwrap_or_default()
        } else {
            frames
        };
        if let Some(frame) = frames.iter().max_by_key(|frame| frame.sequence) {
            self.latest = Some(frame.clone());
        }
        frames
    }

    pub fn shown(&self) -> bool {
        self.shown.is_some()
    }

    /// One live slice for the window: its input, a guest slice, its image.
    pub fn serve_window(&mut self) {
        use fujimod_emulator_gui::Run as _;
        let Some(mut shown) = self.shown.take() else {
            return;
        };
        let open = match shown.viewer.service(self) {
            Ok(()) => shown.window.open(),
            Err(error) => {
                eprintln!("camera window: {error}");
                false
            }
        };
        if !open {
            shown.window.close();
            return;
        }
        if shown.stopped.is_none() {
            let before = self.progress();
            let read = shown.read_at.elapsed() >= WINDOW_FRAME_INTERVAL;
            let shown_frames = self
                .step()
                .and_then(|()| if read { self.frames() } else { Ok(Vec::new()) });
            if read {
                shown.read_at = std::time::Instant::now();
            }
            match shown_frames {
                Ok(frames) => {
                    if let Err(error) = shown.viewer.show(&frames) {
                        eprintln!("camera window: {error}");
                    }
                    shown.viewer.finish_step(self);
                    if self.progress() == before {
                        shown.stopped = Some("no guest progress".into());
                    }
                }
                Err(error) => shown.stopped = Some(error),
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        self.shown = Some(shown);
    }

    /// Boot progress, UI state and guest time; the screen when asked.
    pub fn observe(&self, screen: bool) -> Result<(Value, Option<Vec<u8>>), String> {
        let mut summary = match fujimod_emulator_camera::status(&self.session, &self.resolved) {
            Ok(report) => serde_json::to_value(&report).map_err(|error| error.to_string())?,
            Err(error) => json!({ "status_error": error }),
        };
        if let Some(object) = summary.as_object_mut() {
            object.remove("discovery_callee_stubs");
            object.remove("translation_cache_size_bytes");
            object.remove("setup_presses");
        }
        let now = self.session.board.now();
        summary["guest_seconds"] = json!(now as f64 / self.ticks_per_second as f64);
        summary["instructions_per_core"] = json!(self.session.board.instruction_counts());
        summary["profiling"] = json!(self.profiling);
        if let Ok(state) = self.session.control_state() {
            summary["positions"] = json!(state.positions);
            summary["input_queue"] = json!(state.input_queue);
        }
        let powered_off = self.session.powered_off();
        summary["powered_off"] = json!(powered_off);
        if powered_off {
            summary["status"] = json!("powered-off");
        }
        let png = if screen && !powered_off {
            match boot::screenshot(&self.session).or_else(|error| self.latest_png().ok_or(error)) {
                Ok(png) => Some(png),
                Err(error) => {
                    summary["screen_error"] = json!(error);
                    None
                }
            }
        } else {
            None
        };
        Ok((summary, png))
    }

    /// Install the control wiring and input confirmation once the firmware
    /// has loaded its configuration.
    fn connect(&mut self) -> Result<(), String> {
        fujimod_emulator_controls::connect(
            &mut self.session,
            &self.resolved.reference,
            self.ticks_per_second,
        )
        .map(|_| ())
    }

    /// The controls `press` and `turn` accept, with their positions.
    pub fn controls(&mut self) -> Result<Value, String> {
        self.connect()?;
        let state = self.session.control_state()?;
        let spec = self.session.contact_driver_spec()?;
        let rows = state
            .inputs
            .iter()
            .map(|input| {
                let mut row = json!(input);
                if let Some(id) = spec.turn_id(&input.id) {
                    row["turn_control"] = json!(id);
                }
                row
            })
            .collect();
        Ok(Value::Array(rows))
    }

    fn progress(&self) -> (Vec<u64>, u64) {
        (
            self.session.board.instruction_counts(),
            self.session.board.now(),
        )
    }

    /// Run to an absolute guest tick.
    fn run_to(&mut self, until: u64) -> Result<(), String> {
        while self.session.board.now() < until {
            let before = self.progress();
            self.session
                .run_window(u64::MAX, self.quantum, None, Some(until))?;
            if self.progress() == before {
                let failure = fujimod_emulator_camera::status(&self.session, &self.resolved)
                    .ok()
                    .and_then(|report| report.failure)
                    .unwrap_or_else(|| "no guest progress".into());
                return Err(format!("the camera stopped: {failure}"));
            }
        }
        self.collect_frames();
        Ok(())
    }

    /// Run for guest seconds.
    pub fn run_for(&mut self, seconds: f64) -> Result<(), String> {
        if !(seconds.is_finite() && (0.0..=3600.0).contains(&seconds)) {
            return Err("seconds must be between 0 and 3600".into());
        }
        let end = self.session.board.now() + (seconds * self.ticks_per_second as f64) as u64;
        self.run_to(end)
    }

    pub fn run_to_rec(&mut self, instruction_limit: u64) -> Result<(), String> {
        if self.session.powered_off() {
            return Err("camera is powered off, set the power switch to ON first".into());
        }
        let report = fujimod_emulator_camera::run_to_rec(
            &mut self.session,
            &self.resolved,
            self.quantum,
            self.ticks_per_second,
            instruction_limit,
        )?;
        self.collect_frames();
        if report.status != "rec" {
            return Err(report
                .failure
                .unwrap_or_else(|| format!("did not reach REC: {}", report.status)));
        }
        Ok(())
    }

    fn input(&mut self, settle_ms: u64) -> Result<Input<'_>, String> {
        if settle_ms > 600_000 {
            return Err("settle_ms must be at most 600000".into());
        }
        self.connect()?;
        Ok(Input::new(
            &mut self.session,
            &self.resolved,
            self.quantum,
            self.ticks_per_second,
        ))
    }

    fn settled(&mut self, control: &str, settle_ms: u64, receipt: Value) -> Result<Value, String> {
        self.run_for(settle_ms as f64 / 1000.0)
            .map_err(|e| format!("{control} delivered, failed during settling: {e}"))?;
        Ok(receipt)
    }

    pub fn press(
        &mut self,
        control: &str,
        action: PressAction,
        stage: Option<&str>,
        settle_ms: u64,
    ) -> Result<Value, String> {
        let button = match action {
            PressAction::Press => Button::Press(stage),
            PressAction::Hold => Button::Hold(stage),
            PressAction::Release if stage.is_none() => Button::Release,
            PressAction::Release => return Err("a release takes no stage".into()),
        };
        let delivery = self.input(settle_ms)?.button(control, button)?;
        let mut receipt = json!(delivery);
        receipt["action"] = json!(action);
        self.settled(control, settle_ms, receipt)
    }

    pub fn set(
        &mut self,
        control: &str,
        position: &str,
        settle_ms: Option<u64>,
    ) -> Result<Value, String> {
        let delivery = self
            .input(settle_ms.unwrap_or(0))?
            .position(control, position)?;
        // The switch opens before firmware finishes shutting down and
        // releases the supply hold. Explicit timing always wins.
        let shutdown = self.session.is_power_switch(control) && self.session.power_switch_is_open();
        let settle_ms = settle_ms.unwrap_or(if shutdown { 2500 } else { 500 });
        self.settled(control, settle_ms, json!(delivery))
    }

    pub fn turn(&mut self, control: &str, steps: i32, settle_ms: u64) -> Result<Value, String> {
        let contact = self.input(settle_ms)?.turn(control, steps)?;
        let mut receipt = match contact {
            Some(delivery) => json!(delivery),
            None => json!({"control":control, "confirmation":"device", "confirmed":false}),
        };
        receipt["steps"] = json!(steps);
        self.settled(control, settle_ms, receipt)
    }

    pub fn touch(
        &mut self,
        control: &str,
        phase: &str,
        x: u16,
        y: u16,
        settle_ms: u64,
    ) -> Result<Value, String> {
        self.input(settle_ms)?.touch(control, phase, x, y)?;
        self.settled(control, settle_ms, json!({"control":control,"phase":phase,"x":x,"y":y,"confirmation":"device","confirmed":false}))
    }

    /// Change what the camera sees from its next frame, statistics sample or encode on: its
    /// picture (the camera description's `picture` forms), brightness in stops and focus
    /// position (`N`, `N%` or `none`), each when given; then keep running for `settle_ms`.
    /// A refused change (an unreadable BMP, a brightness beyond ±30 stops, an unreadable
    /// focus) leaves what the camera sees as it was.
    pub fn set_scene(
        &mut self,
        picture: Option<&str>,
        ev: Option<f64>,
        focus: Option<&str>,
        settle_ms: u64,
    ) -> Result<(), String> {
        if settle_ms > 600_000 {
            return Err("settle_ms must be at most 600000".into());
        }
        if picture.is_none() && ev.is_none() && focus.is_none() {
            return Err("give a picture, ev or focus".into());
        }
        // Read and check every change before applying any, so a refused one changes nothing.
        let picture = picture
            .map(|picture| fujimod_emulator_session::ScenePicture::parse(picture).scene("picture"))
            .transpose()?;
        if let Some(stops) = ev
            && !(stops.is_finite() && stops.abs() <= 30.)
        {
            return Err(format!("ev is a number of stops within ±30, not {stops}"));
        }
        let focus = focus
            .map(fujimod_emulator_camera::description::scene_focus)
            .transpose()?;
        let scene = self.session.host_scene();
        if let Some(picture) = picture {
            scene.set(picture);
        }
        if let Some(stops) = ev {
            scene.set_stops(stops)?;
        }
        if let Some(focus) = focus {
            scene.set_focus(focus);
        }
        self.run_for(settle_ms as f64 / 1000.0)
    }

    pub fn checkpoint(&mut self, name: &str, file: Option<&str>) -> Result<Value, String> {
        if self.profiling {
            return Err("collect the active profile before taking a checkpoint".into());
        }
        let snapshot = self.session.checkpoint(None)?;
        if let Some(file) = file {
            boot::save_snapshot(&self.session, std::path::Path::new(file))?;
        }
        let summary = json!({
            "checkpoint": name,
            "file": file,
            "guest_seconds": snapshot.now() as f64 / self.ticks_per_second as f64,
            "instructions_per_core": snapshot.instruction_counts(),
        });
        self.checkpoints.insert(name.into(), snapshot);
        Ok(summary)
    }

    pub fn restore(&mut self, name: Option<&str>, file: Option<&str>) -> Result<(), String> {
        if self.profiling {
            return Err("collect the active profile before restoring".into());
        }
        match (name, file) {
            (Some(name), None) => {
                let snapshot = self
                    .checkpoints
                    .get(name)
                    .ok_or_else(|| format!("no checkpoint named {name}"))?;
                self.session.restore_across_boots(snapshot)
            }
            (None, Some(file)) => {
                boot::load_snapshot(&mut self.session, std::path::Path::new(file))
            }
            _ => return Err("give exactly one of name or file".into()),
        }?;
        self.latest = None;
        self.collect_frames();
        Ok(())
    }

    pub fn read_memory(&self, address: u64, size: usize) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0; size];
        self.session.board.read_physical(address, &mut bytes)?;
        Ok(bytes)
    }

    pub fn profile_start(&mut self) -> Result<(), String> {
        self.session.board.start_guest_profile()?;
        self.profiling = true;
        Ok(())
    }

    pub fn profile_collect(&mut self) -> Result<Value, String> {
        if !self.profiling {
            return Err("no profile is active; call camera_profile_start first".into());
        }
        self.profiling = false;
        Ok(self.session.board.guest_profile())
    }
}

#[cfg(test)]
mod camera_remote;

#[cfg(test)]
mod pc_auto_save;

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_camera::{ExecutionPolicy, Preset};

    fn x70_is_openable() -> bool {
        Library::from_env()
            .is_ok_and(|library| library.firmwares().iter().any(|row| row.id == "x70-110"))
    }

    fn request(document: Value) -> OpenRequest {
        OpenRequest {
            camera: serde_json::from_value(document).unwrap(),
            base: PathBuf::from("/requests"),
        }
    }

    fn x70(boot: &str) -> OpenRequest {
        request(json!({"body": "x70", "firmware": "1.10", "boot": boot, "boot_cache": false}))
    }

    #[test]
    fn a_stock_boot_with_a_card_directory_reads_its_files() {
        let directory =
            std::env::temp_dir().join(format!("fujimod-mcp-card-{}", std::process::id()));
        std::fs::create_dir_all(directory.join("DCIM")).unwrap();
        std::fs::write(directory.join("DCIM/A.TXT"), b"a").unwrap();
        let built = request(json!({
            "body": "x70",
            "sd_card": {"directory": directory.display().to_string()}
        }))
        .camera_request()
        .unwrap();
        assert_eq!(built.preset, Preset::Stock);
        let fujimod_emulator_camera::CardContents::Files(files) =
            built.camera.cards.first().contents
        else {
            panic!("a directory card holds files");
        };
        assert_eq!(files.keys().collect::<Vec<_>>(), ["DCIM/A.TXT"]);
        assert_eq!(built.camera.policy, ExecutionPolicy::Exact);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn the_card_presets_parse_and_a_missing_card_uses_the_release() {
        for (boot, preset) in [
            ("sd-card", Preset::SdCard),
            ("autostart", Preset::Autostart),
            ("stock", Preset::Stock),
        ] {
            let built = x70(boot).camera_request().unwrap();
            assert_eq!(built.preset, preset);
            assert!(built.camera.cards.sd_card.is_none());
            assert_eq!(built.camera.body, "x70");
        }
    }

    #[test]
    fn relative_paths_resolve_from_the_request_base() {
        let built = request(json!({"body": "x70", "snapshot": "rec.snapshot"}));
        assert_eq!(
            built.snapshot(),
            Some(PathBuf::from("/requests/rec.snapshot"))
        );
        assert_eq!(
            built.camera_request().unwrap().camera.cache,
            fujimod_camera::BootCache::Bypass
        );
    }

    #[test]
    fn the_execution_policy_is_parsed() {
        let built = request(json!({"body": "x70", "execution_policy": "interactive"}));
        assert_eq!(
            built.camera_request().unwrap().camera.policy,
            ExecutionPolicy::Interactive
        );
        assert!(
            serde_json::from_value::<CameraDescription>(
                json!({"body": "x70", "execution_policy": "fast"})
            )
            .is_err()
        );
    }

    #[test]
    fn a_camera_opens_and_restores_through_the_builder() {
        if !x70_is_openable() {
            eprintln!("skipped: the library holds no openable x70-110");
            return;
        }
        let started = std::time::Instant::now();
        let (mut camera, (summary, _)) = Camera::open(x70("stock")).unwrap();
        assert_eq!(summary["opened"]["stage"], "REC");
        assert_eq!(summary["opened"]["boot"], "stock");
        assert_eq!(summary["opened"]["firmware"], "x70-110");
        assert_eq!(summary["opened"]["execution_policy"], "exact");
        let dynarmic = cfg!(all(
            feature = "dynarmic",
            any(target_arch = "aarch64", target_arch = "x86_64"),
            any(target_os = "linux", target_os = "macos")
        ));
        let cpu_backend = if dynarmic { "dynarmic" } else { "unicorn" };
        assert_eq!(summary["opened"]["cpu_backend"], cpu_backend);
        let directory =
            std::env::temp_dir().join(format!("fujimod-mcp-snapshot-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("rec.snapshot");
        camera
            .checkpoint("rec", Some(file.to_str().unwrap()))
            .unwrap();
        drop(camera);

        let mut restored = x70("stock");
        restored.camera.snapshot = Some(file.display().to_string());
        let (mut restored, (summary, _)) = Camera::open(restored).unwrap();
        assert_eq!(summary["opened"]["stage"], "REC");
        assert_eq!(summary["opened"]["snapshot"], file.display().to_string());
        assert_eq!(summary["opened"]["cpu_backend"], cpu_backend);
        assert_eq!(boot::status(&restored.session).unwrap().status, "rec");
        // A restored camera must still accept both edges of successive buttons
        // on its saved CPU backend. Check the firmware's own menu state.
        restored
            .press("menu_ok_button", PressAction::Press, None, 100)
            .unwrap();
        assert_ne!(boot::status(&restored.session).unwrap().menu_active, 0);
        restored
            .press("disp_back_button", PressAction::Press, None, 100)
            .unwrap();
        assert_eq!(boot::status(&restored.session).unwrap().menu_active, 0);
        drop(restored);

        if dynarmic {
            let mut legacy = x70("stock").camera_request().unwrap();
            legacy.camera.engine = Some(fujimod_emulator_camera::RunEngine::Unicorn);
            let library = Library::from_env().unwrap();
            let saved = open_camera(&library, &StateDir::from_env(), legacy).unwrap();
            let file = directory.join("unicorn.snapshot");
            boot::save_snapshot(&saved.camera.camera.session, &file).unwrap();
            drop(saved);

            let mut restored = x70("stock");
            restored.camera.snapshot = Some(file.to_string_lossy().into_owned());
            let (restored, (summary, _)) = Camera::open(restored).unwrap();
            assert_eq!(summary["opened"]["cpu_backend"], "unicorn");
            assert_eq!(summary["opened"]["execution_policy"], "exact");
            assert_eq!(summary["opened"]["stage"], "REC");
            assert_eq!(boot::status(&restored.session).unwrap().status, "rec");
        }
        std::fs::remove_dir_all(&directory).unwrap();
        eprintln!("open and restore in {:?}", started.elapsed());
    }

    #[test]
    fn power_switch_stops_execution_and_restarts_with_named_checkpoints() {
        let library = Library::from_env().unwrap();
        for (id, body, version) in [("xe2-411", "xe2", "4.11"), ("xe2s-111", "xe2s", "1.11")] {
            if !library.firmwares().iter().any(|row| row.id == id) {
                eprintln!("skipped: no {id} in the library");
                continue;
            }
            let (mut camera, _) = Camera::open(request(json!({
                "body":body, "firmware":version, "boot":"stock",
                "execution_policy":"interactive", "boot_cache":false
            })))
            .unwrap();
            let before = camera.checkpoint("before", None).unwrap();
            camera.set("power_switch", "OFF", None).unwrap();
            let (off, screen) = camera.observe(true).unwrap();
            assert_eq!(off["powered_off"], true, "{id}");
            assert_eq!(off["status"], "powered-off");
            assert!(screen.is_none());
            camera.run_for(1.).unwrap();
            assert_eq!(
                camera.observe(false).unwrap().0["instructions_per_core"],
                off["instructions_per_core"]
            );
            assert!(camera.run_to_rec(400_000_000).is_err());
            camera.set("power_switch", "ON", Some(0)).unwrap();
            camera.run_to_rec(400_000_000).unwrap();
            camera.restore(Some("before"), None).unwrap();
            assert_eq!(
                camera.observe(false).unwrap().0["instructions_per_core"],
                before["instructions_per_core"]
            );
            assert_eq!(
                camera
                    .press("fn1_button", PressAction::Press, None, 500)
                    .unwrap()["confirmed"],
                true
            );
            camera
                .press("shutter_button", PressAction::Press, Some("half"), 500)
                .unwrap();
            for position in ["raised", "lowered"] {
                assert_eq!(
                    camera.set("flash_pop_up_button", position, None).unwrap()["confirmed"],
                    true
                );
            }
        }
    }

    #[test]
    fn staged_shutter_closes_a_menu_and_survives_restore() {
        use PressAction::{Hold, Press, Release};
        let library = Library::from_env().unwrap();
        for (id, body, version) in [("xm1-150", "xm1", "1.50"), ("x70-110", "x70", "1.10")] {
            if !library.firmwares().iter().any(|row| row.id == id) {
                eprintln!("skipped: no {id} in the library");
                continue;
            }
            let (mut camera, (opened, _)) = Camera::open(request(json!({
                "body":body, "firmware":version, "boot":"stock",
                "execution_policy":"interactive", "boot_cache":false
            })))
            .unwrap();
            assert_eq!(opened["opened"]["stage"], "REC", "{id}");
            let controls = camera.controls().unwrap();
            let dial = controls
                .as_array()
                .unwrap()
                .iter()
                .find_map(|row| row["turn_control"].as_str())
                .expect("turnable dial");
            assert!(camera.turn(dial, 101, 0).is_err());
            let shutter = "shutter_button";
            let state = |camera: &Camera| camera.observe(false).unwrap().0;
            for stage in [None, Some("invalid")] {
                assert!(camera.press(shutter, Hold, stage, 0).is_err());
            }
            assert_eq!(state(&camera)["virtual_ticks"], opened["virtual_ticks"]);
            let menu = camera.press("menu_ok_button", Press, None, 500).unwrap();
            assert_eq!(menu["release"], "scanner");
            assert_ne!(state(&camera)["menu_active"], 0, "{id}");
            let half = camera.press(shutter, Hold, Some("half"), 250).unwrap();
            assert_eq!(half["confirmation"], "scanner");
            let held = state(&camera);
            assert_eq!(held["positions"][shutter], "half");
            assert_eq!(held["input_queue"]["requested"][shutter], "half");
            assert_eq!(held["menu_active"], 0, "{id}");
            assert_eq!(
                camera.press(shutter, Hold, Some("half"), 0).unwrap()["confirmed"],
                false
            );
            assert!(camera.press(shutter, Press, Some("full"), 0).is_err());
            assert_eq!(state(&camera)["virtual_ticks"], held["virtual_ticks"]);
            camera.checkpoint("half", None).unwrap();
            camera.press(shutter, Release, None, 0).unwrap();
            assert_eq!(state(&camera)["positions"][shutter], "released");
            camera.restore(Some("half"), None).unwrap();
            assert_eq!(state(&camera)["positions"][shutter], "half");
            camera.press(shutter, Hold, Some("full"), 0).unwrap();
            assert_eq!(state(&camera)["positions"][shutter], "full");
            let up = camera.press(shutter, Release, None, 0).unwrap();
            assert_eq!(up["confirmation"], "scanner");
            assert_eq!(state(&camera)["positions"][shutter], "released");
            eprintln!("verified staged shutter on {id}");
        }
    }

    #[test]
    fn the_x70_aperture_ring_confirms_the_position_it_moves_to() {
        if !x70_is_openable() {
            eprintln!("skipped: the library holds no openable x70-110");
            return;
        }
        let (mut camera, _) = Camera::open(x70("stock")).unwrap();
        let started = std::time::Instant::now();
        let moved = camera.set("aperture_ring", "5.6", Some(100)).unwrap();
        assert_eq!(moved["control"], "aperture_ring");
        assert_eq!(moved["position"], "5.6");
        assert_eq!(moved["confirmed"], true);
        assert_eq!(moved["from"], "A");
        let state = camera.session.control_state().unwrap();
        assert_eq!(
            state.positions.get("aperture_ring").map(String::as_str),
            Some("5.6")
        );
        // The firmware ran on with the ring at its new position.
        assert_eq!(boot::status(&camera.session).unwrap().status, "rec");
        // The same ring returns to A, and the button and unknown positions
        // are refused.
        let back = camera.set("aperture_ring", "A", Some(100)).unwrap();
        assert_eq!(back["from"], "5.6");
        assert!(
            camera
                .set("menu_ok_button", "pressed", Some(0))
                .err()
                .unwrap()
                .contains("button")
        );
        assert!(
            camera
                .set("aperture_ring", "f/5.6", Some(0))
                .err()
                .unwrap()
                .contains("positions")
        );
        eprintln!("aperture ring moves in {:?}", started.elapsed());
    }
}
