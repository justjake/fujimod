use async_trait::async_trait;
use fujimod_fuji_bluetooth::*;
use std::{collections::VecDeque, sync::Mutex, time::Duration};
#[derive(Debug)]
enum Op {
    Has(Uuid, Result<bool, Error>),
    Read(Uuid, Result<Vec<u8>, Error>),
    Write(Uuid, Vec<u8>),
    Next(Uuid, Option<Vec<u8>>),
    Subscribe(Uuid, bool, Result<(), Error>),
    Secure,
    Delay,
}
struct Script {
    ops: Mutex<VecDeque<Op>>,
    max: usize,
    strict: bool,
}
impl Script {
    fn new(ops: Vec<Op>) -> Self {
        Self {
            ops: Mutex::new(ops.into()),
            max: 512,
            strict: false,
        }
    }
    fn pop(&self) -> Op {
        self.ops
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected I/O")
    }
    fn done(&self) {
        assert!(self.ops.lock().unwrap().is_empty(), "unconsumed operations");
    }
}
#[async_trait]
impl GattClient for Script {
    async fn has(&self, id: Uuid) -> Result<bool, Error> {
        let mut ops = self.ops.lock().unwrap();
        if matches!(ops.front(), Some(Op::Has(expected, _)) if *expected == id) {
            match ops.pop_front().unwrap() {
                Op::Has(_, result) => result,
                _ => unreachable!(),
            }
        } else {
            assert!(!self.strict, "unexpected characteristic discovery");
            Ok(true)
        }
    }
    async fn secure(&self) -> Result<(), Error> {
        assert!(matches!(self.pop(), Op::Secure));
        Ok(())
    }
    async fn read(&self, c: Uuid) -> Result<Vec<u8>, Error> {
        match self.pop() {
            Op::Read(id, r) => {
                assert_eq!(id, c);
                r
            }
            x => panic!("expected read, got {x:?}"),
        }
    }
    async fn write(&self, c: Uuid, b: &[u8]) -> Result<(), Error> {
        match self.pop() {
            Op::Write(id, v) => {
                assert_eq!(id, c);
                assert_eq!(v, b);
                Ok(())
            }
            x => panic!("expected write, got {x:?}"),
        }
    }
    async fn subscribe(&self, characteristic: Uuid, indication: bool) -> Result<(), Error> {
        if !self.strict {
            return Ok(());
        }
        match self.pop() {
            Op::Subscribe(id, expected_indication, result) => {
                assert_eq!(id, characteristic);
                assert_eq!(expected_indication, indication);
                result
            }
            other => panic!("expected subscription, got {other:?}"),
        }
    }
    async fn next_value(&self, c: Uuid, _: Duration) -> Result<Option<Vec<u8>>, Error> {
        match self.pop() {
            Op::Next(id, v) => {
                assert_eq!(id, c);
                Ok(v)
            }
            x => panic!("expected next, got {x:?}"),
        }
    }
    async fn delay(&self, _: Duration) -> Result<(), Error> {
        assert!(matches!(self.pop(), Op::Delay));
        Ok(())
    }
    fn maximum_write_len(&self) -> usize {
        self.max
    }
}
fn run(f: impl std::future::Future<Output = ()>) {
    futures::executor::block_on(f)
}
fn w(c: Uuid, b: &[u8]) -> Op {
    Op::Write(c, b.to_vec())
}
fn r(c: Uuid, b: &[u8]) -> Op {
    Op::Read(c, Ok(b.to_vec()))
}
fn n(c: Uuid, b: &[u8]) -> Op {
    Op::Next(c, Some(b.to_vec()))
}
fn prep(request: Uuid, state: Uuid) -> Vec<Op> {
    vec![
        Op::Next(state, None),
        Op::Next(FujiBle::FILE_TRANSACTION_STATE, None),
        w(request, &[1, 0]),
        n(state, &[1, 0]),
        w(FujiBle::FILE_PARTIAL_SIZE, &[120, 0, 0, 0]),
        w(FujiBle::FILE_INDEX, &[0, 0, 0, 0]),
    ]
}
fn info(size: u32) -> Vec<u8> {
    let mut v = vec![0; 44];
    v[..10].copy_from_slice(b"backup.dat");
    v[40..].copy_from_slice(&size.to_le_bytes());
    v
}
#[test]
fn secure_pair_retry_and_fresh_reconnect() {
    run(async {
        let mut c = Camera::new(
            Script::new(vec![
                Op::Secure,
                Op::Read(FujiBle::SECURE_STATUS, Err(Error::PairingPending)),
                Op::Delay,
                r(FujiBle::SECURE_STATUS, &[7, 150, 0, 0]),
                w(FujiBle::SECURE_STATUS, &[7, 150, 0, 32]),
                w(FujiBle::IDENTITY, b"sdk\0"),
                Op::Secure,
                r(FujiBle::SECURE_STATUS, &[9, 8, 7, 6]),
                w(FujiBle::SECURE_STATUS, &[9, 8, 7, 32]),
                w(FujiBle::IDENTITY, b"sdk\0"),
            ]),
            Options::default(),
        );
        c.register(Registration::Secure, "sdk").await.unwrap();
        c.register(Registration::Secure, "sdk").await.unwrap();
        c.into_transport().done();
    });
}
#[test]
fn basic_registration_and_controls() {
    run(async {
        let mut c = Camera::new(
            Script::new(vec![
                w(FujiBle::BASIC_TOKEN, &[1, 2, 3, 4]),
                w(FujiBle::IDENTITY, b"sdk\0"),
                w(SHUTTER, &[1, 0]),
                w(SHUTTER, &[3, 0]),
                w(SHUTTER, &[1, 0]),
                w(SHUTTER, &[2, 0]),
                w(SHUTTER, &[1, 0]),
                w(SHUTTER, &[0, 0]),
            ]),
            Options::default(),
        );
        c.register(Registration::Basic([1, 2, 3, 4]), "sdk")
            .await
            .unwrap();
        for a in [
            ShutterAction::Focus,
            ShutterAction::Press,
            ShutterAction::Release,
        ] {
            c.shutter(a).await.unwrap();
        }
        c.into_transport().done();
    });
}
#[test]
fn malformed_secure_status_stops_before_identification() {
    run(async {
        let mut c = Camera::new(
            Script::new(vec![Op::Secure, r(FujiBle::SECURE_STATUS, &[1])]),
            Options::default(),
        );
        assert!(matches!(
            c.register(Registration::Secure, "sdk").await,
            Err(Error::Malformed(_))
        ));
        c.into_transport().done();
    });
}
#[test]
fn wifi_waits_until_up_and_reads_fresh_credentials() {
    run(async {
        let mut c = Camera::new(
            Script::new(vec![
                Op::Next(FujiBle::INDICATION_1, None),
                w(FujiBle::WIFI_WAKE, &[3, 0]),
                n(FujiBle::INDICATION_1, &[2, 128]),
                n(FujiBle::INDICATION_1, &[1, 128]),
                r(FujiBle::SSID, b"Camera\0"),
                r(FujiBle::PASSWORD, b"fresh secret\0"),
            ]),
            Options::default(),
        );
        let wifi = c
            .wake_wifi(WifiRequest {
                function: WifiFunction::InCameraViewing,
                open_network: OpenNetworkPolicy::Reject,
            })
            .await
            .unwrap();
        assert_eq!(
            wifi.authentication,
            WifiAuthentication::Passphrase("fresh secret".into())
        );
        assert_eq!(wifi.ssid, "Camera");
        c.into_transport().done();
    });
}
#[test]
fn wifi_timeout_is_not_success() {
    run(async {
        let mut c = Camera::new(
            Script::new(vec![
                Op::Next(FujiBle::INDICATION_1, None),
                w(FujiBle::WIFI_WAKE, &[4, 0]),
                Op::Next(FujiBle::INDICATION_1, None),
            ]),
            Options::default(),
        );
        assert_eq!(
            c.wake_wifi(WifiRequest {
                function: WifiFunction::RemoteShooting,
                open_network: OpenNetworkPolicy::Reject
            })
            .await
            .err(),
            Some(Error::Timeout(FujiBle::INDICATION_1))
        );
        c.into_transport().done();
    });
}
#[test]
fn backup_checks_checksum_and_size() {
    run(async {
        let mut ops = prep(FujiBle::BACKUP_REQUEST, FujiBle::BACKUP_STATE);
        ops.extend([
            n(FujiBle::FILE_TRANSACTION_STATE, &[1, 0, 0, 0]),
            r(
                FujiBle::FILE_PARTIAL_DATA,
                &[255, 255, 5, 0, 0, 0, 1, 2, 3, 6, 0],
            ),
            n(FujiBle::FILE_TRANSACTION_STATE, &[3, 0, 0, 0]),
            r(FujiBle::FILE_INFORMATION, &info(3)),
            w(FujiBle::FILE_TRANSFER_RESULT, &[3, 0]),
        ]);
        let mut c = Camera::new(Script::new(ops), Options::default());
        assert_eq!(
            c.backup_settings().await.unwrap(),
            Backup {
                name: "backup.dat".into(),
                data: vec![1, 2, 3],
                wire_data: vec![1, 2, 3],
                format: TransferFormat::Plain,
                reported_size: 3,
                transport_checksum: 6,
            }
        );
        c.into_transport().done();
    });
}
#[test]
fn backup_rejects_missing_terminal() {
    run(async {
        let mut ops = prep(FujiBle::BACKUP_REQUEST, FujiBle::BACKUP_STATE);
        ops.extend([
            n(FujiBle::FILE_TRANSACTION_STATE, &[3, 0]),
            w(FujiBle::FILE_TRANSFER_RESULT, &[0, 0]),
        ]);
        let mut c = Camera::new(Script::new(ops), Options::default());
        assert!(matches!(
            c.backup_settings().await,
            Err(Error::Malformed(_))
        ));
        c.into_transport().done();
    });
}
#[test]
fn backup_rejects_corruption() {
    run(async {
        let mut ops = prep(FujiBle::BACKUP_REQUEST, FujiBle::BACKUP_STATE);
        ops.extend([
            n(FujiBle::FILE_TRANSACTION_STATE, &[1, 0]),
            r(FujiBle::FILE_PARTIAL_DATA, &[255, 255, 3, 0, 0, 0, 5, 4, 0]),
            w(FujiBle::FILE_TRANSFER_RESULT, &[0, 0]),
        ]);
        let mut c = Camera::new(Script::new(ops), Options::default());
        assert_eq!(c.backup_settings().await, Err(Error::Checksum));
        c.into_transport().done();
    });
}
#[test]
fn restore_requires_final_ack() {
    run(async {
        let data = vec![1; 121];
        let frames = restore_frames(&data).unwrap();
        let mut ops = prep(RESTORE_REQUEST, RESTORE_STATE);
        ops.extend([
            w(FujiBle::FILE_INFORMATION, &info(121)),
            n(FujiBle::FILE_TRANSACTION_STATE, &[1, 0]),
            w(FujiBle::FILE_PARTIAL_DATA, &frames[0]),
            n(FujiBle::FILE_TRANSACTION_STATE, &[2, 0]),
            w(FujiBle::FILE_PARTIAL_DATA, &frames[1]),
            n(FujiBle::FILE_TRANSACTION_STATE, &[3, 0]),
            w(FujiBle::FILE_TRANSFER_RESULT, &[3, 0]),
        ]);
        let mut c = Camera::new(Script::new(ops), Options::default());
        c.restore_settings(&data).await.unwrap();
        c.into_transport().done();
    });
}
#[test]
fn restore_early_completion_cancels() {
    run(async {
        let data = vec![1; 121];
        let mut ops = prep(RESTORE_REQUEST, RESTORE_STATE);
        ops.extend([
            w(FujiBle::FILE_INFORMATION, &info(121)),
            n(FujiBle::FILE_TRANSACTION_STATE, &[1, 0]),
            w(
                FujiBle::FILE_PARTIAL_DATA,
                &restore_frames(&data).unwrap()[0],
            ),
            n(FujiBle::FILE_TRANSACTION_STATE, &[3, 0]),
            w(FujiBle::FILE_TRANSFER_RESULT, &[2, 0]),
        ]);
        let mut c = Camera::new(Script::new(ops), Options::default());
        assert_eq!(c.restore_settings(&data).await, Err(Error::State(3)));
        c.into_transport().done();
    });
}
#[test]
fn short_mtu_rejects_before_writes() {
    run(async {
        let mut s = Script::new(vec![]);
        s.max = 128;
        let mut c = Camera::new(s, Options::default());
        assert!(matches!(
            c.restore_settings(&[0; 120]).await,
            Err(Error::Invalid(_))
        ));
        c.into_transport().done();
    });
}
#[test]
fn frames_golden() {
    assert_eq!(
        restore_frames(&[1, 2, 3]).unwrap(),
        vec![vec![255, 255, 5, 0, 0, 0, 1, 2, 3, 6, 0, 6, 0]]
    );
    assert_eq!(restore_frames(&[1; 120]).unwrap()[0].len(), 130);
}
#[test]
fn malformed_chunks_never_panic() {
    for length in 0..260 {
        let bytes = vec![255; length];
        assert!(FileChunk::parse(&bytes).is_err());
    }
    assert!(FileChunk::parse(&[0, 0, 0, 0, 0, 0, 1]).is_err());
}
#[test]
fn advertisements_and_standby() {
    let a = Advertisement::parse(&[216, 4, 2, 1, 2, 3, 4, 0], &[STANDBY_ADVERT]).unwrap();
    assert_eq!(a.kind, AdvertKind::BasicStandby);
    assert_eq!(a.token, Some([1, 2, 3, 4]));
    assert!(Advertisement::parse(&[216, 4, 2, 1], &[]).is_none());
    let a = Advertisement::parse_payload(&[1, 65, 0, 255], &[]).unwrap();
    assert!(a.matches_saved_identity(&[65, 0, 255]));
    assert!(!a.matches_saved_identity(b"A"));
}
#[test]
fn date_and_gps_vectors() {
    let t = CameraTime {
        year: 2024,
        month: 2,
        day: 29,
        hour: 1,
        minute: 2,
        second: 3,
    };
    assert_eq!(t.encode().unwrap(), [232, 7, 2, 29, 1, 2, 3]);
    assert!(CameraTime { year: 2023, ..t }.encode().is_err());
    let b = LocationFix {
        latitude_e7: -1,
        longitude_e7: 2,
        altitude_m: -3,
        utc: t,
    }
    .encode()
    .unwrap();
    assert_eq!(&b[..4], &[255; 4]);
    assert_eq!(&b[12..16], &[0; 4]);
    assert_eq!(&b[16..], &t.encode().unwrap());
}
#[test]
fn unqualified_extensions_refuse() {
    run(async {
        let mut c = Camera::new(Script::new(vec![]), Options::default());
        assert_eq!(
            c.remote(&RemoteProfile::default(), RemoteAction::MovieStart)
                .await,
            Err(Error::Unsupported)
        );
        c.into_transport().done();
    });
}

