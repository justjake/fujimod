//! `FUJIMOD_MOUNT_TRACE` reports: one JSON object per line. A value that
//! names a path (it contains `/`) appends the lines to that file, so a caller
//! that captures standard error still keeps them; any other value prints
//! them on standard error.
use std::io::Write;

const VARIABLE: &str = "FUJIMOD_MOUNT_TRACE";

/// Write one report when tracing is on; the report is built only then.
pub fn emit(report: impl FnOnce() -> serde_json::Value) {
    let Some(value) = std::env::var_os(VARIABLE) else {
        return;
    };
    let line = format!("{}\n", report());
    let path = std::path::Path::new(&value);
    if value.to_string_lossy().contains('/') {
        // One append per line keeps concurrent writers' lines whole.
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| file.write_all(line.as_bytes()));
        if written.is_ok() {
            return;
        }
    }
    eprint!("{line}");
}

#[cfg(test)]
mod tests;
