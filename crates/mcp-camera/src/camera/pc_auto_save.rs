//! An emulated EXR II camera registers a virtual PC through its menus and sends it a
//! photo with PC AUTO SAVE; `fujimod-fuji-wireless` imports the photo through
//! the PC's bridge to the camera's PTP port, and the camera completes the
//! import.
use super::camera_remote::StreamPorts;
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
    Location,
    DeleteAfterImport,
    Saved,
    Direct,
    Gallery,
    BeforeAcceptance,
    Hotspot,
    Control,
    ModImport,
    DirectControl,
}
impl Trial {
    fn probes_remote(self) -> bool {
        matches!(
            self,
            Self::Direct
                | Self::Gallery
                | Self::BeforeAcceptance
                | Self::Hotspot
                | Self::Control
                | Self::DirectControl
        )
    }
}

fn connection(port: u16) -> Result<(TcpStream, Client), String> {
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
    Ok((stream, client))
}

/// Imports every photo the camera offers, connecting once the bridge listens,
/// and waits for the camera to close the connection.
fn import(
    port: u16,
    already_saved: bool,
    expected_name: String,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let (stream, client) = connection(port)?;
    let watcher = stream.try_clone().unwrap();
    let photos = futures_lite::future::block_on(async {
        let (session, camera) = connect(AssertAsync::new(stream), &client).await?;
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

fn location_sample() -> fujimod_fuji_wireless::geotag::LegacyLocation {
    fujimod_fuji_wireless::geotag::LegacyLocation::from_degrees(
        -45.5,
        90.25,
        "2026:12:17 01:02:03.004",
    )
    .unwrap()
}

/// Exercise the stock import session, without negotiating Camera Remote.
fn single_photo_import(port: u16, trial: Trial) -> Result<Vec<(String, Vec<u8>)>, String> {
    use fujimod_fuji_wireless::{
        begin_import, download, finish, gallery::Profile, geotag, object_info, progress,
    };
    let (stream, client) = connection(port)?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    futures_lite::future::block_on(async {
        let (mut session, _) = connect(AssertAsync::new(stream), &client).await?;
        assert_eq!(begin_import(&mut session).await?, 1);
        if trial == Trial::Location {
            // A successful transaction is weaker evidence than GPS in a later JPEG.
            geotag::write(&mut session, Profile::Legacy, &location_sample()).await?;
        }
        let info = object_info(&mut session, 1).await?;
        let bytes = download(&mut session, 1, &info).await?;
        progress(&mut session, 1, 1).await?;
        if trial == Trial::DeleteAfterImport {
            // Only the disposable virtual SD card. Try the single unprotected
            // original after transfer, before finish closes the session.
            assert_eq!(info.protection, 0);
            assert_eq!(bytes, photo());
            // A normal request still succeeds after the final progress update.
            assert_eq!(object_info(&mut session, 1).await?.filename, info.filename);
            let refusal = session.delete_object(1).await.unwrap_err();
            // PC AUTO SAVE replies with the explicit PTP end marker.
            assert_eq!(refusal.to_string(), "the device ended the session");
            return Ok(vec![(info.filename, bytes)]);
        }
        finish(session).await?;
        Ok(vec![(info.filename, bytes)])
    })
    .map_err(|error: fujimod_fuji_wireless::Error| error.to_string())
}

#[test]
fn the_x70_accepts_location_during_pc_auto_save() {
    run_import("x70", "1.10", "x70-110", Trial::Location);
}

#[test]
fn x70_pc_auto_save_refuses_delete_after_import() {
    run_import("x70", "1.10", "x70-110", Trial::DeleteAfterImport);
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

/// Exercise the SDK's low-level sequences directly. The high-level client
/// correctly refuses state 3 before attempting remote negotiation.
fn check_remote_entry(camera: &mut Camera, port: u16, trial: Trial, streams: [u16; 2]) {
    use fujimod_fuji_wireless::{CAMERA_STATE, begin_import, events, gallery::Profile, remote};
    let (ready, started) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let (stream, client) = connection(port).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let control = stream.try_clone().unwrap();
        futures_lite::future::block_on(async {
            let (mut session, _) = connect(AssertAsync::new(stream), &client).await.unwrap();
            if trial == Trial::Hotspot {
                use fujimod_fuji_wireless::remote_session::Shooting;
                use std::future::pending;
                let timeout = Duration::from_secs(10);
                let mut owner = Shooting::from_fujimod_auto_save(session, timeout, pending())
                    .await
                    .unwrap();
                ready.send(control).unwrap();
                let result: ImportResult<()> = async {
                    let mut media = owner
                        .start(&mut StreamPorts(streams), 4 << 20, timeout, pending())
                        .await?;
                    let view = owner.capture().unwrap();
                    let properties = view.properties()?;
                    assert!(!properties.is_empty());
                    eprintln!(
                        "capture {} descriptors {} bytes, {} settings",
                        view.transaction(),
                        view.descriptor_bytes().len(),
                        properties.len()
                    );
                    for index in 0..3 {
                        let frame = media.frame(timeout, pending()).await?;
                        eprintln!("frame {index}: {} bytes", frame.payload.len());
                        assert!(frame.payload.starts_with(&[0xff, 0xd8]));
                        assert!(frame.payload.ends_with(&[0xff, 0xd9]));
                    }
                    owner.stop(timeout, pending()).await?;
                    drop(media);
                    Ok(())
                }
                .await;
                if result.is_err() && owner.capture().is_some() {
                    let _ = owner.stop(timeout, pending()).await;
                }
                return (owner.into_session().next_transaction(), result);
            }
            if matches!(trial, Trial::BeforeAcceptance | Trial::DirectControl) {
                let mut offered = false;
                for _ in 0..100 {
                    if events(&mut session)
                        .await
                        .unwrap()
                        .contains(&(CAMERA_STATE, 3))
                    {
                        offered = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                assert!(offered, "no PC Auto Save offer");
            } else {
                assert_eq!(begin_import(&mut session).await.unwrap(), 1);
            }
            let first = session.next_transaction();
            ready.send(control).unwrap();
            let result = if trial == Trial::Gallery {
                remote::start(&mut session, Profile::LegacyRemote).await
            } else {
                remote::start_legacy(&mut session).await
            };
            if matches!(trial, Trial::Control | Trial::DirectControl)
                && let Ok(view) = &result
            {
                eprintln!(
                    "capture {} descriptors {} bytes",
                    view.transaction(),
                    view.descriptor_bytes().len()
                );
                events(&mut session).await.unwrap();
                assert!(
                    !view
                        .properties()
                        .expect("decode remote settings")
                        .is_empty()
                );
                remote::stop(&mut session, view).await.unwrap();
            }
            (session.next_transaction() - first, result.map(|_| ()))
        })
    });
    let control = loop {
        match started.try_recv() {
            Ok(socket) => break socket,
            Err(mpsc::TryRecvError::Disconnected) => panic!("peer failed before remote entry"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        assert!(camera.session.board.now() < 400 * camera.ticks_per_second);
        camera.run_for(0.25).unwrap();
    };

    // Observe after a fixed interval. No emulator input depends on firmware memory.
    if matches!(
        trial,
        Trial::Hotspot | Trial::Control | Trial::DirectControl
    ) {
        let mut last = None;
        for i in 0..200 {
            let word =
                |a| u32::from_le_bytes(camera.read_memory(a, 4).unwrap().try_into().unwrap());
            let ui = [0, 24, 76, 141, 142, 155, 159]
                .map(|n: u64| (word(0x015e4ebc + 4 * (n / 2)) >> (16 * (n % 2))) & 0xffff);
            let state = [
                word(0x019068b8),
                word(0x019068bc),
                word(0x0190378c),
                word(0x019390cc) & 0xffff,
                word(0xccad60),
                word(0x019037a4) & 0xffff,
                word(0x019037b4),
                word(0x019047d8) >> 16,
                word(0x01904f60) & 0xffff,
                word(0xca7420),
                word(0x0194c37c),
                word(0x01902f0c),
                word(0x01902f0c + 0x48),
                word(0x01902f0c + 0x50),
                word(0x01902f68),
                word(0x01902f70),
                word(0x01903288),
                word(0x019036dc),
            ];
            if last != Some((ui, state)) {
                eprintln!(
                    "{}ms UI {ui:?} service/lifecycle/handlers/step/status/PTP/param/client/camera/REC/gate/image/users/open/sending/listener/event/listener {state:x?}",
                    50 * i
                );
                last = Some((ui, state));
            }
            if peer.is_finished() {
                break;
            }
            camera.run_for(0.05).unwrap();
        }
        let net = network(camera);
        for (label, addr) in [
            ("command peer", 0x0193a01c),
            ("station peer", 0x01900370),
            ("video accept", 0x01902f70),
            ("event accept", 0x019036dc),
        ] {
            eprintln!("{label} {:02x?}", camera.read_memory(addr, 32).unwrap());
        }
        eprintln!("bridges {}", net["pc"]["bridged"]);
        for (kind, base, stride) in [("video", 0x01902fb8, 72), ("event", 0x01903318, 96)] {
            for i in 0..10 {
                let bytes = camera.read_memory(base + i * stride, 48).unwrap();
                let values = bytes
                    .chunks_exact(4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                    .collect::<Vec<_>>();
                if i == 0 || values[1] != u32::MAX || values[0] != u32::MAX {
                    eprintln!("{kind}[{i}] {values:x?}");
                }
            }
        }
        if !peer.is_finished() {
            let _ = control.shutdown(std::net::Shutdown::Both);
        }
        let (count, result) = peer.join().unwrap();
        assert!(
            result.is_ok(),
            "remote after {count} transactions: {result:?}"
        );
        assert_eq!(net["associated"], true);
        let (_, state) = last.unwrap();
        assert_eq!(state[0], 4, "remote operation");
        assert_eq!(state[2], 0x01eb51c8, "remote handlers");
        assert_eq!(state[3], 7, "UI acknowledgment");
        assert_eq!(state[9], 1, "remote recording");
        assert_eq!(state[10], 1, "dispatch enabled");
        return;
    }
    camera.run_for(5.0).unwrap();
    let pending = !peer.is_finished();
    control.shutdown(std::net::Shutdown::Both).unwrap();
    let (transactions, result) = peer.join().unwrap();
    assert!(pending && result.is_err(), "{trial:?}: {result:?}");
    assert_eq!(transactions, if trial == Trial::Gallery { 7 } else { 4 });
    assert_eq!(network(camera)["associated"], true);

    // Stock X70 1.10 overlay 4b. The PC Auto Save setter stores DF01
    // (0x01e68590) without requesting a mode transition. The handler for
    // 902B returns without replying when operations[0x90/4] is null
    // (0x01e5ded4..0x01e5dedc). A socket timeout alone proves neither.
    let word = |a| u32::from_le_bytes(camera.read_memory(a, 4).unwrap().try_into().unwrap());
    let discovery = 0x0190_67e0;
    let ptp = 0x0190_378c;
    assert_eq!(word(discovery + 0xd8), 0, "active operation");
    assert_eq!(
        word(discovery + 0xdc),
        0x01eb_4e84,
        "PC Auto Save lifecycle"
    );
    assert_eq!(word(ptp), 0x01eb_4ea8, "PC Auto Save handlers");
    assert_eq!(word(0x01eb_4ea8 + 0x90), 0, "descriptor callback");
    assert_eq!(
        word(ptp + 0x18) & 0xffff,
        u32::from(remote::GET_PROPERTY_DESCRIPTORS)
    );
    assert_eq!(word(0x0190_47d8) >> 16, 5, "requested client mode");
    assert_eq!(
        word(0x0190_4f60) & 0xffff,
        if trial == Trial::Gallery { 6 } else { 3 },
        "reported camera mode"
    );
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
    let streams = [free_port(), free_port()];
    let mut bridge = vec![json!({"host_port": port, "camera_port": PTP_PORT})];
    if trial == Trial::Hotspot {
        use fujimod_fuji_wireless::remote::{EVENT_PORT, VIDEO_PORT};
        for (host, guest) in streams.into_iter().zip([EVENT_PORT, VIDEO_PORT]) {
            bridge.push(json!({"host_port": host, "camera_port": guest}));
        }
    }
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
                    "bridge": bridge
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

    if matches!(
        trial,
        Trial::Hotspot | Trial::Control | Trial::DirectControl | Trial::ModImport
    ) {
        let mut schedule = boot::patch::Schedule::from_path(
            Some(std::path::Path::new("patch.toml")),
            &[0x00390000..0x00400000, 0x008a0000..0x02000000],
        )
        .unwrap();
        assert_eq!(
            schedule
                .advance(
                    &boot::mod_loader::BoardMachine(&camera.session.board),
                    0,
                    0,
                    camera.ticks_per_second
                )
                .unwrap(),
            None
        );
    }
    if trial.probes_remote() {
        check_remote_entry(camera, port, trial, streams);
        std::fs::remove_dir_all(&directory).unwrap();
        return;
    }

    let (sender, received) = mpsc::channel();
    let expected_name = body.to_ascii_uppercase();
    let already_saved = trial == Trial::Saved;
    std::thread::spawn(move || {
        sender.send(
            if matches!(trial, Trial::Location | Trial::DeleteAfterImport) {
                single_photo_import(port, trial)
            } else {
                import(port, already_saved, expected_name)
            },
        )
    });
    // Passive X70 1.10 observations only. Never use firmware memory to
    // drive the device or to decide when to send a protocol request.
    let mut stored = false;
    let mut applied = false;
    let mut table = 0;
    let mut observe = |camera: &Camera| {
        if trial == Trial::DeleteAfterImport {
            super::camera_remote::observe_delete_handler(camera, &mut table);
        }
        if trial == Trial::Location {
            let fix = location_sample();
            stored |= camera.read_memory(0x019047dc, 145).unwrap() == fix.encode();
            applied |= camera.read_memory(0x00cc986e, 71).unwrap() == fix.as_str().as_bytes();
        }
    };
    let photos = loop {
        observe(camera);
        match received.try_recv() {
            Ok(result) => break result.unwrap(),
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => panic!("PC AUTO SAVE peer stopped"),
        }
        assert!(
            camera.session.board.now() < 400 * camera.ticks_per_second,
            "the import did not finish by 400 guest seconds"
        );
        camera.run_for(0.25).unwrap();
    };
    if trial == Trial::Location {
        camera.run_for(5.0).unwrap();
        observe(camera);
        eprintln!("X70 location in property buffer: {stored}, in position snapshot: {applied}");
        assert!(stored);
    }
    if trial == Trial::DeleteAfterImport {
        camera.run_for(5.0).unwrap();
        let [slot] = camera.session.contacts.keys().collect::<Vec<_>>()[..] else {
            panic!("expected one X70 SD card slot");
        };
        let original = camera
            .session
            .card_read(slot, &format!("/{PHOTO}"), None, photo().len())
            .unwrap();
        assert_eq!(original, photo());
    }
    if already_saved {
        assert!(photos.is_empty());
    } else {
        assert_eq!(photos, [("DSCF0001.JPG".to_string(), photo())]);
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// Manual diagnostic with checked guest RAM changes at PC Auto Save entry.
#[test]
#[ignore = "requires an X70 library and an explicit emulator patch.toml"]
fn x70_hotspot_live_view() {
    assert!(is_openable("x70-110"));
    run_import("x70", "1.10", "x70-110", Trial::Hotspot);
}

#[test]
#[ignore = "requires an X70 library and an explicit emulator patch.toml"]
fn x70_hotspot_control() {
    assert!(is_openable("x70-110"));
    run_import("x70", "1.10", "x70-110", Trial::Control);
}

#[test]
#[ignore = "requires an X70 library and an explicit emulator patch.toml"]
fn x70_hotspot_import() {
    assert!(is_openable("x70-110"));
    run_import("x70", "1.10", "x70-110", Trial::ModImport);
}

/// The caller only waits for the offer. No import count, original, or
/// transfer progress is requested before changing services.
#[test]
#[ignore = "requires an X70 library and an explicit emulator patch.toml"]
fn x70_hotspot_without_import() {
    assert!(is_openable("x70-110"));
    run_import("x70", "1.10", "x70-110", Trial::DirectControl);
}
