use fujimod_ptp::{object_list::*, *};
use futures_lite::{future::block_on, io::AsyncRead};
use std::collections::VecDeque;
fn limits() -> Limits {
    Limits {
        max_bytes: 4096,
        max_entries: 32,
        value: ValueLimits {
            max_value_bytes: 1024,
            max_array_elements: 256,
            max_string_units: 255,
        },
    }
}
fn query() -> Query {
    Query {
        scope: Scope::All,
        format: Format::All,
        properties: Properties::All,
        depth: Depth::All,
    }
}
fn entry(handle: u32, property: u16, ty: u16, value: &[u8]) -> Vec<u8> {
    let mut out = handle.to_le_bytes().to_vec();
    out.extend(property.to_le_bytes());
    out.extend(ty.to_le_bytes());
    out.extend(value);
    out
}
fn dataset(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (entries.len() as u32).to_le_bytes().to_vec();
    for e in entries {
        out.extend(e);
    }
    out
}
#[test]
fn all_scalar_types_arrays_strings_and_unknown_properties() {
    let mut entries = Vec::new();
    for ty in 1..=10u16 {
        let width = 1usize << ((ty - 1) / 2);
        entries.push(entry(1, 0xe000 + ty, ty, &vec![0xff; width]));
        let mut array = 2u32.to_le_bytes().to_vec();
        array.extend(vec![0xff; width * 2]);
        entries.push(entry(1, 0xe100 + ty, 0x4000 + ty, &array));
    }
    let mut string = Vec::new();
    checked_string(&mut string, "A🎞").unwrap();
    entries.push(entry(2, 0xdc07, 0xffff, &string));
    entries.push(entry(2, 0xdc08, 0xffff, &[0]));
    let decoded = decode(&dataset(&entries), limits()).unwrap();
    assert_eq!(decoded.len(), 22);
    assert_eq!(decoded[0].value, Value::I8(-1));
    assert_eq!(decoded[16].value, Value::I128(-1));
    assert_eq!(decoded[18].value, Value::U128(u128::MAX));
    assert_eq!(decoded[20].value, Value::String("A🎞".into()));
    assert_eq!(decoded[21].value, Value::String(String::new()));
}
#[test]
fn counts_limits_truncation_and_trailing_bytes_are_errors() {
    let valid = dataset(&[entry(1, 0xdc04, 8, &42u64.to_le_bytes())]);
    for n in 0..valid.len() {
        assert!(decode(&valid[..n], limits()).is_err());
    }
    let mut trailing = valid.clone();
    trailing.push(0);
    assert!(decode(&trailing, limits()).is_err());
    assert!(decode(&u32::MAX.to_le_bytes(), limits()).is_err());
    assert!(
        decode(
            &valid,
            Limits {
                max_entries: 0,
                ..limits()
            }
        )
        .is_err()
    );
    assert!(
        decode(
            &valid,
            Limits {
                max_bytes: valid.len() - 1,
                ..limits()
            }
        )
        .is_err()
    );
    assert!(
        decode(
            &valid,
            Limits {
                value: ValueLimits {
                    max_value_bytes: 7,
                    ..limits().value
                },
                ..limits()
            }
        )
        .is_err()
    );
    let huge = dataset(&[entry(1, 0xdc04, 0x400a, &u32::MAX.to_le_bytes())]);
    assert!(decode(&huge, limits()).is_err());
    assert_eq!(
        decode(
            &[0, 0, 0, 0],
            Limits {
                max_entries: 0,
                ..limits()
            }
        )
        .unwrap(),
        []
    );
}
#[test]
fn strict_strings_arrays_and_identifiers() {
    for b in [vec![1, 65, 0], vec![2, 0, 0xd8, 0, 0], vec![2, 0, 0, 0, 0]] {
        assert!(decode(&dataset(&[entry(1, 0xdc07, 0xffff, &b)]), limits()).is_err());
    }
    assert!(
        decode(
            &dataset(&[entry(1, 0xdc07, 0xffff, &[1, 0, 0])]),
            Limits {
                value: ValueLimits {
                    max_string_units: 0,
                    ..limits().value
                },
                ..limits()
            }
        )
        .is_err()
    );
    for (handle, prop, ty) in [
        (0, 1, 2),
        (u32::MAX, 1, 2),
        (1, 0, 2),
        (1, u16::MAX, 2),
        (1, 1, 0x4010),
    ] {
        assert!(decode(&dataset(&[entry(handle, prop, ty, &[0])]), limits()).is_err());
    }
    let e = entry(1, 0xdc04, 6, &4u32.to_le_bytes());
    assert!(decode(&dataset(&[e.clone(), e]), limits()).is_err());
    assert!(
        decode(
            &dataset(&[entry(1, 0xdc04, 0x4006, &[1, 0, 0, 0, 1, 2, 3])]),
            limits()
        )
        .is_err()
    );
}
#[test]
fn selector_encoding_has_no_ambiguous_sentinels() {
    assert_eq!(
        query().parameters().unwrap(),
        [u32::MAX, 0, u32::MAX, 0, u32::MAX]
    );
    assert_eq!(
        Query {
            scope: Scope::Root,
            properties: Properties::Group(7),
            depth: Depth::Levels(1),
            format: Format::Code(0x3801)
        }
        .parameters()
        .unwrap(),
        [0, 0x3801, 0, 7, 1]
    );
    assert_eq!(
        Query {
            scope: Scope::Object(42),
            properties: Properties::Single(0xdc04),
            depth: Depth::Levels(0),
            ..query()
        }
        .parameters()
        .unwrap(),
        [42, 0, 0xdc04, 0, 0]
    );
    for q in [
        Query {
            scope: Scope::Object(0),
            ..query()
        },
        Query {
            properties: Properties::Group(0),
            ..query()
        },
        Query {
            properties: Properties::Single(0),
            ..query()
        },
        Query {
            depth: Depth::Levels(u32::MAX),
            ..query()
        },
    ] {
        assert!(q.parameters().is_err());
    }
}
struct Script {
    commands: Vec<Vec<u32>>,
    responses: VecDeque<Container<Vec<u8>>>,
    payload: Vec<u8>,
    response: u16,
    header_length: Option<usize>,
    writes: usize,
}
impl Script {
    fn new(payload: Vec<u8>) -> Self {
        Self {
            commands: vec![],
            responses: VecDeque::new(),
            payload,
            response: RESPONSE_OK,
            header_length: None,
            writes: 0,
        }
    }
}
impl Transport for Script {
    async fn send(&mut self, c: Container<&[u8]>) -> Result<()> {
        assert_eq!(c.code, GET_OBJECT_PROP_LIST);
        assert_eq!(c.kind, ContainerKind::Command);
        self.commands.push(
            c.payload
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(u32::from_le_bytes)
                .collect(),
        );
        if self.response == RESPONSE_OK {
            self.responses.push_back(Container {
                kind: ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload: self.payload.clone(),
            });
        }
        self.responses.push_back(Container {
            kind: ContainerKind::Response,
            code: self.response,
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(())
    }
    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        Ok(self.responses.pop_front().unwrap())
    }
}
impl StreamingTransport for Script {
    async fn receive_into<S: ChunkSink>(&mut self, sink: &mut S) -> Result<()> {
        let c = self.responses.pop_front().unwrap();
        sink.begin(Container {
            kind: c.kind,
            code: c.code,
            transaction: c.transaction,
            payload: if c.kind == ContainerKind::Data {
                self.header_length.unwrap_or(c.payload.len())
            } else {
                c.payload.len()
            },
        })?;
        for chunk in c.payload.chunks(3) {
            self.writes += 1;
            sink.write(chunk)?;
        }
        Ok(())
    }
    async fn send_from<R: AsyncRead + Unpin>(
        &mut self,
        _: ContainerKind,
        _: u16,
        _: u32,
        _: u32,
        _: &mut R,
    ) -> Result<()> {
        panic!("not used")
    }
}
fn advertised() -> DeviceInfo {
    DeviceInfo {
        operations: vec![GET_OBJECT_PROP_LIST],
        ..Default::default()
    }
}
#[test]
fn requests_require_advertisement_and_use_exact_five_parameters() {
    block_on(async {
        let mut s = Session::attached(
            Script::new(dataset(&[entry(42, 0xdc04, 6, &7u32.to_le_bytes())])),
            1,
        );
        assert!(
            s.object_prop_list(&DeviceInfo::default(), query(), limits())
                .await
                .is_err()
        );
        let q = Query {
            scope: Scope::Object(42),
            properties: Properties::Single(0xdc04),
            depth: Depth::Levels(0),
            ..query()
        };
        assert_eq!(
            s.object_prop_list(&advertised(), q, limits())
                .await
                .unwrap()[0]
                .value,
            Value::U32(7)
        );
        let script = s.into_inner();
        assert_eq!(script.commands, [vec![42, 0, 0xdc04, 0, 0]]);
        assert!(script.writes > 1);
    });
}
#[test]
fn streamed_oversize_is_refused_before_payload_and_poisoned() {
    block_on(async {
        let mut script = Script::new(vec![]);
        script.header_length = Some(1_000_000);
        let mut s = Session::attached(script, 1);
        assert!(
            s.object_prop_list(&advertised(), query(), limits())
                .await
                .is_err()
        );
        assert!(
            s.object_prop_list(&advertised(), query(), limits())
                .await
                .is_err()
        );
        let script = s.into_inner();
        assert_eq!(script.writes, 0);
        assert_eq!(script.commands.len(), 1);
    });
}
#[test]
fn buffered_scope_mismatch_and_refusals_propagate_without_fallback() {
    block_on(async {
        let q = Query {
            scope: Scope::Object(42),
            depth: Depth::Levels(0),
            ..query()
        };
        let mut s = Session::attached(
            Script::new(dataset(&[entry(43, 0xdc04, 6, &7u32.to_le_bytes())])),
            1,
        );
        assert!(
            s.object_prop_list_buffered(&advertised(), q, limits())
                .await
                .is_err()
        );
        assert_eq!(s.into_inner().commands.len(), 1);
        let mut script = Script::new(vec![]);
        script.response = OPERATION_NOT_SUPPORTED;
        let mut s = Session::attached(script, 1);
        assert!(matches!(
            s.object_prop_list(&advertised(), query(), limits()).await,
            Err(Error::Response {
                code: OPERATION_NOT_SUPPORTED,
                ..
            })
        ));
        assert_eq!(s.into_inner().commands.len(), 1);
    });
}
