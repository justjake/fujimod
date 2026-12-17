//! Stock Wireless Communication, with the X70 itself hosting the network.
//! No PC AUTO SAVE registration, PC listener or firmware patches.
use super::*;
use fujimod_emulator_devices::Device;
use fujimod_emulator_parts_wifi::sdhci::SdioHost;
use fujimod_fuji_wireless::{
    Client, PTP_PORT,
    client::{CameraSession, Purpose},
    connect_camera_remote,
};
use futures_lite::{future::block_on, io::AssertAsync};
use std::{
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::Duration,
};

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
                    state["history"] = endpoint["history"].take();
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
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let nearby = json!({
        "ssid": "Neighbor", "bssid": [2, 0, 0, 0, 0, 1],
        "channel": 6, "rcpi": 80, "gateway": [192, 168, 4, 1],
        "dns_servers": [[192, 168, 4, 1], [192, 168, 4, 1]],
        "hostname": "neighbor.test", "host": [192, 168, 4, 3],
        "host_port": 443, "local_port": 18443
    });
    let request = OpenRequest {
        camera: serde_json::from_value(json!({
            "body":"x70", "firmware":"1.10", "boot_cache":false, "access_point":nearby,
            "phone":{"address":[2,0,0,0,0,9],"bridge":[{"host_port":port,"camera_port":PTP_PORT}]}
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
    if let Some(png) = camera.latest_png() {
        let screen = std::env::temp_dir().join(format!("x70-remote-{}.png", std::process::id()));
        std::fs::write(&screen, png).unwrap();
        eprintln!("Wireless Communication screen: {}", screen.display());
    }
    let state = phone(&camera);
    let lease = &state["dhcp"]["Bound"];
    assert_eq!(lease["server"], json!([192, 168, 0, 1]), "{state}");
    let ip: [u8; 4] = serde_json::from_value(lease["address"].clone()).unwrap();
    eprintln!("X70 lease {lease}");
    assert_ne!(ip, [0; 4]);
    camera.run_for(0.5).unwrap();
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
            control.close(Duration::from_secs(3)).await.unwrap();
        })
    });
    for _ in 0..100 {
        if peer.is_finished() {
            break;
        }
        camera.run_for(0.15).unwrap();
    }
    assert!(peer.is_finished(), "{}", phone(&camera));
    let result = peer.join();
    camera.run_for(1.0).unwrap();
    eprintln!("phone after check: {}", phone(&camera));
    result.unwrap();
}
