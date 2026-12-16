//! The session log: everything a windowed run prints, the window's own
//! messages included, kept in one file per run. A watchdog notes when the
//! session loop stops advancing and, on macOS, samples every thread's stack,
//! so a frozen window leaves a record of where it froze.
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// Passes of the session loop; the watchdog reports when it stops moving.
static HEARTBEAT: AtomicU64 = AtomicU64::new(0);
/// Whether a session loop is running, so its normal end is not a stall.
static SERVING: AtomicBool = AtomicBool::new(false);
/// The open log, while stderr is copied into it.
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

/// How long the session loop may stand still before the log says so.
const STALL: Duration = Duration::from_secs(5);
/// Session logs kept; the oldest go when a run starts.
const KEPT: usize = 40;
/// Longer lines are cut in the file; the terminal still gets them whole.
const LINE_BYTES: usize = 4096;
/// The environment variable a restart sets to the log of the run it replaced,
/// for the program to pass to [`start`].
pub const RESTARTED_FROM: &str = "FUJIMOD_RESTARTED_FROM";

struct Active {
    path: PathBuf,
    /// The terminal's stderr, put back before a restart.
    #[cfg(unix)]
    terminal: std::os::fd::OwnedFd,
    /// Closed by the copying thread once it has written everything.
    #[cfg(unix)]
    drained: std::sync::mpsc::Receiver<()>,
}

/// One pass of the session loop.
pub(crate) fn beat() {
    HEARTBEAT.fetch_add(1, Ordering::Relaxed);
}

/// The session loop starts or ends.
pub(crate) fn serving(on: bool) {
    beat();
    SERVING.store(on, Ordering::Release);
}

/// Start this run's log: from now on everything written to stderr, by this
/// process and the processes it starts, also goes to the file, each line
/// stamped with the time. The file goes in `directory`; `restarted_from` is
/// the log of the run this one replaced. Returns the file's path.
pub fn start(directory: &Path, restarted_from: Option<&Path>) -> Result<PathBuf, String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    prune(directory, KEPT - 1);
    let path = directory.join(format!("Emulator {}.log", local_time("%Y-%m-%d %H-%M-%S")));
    let file = std::fs::File::create(&path).map_err(|error| error.to_string())?;
    copy_stderr(&path, file)?;
    let command: Vec<String> = std::env::args().collect();
    eprintln!("FUJIMOD log {}", path.display());
    eprintln!(
        "FUJIMOD run pid={} version={} command={command:?}",
        std::process::id(),
        env!("CARGO_PKG_VERSION"),
    );
    if let Some(previous) = restarted_from {
        eprintln!("FUJIMOD restarted from {}", previous.display());
    }
    std::thread::Builder::new()
        .name("fujimod-watchdog".into())
        .spawn({
            let path = path.clone();
            move || watch(&path)
        })
        .map_err(|error| error.to_string())?;
    Ok(path)
}

/// End the log before the process exits or is replaced: wait for the copy to
/// finish, so the last lines reach the terminal and the file, and give stderr
/// back to the terminal. Returns the log, or nothing when none is open.
pub fn finish() -> Option<PathBuf> {
    let active = ACTIVE.lock().ok()?.take()?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // fd 2 was the copy's only writer left; the copy ends once it drains.
        // SAFETY: both descriptors are open; dup2 replaces fd 2 atomically.
        unsafe { libc::dup2(active.terminal.as_raw_fd(), 2) };
        let _ = active.drained.recv_timeout(Duration::from_secs(1));
    }
    Some(active.path)
}

/// Remove all but the newest `keep` session logs and their stack samples.
fn prune(directory: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut logs: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("Emulator ") && name.ends_with(".log"))
        })
        .collect();
    // The names sort by time.
    logs.sort();
    let gone = logs.len().saturating_sub(keep);
    for log in &logs[..gone] {
        let _ = std::fs::remove_file(log);
        for sample in samples(log) {
            let _ = std::fs::remove_file(sample);
        }
    }
}

/// The stack samples taken during `log`'s run.
fn samples(log: &Path) -> Vec<PathBuf> {
    let (Some(directory), Some(stem)) = (log.parent(), log.file_stem().and_then(|s| s.to_str()))
    else {
        return Vec::new();
    };
    let prefix = format!("{stem} Stall ");
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&prefix))
        })
        .collect()
}

/// Report stalls of the session loop for the life of the process.
fn watch(log: &Path) {
    let mut last = HEARTBEAT.load(Ordering::Relaxed);
    let mut moved = Instant::now();
    let mut stalled = false;
    let mut stalls = 0;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let beat = HEARTBEAT.load(Ordering::Relaxed);
        if beat != last {
            if stalled {
                eprintln!(
                    "FUJIMOD watchdog: the session loop moved again after {:.1} s",
                    moved.elapsed().as_secs_f64()
                );
                stalled = false;
            }
            (last, moved) = (beat, Instant::now());
            continue;
        }
        if stalled || !SERVING.load(Ordering::Acquire) || moved.elapsed() < STALL {
            continue;
        }
        stalled = true;
        stalls += 1;
        eprintln!(
            "FUJIMOD watchdog: the session loop has not moved for {} s; the window gets no picture and its input waits",
            STALL.as_secs()
        );
        sample(log, stalls);
    }
}

