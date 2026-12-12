use fujimod::camera::{
    clock::{self, DATE_TIME, DateTime, UpdateError},
    ptp::*,
};
use futures_lite::future::block_on;

const TARGET: &str = "20261212T175915.4+0100";
const ACTUAL: &str = "20261212T175900";
#[derive(Default)]
struct Camera {
    no_property: bool,
    no_set: bool,
    read_only: bool,
    malformed: bool,
    refuse: bool,
    bad_readback: bool,
    commands: Vec<u16>,
}

fn string(s: &str) -> Vec<u8> {
    let mut bytes = vec![];
    write_string(&mut bytes, s);
    bytes
}
fn array(out: &mut Vec<u8>, items: &[u16]) {
    out.extend((items.len() as u32).to_le_bytes());
    out.extend(items.iter().copied().flat_map(u16::to_le_bytes));
}
impl TransactionHandler for Camera {
    async fn transact(
        &mut self,
        c: Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> Result<Vec<Container<Vec<u8>>>> {
        self.commands.push(c.code);
        let mut code = RESPONSE_OK;
        if c.code != GET_DEVICE_INFO {
            assert_eq!(c.payload, u32::from(DATE_TIME).to_le_bytes());
        }
        let payload = match c.code {
            GET_DEVICE_INFO => {
                let mut wire = vec![0; 11];
                let mut ops = vec![GET_DEVICE_PROP_DESC, GET_DEVICE_PROP_VALUE];
                if !self.no_set {
                    ops.push(SET_DEVICE_PROP_VALUE);
                }
                array(&mut wire, &ops);
                array(&mut wire, &[]);
                array(&mut wire, if self.no_property { &[] } else { &[DATE_TIME] });
                wire.extend([0; 12]);
                Some(wire)
            }
            GET_DEVICE_PROP_DESC => {
                let mut wire = vec![0x11, 0x50, 0xff, 0xff, u8::from(!self.read_only)];
                wire.extend(string("20210101T000000"));
                wire.extend(string("20240101T000000"));
                wire.push(0);
                if self.malformed {
                    wire.push(1);
                }
                Some(wire)
            }
            GET_DEVICE_PROP_VALUE => {
                Some(string(if self.bad_readback { "invalid" } else { ACTUAL }))
            }
            SET_DEVICE_PROP_VALUE => {
                assert_eq!(data, Some(string(TARGET)));
                if self.refuse {
                    code = 0x2005;
                }
                None
            }
            _ => panic!("unexpected command"),
        };
        let mut replies = Vec::new();
        if let Some(payload) = payload {
            replies.push(Container {
                kind: ContainerKind::Data,
                transaction: c.transaction,
                code: c.code,
                payload,
            });
        }
        replies.push(Container {
            kind: ContainerKind::Response,
            transaction: c.transaction,
            code,
            payload: vec![],
        });
        Ok(replies)
    }
}

#[test]
fn clock_reads_the_value_and_reports_a_read_only_descriptor() {
    block_on(async {
        let camera = Camera {
            read_only: true,
            ..Default::default()
        };
        let mut session = Session::attached(ManagedTransport::new(camera), 1);
        let reading = clock::read(&mut session).await.unwrap();
        assert_eq!(reading.value.as_str(), ACTUAL);
        assert_eq!(reading.value.time().utc_offset_seconds, None);
        assert!(!reading.writable);
        assert_eq!(
            session.into_inner().into_inner().commands,
            [GET_DEVICE_INFO, GET_DEVICE_PROP_DESC, GET_DEVICE_PROP_VALUE]
        );
    });
}

#[test]
fn no_writes_for_incomplete_or_wrong_descriptors() {
    block_on(async {
        for i in 0..4 {
            let camera = Camera {
                no_property: i == 0,
                no_set: i == 1,
                read_only: i == 2,
                malformed: i == 3,
                ..Default::default()
            };
            let mut session = Session::attached(ManagedTransport::new(camera), 1);
            assert!(matches!(
                clock::set(&mut session, &DateTime::parse(TARGET).unwrap()).await,
                Err(UpdateError::Check(_))
            ));
            let commands = session.into_inner().into_inner().commands;
            assert_eq!(commands.len(), if i == 0 { 1 } else { 2 });
            assert!(!commands.contains(&SET_DEVICE_PROP_VALUE));
        }
    });
}

#[test]
fn set_reports_actual_precision_and_never_repeats_an_uncertain_write() {
    block_on(async {
        for i in 0..3 {
            let camera = Camera {
                refuse: i == 1,
                bad_readback: i == 2,
                ..Default::default()
            };
            let mut session = Session::attached(ManagedTransport::new(camera), 1);
            let result = clock::set(&mut session, &DateTime::parse(TARGET).unwrap()).await;
            match i {
                0 => assert_eq!(result.unwrap().as_str(), ACTUAL),
                1 => assert!(matches!(result, Err(UpdateError::Write(_)))),
                _ => assert!(matches!(result, Err(UpdateError::Readback(_)))),
            }
            let mut expected = vec![GET_DEVICE_INFO, GET_DEVICE_PROP_DESC, SET_DEVICE_PROP_VALUE];
            if i != 1 {
                expected.push(GET_DEVICE_PROP_VALUE);
            }
            assert_eq!(session.into_inner().into_inner().commands, expected);
        }
    });
}
