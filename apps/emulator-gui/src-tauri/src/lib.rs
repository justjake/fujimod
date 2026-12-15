use fujimod_camera::{self as camera, Library, LibraryFirmware, StateDir};
use fujimod_catalog_configuration::{RunCpuBackend, RunStart};
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator_boot::xp5::RunHost;
use fujimod_emulator_cpu::ExecutionPolicy;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LaunchRequest {
    /// Catalog body identity.
    body: String,
    /// The body's firmware: a version, a firmware identity or `none`; the
    /// body's newest when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    firmware: Option<String>,
    update: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    boot_rom: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    camera: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    application_plan: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    load_snapshot: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sd_card: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine: Option<fujimod_catalog_configuration::RunEngine>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LaunchedCamera {
    id: String,
    configuration: String,
    body: String,
    model: String,
    firmware: String,
    endpoint: String,
}

/// One firmware the desktop launcher can open.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LauncherCamera {
    firmware: String,
    body: String,
    model: String,
    version: String,
}

/// A camera the desktop app opens itself through the camera builder.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenCameraRequest {
    body: String,
    firmware: String,
    boot: LauncherBoot,
    #[serde(default)]
    sd_card: Option<PathBuf>,
    /// Boot without the library's saved boot, and save none.
    #[serde(default)]
    skip_boot_cache: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum LauncherBoot {
    Stock,
    SdCard,
    Autostart,
}

struct Running {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<serde_json::Value, String>>>,
}

struct AppState {
    running: Mutex<Option<Running>>,
    command: Mutex<Option<LaunchRequest>>,
    endpoint: Mutex<Option<String>>,
}

