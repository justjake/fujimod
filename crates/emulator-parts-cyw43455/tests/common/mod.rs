use fujimod_emulator_parts_wifi_network::{pc::PcOptions, virtual_network::AccessPoint};

pub const MAC: [u8; 6] = [2, 0, 0, 0, 0, 2];
pub const PC: [u8; 6] = [2, 80, 67, 0, 0, 2];
pub const CAMERA_IP: [u8; 4] = [192, 168, 4, 100];
pub const PC_IP: [u8; 4] = [192, 168, 4, 10];

pub fn ap() -> AccessPoint {
    AccessPoint {
        ssid: "Test".into(),
        bssid: [2, 0, 0, 0, 0, 1],
        channel: 6,
        rcpi: 180,
        gateway: [CAMERA_IP[0], CAMERA_IP[1], CAMERA_IP[2], 1],
        dns_servers: [[192, 168, 4, 1], [192, 168, 4, 2]],
        hostname: "pc.test".into(),
        host: PC_IP,
        host_port: 443,
        local_port: 8080,
        wpa2_passphrase: None,
        ntp: None,
        pc: Some(PcOptions {
            name: "FUJIMOD-PC".into(),
            mac: PC,
            bridge: vec![],
        }),
    }
}
