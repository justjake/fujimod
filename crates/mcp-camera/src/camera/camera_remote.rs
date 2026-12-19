//! Stock Wireless Communication, with the X70 itself hosting the network.
//! No PC AUTO SAVE registration, PC listener or firmware patches.
use super::*;
use fujimod_emulator_devices::Device;
use fujimod_emulator_parts_wifi::sdhci::SdioHost;
use fujimod_fuji_wireless::{
    Client, PTP_PORT,
    client::{Access, CameraSession, Purpose},
    connect_camera_remote, gallery,
    remote::{EVENT_PORT, VIDEO_PORT},
    remote_session::Entry,
    storage::Disk,
};
use futures_lite::{future::block_on, io::AssertAsync};
use std::{
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::Duration,
};

pub(super) struct StreamPorts(pub(super) [u16; 2]);
impl fujimod_fuji_wireless::remote_session::Connector for StreamPorts {
    type Stream = AssertAsync<TcpStream>;
    async fn connect(&mut self, port: u16) -> fujimod_fuji_wireless::Result<Self::Stream> {
        let host = match port {
            EVENT_PORT => self.0[0],
            VIDEO_PORT => self.0[1],
            _ => panic!("unexpected port {port}"),
        };
        let socket = TcpStream::connect(("127.0.0.1", host)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        Ok(AssertAsync::new(socket))
    }
}

fn phone(camera: &Camera) -> Value {
    camera
        .session
        .nodes
        .values()
        .find_map(|&id| {
            camera
                .session
                .board
                .inspect_device::<SdioHost, _>(id, |host| {
                    let mut endpoint = host.fingerprint()?["module"]["endpoint"].take();
                    let mut state = endpoint["phone"].take();
                    state["networks"] = endpoint["networks"].take();
                    state["commands"] = endpoint["commands"].take();
                    Ok(state)
                })
                .ok()
        })
        .expect("SDIO phone")
}

// Baseline 4:2:2 JPEG of a uniform gray field. Each 16x8 MCU has four
// blocks. A single zero bit codes DC difference zero and another codes
// end-of-block, so each MCU takes exactly one byte.
fn gray_jpeg(width: u16, height: u16, thumbnail: Option<&[u8]>) -> Vec<u8> {
    let mut jpeg = vec![0xff, 0xd8];
    if let Some(thumb) = thumbnail {
        // IFD0 links the Exif directory at 26 and the thumbnail IFD at 74.
        // The MakerNote at 44 contains a four-star rating, absent in GetThumb.
        let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
        exif.extend(b"\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\x4a\0\0\0");
        exif.extend(b"\x01\0\x7c\x92\x07\0\x1e\0\0\0\x2c\0\0\0\0\0\0\0");
        exif.extend(b"FUJIFILM\x0c\0\0\0\x01\0\x31\x14\x04\0\x01\0\0\0\x04\0\0\0\0\0\0\0");
        exif.extend(3u16.to_le_bytes());
        for (tag, kind, value) in [
            (0x103u16, 3u16, 6u32), // Compression: JPEG
            (0x201, 4, 116),        // JPEGInterchangeFormat, relative to TIFF
            (0x202, 4, thumb.len() as u32),
        ] {
            exif.extend(tag.to_le_bytes());
            exif.extend(kind.to_le_bytes());
            exif.extend(1u32.to_le_bytes());
            exif.extend(value.to_le_bytes());
        }
        exif.extend(0u32.to_le_bytes());
        exif.extend(thumb);
        jpeg.extend([0xff, 0xe1]);
        jpeg.extend((exif.len() as u16 + 2).to_be_bytes());
        jpeg.extend(exif);
    }
    jpeg.extend([0xff, 0xdb, 0, 67, 0]);
    jpeg.extend([1; 64]);
    jpeg.extend([0xff, 0xc0, 0, 17, 8]);
    jpeg.extend(height.to_be_bytes());
    jpeg.extend(width.to_be_bytes());
    jpeg.extend([3, 1, 0x21, 0, 2, 0x11, 0, 3, 0x11, 0]);
    for table in [0, 0x10] {
        jpeg.extend([0xff, 0xc4, 0, 20, table, 1]);
        jpeg.extend([0; 16]);
    }
    jpeg.extend([0xff, 0xda, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 63, 0]);
    jpeg.resize(
        jpeg.len() + usize::from(width / 16) * usize::from(height / 8),
        0,
    );
    jpeg.extend([0xff, 0xd9]);
    jpeg
}

struct Browse {
    root: PathBuf,
    original: Vec<u8>,
    thumbnail: Vec<u8>,
}

impl Browse {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("x70-browse-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let thumbnail = gray_jpeg(160, 120, None);
        let original = gray_jpeg(640, 480, Some(&thumbnail));
        let photos = root.join("sd-card/DCIM/100_FUJI");
        std::fs::create_dir_all(&photos).unwrap();
        std::fs::write(photos.join("DSCF0001.JPG"), &original).unwrap();
        Self {
            root,
            original,
            thumbnail,
        }
    }

