//! Stock Wireless Communication, with the X70 itself hosting the network.
//! No PC AUTO SAVE registration, PC listener or firmware patches.
use super::*;
use fujimod_emulator_devices::Device;
use fujimod_emulator_parts_wifi::sdhci::SdioHost;
use fujimod_fuji_wireless::{
    Client, PTP_PORT,
    client::{Access, CameraSession, Purpose},
    connect_camera_remote,
    remote::{EVENT_PORT, VIDEO_PORT},
    remote_session::Entry,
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

#[test]
fn x70_stock_camera_remote() {
    if !Library::from_env().is_ok_and(|lib| lib.firmwares().iter().any(|row| row.id == "x70-110")) {
        eprintln!("skipped: the library holds no openable x70-110");
        return;
    }
    let ports =
        [PTP_PORT, EVENT_PORT, VIDEO_PORT].map(|_| TcpListener::bind("127.0.0.1:0").unwrap());
    let [port, events, video] = ports.map(|listener| listener.local_addr().unwrap().port());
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
    // Connect and close once just as Companion discovery does. The user's
    // subsequent remote session needs explicit approval on the X70.
    for live in [false, true] {
        let (ready, request) = std::sync::mpsc::channel();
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
                let mut control = CameraSession::new(session, Purpose::Remote);
                if live {
                    ready.send(()).unwrap();
                    let access = Access {
                        polls: 100,
                        interval: Duration::from_millis(50),
                    };
                    let timeout = Duration::from_secs(10);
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
                control.close(Duration::from_secs(3)).await.unwrap();
            })
        });
        for _ in 0..160 {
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
        if !live {
            // Discovery must leave the AP usable while the user picks an action.
            camera.run_for(10.0).unwrap();
            assert_eq!(phone(&camera)["dhcp"]["Bound"], *lease);
        }
    }
}
