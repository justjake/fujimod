use fujimod_fuji_ptp::{recipe::*, settings::*};
use std::collections::BTreeMap;
fn caps() -> Capabilities {
    Capabilities::documented(Identity {
        model: "X100VI".into(),
        firmware: "1.31".into(),
        serial: "synthetic".into(),
    })
    .unwrap()
}
#[test]
fn prerequisites_and_unknown_values_are_checked_before_writes() {
    let caps = caps();
    let mut values = BTreeMap::new();
    values.insert(Setting::Color, vec![0, 0]);
    values.insert(Setting::FilmSimulation, vec![12, 0]);
    let before = Snapshot {
        identity: caps.identity.clone(),
        target: Target::Slot(7),
        values,
    };
    let desired = Recipe {
        name: String::new(),
        settings: BTreeMap::from([(Setting::Color, Value::Integer(2))]),
    };
    assert!(plan(&caps, &before, &desired).is_err());
    let mut desired = desired;
    desired
        .settings
        .insert(Setting::FilmSimulation, Value::Choice("PROVIA".into()));
    let writes = plan(&caps, &before, &desired).unwrap();
    assert_eq!(writes[0], (Setting::FilmSimulation, vec![1, 0]));
    assert_eq!(writes[1], (Setting::Color, vec![20, 0]));
    desired.settings.insert(Setting::Color, Value::Integer(100));
    assert!(plan(&caps, &before, &desired).is_err());
}
#[test]
fn profiles_fail_closed_and_start_read_only() {
    assert!(caps().qualification.is_empty());
    assert!(
        Capabilities::documented(Identity {
            model: "X70".into(),
            firmware: "1.10".into(),
            serial: String::new()
        })
        .is_err()
    );
}

use fujimod_ptp::{self as ptp, Container, ContainerKind, Session, Transport};
use futures_lite::future::block_on;
use std::collections::VecDeque;
struct Camera {
    properties: BTreeMap<u16, Vec<u8>>,
    replies: VecDeque<Container<Vec<u8>>>,
    property: u16,
    ignore_once: Option<u16>,
    writes: Vec<u16>,
}
impl Camera {
    fn new() -> Self {
        Self {
            properties: BTreeMap::from([
                (0xd16e, vec![6, 0]),
                (0xd18c, vec![1, 0]),
                (0xd1a0, vec![0, 0]),
                (0xd1a2, vec![0, 0]),
                (0x5015, vec![0, 0]),
                (0xd032, vec![0, 0]),
            ]),
            replies: VecDeque::new(),
            property: 0,
            ignore_once: None,
            writes: Vec::new(),
        }
    }
    fn response(&mut self, transaction: u32, code: u16, payload: Vec<u8>, kind: ContainerKind) {
        self.replies.push_back(Container {
            transaction,
            code,
            payload,
            kind,
        });
    }
}
impl Transport for Camera {
    async fn send(&mut self, c: Container<&[u8]>) -> ptp::Result<()> {
        if c.kind == ContainerKind::Data {
            self.writes.push(self.property);
            if self.ignore_once == Some(self.property) {
                self.ignore_once = None;
            } else {
                self.properties.insert(self.property, c.payload.to_vec());
            }
            self.response(
                c.transaction,
                ptp::RESPONSE_OK,
                vec![],
                ContainerKind::Response,
            );
            return Ok(());
        }
        if c.code == ptp::SET_DEVICE_PROP_VALUE {
            self.property = u32::from_le_bytes(c.payload[..4].try_into().unwrap()) as u16;
            return Ok(());
        }
        let data = match c.code {
            ptp::GET_DEVICE_INFO => {
                let mut data = vec![0; 8];
                ptp::write_string(&mut data, "");
                data.extend([0; 2]);
                for _ in 0..5 {
                    data.extend([0; 4]);
                }
                for value in ["FUJIFILM", "X100VI", "1.31", "synthetic"] {
                    ptp::write_string(&mut data, value);
                }
                Some(data)
            }
            ptp::GET_DEVICE_PROP_VALUE => {
                let code = u32::from_le_bytes(c.payload[..4].try_into().unwrap()) as u16;
                Some(self.properties[&code].clone())
            }
            _ => None,
        };
        if let Some(data) = data {
            self.response(c.transaction, c.code, data, ContainerKind::Data);
        }
        self.response(
            c.transaction,
            ptp::RESPONSE_OK,
            vec![],
            ContainerKind::Response,
        );
        Ok(())
    }
    async fn receive(&mut self) -> ptp::Result<Container<Vec<u8>>> {
        Ok(self.replies.pop_front().unwrap())
    }
}
fn narrow_caps() -> Capabilities {
    let mut caps = caps();
    caps.properties
        .retain(|key, _| matches!(key, Setting::Sharpness | Setting::Clarity));
    caps.write_order = vec![Setting::Sharpness, Setting::Clarity];
    caps.qualification = "synthetic transport test".into();
    caps
}
#[test]
fn rejected_write_rolls_back_attempted_properties() {
    block_on(async {
        let mut camera = Camera::new();
        camera.ignore_once = Some(0xd1a2);
        let mut session = Session::open(camera).await.unwrap();
        let caps = narrow_caps();
        let snapshot = read(&mut session, &caps, Target::Slot(7)).await.unwrap();
        let desired = Recipe {
            name: String::new(),
            settings: BTreeMap::from([
                (Setting::Sharpness, Value::Integer(2)),
                (Setting::Clarity, Value::Integer(3)),
            ]),
        };
        let error = apply(
            &mut session,
            &caps,
            &snapshot,
            &desired,
            &WritePermit::approve(caps.identity.clone()),
        )
        .await
        .unwrap_err();
        assert!(error.cause.contains("mismatch"));
        assert!(error.rollback_errors.is_empty());
        let camera = session.close().await.unwrap();
        assert_eq!(camera.properties[&0xd1a0], vec![0, 0]);
        assert_eq!(camera.properties[&0xd1a2], vec![0, 0]);
        assert_eq!(&camera.writes[2..], &[0xd1a0, 0xd1a2, 0xd1a2, 0xd1a0]);
    });
}
#[test]
fn unqualified_writes_send_no_commands() {
    block_on(async {
        let mut session = Session::open(Camera::new()).await.unwrap();
        let mut caps = narrow_caps();
        let snapshot = read(&mut session, &caps, Target::Live).await.unwrap();
        caps.qualification.clear();
        assert!(
            apply(
                &mut session,
                &caps,
                &snapshot,
                &Recipe::default(),
                &WritePermit::approve(caps.identity.clone())
            )
            .await
            .is_err()
        );
        assert!(session.close().await.unwrap().writes.is_empty());
    });
}
