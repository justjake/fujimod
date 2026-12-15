use super::*;
use fujimod_emulator_devices::checkpoint::Checkpoint;

fn exchange(
    ap: &mut AccessPoint,
    cmd: u32,
    set: bool,
    input: &[u8],
    up: bool,
    expected: i32,
) -> Vec<u8> {
    let request = Request {
        command: cmd,
        flags: if set { SET } else { 0 },
        input,
        output_len: 64,
    };
    let response = ap.handle(&request, up, false, false).unwrap().unwrap();
    assert_eq!(word(&response, 12) as i32, expected);
    let data = &response[16..];
    assert_eq!(
        valid_reply(
            cmd,
            word(&response, 8),
            expected,
            word(&response, 4) as usize,
            data
        ),
        Some(true)
    );
    data.to_vec()
}

fn name() -> [u8; 36] {
    // SSIDs are length-delimited binary data.
    let mut bytes = [0; 36];
    bytes[..8].copy_from_slice(&[4, 0, 0, 0, 0, 0x80, 0xff, 1]);
    bytes
}

fn configured() -> AccessPoint {
    let mut ap = AccessPoint::default();
    for var in [b"auth".as_slice(), b"wsec", b"wpa_auth"] {
        let input = [var, &[0; 5]].concat();
        exchange(&mut ap, SET_VAR, true, &input, false, 0);
    }
    exchange(&mut ap, 118, true, &1u32.to_le_bytes(), false, 0);
    ap
}

#[test]
fn both_ssid_forms_start_stop_and_restore_without_reactivation() {
    for linux in [false, true] {
        let mut ap = configured();
        let mut join = name().to_vec();
        if linux {
            join.resize(52, 0);
        }
        exchange(&mut ap, 26, true, &join, false, NOT_UP);
        assert_eq!(ap.set_ssid(&join, true, true, false), RADIO_OFF);
        assert_eq!(ap.set_ssid(&join, true, false, true), BUSY);
        exchange(&mut ap, 26, true, &join, true, 0);
        assert!(ap.active());
        assert_eq!(exchange(&mut ap, 25, false, &[], true, 0), name());
        let saved = Checkpoint::encode("ap", &ap).unwrap();
        let mut restored: AccessPoint = saved.decode("ap").unwrap();
        restored.validate(true, false, false).unwrap();
        assert!(restored.validate(false, false, false).is_err());
        assert!(restored.validate(true, true, false).is_err());
        assert!(restored.validate(true, false, true).is_err());
        exchange(&mut restored, 26, true, &[0; 52], true, 0);
        assert!(!restored.active());
        assert!(restored.role());
        assert_eq!(exchange(&mut restored, 25, false, &[], true, 0), [0; 36]);
        exchange(&mut ap, 118, true, &[0; 4], true, 0);
        assert!(!ap.role() && !ap.active());
        exchange(&mut ap, 118, true, &1u32.to_le_bytes(), false, 0);
        assert!(!ap.active());
    }
}

#[test]
fn unsupported_security_cannot_fall_back_to_open() {
    let mut ap = AccessPoint::default();
    exchange(&mut ap, 26, true, &name(), true, NOT_AP);
    exchange(&mut ap, 118, true, &1u32.to_le_bytes(), false, 0);
    for cmd in [22, 134, 165] {
        exchange(&mut ap, 26, true, &name(), true, UNSUPPORTED);
        exchange(&mut ap, cmd, true, &[0; 4], false, 0);
        assert_eq!(exchange(&mut ap, cmd - 1, false, &[], true, 0), [0; 4]);
    }
    for (cmd, var) in [(22, "auth"), (134, "wsec"), (165, "wpa_auth")] {
        let bad = [var.as_bytes(), &[0, 1, 0, 0, 0]].concat();
        exchange(&mut ap, SET_VAR, true, &bad, false, UNSUPPORTED);
        exchange(&mut ap, 26, true, &name(), true, UNSUPPORTED);
        exchange(&mut ap, cmd, true, &[0; 4], false, 0);
        exchange(&mut ap, cmd, true, &[0; 3], false, BAD_ARGUMENT);
        exchange(&mut ap, 26, true, &name(), true, UNSUPPORTED);
        exchange(&mut ap, cmd, true, &[0; 4], false, 0);
    }
    exchange(&mut ap, 26, true, &name(), true, 0);
}

