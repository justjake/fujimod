use fujimod_fuji_ptp::backup::*;
fn file() -> SettingsFile {
    let mut bytes = vec![0; 70524];
    bytes[..16].copy_from_slice(b"FUJIFILMX-BACKUP");
    bytes[16..20].copy_from_slice(b"0100");
    bytes[20..26].copy_from_slice(b"X100VI");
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
