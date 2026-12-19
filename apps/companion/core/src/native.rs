//! Ownership and allocation for the standard Crux Bridge. No application decisions here.
use crate::{Companion, Shell, Transfers, browse, receiver, stage, transfer::Callback};
use crux_core::{
    Core,
    bridge::{Bridge, EffectId},
};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

pub struct Runtime {
    pub bridge: Bridge<Companion>,
    pub(crate) transfers: Arc<Transfers>,
}
impl Runtime {
    pub fn new(studio: bool) -> Self {
        let transfers = Arc::new(Transfers::default());
        let companion = Companion::new(transfers.clone(), studio);
        let model = companion.initial();
        let core = Core::new_with(companion, model);
        Self {
            bridge: Bridge::new(core),
            transfers,
        }
    }
}
#[repr(C)]
pub struct Bytes {
    data: *mut u8,
    length: usize,
}
fn output(f: impl FnOnce(&mut Vec<u8>) -> Result<(), crux_core::bridge::BridgeError>) -> Bytes {
    let mut bytes = vec![];
    if f(&mut bytes).is_err() {
        return Bytes {
            data: std::ptr::null_mut(),
            length: 0,
        };
    }
    let length = bytes.len();
    Bytes {
        data: Box::into_raw(bytes.into_boxed_slice()).cast(),
        length,
    }
}
// Call on a worker. The shell owns the returned name or error through fm_release.
#[unsafe(no_mangle)]
extern "C" fn fm_check_remote(wifi: u32, reply: &mut Bytes) -> bool {
    let result = crate::camera_remote::check(wifi.into());
    let ok = result.is_ok();
    *reply = output(|out| {
        *out = result.unwrap_or_else(|message| message).into_bytes();
        Ok(())
    });
    ok
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn fm_new(studio: bool) -> *mut Runtime {
    Box::into_raw(Box::new(Runtime::new(studio)))
}
// The host provides the system-purgeable directory once, before starting the receiver.
#[unsafe(no_mangle)]
unsafe extern "C" fn fm_thumbnail_folder(app: &Runtime, folder: *const c_char) {
    let path = unsafe { CStr::from_ptr(folder) }
        .to_string_lossy()
        .into_owned();
    let _ = app.transfers.thumbnail_folder.set(path.into());
}
// The native owner keeps each buffer live for the call and releases each returned allocation once.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fm_free(app: *mut Runtime) {
    drop(unsafe { Box::from_raw(app) })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fm_release(bytes: Bytes) {
    if !bytes.data.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(bytes.data, bytes.length)) })
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fm_update(app: &Runtime, data: *const u8, len: usize) -> Bytes {
    output(|out| {
        app.bridge
            .update(unsafe { std::slice::from_raw_parts(data, len) }, out)
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fm_resolve(app: &Runtime, id: u32, data: *const u8, len: usize) -> Bytes {
    output(|out| {
        app.bridge.resolve(
            EffectId(id),
            unsafe { std::slice::from_raw_parts(data, len) },
            out,
        )
    })
}
#[unsafe(no_mangle)]
extern "C" fn fm_view(app: &Runtime) -> Bytes {
    output(|out| app.bridge.view(out))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn fm_restore_history(
    app: &Runtime,
    folder: *const c_char,
    retry: *const c_char,
    exists: extern "C" fn(*const c_char) -> bool,
) {
    let path = unsafe { CStr::from_ptr(folder) }.to_string_lossy();
    let retry = (!retry.is_null()).then(|| unsafe { CStr::from_ptr(retry) }.to_string_lossy());
    stage::restore(
        &app.transfers,
        std::path::Path::new(path.as_ref()),
        retry.as_deref(),
        |id| CString::new(id).is_ok_and(|s| exists(s.as_ptr())),
    );
}

pub(crate) struct Receiver {
    loopback_port: Option<u16>,
    #[cfg(unix)]
    wake: Option<(
        std::os::unix::net::UnixStream,
        std::os::unix::net::UnixStream,
    )>,
    stopped: AtomicBool,
    send: mpsc::SyncSender<browse::Action>,
    actions: Mutex<browse::Actions>,
}
#[unsafe(no_mangle)]
pub(crate) extern "C" fn fm_receiver_new(loopback_port: u16) -> *mut Receiver {
    let (send, actions) = mpsc::sync_channel(64);
    Box::into_raw(Box::new(Receiver {
        loopback_port: (loopback_port != 0).then_some(loopback_port),
        #[cfg(unix)]
        wake: std::os::unix::net::UnixStream::pair().ok(),
        stopped: AtomicBool::new(false),
        send,
        actions: Mutex::new(actions),
    }))
}
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fm_gallery_action(
    handle: &Receiver,
    data: *const u8,
    len: usize,
) -> bool {
    bincode::deserialize(unsafe { std::slice::from_raw_parts(data, len) })
        .is_ok_and(|a| handle.send.try_send(a).is_ok())
}
#[unsafe(no_mangle)]
pub(crate) extern "C" fn fm_receiver_stop(handle: &Receiver) {
    handle.stopped.store(true, Ordering::Release);
    // The token is single-use. EOF wakes the listener even if stop races
    // the start of poll. The worker retains ownership of its TCP socket.
    #[cfg(unix)]
    if let Some((writer, _)) = &handle.wake {
        let _ = writer.shutdown(std::net::Shutdown::Write);
    }
}
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fm_receiver_free(handle: *mut Receiver) {
    drop(unsafe { Box::from_raw(handle) })
}

// The receiver owns the borrowed C strings, GUID (16 bytes), optional key (32 bytes)
// and context for this blocking call. No credential passes through the Crux model.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fm_receive(
    app: &Runtime,
    handle: &Receiver,
    folder: *const c_char,
    name: *const c_char,
    camera: *const c_char,
    guid: *const [u8; 16],
    key: *const [u8; 32],
    address: *const c_char,
    trace: bool,
    context: *mut c_void,
    callback: Callback,
) {
    let shell = Shell {
        context,
        callback,
        core: &app.transfers,
        canceled: &handle.stopped,
    };
    let text = |s| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned();
    let opts = receiver::Options {
        folder: text(folder).into(),
        name: text(name),
        camera: (!camera.is_null()).then(|| text(camera)),
        guid: unsafe { *guid },
        live_key: unsafe { key.as_ref() }.copied(),
        loopback_port: handle.loopback_port,
        direct: (!address.is_null()).then(|| text(address)),
        trace,
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        receiver::run(
            opts,
            &shell,
            &handle.actions.lock().unwrap(),
            #[cfg(unix)]
            handle.wake.as_ref().map(|(_, read)| read),
        )
    }));
    match outcome {
        Ok(Err(e)) if !shell.stopped() => shell.event(crate::Event::Failed(e.to_string())),
        Err(_) => shell.event(crate::Event::Failed("Receiver stopped unexpectedly".into())),
        _ => (),
    }
}
#[unsafe(no_mangle)]
extern "C" fn fm_closest(app: &Runtime, time: f64) -> Bytes {
    let Some(value) = app.transfers.closest(time) else {
        return Bytes {
            data: std::ptr::null_mut(),
            length: 0,
        };
    };
    output(|out| {
        *out = bincode::serialize(&value).unwrap();
        Ok(())
    })
}

#[cfg(test)]
#[path = "loopback.rs"]
mod loopback;
