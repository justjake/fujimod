use crate::protocol::{Event, Request, command_args};
use crate::usb::UsbShare;
use fujimod_emulator_devices::graphics::scanout::Frame;
use fujimod_emulator_session::Session;
use fujimod_usb::share_owner::DeviceShare;
use fujimod_webrtc::{HostEvent, LoopbackRoom, PeerSocket, VideoFrame, VideoSender};
use openh264::encoder::{
    BitRate, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, Profile, RateControlMode,
    UsageType,
};
use openh264::formats::{RgbaSliceU8, YUVBuffer};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const MAX_MESSAGES_PER_TICK: usize = 64;
/// Video target for one controller.
const VIDEO_BITS_PER_SECOND: u32 = 3_000_000;
/// A keyframe at least this often lets a controller recover from loss.
const KEYFRAME_INTERVAL: Duration = Duration::from_secs(1);
/// How often controllers hear the camera's speed.
const METRICS_INTERVAL: Duration = Duration::from_millis(500);
/// Speed spans about this much wall time, so menus and live view read alike.
const SPEED_WINDOW: Duration = Duration::from_secs(2);

/// XF16-80 aperture ring stops: 0 = A, 1 = F4 … 16 = F22 (1/3-stop steps).
const APERTURE_RING_ID: &str = "aperture_ring";
const POWER_SWITCH_ID: &str = "power_switch";
const APERTURE_RING_STOPS: &[&str] = &[
    "A", "F4", "F4.5", "F5", "F5.6", "F6.4", "F7.1", "F8", "F9", "F10", "F11", "F13", "F14", "F16",
    "F18", "F20", "F22",
];

fn aperture_ring_index(position: &str) -> Result<u16, String> {
    let normalized = position.trim().to_ascii_uppercase();
    APERTURE_RING_STOPS
        .iter()
        .position(|stop| *stop == normalized || (*stop == "A" && normalized == "AUTO"))
        .map(|idx| idx as u16)
        .ok_or_else(|| format!("unknown aperture ring position '{position}'"))
}

fn aperture_ring_control() -> fujimod_emulator_session::contact_driver::ControlInput {
    use fujimod_emulator_session::contact_driver::{ControlChoice, ControlInput};
    ControlInput {
        id: APERTURE_RING_ID.to_owned(),
        label: "Aperture".to_owned(),
        kind: "dial".to_owned(),
        supported: true,
        unavailable: None,
        positions: Some(
            APERTURE_RING_STOPS
                .iter()
                .map(|stop| ControlChoice {
                    id: (*stop).to_owned(),
                    label: (*stop).to_owned(),
                })
                .collect(),
        ),
        initial: Some("A".to_owned()),
        power_on_position: None,
        relative: None,
        width: None,
        height: None,
        stages: None,
    }
}

fn power_switch_control() -> fujimod_emulator_session::contact_driver::ControlInput {
    use fujimod_emulator_session::contact_driver::{ControlChoice, ControlInput};
    ControlInput {
        id: POWER_SWITCH_ID.to_owned(),
        label: "ON/OFF switch".to_owned(),
        kind: "switch".to_owned(),
        supported: true,
        unavailable: None,
        positions: Some(vec![
            ControlChoice {
                id: "ON".to_owned(),
                label: "ON".to_owned(),
            },
            ControlChoice {
                id: "OFF".to_owned(),
                label: "OFF".to_owned(),
            },
        ]),
        initial: Some("ON".to_owned()),
        power_on_position: Some("ON".to_owned()),
        relative: None,
        width: None,
        height: None,
        stages: None,
    }
}

/// A camera session a desktop window drives: any processor, any host.
pub trait Run {
    fn session(&self) -> &Session;
    fn session_mut(&mut self) -> &mut Session;
    /// Guest board ticks in one second of camera time.
    fn ticks_per_second(&self) -> u64;
    /// Advance the guest by one bounded slice.
    fn step(&mut self) -> Result<(), String>;
    /// Advance the guest about a millisecond while a host waits on a device.
    fn settle(&mut self) -> Result<(), String>;
    /// LCD images shown since the last call.
    fn frames(&mut self) -> Result<Vec<Frame>, String>;
    /// Whether this body exposes a lens aperture ring over its host input handle.
    fn has_aperture_ring(&self) -> bool {
        false
    }
    /// Set the lens aperture ring index (0 = A, 1 = F4 … 16 = F22).
    fn set_aperture_ring(&mut self, _ring: u16) -> Result<(), String> {
        Err("aperture ring is not supported on this body".to_owned())
    }
    /// Whether this body exposes an XP4 power-controller ON/OFF switch.
    fn has_xp4_power_switch(&self) -> bool {
        false
    }
    /// Move the XP4 power switch (`true` = ON, `false` = OFF).
    fn set_xp4_power_switch(&mut self, _on: bool) -> Result<(), String> {
        Err("XP4 power switch is not supported on this body".to_owned())
    }
    /// Cold-restart the camera session (power off and back on).
    fn power_cycle(&mut self) -> Result<(), String> {
        Err("power cycle is not supported on this session".to_owned())
    }
    /// End the run and report it.
    fn finish(self) -> Result<Value, String>
    where
        Self: Sized;
}

