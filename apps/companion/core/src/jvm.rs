//! Thin JNI transport. A private JVM method owns the handle. CompanionCore
//! serializes dispatch and close on its monitor, including exception paths.
use crate::Application;
use jni::{
    JNIEnv,
    objects::{JByteArray, JObject},
    sys::{jbyteArray, jlong},
};

#[unsafe(no_mangle)]
extern "system" fn Java_com_fujimod_companion_CompanionCore_createNative(
    _: JNIEnv,
    _: JObject,
) -> jlong {
    Box::into_raw(Box::<Application>::default()) as jlong
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_com_fujimod_companion_CompanionCore_dropNative(
    _: JNIEnv,
    _: JObject,
    handle: jlong,
) {
    // SAFETY: close takes the only live handle once, under the same monitor.
    unsafe { drop(Box::from_raw(handle as *mut Application)) }
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_com_fujimod_companion_CompanionCore_dispatchNative(
    mut env: JNIEnv,
    _: JObject,
    handle: jlong,
    bytes: JByteArray,
    revision: jlong,
) -> jbyteArray {
    // Byte arrays preserve UTF-8, including characters outside the BMP.
    let Ok(input) = env.convert_byte_array(bytes) else {
        return std::ptr::null_mut();
    };
    // SAFETY: the caller checked that the core is open and holds its monitor.
    let app = unsafe { &*(handle as *const Application) };
    match app.dispatch_json(&input, revision as u64) {
        Ok(result) => env
            .byte_array_from_slice(&result)
            .map_or(std::ptr::null_mut(), |data| data.into_raw()),
        Err(_) => {
            let _ = env.throw_new(
                "java/lang/IllegalArgumentException",
                "Invalid companion event",
            );
            std::ptr::null_mut()
        }
    }
}
