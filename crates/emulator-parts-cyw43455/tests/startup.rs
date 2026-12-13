use fujimod_emulator_parts_cyw43455::startup::{
    CONSOLE_BYTES, DEV_READY, FW_READY, PROTOCOL_VERSION, SHARED_BYTES, nvram_range, publish,
};

const BASE: u32 = 0x198000;

fn memory(len: usize, words: u16) -> Vec<u8> {
    let mut bytes = vec![0xa5; len];
    bytes[len - 4..len - 2].copy_from_slice(&words.to_le_bytes());
    bytes[len - 2..].copy_from_slice(&(!words).to_le_bytes());
    bytes
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn token_counts_padded_words_at_the_end_of_tcm() {
    assert_eq!(
        nvram_range(BASE, &memory(32, 3)).unwrap(),
        BASE + 16..BASE + 28
    );
    assert_eq!(nvram_range(BASE, &memory(32, 7)).unwrap(), BASE..BASE + 28);
    assert_eq!(nvram_range(BASE, &memory(4, 0)).unwrap(), BASE..BASE);
    assert_eq!(
        nvram_range(0, &memory(0x40000, u16::MAX)).unwrap(),
        0..0x3fffc
    );
    assert!(nvram_range(BASE, &memory(32, 8)).is_err());
    assert!(nvram_range(BASE + 2, &memory(32, 0)).is_err());
    assert!(nvram_range(BASE, &memory(31, 0)).is_err());
    assert!(nvram_range(BASE, &[]).is_err());
    assert!(nvram_range(BASE, &[0; 4]).is_err());
    assert!(nvram_range(0xffff_fffc, &memory(8, 1)).is_err());
    assert_eq!(
        nvram_range(0xffff_fff8, &memory(8, 1)).unwrap(),
        0xffff_fff8..0xffff_fffc
    );
}

#[test]
fn shared_pointer_replaces_token_once_and_preserves_variables() {
    let mut tcm = memory(128, 7);
    let original = tcm.clone();
    let scratch = BASE + 16..BASE + 96;
    publish(BASE, &mut tcm, scratch.clone(), None).unwrap();
    assert_eq!(word(&tcm, 124), BASE + 16);
    assert_eq!(word(&tcm, 16), 3);
    assert_eq!(SHARED_BYTES, 64);
    assert_eq!(&tcm[20..80], &[0; 60]);
    assert_eq!(tcm[..16], original[..16]);
    assert_eq!(tcm[80..124], original[80..124]);
    let published = tcm.clone();
    assert!(publish(BASE, &mut tcm, scratch, None).is_err());
    assert_eq!(tcm, published);
    assert_eq!(PROTOCOL_VERSION, 4);
    assert_eq!(DEV_READY, 0x0004_0002);
    assert_eq!(FW_READY, 0x0004_0008);
}

#[test]
fn console_log_is_empty_and_pointers_are_absolute() {
    assert_eq!(CONSOLE_BYTES, 156);
    for size in [1, 1024, 2024] {
        let mut tcm = memory(4096, 8);
        let end = 32 + SHARED_BYTES + CONSOLE_BYTES + size;
        publish(BASE, &mut tcm, BASE + 32..BASE + end, Some(size)).unwrap();
        let shared = (word(&tcm, 4092) - BASE) as usize;
        assert_eq!(shared, 32);
        let console = (word(&tcm, shared + 20) - BASE) as usize;
        assert_eq!(console, 96);
        assert_eq!(word(&tcm, console + 8), BASE + 252);
        assert_eq!(word(&tcm, console + 12), size);
        assert_eq!(&tcm[console..console + 8], &[0; 8]);
        assert!(tcm[console + 16..end as usize].iter().all(|&v| v == 0));
        assert!(tcm[end as usize..4092].iter().all(|&v| v == 0xa5));
    }
}

#[test]
fn malformed_inputs_never_change_tcm() {
    for (base, start, end, log) in [
        (BASE, BASE - 4, BASE + 128, None),
        (BASE, BASE + 1, BASE + 128, None),
        (BASE, BASE, BASE + 63, None),
        (BASE, BASE + 128, BASE, None),
        (BASE, BASE, BASE + 481, None), // declared range overlaps NVRAM
        (BASE, BASE, BASE + 512, None),
        (BASE, BASE, BASE + 220, Some(1)),
        (BASE, BASE, BASE + 480, Some(0)),
        (BASE, BASE, BASE + 480, Some(u32::MAX)),
        (0, 0, 64, None),
        (0x3fffc, 0x3fffc, 0x4003c, None), // pointer looks like a token
        (0xffff_fe00, 0xffff_ffc0, u32::MAX, None),
    ] {
        let mut tcm = memory(512, 7);
        let before = tcm.clone();
        assert!(publish(base, &mut tcm, start..end, log).is_err());
        assert_eq!(tcm, before);
    }
    let mut broken = memory(128, 1);
    broken[126] ^= 1;
    let original = broken.clone();
    assert!(publish(BASE, &mut broken, BASE..BASE + 64, None).is_err());
    assert_eq!(broken, original);
}
