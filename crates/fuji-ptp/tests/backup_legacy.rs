use fujimod_fuji_ptp::{
    backup::{SettingsFile, legacy::*},
    recipe::{Setting, Value},
};
fn file(model: &str, len: usize) -> SettingsFile {
    let mut b = vec![0; len];
    b[..16].copy_from_slice(b"FUJIFILMX-BACKUP");
    b[16..20].copy_from_slice(b"0100");
    b[20..20 + model.len()].copy_from_slice(model.as_bytes());
    b[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
    b[0xa0..0xa4].copy_from_slice(&((len - 0xa8) as u32).to_le_bytes());
    SettingsFile::parse(b).unwrap()
}
fn patch(f: &SettingsFile, at: usize, bytes: &[u8]) -> SettingsFile {
    let mut b = f.bytes().to_vec();
    b[at..at + bytes.len()].copy_from_slice(bytes);
    SettingsFile::parse(b).unwrap()
}
#[test]
fn only_published_body_sizes_and_slots_are_accepted() {
    for (model, len) in [("X100F", 5660), ("X-T3", 33404)] {
        let f = file(model, len);
        let reader = Inspector::new(&f).unwrap();
        assert!(reader.firmware_evidence().contains("Unrecorded"));
        assert!(reader.slot(0).is_err());
        assert!(reader.slot(8).is_err());
        for slot in 1..=7 {
            assert_eq!(reader.slot(slot).unwrap().number, slot);
        }
        for length in [len - 1, len + 1] {
            assert!(Inspector::new(&file(model, length)).is_err());
        }
        assert!(f.edit("1.00", &[]).is_err());
    }
    for model in ["X-T20", "X-T2", "X-E3", "X-Pro2", "X-T30"] {
        for len in [5660, 33404] {
            assert!(Inspector::new(&file(model, len)).is_err());
        }
    }
}
#[test]
fn layouts_are_distinct_and_color_lookup_is_not_linear() {
    for (model, len, first, color, chrome) in [
        ("X100F", 5660, 3909, 7, None),
        ("X-T3", 33404, 31658, 9, Some(14)),
    ] {
        let original = file(model, len);
        let a = first + 6 * 256;
        let f = patch(&original, a + color, &[7]);
        let reader = Inspector::new(&f).unwrap();
        let slot = reader.slot(7).unwrap();
        assert_eq!(
            slot.fields
                .iter()
                .find(|f| f.setting == Setting::FilmSimulation)
                .unwrap()
                .offset,
            a
        );
        assert_eq!(
            reader.inspect_look(7).unwrap().recipe.settings[&Setting::Color],
            Value::Integer(-2)
        );
        let f = patch(&f, a + color, &[8]);
        assert_eq!(
            Inspector::new(&f)
                .unwrap()
                .inspect_look(7)
                .unwrap()
                .recipe
                .settings[&Setting::Color],
            Value::Integer(-1)
        );
        assert_eq!(
            slot.fields
                .iter()
                .find(|f| f.setting == Setting::ColorChrome)
                .map(|f| f.offset),
            chrome.map(|r| a + r)
        );
    }
}
#[test]
fn partial_recipes_do_not_guess_grain_size_kelvin_or_missing_films() {
    let base = file("X100F", 5660);
    let a = 3909;
    let f = patch(&patch(&base, a - 33, &[8]), a - 32, &[10]);
    let r = Inspector::new(&f).unwrap().inspect_look(1).unwrap();
    assert_eq!(r.recipe.settings[&Setting::Kelvin], Value::Integer(5000));
    assert!(r.unresolved.contains_key(&Setting::Grain));
    let f = patch(&f, a - 32, &[9]);
    let r = Inspector::new(&f).unwrap().inspect_look(1).unwrap();
    assert_eq!(r.unresolved[&Setting::Kelvin], [9]);
    let f = patch(&f, a - 33, &[1]);
    let r = Inspector::new(&f).unwrap().inspect_look(1).unwrap();
    assert!(!r.recipe.settings.contains_key(&Setting::Kelvin));
    assert!(!r.unresolved.contains_key(&Setting::Kelvin));
    let f = patch(&f, a, &[14]);
    let r = Inspector::new(&f).unwrap().inspect_look(1).unwrap();
    assert_eq!(
        r.recipe.settings[&Setting::FilmSimulation],
        Value::Choice("ACROS".into())
    );
    assert!(!r.recipe.settings.contains_key(&Setting::Color));
    let f = patch(&f, a, &[18]);
    let r = Inspector::new(&f).unwrap().inspect_look(1).unwrap();
    assert_eq!(r.unresolved[&Setting::FilmSimulation], [18]);
    assert!(r.unresolved.contains_key(&Setting::Color));
    let xt3 = patch(&file("X-T3", 33404), 31658, &[18]);
    assert_eq!(
        Inspector::new(&xt3)
            .unwrap()
            .inspect_look(1)
            .unwrap()
            .recipe
            .settings[&Setting::FilmSimulation],
        Value::Choice("ETERNA".into())
    );
}
#[test]
fn checksum_comparison_obeys_only_the_documented_xt3_exclusions() {
    let original = file("X-T3", 33404);
    let sum = Inspector::new(&original).unwrap().checksum().unwrap();
    assert_eq!(sum.computed, 0xff56);
    assert!(!sum.matches);
    let f = patch(&original, 176, &sum.computed.to_le_bytes());
    assert!(Inspector::new(&f).unwrap().checksum().unwrap().matches);
    let excluded = patch(&f, 0x7af6, &[1, 2, 3, 4]);
    assert!(
        Inspector::new(&excluded)
            .unwrap()
            .checksum()
            .unwrap()
            .matches
    );
    for at in [0xa8, 178, 0x7afa, 33403] {
        assert!(
            !Inspector::new(&patch(&f, at, &[1]))
                .unwrap()
                .checksum()
                .unwrap()
                .matches
        );
    }
    assert!(
        Inspector::new(&file("X100F", 5660))
            .unwrap()
            .checksum()
            .is_none()
    );
}
#[test]
fn bounded_diffs_include_names_and_preserve_unknown_bytes() {
    let original = file("X-T3", 33404);
    let named = patch(&original, 31658 + 67, b"TEST\0");
    let changed = patch(&named, 31658 + 256 + 11, &[255]);
    let before = Inspector::new(&original).unwrap();
    let after = Inspector::new(&changed).unwrap();
    let diff = before.diff(&after).unwrap();
    assert_eq!(diff.len(), 2);
    assert!(matches!(&diff[0],Difference::Name{slot:1,after:Some(name),..} if name=="TEST"));
    assert!(
        matches!(&diff[1],Difference::Field{slot:2,after,..} if after.raw==255 && after.meaning.is_none())
    );
    assert!(after.slot(1).unwrap().to_string().contains("C1: TEST"));
    assert_eq!(
        after.inspect_look(2).unwrap().unresolved[&Setting::Sharpness],
        [255]
    );
    let unrelated = patch(&original, 500, &[1]);
    assert!(
        before
            .diff(&Inspector::new(&unrelated).unwrap())
            .unwrap()
            .is_empty()
    );
    let x100f = file("X100F", 5660);
    assert!(before.diff(&Inspector::new(&x100f).unwrap()).is_err());
    let invalid = patch(&original, 31658 + 67, &[0xff]);
    assert!(Inspector::new(&invalid).unwrap().slot(1).is_err());
}
