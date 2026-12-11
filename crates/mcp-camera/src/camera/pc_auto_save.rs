//! An emulated X70 registers a virtual PC through its menus and sends it a
//! photo with PC AUTO SAVE; `fujimod-fuji-wireless` imports the photo through
//! the PC's bridge to the camera's PTP port.
use super::*;
use fujimod_fuji_wireless::{
    Client, PTP_PORT, begin_import, connect, download, object_handles, object_info,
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

/// Imports every photo the camera offers, connecting once the bridge listens.
fn import(port: u16) -> Result<Vec<(String, Vec<u8>)>, String> {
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
    futures_lite::future::block_on(async {
        let (mut session, camera) = connect(AssertAsync::new(stream), &client).await?;
        assert_eq!(camera.name, "X70");
        begin_import(&mut session).await?;
        let mut photos = vec![];
        for handle in object_handles(&mut session).await? {
            let info = object_info(&mut session, handle).await?;
            photos.push((info.filename, download(&mut session, handle).await?));
        }
        Ok(photos)
    })
    .map_err(|error: fujimod_fuji_wireless::Error| error.to_string())
}

fn press(camera: &mut Camera, control: &str, settle_ms: u64) {
    camera
        .press(control, settle_ms)
        .unwrap_or_else(|error| panic!("{control}: {error}"));
}

#[test]
fn the_x70_sends_a_photo_to_the_registered_pc() {
    if !x70_is_openable() {
        eprintln!("skipped: the library holds no openable x70-110");
        return;
    }
    let directory =
        std::env::temp_dir().join(format!("fujimod-mcp-pc-auto-save-{}", std::process::id()));
    let file = directory.join(PHOTO);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, photo()).unwrap();
    let port = free_port();
    let request = OpenRequest {
        camera: serde_json::from_value(json!({
            "body": "x70",
            "firmware": "1.10",
            // Presses confirm through completed-store hooks, which Dynarmic lacks.
            "engine": "unicorn",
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
    std::thread::spawn(move || sender.send(import(port)));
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
    assert_eq!(photos, [("DSCF0001.JPG".to_string(), photo())]);
    std::fs::remove_dir_all(&directory).unwrap();
}
