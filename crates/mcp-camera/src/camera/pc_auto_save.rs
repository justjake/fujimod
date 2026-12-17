//! An emulated EXR II camera registers a virtual PC through its menus and sends it a
//! photo with PC AUTO SAVE; `fujimod-fuji-wireless` imports the photo through
//! the PC's bridge to the camera's PTP port, and the camera completes the
//! import.
use super::*;
use fujimod_fuji_wireless::{
    Client, PTP_PORT, Photo, Result as ImportResult, connect,
    import::{Destination, receive},
};
use futures_lite::io::AssertAsync;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PHOTO: &str = "DCIM/100_FUJI/DSCF0001.JPG";

fn is_openable(firmware: &str) -> bool {
    Library::from_env()
        .is_ok_and(|library| library.firmwares().iter().any(|row| row.id == firmware))
}

/// A JPEG made of its markers alone: start, one comment, end.
fn photo() -> Vec<u8> {
    let comment = b"fujimod PC AUTO SAVE";
    let mut bytes = vec![0xff, 0xd8, 0xff, 0xfe];
    bytes.extend_from_slice(&(comment.len() as u16 + 2).to_be_bytes());
    bytes.extend_from_slice(comment);
    bytes.extend_from_slice(&[0xff, 0xd9]);
    bytes
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[derive(Default)]
struct Inbox {
    expected_name: String,
    already_saved: bool,
    partial: Vec<u8>,
    photos: Vec<(String, Vec<u8>)>,
}
impl Destination for Inbox {
    fn saved(&self, camera: &str, p: &Photo) -> bool {
        assert_eq!(camera, self.expected_name);
        self.already_saved && p.filename == "DSCF0001.JPG" && p.size as usize == photo().len()
    }
    async fn resume(&mut self, _: &str, _: &Photo) -> ImportResult<u32> {
        assert!(self.partial.is_empty());
        Ok(0)
    }
    async fn write(&mut self, offset: u32, bytes: &[u8]) -> ImportResult<()> {
        assert_eq!(offset as usize, self.partial.len());
        self.partial.extend_from_slice(bytes);
        Ok(())
    }
    async fn complete(&mut self, _: &str, p: &Photo) -> ImportResult<()> {
        assert_eq!(self.partial.len(), p.size as usize);
        self.photos
            .push((p.filename.clone(), std::mem::take(&mut self.partial)));
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Trial {
    Import,
    Saved,
    Direct,
    Gallery,
    BeforeAcceptance,
}
impl Trial {
    fn probes_remote(self) -> bool {
        matches!(self, Self::Direct | Self::Gallery | Self::BeforeAcceptance)
    }
}

/// Imports every photo the camera offers, connecting once the bridge listens,
/// and waits for the camera to close the connection.
fn import(
    port: u16,
    trial: Trial,
    expected_name: String,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let started = Instant::now();
    let stream = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => break stream,
            Err(_) if started.elapsed() < Duration::from_secs(60) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(format!("the bridge never listened: {error}")),
        }
    };
    let client = Client {
        name: "FUJIMOD".into(),
        guid: *b"fujimod-pc-save-",
    };
    let watcher = stream.try_clone().unwrap();
    let photos = futures_lite::future::block_on(async {
        let (mut session, camera) = connect(AssertAsync::new(stream), &client).await?;
        if trial.probes_remote() {
            use fujimod_fuji_wireless::{
                begin_import, download, events, finish, gallery::Profile, object_info, progress,
                remote,
            };
            if trial == Trial::BeforeAcceptance {
                let mut offered = false;
                for _ in 0..100 {
                    let changes = events(&mut session).await?;
                    if changes.contains(&(fujimod_fuji_wireless::CAMERA_STATE, 3)) {
                        offered = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                assert!(offered);
            } else {
                assert_eq!(begin_import(&mut session).await?, 1);
            }
            watcher
                .set_read_timeout(Some(Duration::from_secs(12)))
                .unwrap();
            let first = session.next_transaction();
            eprintln!("{trial:?}: requesting remote");
            let result = if trial != Trial::Gallery {
                remote::start_legacy(&mut session).await
            } else {
                remote::start(&mut session, Profile::LegacyRemote).await
            };
            eprintln!(
                "{trial:?}: {} transactions, result {result:?}",
                session.next_transaction() - first
            );
            match result {
                Ok(capture) => remote::stop(&mut session, &capture).await?,
                Err(error) => return Err(error),
            }
            eprintln!("{trial:?}: events: {:x?}", events(&mut session).await?);
            let info = object_info(&mut session, 1).await?;
            let bytes = download(&mut session, 1, &info).await?;
            progress(&mut session, 1, 1).await?;
            finish(session).await?;
            return Ok(vec![(info.filename, bytes)]);
        }
        let already_saved = trial == Trial::Saved;
        let mut inbox = Inbox {
            expected_name,
            already_saved,
            ..Default::default()
        };
        let batch = receive(session, &camera.name, &mut inbox, |_| true).await?;
        assert_eq!(batch.offered, 1);
        assert_eq!(batch.total, u32::from(!already_saved));
        assert_eq!(batch.saved, batch.total);
        Ok(inbox.photos)
    })
    .map_err(|error: fujimod_fuji_wireless::Error| error.to_string())?;
    let mut watcher = watcher;
    watcher
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    match std::io::Read::read(&mut watcher, &mut [0; 1]) {
        Ok(0) => Ok(photos),
        other => Err(format!("the camera left the connection open: {other:?}")),
    }
}

#[test]
fn the_x70_sends_a_photo_to_the_registered_pc() {
    run_import("x70", "1.10", "x70-110", Trial::Import);
}

#[test]
fn the_x70_completes_when_the_pc_already_has_every_photo() {
    run_import("x70", "1.10", "x70-110", Trial::Saved);
}

#[test]
fn the_x100t_sends_a_photo_to_the_registered_pc() {
    run_import("x100t", "1.11", "x100t-111", Trial::Import);
}

#[test]
fn x70_remote_from_auto_save_direct() {
    run_import("x70", "1.10", "x70-110", Trial::Direct);
}

#[test]
fn x70_remote_from_auto_save_gallery() {
    run_import("x70", "1.10", "x70-110", Trial::Gallery);
}

#[test]
fn x70_remote_from_auto_save_before_acceptance() {
    run_import("x70", "1.10", "x70-110", Trial::BeforeAcceptance);
}

/// Keep the virtual network exchange with the test SD card for diagnosing a
/// failed registration. Discard SDIO firmware, buffers and other device state.
fn network(camera: &Camera) -> Value {
    use fujimod_emulator_devices::Device;
    use fujimod_emulator_parts_wifi::sdhci::SdioHost;
    camera
        .session
        .nodes
        .values()
        .find_map(|&id| {
            camera
                .session
                .board
                .inspect_device::<SdioHost, _>(id, |host| {
                    let mut state = host.fingerprint()?;
                    let endpoint = &mut state["module"]["endpoint"];
                    let mut network = endpoint["network"].take();
                    network["associated"] = endpoint["station"]["associated"].take();
                    network["commands"] = endpoint["commands"].take();
                    network["interrupt_status"] = endpoint["interrupt_status"].take();
                    for fifo in ["rx0", "rx1"] {
                        network[fifo] =
                            Value::from(endpoint[fifo].as_array().expect("RX FIFO").len());
                    }
                    Ok(network)
                })
                .ok()
        })
        .expect("SDIO station")
}

fn run_import(body: &str, version: &str, firmware: &str, trial: Trial) {
    if !is_openable(firmware) {
        eprintln!("skipped: the library holds no openable {firmware}");
        return;
    }
    let directory = std::env::temp_dir().join(format!(
        "fujimod-mcp-pc-auto-save-{firmware}-{trial:?}-{}",
        std::process::id()
    ));
    let file = directory.join(PHOTO);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, photo()).unwrap();
    let port = free_port();
    let request = OpenRequest {
        camera: serde_json::from_value(json!({
            "body": body,
            "firmware": version,
            "boot_cache": false,
            "sd_card": {"directory": directory.display().to_string()},
            "access_point": {
                "ssid": "Phone",
                "bssid": [2, 0, 0, 0, 0, 9],
                "channel": 6,
                "rcpi": 80,
                "gateway": [192, 168, 1, 1],
                "dns_servers": [[192, 168, 1, 1], [192, 168, 1, 1]],
                "hostname": "phone.test",
                "host": [192, 168, 1, 3],
                "host_port": 443,
                "local_port": 18443,
                "pc": {
                    "name": "FUJIMOD",
                    "bridge": [{"host_port": port, "camera_port": PTP_PORT}]
                }
            }
        }))
        .unwrap(),
        base: PathBuf::from("/requests"),
    };
    let (mut camera, _) = Camera::open(request).unwrap();
    let camera = &mut camera;
    // Retain the last screen on failure alongside the test SD card contents.
    let press = |camera: &mut Camera, control: &str, settle_ms: u64| {
        camera
            .press(control, crate::PressAction::Press, None, settle_ms)
            .unwrap_or_else(|error| panic!("{control}: {error}"));
        if let Some(png) = camera.latest_png() {
            std::fs::write(directory.join("screen.png"), png).unwrap();
        }
    };

    // The X100T lists PC AUTO SAVE SETTING directly on SET-UP 3.
    // The X70 nests it under CONNECTION SETTING on SET-UP 2.
    let x100t = body == "x100t";
    press(camera, "playback_button", if x100t { 3500 } else { 1500 });
    press(camera, "menu_ok_button", 1500);
    press(camera, "selector.left", 500);
    for _ in 0..if x100t { 5 } else { 4 } {
        press(camera, "selector.down", 500);
    }
    press(camera, "selector.right", 500);
    if x100t {
        // The synthetic profile starts without a wireless name. Have the
        // camera initialize DSCNAME with GENERAL SETTINGS → RESET WIRELESS
        // SETTINGS before asking it to register the PC.
        press(camera, "selector.down", 500);
        press(camera, "menu_ok_button", 1000);
        press(camera, "menu_ok_button", 1000);
        press(camera, "selector.down", 500);
        press(camera, "menu_ok_button", 1000);
        press(camera, "selector.up", 500);
        press(camera, "menu_ok_button", 12_000);
        // Reset returns to playback. SET-UP 3 wraps above PLAYBACK MENU 1.
        press(camera, "menu_ok_button", 1500);
        press(camera, "selector.left", 500);
        press(camera, "selector.up", 500);
        press(camera, "selector.right", 500);
        press(camera, "selector.down", 500);
    } else {
        for _ in 0..6 {
            press(camera, "selector.down", 500);
        }
    }
    press(camera, "menu_ok_button", 1500);
    if !x100t {
        press(camera, "selector.down", 500);
        press(camera, "menu_ok_button", 1500);
    }
    // MANUAL SETUP
    press(camera, "selector.down", 500);
    press(camera, "menu_ok_button", 3000);
    // SELECT FROM NETWORK LIST. The module's NVRAM warning row lists above Phone.
    press(camera, "menu_ok_button", 11_000);
    press(camera, "selector.down", 500);
    // Joins Phone and finds the PC: REGISTER THIS DESTINATION?
    press(
        camera,
        "menu_ok_button",
        if x100t { 26_000 } else { 21_000 },
    );
    press(camera, "menu_ok_button", 3000);
    let mut registration = network(camera);
    // Wait for the camera's callback, bounded in guest time. Record the
    // firmware's last frame even when the PC never sees a TCP connection.
    for _ in 0..6 {
        if registration["pc"]["requests"]
            .as_array()
            .is_some_and(|r| !r.is_empty())
        {
            break;
        }
        camera.run_for(5.0).unwrap();
        registration = network(camera);
    }
    if let Some(png) = camera.latest_png() {
        std::fs::write(directory.join("screen.png"), png).unwrap();
    }
    std::fs::write(
        directory.join("registration.json"),
        serde_json::to_vec_pretty(&registration).unwrap(),
    )
    .unwrap();
    let requests = &registration["pc"]["requests"];
    assert!(
        requests.as_array().is_some_and(|rows| rows
            .iter()
            .any(|row| row.as_str().is_some_and(|s| s.starts_with("REGISTER ")))),
        "no registration request, last traffic: {}",
        registration["recent"]
    );
    // REGISTRATION COMPLETED, then back to playback.
    press(camera, "menu_ok_button", 2000);
    for _ in 0..3 {
        press(camera, "disp_back_button", 1000);
    }

    // PC AUTO SAVE is on PLAYBACK MENU 3 on X100T, page 2 on X70.
    camera.run_for(if x100t { 12.0 } else { 2.0 }).unwrap();
    // DISP/BACK can leave playback in Favorites. In that case the first
    // MENU/OK exits Favorites and the second opens the playback menu.
    press(camera, "menu_ok_button", 1500);
    if boot::status(&camera.session).unwrap().menu_active == 0 {
        press(camera, "menu_ok_button", 1500);
    }
    assert_ne!(
        boot::status(&camera.session).unwrap().menu_active,
        0,
        "playback menu did not open after registration on {firmware}"
    );
    press(camera, "selector.left", 500);
    for _ in 0..if x100t { 2 } else { 1 } {
        press(camera, "selector.down", 500);
    }
    press(camera, "selector.right", 500);
    for _ in 0..if x100t { 1 } else { 4 } {
        press(camera, "selector.down", 500);
    }
    press(camera, "menu_ok_button", 2000);
    press(camera, "menu_ok_button", 15_000);
    press(camera, "menu_ok_button", 2000);

    let (sender, received) = mpsc::channel();
    let expected_name = body.to_ascii_uppercase();
    std::thread::spawn(move || sender.send(import(port, trial, expected_name)));
    let mut last = None;
    let photos = loop {
        if trial.probes_remote() {
            let word =
                |a| u32::from_le_bytes(camera.read_memory(a, 4).unwrap().try_into().unwrap());
            let state = [
                word(0x19068b8),
                word(0x19068bc),
                word(0x190378c),
                word(0x1904f60) & 0xffff,
                word(0x19047d8) >> 16,
                word(0x19390cc) & 0xffff,
                word(0x19037a4) & 0xffff,
                word(0x19037a8),
                word(0x19037b4),
            ];
            if last != Some(state) {
                eprintln!(
                    "{trial:?}: operation, lifecycle, handlers, camera, client, network step, operation code, transaction, parameter = {state:x?}, associated={}",
                    network(camera)["associated"]
                );
                last = Some(state);
            }
        }
        if let Ok(result) = received.try_recv() {
            break result.unwrap();
        }
        assert!(
            camera.session.board.now() < 400 * camera.ticks_per_second,
            "the import did not finish by 400 guest seconds"
        );
        camera.run_for(0.25).unwrap();
    };
    if trial == Trial::Saved {
        assert!(photos.is_empty());
    } else {
        assert_eq!(photos, [("DSCF0001.JPG".to_string(), photo())]);
    }
    std::fs::remove_dir_all(&directory).unwrap();
}
