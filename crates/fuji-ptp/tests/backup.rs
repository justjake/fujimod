use fujimod_fuji_ptp::backup::*;
fn file() -> SettingsFile {
    let mut bytes = vec![0; 70524];
    bytes[..16].copy_from_slice(b"FUJIFILMX-BACKUP");
    bytes[16..20].copy_from_slice(b"0100");
    bytes[20..26].copy_from_slice(b"X100VI");
    bytes[0x34..0x38].copy_from_slice(b"TEST");
    bytes[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
    bytes[0xa0..0xa4].copy_from_slice(&(70524u32 - 0xa8).to_le_bytes());
    bytes[0x108..0x10c].copy_from_slice(&0x1234ffffu32.to_le_bytes());
    SettingsFile::parse(bytes).unwrap()
}
#[test]
fn edit_preserves_opaque_bytes_and_updates_checksum_with_wraparound() {
    let original = file();
    let edited = original
        .edit(
            "1.31",
            &[FileEdit {
                slot: 7,
                field: FileField::Sharpness,
                raw: 8,
            }],
        )
        .unwrap();
    edited.verify_edit(&original, "1.31").unwrap();
    assert_eq!(&edited.bytes()[0x108..0x10c], &[7, 0, 0x34, 0x12]);
    let changes: Vec<_> = original
        .bytes()
        .iter()
        .zip(edited.bytes())
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(changes, [0x108, 0x109, 0x11079]);
}
#[test]
fn rejects_unknown_layout_corrupt_lengths_and_unqualified_edits() {
    assert!(file().edit("1.32", &[]).is_err());
    assert!(
        file()
            .edit(
                "1.31",
                &[FileEdit {
                    slot: 0,
                    field: FileField::Sharpness,
                    raw: 1
                }]
            )
            .is_err()
    );
    assert!(
        file()
            .edit(
                "1.31",
                &[FileEdit {
                    slot: 1,
                    field: FileField::GrainSize,
                    raw: 2
                }]
            )
            .is_err()
    );
    let original = file();
    let mut bytes = original.bytes().to_vec();
    bytes[0x11000] = 1;
    assert!(
        SettingsFile::parse(bytes)
            .unwrap()
            .verify_edit(&original, "1.31")
            .is_err()
    );
    let mut bytes = original.into_bytes();
    bytes.pop();
    assert!(SettingsFile::parse(bytes).is_err());
    for length in 0..168 {
        assert!(SettingsFile::parse(vec![0; length]).is_err());
    }
}

#[test]
fn qualified_behavior_fields_cover_negative_preamble_and_auto_iso() {
    let original = file();
    let changes = [
        FileEdit {
            slot: 1,
            field: FileField::AfMf,
            raw: 1,
        },
        FileEdit {
            slot: 7,
            field: FileField::ShutterType,
            raw: 1,
        },
        FileEdit {
            slot: 3,
            field: FileField::AutoIsoDefault(2),
            raw: 20,
        },
        FileEdit {
            slot: 3,
            field: FileField::AutoIsoMinimumShutter(2),
            raw: 13,
        },
    ];
    let edited = original.edit("1.31", &changes).unwrap();
    edited.verify_edit(&original, "1.31").unwrap();
    assert_eq!(edited.bytes()[0xf800 - 0x3a], 1);
    assert_eq!(edited.bytes()[0x11000 + 0x144], 1);
    assert!(
        original
            .edit(
                "1.31",
                &[FileEdit {
                    slot: 1,
                    field: FileField::AutoIsoDefault(0),
                    raw: 20
                }]
            )
            .is_err()
    );
    assert!(
        original
            .edit(
                "1.31",
                &[FileEdit {
                    slot: 1,
                    field: FileField::ShutterType,
                    raw: 2
                }]
            )
            .is_err()
    );
    assert!(
        original
            .edit(
                "1.31",
                &[
                    FileEdit {
                        slot: 1,
                        field: FileField::FaceEyeDetection,
                        raw: 1
                    },
                    FileEdit {
                        slot: 1,
                        field: FileField::SubjectDetection,
                        raw: 0
                    }
                ]
            )
            .is_err()
    );
}

use fujimod_fuji_ptp::settings::Identity;
use fujimod_ptp::{self as ptp, Container, ContainerKind, Session, Transport};
use futures_lite::future::block_on;
use std::collections::VecDeque;
struct Wire {
    lose_upload_reply: bool,
    commands: Vec<u16>,
    replies: VecDeque<Container<Vec<u8>>>,
    transaction: u32,
    info: Vec<u8>,
    file: Vec<u8>,
    uploads: Vec<(u16, Vec<u8>)>,
}
impl Transport for Wire {
    async fn send(&mut self, c: Container<&[u8]>) -> ptp::Result<()> {
        if c.kind == ContainerKind::Command {
            self.commands.push(c.code);
        }
        self.transaction = c.transaction;
        if c.kind == ContainerKind::Data {
            self.uploads.push((c.code, c.payload.to_vec()));
            if self.lose_upload_reply && c.code == ptp::SEND_OBJECT {
                return Ok(());
            }
        } else if matches!(c.code, 0x100c | 0x100d) {
            return Ok(());
        }
        let data = if c.kind == ContainerKind::Command {
            match c.code {
                ptp::GET_DEVICE_INFO => Some(self.info.clone()),
                ptp::GET_DEVICE_PROP_VALUE => Some(vec![6, 0]),
                ptp::GET_OBJECT_INFO => {
                    let mut info = vec![0; 52];
                    info[4..6].copy_from_slice(&0x5000u16.to_le_bytes());
                    info[8..12].copy_from_slice(&(self.file.len() as u32).to_le_bytes());
                    info.extend([0; 4]);
                    Some(info)
                }
                ptp::GET_OBJECT => Some(self.file.clone()),
                _ => None,
            }
        } else {
            None
        };
        if let Some(payload) = data {
            self.replies.push_back(Container {
                transaction: c.transaction,
                kind: ContainerKind::Data,
                code: c.code,
                payload,
            });
        }
        self.replies.push_back(Container {
            transaction: c.transaction,
            kind: ContainerKind::Response,
            code: ptp::RESPONSE_OK,
            payload: vec![],
        });
        Ok(())
    }
    async fn receive(&mut self) -> ptp::Result<Container<Vec<u8>>> {
        if self.lose_upload_reply && self.replies.is_empty() {
            return Err(ptp::Error::Transport("lost upload response".into()));
        }
        Ok(self.replies.pop_front().unwrap())
    }
}
fn wire() -> Wire {
    wire_for("X100VI", "1.31", "synthetic", file().into_bytes())
}
fn wire_for(model: &str, version: &str, serial: &str, file: Vec<u8>) -> Wire {
    let mut info = vec![0; 8];
    ptp::write_string(&mut info, "");
    info.extend([0; 2]);
    for _ in 0..5 {
        info.extend([0; 4]);
    }
    for v in ["FUJIFILM", model, version, serial] {
        ptp::write_string(&mut info, v);
    }
    Wire {
        lose_upload_reply: false,
        commands: Vec::new(),
        replies: VecDeque::new(),
        transaction: 0,
        info,
        file,
        uploads: Vec::new(),
    }
}
#[test]
fn native_backup_restore_uses_exact_object_info_and_byte_scoped_permit() {
    block_on(async {
        let caps = BackupCapability {
            identity: Identity {
                model: "X100VI".into(),
                firmware: "1.31".into(),
                serial: "synthetic".into(),
            },
            maximum_bytes: 100000,
            qualification: "synthetic test".into(),
        };
        let mut s = Session::open(wire()).await.unwrap();
        let backup = download(&mut s, &caps).await.unwrap();
        let permit = RestorePermit::approve(&backup);
        assert!(restore(&mut s, &caps, &backup, &permit).await.is_err());
        let mut s = Session::open(s.close().await.unwrap()).await.unwrap();
        restore(&mut s, &caps, &backup, &permit).await.unwrap();
        let edits = [FileEdit {
            slot: 1,
            field: FileField::Sharpness,
            raw: 1,
        }];
        let changed = backup.edit(&edits).unwrap();
        assert!(changed.verify_fields(&backup, &edits).is_err());
        assert!(changed.verify_fields(&changed, &edits).is_ok());
        assert!(changed.verify_fields(&changed, &[]).is_err());
        let mut bytes = changed.file().bytes().to_vec();
        bytes[0xf71e] ^= 1;
        let reopened = backup
            .reopen_trusted(SettingsFile::parse(bytes.clone()).unwrap())
            .unwrap();
        changed.verify_fields(&reopened, &edits).unwrap();
        for offset in [0x34, 0x10a, 0x108, 0xf6c6, 0xf72a, 0x11079] {
            let mut corrupt = bytes.clone();
            corrupt[offset] ^= 1;
            assert!(
                backup
                    .reopen_trusted(SettingsFile::parse(corrupt).unwrap())
                    .is_err(),
                "{offset:#x}"
            );
        }
        assert!(restore(&mut s, &caps, &changed, &permit).await.is_err());
        let wire = s.close().await.unwrap();
        assert_eq!(wire.uploads.len(), 2);
        assert_eq!(wire.uploads[0].0, 0x100c);
        assert_eq!(wire.uploads[0].1.len(), 1076);
        assert_eq!(&wire.uploads[0].1[4..6], &0x5000u16.to_le_bytes());
        assert_eq!(wire.uploads[1].1, backup.file().bytes());
    });
}

#[test]
fn auto_iso_components_are_three_parallel_arrays() {
    use FileField::*;
    let original = file();
    for (slot, base) in [(1, 0xf800), (7, 0x11000)] {
        for bank in 1..=3 {
            for (field, offset, raw) in [
                (AutoIsoDefault(bank), 0xaa, 20),
                (AutoIsoMaximum(bank), 0xad, 1),
                (AutoIsoMinimumShutter(bank), 0xb0, 13),
            ] {
                let edited = original
                    .edit("1.31", &[FileEdit { slot, field, raw }])
                    .unwrap();
                let mut expected = original.bytes().to_vec();
                expected[base + offset + usize::from(bank - 1)] = raw;
                expected[0x108..0x10a].copy_from_slice(&u16::from(raw - 1).to_le_bytes());
                assert!(edited.bytes() == expected, "C{slot} {field:?}");
            }
        }
    }
}

#[test]
fn inspect_is_bounded_preserves_unknowns_and_decodes_verified_values() {
    let mut bytes = file().into_bytes();
    let anchor = 0xf800 + 6 * 0x400;
    bytes[anchor + 0x1e5..anchor + 0x1e5 + 26].copy_from_slice(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ");
    bytes[anchor + 0x79] = 8;
    bytes[anchor + 0x7b] = 7;
    bytes[anchor + 0x81] = 0;
    bytes[anchor + 0x144] = 3;
    bytes[anchor + 0xa2] = 255;
    bytes[anchor + 0xac] = 20;
    bytes[anchor + 0xae] = 1;
    bytes[anchor + 0xb0] = 10;
    let original = SettingsFile::parse(bytes).unwrap();
    let read = original.inspect_slot("1.31", 7).unwrap();
    assert_eq!(read.name.as_deref(), Some("ABCDEFGHIJKLMNOPQRSTUVWXYZ"));
    let field = |f| read.fields.iter().find(|r| r.field == f).unwrap();
    assert_eq!(field(FileField::Sharpness).meaning.as_deref(), Some("-4"));
    assert_eq!(field(FileField::Highlight).meaning.as_deref(), Some("+1.5"));
    assert_eq!(
        field(FileField::GrainStrength).meaning.as_deref(),
        Some("Strong")
    );
    assert!(!field(FileField::ShutterType).editable);
    assert!(
        field(FileField::ShutterType)
            .meaning
            .as_ref()
            .unwrap()
            .contains("Mechanical")
    );
    assert_eq!(field(FileField::PreAf).raw, 255);
    assert_eq!(field(FileField::PreAf).meaning, None);
    assert_eq!(
        field(FileField::AutoIsoDefault(3)).meaning.as_deref(),
        Some("125")
    );
    assert_eq!(
        field(FileField::AutoIsoMaximum(2)).meaning.as_deref(),
        Some("6400")
    );
    assert_eq!(
        field(FileField::AutoIsoMinimumShutter(1))
            .meaning
            .as_deref(),
        Some("1/125 s")
    );
    assert!(read.to_string().contains("Unknown (raw 0xff"));
    assert!(!read.to_string().contains("TEST")); // no opaque body identity
    for slot in [0, 8, 255] {
        assert!(original.inspect_slot("1.31", slot).is_err());
    }
    assert!(original.inspect_slot("1.32", 1).is_err());
    assert!(
        original
            .inspect_field("1.31", 1, FileField::AutoIsoDefault(0))
            .is_err()
    );
    assert!(
        original
            .edit(
                "1.31",
                &[FileEdit {
                    slot: 7,
                    field: FileField::ShutterType,
                    raw: 3
                }]
            )
            .is_err()
    );
}

#[test]
fn offline_edit_plan_uses_editor_gates_and_reports_only_net_changes() {
    let original = file();
    let edits = [
        FileEdit {
            slot: 1,
            field: FileField::Sharpness,
            raw: 8,
        },
        FileEdit {
            slot: 1,
            field: FileField::Sharpness,
            raw: 4,
        },
        FileEdit {
            slot: 7,
            field: FileField::AutoIsoMaximum(3),
            raw: 1,
        },
        FileEdit {
            slot: 1,
            field: FileField::Shadow,
            raw: 0,
        },
    ];
    let before = original.bytes().to_vec();
    let plan = original.plan_edit("1.31", &edits).unwrap();
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].before.raw, 0);
    assert_eq!(plan[0].after.raw, 4);
    assert_eq!(plan[1].after.offset, 0x110af);
    assert!(
        plan[0]
            .to_string()
            .contains("Sharpness: +4 [0x00] -> +0 [0x04]")
    );
    assert_eq!(original.bytes(), before);
    let edited = original.edit("1.31", &edits).unwrap();
    assert_eq!(plan, original.diff_fields("1.31", &edited).unwrap());
    assert!(
        original
            .plan_edit(
                "1.31",
                &[
                    FileEdit {
                        slot: 1,
                        field: FileField::FaceEyeDetection,
                        raw: 1
                    },
                    FileEdit {
                        slot: 1,
                        field: FileField::SubjectDetection,
                        raw: 0
                    },
                ]
            )
            .is_err()
    );
    let mut bytes = original.bytes().to_vec();
    bytes[0x34] ^= 1;
    assert!(
        original
            .diff_fields("1.31", &SettingsFile::parse(bytes).unwrap())
            .is_err()
    );
}