/// Save where every thread is, using macOS's `sample` tool.
fn sample(log: &Path, number: u32) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let output = log.with_file_name(format!(
        "{} Stall {number}.txt",
        log.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Emulator")
    ));
    let status = std::process::Command::new("/usr/bin/sample")
        .arg(std::process::id().to_string())
        .arg("3")
        .arg("-file")
        .arg(&output)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match status {
        Ok(status) if status.success() => {
            eprintln!(
                "FUJIMOD watchdog: thread stacks saved to {}",
                output.display()
            );
        }
        Ok(status) => eprintln!("FUJIMOD watchdog: sample failed ({status})"),
        Err(error) => eprintln!("FUJIMOD watchdog: sample failed ({error})"),
    }
}

/// Send stderr through a pipe whose reader copies each line to the terminal
/// and, stamped with the time, to `file`.
#[cfg(unix)]
fn copy_stderr(path: &Path, file: std::fs::File) -> Result<(), String> {
    use std::io::{BufRead, Write};
    use std::os::fd::{FromRawFd, OwnedFd};
    let os = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    let mut ends = [0; 2];
    // SAFETY: `ends` has room for the two descriptors pipe writes.
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return Err(os("pipe"));
    }
    // SAFETY: pipe returned two open descriptors this function now owns.
    let (reader, writer) =
        unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    let copy = |fd: i32| {
        // SAFETY: fd is open; F_DUPFD_CLOEXEC returns a new descriptor or -1.
        let new = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
        // SAFETY: a non-negative result is a descriptor this function owns.
        (new >= 0)
            .then(|| unsafe { OwnedFd::from_raw_fd(new) })
            .ok_or_else(|| os("dup"))
    };
    let terminal = copy(2)?;
    let mut terminal_writer = std::fs::File::from(copy(2)?);
    let reader = std::fs::File::from({
        // A started window or restart must not hold the reading end open.
        let reader_cloexec = copy(std::os::fd::AsRawFd::as_raw_fd(&reader))?;
        drop(reader);
        reader_cloexec
    });
    let (done, drained) = std::sync::mpsc::channel();
    let mut file = file;
    std::thread::Builder::new()
        .name("fujimod-log".into())
        .spawn(move || {
            let mut lines = std::io::BufReader::new(reader);
            let mut line = Vec::new();
            while lines
                .read_until(b'\n', &mut line)
                .is_ok_and(|read| read > 0)
            {
                let _ = terminal_writer.write_all(&line);
                let _ = write!(file, "{} ", local_time("%H:%M:%S"));
                let text = line.strip_suffix(b"\n").unwrap_or(&line);
                if text.len() > LINE_BYTES {
                    let _ = file.write_all(&text[..LINE_BYTES]);
                    let _ = writeln!(file, " … ({} bytes)", text.len());
                } else {
                    let _ = file.write_all(text);
                    let _ = file.write_all(b"\n");
                }
                line.clear();
            }
            drop(done);
        })
        .map_err(|error| error.to_string())?;
    // SAFETY: both descriptors are open; dup2 points fd 2 at the pipe.
    if unsafe { libc::dup2(std::os::fd::AsRawFd::as_raw_fd(&writer), 2) } < 0 {
        return Err(os("dup2"));
    }
    drop(writer);
    *ACTIVE.lock().map_err(|_| "session log lock poisoned")? = Some(Active {
        path: path.to_owned(),
        terminal,
        drained,
    });
    Ok(())
}

#[cfg(not(unix))]
fn copy_stderr(_: &Path, _: std::fs::File) -> Result<(), String> {
    Err("session logs need a Unix host".into())
}

/// The local time in a `strftime` format.
#[cfg(unix)]
fn local_time(format: &str) -> String {
    let format = std::ffi::CString::new(format).unwrap_or_default();
    // SAFETY: time and localtime_r write only into the values given, and
    // strftime writes at most the buffer's length.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut parts);
        let mut buffer = [0u8; 64];
        let length = libc::strftime(
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            format.as_ptr(),
            &parts,
        );
        String::from_utf8_lossy(&buffer[..length]).into_owned()
    }
}

#[cfg(not(unix))]
fn local_time(_: &str) -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::prune;

    #[test]
    fn pruning_keeps_the_newest_logs_and_their_samples() {
        let directory =
            std::env::temp_dir().join(format!("fujimod-log-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        for name in [
            "Emulator 2026-12-01 10-00-00.log",
            "Emulator 2026-12-01 10-00-00 Stall 1.txt",
            "Emulator 2026-12-02 10-00-00.log",
            "Emulator 2026-12-03 10-00-00.log",
            "Notes.txt",
        ] {
            std::fs::write(directory.join(name), b"").unwrap();
        }
        prune(&directory, 2);
        let mut left: Vec<String> = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(
            left,
            [
                "Emulator 2026-12-02 10-00-00.log",
                "Emulator 2026-12-03 10-00-00.log",
                "Notes.txt",
            ]
        );
    }
}
