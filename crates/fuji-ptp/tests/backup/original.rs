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
