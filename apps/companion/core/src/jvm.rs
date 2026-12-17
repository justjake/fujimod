//! JNI only owns the Crux handle and copies byte arrays. Calls are serialized by CompanionCore.
use crate::native::Runtime;
use crux_core::bridge::{BridgeError, EffectId};
use jni::{
    JNIEnv,
    objects::{JByteArray, JObject},
    sys::{jboolean, jbyteArray, jint, jlong},
};

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_createNative(
    _: JNIEnv,
    _: JObject,
    studio: jboolean,
) -> jlong {
    Box::into_raw(Box::new(Runtime::new(studio != 0))) as jlong
}
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_com_fujimod_companion_CompanionCore_dropNative(
    _: JNIEnv,
    _: JObject,
    handle: jlong,
) {
    // SAFETY: the owner consumes the one live handle under its monitor.
    unsafe { drop(Box::from_raw(handle as *mut Runtime)) }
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
