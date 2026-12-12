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

fn heif_dimensions_fixture(version: u8, wide: bool, index: u16) -> Vec<u8> {
    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(kind);
        b.extend(body);
        b
    }
    let id = |v: u32| {
        if version == 0 {
            (v as u16).to_be_bytes().to_vec()
        } else {
            v.to_be_bytes().to_vec()
        }
    };
    let mut pitm = vec![version, 0, 0, 0];
    pitm.extend(id(42));
    let mut properties = Vec::new();
    for (w, h) in [(160u32, 120u32), (6240, 4160)] {
        let mut ispe = vec![0; 4];
        ispe.extend(w.to_be_bytes());
        ispe.extend(h.to_be_bytes());
        properties.extend(bx(b"ispe", &ispe));
    }
    let mut ipma = vec![version, 0, 0, u8::from(wide)];
    ipma.extend(2u32.to_be_bytes());
    for (item, property) in [(7, 1), (42, index)] {
        ipma.extend(id(item));
        ipma.push(1);
        if wide {
            ipma.extend((property | 0x8000).to_be_bytes());
        } else {
            ipma.push(property as u8 | 0x80);
        }
    }
    let mut iprp = bx(b"ipco", &properties);
    iprp.extend(bx(b"ipma", &ipma));
    let mut meta = vec![0; 4];
    meta.extend(bx(b"pitm", &pitm));
    meta.extend(bx(b"iprp", &iprp));
    let mut out = ftyp(b"heix", b"mif1");
    out.extend(bx(b"meta", &meta));
    out
}

#[test]
fn heif_resolves_primary_not_thumbnail_without_payload() {
    for version in [0, 1] {
        for wide in [false, true] {
            let mut b = heif_dimensions_fixture(version, wide, 2);
            assert_eq!(
                fujimod_photo_metadata::heif_primary_dimensions(&b).unwrap(),
                (6240, 4160)
            );
            assert_eq!(Format::Heif.dimensions(&b).unwrap(), (6240, 4160));
            for end in 0..b.len() {
                assert!(fujimod_photo_metadata::heif_primary_dimensions(&b[..end]).is_err());
            }
            b.extend(u32::MAX.to_be_bytes());
            b.extend(b"mdat");
            assert_eq!(Format::Heif.dimensions(&b).unwrap(), (6240, 4160));
            for index in [0, 3, 127] {
                assert!(
                    Format::Heif
                        .dimensions(&heif_dimensions_fixture(version, wide, index))
                        .is_err()
                );
            }
        }
    }
}

#[test]
fn heif_rejects_ambiguous_malformed_and_out_of_bound_metadata() {
    let original = heif_dimensions_fixture(0, false, 2);
    for (kind, relative, replacement) in [
        (b"pitm", 4usize, vec![2]),
        (b"ipma", 4, vec![2]),
        (b"ipma", 8, u32::MAX.to_be_bytes().to_vec()),
        (b"ipma", 12, vec![0, 42]),
        (b"ipma", 7, vec![2]),
    ] {
        let mut b = original.clone();
        let at = b.windows(4).position(|v| v == kind).unwrap() + relative;
        b[at..at + replacement.len()].copy_from_slice(&replacement);
        assert!(Format::Heif.dimensions(&b).is_err());
    }
    let mut b = original.clone();
    let at = b.windows(4).rposition(|v| v == b"ispe").unwrap() + 8;
    b[at..at + 4].fill(0);
    assert!(Format::Heif.dimensions(&b).is_err());
    let mut b = ftyp(b"heix", b"mif1");
    b.extend((PREFIX_LIMIT as u32).to_be_bytes());
    b.extend(b"free");
    b.resize(20 + PREFIX_LIMIT, 0);
    b.extend(&original[20..]);
    assert!(Format::Heif.dimensions(&b).is_err());
}

#[test]
fn streamed_tiff_directory_after_pixels_and_out_of_line_samples() {
    use fujimod_raw_conversion::output::Probe;
    for little in [true, false] {
        let long = |v: u32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let original = tiff(little, &[16, 16, 16]);
        let mut bytes = original[..8].to_vec();
        bytes.resize(4 * PREFIX_LIMIT, 0x44);
        let depth = bytes.len() as u32;
        bytes.extend(&original[26..32]);
        let directory = bytes.len();
        bytes[4..8].copy_from_slice(&long(directory as u32));
        bytes.extend(&original[8..26]);
        bytes[directory + 10..directory + 14].copy_from_slice(&long(depth));
        for size in [1, 3, 4096, bytes.len()] {
            let mut probe = Probe::default();
            for part in bytes.chunks(size) {
                probe.push(part);
            }
            assert_eq!(probe.format().unwrap(), Format::Tiff16);
        }
    }
}

#[test]
#[ignore = "set RENDER_FIXTURES to the four 192x128 images described in README.md"]
fn independently_encoded_files() {
    use fujimod_raw_conversion::output::Probe;
    let root = std::path::PathBuf::from(std::env::var_os("RENDER_FIXTURES").unwrap());
    for (name, format) in [
        ("tiff8.tif", Format::Tiff8),
        ("tiff16.tif", Format::Tiff16),
        ("jpeg.jpg", Format::Jpeg),
        ("heif.hif", Format::Heif),
    ] {
        let data = std::fs::read(root.join(name)).unwrap();
        for chunk in [3, 16384, data.len()] {
            let mut probe = Probe::default();
            for part in data.chunks(chunk) {
                probe.push(part);
            }
            assert_eq!(probe.format(), Ok(format), "{name}");
            assert_eq!(probe.dimensions(), Ok((192, 128)), "{name}");
        }
    }
}
