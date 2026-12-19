use fujimod_fuji_wireless::{
    gallery::Profile,
    geotag::{LegacyLocation, write},
};
use fujimod_ptp::{Container, ContainerKind, Session, Transport};
use futures_lite::future::block_on;

const TEXT: &str = "5229.131848,N 01322.842972,E 00000.00,M 000.0,K 2016:01:03 15:41:40.130";
#[test]
fn recorded_payload_matches_every_byte() {
    // hkr/fuji-cam-wifi-tool c597fc4 commands.cpp:87-92, data after 12-byte header.
    let mut expected = vec![0x48];
    for c in TEXT.bytes().chain([0]) {
        expected.extend([c, 0]);
    }
    let location = LegacyLocation::parse(TEXT).unwrap();
    assert_eq!(location.encode(), expected);
    assert_eq!(format!("{location:?}"), "LegacyLocation(<redacted>)");
    assert_eq!(location.encode().len() + 12, 0x9d);
    assert_eq!(
        LegacyLocation::from_degrees(
            52.0 + 29.131848 / 60.0,
            13.0 + 22.842972 / 60.0,
            "2016:01:03 15:41:40.130"
        )
        .unwrap(),
        location
    );
}
#[test]
fn boundaries_rounding_and_validation() {
    let stamp = "2024:02:29 23:59:59.999";
    assert!(
        LegacyLocation::from_degrees(-90.0, -180.0, stamp)
            .unwrap()
            .as_str()
            .starts_with("9000.000000,S 18000.000000,W")
    );
    assert!(
        LegacyLocation::from_degrees(12.999999999, 0.0, stamp)
            .unwrap()
            .as_str()
            .starts_with("1300.000000,N")
    );
    for lat in [f64::NAN, f64::INFINITY, -90.1, 90.1] {
        assert!(LegacyLocation::from_degrees(lat, 0.0, stamp).is_err());
    }
    for bad in [
        TEXT.replace("5229", "5260"),
        TEXT.replace("01322", "18122"),
        TEXT.replace("2016:01:03", "2023:02:29"),
        TEXT.replace("15:41:40", "24:41:40"),
        TEXT.replace("00000.00", "00001.00"),
        TEXT.replace(",N", ",X"),
        format!("{TEXT}\0"),
        TEXT.replace("2016", "é016"),
    ] {
        assert!(LegacyLocation::parse(&bad).is_err(), "{bad}");
    }
}
struct Script {
    sent: Vec<Container<Vec<u8>>>,
    response: u16,
}
impl Transport for Script {
    async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
        self.sent.push(Container {
            kind: c.kind,
            code: c.code,
            transaction: c.transaction,
            payload: c.payload.to_vec(),
        });
        Ok(())
    }
    async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
        Ok(Container {
            kind: ContainerKind::Response,
            code: self.response,
            transaction: self.sent.last().unwrap().transaction,
            payload: vec![],
        })
    }
}
#[test]
fn explicit_write_only_and_rejection() {
    block_on(async {
        for profile in [Profile::Legacy, Profile::LegacyRemote, Profile::XApp] {
            for response in [0x2001, 0x2005] {
                let mut session = Session::attached(
                    Script {
                        sent: vec![],
                        response,
                    },
                    8,
                );
                let location = LegacyLocation::parse(TEXT).unwrap();
                let result = write(&mut session, profile, &location).await;
                assert_eq!(
                    result.is_ok(),
                    profile != Profile::XApp && response == 0x2001
                );
                let script = session.into_inner();
                if profile == Profile::XApp {
                    assert!(script.sent.is_empty());
                    continue;
                }
                assert_eq!(script.sent.len(), 2);
                assert_eq!(script.sent[0].kind, ContainerKind::Command);
                assert_eq!(script.sent[0].code, 0x1016);
                assert_eq!(script.sent[0].payload, 0xd500u32.to_le_bytes());
                assert_eq!(script.sent[1].kind, ContainerKind::Data);
                assert_eq!(script.sent[1].code, 0x1016);
                assert_eq!(script.sent[1].payload, location.encode());
            }
        }
    });
}

#[test]
fn legacy_access_and_version_gate_disclosure() {
    use fujimod_fuji_wireless::{client::Access, geotag::send};
    use std::time::Duration;
    struct Peer {
        commands: Vec<u32>,
        writes: Vec<Vec<u8>>,
        state: u32,
        xapp: u32,
        version: u32,
        data: bool,
        tx: u32,
    }
    impl Transport for Peer {
        async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
            self.tx = c.transaction;
            self.data = c.code == 0x1015;
            if c.kind == ContainerKind::Command {
                self.commands
                    .push(u32::from_le_bytes(c.payload.try_into().unwrap()));
            } else {
                self.writes.push(c.payload.to_vec());
            }
            Ok(())
        }
        async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
            let mut reply = Container {
                kind: ContainerKind::Response,
                code: 0x2001,
                transaction: self.tx,
                payload: vec![],
            };
            if std::mem::take(&mut self.data) {
                reply.kind = ContainerKind::Data;
                reply.code = 0x1015;
                reply.payload = match *self.commands.last().unwrap() {
                    0xd212 => [
                        1u16.to_le_bytes().as_slice(),
                        &0xdf00u16.to_le_bytes(),
                        &self.state.to_le_bytes(),
                    ]
                    .concat(),
                    0xdf28 => self.xapp.to_le_bytes().to_vec(),
                    0xdf31 => self.version.to_le_bytes().to_vec(),
                    _ => 1u32.to_le_bytes().to_vec(),
                };
            }
            Ok(reply)
        }
    }
    for (state, xapp, version, consent) in [
        (2, 0, 2, true),
        (2, 0, 2, false),
        (2, 0, 3, true),
        (2, 1, 2, true),
        (1, 0, 2, true),
        (3, 0, 2, true),
    ] {
        let mut s = Session::attached(
            Peer {
                commands: vec![],
                writes: vec![],
                state,
                xapp,
                version,
                data: false,
                tx: 0,
            },
            2,
        );
        let fix = LegacyLocation::parse(TEXT).unwrap();
        let mut asked = false;
        let result = block_on(send(
            &mut s,
            Access {
                polls: 1,
                interval: Duration::ZERO,
            },
            || {
                asked = true;
                consent.then(|| fix.clone())
            },
        ));
        let p = s.into_inner();
        let eligible = state == 2 && xapp == 0;
        assert_eq!(asked, eligible && version == 2);
        assert_eq!(result.is_ok(), asked && consent);
        let mut expected = vec![];
        if eligible {
            expected.push(10u16.to_le_bytes().to_vec());
        }
        if asked {
            expected.push(2u32.to_le_bytes().to_vec());
        }
        if asked && consent {
            assert_eq!(&p.commands[5..], &[0xdf01, 0xdf31, 0xdf31, 0xd500]);
            expected.push(fix.encode());
        }
        assert_eq!(p.writes, expected);
    }
}