#[test]
fn configuration_readback_and_active_changes() {
    let mut ap = configured();
    for (cmd, value, invalid) in [(76, 200u32, 9u32), (78, 2, 256), (86, 0, 3)] {
        exchange(&mut ap, cmd, true, &value.to_le_bytes(), false, 0);
        exchange(
            &mut ap,
            cmd,
            true,
            &invalid.to_le_bytes(),
            false,
            BAD_ARGUMENT,
        );
        assert_eq!(
            exchange(&mut ap, cmd - 1, false, &[], false, 0),
            value.to_le_bytes()
        );
    }
    for (var, value) in [("apsta", 1u32), ("chanspec", 0x100b)] {
        let key = [var.as_bytes(), &[0]].concat();
        let input = [&key[..], &value.to_le_bytes()].concat();
        exchange(&mut ap, SET_VAR, true, &input, false, 0);
        assert_eq!(
            exchange(&mut ap, GET_VAR, false, &key, false, 0),
            value.to_le_bytes()
        );
    }
    exchange(&mut ap, 26, true, &name(), true, 0);
    exchange(&mut ap, 26, true, &name(), true, 0);
    let mut other = name();
    other[4] = 7;
    exchange(&mut ap, 26, true, &other, true, BUSY);
    exchange(&mut ap, SET_VAR, true, b"closednet\0\x01\0\0\0", true, 0);
    assert!(ap.hidden());
    exchange(
        &mut ap,
        SET_VAR,
        true,
        b"chanspec\0\x01\x10\0\0",
        true,
        BUSY,
    );
    exchange(
        &mut ap,
        SET_VAR,
        true,
        b"chanspec\0\x0c\x10\0\0",
        true,
        BAD_ARGUMENT,
    );
    exchange(&mut ap, 76, true, &200u32.to_le_bytes(), true, 0);
    exchange(&mut ap, 76, true, &100u32.to_le_bytes(), true, BUSY);
    exchange(&mut ap, 78, true, &1u32.to_le_bytes(), true, BUSY);
    assert_eq!(
        (ap.beacon_period(), ap.dtim_period(), ap.chanspec()),
        (200, 2, 0x100b)
    );
    assert_eq!(ap.ssid(), &name()[4..8]);
    ap.stop();
    assert!(!ap.active());
    assert_eq!(ap.chanspec(), 0x100b);
}

#[test]
fn rejects_bad_join_fields_and_inconsistent_snapshots() {
    let mut ap = configured();
    let mut join = [0; 52];
    join[..36].copy_from_slice(&name());
    for end in [0, 4, 35, 37, 51] {
        exchange(&mut ap, 26, true, &join[..end], true, BAD_ARGUMENT);
    }
    for i in 36..52 {
        join[i] = 1;
        exchange(&mut ap, 26, true, &join, true, BAD_ARGUMENT);
        join[i] = 0;
    }
    join[0] = 33;
    exchange(&mut ap, 26, true, &join, true, BAD_ARGUMENT);
    assert!(!ap.active());
    ap.config.chanspec = 0x1801;
    assert!(ap.validate(true, false, false).is_err());
    assert_eq!(valid_reply(25, 1, TOO_SHORT, 36, &[]), Some(true));
    assert_eq!(valid_reply(25, 1, TOO_SHORT, 52, &[]), Some(false));
    assert_eq!(valid_reply(25, 0, 0, 36, &join[..36]), Some(false));
    assert_eq!(valid_reply(76, 3, NOT_AP, 0, &[]), Some(false));
    assert_eq!(valid_reply(GET_VAR, 0, 0, 4, &99u32.to_le_bytes()), None);
    assert_eq!(valid_reply(999, 0, 0, 0, &[]), None);
}

fn set_var(ap: &mut AccessPoint, key: &str, value: u32, expected: i32) {
    let input = [key.as_bytes(), &[0], &value.to_le_bytes()].concat();
    exchange(ap, SET_VAR, true, &input, false, expected);
}

fn check_var(ap: &mut AccessPoint, key: &str, value: u32) {
    let input = [key.as_bytes(), &[0; 5]].concat();
    assert_eq!(
        exchange(ap, GET_VAR, false, &input, false, 0),
        value.to_le_bytes()
    );
}

