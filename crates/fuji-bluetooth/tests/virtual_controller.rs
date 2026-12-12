//! Real SDK ATT transactions through a PL011/controller with a synthetic camera
//! host script. No firmware executes and no physical Bluetooth adapter is used.
use fujimod_emulator_devices::{Cx, Device, test_host::recording::RecordingHost};
use fujimod_emulator_ip_arm::pl011::{BluetoothConfig, BluetoothModel, Central, Pl011};
use fujimod_fuji_bluetooth::{
    AdvertKind, Advertisement, Camera, CameraTime, Error, FujiBle, LOCATION, LocationFix, Options,
    Registration,
    att::{Bearer, Client},
};
use std::{collections::VecDeque, time::Duration};
const BASE: u64 = 0xff921000;

struct CameraHost {
    uart: Pl011,
    host: RecordingHost,
    exchanges: VecDeque<(Vec<u8>, Vec<u8>)>,
    completed: usize,
}
impl CameraHost {
    fn send_h4(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            let mut cx = Cx::new(&mut self.host, 0, 0, 0);
            self.uart.write(&mut cx, BASE, 4, u64::from(byte));
            assert_eq!(cx.refusal(), None);
        }
    }
    fn drain_h4(&mut self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for _ in 0..512 {
            let mut cx = Cx::new(&mut self.host, 0, 0, 0);
            if self.uart.read(&mut cx, BASE + 0x18, 4) & 0x10 != 0 {
                assert_eq!(cx.refusal(), None);
                return bytes;
            }
            bytes.push(self.uart.read(&mut cx, BASE, 4) as u8);
            assert_eq!(cx.refusal(), None);
        }
        panic!("synthetic receive exceeded bound");
    }
    fn command(&mut self, opcode: u16, parameters: &[u8]) {
        let mut frame = vec![1];
        frame.extend(opcode.to_le_bytes());
        frame.push(parameters.len() as u8);
        frame.extend(parameters);
        self.send_h4(&frame);
        let [lo, hi] = opcode.to_le_bytes();
        assert_eq!(self.drain_h4(), [4, 14, 4, 1, lo, hi, 0]);
    }
    fn new(exchanges: Vec<(Vec<u8>, Vec<u8>)>) -> (Self, Registration) {
        let mut peer = Self {
            uart: Pl011::with_bluetooth(
                BASE,
                Some(297),
                BluetoothConfig {
                    model: BluetoothModel::Standard,
                    address: [1, 2, 3, 4, 5, 6],
                },
            )
            .unwrap(),
            host: RecordingHost::default(),
            exchanges: exchanges.into(),
            completed: 0,
        };
        peer.command(0x0c03, &[]);
        peer.command(0x0c01, &[0x10, 0, 0, 0, 0, 0, 0, 0x20]);
        let mut advertising = [0; 32];
        advertising[..13].copy_from_slice(&[12, 2, 1, 6, 8, 0xff, 0xd8, 4, 2, 11, 22, 33, 44]);
        peer.command(0x2008, &advertising);
        peer.command(0x200a, &[1]);
        let report = peer.uart.bluetooth_advertisement().unwrap();
        let ad = Advertisement::parse_legacy(&report.data, &report.scan_response)
            .unwrap()
            .unwrap();
        assert_eq!(ad.kind, AdvertKind::BasicPairing);
        let registration = Registration::Basic(ad.token.unwrap());
        {
            let mut cx = Cx::new(&mut peer.host, 0, 0, 0);
            peer.uart
                .bluetooth_input(
                    &mut cx,
                    Central::Connect {
                        address: [7, 8, 9, 10, 11, 12],
                    },
                )
                .unwrap();
            assert_eq!(cx.refusal(), None);
        }
        assert_eq!(
            peer.drain_h4(),
            [
                4, 62, 19, 1, 0, 1, 0, 1, 0, 7, 8, 9, 10, 11, 12, 24, 0, 0, 0, 200, 0, 0
            ]
        );
        (peer, registration)
    }
}
fn l2cap(att: &[u8]) -> Vec<u8> {
    let mut frame = (att.len() as u16).to_le_bytes().to_vec();
    frame.extend([4, 0]);
    frame.extend(att);
    frame
}
impl Bearer for CameraHost {
    fn send(&mut self, frame: Vec<u8>) -> Result<(), Error> {
        let (request, response) = self.exchanges.pop_front().expect("unexpected ATT request");
        assert_eq!(frame, l2cap(&request));
        {
            let mut cx = Cx::new(&mut self.host, 0, 0, 0);
            self.uart
                .bluetooth_input(&mut cx, Central::Acl(frame.clone()))
                .unwrap();
            assert_eq!(cx.refusal(), None);
        }
        // The camera-side host really reads the central's complete H4 ACL packet.
        let mut expected_uart = vec![2, 1, 0x20];
        expected_uart.extend((frame.len() as u16).to_le_bytes());
        expected_uart.extend(frame);
        assert_eq!(self.drain_h4(), expected_uart);
        // The synthetic host acknowledges via UART TX, never directly to Client.
        let response = l2cap(&response);
        let mut h4 = vec![2, 1, 0];
        h4.extend((response.len() as u16).to_le_bytes());
        h4.extend(response);
        self.send_h4(&h4);
        assert_eq!(self.drain_h4(), [4, 19, 5, 1, 1, 0, 1, 0]);
        self.completed += 1;
        Ok(())
    }
    fn receive(&mut self, _: Duration) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.uart.take_bluetooth_acl())
    }
    fn now(&self) -> Duration {
        Duration::ZERO
    }
}

