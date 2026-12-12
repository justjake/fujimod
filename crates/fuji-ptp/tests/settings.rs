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
    model: String,
    firmware: String,
    slots: BTreeMap<u8, BTreeMap<u16, Vec<u8>>>,
    properties: BTreeMap<u16, Vec<u8>>,
    replies: VecDeque<Container<Vec<u8>>>,
    property: u16,
    ignore_once: Option<u16>,
    writes: Vec<u16>,
    grain_writes: Vec<u8>,
    reset_on_film: bool,
    corrupt_after: Option<(u16, u16)>,
    ignore_values: Vec<(u16, Vec<u8>)>,
    selections: usize,
    mutate_on_select: Option<(usize, u8, u16, Vec<u8>)>,
}
impl Camera {
    fn new() -> Self {
        let slots = (1..=7)
            .map(|slot| {
                let mut name = Vec::new();
                ptp::write_string(&mut name, &format!("C{slot}"));
                (
                    slot,
                    BTreeMap::from([(0xd18d, name), (0xd1a0, vec![0, 0]), (0xd1a2, vec![0, 0])]),
                )
            })
            .collect();
        Self {
            model: "X100VI".into(),
            firmware: "1.31".into(),
            slots,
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
            grain_writes: Vec::new(),
            reset_on_film: false,
            corrupt_after: None,
            ignore_values: Vec::new(),
            selections: 0,
            mutate_on_select: None,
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
            if self
                .ignore_values
                .iter()
                .any(|(code, bytes)| *code == self.property && bytes == c.payload)
            {
                // A camera may acknowledge a value but leave the old value intact.
            } else if self.ignore_once == Some(self.property) {
                self.ignore_once = None;
            } else {
                if (0xd18d..=0xd1a4).contains(&self.property) {
                    let slot = self.properties[&0xd18c][0];
                    let bank = self.slots.get_mut(&slot).unwrap();
                    let mut value = c.payload.to_vec();
                    if self.property == 0xd195
                        && matches!(self.model.as_str(), "X-T50" | "X-M5" | "GFX100S")
                    {
                        self.grain_writes.push(value[0]);
                        assert!((1..=5).contains(&value[0]));
                        if value[0] == 1 {
                            value[0] = if matches!(bank[&0xd195][0], 4 | 5 | 7) {
                                7
                            } else {
                                6
                            };
                        }
                    }
                    bank.insert(self.property, value);
                    if self.reset_on_film && self.property == 0xd192 {
                        for code in [0xd19d, 0xd19e, 0xd19f] {
                            self.slots.get_mut(&slot).unwrap().insert(code, vec![0, 0]);
                        }
                    }
                    if let Some((trigger, target)) = self.corrupt_after
                        && self.property == trigger
                    {
                        self.slots
                            .get_mut(&slot)
                            .unwrap()
                            .insert(target, vec![0, 0]);
                    }
                } else {
                    self.properties.insert(self.property, c.payload.to_vec());
                    if self.property == 0xd18c {
                        self.selections += 1;
                        if let Some((count, slot, code, value)) = &self.mutate_on_select
                            && self.selections == *count
                        {
                            self.slots
                                .get_mut(slot)
                                .unwrap()
                                .insert(*code, value.clone());
                        }
                    }
                }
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
                for value in [
                    "FUJIFILM",
                    self.model.as_str(),
                    self.firmware.as_str(),
                    "synthetic",
                ] {
                    ptp::write_string(&mut data, value);
                }
                Some(data)
            }
            ptp::GET_DEVICE_PROP_VALUE => {
                let code = u32::from_le_bytes(c.payload[..4].try_into().unwrap()) as u16;
                Some(if (0xd18d..=0xd1a4).contains(&code) {
                    self.slots[&self.properties[&0xd18c][0]][&code].clone()
                } else {
                    self.properties[&code].clone()
                })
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
        assert_eq!(camera.slots[&7][&0xd1a0], vec![0, 0]);
        assert_eq!(camera.slots[&7][&0xd1a2], vec![0, 0]);
        assert_eq!(
            camera
                .writes
                .iter()
                .copied()
                .filter(|code| *code != 0xd18c)
                .collect::<Vec<_>>(),
            [0xd1a0, 0xd1a2, 0xd1a0]
        );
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

#[test]
fn learns_numeric_width_without_truncation() {
    let caps = caps();
    let before = Snapshot {
        identity: caps.identity.clone(),
        target: Target::Slot(1),
        values: BTreeMap::from([(Setting::Sharpness, vec![0; 4])]),
    };
    let desired = Recipe {
        name: String::new(),
        settings: BTreeMap::from([(Setting::Sharpness, Value::Integer(-2))]),
    };
    assert_eq!(
        plan(&caps, &before, &desired).unwrap()[0].1,
        (-20i32).to_le_bytes()
    );
    let mut before = before;
    before.values.insert(Setting::Kelvin, vec![0]);
    before.values.insert(Setting::WhiteBalance, vec![7, 0x80]);
    let desired = Recipe {
        name: String::new(),
        settings: BTreeMap::from([(Setting::Kelvin, Value::Integer(5500))]),
    };
    assert!(plan(&caps, &before, &desired).is_err());
}

#[test]
fn rename_copy_swap_and_rollback_preserve_slots() {
    block_on(async {
        let mut camera = Camera::new();
        camera
            .slots
            .get_mut(&1)
            .unwrap()
            .insert(0xd1a0, vec![20, 0]);
        let mut s = Session::open(camera).await.unwrap();
        let caps = narrow_caps();
        let permit = WritePermit::approve(caps.identity.clone());
        let a = read_slot(&mut s, &caps, 1).await.unwrap();
        let b = read_slot(&mut s, &caps, 2).await.unwrap();
        swap_slots(&mut s, &caps, &a, &b, &permit).await.unwrap();
        let swapped_a = read_slot(&mut s, &caps, 1).await.unwrap();
        let swapped_b = read_slot(&mut s, &caps, 2).await.unwrap();
        assert_eq!(swapped_a.name, "C2");
        assert_eq!(swapped_b.name, "C1");
        assert_eq!(swapped_a.snapshot.values, b.snapshot.values);
        assert_eq!(swapped_b.snapshot.values, a.snapshot.values);
        assert!(
            rename_slot(
                &mut s,
                &caps,
                &swapped_b,
                "name longer than fourteen",
                &permit
            )
            .await
            .is_err()
        );
        let mut camera = s.close().await.unwrap();
        camera.ignore_once = Some(0xd18d);
        let mut s = Session::open(camera).await.unwrap();
        let error = rename_slot(&mut s, &caps, &swapped_b, "NEW", &permit)
            .await
            .unwrap_err();
        assert!(error.rollback_errors.is_empty());
        assert_eq!(read_slot(&mut s, &caps, 2).await.unwrap().name, "C1");
    });
}

#[test]
fn body_reports_do_not_turn_c0_into_a_slot_or_inherit_unknown_features() {
    let profile = |model: &str, firmware: &str| {
        Capabilities::documented(Identity {
            model: model.into(),
            firmware: firmware.into(),
            serial: "synthetic".into(),
        })
        .unwrap()
    };
    let xt30 = profile("X-T30 II", "2.04");
    assert!(xt30.properties.values().all(|p| p.live_code.is_none()));
    assert!(!xt30.write_order.contains(&Setting::MonochromeWarmCool));
    assert!(
        !xt30.properties[&Setting::FilmSimulation]
            .values
            .contains_key(&Value::Choice("REALA ACE".into()))
    );
    assert_eq!(
        xt30.properties[&Setting::DynamicRange].values[&Value::Choice("AUTO".into())],
        [255, 255]
    );
    let xh2 = profile("X-H2", "5.20");
    assert_eq!(
        xh2.properties[&Setting::FilmSimulation].live_code,
        Some(0xd001)
    );
    assert_eq!(
        xh2.properties[&Setting::WhiteBalance].values[&Value::Choice("CUSTOM 3".into())],
        [10, 128]
    );
    let gfx = profile("GFX100RF", "unspecified");
    assert!(gfx.write_order.is_empty());
    assert_eq!(
        gfx.properties[&Setting::FilmSimulation].values[&Value::Choice("Monochrome".into())],
        [4, 0]
    );
    assert!(!gfx.properties.contains_key(&Setting::ColorSpace));
    assert!(!gfx.properties.contains_key(&Setting::Clarity));
    block_on(async {
        let mut s = Session::open(Camera::new()).await.unwrap();
        assert!(read(&mut s, &caps(), Target::Slot(0)).await.is_err());
        assert!(s.close().await.unwrap().writes.is_empty());
    });
}

#[test]
fn unsigned_noise_reduction_codes_do_not_sign_extend_negative_menu_steps() {
    let caps = caps();
    let before = Snapshot {
        identity: caps.identity.clone(),
        target: Target::Slot(1),
        values: BTreeMap::from([(Setting::NoiseReduction, vec![0; 4])]),
    };
    let desired = Recipe {
        name: String::new(),
        settings: BTreeMap::from([(Setting::NoiseReduction, Value::Integer(-4))]),
    };
    assert_eq!(plan(&caps, &before, &desired).unwrap()[0].1, [0, 128, 0, 0]);
}

#[test]
fn grain_off_alias_decodes_without_writing_readback_code() {
    let caps = caps();
    for code in [6, 7] {
        let snapshot = Snapshot {
            identity: caps.identity.clone(),
            target: Target::Slot(1),
            values: BTreeMap::from([(Setting::Grain, vec![code, 0])]),
        };
        assert_eq!(
            snapshot.recipe(&caps).settings[&Setting::Grain],
            Value::Choice("OFF".into())
        );
        let desired = Recipe {
            name: String::new(),
            settings: BTreeMap::from([(Setting::Grain, Value::Choice("OFF".into()))]),
        };
        assert_eq!(plan(&caps, &snapshot, &desired).unwrap()[0].1, [1, 0]);
    }
}

#[test]
fn all_slot_archives_roundtrip_plan_restore_and_reject_forged_layouts() {
    use fujimod_fuji_ptp::archive::{self, Archive};
    block_on(async {
        let caps = narrow_caps();
        let mut s = Session::open(Camera::new()).await.unwrap();
        let recovery = archive::capture(&mut s, &caps).await.unwrap();
        let text = recovery.to_json().unwrap();
        let parsed = Archive::from_json(&text, &caps).unwrap();
        assert_eq!(parsed.diff(&recovery, &caps).unwrap().len(), 7);
        let mut edited: serde_json::Value = serde_json::from_str(&text).unwrap();
        edited["slots"]["1"]["name"] = serde_json::json!("NEW");
        edited["slots"]["1"]["values"]["Sharpness"] = serde_json::json!({"Integer":2});
        let desired = Archive::from_json(&edited.to_string(), &caps).unwrap();
        let differences = desired.diff(&recovery, &caps).unwrap();
        assert_eq!(differences[0].settings.len(), 1);
        archive::restore(
            &mut s,
            &caps,
            &desired,
            &recovery,
            &WritePermit::approve(caps.identity.clone()),
        )
        .await
        .unwrap();
        let after = read_slot(&mut s, &caps, 1).await.unwrap();
        assert_eq!(after.name, "NEW");
        assert_eq!(after.snapshot.values[&Setting::Sharpness], [20, 0]);
        let mut invalid = edited.clone();
        invalid["layout"]["Sharpness"]["code"] = serde_json::json!(0xd208);
        assert!(Archive::from_json(&invalid.to_string(), &caps).is_err());
        let mut invalid = edited.clone();
        invalid["identity"]["serial"] = serde_json::json!("another");
        assert!(Archive::from_json(&invalid.to_string(), &caps).is_err());
        let mut invalid = edited.clone();
        let slot = invalid["slots"]
            .as_object_mut()
            .unwrap()
            .remove("1")
            .unwrap();
        invalid["slots"]["0"] = slot;
        assert!(Archive::from_json(&invalid.to_string(), &caps).is_err());
        let mut invalid = edited.clone();
        invalid["slots"]["1"]["values"]["Sharpness"] = serde_json::json!({"Integer":999});
        assert!(Archive::from_json(&invalid.to_string(), &caps).is_err());
        let mut invalid = edited;
        invalid["slots"]["1"]["opaque"] = serde_json::json!(true);
        assert!(Archive::from_json(&invalid.to_string(), &caps).is_err());
    });
}

#[test]
fn archive_rolls_back_prior_slots_when_later_name_write_fails() {
    use fujimod_fuji_ptp::archive::{self, Archive};
    block_on(async {
        let caps = narrow_caps();
        let mut s = Session::open(Camera::new()).await.unwrap();
        let recovery = archive::capture(&mut s, &caps).await.unwrap();
        let mut edited: serde_json::Value =
            serde_json::from_str(&recovery.to_json().unwrap()).unwrap();
        edited["slots"]["1"]["values"]["Sharpness"] = serde_json::json!({"Integer":2});
        edited["slots"]["2"]["name"] = serde_json::json!("NEW");
        let desired = Archive::from_json(&edited.to_string(), &caps).unwrap();
        let mut camera = s.close().await.unwrap();
        camera.ignore_once = Some(0xd18d);
        // C1's unchanged name is skipped by transfer; the injected failure hits C2.
        let mut s = Session::open(camera).await.unwrap();
        let error = archive::restore(
            &mut s,
            &caps,
            &desired,
            &recovery,
            &WritePermit::approve(caps.identity.clone()),
        )
        .await
        .unwrap_err();
        assert!(error.rollback_errors.is_empty());
        let after = archive::capture(&mut s, &caps).await.unwrap();
        assert_eq!(after.to_json().unwrap(), recovery.to_json().unwrap());
    });
}

#[test]
fn archive_stale_recovery_and_read_only_policy_refuse_before_recipe_writes() {
    use fujimod_fuji_ptp::archive;
    block_on(async {
        let caps = narrow_caps();
        let mut s = Session::open(Camera::new()).await.unwrap();
        let recovery = archive::capture(&mut s, &caps).await.unwrap();
        let mut camera = s.close().await.unwrap();
        camera
            .slots
            .get_mut(&7)
            .unwrap()
            .insert(0xd1a0, vec![10, 0]);
        camera.writes.clear();
        let mut s = Session::open(camera).await.unwrap();
        assert!(
            archive::restore(
                &mut s,
                &caps,
                &recovery,
                &recovery,
                &WritePermit::approve(caps.identity.clone())
            )
            .await
            .unwrap_err()
            .cause
            .contains("changed")
        );
        let camera = s.close().await.unwrap();
        assert!(camera.writes.iter().all(|code| *code == 0xd18c));
        assert_eq!(camera.slots[&7][&0xd1a0], [10, 0]);
        let mut camera = camera;
        camera.writes.clear();
        let mut s = Session::open(camera).await.unwrap();
        let mut caps = caps;
        caps.qualification.clear();
        assert!(
            archive::restore(
                &mut s,
                &caps,
                &recovery,
                &recovery,
                &WritePermit::approve(caps.identity.clone())
            )
            .await
            .is_err()
        );
        assert!(s.close().await.unwrap().writes.is_empty());
    });
}

fn film_caps() -> Capabilities {
    let mut caps = caps();
    caps.properties.retain(|setting, _| {
        matches!(
            setting,
            Setting::FilmSimulation
                | Setting::DynamicRangePriority
                | Setting::Highlight
                | Setting::Shadow
                | Setting::Color
                | Setting::Clarity
                | Setting::Sharpness
        )
    });
    caps.write_order
        .retain(|setting| caps.properties.contains_key(setting));
    caps.qualification = "synthetic film reset behavior".into();
    caps
}
// Public reset observation: Junsudo/fuji-ptp-notes README section 7 (film
// selection resets tone/color). This synthetic peer deliberately models it.
fn film_camera() -> Camera {
    let mut camera = Camera::new();
    camera.reset_on_film = true;
    for slot in camera.slots.values_mut() {
        slot.extend([
            (0xd192, vec![1, 0]),
            (0xd191, vec![0, 0]),
            (0xd19d, vec![20, 0]),
            (0xd19e, vec![10, 0]),
            (0xd19f, vec![10, 0]),
        ]);
    }
    camera
}
#[test]
fn film_switch_preserves_equal_tones_in_apply_copy_and_archive() {
    use fujimod_fuji_ptp::archive::{self, Archive};
    block_on(async {
        let caps = film_caps();
        let permit = WritePermit::approve(caps.identity.clone());
        let mut s = Session::open(film_camera()).await.unwrap();
        let before = read(&mut s, &caps, Target::Slot(1)).await.unwrap();
        let desired = Recipe {
            name: String::new(),
            settings: BTreeMap::from([(Setting::FilmSimulation, Value::Choice("Velvia".into()))]),
        };
        let writes = plan(&caps, &before, &desired).unwrap();
        assert!(writes.contains(&(Setting::Highlight, vec![20, 0])));
        apply(&mut s, &caps, &before, &desired, &permit)
            .await
            .unwrap();
        let source = read_slot(&mut s, &caps, 1).await.unwrap();
        let destination = read_slot(&mut s, &caps, 2).await.unwrap();
        copy_slot(&mut s, &caps, &source, &destination, &permit)
            .await
            .unwrap();
        let copied = read_slot(&mut s, &caps, 2).await.unwrap();
        assert_eq!(copied.snapshot.values[&Setting::Highlight], [20, 0]);
        assert_eq!(copied.snapshot.values[&Setting::Color], [10, 0]);
        let recovery = archive::capture(&mut s, &caps).await.unwrap();
        let mut json: serde_json::Value =
            serde_json::from_str(&recovery.to_json().unwrap()).unwrap();
        json["slots"]["3"]["values"]["FilmSimulation"] = serde_json::json!({"Choice":"Velvia"});
        let desired = Archive::from_json(&json.to_string(), &caps).unwrap();
        archive::restore(&mut s, &caps, &desired, &recovery, &permit)
            .await
            .unwrap();
        let restored = read_slot(&mut s, &caps, 3).await.unwrap();
        assert_eq!(restored.snapshot.values[&Setting::Highlight], [20, 0]);
        assert_eq!(restored.snapshot.values[&Setting::Shadow], [10, 0]);
    });
}
#[test]
fn rollback_restores_film_before_resettable_tones_and_verifies_recovery() {
    block_on(async {
        let caps = film_caps();
        let mut camera = film_camera();
        camera.ignore_once = Some(0xd1a2);
        let mut s = Session::open(camera).await.unwrap();
        let before = read(&mut s, &caps, Target::Slot(1)).await.unwrap();
        let desired = Recipe {
            name: String::new(),
            settings: BTreeMap::from([
                (Setting::FilmSimulation, Value::Choice("Velvia".into())),
                (Setting::Clarity, Value::Integer(3)),
            ]),
        };
        let error = apply(
            &mut s,
            &caps,
            &before,
            &desired,
            &WritePermit::approve(caps.identity.clone()),
        )
        .await
        .unwrap_err();
        assert!(error.mutation_attempted);
        assert!(error.rollback_errors.is_empty(), "{error}");
        assert_eq!(
            read(&mut s, &caps, Target::Slot(1)).await.unwrap().values,
            before.values
        );
    });
}
#[test]
fn later_write_side_effect_and_failed_recovery_are_reported() {
    block_on(async {
        let caps = film_caps();
        let mut camera = film_camera();
        camera.corrupt_after = Some((0xd1a0, 0xd19d));
        let mut s = Session::open(camera).await.unwrap();
        let before = read(&mut s, &caps, Target::Slot(1)).await.unwrap();
        let desired = Recipe {
            name: String::new(),
            settings: BTreeMap::from([(Setting::Sharpness, Value::Integer(2))]),
        };
        let error = apply(
            &mut s,
            &caps,
            &before,
            &desired,
            &WritePermit::approve(caps.identity.clone()),
        )
        .await
        .unwrap_err();
        assert!(
            error
                .cause
                .contains("final verification mismatch for Highlight")
        );
        assert!(
            error
                .rollback_errors
                .iter()
                .any(|e| e.contains("recovery final verification mismatch for Highlight")),
            "{error}"
        );
    });
}
#[test]
fn archive_inner_stale_check_never_restores_over_unwritten_slot() {
    use fujimod_fuji_ptp::archive::{self, Archive};
    block_on(async {
        let caps = narrow_caps();
        let mut s = Session::open(Camera::new()).await.unwrap();
        let recovery = archive::capture(&mut s, &caps).await.unwrap();
        let mut json: serde_json::Value =
            serde_json::from_str(&recovery.to_json().unwrap()).unwrap();
        json["slots"]["1"]["values"]["Sharpness"] = serde_json::json!({"Integer":2});
        let desired = Archive::from_json(&json.to_string(), &caps).unwrap();
        let mut camera = s.close().await.unwrap();
        camera.selections = 0;
        camera.writes.clear();
        camera.mutate_on_select = Some((10, 1, 0xd1a0, vec![30, 0]));
        let mut s = Session::open(camera).await.unwrap();
        let error = archive::restore(
            &mut s,
            &caps,
            &desired,
            &recovery,
            &WritePermit::approve(caps.identity.clone()),
        )
        .await
        .unwrap_err();
        assert!(!error.mutation_attempted);
        assert!(error.cause.contains("changed"));
        assert!(error.rollback_errors.is_empty());
        let camera = s.close().await.unwrap();
        assert_eq!(camera.slots[&1][&0xd1a0], [30, 0]);
        assert!(camera.writes.iter().all(|code| *code == 0xd18c));
    });
}

#[test]
fn opaque_active_values_that_would_be_replaced_or_reset_are_rejected_before_writes() {
    block_on(async {
        let caps = film_caps();
        let mut camera = film_camera();
        camera
            .slots
            .get_mut(&1)
            .unwrap()
            .insert(0xd19f, vec![255, 127]);
        let mut s = Session::open(camera).await.unwrap();
        let before = read(&mut s, &caps, Target::Slot(1)).await.unwrap();
        let camera = s.close().await.unwrap();
        let mut camera = camera;
        camera.writes.clear();
        let mut s = Session::open(camera).await.unwrap();
        for settings in [
            BTreeMap::from([(Setting::Color, Value::Integer(1))]),
            BTreeMap::from([(Setting::FilmSimulation, Value::Choice("ACROS".into()))]),
        ] {
            let error = apply(
                &mut s,
                &caps,
                &before,
                &Recipe {
                    name: String::new(),
                    settings,
                },
                &WritePermit::approve(caps.identity.clone()),
            )
            .await
            .unwrap_err();
            assert!(!error.mutation_attempted);
            assert!(error.cause.contains("opaque"));
        }
        assert!(s.close().await.unwrap().writes.is_empty());
    });
}
#[test]
fn opaque_unrelated_and_inactive_values_do_not_block_known_recovery() {
    block_on(async {
        for inactive in [false, true] {
            let mut caps = film_caps();
            let mut camera = film_camera();
            camera.ignore_once = Some(0xd1a2);
            if inactive {
                // X-H2 reports DR=65535 while D-range priority is active. Do not
                // treat that placeholder as an encodable dynamic-range value.
                let base = self::caps();
                caps.properties.insert(
                    Setting::DynamicRange,
                    base.properties[&Setting::DynamicRange].clone(),
                );
                caps.write_order.insert(2, Setting::DynamicRange);
                camera
                    .slots
                    .get_mut(&1)
                    .unwrap()
                    .insert(0xd190, vec![255, 255]);
                camera.slots.get_mut(&1).unwrap().insert(0xd191, vec![1, 0]);
            } else {
                camera
                    .slots
                    .get_mut(&1)
                    .unwrap()
                    .insert(0xd19f, vec![255, 127]);
            }
            let mut s = Session::open(camera).await.unwrap();
            let before = read(&mut s, &caps, Target::Slot(1)).await.unwrap();
            let desired = Recipe {
                name: String::new(),
                settings: BTreeMap::from([
                    (Setting::Sharpness, Value::Integer(2)),
                    (Setting::Clarity, Value::Integer(3)),
                ]),
            };
            let error = apply(
                &mut s,
                &caps,
                &before,
                &desired,
                &WritePermit::approve(caps.identity.clone()),
            )
            .await
            .unwrap_err();
            assert!(error.mutation_attempted);
            assert!(error.rollback_errors.is_empty(), "{error}");
            assert_eq!(
                read(&mut s, &caps, Target::Slot(1)).await.unwrap().values,
                before.values
            );
        }
    });
}

#[test]
fn capability_keys_are_observations_and_do_not_authorize_writes() {
    block_on(async {
        let mut camera = Camera::new();
        camera.model = "X-H2".into();
        camera.firmware = "5.20".into();
        let mut key = Vec::new();
        ptp::write_string(&mut key, "X-H2_0200");
        camera.properties.insert(0xd186, key.clone());
        camera.properties.insert(0xd187, key);
        let caps = Capabilities::documented(Identity {
            model: camera.model.clone(),
            firmware: camera.firmware.clone(),
            serial: "synthetic".into(),
        })
        .unwrap();
        let mut session = Session::open(camera).await.unwrap();
        let keys = discover_capability_keys(&mut session, &caps).await.unwrap();
        assert_eq!(keys.primary, "X-H2_0200");
        assert_eq!(keys.primary, keys.secondary);
        assert!(caps.qualification.is_empty());
        assert!(session.into_inner().writes.is_empty());
        let mut session = Session::open(Camera::new()).await.unwrap();
        assert!(
            discover_capability_keys(&mut session, &self::caps())
                .await
                .is_err()
        );
        assert!(session.into_inner().writes.is_empty());
    });
}

#[test]
fn archives_preserve_long_names_and_inactive_sentinels_without_widening_writes() {
    use fujimod_fuji_ptp::archive::{self, Archive};
    block_on(async {
        let mut camera = film_camera();
        camera.model = "X-H2".into();
        camera.firmware = "5.20".into();
        let mut caps = film_caps();
        caps.identity.model = camera.model.clone();
        caps.identity.firmware = camera.firmware.clone();
        caps.properties.insert(
            Setting::DynamicRange,
            self::caps().properties[&Setting::DynamicRange].clone(),
        );
        caps.properties.insert(
            Setting::Grain,
            self::caps().properties[&Setting::Grain].clone(),
        );
        caps.write_order
            .extend([Setting::DynamicRange, Setting::Grain]);
        let long_name = "ABCDEFGHIJKLMNOPQRSTUVWXY";
        for slot in camera.slots.values_mut() {
            let mut name = Vec::new();
            ptp::write_string(&mut name, long_name);
            slot.insert(0xd18d, name);
            slot.insert(0xd190, vec![255, 255]);
            slot.insert(0xd191, vec![1, 0]);
            slot.insert(0xd195, vec![6, 0]); // OFF alias, retain exact bytes.
        }
        let mut session = Session::open(camera).await.unwrap();
        let original = archive::capture(&mut session, &caps).await.unwrap();
        let text = original.to_json().unwrap();
        let parsed = Archive::from_json(&text, &caps).unwrap();
        assert_eq!(text, parsed.to_json().unwrap());
        let document: serde_json::Value = serde_json::from_str(&text).unwrap();
        let inspected = parsed.slot(&caps, 1).unwrap();
        assert_eq!(inspected.name, long_name);
        assert_eq!(inspected.snapshot.values[&Setting::Grain], [6, 0]);
        assert_eq!(
            inspected.snapshot.values[&Setting::DynamicRange],
            [255, 255]
        );
        assert!(parsed.slot(&caps, 0).is_err());
        let duplicated = text.replacen(r#""Grain":"#, r#""Grain": null, "Grain":"#, 1);
        assert!(Archive::from_json(&duplicated, &caps).is_err());
        let mut missing = document.clone();
        missing["slots"]["1"]["values"]
            .as_object_mut()
            .unwrap()
            .remove("Grain");
        assert!(Archive::from_json(&missing.to_string(), &caps).is_err());
        assert_eq!(document["slots"]["1"]["name"], long_name);
        assert_eq!(
            document["slots"]["1"]["preserved"]["DynamicRange"],
            serde_json::json!([255, 255])
        );
        assert_eq!(
            document["slots"]["1"]["preserved"]["Grain"],
            serde_json::json!([6, 0])
        );
        assert!(
            parsed
                .diff(&original, &caps)
                .unwrap()
                .iter()
                .all(|d| d.settings.is_empty())
        );
        let mut edited = document.clone();
        edited["slots"]["1"]["values"]["Sharpness"] = serde_json::json!({"Integer": 2});
        let desired = Archive::from_json(&edited.to_string(), &caps).unwrap();
        archive::restore(
            &mut session,
            &caps,
            &desired,
            &original,
            &WritePermit::approve(caps.identity.clone()),
        )
        .await
        .unwrap();
        let saved = read_slot(&mut session, &caps, 1).await.unwrap();
        assert_eq!(saved.name, long_name);
        assert_eq!(saved.snapshot.values[&Setting::DynamicRange], [255, 255]);
        assert_eq!(saved.snapshot.values[&Setting::Grain], [6, 0]);
        let error = rename_slot(
            &mut session,
            &caps,
            &saved,
            "NEW",
            &WritePermit::approve(caps.identity.clone()),
        )
        .await
        .unwrap_err();
        assert!(!error.mutation_attempted);
        assert!(error.cause.contains("recovery names"));
        edited["slots"]["1"]["name"] = serde_json::json!("NEW");
        assert!(
            Archive::from_json(&edited.to_string(), &caps)
                .unwrap()
                .diff(&original, &caps)
                .is_err()
        );
        // Unknown active values remain capturable but cannot become writes.
        let mut opaque = document;
        opaque["slots"]["1"]["values"]
            .as_object_mut()
            .unwrap()
            .remove("Sharpness");
        opaque["slots"]["1"]["preserved"]["Sharpness"] = serde_json::json!([255, 127]);
        let opaque = Archive::from_json(&opaque.to_string(), &caps).unwrap();
        assert!(opaque.diff(&original, &caps).is_err());
    });
}

#[test]
fn reviewed_import_patches_only_the_chosen_slot_and_preserves_its_name() {
    use fujimod_fuji_ptp::archive::{self, Archive};
    block_on(async {
        let caps = narrow_caps();
        let mut s = Session::open(Camera::new()).await.unwrap();
        let saved = archive::capture(&mut s, &caps).await.unwrap();
        let persisted = saved.to_json().unwrap();
        let saved = Archive::from_json(&persisted, &caps).unwrap();
        let recipe =
            Recipe::from_json(r#"{"name":"Source","settings":{"Sharpness":{"Integer":2}}}"#)
                .unwrap();
        let patch = saved.prepare_recipe(&caps, 6, &recipe).unwrap();
        assert_eq!(patch.destination().name, "C6");
        assert_eq!(patch.requested(), &recipe);
        assert!(patch.review().is_compatible());
        assert_eq!(patch.review().planned_changes.len(), 1);
        patch
            .apply(&mut s, WritePermit::approve(caps.identity.clone()))
            .await
            .unwrap();
        let after = archive::capture(&mut s, &caps).await.unwrap();
        let diff = after.diff(&saved, &caps).unwrap();
        assert_eq!(diff.len(), 7);
        for entry in diff {
            assert_eq!(entry.old_name, entry.new_name);
            if entry.slot == 6 {
                assert_eq!(
                    entry.settings,
                    [Change {
                        setting: Setting::Sharpness,
                        before: Some(Value::Integer(0)),
                        after: Value::Integer(2),
                    }]
                );
            } else {
                assert!(entry.settings.is_empty());
            }
        }
        let exported = after
            .slot(&caps, 6)
            .unwrap()
            .portable_recipe(&caps)
            .unwrap();
        assert_eq!(exported.name, "C6");
        assert_eq!(exported.settings[&Setting::Sharpness], Value::Integer(2));
        assert_eq!(exported.settings[&Setting::Clarity], Value::Integer(0));
        let stale = saved.prepare_recipe(&caps, 6, &recipe).unwrap();
        let error = stale
            .apply(&mut s, WritePermit::approve(caps.identity.clone()))
            .await
            .unwrap_err();
        assert!(!error.mutation_attempted);
        assert!(error.cause.contains("changed"));
    });
}

#[test]
fn unresolved_or_unqualified_slot_import_cannot_mutate() {
    use fujimod_fuji_ptp::archive;
    block_on(async {
        let mut caps = narrow_caps();
        let mut s = Session::open(Camera::new()).await.unwrap();
        let saved = archive::capture(&mut s, &caps).await.unwrap();
        assert!(saved.prepare_recipe(&caps, 1, &Recipe::default()).is_err());
        let current = s.close().await.unwrap();
        let selections = current.selections;
        let mut session = Session::open(current).await.unwrap();
        for value in [99, 1] {
            if value == 1 {
                caps.qualification.clear();
            }
            let requested = Recipe {
                name: String::new(),
                settings: BTreeMap::from([(Setting::Sharpness, Value::Integer(value))]),
            };
            let patch = saved.prepare_recipe(&caps, 1, &requested).unwrap();
            assert!(!patch.review().is_compatible());
            let error = patch
                .apply(&mut session, WritePermit::approve(caps.identity.clone()))
                .await
                .unwrap_err();
            assert!(!error.mutation_attempted);
        }
        assert_eq!(session.close().await.unwrap().selections, selections);
    });
}

fn xe5_caps() -> Capabilities {
    Capabilities::documented(Identity {
        model: "X-E5".into(),
        firmware: "1.12".into(),
        serial: "synthetic".into(),
    })
    .unwrap()
}

fn xe5_snapshot(caps: &Capabilities) -> Snapshot {
    let mut values: BTreeMap<_, _> = caps
        .properties
        .iter()
        .map(|(setting, property)| (*setting, property.values.values().next().unwrap().clone()))
        .collect();
    values.insert(Setting::FilmSimulation, 11u16.to_le_bytes().to_vec());
    values.insert(Setting::WhiteBalance, 0x8007u16.to_le_bytes().to_vec());
    Snapshot {
        identity: caps.identity.clone(),
        target: Target::Slot(7),
        values,
    }
}

#[test]
fn xe5_112_profile_matches_pinned_qualification_encodings() {
    use Setting::*;
    let caps = xe5_caps();
    assert_eq!(
        (caps.slots, caps.selector, caps.required_usb_mode),
        (7, Some(0xd18c), 6)
    );
    assert!(caps.qualification.is_empty());
    assert!(caps.properties.values().all(|p| p.live_code.is_none()));
    let expected = [
        (FilmSimulation, 0xd192, 20),
        (DynamicRangePriority, 0xd191, 1),
        (DynamicRange, 0xd190, 1),
        (Grain, 0xd195, 5),
        (ColorChrome, 0xd196, 3),
        (ColorChromeBlue, 0xd197, 3),
        (SmoothSkin, 0xd198, 1),
        (WhiteBalance, 0xd199, 9),
        (Kelvin, 0xd19c, 1),
        (WhiteBalanceRed, 0xd19a, 1),
        (WhiteBalanceBlue, 0xd19b, 1),
        (Highlight, 0xd19d, 1),
        (Shadow, 0xd19e, 1),
        (Color, 0xd19f, 1),
        (Sharpness, 0xd1a0, 1),
        (NoiseReduction, 0xd1a1, 1),
        (Clarity, 0xd1a2, 1),
    ];
    assert_eq!(caps.properties.len(), expected.len());
    assert_eq!(caps.write_order, expected.map(|(setting, _, _)| setting));
    for (setting, code, count) in expected {
        assert_eq!(caps.properties[&setting].slot_code, Some(code));
        assert_eq!(caps.properties[&setting].values.len(), count);
    }
    for (name, code) in [
        ("AUTO", 2u16),
        ("AUTO AMBIENCE PRIORITY", 0x8021),
        ("DAYLIGHT", 4),
        ("SHADE", 0x8006),
        ("FLUORESCENT_1", 0x8001),
        ("FLUORESCENT_2", 0x8002),
        ("FLUORESCENT_3", 0x8003),
        ("INCANDESCENT", 6),
        ("KELVIN", 0x8007),
    ] {
        assert_eq!(
            caps.properties[&WhiteBalance].values[&Value::Choice(name.into())],
            code.to_le_bytes()
        );
    }
    for (setting, value, wire) in [
        (DynamicRangePriority, Value::Choice("OFF".into()), 0i16),
        (DynamicRange, Value::Integer(100), 100),
        (SmoothSkin, Value::Choice("OFF".into()), 1),
        (Kelvin, Value::Integer(5600), 5600),
        (WhiteBalanceRed, Value::Integer(2), 2),
        (WhiteBalanceBlue, Value::Integer(-3), -3),
        (Highlight, Value::HalfSteps(-1), -5),
        (Shadow, Value::HalfSteps(2), 10),
        (Color, Value::Integer(1), 10),
        (Sharpness, Value::Integer(-1), -10),
        (NoiseReduction, Value::Integer(-2), 0x4000),
        (Clarity, Value::Integer(0), 0),
    ] {
        assert_eq!(caps.properties[&setting].values[&value], wire.to_le_bytes());
    }
    for (index, name) in [
        "PROVIA",
        "Velvia",
        "Astia",
        "PRO Neg. Hi",
        "PRO Neg. Std",
        "Monochrome",
        "Monochrome+Ye",
        "Monochrome+R",
        "Monochrome+G",
        "Sepia",
        "Classic Chrome",
        "ACROS",
        "ACROS+Ye",
        "ACROS+R",
        "ACROS+G",
        "ETERNA",
        "Classic Neg.",
        "ETERNA Bleach Bypass",
        "Nostalgic Neg.",
        "REALA ACE",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            caps.properties[&FilmSimulation].values[&Value::Choice((*name).into())],
            (index as u16 + 1).to_le_bytes()
        );
    }
    for (index, name) in [
        "OFF",
        "WEAK SMALL",
        "STRONG SMALL",
        "WEAK LARGE",
        "STRONG LARGE",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            caps.properties[&Grain].values[&Value::Choice((*name).into())],
            (index as u16 + 1).to_le_bytes()
        );
    }
    for setting in [ColorChrome, ColorChromeBlue] {
        for (index, name) in ["OFF", "WEAK", "STRONG"].iter().enumerate() {
            assert_eq!(
                caps.properties[&setting].values[&Value::Choice((*name).into())],
                (index as u16 + 1).to_le_bytes()
            );
        }
    }
}

#[test]
fn xe5_does_not_inherit_untested_values_targets_or_firmware() {
    use Setting::*;
    let caps = xe5_caps();
    let before = xe5_snapshot(&caps);
    for (setting, value) in [
        (Kelvin, Value::Integer(5500)),
        (DynamicRange, Value::Integer(200)),
        (DynamicRangePriority, Value::Choice("WEAK".into())),
        (Highlight, Value::HalfSteps(0)),
        (Shadow, Value::HalfSteps(0)),
        (Color, Value::Integer(0)),
        (Sharpness, Value::Integer(0)),
        (NoiseReduction, Value::Integer(-4)),
        (Clarity, Value::Integer(1)),
        (WhiteBalanceRed, Value::Integer(0)),
        (WhiteBalanceBlue, Value::Integer(0)),
        (WhiteBalance, Value::Choice("UNDERWATER".into())),
        (WhiteBalance, Value::Choice("AUTO WHITE PRIORITY".into())),
        (SmoothSkin, Value::Choice("WEAK".into())),
        (MonochromeWarmCool, Value::Integer(0)),
        (ImageQuality, Value::Choice("FINE".into())),
    ] {
        let desired = Recipe {
            name: String::new(),
            settings: BTreeMap::from([(setting, value)]),
        };
        assert!(plan(&caps, &before, &desired).is_err(), "{setting:?}");
    }
    for firmware in ["1.11", "1.13", "1.120", ""] {
        let mut identity = caps.identity.clone();
        identity.firmware = firmware.into();
        assert!(Capabilities::documented(identity).is_err());
    }
    for name in ["ACROS", "Sepia"] {
        let desired = Recipe {
            name: String::new(),
            settings: BTreeMap::from([
                (FilmSimulation, Value::Choice(name.into())),
                (WhiteBalanceRed, Value::Integer(2)),
            ]),
        };
        assert!(plan(&caps, &before, &desired).is_err());
    }
    let mut opaque = before.clone();
    opaque.values.insert(Sharpness, vec![0, 0]);
    let desired = Recipe {
        name: String::new(),
        settings: BTreeMap::from([(FilmSimulation, Value::Choice("PROVIA".into()))]),
    };
    assert!(plan(&caps, &opaque, &desired).is_err());
    let mut live = before.clone();
    live.target = Target::Live;
    assert!(plan(&caps, &live, &desired).is_err());
    assert!(plan(&caps, &before, &desired).is_ok());
}

#[test]
fn xe5_slot_addressing_empty_name_and_write_qualification() {
    block_on(async {
        let caps = xe5_caps();
        let before = xe5_snapshot(&caps);
        let mut camera = Camera::new();
        camera.model = "X-E5".into();
        camera.firmware = "1.12".into();
        for slot in camera.slots.values_mut() {
            for (setting, raw) in &before.values {
                slot.insert(caps.properties[setting].slot_code.unwrap(), raw.clone());
            }
            // The pinned qualification found this camera's unnamed C7.
            slot.insert(0xd18d, vec![1, 0, 0]);
        }
        let mut session = Session::open(camera).await.unwrap();
        for slot in [1, 7] {
            let saved = read_slot(&mut session, &caps, slot).await.unwrap();
            assert_eq!(saved.snapshot.target, Target::Slot(slot));
            assert_eq!(saved.snapshot.values, before.values);
            assert!(saved.name.is_empty());
        }
        let mut camera = session.into_inner();
        camera.writes.clear();
        let mut session = Session::open(camera).await.unwrap();
        for target in [Target::Slot(0), Target::Slot(8), Target::Live] {
            assert!(read(&mut session, &caps, target).await.is_err());
        }
        let desired = Recipe {
            name: String::new(),
            settings: BTreeMap::from([(Setting::FilmSimulation, Value::Choice("PROVIA".into()))]),
        };
        let permit = WritePermit::approve(caps.identity.clone());
        let failure = apply(&mut session, &caps, &before, &desired, &permit)
            .await
            .unwrap_err();
        assert!(!failure.mutation_attempted);
        let mut camera = session.into_inner();
        assert!(camera.writes.is_empty());
        camera.reset_on_film = true;
        let untouched = camera.slots[&1].clone();
        let mut session = Session::open(camera).await.unwrap();
        let mut qualified = caps.clone();
        qualified.qualification = "synthetic test only".into();
        apply(&mut session, &qualified, &before, &desired, &permit)
            .await
            .unwrap();
        let after = read_slot(&mut session, &qualified, 7).await.unwrap();
        assert!(after.name.is_empty());
        let mut expected = before.values.clone();
        expected.insert(Setting::FilmSimulation, vec![1, 0]);
        assert_eq!(after.snapshot.values, expected);
        assert_eq!(session.into_inner().slots[&1], untouched);
    });
}

#[test]
fn rollback_reconstructs_remembered_grain_and_checks_each_step() {
    block_on(async {
        for (model, firmware) in [("X-T50", "1.32"), ("GFX100S", "2.13"), ("X-M5", "1.30")] {
            for (saved, seed, change, raw) in [(6, 2, "STRONG LARGE", 5), (7, 5, "WEAK SMALL", 2)] {
                for reject_seed in [false, true] {
                    let mut camera = Camera::new();
                    camera.model = model.into();
                    camera.firmware = firmware.into();
                    camera
                        .slots
                        .get_mut(&1)
                        .unwrap()
                        .insert(0xd195, vec![saved, 0]);
                    camera.ignore_once = Some(0xd1a0);
                    if reject_seed {
                        camera.ignore_values.push((0xd195, vec![seed, 0]));
                    }
                    let mut caps = Capabilities::documented(Identity {
                        model: model.into(),
                        firmware: firmware.into(),
                        serial: "synthetic".into(),
                    })
                    .unwrap();
                    caps.qualification = "synthetic".into();
                    caps.properties
                        .retain(|key, _| matches!(key, Setting::Sharpness | Setting::Grain));
                    caps.write_order = vec![Setting::Grain, Setting::Sharpness];
                    let mut s = Session::open(camera).await.unwrap();
                    let snapshot = read(&mut s, &caps, Target::Slot(1)).await.unwrap();
                    let desired = Recipe {
                        name: String::new(),
                        settings: BTreeMap::from([
                            (Setting::Grain, Value::Choice(change.into())),
                            (Setting::Sharpness, Value::Integer(3)),
                        ]),
                    };
                    let failure = apply(
                        &mut s,
                        &caps,
                        &snapshot,
                        &desired,
                        &WritePermit::approve(caps.identity.clone()),
                    )
                    .await
                    .unwrap_err();
                    assert!(failure.mutation_attempted, "{failure:?}");
                    assert_eq!(
                        !failure.rollback_errors.is_empty(),
                        reject_seed,
                        "{failure:?}"
                    );
                    let camera = s.close().await.unwrap();
                    if reject_seed {
                        assert!(
                            failure
                                .rollback_errors
                                .iter()
                                .any(|msg| msg.contains("remembered grain"))
                        );
                        assert_eq!(camera.grain_writes, [raw, 1]);
                    } else {
                        assert_eq!(camera.grain_writes, [raw, seed, 1]);
                        assert_eq!(camera.slots[&1][&0xd195], [saved, 0]);
                    }
                }
            }
        }
    });
}

#[test]
fn bank_archives_stop_at_the_documented_slot_limit() {
    use fujimod_fuji_ptp::archive::{self, Archive};
    block_on(async {
        for (model, firmware, count) in [
            ("X-M5", "1.30", 4),
            ("GFX100S", "2.13", 6),
            ("X-T50", "1.31", 7),
        ] {
            let caps = Capabilities::documented(Identity {
                model: model.into(),
                firmware: firmware.into(),
                serial: "synthetic".into(),
            })
            .unwrap();
            let mut camera = Camera::new();
            camera.model = model.into();
            camera.firmware = firmware.into();
            camera.slots.retain(|n, _| *n <= count);
            for slot in camera.slots.values_mut() {
                for property in caps.properties.values() {
                    slot.insert(property.slot_code.unwrap(), vec![0xfe, 0xfe]);
                }
            }
            let mut session = Session::open(camera).await.unwrap();
            let archive = archive::capture(&mut session, &caps).await.unwrap();
            let text = archive.to_json().unwrap();
            let parsed = Archive::from_json(&text, &caps).unwrap();
            assert!(parsed.slot(&caps, count + 1).is_err());
            for n in 1..=count {
                let bank = parsed.slot(&caps, n).unwrap();
                assert_eq!(bank.snapshot.values.len(), 23);
                assert!(
                    bank.snapshot
                        .values
                        .values()
                        .all(|raw| raw == &[0xfe, 0xfe])
                );
            }
            assert!(read_slot(&mut session, &caps, count + 1).await.is_err());
            assert_eq!(session.close().await.unwrap().selections, count as usize);
        }
    });
}

#[test]
fn xs20_reads_only_advertised_slot_values_and_only_writes_the_selector() {
    block_on(async {
        let mut camera = Camera::new();
        camera.model = "X-S20".into();
        let slots = camera.slots.get_mut(&4).unwrap();
        slots.clear();
        slots.insert(0xd1a2, vec![0xab, 0xcd, 0xef]);
        let mut session = Session::open(camera).await.unwrap();
        let mut info = session.device_info().await.unwrap();
        info.operations = vec![ptp::GET_DEVICE_PROP_VALUE, ptp::SET_DEVICE_PROP_VALUE];
        info.properties = vec![0xd16e, 0xd18c, 0xd198, 0xd1a2];
        let caps = Capabilities::xs20_bank_snapshot(&info).unwrap();
        let snapshot = read(&mut session, &caps, Target::Slot(4)).await.unwrap();
        assert_eq!(
            snapshot.values,
            BTreeMap::from([(Setting::Clarity, vec![0xab, 0xcd, 0xef])])
        );
        assert!(read(&mut session, &caps, Target::Slot(5)).await.is_err());
        assert!(read(&mut session, &caps, Target::Live).await.is_err());
        assert_eq!(session.close().await.unwrap().writes, vec![0xd18c]);
    });
}