fn compressed_fixture() -> (Vec<u8>, Vec<u8>) {
    let data = vec![42; 70_524];
    let wire = encode_payload(
        &data,
        TransferFormat::Zlib,
        PayloadLimits {
            wire_bytes: 100_000,
            expanded_bytes: 100_000,
        },
    )
    .unwrap();
    (data, wire)
}
fn download_chunk(wire: &[u8]) -> Vec<u8> {
    let mut chunk = vec![255, 255];
    chunk.extend(((wire.len() + 2) as u32).to_le_bytes());
    chunk.extend(wire);
    chunk.extend(checksum(wire).to_le_bytes());
    chunk
}
#[test]
fn compressed_backup_checks_wire_sum_and_expanded_file_information() {
    run(async {
        let (data, wire) = compressed_fixture();
        let mut ops = prep(FujiBle::BACKUP_REQUEST, FujiBle::BACKUP_STATE);
        ops.extend([
            n(FujiBle::FILE_TRANSACTION_STATE, &[1, 0]),
            r(FujiBle::FILE_PARTIAL_DATA, &download_chunk(&wire)),
            n(FujiBle::FILE_TRANSACTION_STATE, &[3, 0]),
            r(FujiBle::FILE_INFORMATION, &info(data.len() as u32)),
            w(FujiBle::FILE_TRANSFER_RESULT, &[3, 0]),
        ]);
        let mut c = Camera::new(Script::new(ops), Options::default());
        let backup = c.backup_settings().await.unwrap();
        assert_eq!(backup.data, data);
        assert_eq!(backup.wire_data, wire);
        assert_eq!(backup.format, TransferFormat::Zlib);
        assert_eq!(backup.reported_size, 70_524);
        assert_eq!(backup.transport_checksum, checksum(&backup.wire_data));
        c.into_transport().done();
    });
}
#[test]
fn unchanged_compressed_restore_uses_wire_length_and_exact_wire_bytes() {
    run(async {
        let (data, wire) = compressed_fixture();
        let frames = restore_frames(&wire).unwrap();
        let mut ops = prep(RESTORE_REQUEST, RESTORE_STATE);
        ops.push(w(FujiBle::FILE_INFORMATION, &info(wire.len() as u32)));
        ops.push(n(FujiBle::FILE_TRANSACTION_STATE, &[1, 0]));
        for (index, frame) in frames.iter().enumerate() {
            ops.push(w(FujiBle::FILE_PARTIAL_DATA, frame));
            ops.push(n(
                FujiBle::FILE_TRANSACTION_STATE,
                if index + 1 == frames.len() {
                    &[3, 0]
                } else {
                    &[2, 0]
                },
            ));
        }
        ops.push(w(FujiBle::FILE_TRANSFER_RESULT, &[3, 0]));
        let backup = Backup {
            name: "backup.dat".into(),
            reported_size: data.len(),
            data,
            transport_checksum: checksum(&wire),
            wire_data: wire,
            format: TransferFormat::Zlib,
        };
        let mut c = Camera::new(Script::new(ops), Options::default());
        c.restore_backup(&backup).await.unwrap();
        c.into_transport().done();
    });
}
#[test]
fn tampered_backup_representation_is_rejected_before_writes() {
    run(async {
        let (mut data, wire) = compressed_fixture();
        data[0] ^= 1;
        let backup = Backup {
            name: "backup.dat".into(),
            reported_size: data.len(),
            data,
            transport_checksum: checksum(&wire),
            wire_data: wire,
            format: TransferFormat::Zlib,
        };
        let mut c = Camera::new(Script::new(vec![]), Options::default());
        assert!(matches!(
            c.restore_backup(&backup).await,
            Err(Error::Malformed(_))
        ));
        c.into_transport().done();
    });
}
#[test]
fn compressed_backup_expansion_limit_fails_and_cleans_up() {
    run(async {
        let (data, wire) = compressed_fixture();
        let mut ops = prep(FujiBle::BACKUP_REQUEST, FujiBle::BACKUP_STATE);
        ops.extend([
            n(FujiBle::FILE_TRANSACTION_STATE, &[1, 0]),
            r(FujiBle::FILE_PARTIAL_DATA, &download_chunk(&wire)),
            n(FujiBle::FILE_TRANSACTION_STATE, &[3, 0]),
            r(FujiBle::FILE_INFORMATION, &info(data.len() as u32)),
            w(FujiBle::FILE_TRANSFER_RESULT, &[0, 0]),
        ]);
        let options = Options {
            max_expanded_size: 1024,
            ..Options::default()
        };
        let mut c = Camera::new(Script::new(ops), options);
        assert_eq!(c.backup_settings().await, Err(Error::Limit));
        c.into_transport().done();
    });
}