#[test]
fn sdk_registration_and_location_cross_uart_hci_and_att() {
    // Three write-capable 128-bit characteristic declarations at handles 1/3/5,
    // each followed by its value handle. MTU 128 accommodates this discovery page.
    let mut declarations = vec![9, 21];
    for (declaration, uuid) in [
        (1u16, FujiBle::BASIC_TOKEN),
        (3, FujiBle::IDENTITY),
        (5, LOCATION),
    ] {
        declarations.extend(declaration.to_le_bytes());
        declarations.push(8);
        declarations.extend((declaration + 1).to_le_bytes());
        declarations.extend(uuid.as_u128().to_le_bytes());
    }
    let mut location_write = vec![0x12, 6, 0];
    // latitude 1e-7 degrees, longitude -1e-7 degrees, altitude 2m, four reserved
    // bytes, then UTC 2026-01-02 03:04:05. Literal bytes independently check encoding.
    location_write.extend([
        1, 0, 0, 0, 255, 255, 255, 255, 2, 0, 0, 0, 0, 0, 0, 0, 234, 7, 1, 2, 3, 4, 5,
    ]);
    let (peer, registration) = CameraHost::new(vec![
        (vec![2, 128, 0], vec![3, 128, 0]),
        (vec![8, 1, 0, 255, 255, 3, 40], declarations),
        (vec![8, 6, 0, 255, 255, 3, 40], vec![1, 8, 6, 0, 10]),
        (vec![0x12, 2, 0, 11, 22, 33, 44], vec![0x13]),
        (vec![0x12, 4, 0, b'T', b'E', b'S', b'T', 0], vec![0x13]),
        (location_write, vec![0x13]),
    ]);
    let client = Client::discover(peer, 128, Duration::from_secs(1)).unwrap();
    let mut camera = Camera::new(client, Options::default());
    futures::executor::block_on(async {
        camera.register(registration, "TEST").await.unwrap();
        camera
            .sync_location(LocationFix {
                latitude_e7: 1,
                longitude_e7: -1,
                altitude_m: 2,
                utc: CameraTime {
                    year: 2026,
                    month: 1,
                    day: 2,
                    hour: 3,
                    minute: 4,
                    second: 5,
                },
            })
            .await
            .unwrap();
    });
    let mut peer = camera.into_transport().into_inner();
    assert!(peer.exchanges.is_empty());
    assert_eq!(peer.completed, 6);
    assert_eq!(peer.uart.take_bluetooth_acl(), None);
    assert!(peer.drain_h4().is_empty());
}