fn log_session(line: impl AsRef<str>) {
    let path = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Caches")))
        .unwrap_or_else(std::env::temp_dir)
        .join("fujimod/emulator-gui.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write;
        let _ = writeln!(file, "{}", line.as_ref());
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[tauri::command]
async fn choose_update() -> Option<String> {
    rfd::AsyncFileDialog::new()
        .add_filter("Fujifilm firmware", &["DAT"])
        .pick_file()
        .await
        .map(|file| file.path().display().to_string())
}

/// The model name a launched camera shows.
fn model(resolved: &ResolvedConfiguration) -> String {
    resolved.reference.body.id.to_uppercase()
}

fn checked_update(resolved: &ResolvedConfiguration, update: &str) -> Result<PathBuf, String> {
    let identity = resolved
        .reference
        .firmware
        .update
        .as_ref()
        .ok_or("selected firmware has no update image")?;
    let update = PathBuf::from(update);
    let metadata =
        std::fs::metadata(&update).map_err(|error| format!("{}: {error}", update.display()))?;
    let refused = || {
        format!(
            "{} is not the firmware for {}.",
            update.display(),
            model(resolved)
        )
    };
    if metadata.len() != identity.size {
        return Err(refused());
    }
    let shipped =
        std::fs::read(&update).map_err(|error| format!("{}: {error}", update.display()))?;
    use sha2::{Digest, Sha256};
    if format!("{:x}", Sha256::digest(&shipped)) != identity.sha256 {
        return Err(refused());
    }
    Ok(update)
}

fn launch_camera(request: LaunchRequest) -> Result<(LaunchedCamera, Running), String> {
    let library = Library::without_directory().map_err(|error| error.to_string())?;
    let firmware = library
        .select(
            &request.body,
            &camera::FirmwareChoice::parse(request.firmware.as_deref()),
        )
        .map_err(|error| error.to_string())?;
    let mut resolved = library
        .resolved(&firmware, &[])
        .map_err(|error| error.to_string())?;
    if let Some(engine) = request.engine {
        resolved.override_engine(engine)?;
    }
    let path = fujimod_emulator_boot::startup_path(&resolved)?;
    let snapshot = if path == fujimod_emulator_boot::StartupPath::Xp5 {
        None
    } else {
        request
            .load_snapshot
            .as_deref()
            .map(fujimod_emulator_boot::SnapshotFile::read)
            .transpose()?
    };
    if let Some(snapshot) = &snapshot {
        resolved.override_cpu_backend(snapshot.cpu_backend()?)?;
    } else if request.engine.is_none() {
        fujimod_emulator_boot::prefer_dynarmic(&mut resolved)?;
    }
    if !matches!(resolved.start, RunStart::Loader | RunStart::Rom) {
        return Err("This camera cannot start from the firmware file alone.".into());
    }
    let update = checked_update(&resolved, &request.update)?;
    let output = output_directory(&resolved.configuration.id)?;
    let launched_body = resolved.reference.body.id.clone();
    let launched_model = model(&resolved);
    let launched_firmware = resolved.reference.firmware.id.clone();
    let launched_configuration = resolved.configuration.id.clone();
    let room = fujimod_emulator_gui::Room::loopback()?;
    let endpoint = room.endpoint().url.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let thread = thread::Builder::new()
        .name("fujimod-emulator-session".into())
        .spawn(move || {
            log_session(format!(
                "session: opening camera engine={:?}",
                resolved
                    .configuration
                    .execution
                    .map(|execution| execution.engine)
            ));
            if path != fujimod_emulator_boot::StartupPath::Xp5 {
                let selection = resolved.reference.clone();
                let mut cards = std::collections::BTreeMap::new();
                if let Some(dir) = request.sd_card.as_deref() {
                    fn collect_sd_files(
                        root: &Path,
                        current: &Path,
                        out: &mut Vec<(String, fujimod_emulator_boot::media::CardFile)>,
                    ) {
                        if let Ok(entries) = std::fs::read_dir(current) {
                            for entry in entries.flatten() {
                                let p = entry.path();
                                if p.is_dir() {
                                    collect_sd_files(root, &p, out);
                                } else if p.is_file() {
                                    if let Ok(rel) = p.strip_prefix(root) {
                                        let name = rel.to_string_lossy().replace('\\', "/");
                                        out.push((
                                            name,
                                            fujimod_emulator_boot::media::CardFile::Path(p),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    let mut files = Vec::new();
                    collect_sd_files(dir, dir, &mut files);
                    if !files.is_empty() {
                        cards.insert(
                            1u8,
                            fujimod_emulator_boot::media::CardInsert {
                                present: true,
                                write_protected: false,
                                image: None,
                                files,
                            },
                        );
                    }
                }
                let boot_request = fujimod_emulator_boot::Request {
                    update: fujimod_emulator_boot::FirmwareFile::Path(update),
                    boot_rom: request
                        .boot_rom
                        .map(fujimod_emulator_boot::FirmwareFile::Path),
                    nand: None,
                    nor: None,
                    profile_header: None,
                    card_medium: None,
                    settings: None,
                    camera: request
                        .camera
                        .map(fujimod_emulator_boot::CameraSections::Directory),
                    application_plan: request.application_plan,
                    cards,
                    discovery: false,
                    execution_policy: if resolved.reference.soc.id == "xp4" {
                        ExecutionPolicy::Interactive
                    } else {
                        Default::default()
                    },
                    sd_card_transfer_ticks: None,
                    card_layout: None,
                    card_initialization_fault: None,
                    data_cache_checked: Vec::new(),
                    camera_settings: if resolved.reference.soc.id == "xp4" {
                        [
                            ("setup".to_owned(), "done".to_owned()),
                            ("language".to_owned(), "en".to_owned()),
                        ]
                        .into_iter()
                        .collect()
                    } else {
                        Default::default()
                    },
                    clock_seconds_2000: None,
                    scene: None,
                    access_point: None,
                    lens: None,
                };
                let open_camera = {
                    let resolved = resolved.clone();
                    let boot_request = boot_request.clone();
                    move |previous: Option<&fujimod_emulator_boot::Camera>| -> Result<fujimod_emulator_boot::Camera, String> {
                        let mut req = boot_request.clone();
                        if let Some(prev) = previous {
                            if resolved.reference.soc.id == "xp4" {
                                match prev.xp4_nor_medium() {
                                    Ok(nor) => req.nor = Some(nor),
                                    Err(err) => log_session(format!("power_cycle: nor_medium failed: {err}")),
                                }
                                match prev.xp4_profile_header() {
                                    Ok(header) => req.profile_header = header,
                                    Err(err) => log_session(format!("power_cycle: profile_header failed: {err}")),
                                }
                                match prev.xp4_card_medium() {
                                    Ok(card) => req.card_medium = Some(card),
                                    Err(err) => log_session(format!("power_cycle: card_medium failed: {err}")),
                                }
                            }
                        }
                        let mut camera = fujimod_emulator_boot::open_request(
                            resolved.clone(),
                            req,
                        )?;
                        let _ = camera
                            .session
                            .set_scene_picture(&fujimod_emulator_camera::ScenePicture::Bars);
                        Ok(camera)
                    }
                };
                let mut camera = open_camera(None)
                    .inspect_err(|error| log_session(format!("session: {error}")))?;
                if let Some(snapshot) = snapshot {
                    snapshot
                        .restore(&mut camera.session)
                        .inspect_err(|error| log_session(format!("session: {error}")))?;
                }
                log_session("session: camera opened");
                return fujimod_emulator_gui::serve(
                    fujimod_emulator_gui::Live::new(camera, selection)
                        .with_power_cycle(move |prev| open_camera(Some(prev))),
                    room,
                    &mut || !thread_stop.load(std::sync::atomic::Ordering::Acquire),
                )
                .inspect_err(|error| log_session(format!("session: {error}")));
            }
            let run = fujimod_emulator_boot::xp5::Run {
                load_snapshot: request.load_snapshot,
                boot_rom: request
                    .boot_rom
                    .map(fujimod_emulator_boot::FirmwareFile::Path),
                ..fujimod_emulator_boot::xp5::Run::new(
                    resolved.clone(),
                    update,
                    ExecutionPolicy::Interactive,
                    output,
                )
            };
            let run =
                RunHost::open(run).inspect_err(|error| log_session(format!("session: {error}")))?;
            log_session("session: camera opened");
            fujimod_emulator_gui::serve(run, room, &mut || {
                !thread_stop.load(std::sync::atomic::Ordering::Acquire)
            })
            .inspect_err(|error| log_session(format!("session: {error}")))
        })
        .map_err(|error| error.to_string())?;
    let launched = LaunchedCamera {
        id: endpoint.clone(),
        configuration: launched_configuration,
        body: launched_body,
        model: launched_model,
        firmware: launched_firmware,
        endpoint,
    };
    Ok((
        launched,
        Running {
            stop,
            thread: Some(thread),
        },
    ))
}

/// Launcher rows for firmwares the library holds.
fn launcher_rows(firmwares: Vec<LibraryFirmware>) -> Vec<LauncherCamera> {
    firmwares
        .into_iter()
        .map(|firmware| LauncherCamera {
            model: firmware.body_id.to_uppercase(),
            firmware: firmware.id,
            body: firmware.body_id,
            version: firmware.version,
        })
        .collect()
}

#[tauri::command]
fn launcher_cameras() -> Result<Vec<LauncherCamera>, String> {
    let library = Library::from_env().map_err(|error| error.to_string())?;
    Ok(launcher_rows(library.firmwares()))
}

#[tauri::command]
async fn choose_sd_card() -> Option<String> {
    rfd::AsyncFileDialog::new()
        .pick_folder()
        .await
        .map(|folder| folder.path().display().to_string())
}

/// Open a camera through the builder and serve the opened session live.
fn open_with_builder(request: OpenCameraRequest) -> Result<(LaunchedCamera, Running), String> {
    let library = Library::from_env().map_err(|error| error.to_string())?;
    let mut camera_request = camera::EmulatorRequestBase::new(
        request.body.clone(),
        camera::FirmwareChoice::parse(Some(request.firmware.as_str())),
    );
    let resolved = camera::plan(&library, &camera_request)
        .map_err(|error| error.to_string())?
        .resolved;
    let preset = match request.boot {
        LauncherBoot::Stock => camera::Preset::Stock,
        LauncherBoot::SdCard => camera::Preset::SdCard,
        LauncherBoot::Autostart => camera::Preset::Autostart,
    };
    let sd_card = request
        .sd_card
        .as_deref()
        .map(|directory| {
            camera::directory_files(directory)
                .map(camera::Card::with_files)
                .map_err(|error| error.to_string())
        })
        .transpose()?;
    camera_request.cards.sd_card = sd_card;
    if resolved.configuration.cpu_backend() != RunCpuBackend::Dynarmic {
        camera_request.policy = ExecutionPolicy::Interactive;
    }
    camera_request.cache = if request.skip_boot_cache {
        camera::BootCache::Bypass
    } else {
        camera::BootCache::Reuse
    };
    let camera_request = camera::Request {
        camera: camera_request,
        preset,
    };
    let state = StateDir::from_env();
    serve_on_session_thread(move || {
        camera::open(&library, &state, camera_request).map_err(|error| error.to_string())
    })
}

/// A camera setup the launcher lists: a camera description in the firmware
/// library's `setups` directory.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct LauncherSetup {
    /// The description file.
    path: String,
    /// The file's name without `.json`.
    name: String,
    /// The catalog body it opens.
    body: String,
}

/// The firmware library's directory of camera setups.
const SETUPS_DIRECTORY: &str = "setups";

/// Camera setups in `directory`: every `.json` file that is a camera
/// description, by name. A missing directory lists none; a file that is not a
/// description is left out and logged.
fn setup_rows(directory: &Path) -> Vec<LauncherSetup> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut rows: Vec<LauncherSetup> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter_map(|path| match read_setup(&path) {
            Ok(description) => Some(LauncherSetup {
                name: path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: path.display().to_string(),
                body: description.body,
            }),
            Err(error) => {
                log_session(format!("setup skipped: {error}"));
                None
            }
        })
        .collect();
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    rows
}

/// Read a camera setup file.
fn read_setup(path: &Path) -> Result<camera::CameraDescription, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    fujimod_catalog_configuration::parse_json(&text, &path.display().to_string())
}

#[tauri::command]
fn launcher_setups() -> Result<Vec<LauncherSetup>, String> {
    let library = Library::from_env().map_err(|error| error.to_string())?;
    Ok(setup_rows(&library.path().join(SETUPS_DIRECTORY)))
}

#[tauri::command]
async fn choose_setup() -> Option<String> {
    rfd::AsyncFileDialog::new()
        .add_filter("Camera setup", &["json"])
        .pick_file()
        .await
        .map(|file| file.path().display().to_string())
}

/// Open the camera a setup file describes, restoring its snapshot when it
/// names one, and serve it live.
fn open_from_setup(path: &Path) -> Result<(LaunchedCamera, Running), String> {
    let description = read_setup(path)?;
    let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let library = Library::from_env().map_err(|error| error.to_string())?;
    let mut request = camera::Request::from_description(&description, &base)
        .map_err(|error| error.to_string())?;
    if description.execution_policy.is_none() {
        let planned = camera::plan(&library, &request.camera)
            .map_err(|error| error.to_string())?;
        if planned.resolved.configuration.cpu_backend() != RunCpuBackend::Dynarmic
            || planned.resolved.reference.soc.id == "xp4"
        {
            request.camera.policy = ExecutionPolicy::Interactive;
        }
    }
    let snapshot = description
        .snapshot
        .as_deref()
        .map(|snapshot| fujimod_emulator_camera::description::resolve(&base, snapshot));
    let state = StateDir::from_env();
    serve_on_session_thread(move || match snapshot {
        // As the camera MCP server restores one: the snapshot names its own
        // CPU backend and execution policy, and replaces the booted state.
        Some(snapshot) => {
            let snapshot = fujimod_emulator_boot::SnapshotFile::read(&snapshot)?;
            request.camera.cpu_backend = Some(snapshot.cpu_backend()?);
            request.camera.policy = snapshot.execution_policy()?;
            let mut opened = camera::open_unbooted(&library, &state, request)
                .map_err(|error| error.to_string())?;
            snapshot.restore(&mut opened.camera.camera.session)?;
            Ok(opened)
        }
        None => camera::open(&library, &state, request).map_err(|error| error.to_string()),
    })
}

#[tauri::command]
async fn open_setup(
    path: String,
    state: tauri::State<'_, AppState>,
) -> Result<LaunchedCamera, String> {
    let (launched, running) = open_from_setup(Path::new(&path))?;
    let previous = state
        .running
        .lock()
        .map_err(|_| "emulator state is poisoned".to_owned())?
        .replace(running);
    drop(previous);
    Ok(launched)
}

/// Open a camera on its own session thread and serve it live until the app
/// stops it. Returns once the camera has opened, or with the reason it did
/// not.
fn serve_on_session_thread(
    open: impl FnOnce() -> Result<camera::Opened, String> + Send + 'static,
) -> Result<(LaunchedCamera, Running), String> {
    let room = fujimod_emulator_gui::Room::loopback()?;
    let endpoint = room.endpoint().url.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let (report, received) = std::sync::mpsc::channel::<Result<LaunchedCamera, String>>();
    let thread_endpoint = endpoint.clone();
    let thread = thread::Builder::new()
        .name("fujimod-emulator-session".into())
        .spawn(move || {
            log_session("session: opening camera");
            let opened = match open() {
                Ok(opened) => opened,
                Err(error) => {
                    log_session(format!("session: {error}"));
                    let _ = report.send(Err(error.clone()));
                    return Err(error);
                }
            };
            let resolved = &opened.resolved;
            let body = resolved.reference.body.id.clone();
            let _ = report.send(Ok(LaunchedCamera {
                id: thread_endpoint.clone(),
                configuration: resolved.configuration.id.clone(),
                model: body.to_uppercase(),
                body,
                firmware: resolved.reference.firmware.id.clone(),
                endpoint: thread_endpoint,
            }));
            log_session(format!(
                "session: camera opened engine={:?} cached={}",
                resolved
                    .configuration
                    .execution
                    .map(|execution| execution.engine),
                opened.cached
            ));
            let selection = opened.resolved.reference.clone();
            fujimod_emulator_gui::serve(
                fujimod_emulator_gui::Live::new(opened.into_camera(), selection),
                room,
                &mut || !thread_stop.load(Ordering::Acquire),
            )
            .inspect_err(|error| log_session(format!("session: {error}")))
        })
        .map_err(|error| error.to_string())?;
    let running = Running {
        stop,
        thread: Some(thread),
    };
    match received.recv() {
        Ok(Ok(launched)) => Ok((launched, running)),
        Ok(Err(error)) => {
            drop(running);
            Err(error)
        }
        Err(_) => {
            drop(running);
            Err("The camera thread stopped before the boot finished.".into())
        }
    }
}

/// Accept a session that another process serves in a loopback share room.
fn checked_endpoint(endpoint: &str) -> Result<(), String> {
    let ticket = fujimod_webrtc::share::Ticket::from_url(endpoint)
        .map_err(|error| error.to_string())?
        .ok_or("a session endpoint must be a share link")?;
    let signal = url::Url::parse(&ticket.signal).map_err(|error| error.to_string())?;
    if signal.scheme() != "ws" || signal.host_str() != Some("127.0.0.1") {
        return Err("a session endpoint must be a loopback share room".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launcher_lists_the_camera_descriptions_in_a_setups_directory() {
        let directory = std::env::temp_dir().join(format!(
            "fujimod-setups-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("B Setup.json"), r#"{"body": "xt20"}"#).unwrap();
        std::fs::write(
            directory.join("A Setup.json"),
            r#"{"body": "x70", "snapshot": "rec.snap"}"#,
        )
        .unwrap();
        // Not camera descriptions.
        std::fs::write(directory.join("Notes.json"), r#"{"title": "notes"}"#).unwrap();
        std::fs::write(directory.join("README.txt"), "setups").unwrap();
        let rows = setup_rows(&directory);
        std::fs::remove_dir_all(&directory).unwrap();
        let summary: Vec<_> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.body.as_str()))
            .collect();
        assert_eq!(summary, [("A Setup", "x70"), ("B Setup", "xt20")]);
        assert!(rows[0].path.ends_with("A Setup.json"));
        assert!(
            setup_rows(&directory).is_empty(),
            "a missing directory lists none"
        );
    }

    #[test]
    fn a_session_endpoint_is_a_loopback_share_room() {
        let room = fujimod_webrtc::LoopbackRoom::start("http://localhost").unwrap();
        assert!(checked_endpoint(room.link()).is_ok());
        assert!(checked_endpoint("ws://127.0.0.1:48123/emulator").is_err());
        assert!(checked_endpoint("https://example.com/").is_err());
    }

    #[test]
    fn launcher_rows_name_each_held_firmware() {
        let rows = launcher_rows(vec![
            LibraryFirmware {
                id: "x70-110".into(),
                body_id: "x70".into(),
                version: "1.10".into(),
            },
            LibraryFirmware {
                id: "x100vi-131".into(),
                body_id: "x100vi".into(),
                version: "1.31".into(),
            },
        ]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].firmware, "x70-110");
        assert_eq!(rows[0].body, "x70");
        assert_eq!(rows[0].model, "X70");
        assert_eq!(rows[0].version, "1.10");
        assert_eq!(rows[1].firmware, "x100vi-131");
        assert_eq!(rows[1].model, "X100VI");
    }

    #[test]
    fn the_launcher_lists_firmwares_the_library_holds() {
        let library =
            Library::from_env().unwrap_or_else(|error| panic!("firmware library: {error}"));
        let rows = launcher_rows(library.firmwares());
        if rows.is_empty() {
            eprintln!("skipped: the library holds no openable firmware");
            return;
        }
        assert!(!rows.is_empty());
        for row in &rows {
            assert_eq!(row.model, row.body.to_uppercase());
            assert!(library.resolved(&row.firmware, &[]).is_ok());
        }
    }
}

#[tauri::command]
async fn connect(
    endpoint: String,
    state: tauri::State<'_, AppState>,
) -> Result<LaunchedCamera, String> {
    checked_endpoint(&endpoint)?;
    let previous = state
        .running
        .lock()
        .map_err(|_| "emulator state is poisoned".to_owned())?
        .take();
    drop(previous);
    // The catalog event supplies the camera identity once the webview joins the session.
    Ok(LaunchedCamera {
        id: endpoint.clone(),
        configuration: String::new(),
        body: String::new(),
        model: String::new(),
        firmware: String::new(),
        endpoint,
    })
}

#[tauri::command]
async fn launch(
    request: LaunchRequest,
    state: tauri::State<'_, AppState>,
) -> Result<LaunchedCamera, String> {
    let (launched, running) = launch_camera(request)?;
    let previous = state
        .running
        .lock()
        .map_err(|_| "emulator state is poisoned".to_owned())?
        .replace(running);
    drop(previous);
    Ok(launched)
}

#[tauri::command]
async fn open_camera(
    request: OpenCameraRequest,
    state: tauri::State<'_, AppState>,
) -> Result<LaunchedCamera, String> {
    let (launched, running) = open_with_builder(request)?;
    let previous = state
        .running
        .lock()
        .map_err(|_| "emulator state is poisoned".to_owned())?
        .replace(running);
    drop(previous);
    Ok(launched)
}

#[tauri::command]
fn close(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let running = state
        .running
        .lock()
        .map_err(|_| "emulator state is poisoned".to_owned())?
        .take();
    drop(running);
    Ok(())
}

fn output_directory(configuration: &str) -> Result<PathBuf, String> {
    let root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Caches")))
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .ok_or("cannot resolve the application cache directory")?
        .join("fujimod/emulator")
        .join(configuration);
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(root)
}

#[derive(Default)]
struct WindowLaunch {
    command: Option<LaunchRequest>,
    endpoint: Option<String>,
}

fn window_launch() -> Result<WindowLaunch, String> {
    let mut launch = WindowLaunch::default();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let (key, inline) = argument
            .split_once('=')
            .map_or((argument.as_str(), None), |(key, value)| (key, Some(value)));
        match key {
            "--body" => {
                launch
                    .command
                    .get_or_insert_with(LaunchRequest::default)
                    .body = inline
                    .map(str::to_owned)
                    .or_else(|| arguments.next())
                    .ok_or("--body needs a value")?;
            }
            "--firmware" => {
                launch
                    .command
                    .get_or_insert_with(LaunchRequest::default)
                    .firmware = Some(
                    inline
                        .map(str::to_owned)
                        .or_else(|| arguments.next())
                        .ok_or("--firmware needs a value")?,
                );
            }
            "--update" => {
                launch
                    .command
                    .get_or_insert_with(LaunchRequest::default)
                    .update = inline
                    .map(str::to_owned)
                    .or_else(|| arguments.next())
                    .ok_or("--update needs a value")?;
            }
            "--boot-rom" | "--camera" | "--application-plan" | "--load-snapshot" | "--sd-card" => {
                let value = inline
                    .map(str::to_owned)
                    .or_else(|| arguments.next())
                    .ok_or_else(|| format!("{key} needs a value"))?;
                let command = launch.command.get_or_insert_with(LaunchRequest::default);
                let path = Some(PathBuf::from(value));
                match key {
                    "--boot-rom" => command.boot_rom = path,
                    "--camera" => command.camera = path,
                    "--application-plan" => command.application_plan = path,
                    "--sd-card" => command.sd_card = path,
                    _ => command.load_snapshot = path,
                }
            }
            "--engine" => {
                let value = inline
                    .map(str::to_owned)
                    .or_else(|| arguments.next())
                    .ok_or("--engine needs a value")?;
                launch
                    .command
                    .get_or_insert_with(LaunchRequest::default)
                    .engine = Some(value.parse().map_err(|_| "unknown --engine value")?);
            }
            "--endpoint" => {
                launch.endpoint = Some(
                    inline
                        .map(str::to_owned)
                        .or_else(|| arguments.next())
                        .ok_or("--endpoint needs a value")?,
                );
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    if let Some(command) = &launch.command
        && (command.body.is_empty() || command.update.is_empty())
    {
        return Err("--body and --update are given together".into());
    }
    Ok(launch)
}

#[tauri::command]
fn connection(state: tauri::State<'_, AppState>) -> Option<String> {
    state.endpoint.lock().ok()?.take()
}

#[tauri::command]
fn launch_connection(state: tauri::State<'_, AppState>) -> Option<LaunchRequest> {
    state.command.lock().ok()?.take()
}

#[cfg(target_os = "macos")]
mod window_shape;

/// Width of the controls panel beside the camera screen, in points.
const PANEL: f64 = 360.0;
/// Width over height of the camera screen.
const SCREEN: f64 = 3.0 / 2.0;
/// Height of the status bar under the camera screen, in points.
const BAR: f64 = 28.0;

/// Content width of the camera window for a content height.
fn window_width(height: f64) -> f64 {
    (height - BAR) * SCREEN + PANEL
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let startup = window_launch()?;
    fujimod_emulator_exr2_board::register_board_builder();
    fujimod_emulator_models::register();
    tauri::Builder::default()
        .manage(AppState {
            running: Mutex::new(None),
            command: Mutex::new(startup.command),
            endpoint: Mutex::new(startup.endpoint),
        })
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let window = tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("Fujimod Emulator")
            .inner_size(window_width(920.0), 920.0)
            .min_inner_size(window_width(640.0), 640.0)
            .visible(false)
            .build()?;
            #[cfg(target_os = "macos")]
            window_shape::constrain(window.ns_window()?)?;
            window.show()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            choose_update,
            launch,
            launcher_cameras,
            choose_sd_card,
            open_camera,
            launcher_setups,
            choose_setup,
            open_setup,
            connect,
            connection,
            launch_connection,
            close
        ])
        .run(tauri::generate_context!())?;
    Ok(())
}