#[test]
fn restore_camera_error_sends_failure_not_cancel() {
    run(async {
        let data = [1, 2, 3];
        let frame = restore_frames(&data).unwrap();
        let mut ops = prep(RESTORE_REQUEST, RESTORE_STATE);
        ops.extend([
            w(FujiBle::FILE_INFORMATION, &info(3)),
            n(FujiBle::FILE_TRANSACTION_STATE, &[1, 0]),
            w(FujiBle::FILE_PARTIAL_DATA, &frame[0]),
            n(FujiBle::FILE_TRANSACTION_STATE, &[0, 0]),
            w(FujiBle::FILE_TRANSFER_RESULT, &[0, 0]),
        ]);
        let mut c = Camera::new(Script::new(ops), Options::default());
        assert_eq!(c.restore_settings(&data).await, Err(Error::State(0)));
        c.into_transport().done();
    });
}

#[test]
fn xapp_time_fractional_offsets_and_dst_are_exact() {
    use fujimod_fuji_bluetooth::device::*;
    let utc = CameraTime {
        year: 2026,
        month: 12,
        day: 12,
        hour: 13,
        minute: 14,
        second: 15,
    };
    for (minutes, expected) in [
        (330, 550i32),
        (-210, -350),
        (345, 575),
        (-225, -375),
        (0, 0),
    ] {
        let bytes = XAppTime {
            utc,
            standard_offset_minutes: minutes,
            daylight_saving: true,
        }
        .encode()
        .unwrap();
        assert_eq!(&bytes[..7], &[0xea, 7, 12, 12, 13, 14, 15]);
        assert_eq!(&bytes[7..11], &expected.to_le_bytes());
        assert_eq!(bytes[11], 1);
    }
    for minutes in [1, 331, -721, 841] {
        assert!(
            XAppTime {
                utc,
                standard_offset_minutes: minutes,
                daylight_saving: false
            }
            .encode()
            .is_err()
        );
    }
    run(async {
        let time = XAppTime {
            utc,
            standard_offset_minutes: 330,
            daylight_saving: false,
        };
        let mut camera = Camera::new(
            Script::new(vec![w(UTC_TIMEZONE, &time.encode().unwrap())]),
            Options::default(),
        );
        camera.sync_xapp_time(time).await.unwrap();
        camera.into_transport().done();
    });
}
#[test]
fn explicit_location_enable_and_optional_device_reads() {
    use fujimod_fuji_bluetooth::device::*;
    run(async {
        let mut camera = Camera::new(
            Script::new(vec![
                r(FujiBle::LOCATION_SYNC_ENABLED, &[0, 0]),
                w(FujiBle::LOCATION_SYNC_ENABLED, &[1, 0]),
                r(FujiBle::LOCATION_SYNC_ENABLED, &[1, 0]),
                r(FujiBle::LOCATION_SYNC_ENABLED, &[]),
                r(WIFI_MAC, b"AA-BB-CC-DD-EE-FF\0"),
                r(LENS_NAME, b"Synthetic lens\0"),
                r(LENS_FIRMWARE, b"1.23\0"),
                r(POWER_KEY_STATE, &[0, 255, 2]),
                r(POWER_KEY_STATE, &[1, 2, 3]),
            ]),
            Options::default(),
        );
        assert!(camera.enable_xapp_location_sync().await.unwrap());
        assert!(!camera.enable_xapp_location_sync().await.unwrap());
        assert!(camera.enable_xapp_location_sync().await.is_err());
        let mac = camera.read_wifi_bssid().await.unwrap();
        assert_eq!(mac.octets(), [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]);
        assert!(!format!("{mac:?}").contains("AA"));
        assert_eq!(camera.read_lens_name(64).await.unwrap(), "Synthetic lens");
        assert_eq!(camera.read_lens_firmware(64).await.unwrap(), "1.23");
        let power = camera.read_power_key_state(3).await.unwrap();
        assert_eq!(power.bytes(), [0, 255, 2]);
        assert!(!format!("{power:?}").contains("255"));
        assert_eq!(camera.read_power_key_state(2).await, Err(Error::Limit));
        assert!(camera.read_lens_name(0).await.is_err());
        camera.into_transport().done();
    });
}
#[test]
fn bssid_parser_rejects_malformed_and_unicode_without_panics() {
    use fujimod_fuji_bluetooth::device::Bssid;
    for value in [
        b"".as_slice(),
        b"aa:bb:cc:dd:ee:ff",
        b"+0-BB-CC-DD-EE-FF",
        b"GG-BB-CC-DD-EE-FF",
        b"AA-BB-CC-DD-EE-F",
        "éA-BB-CC-DD-EE-F".as_bytes(),
    ] {
        assert!(Bssid::parse(value).is_err());
    }
    assert_eq!(
        Bssid::parse(b" aa-bb-cc-dd-ee-ff \0padding")
            .unwrap()
            .octets(),
        [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]
    );
}

