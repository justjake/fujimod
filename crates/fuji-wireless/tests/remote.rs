use fujimod_fuji_wireless::remote::*;
use fujimod_ptp::EventSource;
use futures_lite::{future::block_on, io::Cursor};
#[test]
fn video_header_and_payload_roundtrip() {
    block_on(async {
        let mut bytes = vec![0; 18];
        bytes[..4].copy_from_slice(&22u32.to_le_bytes());
        bytes[16..].copy_from_slice(&[254, 127]);
        bytes.extend([255, 216, 255, 217]);
        let mut stream = VideoStream::new(Cursor::new(bytes), 4);
        let frame = stream.next_frame().await.unwrap();
        assert_eq!(frame.payload, [255, 216, 255, 217]);
        assert_eq!(&frame.header[16..], &[254, 127]);
    });
}
#[test]
fn video_length_limits_and_poison() {
    block_on(async {
        for length in [0u32, 17, 10000] {
            let mut bytes = vec![0; 18];
            bytes[..4].copy_from_slice(&length.to_le_bytes());
            let mut stream = VideoStream::new(Cursor::new(bytes), 100);
            assert!(stream.next_frame().await.is_err());
            assert!(stream.next_frame().await.is_err());
        }
    });
}
#[test]
fn truncated_video_fails() {
    block_on(async {
        let mut bytes = vec![0; 18];
        bytes[..4].copy_from_slice(&22u32.to_le_bytes());
        bytes.extend([1, 2]);
        assert!(
            VideoStream::new(Cursor::new(bytes), 100)
                .next_frame()
                .await
                .is_err()
        );
    });
}
#[test]
fn event_container_is_parsed() {
    block_on(async {
        let mut bytes = 16u32.to_le_bytes().to_vec();
        bytes.extend(4u16.to_le_bytes());
        bytes.extend(0x4002u16.to_le_bytes());
        bytes.extend(99u32.to_le_bytes());
        bytes.extend(0x10000009u32.to_le_bytes());
        let mut stream = EventStream::new(Cursor::new(bytes));
        let event = stream.next_event().await.unwrap();
        assert_eq!(event.code, 0x4002);
        assert_eq!(event.transaction, 99);
        assert_eq!(event.params, [0x10000009]);
    });
}
#[test]
fn oversized_event_fails() {
    block_on(async {
        let mut bytes = vec![0; 12];
        bytes[..4].copy_from_slice(&28u32.to_le_bytes());
        assert!(
            EventStream::new(Cursor::new(bytes))
                .next_event()
                .await
                .is_err()
        );
    });
}

#[test]
fn start_stop_uses_original_open_capture_transaction() {
    use fujimod_fuji_wireless::gallery::Profile;
    use fujimod_ptp::{Container, ContainerKind, Session, Transport};
    use std::collections::VecDeque;
    struct Script {
        replies: VecDeque<Container<Vec<u8>>>,
        commands: Vec<(u16, u32, Vec<u8>)>,
    }
    impl Transport for Script {
        async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
            if c.kind == ContainerKind::Command {
                self.commands
                    .push((c.code, c.transaction, c.payload.to_vec()));
                if c.code == fujimod_ptp::GET_DEVICE_PROP_VALUE {
                    let property = u32::from_le_bytes(c.payload.try_into().unwrap());
                    let payload = if property == 0xd212 {
                        vec![0, 0]
                    } else {
                        vec![1, 0, 0, 0]
                    };
                    self.replies.push_back(Container {
                        kind: ContainerKind::Data,
                        code: c.code,
                        transaction: c.transaction,
                        payload,
                    });
                }
                self.replies.push_back(Container {
                    kind: ContainerKind::Response,
                    code: fujimod_ptp::RESPONSE_OK,
                    transaction: c.transaction,
                    payload: vec![],
                });
            }
            Ok(())
        }
        async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
            Ok(self.replies.pop_front().unwrap())
        }
    }
    block_on(async {
        let mut s = Session::attached(
            Script {
                replies: VecDeque::new(),
                commands: vec![],
            },
            31,
        );
        let capture = start(&mut s, Profile::LegacyRemote).await.unwrap();
        assert_eq!(capture.transaction(), 38);
        stop(&mut s, &capture).await.unwrap();
        let script = s.into_inner();
        let codes: Vec<u16> = script.commands.iter().map(|c| c.0).collect();
        assert_eq!(
            codes,
            [
                0x1016, 0x1015, 0x1016, 0x1015, 0x1016, 0x1015, 0x902b, 0x101c, 0x1018
            ]
        );
        assert_eq!(script.commands.last().unwrap().2, 38u32.to_le_bytes());
    });
}
