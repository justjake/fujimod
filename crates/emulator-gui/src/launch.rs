//! Launch the desktop application as the frontend of a native session.
use std::{
    path::Path,
    process::{Child, Command},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// The exit status of a window whose Restart button was pressed.
pub const RESTART_EXIT_CODE: i32 = 75;

/// Arguments that connect the desktop application to an existing session.
/// A restartable window offers a Restart button and shows the session `log`.
pub fn arguments(endpoint: &str, restartable: bool, log: Option<&Path>) -> Vec<String> {
    let mut arguments = vec!["--endpoint".into(), endpoint.into()];
    if restartable {
        arguments.push("--restartable".into());
    }
    if let Some(log) = log {
        arguments.extend(["--log".into(), log.display().to_string()]);
    }
    arguments
}

/// The desktop application showing a camera. The camera runs while it is open;
/// controllers joining and leaving the room do not end the run.
pub struct Window {
    child: Arc<Mutex<Child>>,
    closed: Arc<AtomicBool>,
}

impl Window {
    pub fn open(&mut self) -> bool {
        !self.closed.load(Ordering::Acquire)
    }
    pub fn close(self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    pub fn wait(self) -> Result<(), String> {
        while self.open_child()? {
            std::thread::sleep(WATCH_INTERVAL);
        }
        Ok(())
    }
    fn open_child(&self) -> Result<bool, String> {
        let mut child = self.child.lock().map_err(|_| "window lock poisoned")?;
        Ok(child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_none())
    }
}

/// How often a window's process is checked.
const WATCH_INTERVAL: Duration = Duration::from_millis(50);

/// Start the desktop application for a camera session.
pub fn connect(endpoint: &str) -> Result<Window, String> {
    start(endpoint, false, None)
}

/// Start the desktop application with a Restart button. Pressing it ends the
/// window with [`RESTART_EXIT_CODE`], and this process then runs its own
/// command again in its place: a fresh camera from the same files and
/// snapshot, whatever state the old session was in, a frozen one included.
pub fn connect_restartable(endpoint: &str, log: Option<&Path>) -> Result<Window, String> {
    start(endpoint, true, log)
}

fn start(endpoint: &str, restartable: bool, log: Option<&Path>) -> Result<Window, String> {
    let executable = std::env::var_os("FUJIMOD_EMULATOR_GUI")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("fujimod-emulator-gui"));
    let child = Command::new(&executable)
        .args(arguments(endpoint, restartable, log))
        .spawn()
        .map_err(|error| format!("{}: {error}", executable.display()))?;
    let window = Window {
        child: Arc::new(Mutex::new(child)),
        closed: Arc::new(AtomicBool::new(false)),
    };
    let (child, closed) = (window.child.clone(), window.closed.clone());
    // The session loop may be the thing that froze, so a thread of its own
    // watches the window.
    std::thread::Builder::new()
        .name("fujimod-window-watch".into())
        .spawn(move || {
            let status = loop {
                let polled = child.lock().map(|mut child| child.try_wait());
                match polled {
                    Ok(Ok(None)) => std::thread::sleep(WATCH_INTERVAL),
                    Ok(Ok(Some(status))) => break Some(status),
                    _ => break None,
                }
            };
            if restartable && status.and_then(|status| status.code()) == Some(RESTART_EXIT_CODE) {
                let error = restart_process();
                eprintln!("FUJIMOD restart failed: {error}");
            }
            closed.store(true, Ordering::Release);
        })
        .map_err(|error| error.to_string())?;
    Ok(window)
}

/// Replace this process with a new run of the same command. Returns only
/// when that fails, with the reason.
fn restart_process() -> String {
    let executable = match std::env::current_exe() {
        Ok(executable) => executable,
        Err(error) => return error.to_string(),
    };
    eprintln!("FUJIMOD restart: the window's Restart button was pressed");
    let log = crate::log::finish();
    let mut command = Command::new(executable);
    command.args(std::env::args_os().skip(1));
    if let Some(log) = log {
        command.env(crate::log::RESTARTED_FROM, log);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.exec().to_string()
    }
    #[cfg(not(unix))]
    match command.spawn() {
        Ok(_) => std::process::exit(0),
        Err(error) => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::arguments;

    #[test]
    fn the_desktop_receives_the_session_endpoint_as_its_own_option() {
        assert_eq!(
            arguments("ws://127.0.0.1:48123/emulator", false, None),
            ["--endpoint", "ws://127.0.0.1:48123/emulator"]
        );
    }

    #[test]
    fn a_restartable_window_also_receives_the_session_log() {
        assert_eq!(
            arguments(
                "ws://127.0.0.1:48123/emulator",
                true,
                Some(std::path::Path::new("/logs/Emulator 1.log"))
            ),
            [
                "--endpoint",
                "ws://127.0.0.1:48123/emulator",
                "--restartable",
                "--log",
                "/logs/Emulator 1.log"
            ]
        );
    }
}