#[test]
fn explicit_ccmp_profiles_start_restore_and_lock_policy_until_stop() {
    for cipher in [4u32, 0x44] {
        let mut ap = AccessPoint::default();
        assert_eq!(ap.security(), None);
        set_var(&mut ap, "wme_bss_disable", 1, 0);
        set_var(&mut ap, "auth", 0, 0);
        set_var(&mut ap, "wsec", cipher, 0);
        assert_eq!(ap.security(), None);
        if cipher == 0x44 {
            set_var(&mut ap, "mfp", 0, 0);
        }
        set_var(&mut ap, "wpa_auth", 0x80, 0);
        assert_eq!(ap.security(), Some(SecurityMode::Wpa2PskCcmp));
        exchange(&mut ap, 118, true, &1u32.to_le_bytes(), false, 0);
        let saved = Checkpoint::encode("ap", &ap).unwrap();
        let mut restored: AccessPoint = saved.decode("ap").unwrap();
        restored.validate(false, false, false).unwrap();
        assert_eq!(restored.security(), Some(SecurityMode::Wpa2PskCcmp));
        for (key, value) in [
            ("wsec", cipher),
            ("wpa_auth", 128),
            ("auth", 0),
            ("wme_bss_disable", 1),
            ("mfp", 0),
        ] {
            check_var(&mut restored, key, value);
        }
        assert_eq!(
            exchange(&mut restored, 133, false, &[], true, 0),
            cipher.to_le_bytes()
        );
        assert_eq!(
            exchange(&mut restored, 164, false, &[], true, 0),
            128u32.to_le_bytes()
        );
        exchange(&mut restored, 26, true, &name(), true, 0);
        let saved = Checkpoint::encode("ap", &restored).unwrap();
        let mut active: AccessPoint = saved.decode("ap").unwrap();
        active.validate(true, false, false).unwrap();
        assert!(active.active());
        for (key, current, change, status) in [
            ("wsec", cipher, 0, BUSY),
            ("wpa_auth", 128, 0, BUSY),
            ("auth", 0, 1, UNSUPPORTED),
            ("mfp", 0, 2, UNSUPPORTED),
            ("wme_bss_disable", 1, 0, BUSY),
        ] {
            for (value, expected) in [(current, 0), (change, status)] {
                let input = [key.as_bytes(), &[0], &value.to_le_bytes()].concat();
                exchange(&mut active, SET_VAR, true, &input, true, expected);
                check_var(&mut active, key, current);
                assert_eq!(active.security(), Some(SecurityMode::Wpa2PskCcmp));
            }
        }
        active.protection.psk = false;
        assert!(active.validate(true, false, false).is_err());
        active.protection.psk = true;
        exchange(&mut active, 26, true, &[0; 36], true, 0);
        assert!(!active.active());
        set_var(&mut active, "wme_bss_disable", 0, 0);
        check_var(&mut active, "wme_bss_disable", 0);
    }
}

#[test]
fn partial_mixed_and_rejected_protection_cannot_start_an_open_bss() {
    let mut ap = configured();
    assert_eq!(ap.security(), Some(SecurityMode::Open));
    exchange(&mut ap, 134, true, &4u32.to_le_bytes(), false, 0);
    assert_eq!(ap.security(), None);
    exchange(&mut ap, 26, true, &name(), true, UNSUPPORTED);
    exchange(&mut ap, 165, true, &128u32.to_le_bytes(), false, 0);
    for (key, invalid, previous) in [
        ("auth", 1, 0),
        ("wsec", 2, 4),
        ("wsec", 6, 4),
        ("wsec", 64, 4),
        ("wpa_auth", 4, 128),
        ("wpa_auth", 0x84, 128),
        ("mfp", 1, 0),
        ("mfp", 2, 0),
    ] {
        set_var(&mut ap, key, invalid, UNSUPPORTED);
        check_var(&mut ap, key, previous);
        assert_eq!(ap.security(), None);
        set_var(&mut ap, key, previous, 0);
        assert_eq!(ap.security(), Some(SecurityMode::Wpa2PskCcmp));
    }
    set_var(&mut ap, "wme_bss_disable", 2, BAD_ARGUMENT);
    check_var(&mut ap, "wme_bss_disable", 0);
    set_var(&mut ap, "wsec", 0, 0);
    assert_eq!(ap.security(), None);
    exchange(&mut ap, 26, true, &name(), true, UNSUPPORTED);
    set_var(&mut ap, "wpa_auth", 0, 0);
    set_var(&mut ap, "mfp", 2, UNSUPPORTED);
    exchange(&mut ap, 26, true, &name(), true, UNSUPPORTED);
    set_var(&mut ap, "mfp", 0, 0);
    exchange(&mut ap, 26, true, &name(), true, 0);
    exchange(&mut ap, 134, true, &4u32.to_le_bytes(), true, BUSY);
    exchange(&mut ap, 165, true, &128u32.to_le_bytes(), true, BUSY);
    assert_eq!(ap.security(), Some(SecurityMode::Open));
    ap.validate(true, false, false).unwrap();
}

#[test]
fn incomplete_or_corrupted_security_checkpoints_are_rejected() {
    let mut ap = configured();
    let mut saved = serde_json::to_value(&ap).unwrap();
    saved["protection"]["cipher"] = serde_json::json!("Unknown");
    assert!(serde_json::from_value::<AccessPoint>(saved).is_err());
    let mut saved = serde_json::to_value(&ap).unwrap();
    saved.as_object_mut().unwrap().remove("protection");
    assert!(serde_json::from_value::<AccessPoint>(saved).is_err());
    ap.confirmed = 0xff;
    assert!(ap.validate(false, false, false).is_err());
    assert_eq!(valid_reply(133, 0, 0, 4, &6u32.to_le_bytes()), Some(false));
    assert_eq!(
        valid_reply(164, 0, 0, 4, &0x84u32.to_le_bytes()),
        Some(false)
    );
}
