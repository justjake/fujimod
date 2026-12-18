//! Native shells exchange generated Crux events, views and requests.
mod activity;
mod application;
mod cleanup;
mod delivery;
mod timeline;
pub use application::Companion;
pub use geolocation::Sampling;

mod bodies;
mod browse;
mod camera_remote;
mod pairing;
mod preview;
mod profiles;
mod receiver;
mod registration;
#[cfg(target_os = "macos")]
pub use receiver::benchmark_once;
pub use receiver::idle_probe_once;
mod shooting;
mod stage;
mod transfer;
pub use stage::Publication;
pub use transfer::CaptureFile;
use transfer::{Event, Phase, Shell, Transfers, View};
/// Persist the proposed system-library identifier before submitting the asset.
/// The synchronous platform callback returns true only after the save commits.
///
/// # Safety
/// Pass the current callback's exclusive publication and a live NUL-terminated
/// identifier. Finish before the callback returns. Never retain either pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_prepare_photo(
    out: *mut Publication,
    asset: *const std::ffi::c_char,
    tagged: bool,
) -> bool {
    if out.is_null() || asset.is_null() {
        return false;
    }
    let Ok(id) = unsafe { std::ffi::CStr::from_ptr(asset) }.to_str() else {
        return false;
    };
    unsafe { &mut *out }.prepare(id, tagged).is_ok()
}

mod connection;
mod geolocation;
mod inspection;
#[cfg(feature = "jvm")]
mod jvm;
mod native;
mod recipes;
