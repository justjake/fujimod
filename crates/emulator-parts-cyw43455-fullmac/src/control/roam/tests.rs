use super::*;

fn exchange(
    state: &mut Roaming,
    command: u32,
    input: &[u8],
    capacity: usize,
    status: i32,
) -> Vec<u8> {
    let request = Request {
        command,
        flags: if command % 2 == 1 { SET } else { 0 },
        input,
        output_len: capacity,
    };
    let response = state.handle(&request).unwrap().unwrap();
    assert_eq!(word(&response, 12) as i32, status);
    let data = &response[16..];
    assert_eq!(
        valid_reply(
            command,
            word(&response, 8),
            status,
            word(&response, 4) as usize,
            data
        ),
        Some(true)
    );
    data.to_vec()
}

fn pair(value: i32, band: u32) -> [u8; 8] {
    let mut bytes = [0; 8];
    bytes[..4].copy_from_slice(&value.to_le_bytes());
    bytes[4..].copy_from_slice(&band.to_le_bytes());
    bytes
}

#[test]
fn two_word_dhd_and_linux_profiles_share_one_band_per_device() {
    let mut radio = Roaming::default();
    for (set, value) in [(55, -72i32), (59, 12), (57, 20)] {
        exchange(&mut radio, set, &pair(value, 3), 8, 0);
        for band in [0, 2, 3] {
            assert_eq!(
                exchange(&mut radio, set - 1, &pair(0, band), 8, 0),
                value.to_le_bytes()
            );
        }
        exchange(&mut radio, set - 1, &pair(0, 2), 3, TOO_SHORT);
        for band in [1, 4, u32::MAX] {
            exchange(&mut radio, set, &pair(value + 1, band), 8, BAD_BAND);
            exchange(&mut radio, set - 1, &pair(0, band), 8, BAD_BAND);
        }
        assert_eq!(
            exchange(&mut radio, set - 1, &[0; 4], 4, 0),
            value.to_le_bytes()
        );
    }
    let mut independent = Roaming::default();
    assert_eq!(
        exchange(&mut independent, 54, &[], 4, 0),
        DEFAULT_TRIGGER.to_le_bytes()
    );
    let mut restored: Roaming =
        serde_json::from_value(serde_json::to_value(&radio).unwrap()).unwrap();
    restored.validate().unwrap();
    assert_eq!(
        exchange(&mut restored, 54, &[], 4, 0),
        (-72i32).to_le_bytes()
    );
    assert_eq!(exchange(&mut restored, 56, &[], 4, 0), 20i32.to_le_bytes());
    assert_eq!(exchange(&mut restored, 58, &[], 4, 0), 12i32.to_le_bytes());
}

#[test]
fn bad_arguments_and_unsupported_policies_do_not_change_thresholds() {
    let mut radio = Roaming::default();
    exchange(&mut radio, 55, &pair(-100, 2), 8, 0);
    for (set, value) in [
        (55, -101),
        (55, 4),
        (57, -1),
        (57, 128),
        (59, -1),
        (59, 65536),
    ] {
        exchange(&mut radio, set, &pair(value, 2), 8, BAD_ARGUMENT);
    }
    for policy in 1..=3 {
        exchange(&mut radio, 55, &pair(policy, 2), 8, UNSUPPORTED);
    }
    for size in [0, 1, 2, 3, 5, 6, 7, 9] {
        exchange(&mut radio, 55, &[0; 9][..size], 8, BAD_ARGUMENT);
    }
    assert_eq!(exchange(&mut radio, 54, &[], 4, 0), (-100i32).to_le_bytes());
    exchange(&mut radio, 55, &pair(0, 3), 8, 0);
    assert_eq!(
        exchange(&mut radio, 54, &[], 4, 0),
        DEFAULT_TRIGGER.to_le_bytes()
    );
    let mut req = Request {
        command: 55,
        flags: 0,
        input: &[0; 8],
        output_len: 8,
    };
    assert!(radio.handle(&req).unwrap().is_err());
    req.command = GET_VAR;
    req.input = b"roam_offload\0";
    assert!(radio.handle(&req).is_none());
}

#[test]
fn iovars_have_independent_domains_and_persist() {
    let mut radio = Roaming::default();
    for (name, value, bad) in [
        ("roam_off", 1i32, 2i32),
        ("roam_bcnloss_off", 1, -1),
        ("roam_env_detection", 3, 4),
        ("fullroamperiod", 60, 65536),
    ] {
        let read = [name.as_bytes(), &[0]].concat();
        let write = |v: i32| [read.as_slice(), &v.to_le_bytes()].concat();
        exchange(&mut radio, SET_VAR, &write(value), 32, 0);
        exchange(&mut radio, SET_VAR, &write(bad), 32, BAD_ARGUMENT);
        exchange(&mut radio, SET_VAR, &read, 32, BAD_ARGUMENT);
        exchange(&mut radio, GET_VAR, &read, 2, TOO_SHORT);
        radio = serde_json::from_value(serde_json::to_value(&radio).unwrap()).unwrap();
        radio.validate().unwrap();
        assert_eq!(
            exchange(&mut radio, GET_VAR, &read, 4, 0),
            value.to_le_bytes()
        );
    }
}

#[test]
fn checkpoint_refuses_out_of_domain_values_and_unreachable_replies() {
    for (key, bad) in [
        ("trigger", 0),
        ("delta", -1),
        ("scan_period", 65536),
        ("full_period", -1),
        ("off", 2),
        ("beacon_loss_off", 3),
        ("environment", 4),
    ] {
        let mut saved = serde_json::to_value(Roaming::default()).unwrap();
        saved[key] = serde_json::json!(bad);
        assert!(
            serde_json::from_value::<Roaming>(saved)
                .unwrap()
                .validate()
                .is_err()
        );
    }
    assert_eq!(valid_reply(54, 0, 0, 4, &[0; 4]), Some(false));
    assert_eq!(valid_reply(56, 0, 0, 4, &[255; 4]), Some(false));
    assert_eq!(valid_reply(58, 1, TOO_SHORT, 8, &[]), Some(false));
    assert_eq!(valid_reply(59, 3, UNSUPPORTED, 0, &[]), Some(false));
    assert_eq!(valid_reply(55, SET, 0, 0, &[0]), Some(false));
    assert_eq!(valid_reply(55, 1, BAD_ARGUMENT, 0, &[]), Some(false));
    assert_eq!(valid_reply(GET_VAR, 0, 0, 4, &[255; 4]), None);
    assert_eq!(valid_reply(60, 0, 0, 4, &[0; 4]), None);
}
