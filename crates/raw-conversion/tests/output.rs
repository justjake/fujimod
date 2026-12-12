use fujimod_raw_conversion::output::{Format, PREFIX_LIMIT};

fn tiff(little: bool, depths: &[u16]) -> Vec<u8> {
    let short = |v: u16| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    let long = |v: u32| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    let mut b = if little {
        b"II".to_vec()
    } else {
        b"MM".to_vec()
    };
    b.extend(short(42));
    b.extend(long(8));
    b.extend(short(1));
    b.extend(short(258));
    b.extend(short(3));
    b.extend(long(depths.len() as u32));
    if depths.len() <= 2 {
        for d in depths {
            b.extend(short(*d));
        }
        b.resize(22, 0);
        b.extend(long(0));
    } else {
        b.extend(long(26));
        b.extend(long(0));
        for d in depths {
            b.extend(short(*d));
        }
    }
    b
}

fn ftyp(major: &[u8; 4], compatible: &[u8]) -> Vec<u8> {
    let mut b = ((16 + compatible.len()) as u32).to_be_bytes().to_vec();
    b.extend(b"ftyp");
    b.extend(major);
    b.extend([0; 4]);
    b.extend(compatible);
    b
}

#[test]
fn codes_extensions_and_serde() {
    for (format, code, extension, name) in [
        (Format::Jpeg, 7, "jpg", "JPEG"),
        (Format::Tiff8, 9, "tif", "TIFF8"),
        (Format::Tiff16, 11, "tif", "TIFF16"),
        (Format::Heif, 18, "hif", "HEIF"),
    ] {
        assert_eq!(format.code(), code);
        assert_eq!(format.extension(), extension);
        let json = format!("\"{name}\"");
        assert_eq!(serde_json::to_string(&format).unwrap(), json);
        assert_eq!(serde_json::from_str::<Format>(&json).unwrap(), format);
    }
}

#[test]
fn jpeg_requires_marker_prefix() {
    assert_eq!(Format::identify(&[255, 216, 255]).unwrap(), Format::Jpeg);
    for bytes in [&[][..], &[255], &[255, 216], &[255, 216, 0], b"JPEG"] {
        assert!(Format::identify(bytes).is_err());
    }
}

#[test]
fn tiff_both_orders_inline_and_indirect() {
    for little in [false, true] {
        for count in [1, 2, 3, 4] {
            for (bits, expected) in [(8, Format::Tiff8), (16, Format::Tiff16)] {
                let b = tiff(little, &vec![bits; count]);
                assert_eq!(Format::identify(&b).unwrap(), expected);
                for end in 0..b.len() {
                    assert!(Format::identify(&b[..end]).is_err(), "length {end}");
                }
            }
        }
        for depths in [vec![], vec![12], vec![8, 16, 8]] {
            assert!(Format::identify(&tiff(little, &depths)).is_err());
        }
    }
}

#[test]
fn tiff_rejects_untrusted_offsets_counts_and_tags() {
    for (range, value) in [
        (4..8, u32::MAX.to_le_bytes().to_vec()),
        (4..8, 0u32.to_le_bytes().to_vec()),
        (8..10, u16::MAX.to_le_bytes().to_vec()),
        (10..12, 259u16.to_le_bytes().to_vec()),
        (12..14, 4u16.to_le_bytes().to_vec()),
        (14..18, u32::MAX.to_le_bytes().to_vec()),
        (18..22, u32::MAX.to_le_bytes().to_vec()),
    ] {
        let mut b = tiff(true, &[8, 8, 8]);
        b[range].copy_from_slice(&value);
        assert!(Format::identify(&b).is_err());
    }
    let mut duplicate = tiff(true, &[8]);
    let entry = duplicate[10..22].to_vec();
    duplicate.splice(22..22, entry);
    duplicate[8..10].copy_from_slice(&2u16.to_le_bytes());
    assert!(Format::identify(&duplicate).is_err());
    let mut beyond = tiff(true, &[8, 8, 8]);
    beyond[18..22].copy_from_slice(&(PREFIX_LIMIT as u32).to_le_bytes());
    beyond.resize(PREFIX_LIMIT, 0);
    beyond.extend([8, 0, 8, 0, 8, 0]);
    assert!(Format::identify(&beyond).is_err());
}

#[test]
fn heif_brands_sizes_and_minor_version() {
    for b in [
        ftyp(b"heic", b""),
        ftyp(b"mif1", b"heix"),
        ftyp(b"heix", b"mif1"),
    ] {
        assert_eq!(Format::identify(&b).unwrap(), Format::Heif);
        for end in 0..b.len() {
            assert!(Format::identify(&b[..end]).is_err());
        }
    }
    for b in [
        ftyp(b"mif1", b"avif"),
        ftyp(b"hevc", b"msf1"),
        ftyp(b"mif1", b""),
        ftyp(b"mif1", b"heixx"),
    ] {
        assert!(Format::identify(&b).is_err());
    }
    let mut minor = ftyp(b"mif1", b"");
    minor[12..16].copy_from_slice(b"heic");
    assert!(Format::identify(&minor).is_err());
    let b = ftyp(b"heix", b"mif1");
    let mut extended = 1u32.to_be_bytes().to_vec();
    extended.extend(b"ftyp");
    extended.extend(((b.len() + 8) as u64).to_be_bytes());
    extended.extend(&b[8..]);
    assert_eq!(Format::identify(&extended).unwrap(), Format::Heif);
    for size in [0, 7, 12, u32::MAX] {
        let mut b = b.clone();
        b[..4].copy_from_slice(&size.to_be_bytes());
        assert!(Format::identify(&b).is_err());
    }
}

#[test]
fn dimensions_are_primary_bounded_and_checked() {
    let jpeg = [
        0xff, 0xd8, 0xff, 0xc0, 0, 8, 8, 0x10, 0x40, 0x18, 0x60, 0, 0xff, 0xd9,
    ];
    assert_eq!(Format::Jpeg.dimensions(&jpeg).unwrap(), (6240, 4160));
    assert!(Format::Tiff8.dimensions(&jpeg).is_err());
    assert!(Format::Jpeg.dimensions(&[255, 216, 255]).is_err());
    assert!(Format::Heif.dimensions(&ftyp(b"heix", b"mif1")).is_err());
    for little in [false, true] {
        let short = |v: u16| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let long = |v: u32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let mut b = tiff(little, &[16]);
        assert!(Format::Tiff16.dimensions(&b).is_err());
        let mut entries = Vec::new();
        for (tag, kind, value) in [(256u16, 4u16, 6240u32), (257, 3, 4160)] {
            entries.extend(short(tag));
            entries.extend(short(kind));
            entries.extend(long(1));
            if kind == 3 {
                entries.extend(short(value as u16));
                entries.extend([0, 0]);
            } else {
                entries.extend(long(value));
            }
        }
        b.splice(22..22, entries);
        b[8..10].copy_from_slice(&short(3));
        assert_eq!(Format::Tiff16.dimensions(&b).unwrap(), (6240, 4160));
        for value in [0, 65536, u32::MAX] {
            b[30..34].copy_from_slice(&long(value));
            assert!(Format::Tiff16.dimensions(&b).is_err());
        }
    }
}