/// The share link a controller opens to join a camera's room.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub url: String,
}

/// The share room a camera is served in, known before the camera is opened.
pub struct Room {
    endpoint: Endpoint,
    events: mpsc::Receiver<HostEvent>,
    _room: Arc<LoopbackRoom>,
}

impl Room {
    /// A room on this machine for the desktop window. Its link names no
    /// site: the window reads only the ticket in its fragment.
    pub fn loopback() -> Result<Self, String> {
        let room =
            Arc::new(LoopbackRoom::start("http://localhost").map_err(|error| error.to_string())?);
        let (send, events) = mpsc::channel();
        let watched = Arc::clone(&room);
        std::thread::Builder::new()
            .name("fujimod-viewer-room".into())
            .spawn(move || {
                while let Ok(event) = futures_lite::future::block_on(watched.room().next_event()) {
                    if send.send(event).is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            endpoint: Endpoint {
                url: room.link().to_owned(),
            },
            events,
            _room: room,
        })
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Wait for the first controller to join. `abandoned` gives up the wait.
    pub fn join(self, abandoned: &mut dyn FnMut() -> bool) -> Result<Viewer, String> {
        let mut viewer = Viewer {
            room: self,
            joining: Vec::new(),
            usb: None,
            usb_controllers: BTreeSet::new(),
            controllers: Vec::new(),
            holds: BTreeMap::new(),
            latest: None,
            sequence: 0,
            catalog: None,
            pending_releases: Vec::new(),
            pace: None,
            real_time: None,
            aperture_ring: "A".to_owned(),
            power_switch_on: true,
        };
        while viewer.joining.is_empty() {
            if abandoned() {
                return Err("desktop window closed".into());
            }
            match viewer.room.events.recv_timeout(Duration::from_millis(10)) {
                Ok(event) => viewer.event(event),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("share room closed".into());
                }
            }
        }
        Ok(viewer)
    }
}

/// Serve `run` in its room while its host is `open` (for a desktop window,
/// [`crate::launch::Window::open`]); controllers joining and leaving do not end the run.
pub fn serve<R: Run>(
    mut run: R,
    room: Room,
    open: &mut dyn FnMut() -> bool,
) -> Result<Value, String> {
    let mut viewer = room.join(&mut || !open())?;
    while open() {
        viewer.service(&mut run)?;
        if run.session().board.is_powered_off() {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        run.step()?;
        let frames = run.frames()?;
        viewer.show(&frames)?;
        viewer.finish_step(&run);
    }
    run.finish()
}

fn identity(session: &Session, key: &str) -> String {
    session.definition[key]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// One controller's video: a background encoder thread fed by a 1-slot
/// latest-frame mailbox so software H.264 encoding never stalls guest execution.
struct Video {
    mailbox: Arc<(std::sync::Mutex<VideoMailbox>, std::sync::Condvar)>,
    /// Sequence of the last frame queued for this controller.
    sent: u64,
}

struct VideoMailbox {
    pending: Option<Frame>,
    closed: bool,
}

impl Drop for Video {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.mailbox.0.lock() {
            guard.closed = true;
            self.mailbox.1.notify_one();
        }
    }
}

impl Video {
    fn spawn(sender: VideoSender) -> Result<Self, String> {
        let mut enc = encoder()?;
        let mailbox = Arc::new((
            std::sync::Mutex::new(VideoMailbox {
                pending: None,
                closed: false,
            }),
            std::sync::Condvar::new(),
        ));
        let worker_mailbox = Arc::clone(&mailbox);
        std::thread::Builder::new()
            .name("fujimod-video-encoder".into())
            .spawn(move || {
                let mut sent_at = Instant::now();
                let mut keyframe_at: Option<Instant> = None;
                loop {
                    let frame = {
                        let Ok(mut guard) = worker_mailbox.0.lock() else {
                            break;
                        };
                        while guard.pending.is_none() && !guard.closed {
                            guard = match worker_mailbox.1.wait(guard) {
                                Ok(g) => g,
                                Err(_) => return,
                            };
                        }
                        if guard.closed {
                            break;
                        }
                        guard.pending.take()
                    };
                    let Some(frame) = frame else {
                        continue;
                    };
                    if !sender.wants_frame() {
                        std::thread::sleep(Duration::from_millis(10));
                        if let Ok(mut guard) = worker_mailbox.0.lock()
                            && guard.pending.is_none()
                            && !guard.closed
                        {
                            guard.pending = Some(frame);
                        }
                        continue;
                    }
                    let now = Instant::now();
                    if keyframe_at.is_none_or(|at| now.duration_since(at) >= KEYFRAME_INTERVAL) {
                        enc.force_intra_frame();
                        keyframe_at = Some(now);
                    }
                    if let Ok(data) = encode(&mut enc, &frame) {
                        let duration = now.duration_since(sent_at);
                        sent_at = now;
                        let _ = sender.send(VideoFrame { data, duration });
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { mailbox, sent: 0 })
    }
}

struct Controller {
    id: String,
    socket: PeerSocket,
    video: Option<Video>,
    catalog_sent: bool,
    last_state: Option<String>,
}

/// The controllers joined to a camera's room. It never owns the session: its
/// host calls [`Viewer::service`] between guest slices and [`Viewer::show`]
/// with new images.
pub struct Viewer {
    room: Room,
    /// Controllers whose first message has not arrived; it names their protocol.
    joining: Vec<(String, PeerSocket)>,
    /// The camera's USB port, shared once a controller asks for it.
    usb: Option<UsbShare>,
    /// Controllers speaking the USB share protocol.
    usb_controllers: BTreeSet<String>,
    controllers: Vec<Controller>,
    /// For each held button, the controllers holding it.
    holds: BTreeMap<String, BTreeSet<String>>,
    /// The newest LCD image, replaced by each changed one.
    latest: Option<Frame>,
    sequence: u64,
    catalog: Option<String>,
    /// Buttons whose last holder left, released before the next command.
    pending_releases: Vec<String>,
    pace: Option<Pace>,
    /// Wall time and guest tick from which a real-time run is held to the clock.
    real_time: Option<(Instant, u64)>,
    /// Current synthetic lens aperture ring stop ("A", "F4".."F22") when supported.
    aperture_ring: String,
    /// Current XP4 power switch position (`true` = ON, `false` = OFF).
    power_switch_on: bool,
}

/// Guest ticks sampled against wall time.
struct Pace {
    started: (Instant, u64),
    samples: VecDeque<(Instant, u64)>,
    published: Instant,
}

impl Viewer {
    fn event(&mut self, event: HostEvent) {
        match event {
            HostEvent::Controller(id, socket) => self.joining.push((id, socket)),
            HostEvent::Left(id) => self.leave(&id),
        }
    }

    /// Admit a controller whose first message was `first`: the USB share
    /// protocol goes to the camera's USB port, anything else is the viewer's.
    fn admit(
        &mut self,
        run: &mut dyn Run,
        id: String,
        socket: PeerSocket,
        first: Vec<u8>,
    ) -> Result<(), String> {
        if DeviceShare::opens(&first) {
            if self.usb.is_none() {
                match UsbShare::connect(run, &self.room.endpoint.url) {
                    Ok(usb) => self.usb = Some(usb),
                    Err(error) => {
                        eprintln!("emulated USB port unavailable: {error}");
                        return Ok(());
                    }
                }
            }
            let usb = self.usb.as_ref().expect("USB port shared");
            usb.share
                .serve(id.clone(), socket, first)
                .map_err(|error| error.to_string())?;
            self.usb_controllers.insert(id);
            return Ok(());
        }
        let video = socket.video().map(Video::spawn);
        let video = video.transpose()?;
        self.controllers.push(Controller {
            id,
            socket,
            video,
            catalog_sent: false,
            last_state: None,
        });
        let index = self.controllers.len() - 1;
        if let Some(event) = self.receive(run, index, &first) {
            self.send(index, event);
        }
        Ok(())
    }

    /// A controller has gone: drop it and let go of every button it held.
    fn leave(&mut self, id: &str) {
        self.joining.retain(|(joining, _)| joining != id);
        self.usb_controllers.remove(id);
        self.controllers.retain(|controller| controller.id != id);
        let held: Vec<String> = self
            .holds
            .iter_mut()
            .filter_map(|(control, holders)| {
                (holders.remove(id) && holders.is_empty()).then(|| control.clone())
            })
            .collect();
        self.pending_releases.extend(held);
    }

    /// The control catalog, once the session's controls are connected.
    fn catalog(&mut self, session: &Session) -> Result<Option<String>, String> {
        if self.catalog.is_none() && session.control_state().is_ok() {
            let firmware = identity(session, "firmware_id");
            let selection = fujimod_catalog::reference::ReferenceCatalog::bundled()?
                .resolve_firmware(&firmware)?;
            let controls = selection
                .physical_controls
                .ok_or_else(|| format!("{} has no physical controls catalog", selection.body.id))?;
            self.catalog = Some(
                Event::Catalog {
                    configuration: identity(session, "configuration_id"),
                    model: selection.body.id.to_uppercase(),
                    body: selection.body.id,
                    firmware,
                    controls,
                }
                .json()?,
            );
        }
        Ok(self.catalog.clone())
    }

    /// Apply the controllers' pending commands to `run` and send them the
    /// control state.
    pub fn service(&mut self, run: &mut dyn Run) -> Result<(), String> {
        while let Ok(event) = self.room.events.try_recv() {
            self.event(event);
        }
        for control in std::mem::take(&mut self.pending_releases) {
            run.session_mut().contact_input(&control, None, true)?;
        }
        for (id, mut socket) in std::mem::take(&mut self.joining) {
            match socket.try_receive() {
                None => self.joining.push((id, socket)),
                Some(Ok(first)) => self.admit(run, id, socket, first)?,
                Some(Err(_)) => {}
            }
        }
        if let Some(usb) = &mut self.usb {
            usb.service(run);
        }
        let mut gone = Vec::new();
        for index in 0..self.controllers.len() {
            for _ in 0..MAX_MESSAGES_PER_TICK {
                match self.controllers[index].socket.try_receive() {
                    None => break,
                    Some(Ok(bytes)) => {
                        if let Some(event) = self.receive(run, index, &bytes) {
                            self.send(index, event);
                        }
                    }
                    Some(Err(_)) => {
                        gone.push(self.controllers[index].id.clone());
                        break;
                    }
                }
            }
        }
        for id in gone {
            self.leave(&id);
        }
        for control in std::mem::take(&mut self.pending_releases) {
            run.session_mut().contact_input(&control, None, true)?;
        }
        self.publish_state(run);
        Ok(())
    }

    /// Keep the newest of `frames` and encode it for each controller whose
    /// track has sent the previous frame.
    pub fn show(&mut self, frames: &[Frame]) -> Result<(), String> {
        if let Some(frame) = frames.iter().max_by_key(|frame| frame.sequence)
            && self.latest.as_ref().is_none_or(|latest| {
                !Arc::ptr_eq(&latest.rgba, &frame.rgba)
                    && (latest.output != frame.output
                        || latest.sequence != frame.sequence
                        || latest.rgba != frame.rgba)
            })
        {
            self.latest = Some(frame.clone());
            self.sequence += 1;
        }
        let Some(frame) = &self.latest else {
            return Ok(());
        };
        for controller in &mut self.controllers {
            let Some(video) = &mut controller.video else {
                continue;
            };
            if video.sent == self.sequence {
                continue;
            }
            if let Ok(mut guard) = video.mailbox.0.lock() {
                guard.pending = Some(frame.clone());
                video.sent = self.sequence;
                video.mailbox.1.notify_one();
            }
        }
        Ok(())
    }

    /// Publish the run's speed and apply its speed limit after a live guest step.
    pub fn finish_step(&mut self, run: &dyn Run) {
        self.publish_metrics(run);
        self.hold_to_real_time(run);
    }

    /// In real time, wait while the guest is ahead of the wall clock, at most a frame.
    fn hold_to_real_time(&mut self, run: &dyn Run) {
        let Some((wall, start)) = self.real_time else {
            return;
        };
        let rate = run.ticks_per_second().max(1) as f64;
        let ahead = run.session().board.now().saturating_sub(start) as f64 / rate
            - wall.elapsed().as_secs_f64();
        if ahead > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(ahead.min(1.0 / 60.0)));
        }
    }

    /// Send each controller the camera's speed against real time.
    pub fn publish_metrics(&mut self, run: &dyn Run) {
        let (now, ticks) = (Instant::now(), run.session().board.now());
        let pace = self.pace.get_or_insert_with(|| Pace {
            started: (now, ticks),
            samples: VecDeque::from([(now, ticks)]),
            published: now,
        });
        if now.duration_since(pace.published) < METRICS_INTERVAL {
            return;
        }
        pace.published = now;
        pace.samples.push_back((now, ticks));
        while pace.samples.len() > 2 && now.duration_since(pace.samples[1].0) >= SPEED_WINDOW {
            pace.samples.pop_front();
        }
        let rate = run.ticks_per_second().max(1) as f64;
        let ratio = |(wall, guest): (Instant, u64)| {
            let elapsed = now.duration_since(wall).as_secs_f64();
            if elapsed > 0.0 {
                ticks.saturating_sub(guest) as f64 / rate / elapsed
            } else {
                0.0
            }
        };
        let event = Event::Metrics {
            guest_ticks: ticks,
            virtual_seconds: ticks.saturating_sub(pace.started.1) as f64 / rate,
            wall_seconds: now.duration_since(pace.started.0).as_secs_f64(),
            speed: ratio(pace.samples[0]),
            average_speed: ratio(pace.started),
        };
        let Ok(text) = event.json() else { return };
        for index in 0..self.controllers.len() {
            self.send_text(index, text.clone());
        }
    }

    fn publish_state(&mut self, run: &dyn Run) {
        let session = run.session();
        let catalog = match self.catalog(session) {
            Ok(Some(catalog)) => catalog,
            Ok(None) => return,
            Err(err) => {
                static LAST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
                if let Ok(mut guard) = LAST.lock() {
                    if guard.as_deref() != Some(err.as_str()) {
                        eprintln!("[emulator-gui] catalog error: {err}");
                        *guard = Some(err);
                    }
                }
                return;
            }
        };
        let Ok(mut state) = session.control_state() else {
            return;
        };
        if run.has_aperture_ring() {
            if !state
                .inputs
                .iter()
                .any(|input| input.id == APERTURE_RING_ID)
            {
                state.inputs.push(aperture_ring_control());
            }
            state
                .positions
                .insert(APERTURE_RING_ID.to_owned(), self.aperture_ring.clone());
        }
        if run.has_xp4_power_switch() {
            if let Some(existing) = state
                .inputs
                .iter_mut()
                .find(|input| input.id == POWER_SWITCH_ID)
            {
                if !existing.supported {
                    *existing = power_switch_control();
                }
            } else {
                state.inputs.push(power_switch_control());
            }
            state.positions.insert(
                POWER_SWITCH_ID.to_owned(),
                if self.power_switch_on { "ON" } else { "OFF" }.to_owned(),
            );
        }
        let powered_off = session.powered_off() || session.board.is_powered_off();
        let Ok(serialized) = (Event::State {
            powered_on: !powered_off,
            powered_off,
            inputs: state.inputs,
            positions: state.positions,
        })
        .json() else {
            return;
        };
        for index in 0..self.controllers.len() {
            if !self.controllers[index].catalog_sent {
                self.send_text(index, catalog.clone());
                self.controllers[index].catalog_sent = true;
            }
            if self.controllers[index].last_state.as_deref() != Some(&serialized) {
                self.send_text(index, serialized.clone());
                self.controllers[index].last_state = Some(serialized.clone());
            }
        }
    }

    fn receive(&mut self, run: &mut dyn Run, index: usize, bytes: &[u8]) -> Option<Event> {
        let request = match serde_json::from_slice(bytes) {
            Ok(request) => request,
            Err(error) => return Some(Event::error(None, error.to_string())),
        };
        let (serial, action, args) = match request {
            Request::Hello => {
                self.publish_state(run);
                return None;
            }
            Request::Rpc {
                serial,
                action,
                args,
            } => (serial, action, args),
        };
        let id = self.controllers[index].id.clone();
        // Input log (local): every GUI control action with guest time, as a line that can be
        // replayed into an action list. Grep run.log for "FUJIMOD gui input".
        if matches!(
            action.as_str(),
            "press" | "release" | "rotate" | "set_position" | "touch"
        ) {
            let rate = u128::from(run.ticks_per_second().max(1));
            let t_ms = u128::from(run.session().board.now()) * 1000 / rate;
            eprintln!("FUJIMOD gui input t_ms={t_ms} {action} {args}");
        }
        Some(
            command_args(args)
                .and_then(|args| self.command(run, &id, &action, args))
                .map(|value| Event::reply(serial, value))
                .unwrap_or_else(|error| Event::error(Some(serial), error)),
        )
    }

    fn send(&mut self, index: usize, event: Event) {
        if let Ok(text) = event.json() {
            self.send_text(index, text);
        }
    }

    fn send_text(&mut self, index: usize, text: String) {
        // A controller that has gone is dropped by the next service.
        let _ =
            futures_lite::future::block_on(self.controllers[index].socket.send(text.into_bytes()));
    }

    /// One controller's command. A button is pressed while any controller
    /// holds it; a dial or switch takes the most recent position.
    fn command(
        &mut self,
        run: &mut dyn Run,
        controller: &str,
        action: &str,
        args: Value,
    ) -> Result<Value, String> {
        match action {
            "boot" => {
                let mut state = run.session().control_state()?;
                if run.has_aperture_ring()
                    && !state
                        .inputs
                        .iter()
                        .any(|input| input.id == APERTURE_RING_ID)
                {
                    state.inputs.push(aperture_ring_control());
                }
                if run.has_xp4_power_switch() {
                    if let Some(existing) = state
                        .inputs
                        .iter_mut()
                        .find(|input| input.id == POWER_SWITCH_ID)
                    {
                        if !existing.supported {
                            *existing = power_switch_control();
                        }
                    } else {
                        state.inputs.push(power_switch_control());
                    }
                }
                serde_json::to_value(state.inputs).map_err(|error| error.to_string())
            }
            "press" => {
                let id = string(&args, "id")?;
                let stage = args.get("stage").and_then(Value::as_str);
                let holders = self.holds.entry(id.to_owned()).or_default();
                // A staged press (half, then full) always reaches the session.
                if holders.is_empty() || stage.is_some() {
                    run.session_mut().contact_input(id, stage, false)?;
                }
                holders.insert(controller.to_owned());
                Ok(Value::Null)
            }
            "release" => {
                let id = string(&args, "id")?;
                let holders = self.holds.entry(id.to_owned()).or_default();
                holders.remove(controller);
                if holders.is_empty() {
                    self.holds.remove(id);
                    run.session_mut().contact_input(id, None, true)?;
                }
                Ok(Value::Null)
            }
            "set_position" => {
                let id = string(&args, "id")?;
                let position = string(&args, "position")?;
                if id == APERTURE_RING_ID && run.has_aperture_ring() {
                    let idx = aperture_ring_index(position)?;
                    run.set_aperture_ring(idx)?;
                    self.aperture_ring = APERTURE_RING_STOPS[idx as usize].to_owned();
                    return Ok(Value::Null);
                }
                if id == POWER_SWITCH_ID && run.has_xp4_power_switch() {
                    let on = match position {
                        "ON" => true,
                        "OFF" => false,
                        other => return Err(format!("unknown power_switch position '{other}'")),
                    };
                    if on && run.session().board.is_powered_off() {
                        self.restart_session(run)?;
                        return Ok(Value::Null);
                    }
                    run.set_xp4_power_switch(on)?;
                    self.power_switch_on = on;
                    return Ok(Value::Null);
                }
                run.session_mut().set_position(id, position)?;
                Ok(Value::Null)
            }
            "rotate" => {
                let steps = i32::try_from(integer(&args, "steps")?)
                    .map_err(|_| "rotate steps exceed i32".to_owned())?;
                let session = run.session_mut();
                let (node, edges) = session.rotation(string(&args, "id")?, steps)?;
                session.rotate_edges(&node, edges)?;
                Ok(Value::Null)
            }
            "touch" => {
                let x = u16::try_from(integer(&args, "x")?)
                    .map_err(|_| "touch x exceeds 16 bits".to_owned())?;
                let y = u16::try_from(integer(&args, "y")?)
                    .map_err(|_| "touch y exceeds 16 bits".to_owned())?;
                let session = run.session_mut();
                let (node, script) =
                    session.touch_input(string(&args, "id")?, string(&args, "phase")?, x, y)?;
                session.touch(&node, &script)?;
                Ok(Value::Null)
            }
            "real_time" => {
                let on = args
                    .get("on")
                    .and_then(Value::as_bool)
                    .ok_or("on must be a boolean")?;
                self.real_time = on.then(|| (Instant::now(), run.session().board.now()));
                Ok(Value::Null)
            }
            "power" => {
                let on = args
                    .get("on")
                    .and_then(Value::as_bool)
                    .ok_or("on must be a boolean")?;
                if on && run.session().board.is_powered_off() {
                    self.restart_session(run)?;
                }
                Ok(Value::Null)
            }
            "power_cycle" => {
                self.restart_session(run)?;
                Ok(Value::Null)
            }
            "close" => Ok(Value::Null),
            other => Err(format!("unknown native command: {other}")),
        }
    }

    fn restart_session(&mut self, run: &mut dyn Run) -> Result<(), String> {
        let saved_positions = run
            .session()
            .control_state()
            .ok()
            .map(|state| state.positions);
        let saved_aperture = self.aperture_ring.clone();
        run.power_cycle()?;
        self.holds.clear();
        self.pending_releases.clear();
        self.pace = None;
        self.real_time = None;
        self.power_switch_on = true;
        if run.has_aperture_ring()
            && let Ok(idx) = aperture_ring_index(&saved_aperture)
            && run.set_aperture_ring(idx).is_ok()
        {
            self.aperture_ring = saved_aperture;
        } else {
            self.aperture_ring = APERTURE_RING_STOPS[0].to_owned();
        }
        if let Some(positions) = saved_positions {
            for (id, pos) in positions {
                if id != POWER_SWITCH_ID && id != APERTURE_RING_ID {
                    let _ = run.session_mut().set_position(&id, &pos);
                }
            }
        }
        // Clear the stale pre-power-off display (e.g. "SENSOR CLEANING") immediately
        // by pushing a blank black frame while the rebooted camera initializes LCDC.
        let (output, width, height) = self
            .latest
            .as_ref()
            .map(|frame| (frame.output, frame.width, frame.height))
            .unwrap_or((0, 720, 480));
        let mut black = vec![0u8; (width as usize) * (height as usize) * 4];
        for px in black.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let blank = Frame {
            output,
            sequence: 0,
            width,
            height,
            rgba: Arc::from(black),
        };
        self.latest = Some(blank.clone());
        self.sequence += 1;
        for controller in &mut self.controllers {
            controller.last_state = None;
            if let Some(video) = &mut controller.video
                && let Ok(mut guard) = video.mailbox.0.lock()
            {
                guard.pending = Some(blank.clone());
                video.sent = self.sequence;
                video.mailbox.1.notify_one();
            }
        }
        Ok(())
    }
}

fn string<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} must be a string"))
}

fn integer(args: &Value, key: &str) -> Result<i64, String> {
    args.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("{key} must be an integer"))
}

