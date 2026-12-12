use fujimod_ptp::*;
use futures_lite::future::block_on;

#[test]
fn descriptor_width_signed_range_and_array_bounds() {
    let descriptor = Property::parse(&[
        0x20, 0xd3, 3, 0, 1, 0, 0, 0xfe, 0xff, 1, 0xfc, 0xff, 4, 0, 2, 0,
    ])
    .unwrap();
    assert_eq!(descriptor.current, Value::I16(-2));
    assert!(descriptor.accepts(&Value::I16(-4)));
    assert!(descriptor.accepts(&Value::I16(2)));
    assert!(!descriptor.accepts(&Value::I16(3)));
    assert!(!descriptor.accepts(&Value::U16(2)));
    let array = DataType::from_code(0x4004).unwrap();
    let bytes = [2, 0, 0, 0, 1, 0, 2, 0];
    assert_eq!(array.decode(&bytes).unwrap().encode().unwrap(), bytes);
    assert!(array.decode(&[255; 4]).is_err());
    assert!(Value::String("😀".repeat(128)).encode().is_err());
    assert!(Property::parse(&[1, 2, 2, 0, 1, 0, 1, 2, 0xff, 0xff]).is_err());
}

#[test]
fn extended_datasets_roundtrip() {
    let info = ObjectInfo {
        storage: 7,
        format: 0x3801,
        thumb_size: 320,
        filename: "山.JPG".into(),
        keywords: "photo".into(),
        ..Default::default()
    };
    assert_eq!(ObjectInfo::parse(&info.encode().unwrap()).unwrap(), info);
    let mut bytes = vec![0; 6];
    bytes.extend((1u64 << 40).to_le_bytes());
    bytes.extend([0; 14]);
    assert_eq!(StorageInfo::parse(&bytes).unwrap().capacity, 1u64 << 40);
    let mut device = vec![0; 11];
    device.extend(1u32.to_le_bytes());
    device.extend(GET_THUMB.to_le_bytes());
    device.extend([0; 16]);
    for s in ["FUJIFILM", "X-T5", "4.31", "123"] {
        write_string(&mut device, s);
    }
    let device = DeviceInfo::parse(&device).unwrap();
    assert_eq!(device.operations, [GET_THUMB]);
    assert_eq!(device.serial_number, "123");
}

struct Host;
impl TransactionHandler for Host {
    async fn transact(
        &mut self,
        c: Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> Result<Vec<Container<Vec<u8>>>> {
        let tid = c.transaction;
        let mut replies = vec![];
        match c.code {
            GET_THUMB => {
                assert_eq!(c.payload, 27u32.to_le_bytes());
                replies.push(Container {
                    kind: ContainerKind::Event,
                    code: 0x4002,
                    transaction: u32::MAX,
                    payload: 99u32.to_le_bytes().to_vec(),
                });
                replies.push(Container {
                    kind: ContainerKind::Data,
                    code: c.code,
                    transaction: tid,
                    payload: vec![1, 2, 3],
                });
            }
            SET_DEVICE_PROP_VALUE => assert_eq!(data, Some(vec![0xfe, 0xff])),
            _ => panic!(),
        }
        replies.push(Container {
            kind: ContainerKind::Response,
            code: RESPONSE_OK,
            transaction: tid,
            payload: vec![],
        });
        Ok(replies)
    }
}
#[test]
fn managed_transaction_preserves_interleaved_event_and_outgoing_data() {
    block_on(async {
        let mut s = Session::attached(ManagedTransport::new(Host), 8);
        assert_eq!(s.thumbnail(27).await.unwrap(), [1, 2, 3]);
        assert_eq!(s.take_event().unwrap().params, [99]);
        let p = Property::parse(&[0x20, 0xd3, 3, 0, 1, 0, 0, 0, 0, 2, 1, 0, 0xfe, 0xff]).unwrap();
        assert!(s.set_property(&p, &Value::I16(5)).await.is_err());
        s.set_property(&p, &Value::I16(-2)).await.unwrap();
        assert_eq!(s.next_transaction(), 10);
        assert!(s.delete_object(u32::MAX).await.is_err());
    });
}
#[test]
fn interrupt_event_checks_header_and_length() {
    let event = [16, 0, 0, 0, 4, 0, 2, 0x40, 0, 0, 0, 0, 10, 0, 0, 0];
    assert_eq!(Event::parse(&event).unwrap().params, [10]);
    assert!(Event::parse(&event[..15]).is_err());
}