#[test]
fn sync_prompts_consume_only_requested_queue_without_writes() {
    use device::SyncRequest::{Clock, Location};
    run(async {
        let camera = Camera::new(
            Script::new(vec![
                Op::Next(FujiBle::DATE_SYNC_STATE, Some(vec![])),
                Op::Next(FujiBle::DATE_SYNC_STATE, None),
                Op::Next(FujiBle::GEOTAG_UPDATE, Some(vec![1])),
            ]),
            Options::default(),
        );
        assert!(
            camera
                .next_sync_request(Clock, Duration::ZERO)
                .await
                .unwrap()
        );
        assert!(
            !camera
                .next_sync_request(Clock, Duration::ZERO)
                .await
                .unwrap()
        );
        assert!(
            camera
                .next_sync_request(Location, Duration::from_secs(1))
                .await
                .unwrap()
        );
        camera.into_transport().done();
    });
}

#[test]
fn only_xapp_location_encodes_ground_speed() {
    run(async {
        let fix = LocationFix {
            latitude_e7: -5_000_000,
            longitude_e7: 123_000_000,
            altitude_m: -14,
            utc: CameraTime {
                year: 2026,
                month: 6,
                day: 9,
                hour: 10,
                minute: 55,
                second: 2,
            },
        };
        let legacy = fix.encode().unwrap();
        let mut xapp = legacy;
        xapp[12..16].copy_from_slice(&[0xd2, 0x04, 0, 0]);
        let mut camera = Camera::new(
            Script::new(vec![w(LOCATION, &xapp), w(LOCATION, &legacy)]),
            Options::default(),
        );
        assert!(camera.sync_xapp_location(fix, u32::MAX).await.is_err());
        assert!(
            camera
                .sync_xapp_location(
                    LocationFix {
                        latitude_e7: i32::MAX,
                        ..fix
                    },
                    1234
                )
                .await
                .is_err()
        );
        camera.sync_xapp_location(fix, 1234).await.unwrap();
        camera.sync_location(fix).await.unwrap();
        camera.into_transport().done();
    });
}

