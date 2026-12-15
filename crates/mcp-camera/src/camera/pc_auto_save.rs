//! An emulated X70 registers a virtual PC through its menus and sends it a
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

fn x70_is_openable() -> bool {
    Library::from_env()
        .is_ok_and(|library| library.firmwares().iter().any(|row| row.id == "x70-110"))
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
    already_saved: bool,
    partial: Vec<u8>,
    photos: Vec<(String, Vec<u8>)>,
}
impl Destination for Inbox {
    fn saved(&self, camera: &str, p: &Photo) -> bool {
        assert_eq!(camera, "X70");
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

/// Imports every photo the camera offers, connecting once the bridge listens,
/// and waits for the camera to close the connection.
fn import(port: u16, already_saved: bool) -> Result<Vec<(String, Vec<u8>)>, String> {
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
        let (session, camera) = connect(AssertAsync::new(stream), &client).await?;
        let mut inbox = Inbox {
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

fn press(camera: &mut Camera, control: &str, settle_ms: u64) {
    camera
        .press(control, settle_ms)
        .unwrap_or_else(|error| panic!("{control}: {error}"));
}

#[test]
fn the_x70_sends_a_photo_to_the_registered_pc() {
    run_import(false);
}

#[test]
fn the_x70_completes_when_the_pc_already_has_every_photo() {
    run_import(true);
}

fn run_import(already_saved: bool) {
    if !x70_is_openable() {
        eprintln!("skipped: the library holds no openable x70-110");
        return;
    }
    let directory = std::env::temp_dir().join(format!(
        "fujimod-mcp-pc-auto-save-{already_saved}-{}",
        std::process::id()
    ));
    let file = directory.join(PHOTO);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, photo()).unwrap();
    let port = free_port();
    let request = OpenRequest {
        camera: serde_json::from_value(json!({
            "body": "x70",
            "firmware": "1.10",
            "boot_cache": false,
            "sd_card": {"directory": directory.display().to_string()},
            "access_point": {
                "ssid": "Phone",
                "bssid": [2, 0, 0, 0, 0, 1],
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

    // SET-UP 2 > CONNECTION SETTING > PC AUTO SAVE SETTING > MANUAL SETUP.
    press(camera, "playback_button", 1500);
    press(camera, "menu_ok_button", 1500);
    press(camera, "selector.left", 500);
    for _ in 0..4 {
        press(camera, "selector.down", 500);
    }
    press(camera, "selector.right", 500);
    for _ in 0..6 {
        press(camera, "selector.down", 500);
    }
    press(camera, "menu_ok_button", 1500);
    press(camera, "selector.down", 500);
    press(camera, "menu_ok_button", 1500);
    press(camera, "selector.down", 500);
    press(camera, "menu_ok_button", 3000);
    // SELECT FROM NETWORK LIST. The module's NVRAM warning row lists above Phone.
    press(camera, "menu_ok_button", 11_000);
    press(camera, "selector.down", 500);
    // Joins Phone and finds the PC: REGISTER THIS DESTINATION?
    press(camera, "menu_ok_button", 21_000);
    press(camera, "menu_ok_button", 3000);
    // REGISTRATION COMPLETED, then back to playback.
    press(camera, "menu_ok_button", 2000);
    for _ in 0..3 {
        press(camera, "disp_back_button", 1000);
    }

    // PLAYBACK MENU 2 > PC AUTO SAVE > FUJIMOD: START PC AUTO SAVE?
    camera.run_for(2.0).unwrap();
    press(camera, "menu_ok_button", 1500);
    press(camera, "menu_ok_button", 1500);
    press(camera, "selector.left", 500);
    press(camera, "selector.down", 500);
    press(camera, "selector.right", 500);
    for _ in 0..4 {
        press(camera, "selector.down", 500);
    }
    press(camera, "menu_ok_button", 2000);
    press(camera, "menu_ok_button", 15_000);
    press(camera, "menu_ok_button", 2000);

    let (sender, received) = mpsc::channel();
    std::thread::spawn(move || sender.send(import(port, already_saved)));
    let photos = loop {
        if let Ok(result) = received.try_recv() {
            break result.unwrap();
        }
        assert!(
            camera.session.board.now() < 400 * camera.ticks_per_second,
            "the import did not finish by 400 guest seconds"
        );
        camera.run_for(0.25).unwrap();
    };
    if already_saved {
        assert!(photos.is_empty());
    } else {
        assert_eq!(photos, [("DSCF0001.JPG".to_string(), photo())]);
    }
    std::fs::remove_dir_all(&directory).unwrap();
}