#[test]
fn native_look_extracts_semantic_values_using_the_active_white_balance_entry() {
    use fujimod_fuji_ptp::recipe::{Setting::*, Value::*};
    let mut data = file().into_bytes();
    let c7 = 0x11000;
    data[c7 + 0x1e5..c7 + 0x1e9].copy_from_slice(b"Dawn");
    data[c7 - 0x74..c7 - 0x72].copy_from_slice(&4350u16.to_le_bytes());
    data[c7 - 0x0f] = 10;
    let shifts = c7 - 0x0d;
    data[shifts + 4 * 6..shifts + 4 * 7].copy_from_slice(&[7, 9, 12, 9]);
    data[shifts + 4 * 7..shifts + 4 * 8].copy_from_slice(&[12, 9, 6, 9]);
    for (offset, value) in [
        (0x64, 15),
        (0x32, 2),
        (0x74, 2),
        (0x76, 4),
        (0x77, 3),
        (0x2e, 5),
        (0x7b, 7),
        (0x7d, 3),
        (0x79, 2),
        (0x81, 1),
        (0x82, 1),
    ] {
        data[c7 + offset] = value;
    }
    let original = SettingsFile::parse(data.clone()).unwrap();
    let look = original.inspect_look("1.31", 7).unwrap();
    assert!(look.unresolved.is_empty());
    assert_eq!(look.recipe.name, "Dawn");
    for (field, expected) in [
        (FilmSimulation, Choice("Classic Chrome".into())),
        (ImageQuality, Choice("FINE+RAW".into())),
        (WhiteBalance, Choice("KELVIN".into())),
        (Kelvin, Integer(4350)),
        (WhiteBalanceRed, Integer(2)),
        (WhiteBalanceBlue, Integer(-3)),
        (DynamicRange, Integer(200)),
        (Sharpness, Integer(2)),
        (Highlight, HalfSteps(3)),
        (Shadow, HalfSteps(-1)),
        (Color, Integer(4)),
        (Clarity, Integer(-1)),
        (NoiseReduction, Integer(-4)),
        (Grain, Choice("WEAK LARGE".into())),
    ] {
        assert_eq!(look.recipe.settings[&field], expected, "{field:?}");
    }
    data[c7 - 0x0f] = 3;
    data[c7 + 0x64] = 24;
    let other = SettingsFile::parse(data)
        .unwrap()
        .inspect_look("1.31", 7)
        .unwrap();
    let fields = other.recipe.settings;
    assert_eq!(fields[&FilmSimulation], Choice("ACROS+Ye".into()));
    assert_eq!(fields[&WhiteBalanceRed], Integer(-3));
    assert_eq!(fields[&WhiteBalanceBlue], Integer(3));
    for field in [Kelvin, Color, ColorChrome, ColorChromeBlue] {
        assert!(!fields.contains_key(&field));
    }
    assert!(original.inspect_look("1.32", 7).is_err());
    for slot in [0, 8] {
        assert!(original.inspect_look("1.31", slot).is_err());
    }
}