#[test]
fn open_wifi_requires_affirmative_absence_and_explicit_permission() {
    run(async {
        for (discovery, policy, expected) in [
            (
                Ok(false),
                OpenNetworkPolicy::Reject,
                Error::Invalid("open camera network requires explicit opt-in"),
            ),
            (
                Err(Error::Transport("discovery failed".into())),
                OpenNetworkPolicy::Allow,
                Error::Transport("discovery failed".into()),
            ),
        ] {
            let mut c = Camera::new(
                Script::new(vec![Op::Has(FujiBle::PASSWORD, discovery)]),
                Options::default(),
            );
            assert_eq!(
                c.wake_wifi(WifiRequest {
                    function: WifiFunction::InCameraViewing,
                    open_network: policy
                })
                .await
                .unwrap_err(),
                expected
            );
            c.into_transport().done();
        }
        let mut c = Camera::new(
            Script::new(vec![
                Op::Has(FujiBle::PASSWORD, Ok(false)),
                Op::Next(FujiBle::INDICATION_1, None),
                w(FujiBle::WIFI_WAKE, &[3, 0]),
                n(FujiBle::INDICATION_1, &[1, 0]),
                r(FujiBle::SSID, b"private-network"),
            ]),
            Options::default(),
        );
        let credentials = c
            .wake_wifi(WifiRequest {
                function: WifiFunction::InCameraViewing,
                open_network: OpenNetworkPolicy::Allow,
            })
            .await
            .unwrap();
        assert_eq!(credentials.authentication, WifiAuthentication::Open);
        assert!(!format!("{credentials:?}").contains("private-network"));
        c.into_transport().done();
    });
}
#[test]
fn present_password_never_downgrades_to_open() {
    run(async {
        for read in [
            Ok(vec![]),
            Ok(vec![0]),
            Err(Error::Transport("read failed".into())),
        ] {
            let mut c = Camera::new(
                Script::new(vec![
                    Op::Has(FujiBle::PASSWORD, Ok(true)),
                    Op::Next(FujiBle::INDICATION_1, None),
                    w(FujiBle::WIFI_WAKE, &[3, 0]),
                    n(FujiBle::INDICATION_1, &[1, 0]),
                    r(FujiBle::SSID, b"camera"),
                    Op::Read(FujiBle::PASSWORD, read.clone()),
                ]),
                Options::default(),
            );
            let error = c
                .wake_wifi(WifiRequest {
                    function: WifiFunction::InCameraViewing,
                    open_network: OpenNetworkPolicy::Allow,
                })
                .await
                .unwrap_err();
            assert_eq!(
                error,
                read.err()
                    .unwrap_or(Error::Malformed("empty camera Wi-Fi passphrase"))
            );
            c.into_transport().done();
        }
        assert!(
            !format!("{:?}", WifiAuthentication::Passphrase("secret".into())).contains("secret")
        );
    });
}

