use fujimod_fuji_ptp::{battery::*, controls::Control};
use fujimod_ptp::*;
use futures_lite::future::block_on;
use std::collections::VecDeque;
fn info(model: &str, firmware: &str) -> DeviceInfo {
    DeviceInfo {
        manufacturer: "FUJIFILM".into(),
        model: model.into(),
        device_version: firmware.into(),
        operations: vec![GET_DEVICE_PROP_DESC],
        properties: vec![0x5001, 0xd242, 0xd36a, 0xd36b],
        ..Default::default()
    }
}
struct Script(VecDeque<(u16, u16, Vec<u8>)>);
fn device_bytes(info: &DeviceInfo) -> Vec<u8> {
    let mut b = vec![0; 8];
    write_string(&mut b, "");
    b.extend([0, 0]);
    for values in [
        &info.operations,
        &info.events,
        &info.properties,
        &info.capture_formats,
        &info.image_formats,
    ] {
        b.extend((values.len() as u32).to_le_bytes());
        for v in values {
            b.extend(v.to_le_bytes());
        }
    }
    for value in [
        &info.manufacturer,
        &info.model,
        &info.device_version,
        &info.serial_number,
    ] {
        write_string(&mut b, value);
    }
    b
}
fn session(info: DeviceInfo, steps: Vec<(u16, u16, Vec<u8>)>) -> Session<ManagedTransport<Script>> {
    let mut all = vec![(0, RESPONSE_OK, device_bytes(&info))];
    all.extend(steps);
    Session::attached(ManagedTransport::new(Script(all.into())), 1)
}
impl TransactionHandler for Script {
    async fn transact(
        &mut self,
        c: Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> Result<Vec<Container<Vec<u8>>>> {
        assert!(matches!(c.code, GET_DEVICE_PROP_DESC | GET_DEVICE_INFO));
        assert!(data.is_none());
        let (prop, code, bytes) = self.0.pop_front().expect("unexpected I/O");
        if prop == 0 {
            assert_eq!(c.code, GET_DEVICE_INFO);
            assert!(c.payload.is_empty());
        } else {
            assert_eq!(c.code, GET_DEVICE_PROP_DESC);
            assert_eq!(c.payload, u32::from(prop).to_le_bytes());
        }
        let mut replies = vec![];
        if !bytes.is_empty() {
            replies.push(Container {
                kind: ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload: bytes,
            });
        }
        replies.push(Container {
            kind: ContainerKind::Response,
            code,
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(replies)
    }
}
fn descriptor(code: u16, value: Value) -> Vec<u8> {
    let mut bytes = code.to_le_bytes().to_vec();
    bytes.extend(
        match value.data_type() {
            DataType::U32 => 6u16,
            DataType::String => 0xffff,
            _ => panic!("fixture type"),
        }
        .to_le_bytes(),
    );
    bytes.push(0);
    bytes.extend(value.encode().unwrap());
    bytes.extend(value.encode().unwrap());
    bytes.push(0);
    bytes
}
#[test]
fn exact_model_shapes_only_without_percentage_inference() {
    let rf = info("GFX100RF", "1.12");
    let s = info("GFX100S", "1.10");
    assert_eq!(
        decode(&rf, 0xd36b, &Value::String("53,0,0".into())),
        Encoding::Gfx100Rf112Fields([53, 0, 0])
    );
    assert_eq!(
        decode(&s, 0xd36b, &Value::String("53,0,0,0".into())),
        Encoding::Gfx100S110Fields([53, 0, 0, 0])
    );
    for value in [
        "53,0,0,0",
        "53,0",
        "+53,0,0",
        "53, 0,0",
        "53,0,0\0",
        "4294967296,0,0",
        "",
    ] {
        assert_eq!(
            decode(&rf, 0xd36b, &Value::String(value.into())),
            Encoding::Opaque
        );
    }
    assert_eq!(
        decode(
            &info("GFX100RF", "1.13"),
            0xd36b,
            &Value::String("53,0,0".into())
        ),
        Encoding::Opaque
    );
    for code in [0x5001, 0xd242, 0xd36a] {
        assert_eq!(decode(&rf, code, &Value::U32(10)), Encoding::Opaque);
    }
}
#[test]
fn measured_gfx_descriptors_and_refusals_are_preserved_without_writes() {
    block_on(async {
        let mut s = session(
            info("GFX100RF", "1.12"),
            vec![
                (0x5001, DEVICE_PROP_NOT_SUPPORTED, vec![]),
                (0xd242, 0x2002, vec![]),
                (0xd36a, RESPONSE_OK, descriptor(0xd36a, Value::U32(10))),
                (
                    0xd36b,
                    RESPONSE_OK,
                    descriptor(0xd36b, Value::String("53,0,0".into())),
                ),
            ],
        );
        let readings = read(&mut s, Limits::default(), || false).await.unwrap();
        assert!(matches!(
            readings[0].observation,
            Observation::Refused(DEVICE_PROP_NOT_SUPPORTED)
        ));
        assert!(matches!(
            readings[1].observation,
            Observation::Refused(0x2002)
        ));
        assert!(
            matches!(&readings[2].observation,Observation::Described{property,encoding:Encoding::Opaque} if property.current==Value::U32(10))
        );
        assert!(matches!(
            readings[3].observation,
            Observation::Described {
                encoding: Encoding::Gfx100Rf112Fields([53, 0, 0]),
                ..
            }
        ));
        assert_eq!(readings[3].control, Control::BatteryInfo2);
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn bounds_wrong_codes_cancellation_and_unknown_layouts_fail_closed() {
    block_on(async {
        for (bytes, ok) in [
            (vec![1, 0x50, 0xff], true),
            (vec![1; 4097], false),
            (vec![2, 0x50], false),
        ] {
            let mut device = info("X-T5", "4.20");
            device.properties = vec![0x5001];
            let mut s = session(device, vec![(0x5001, RESPONSE_OK, bytes.clone())]);
            let result = read(&mut s, Limits::default(), || false).await;
            assert_eq!(result.is_ok(), ok);
            if let Ok(readings) = result {
                assert!(
                    matches!(&readings[0].observation,Observation::OpaqueDescriptor(raw) if raw==&bytes)
                );
                assert!(matches!(
                    readings[1].observation,
                    Observation::NotAdvertised
                ));
            }
            assert!(s.into_inner().into_inner().0.is_empty());
        }
        let mut s = Session::attached(ManagedTransport::new(Script(VecDeque::new())), 1);
        assert!(read(&mut s, Limits::default(), || true).await.is_err());
        assert!(
            read(&mut s, Limits { response_bytes: 0 }, || false)
                .await
                .is_err()
        );
        assert!(s.into_inner().into_inner().0.is_empty());
        let mut s = session(info("GFX100RF", "1.12"), vec![]);
        assert!(
            read(&mut s, Limits { response_bytes: 2 }, || false)
                .await
                .is_err()
        );
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn fresh_session_identity_controls_decoding_and_cancellation_stops_between_requests() {
    block_on(async {
        let mut device = info("GFX100RF", "future");
        device.properties = vec![0xd36b];
        let mut s = session(
            device,
            vec![(
                0xd36b,
                RESPONSE_OK,
                descriptor(0xd36b, Value::String("53,0,0".into())),
            )],
        );
        assert!(matches!(
            read(&mut s, Limits::default(), || false).await.unwrap()[3].observation,
            Observation::Described {
                encoding: Encoding::Opaque,
                ..
            }
        ));
        let mut s = session(info("GFX100RF", "1.12"), vec![]);
        let mut checks = 0;
        assert!(
            read(&mut s, Limits::default(), || {
                checks += 1;
                checks > 1
            })
            .await
            .is_err()
        );
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