    async fn verify(
        &self,
        control: &mut CameraSession<AssertAsync<TcpStream>>,
        name: &str,
        access: Access,
        timeout: Duration,
    ) {
        control
            .open_gallery(access, 10, timeout, std::future::pending())
            .await
            .expect("open stock X70 gallery");
        let (command, view) = control.gallery().unwrap();
        let profile = view.gallery.profile;
        let handles = &view.gallery.handles;
        eprintln!("X70 gallery {profile:?}: {handles:?}");
        let &[handle] = handles.as_slice() else {
            panic!("expected one JPEG")
        };
        // Inspect at original size, then bind the later selection to that identity.
        let gallery::OriginalPreview {
            info: expected,
            thumbnail: thumb,
            header,
        } = gallery::original_preview(command, profile, handle, 4 << 20, |_| None)
            .await
            .expect("inspect original and thumbnail");
        assert_eq!(expected.filename, "DSCF0001.JPG");
        assert_eq!(expected.size as usize, self.original.len());
        let thumb = thumb.expect("thumbnail");
        assert_eq!(thumb.len(), self.thumbnail.len());
        assert_eq!(thumb, self.thumbnail);
        // A partial header read must leave the gallery usable for Import.
        assert_eq!(header, self.original[..512]);
        assert_eq!(
            &header[12 + 44 + 14..12 + 44 + 26],
            &[0x31, 0x14, 4, 0, 1, 0, 0, 0, 4, 0, 0, 0]
        );
        // A hit skips GetThumb but still reads the current rating header.
        let hit = gallery::original_preview(command, profile, handle, 4 << 20, |info| {
            assert_eq!(info.filename, expected.filename);
            Some(b"cache".to_vec())
        })
        .await
        .unwrap();
        assert_eq!(hit.thumbnail.unwrap(), b"cache");
        assert_eq!(hit.header, header);
        // Only probe the disposable virtual SD card. Legacy Remote returns
        // GeneralError. Verify membership and the full original after refusal.
        assert_eq!(expected.protection, 0);
        let refusal = command.delete_object(handle).await.unwrap_err();
        assert_eq!(refusal.to_string(), "operation 0x100b returned 0x2002");
        let remaining = gallery::list_handles(command, profile, 10).await.unwrap();
        assert_eq!(remaining, [handle]);
        let mut output = None;
        let mut disk = Disk::open(self.root.join("downloads"))
            .unwrap()
            .on_published(|item, _| {
                assert_eq!(item.photo.filename, "DSCF0001.JPG");
                output = Some(item.path.clone());
            });
        let progress = gallery::download_batch(
            command,
            gallery::BatchSelection {
                gallery: &view.gallery,
                items: &[gallery::BatchItem { handle, expected }],
                camera: name,
            },
            &mut disk,
            gallery::BatchLimits {
                max_items: 1,
                max_object_bytes: self.original.len() as u32,
                max_total_bytes: self.original.len() as u64,
                item_timeout: timeout,
                cleanup_timeout: timeout,
            },
            |_| true,
        )
        .await
        .expect("download inspected original");
        assert_eq!(progress.saved, 1);
        assert_eq!(progress.bytes, self.original.len() as u64);
        drop(disk);
        let bytes = std::fs::read(output.expect("published original")).unwrap();
        assert_eq!(bytes.len(), self.original.len());
        assert_eq!(bytes, self.original);
        // Saving the original does not grant erase access either.
        let refusal = command.delete_object(handle).await.unwrap_err();
        assert_eq!(refusal.to_string(), "operation 0x100b returned 0x2002");
        assert_eq!(
            gallery::list_handles(command, profile, 10).await.unwrap(),
            [handle]
        );
        eprintln!(
            "Verified {} thumbnail and {} original bytes",
            thumb.len(),
            bytes.len()
        );
    }
}

impl Drop for Browse {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn x70_stock_camera_remote_browse() {
    run_camera_remote(Purpose::Browse);
}

#[test]
fn x70_stock_camera_remote() {
    run_camera_remote(Purpose::Remote);
}

// Read the current FAT volume, independent of cached PTP handles or the
// host files used to initialize the virtual SD card.
pub(super) fn assert_sd_photo(camera: &Camera, path: &str, expected: &[u8]) {
    let mut slots = camera.session.contacts.keys();
    let slot = slots.next().expect("X70 SD card slot");
    assert!(slots.next().is_none());
    let bytes = camera
        .session
        .card_read(slot, &format!("/{path}"), None, expected.len())
        .unwrap();
    assert_eq!(bytes, expected);
}

// Observe the stock X70 1.10 network operation table without using it to drive
// the camera. DeleteObject reads the callback at +0x28 (instruction 0x01e61418).
pub(super) fn observe_delete_handler(camera: &Camera, previous: &mut u32) {
    let word = |a| u32::from_le_bytes(camera.read_memory(a, 4).unwrap().try_into().unwrap());
    let table = word(0x0190_378c);
    if table != *previous && (0x01ce_0000..0x01f3_fc14).contains(&table) {
        eprintln!(
            "X70 PTP operations {table:#010x}, delete callback {:#010x}",
            word(u64::from(table) + 0x28)
        );
        *previous = table;
    }
}

fn run_camera_remote(purpose: Purpose) {
    if !Library::from_env().is_ok_and(|lib| lib.firmwares().iter().any(|row| row.id == "x70-110")) {
        eprintln!("skipped: the library holds no openable x70-110");
        return;
    }
    let browse = (purpose == Purpose::Browse).then(Browse::new).map(Arc::new);
    let ports =
        [PTP_PORT, EVENT_PORT, VIDEO_PORT].map(|_| TcpListener::bind("127.0.0.1:0").unwrap());
    let [port, events, video] = ports.map(|listener| listener.local_addr().unwrap().port());
    let (mut camera, ip) = hosted(browse.as_deref(), port, events, video);
    let lease = phone(&camera)["dhcp"]["Bound"].clone();
    // Connect and close once just as Companion discovery does. The user's
    // subsequent remote session needs explicit approval on the X70.
    for approved in [false, true] {
        let (ready, request) = std::sync::mpsc::channel();
        let browse = browse.clone();
        let peer = std::thread::spawn(move || {
            block_on(async move {
                let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let client = Client::camera_remote("Fujimod", Ipv4Addr::from(ip)).unwrap();
                let (session, camera) = connect_camera_remote(AssertAsync::new(stream), &client)
                    .await
                    .unwrap();
                assert!(camera.name.contains("X70"), "{}", camera.name);
                let mut control = CameraSession::new(session, purpose);
                if approved {
                    ready.send(()).unwrap();
                    let access = Access {
                        polls: 100,
                        interval: Duration::from_millis(50),
                    };
                    let timeout = Duration::from_secs(10);
                    if let Some(browse) = browse {
                        browse
                            .verify(&mut control, &camera.name, access, timeout)
                            .await;
                    } else {
                        control
                            .start_remote(
                                &mut StreamPorts([events, video]),
                                Entry::LegacyDirect,
                                access,
                                4 << 20,
                                timeout,
                                std::future::pending(),
                            )
                            .await
                            .unwrap();
                        let remote = control.remote().unwrap();
                        let frame = remote
                            .streams
                            .frame(timeout, std::future::pending())
                            .await
                            .unwrap();
                        assert!(frame.payload.starts_with(&[0xff, 0xd8]));
                        assert!(frame.payload.ends_with(&[0xff, 0xd9]));
                        eprintln!("Live view: {} bytes", frame.payload.len());
                    }
                }
                control.close(Duration::from_secs(3)).await.unwrap();
            })
        });
        let mut table = 0;
        for _ in 0..160 {
            if approved && purpose == Purpose::Browse {
                observe_delete_handler(&camera, &mut table);
            }
            if peer.is_finished() {
                break;
            }
            if request.try_recv().is_ok() {
                camera.run_for(1.0).unwrap();
                camera
                    .press("menu_ok_button", crate::PressAction::Press, None, 400)
                    .unwrap();
            }
            camera.run_for(0.15).unwrap();
        }
        assert!(peer.is_finished(), "{}", phone(&camera));
        peer.join().unwrap();
        if !approved {
            // Discovery must leave the AP usable while the user picks an action.
            camera.run_for(10.0).unwrap();
            assert_eq!(phone(&camera)["dhcp"]["Bound"], lease);
        }
    }
    if let Some(browse) = browse {
        camera.run_for(5.0).unwrap();
        assert_sd_photo(&camera, "DCIM/100_FUJI/DSCF0001.JPG", &browse.original);
    }
}

fn hosted(browse: Option<&Browse>, port: u16, events: u16, video: u16) -> (Camera, [u8; 4]) {
    // The MT5931 scan needs a neighboring beacon for channel selection.
    // Only the virtual phone bridges TCP to the camera itself.
    let nearby = json!({
        "ssid": "Neighbor", "bssid": [2, 0, 0, 0, 0, 1],
        "channel": 6, "rcpi": 80, "gateway": [192, 168, 4, 1],
        "dns_servers": [[192, 168, 4, 1], [192, 168, 4, 1]],
        "hostname": "neighbor.test", "host": [192, 168, 4, 3],
        "host_port": 443, "local_port": 18443
    });
    let request = OpenRequest {
        camera: serde_json::from_value(json!({
            "body": "x70", "firmware": "1.10", "boot_cache": false, "access_point": nearby,
            "sd_card": browse.as_ref().map(|b| json!({"directory": b.root.join("sd-card")})),
            "phone": {
                "address": [2, 0, 0, 0, 0, 9],
                "bridge": [
                    {"host_port": port, "camera_port": PTP_PORT},
                    {"host_port": events, "camera_port": EVENT_PORT},
                    {"host_port": video, "camera_port": VIDEO_PORT}
                ]
            }
        }))
        .unwrap(),
        base: PathBuf::from("/requests"),
    };
    let (mut camera, _) = Camera::open(request).unwrap();
    camera.run_for(1.0).unwrap();
    camera
        .press("wifi_button", crate::PressAction::Press, None, 5000)
        .unwrap();
    for _ in 0..15 {
        if !phone(&camera)["dhcp"]["Bound"].is_null() {
            break;
        }
        camera.run_for(1.0).unwrap();
    }
    let state = phone(&camera);
    assert!(state["ssid"].as_str().unwrap().starts_with("FUJIFILM-X70-"));
    let lease = &state["dhcp"]["Bound"];
    assert_eq!(lease["server"], json!([192, 168, 0, 1]), "{state}");
    let ip: [u8; 4] = serde_json::from_value(lease["address"].clone()).unwrap();
    eprintln!("X70 lease {lease}");
    assert!(fujimod_fuji_wireless::camera_remote_local(ip.into()));
    camera.run_for(0.5).unwrap();
    (camera, ip)
}

/// External operator for PlaybackPeerTests.testStockCameraRemote. The iOS
/// simulator runs Companion's discovery, Review, PhotoKit and receipt lookup.
#[test]
#[ignore = "requires the iOS Companion UI test on loopback TCP port 55740"]
fn x70_companion_review_peer() {
    let browse = Browse::new();
    // Always cross the 24-photo page boundary. By default the files have
    // identical timestamps, sizes and contents, differing only by name.
    let destination = browse.root.join("sd-card/DCIM/100_FUJI");
    let samples = std::env::var_os("COMPANION_REVIEW_JPEGS").map(PathBuf::from);
    for number in 1..=26 {
        let name = format!("DSCF{number:04}.JPG");
        let path = destination.join(&name);
        if let Some(source) = samples
            .as_ref()
            .map(|d| d.join(&name))
            .filter(|p| p.exists())
        {
            std::fs::copy(source, path).unwrap();
        } else {
            std::fs::write(path, &browse.original).unwrap();
        }
    }
    let (mut camera, _) = hosted(Some(&browse), PTP_PORT, EVENT_PORT, VIDEO_PORT);
    eprintln!("Waiting for Companion Review");
    let mut confirmed = 0;
    let mut restarted = false;
    // XCTest and PhotoKit run on wall time even when the firmware runs faster.
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(150) {
        camera.run_for(0.1).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let state = phone(&camera);
        let connections = state["tcp"].as_array().unwrap();
        assert_eq!(state["bridge_failed"], false);
        // Closing the PTP session powers down the stock access point.
        // Start a fresh camera session with the same SD card for relaunch.
        if confirmed == 1 && !restarted && state["phase"] == "Idle" {
            drop(camera);
            (camera, _) = hosted(Some(&browse), PTP_PORT, EVENT_PORT, VIDEO_PORT);
            restarted = true;
            continue;
        }
        if confirmed == 2 && state["phase"] == "Idle" {
            return;
        }
        if connections.is_empty() {
            std::thread::sleep(Duration::from_millis(75));
            continue;
        }
        // The first connection is discovery. Approve subsequent requests
        // after the client opens its PTP session.
        let last = connections.last().unwrap();
        if connections.len() >= 2
            && confirmed == usize::from(restarted)
            && last["received"]["bytes"].as_u64().unwrap_or(0) >= 80
        {
            camera.run_for(1.0).unwrap();
            camera
                .press("menu_ok_button", crate::PressAction::Press, None, 400)
                .unwrap();
            confirmed += 1;
            eprintln!("Confirmed gallery {confirmed}");
        }
    }
    panic!("Companion did not finish both visits: {}", phone(&camera));
}