/// Screen content at a fixed bitrate: Constrained Baseline, no B-frames, and
/// keyframes only when the viewer forces them.
fn encoder() -> Result<Encoder, String> {
    Encoder::with_api_config(
        openh264::OpenH264API::from_source(),
        EncoderConfig::new()
            .profile(Profile::Baseline)
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(VIDEO_BITS_PER_SECOND))
            .max_frame_rate(FrameRate::from_hz(60.0))
            .intra_frame_period(IntraFramePeriod::from_num_frames(u32::MAX))
            .skip_frames(false),
    )
    .map_err(|error| error.to_string())
}

/// Encode one image; H.264 needs even dimensions, so an odd edge row or
/// column is left out.
fn encode(encoder: &mut Encoder, frame: &Frame) -> Result<Vec<u8>, String> {
    let (width, height) = (frame.width as usize & !1, frame.height as usize & !1);
    let stride = frame.width as usize * 4;
    let rgba: std::borrow::Cow<'_, [u8]> = if width * 4 == stride {
        std::borrow::Cow::Borrowed(&frame.rgba[..stride * height])
    } else {
        std::borrow::Cow::Owned(
            frame
                .rgba
                .chunks_exact(stride)
                .take(height)
                .flat_map(|row| &row[..width * 4])
                .copied()
                .collect(),
        )
    };
    let yuv = YUVBuffer::from_rgb_source(RgbaSliceU8::new(&rgba, (width, height)));
    let stream = encoder.encode(&yuv).map_err(|error| error.to_string())?;
    Ok(stream.to_vec())
}
