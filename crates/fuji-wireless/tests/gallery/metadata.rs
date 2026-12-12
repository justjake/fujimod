use super::*;
use fujimod_ptp::GET_OBJECT_PROP_VALUE;
fn prop(handle: u32, code: u32, bytes: Vec<u8>) -> Step {
    operation(GET_OBJECT_PROP_VALUE, vec![handle, code], bytes)
}
fn string(value: &str) -> Vec<u8> {
    let units: Vec<_> = value.encode_utf16().collect();
    let mut bytes = vec![(units.len() + 1) as u8];
    for unit in units {
        bytes.extend(unit.to_le_bytes());
    }
    bytes.extend([0, 0]);
    bytes
}
#[test]
fn quick_browse_reads_size_name_date_without_object_info() {
    block_on(async {
        let mut s = Session::attached(
            Script::new(vec![
                prop(1, 0xdc04, 5_000_000_000u64.to_le_bytes().to_vec()),
                prop(1, 0xdc07, string("../camera.JPG")),
                prop(1, 0xdc08, string("20260102T030405")),
                prop(2, 0xdc04, 123u32.to_le_bytes().to_vec()),
                prop(2, 0xdc07, string("two.RAF")),
                prop(2, 0xdc08, string("")),
            ]),
            1,
        );
        let mut reader = MetadataReader::new(&mut s, Profile::XApp);
        let first = reader.read(1).await.unwrap();
        assert_eq!(first.size, 5_000_000_000);
        assert_eq!(first.filename, "../camera.JPG");
        assert_eq!(first.capture_date.as_deref(), Some("20260102T030405"));
        assert_eq!(first.source, MetadataSource::ObjectProperties);
        assert_eq!(reader.read(2).await.unwrap().capture_date, None);
        assert!(reader.uses_object_properties());
        s.into_inner().done();
    });
}
#[test]
fn malformed_required_property_disables_fast_path_for_session() {
    block_on(async {
        for malformed in [vec![], vec![1, 2, 3], vec![0; 8], vec![0; 9]] {
            let mut s = Session::attached(
                Script::new(vec![
                    prop(1, 0xdc04, malformed),
                    operation(fujimod_ptp::GET_OBJECT_INFO, vec![1], info(20)),
                    operation(fujimod_ptp::GET_OBJECT_INFO, vec![2], info(30)),
                ]),
                1,
            );
            let mut reader = MetadataReader::new(&mut s, Profile::XApp);
            assert_eq!(
                reader.read(1).await.unwrap().source,
                MetadataSource::ObjectInfo
            );
            assert!(!reader.uses_object_properties());
            assert_eq!(reader.read(2).await.unwrap().size, 30);
            s.into_inner().done();
        }
    });
}
#[test]
fn malformed_optional_date_keeps_name_size_fast_path() {
    block_on(async {
        let mut s = Session::attached(
            Script::new(vec![
                prop(1, 0xdc04, 10u32.to_le_bytes().to_vec()),
                prop(1, 0xdc07, string("one")),
                prop(1, 0xdc08, vec![2, 0]),
                prop(2, 0xdc04, 11u32.to_le_bytes().to_vec()),
                prop(2, 0xdc07, string("two")),
            ]),
            1,
        );
        let mut reader = MetadataReader::new(&mut s, Profile::XApp);
        assert!(reader.read(1).await.unwrap().capture_date.is_none());
        assert!(reader.read(2).await.unwrap().capture_date.is_none());
        assert!(reader.uses_object_properties());
        s.into_inner().done();
    });
}
struct Reject {
    inner: Script,
    code: u16,
    first: bool,
    reply: Option<Container<Vec<u8>>>,
}
impl Transport for Reject {
    async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
        if self.first {
            self.first = false;
            assert_eq!(c.code, GET_OBJECT_PROP_VALUE);
            self.reply = Some(Container {
                kind: ContainerKind::Response,
                code: self.code,
                transaction: c.transaction,
                payload: vec![],
            });
            Ok(())
        } else {
            self.inner.send(c).await
        }
    }
    async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
        match self.reply.take() {
            Some(reply) => Ok(reply),
            None => self.inner.receive().await,
        }
    }
}
#[test]
fn only_unsupported_responses_fall_back() {
    block_on(async {
        for code in [0x2005, 0x200a, 0xa801, 0x2009, 0x200f, 0x2019] {
            let unsupported = [0x2005, 0x200a, 0xa801].contains(&code);
            let steps = if unsupported {
                vec![
                    operation(fujimod_ptp::GET_OBJECT_INFO, vec![1], info(20)),
                    operation(fujimod_ptp::GET_OBJECT_INFO, vec![2], info(30)),
                ]
            } else {
                vec![]
            };
            let mut s = Session::attached(
                Reject {
                    inner: Script::new(steps),
                    code,
                    first: true,
                    reply: None,
                },
                1,
            );
            let mut reader = MetadataReader::new(&mut s, Profile::XApp);
            if unsupported {
                assert_eq!(reader.read(1).await.unwrap().size, 20);
                assert_eq!(reader.read(2).await.unwrap().size, 30);
            } else {
                assert!(reader.read(1).await.is_err());
                assert!(reader.uses_object_properties());
            }
            s.into_inner().inner.done();
        }
    });
}
#[test]
fn resized_hint_is_optional_and_never_a_completion_signal() {
    block_on(async {
        for (bytes, want) in [
            (4u32.to_le_bytes().to_vec(), Some(4)),
            (7u64.to_le_bytes().to_vec(), Some(7)),
            (10u64.to_le_bytes().to_vec(), None),
            (0u32.to_le_bytes().to_vec(), None),
            (vec![1, 2, 3], None),
        ] {
            let mut s = Session::attached(Script::new(vec![prop(1, 0xd802, bytes)]), 1);
            assert_eq!(
                resized_size_hint(&mut s, Profile::XApp, 1, 10)
                    .await
                    .unwrap(),
                want
            );
            s.into_inner().done();
        }
        let mut s = Session::attached(Script::new(vec![]), 1);
        assert_eq!(
            resized_size_hint(&mut s, Profile::Legacy, 1, 10)
                .await
                .unwrap(),
            None
        );
        s.into_inner().done();
    });
}

#[test]
fn malformed_filename_falls_back_without_lossy_decoding() {
    block_on(async {
        for name in [vec![2, 0, 0xd8, 0, 0], vec![1, 65, 0], vec![0, 0]] {
            let mut s = Session::attached(
                Script::new(vec![
                    prop(1, 0xdc04, 10u32.to_le_bytes().to_vec()),
                    prop(1, 0xdc07, name),
                    operation(fujimod_ptp::GET_OBJECT_INFO, vec![1], info(20)),
                ]),
                1,
            );
            let mut reader = MetadataReader::new(&mut s, Profile::XApp);
            assert_eq!(
                reader.read(1).await.unwrap().source,
                MetadataSource::ObjectInfo
            );
            s.into_inner().done();
        }
    });
}
#[test]
fn legacy_uses_object_info_and_invalid_handles_do_no_io() {
    block_on(async {
        let mut s = Session::attached(
            Script::new(vec![operation(
                fujimod_ptp::GET_OBJECT_INFO,
                vec![1],
                info(20),
            )]),
            1,
        );
        let mut reader = MetadataReader::new(&mut s, Profile::Legacy);
        assert!(reader.read(0).await.is_err());
        assert!(reader.read(u32::MAX).await.is_err());
        assert_eq!(reader.read(1).await.unwrap().size, 20);
        assert!(!reader.uses_object_properties());
        s.into_inner().done();
    });
}
