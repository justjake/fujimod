use super::*;

fn synthetic(model: &str, len: usize) -> Vec<u8> {
    let mut bytes = vec![0; len];
    bytes[..20].copy_from_slice(b"FUJIFILMX-BACKUP0100");
    bytes[20..20 + model.len()].copy_from_slice(model.as_bytes());
    bytes[0x34..0x38].copy_from_slice(b"TEST");
    bytes[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
    bytes[0xa0..0xa4].copy_from_slice(&((len - 0xa8) as u32).to_le_bytes());
    if model == "X-T3" {
        bytes[176..178].copy_from_slice(&0xff56u16.to_le_bytes());
    }
    bytes
}
fn capability(model: &str) -> BackupCapability {
    BackupCapability {
        identity: Identity {
            model: model.into(),
            firmware: "test".into(),
            serial: "synthetic".into(),
        },
        maximum_bytes: 100_000,
        qualification: "scripted transport".into(),
    }
}
async fn acquire(caps: &BackupCapability, bytes: Vec<u8>) -> Backup {
    let id = &caps.identity;
    let mut session = Session::open(wire_for(&id.model, &id.firmware, &id.serial, bytes))
        .await
        .unwrap();
    let downloaded = download(&mut session, caps).await.unwrap();
    assert!(!session.is_unused());
    assert!(session.close().await.unwrap().uploads.is_empty());
    downloaded
}
#[test]
fn saved_original_bytes_round_trip_in_a_separate_session() {
    block_on(async {
        // Sizes on the opaque paths are synthetic transport inputs only.
        for (model, size) in [
            ("X100F", 5660),
            ("X-T3", 33404),
            ("X-T5", 0x977c),
            ("X-E5", 4096),
            ("X-S20", 8192),
        ] {
            let caps = capability(model);
            let bytes = synthetic(model, size);
            let original = acquire(&caps, bytes.clone()).await;
            let json = serde_json::to_string(&original.receipt()).unwrap();
            assert!(!json.contains("synthetic"));
            let receipt = serde_json::from_str(&json).unwrap();
            let mut changed = bytes.clone();
            changed[500] = 1;
            if model == "X-T3" {
                changed[176] += 1;
            }
            let current = acquire(&caps, changed.clone()).await;
            assert!(
                current
                    .reopen_original(SettingsFile::parse(changed).unwrap(), &receipt)
                    .is_err()
            );
            let saved = current
                .reopen_original(SettingsFile::parse(bytes.clone()).unwrap(), &receipt)
                .unwrap();
            assert!(saved.edit(&[]).is_err());
            let permit = RestorePermit::approve(&saved);
            let mut session = Session::open(wire_for(model, "test", "synthetic", vec![]))
                .await
                .unwrap();
            assert!(
                restore(&mut session, &caps, &current, &permit)
                    .await
                    .is_err()
            );
            assert!(session.is_unused());
            restore(&mut session, &caps, &saved, &permit).await.unwrap();
            assert!(restore(&mut session, &caps, &saved, &permit).await.is_err());
            let wire = session.close().await.unwrap();
            assert_eq!(wire.uploads.len(), 2);
            assert_eq!(wire.uploads[0].0, 0x100c);
            assert_eq!(wire.uploads[0].1.len(), 1076);
            assert_eq!(wire.uploads[1], (0x100d, bytes));
        }
    });
}

#[test]
fn receipt_checks_firmware_ptp_identity_and_opaque_file_identity() {
    block_on(async {
        let caps = capability("X100F");
        let original = synthetic("X100F", 5660);
        let saved = acquire(&caps, original.clone()).await;
        for i in 0..3 {
            let mut target = caps.clone();
            let mut bytes = original.clone();
            match i {
                0 => target.identity.serial.push('X'),
                1 => target.identity.firmware.push('Y'),
                _ => bytes[0x34] ^= 1,
            }
            let fresh = acquire(&target, bytes).await;
            assert!(
                fresh
                    .reopen_original(saved.file().clone(), &saved.receipt())
                    .is_err()
            );
        }
        let mut session = Session::open(wire_for("X100F", "test", "other", vec![]))
            .await
            .unwrap();
        assert!(
            restore(&mut session, &caps, &saved, &RestorePermit::approve(&saved))
                .await
                .is_err()
        );
        assert!(session.close().await.unwrap().uploads.is_empty());
    });
}

#[test]
fn unknown_body_empty_identity_bad_size_and_checksum_never_upload() {
    block_on(async {
        for (model, size) in [
            ("unknown", 5660),
            ("X100F", 5661),
            ("X-T3", 33404),
            ("X-S20", 4096),
            ("X-E5", 0xa8),
        ] {
            let caps = capability(model);
            let mut bytes = synthetic(model, size);
            if model == "X-T3" {
                bytes[176] ^= 1;
            }
            if model == "X-S20" {
                bytes[0x34..0x54].fill(0);
            }
            let saved = acquire(&caps, bytes).await;
            let mut session = Session::open(wire_for(model, "test", "synthetic", vec![]))
                .await
                .unwrap();
            assert!(
                restore(&mut session, &caps, &saved, &RestorePermit::approve(&saved))
                    .await
                    .is_err()
            );
            assert!(session.is_unused());
            assert!(session.close().await.unwrap().uploads.is_empty());
        }
    });
}

use fujimod_fuji_ptp::recipe::{Recipe, Setting, Value};

fn sharpness() -> Recipe {
    Recipe {
        name: String::new(),
        settings: [(Setting::Sharpness, Value::Integer(2))].into(),
    }
}

#[test]
fn reviewed_legacy_edit_requires_matching_approval_and_new_sessions() {
    block_on(async {
        for (model, len, at) in [("X100F", 5660, 3909 + 9), ("X-T3", 33404, 31658 + 11)] {
            let caps = capability(model);
            let current = acquire(&caps, synthetic(model, len)).await;
            let edit = legacy::Inspector::new(current.file())
                .unwrap()
                .plan_recipe(1, &sharpness())
                .unwrap();
            let plan = current
                .plan_restore(RestoreRequest::LegacyBanks(&edit))
                .unwrap();
            assert_eq!(plan.change_count(), 1);
            assert_eq!(plan.recovery().file(), current.file());
            let target = plan.candidate().bytes().to_vec();
            assert_eq!(target[at], 2);
            let old = plan.compare(&current).unwrap();
            assert!(!old.requested_changes_match());
            assert_eq!(
                old.unchanged,
                Differences {
                    count: 1,
                    first_offset: Some(at)
                }
            );
            let mut s = Session::open(wire_for(model, "test", "synthetic", vec![]))
                .await
                .unwrap();
            assert!(
                plan.upload(&mut s, &caps, &RestorePermit::approve(&current))
                    .await
                    .is_err()
            );
            let mut changed = caps.clone();
            changed.identity.serial.push('X');
            assert!(
                plan.upload(&mut s, &changed, &plan.approve())
                    .await
                    .is_err()
            );
            assert!(s.is_unused());
            plan.upload(&mut s, &caps, &plan.approve()).await.unwrap();
            assert!(plan.readback(&mut s, &caps).await.is_err());
            let wire = s.close().await.unwrap();
            assert_eq!(wire.uploads.len(), 2);
            assert_eq!(wire.uploads[0].1.len(), 1076);
            assert_eq!(wire.uploads[1], (0x100d, target.clone()));
            let mut s = Session::open(wire_for(model, "test", "synthetic", target.clone()))
                .await
                .unwrap();
            assert!(plan.readback(&mut s, &changed).await.is_err());
            assert!(s.is_unused());
            let (fresh, report) = plan.readback(&mut s, &caps).await.unwrap();
            assert!(report.exact_match());
            assert_eq!(report.matched_changes, 1);
            assert!(s.close().await.unwrap().uploads.is_empty());
            assert_eq!(fresh.file(), plan.candidate());
            assert!(
                fresh
                    .plan_restore(RestoreRequest::LegacyBanks(&edit))
                    .is_err()
            );
            let mut altered = target;
            altered[at] = 3;
            altered[512] = 1;
            let other = acquire(&caps, altered).await;
            if model == "X-T3" {
                assert!(plan.compare(&other).is_err()); // invalid checksum
            } else {
                let report = plan.compare(&other).unwrap();
                assert_eq!(report.unexpected.first_offset, Some(at));
                assert_eq!(report.unrelated.first_offset, Some(512));
                assert!(!report.requested_changes_match());
            }
        }
    });
}

#[test]
fn verify_dial_changes_separately_from_checksum_and_other_bytes() {
    block_on(async {
        let caps = capability("X-E5");
        let mut bytes = synthetic("X-E5", 70524);
        bytes[1991] = 1;
        let current = acquire(&caps, bytes.clone()).await;
        let recipe = Recipe {
            name: String::new(),
            settings: [(Setting::FilmSimulation, Value::Choice("Velvia".into()))].into(),
        };
        let edit = xe5::Inspector::new(current.file())
            .unwrap()
            .plan_recipe(1, &recipe)
            .unwrap();
        let plan = current
            .plan_restore(RestoreRequest::Xe5Dial(&edit))
            .unwrap();
        assert_eq!(plan.change_count(), 1);
        assert_eq!(plan.candidate().bytes()[1991], 4);
        assert_eq!(plan.candidate().bytes()[0x120], 3);
        bytes[600] = 1;
        let stale = acquire(&caps, bytes.clone()).await;
        assert!(stale.plan_restore(RestoreRequest::Xe5Dial(&edit)).is_err());
        bytes[1991] = 4;
        let fresh = acquire(&caps, bytes).await;
        let report = plan.compare(&fresh).unwrap();
        assert!(report.requested_changes_match());
        assert!(!report.exact_match());
        assert_eq!(report.checksum.first_offset, Some(0x120));
        assert_eq!(report.unrelated.first_offset, Some(600));
    });
}

#[test]
fn x100vi_recipe_and_field_plans_agree_and_require_a_download() {
    block_on(async {
        let mut caps = capability("X100VI");
        caps.identity.firmware = "1.31".into();
        let current = acquire(&caps, file().into_bytes()).await;
        let edit = current.file().plan_recipe("1.31", 1, &sharpness()).unwrap();
        let plan = current
            .plan_restore(RestoreRequest::X100viRecipe(&edit))
            .unwrap();
        let fields = current
            .plan_restore(RestoreRequest::X100viFields(edit.edits()))
            .unwrap();
        assert_eq!(fields.candidate(), plan.candidate());
        assert_eq!(plan.change_count(), 1);
        assert!(
            current
                .plan_restore(RestoreRequest::X100viFields(&[]))
                .is_err()
        );
        let edited = current.edit(edit.edits()).unwrap();
        assert!(plan.compare(&edited).is_err());
        let observed = acquire(&caps, edited.file().bytes().to_vec()).await;
        assert!(plan.compare(&observed).unwrap().exact_match());
    });
}

#[test]
fn original_plan_checks_download_provenance_and_file_identity() {
    block_on(async {
        let caps = capability("X-S20");
        let mut bytes = synthetic("X-S20", 4096);
        let saved = acquire(&caps, bytes.clone()).await;
        let receipt = saved.receipt();
        let request = || RestoreRequest::Original(saved.file().clone(), &receipt);
        assert!(saved.plan_restore(request()).is_err());
        bytes[200] = 1;
        let current = acquire(&caps, bytes.clone()).await;
        assert!(
            current
                .plan_restore(RestoreRequest::Original(current.file().clone(), &receipt))
                .is_err()
        );
        let plan = current.plan_restore(request()).unwrap();
        let reopened = current
            .reopen_original(saved.file().clone(), &receipt)
            .unwrap();
        assert!(
            reopened
                .plan_restore(RestoreRequest::Original(
                    current.file().clone(),
                    &current.receipt()
                ))
                .is_err()
        );
        assert!(plan.compare(&reopened).is_err());
        assert!(plan.compare(&saved).unwrap().exact_match());
        bytes[0x34] ^= 1;
        assert!(plan.compare(&acquire(&caps, bytes).await).is_err());
        assert!(
            plan.compare(&acquire(&caps, synthetic("X-S20", 4095)).await)
                .is_err()
        );
    });
}