#[test]
fn registration_checks_identity_and_payload_length_before_first_write() {
    run(async {
        let mut short = Script::new(vec![]);
        short.max = 20;
        let mut camera = Camera::new(short, Options::default());
        assert_eq!(
            camera
                .register(Registration::Basic([1; 4]), "12345678901234567890")
                .await,
            Err(Error::Limit)
        );
        camera.into_transport().done();

        let mut camera = Camera::new(
            Script::new(vec![Op::Secure, Op::Has(FujiBle::IDENTITY, Ok(false))]),
            Options::default(),
        );
        assert_eq!(
            camera.register(Registration::Secure, "PC").await,
            Err(Error::Missing(FujiBle::IDENTITY))
        );
        camera.into_transport().done();
    });
}

#[test]
fn pairing_prompt_subscriptions_require_both_and_never_write_values() {
    run(async {
        for (date, geo) in [(true, true), (false, true), (true, false), (false, false)] {
            let mut ops = vec![
                Op::Has(FujiBle::DATE_SYNC_STATE, Ok(date)),
                Op::Has(FujiBle::GEOTAG_UPDATE, Ok(geo)),
            ];
            if date && geo {
                ops.extend([
                    Op::Subscribe(FujiBle::DATE_SYNC_STATE, false, Ok(())),
                    Op::Subscribe(FujiBle::GEOTAG_UPDATE, false, Ok(())),
                ]);
            }
            let mut transport = Script::new(ops);
            transport.strict = true;
            let camera = Camera::new(transport, Options::default());
            assert_eq!(
                camera.subscribe_pairing_prompts().await.unwrap(),
                date && geo
            );
            camera.into_transport().done();
        }
    });
}

