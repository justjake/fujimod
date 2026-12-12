//! One Crux application for the process. Each receiver borrows it until its worker exits.
mod app;
#[cfg(feature = "jvm")]
mod jvm;
mod pairing;
mod presentation;
mod recipes;
use app::{Input, Model, Operations};
use presentation::AppView;
mod browse;
mod receiver;
mod shooting;
mod stage;

use crux_core::{
    App, Command, Core,
    macros::effect,
    render::{self, RenderOperation},
};
use fujimod_fuji_wireless::import::Progress;
use serde::Serialize;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct View {
    phase: Phase,
    camera: String,
    saved: u32,
    total: u32,
    fraction: f64,
    error: String,
    choose: bool,
    gallery: Option<browse::Gallery>,
}

#[derive(Default, Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    #[default]
    Idle,
    Listening,
    Registering,
    Registered,
    Connecting,
    Browsing,
    Importing,
    Complete,
    Failed,
}

enum Event {
    Input(Input),
    Listen(bool),
    Registered(String),
    Connecting(String),
    Browse(browse::Event),
    Transfer(Progress),
    Finished(Progress),
    Failed(String),
}

#[effect]
enum Effect {
    Render(RenderOperation),
    Platform(Operations),
}

#[derive(Default)]
struct Companion;
impl App for Companion {
    type Model = Model;
    type Event = Event;
    type ViewModel = AppView;
    type Effect = Effect;

    fn update(&self, event: Event, model: &mut Model) -> Command<Effect, Event> {
        let mut operations = Vec::new();
        match event {
            Event::Input(input) => model.update(input, &mut operations),
            event => model.receiver(event),
        }
        if operations.is_empty() {
            render::render()
        } else {
            Command::notify_shell(Operations(operations))
                .build()
                .and(render::render())
        }
    }
    fn view(&self, model: &Model) -> AppView {
        model.view()
    }
}

impl View {
    fn receive(&mut self, event: Event) {
        let model = self;
        match event {
            Event::Input(_) => unreachable!("application input"),
            Event::Listen(register) => {
                *model = View {
                    phase: if register {
                        Phase::Registering
                    } else {
                        Phase::Listening
                    },
                    ..View::default()
                };
            }
            Event::Registered(camera) => {
                model.camera = camera;
                model.phase = Phase::Registered;
            }
            Event::Connecting(camera) => {
                *model = View {
                    choose: model.choose,
                    ..Default::default()
                };
                model.camera = camera;
                model.phase = Phase::Connecting;
            }
            Event::Browse(event) => browse::update(model, event),
            Event::Transfer(p) => {
                model.gallery = None;
                model.phase = Phase::Importing;
                model.total = p.total;
                model.saved = p.saved;
                let part = if p.size == 0 || p.bytes == p.size {
                    0.0
                } else {
                    f64::from(p.bytes) / f64::from(p.size)
                };
                model.fraction = model
                    .fraction
                    .max((f64::from(p.saved) + part) / f64::from(p.total.max(1)))
                    .min(1.0);
            }
            Event::Finished(p) => {
                model.gallery = None;
                model.choose = false;
                model.phase = Phase::Complete;
                model.saved = p.saved;
                model.total = p.total;
                model.fraction = 1.0;
            }
            Event::Failed(error) => {
                model.gallery = None;
                model.choose = false;
                model.phase = Phase::Failed;
                model.error = error;
            }
        }
    }
}

/// Keep processing and projecting a single frame atomic across platform and SDK threads.
/// Native callbacks always run after releasing the lock.
#[derive(Default)]
pub struct Application {
    core: std::sync::Mutex<Core<Companion>>,
    // Never hold the Crux lock across a platform callback. A concurrent
    // restore must not inspect an in-flight Photos transaction.
    journal: std::sync::Mutex<()>,
}

impl Application {
    fn dispatch(&self, event: Event) -> Frame {
        let core = self.core.lock().expect("application event");
        let mut effects = Vec::new();
        for effect in core.process_event(event) {
            if let Effect::Platform(request) = effect {
                effects.extend(request.operation.0);
            }
        }
        Frame {
            view: core.view(),
            effects,
        }
    }
    fn receiver(&self) -> View {
        self.core.lock().expect("receiver snapshot").view().receiver
    }
}

#[derive(Serialize)]
struct Frame {
    view: AppView,
    effects: Vec<app::Operation>,
}

#[unsafe(no_mangle)]
pub extern "C" fn fm_app_new() -> *mut Application {
    Box::into_raw(Box::default())
}

/// # Safety
/// Release once after all events and workers have returned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_app_free(app: *mut Application) {
    drop(unsafe { Box::from_raw(app) });
}

