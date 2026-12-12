#[path = "photos/storage.rs"]
mod storage;
#[cfg(any(unix, windows))]
#[path = "photos/wifi.rs"]
mod wifi;