#[test]
fn pairing_prompt_errors_stop_at_the_failed_operation() {
    run(async {
        for failure in 0..4 {
            let mut ops = vec![];
            for (index, id) in [FujiBle::DATE_SYNC_STATE, FujiBle::GEOTAG_UPDATE]
                .into_iter()
                .enumerate()
            {
                ops.push(Op::Has(
                    id,
                    if index == failure {
                        Err(Error::Malformed("discovery failed"))
                    } else {
                        Ok(true)
                    },
                ));
                if index == failure {
                    break;
                }
            }
            if failure >= 2 {
                ops.push(Op::Subscribe(
                    FujiBle::DATE_SYNC_STATE,
                    false,
                    if failure == 2 {
                        Err(Error::Malformed("subscription failed"))
                    } else {
                        Ok(())
                    },
                ));
                if failure == 3 {
                    ops.push(Op::Subscribe(
                        FujiBle::GEOTAG_UPDATE,
                        false,
                        Err(Error::Malformed("subscription failed")),
                    ));
                }
            }
            let mut transport = Script::new(ops);
            transport.strict = true;
            let camera = Camera::new(transport, Options::default());
            assert!(matches!(
                camera.subscribe_pairing_prompts().await,
                Err(Error::Malformed(_))
            ));
            camera.into_transport().done();
        }
    });
}