/// # Safety
/// Keep app and NUL-terminated event live for this call. Free a non-null result with fm_frame_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_dispatch(
    app: *const Application,
    event: *const c_char,
    history_version: u64,
) -> *mut c_char {
    let bytes = unsafe { CStr::from_ptr(event) }.to_bytes();
    unsafe { &*app }
        .dispatch_json(bytes, history_version)
        .ok()
        .and_then(|v| CString::new(v).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

impl Application {
    fn dispatch_json(&self, bytes: &[u8], history_version: u64) -> serde_json::Result<Vec<u8>> {
        let input = serde_json::from_slice(bytes)?;
        // Do not re-encode the library on each location fix or progress tick.
        let matching = matches!(input, Input::Match { .. });
        let mut frame = self.dispatch(Event::Input(input));
        if matching || history_version == frame.view.history_version {
            frame.view.receipts = None;
        }
        serde_json::to_vec(&frame)
    }
}

/// # Safety
/// Pass the result of fm_dispatch exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_frame_free(frame: *mut c_char) {
    drop(unsafe { CString::from_raw(frame) });
}

pub use stage::Publication;

/// Persist the proposed system-library identifier before submitting the asset.
/// The synchronous platform callback returns true only after the save commits.
///
/// # Safety
/// Pass the current callback's exclusive publication and a live NUL-terminated
/// identifier. Finish before the callback returns. Never retain either pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_prepare_photo(
    out: *mut Publication,
    asset: *const c_char,
    tagged: bool,
) -> bool {
    if out.is_null() || asset.is_null() {
        return false;
    }
    let Ok(id) = unsafe { CStr::from_ptr(asset) }.to_str() else {
        return false;
    };
    unsafe { &mut *out }.prepare(id, tagged).is_ok()
}

/// # Safety
/// Keep app, folder and any retry token live for the synchronous call. The
/// platform probe only borrows its identifier during the call. Run off the UI thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_restore_history(
    app: *const Application,
    folder: *const c_char,
    retry: *const c_char,
    exists: extern "C" fn(*const c_char) -> bool,
) {
    let Ok(path) = unsafe { CStr::from_ptr(folder) }.to_str() else {
        return;
    };
    let retry = if retry.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(retry) }.to_str().ok()
    };
    let app = unsafe { &*app };
    stage::restore(app, std::path::Path::new(path), retry, |id| {
        CString::new(id).is_ok_and(|value| exists(value.as_ptr()))
    });
}

type Callback = extern "C" fn(*mut c_void, *const c_char, *mut Publication) -> bool;

struct Shell<'a> {
    context: *mut c_void,
    callback: Callback,
    core: &'a Application,
    canceled: &'a AtomicBool,
}

impl Shell<'_> {
    fn emit(&self, value: impl Serialize, publication: *mut Publication) -> bool {
        let Ok(json) = serde_json::to_string(&value) else {
            return false;
        };
        let Ok(message) = CString::new(json) else {
            return false;
        };
        (self.callback)(self.context, message.as_ptr(), publication)
    }
    fn event(&self, event: Event) {
        let frame = self.core.dispatch(event);
        debug_assert!(
            frame.effects.is_empty(),
            "worker events only invalidate the view"
        );
        self.emit(frame.view.receiver, std::ptr::null_mut());
    }
    fn stopped(&self) -> bool {
        self.canceled.load(Ordering::Acquire)
    }
}

pub struct Receiver {
    stopped: AtomicBool,
    send: std::sync::mpsc::SyncSender<browse::Action>,
    actions: std::sync::Mutex<std::sync::mpsc::Receiver<browse::Action>>,
}

#[unsafe(no_mangle)]
pub extern "C" fn fm_receiver_new() -> *mut Receiver {
    let (send, actions) = std::sync::mpsc::sync_channel(64);
    Box::into_raw(Box::new(Receiver {
        stopped: AtomicBool::new(false),
        send,
        actions: std::sync::Mutex::new(actions),
    }))
}

/// # Safety
/// The handle and the NUL-terminated JSON action must remain live for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_gallery_action(handle: *const Receiver, json: *const c_char) -> bool {
    let Ok(action) = serde_json::from_slice(unsafe { CStr::from_ptr(json) }.to_bytes()) else {
        return false;
    };
    unsafe { &*handle }.send.try_send(action).is_ok()
}

/// # Safety
/// The handle must be live until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_receiver_stop(handle: *const Receiver) {
    unsafe { &*handle }.stopped.store(true, Ordering::Release);
}

/// # Safety
/// Release once after the worker and any stop calls have returned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_receiver_free(handle: *mut Receiver) {
    drop(unsafe { Box::from_raw(handle) });
}

/// # Safety
/// The caller keeps the app, handle, callback, context and UTF-8 JSON live for this
/// call. Callback arguments are borrowed only for the duration of the callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_receive(
    app: *const Application,
    handle: *const Receiver,
    options: *const c_char,
    context: *mut c_void,
    callback: Callback,
) {
    let receiver = unsafe { &*handle };
    let shell = Shell {
        context,
        callback,
        core: unsafe { &*app },
        canceled: &receiver.stopped,
    };
    let input = unsafe { CStr::from_ptr(options) }.to_bytes();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        receiver::run(
            serde_json::from_slice(input)?,
            &shell,
            &receiver.actions.lock().expect("one receiver worker"),
        )
    }));
    match outcome {
        Ok(Ok(())) => (),
        Ok(Err(e)) if !shell.stopped() => shell.event(Event::Failed(e.to_string())),
        Err(_) => shell.event(Event::Failed("Receiver stopped unexpectedly".into())),
        _ => (),
    }
}