#[test]
fn native_look_reports_unresolved_bytes_instead_of_implicit_defaults() {
    use fujimod_fuji_ptp::recipe::Setting::*;
    let mut data = file().into_bytes();
    data[0xf800 - 0xf] = 255;
    data[0xf800 + 0x64] = 255;
    data[0xf800 + 0x81] = 1;
    data[0xf800 + 0x82] = 42;
    let look = SettingsFile::parse(data)
        .unwrap()
        .inspect_look("1.31", 1)
        .unwrap();
    assert_eq!(look.unresolved[&FilmSimulation], [255]);
    assert_eq!(look.unresolved[&WhiteBalance], [255]);
    assert_eq!(look.unresolved[&Grain], [1, 42]);
    assert_eq!(look.unresolved[&DynamicRangePriority], [0]);
    for field in [
        FilmSimulation,
        WhiteBalance,
        WhiteBalanceRed,
        WhiteBalanceBlue,
        Kelvin,
        Grain,
        Highlight,
        Shadow,
        DynamicRange,
    ] {
        assert!(!look.recipe.settings.contains_key(&field));
    }
}

#[path = "backup/original.rs"]
mod original;

#[test]
fn lost_final_restore_response_never_replays_and_reconnect_only_reads() {
    block_on(async {
        let caps = BackupCapability {
            identity: Identity {
                model: "X100VI".into(),
                firmware: "1.31".into(),
                serial: "synthetic".into(),
            },
            maximum_bytes: 100000,
            qualification: "synthetic test".into(),
        };
        let mut source = Session::open(wire()).await.unwrap();
        let original = download(&mut source, &caps).await.unwrap();
        let edits = [FileEdit {
            slot: 1,
            field: FileField::Sharpness,
            raw: 1,
        }];
        let changed = original.edit(&edits).unwrap();
        let permit = RestorePermit::approve(&changed);
        let mut session = Session::open(Wire {
            lose_upload_reply: true,
            ..wire()
        })
        .await
        .unwrap();
        let error = restore(&mut session, &caps, &changed, &permit)
            .await
            .unwrap_err();
        assert!(error.contains("lost upload response"));
        let next = session.next_transaction();
        assert!(
            restore(&mut session, &caps, &changed, &permit)
                .await
                .is_err()
        );
        assert!(session.call(ptp::GET_DEVICE_INFO, &[], None).await.is_err());
        assert_eq!(session.next_transaction(), next);
        let mut failed = session.into_inner();
        assert_eq!(
            failed
                .commands
                .iter()
                .filter(|&&op| op == ptp::SEND_OBJECT)
                .count(),
            1
        );
        assert_eq!(failed.uploads.len(), 2);
        let (code, bytes) = failed.uploads.pop().unwrap();
        assert_eq!(code, ptp::SEND_OBJECT);
        assert_eq!(bytes, changed.file().bytes());

        // Simulate a camera that applied the upload despite the missing reply.
        let mut fresh = Session::open(wire_for("X100VI", "1.31", "synthetic", bytes))
            .await
            .unwrap();
        let readback = download(&mut fresh, &caps).await.unwrap();
        changed.verify_fields(&readback, &edits).unwrap();
        let fresh = fresh.close().await.unwrap();
        assert!(fresh.uploads.is_empty());
        assert!(fresh.commands.into_iter().all(|code| matches!(
            code,
            ptp::OPEN_SESSION
                | ptp::CLOSE_SESSION
                | ptp::GET_DEVICE_INFO
                | ptp::GET_DEVICE_PROP_VALUE
                | ptp::GET_OBJECT_INFO
                | ptp::GET_OBJECT
        )));
    });
}
