//! Portable receiver state and the synchronous shell boundary.
//! The shell owns one Receiver for the lifetime of its worker thread.
mod browse;
mod receiver;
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
}

#[derive(Default)]
struct Companion;
impl App for Companion {
    type Model = View;
    type Event = Event;
    type ViewModel = View;
    type Effect = Effect;

    fn update(&self, event: Event, model: &mut View) -> Command<Effect, Event> {
        match event {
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
        render::render()
    }
    fn view(&self, model: &View) -> View {
        model.clone()
    }
}

type Callback = extern "C" fn(*mut c_void, *const c_char) -> bool;

struct Shell<'a> {
    context: *mut c_void,
    callback: Callback,
    core: Core<Companion>,
    canceled: &'a AtomicBool,
}

impl Shell<'_> {
    fn emit(&self, value: impl Serialize) -> bool {
        let Ok(json) = serde_json::to_string(&value) else {
            return false;
        };
        let Ok(message) = CString::new(json) else {
            return false;
        };
        (self.callback)(self.context, message.as_ptr())
    }
    fn event(&self, event: Event) {
        for Effect::Render(_) in self.core.process_event(event) {
            self.emit(self.core.view());
        }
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
/// The caller keeps the handle, callback, context and UTF-8 JSON live for this
/// call. Callback arguments are borrowed only for the duration of the callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_receive(
    handle: *const Receiver,
    options: *const c_char,
    context: *mut c_void,
    callback: Callback,
) {
    let receiver = unsafe { &*handle };
    let shell = Shell {
        context,
        callback,
        core: Core::new(),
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
