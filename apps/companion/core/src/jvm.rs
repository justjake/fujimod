//! CompanionCore serializes Crux calls and pins the runtime during blocking work.
//! The callback borrows this JNI frame on the calling thread for fm_receive only.
use crate::{
    Publication, fm_prepare_photo,
    native::{self, Receiver, Runtime},
    stage,
};
use crux_core::bridge::{BridgeError, EffectId};
use jni::{
    JNIEnv,
    objects::{JByteArray, JObject, JString, JValue},
    sys::{jboolean, jbyteArray, jdouble, jint, jlong},
};
use std::{
    cell::{Cell, RefCell},
    ffi::{CString, c_void},
    ptr,
};

// Neither credentials nor QR pixels are Crux messages. They cross this synchronous
// boundary only during pairing and never become part of a view or diagnostic.
#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_pairingIdentity(
    mut env: JNIEnv,
    _: JObject,
    key: JByteArray,
) -> jni::sys::jstring {
    let key: Option<[u8; 32]> = env
        .convert_byte_array(key)
        .ok()
        .and_then(|k| k.try_into().ok());
    let Some(key) = key.filter(|k| k != &[0; 32]) else {
        let _ = env.throw_new("java/lang/IllegalArgumentException", "Invalid pairing key");
        return ptr::null_mut();
    };
    env.new_string(crate::pairing::identity(&key))
        .map_or(ptr::null_mut(), |s| s.into_raw())
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_pairingQr(
    env: JNIEnv,
    _: JObject,
    ssid: JByteArray,
    password: JByteArray,
    key: JByteArray,
    output: JByteArray,
) -> jint {
    let Ok(name) = env.convert_byte_array(ssid) else {
        return -1;
    };
    let Ok(password) = env.convert_byte_array(password) else {
        return -2;
    };
    let Some(key) = env
        .convert_byte_array(key)
        .ok()
        .and_then(|k| k.try_into().ok())
    else {
        return -3;
    };
    let mut pixels = vec![0u8; 128 * 128];
    let side = match crate::pairing::render(&name, &password, &key, &mut pixels) {
        Ok(n) => n,
        Err(code) => return code,
    };
    let count = side * side;
    if env.get_array_length(&output).unwrap_or_default() < count {
        return -3;
    }
    let signed: Vec<i8> = pixels[..count as usize].iter().map(|&b| b as i8).collect();
    if env.set_byte_array_region(output, 0, &signed).is_err() {
        return -3;
    }
    side
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_createNative(
    _: JNIEnv,
    _: JObject,
    studio: jboolean,
) -> jlong {
    native::fm_new(studio != 0) as jlong
}
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_com_fujimod_companion_CompanionCore_dropNative(
    _: JNIEnv,
    _: JObject,
    handle: jlong,
) {
    // SAFETY: the owner consumes the one live handle under its monitor.
    unsafe { native::fm_free(handle as *mut Runtime) }
}
fn call(
    mut env: JNIEnv,
    handle: jlong,
    dispatch: impl FnOnce(&Runtime, &mut Vec<u8>) -> Result<(), BridgeError>,
) -> jbyteArray {
    // SAFETY: the Kotlin monitor excludes close for the duration of the call.
    let app = unsafe { &*(handle as *const Runtime) };
    let mut bytes = Vec::new();
    if let Err(error) = dispatch(app, &mut bytes) {
        let _ = env.throw_new("java/lang/IllegalArgumentException", error.to_string());
        return std::ptr::null_mut();
    }
    env.byte_array_from_slice(&bytes)
        .map_or(std::ptr::null_mut(), |a| a.into_raw())
}
#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_updateNative(
    env: JNIEnv,
    _: JObject,
    handle: jlong,
    bytes: JByteArray,
) -> jbyteArray {
    let Ok(data) = env.convert_byte_array(bytes) else {
        return std::ptr::null_mut();
    };
    call(env, handle, |app, out| app.bridge.update(&data, out))
}
#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_resolveNative(
    env: JNIEnv,
    _: JObject,
    handle: jlong,
    id: jint,
    bytes: JByteArray,
) -> jbyteArray {
    let Ok(data) = env.convert_byte_array(bytes) else {
        return std::ptr::null_mut();
    };
    call(env, handle, |app, out| {
        app.bridge.resolve(EffectId(id as u32), &data, out)
    })
}
#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_viewNative(
    env: JNIEnv,
    _: JObject,
    handle: jlong,
) -> jbyteArray {
    call(env, handle, |app, out| app.bridge.view(out))
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_receiverNative(
    _: JNIEnv,
    _: JObject,
    loopback_port: jint,
) -> jlong {
    native::fm_receiver_new(loopback_port as u16) as jlong
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_stopNative(
    _: JNIEnv,
    _: JObject,
    token: jlong,
) {
    // SAFETY: stop and gallery run under the monitor that guards token release.
    native::fm_receiver_stop(unsafe { &*(token as *const Receiver) });
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_freeReceiverNative(
    _: JNIEnv,
    _: JObject,
    token: jlong,
) {
    // SAFETY: detached once, with no outstanding receive call.
    unsafe { native::fm_receiver_free(token as *mut Receiver) }
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_galleryNative(
    env: JNIEnv,
    _: JObject,
    token: jlong,
    bytes: JByteArray,
) -> jboolean {
    let Ok(data) = env.convert_byte_array(bytes) else {
        return 0;
    };
    // SAFETY: the monitor pins the token and the action is copied before return.
    unsafe { native::fm_gallery_action(&*(token as *const Receiver), data.as_ptr(), data.len()) }
        .into()
}

fn report(env: &mut JNIEnv, error: impl std::fmt::Display) {
    // Never overwrite a Java exception, including one thrown by the publisher.
    if matches!(env.exception_check(), Ok(false)) {
        let _ = env.throw_new("java/lang/IllegalArgumentException", error.to_string());
    }
}

type Input<T> = Result<T, Box<dyn std::error::Error>>;

fn text(env: &mut JNIEnv, value: &JString) -> Input<CString> {
    let string: String = env.get_string(value)?.into();
    CString::new(string).map_err(|_| "Unexpected NUL in string".into())
}

fn optional_text(env: &mut JNIEnv, value: &JString) -> Input<Option<CString>> {
    (!value.is_null()).then(|| text(env, value)).transpose()
}

struct Callback<'local, 'call> {
    env: JNIEnv<'local>,
    sink: JObject<'local>,
    token: &'call Receiver,
    failed: bool,
}

extern "C" fn dispatch(
    context: *mut c_void,
    data: *const u8,
    len: usize,
    publication: *mut Publication,
) -> bool {
    // SAFETY: fm_receive calls serially on this thread with our live stack context.
    let callback = unsafe { &mut *context.cast::<Callback>() };
    if callback.failed {
        return false;
    }
    // Bound local references even if the listener stays up for thousands of photos.
    let result: jni::errors::Result<bool> = callback.env.with_local_frame(8, |env| {
        let (file, handle) = if publication.is_null() {
            (JObject::null(), JObject::null())
        } else {
            // SAFETY: Shell::emit lends a serialized CaptureFile until this returns.
            let bytes = unsafe { std::slice::from_raw_parts(data, len) };
            let file = env.byte_array_from_slice(bytes)?;
            let handle = env.new_object(
                "java/lang/Long",
                "(J)V",
                &[JValue::Long(publication as jlong)],
            )?;
            (file.into(), handle)
        };
        // Use the platform BiPredicate interface so shrinking cannot rename the callback.
        env.call_method(
            &callback.sink,
            "test",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            &[JValue::Object(&file), JValue::Object(&handle)],
        )?
        .z()
    });
    match result {
        Ok(saved) => saved,
        Err(error) => {
            callback.failed = true;
            native::fm_receiver_stop(callback.token);
            report(&mut callback.env, error);
            false
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_receiveNative<'local>(
    mut env: JNIEnv<'local>,
    _: JObject,
    handle: jlong,
    token: jlong,
    folder: JString,
    name: JString,
    camera: JString,
    guid: JByteArray,
    key: JByteArray,
    address: JString,
    trace: jboolean,
    sink: JObject<'local>,
) {
    let inputs = (|| -> Input<_> {
        let guid: [u8; 16] = env
            .convert_byte_array(guid)?
            .try_into()
            .map_err(|_| "Expected a 16-byte GUID")?;
        let key: Option<[u8; 32]> = if key.is_null() {
            None
        } else {
            Some(
                env.convert_byte_array(key)?
                    .try_into()
                    .map_err(|_| "Expected a 32-byte key")?,
            )
        };
        Ok((
            guid,
            key,
            text(&mut env, &folder)?,
            text(&mut env, &name)?,
            optional_text(&mut env, &camera)?,
            optional_text(&mut env, &address)?,
        ))
    })();
    let (guid, key, folder, name, camera, address) = match inputs {
        Ok(values) => values,
        Err(error) => return report(&mut env, error),
    };
    // SAFETY: Kotlin defers freeing both handles until this JNI call returns.
    let token = unsafe { &*(token as *const Receiver) };
    let mut callback = Callback {
        env,
        sink,
        token,
        failed: false,
    };
    // SAFETY: the native worker borrows these inputs and callback synchronously.
    unsafe {
        native::fm_receive(
            &*(handle as *const Runtime),
            token,
            folder.as_ptr(),
            name.as_ptr(),
            camera.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
            &guid,
            key.as_ref().map_or(ptr::null(), ptr::from_ref),
            address.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
            trace != 0,
            ptr::from_mut(&mut callback).cast(),
            dispatch,
        );
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_preparePhotoNative(
    mut env: JNIEnv,
    _: JObject,
    publication: jlong,
    asset: JString,
    tagged: jboolean,
) -> jboolean {
    let asset = match text(&mut env, &asset) {
        Ok(id) => id,
        Err(error) => {
            report(&mut env, error);
            return 0;
        }
    };
    // SAFETY: PhotoPublication permits one call on the callback thread before return.
    unsafe { fm_prepare_photo(publication as *mut Publication, asset.as_ptr(), tagged != 0) }.into()
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_closestNative(
    mut env: JNIEnv,
    _: JObject,
    handle: jlong,
    time: jdouble,
) -> jbyteArray {
    // SAFETY: the core monitor excludes close for this lookup.
    let app = unsafe { &*(handle as *const Runtime) };
    let Some(fix) = app.transfers.closest(time) else {
        return ptr::null_mut();
    };
    match bincode::serialize(&fix) {
        Ok(bytes) => env
            .byte_array_from_slice(&bytes)
            .map_or(ptr::null_mut(), |a| a.into_raw()),
        Err(error) => {
            report(&mut env, error);
            ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_restoreNative(
    mut env: JNIEnv,
    _: JObject,
    handle: jlong,
    folder: JString,
    retry: JString,
    exists: JObject,
) {
    let inputs =
        (|| -> Input<_> { Ok((text(&mut env, &folder)?, optional_text(&mut env, &retry)?)) })();
    let (folder, retry) = match inputs {
        Ok(values) => values,
        Err(error) => return report(&mut env, error),
    };
    // SAFETY: restoring pins the runtime until this call returns.
    let app = unsafe { &*(handle as *const Runtime) };
    let folder = folder.to_string_lossy();
    let path = std::path::Path::new(folder.as_ref());
    let env = RefCell::new(env);
    let failed = Cell::new(false);
    stage::restore(&app.transfers, path, None, |asset| {
        if failed.get() {
            return false;
        }
        let mut env = env.borrow_mut();
        let result: jni::errors::Result<bool> = env.with_local_frame(4, |env| {
            let id = env.new_string(asset)?;
            env.call_method(
                &exists,
                "test",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(&id)],
            )?
            .z()
        });
        result.unwrap_or_else(|error| {
            failed.set(true);
            report(&mut env, error);
            false
        })
    });
    // A failed lookup is never evidence that an interrupted save can be discarded.
    if !failed.get()
        && let Some(token) = retry
    {
        stage::restore(&app.transfers, path, Some(&token.to_string_lossy()), |_| {
            false
        });
    }
}
