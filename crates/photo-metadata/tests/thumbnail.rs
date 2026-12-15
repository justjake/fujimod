use fujimod_photo_metadata::embedded_thumbnail;
fn put16(b: &mut [u8], at: usize, v: u16, le: bool) {
    b[at..at + 2].copy_from_slice(&if le { v.to_le_bytes() } else { v.to_be_bytes() });
}
fn put32(b: &mut [u8], at: usize, v: u32, le: bool) {
    b[at..at + 4].copy_from_slice(&if le { v.to_le_bytes() } else { v.to_be_bytes() });
}
fn jpeg(le: bool) -> Vec<u8> {
    let mut t = vec![0; 60];
    t[..4].copy_from_slice(if le { b"II*\0" } else { b"MM\0*" });
    put32(&mut t, 4, 8, le);
    put32(&mut t, 10, 14, le);
    put16(&mut t, 14, 3, le);
    for (i, (tag, kind, val)) in [(0x0103, 3, 6), (0x0201, 4, 56), (0x0202, 4, 4)]
        .into_iter()
        .enumerate()
    {
        let at = 16 + i * 12;
        put16(&mut t, at, tag, le);
        put16(&mut t, at + 2, kind, le);
        put32(&mut t, at + 4, 1, le);
        if kind == 3 {
            put16(&mut t, at + 8, val as u16, le);
        } else {
            put32(&mut t, at + 8, val, le);
        }
    }
    t[56..].copy_from_slice(&[255, 216, 255, 217]);
    let mut b = vec![255, 216, 255, 225];
    b.extend(68u16.to_be_bytes());
    b.extend(b"Exif\0\0");
    b.extend(t);
    b.extend([255, 218]);
    b
}
#[test]
fn endian_and_borrowed_prefix() {
    for le in [true, false] {
        let b = jpeg(le);
        let thumb = embedded_thumbnail(&b, b.len() as u32 + 1000)
            .unwrap()
            .unwrap();
        assert_eq!(thumb, [255, 216, 255, 217]);
        assert_eq!(thumb.as_ptr(), b[68..].as_ptr());
    }
}
#[test]
fn raf_bounds_and_prefix_only() {
    let j = jpeg(true);
    let mut b = vec![0; 100];
    b[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
    b[84..88].copy_from_slice(&100u32.to_be_bytes());
    b[88..92].copy_from_slice(&1000u32.to_be_bytes());
    b.extend(j);
    assert!(embedded_thumbnail(&b, 1100).unwrap().is_some());
    assert!(embedded_thumbnail(&b, 1099).is_err());
    assert_eq!(embedded_thumbnail(&b[..100], 1100).unwrap(), None);
}
#[test]
fn malformed_ranges_types_duplicates_and_jpeg() {
    for (at, value) in [(12 + 36, 255), (12 + 30, 3), (12 + 40, 1), (68, 0), (71, 0)] {
        let mut b = jpeg(true);
        b[at] = value;
        assert!(
            embedded_thumbnail(&b, b.len() as u32).is_err(),
            "offset {at}"
        );
    }
    let b = jpeg(true);
    assert!(embedded_thumbnail(&b, b.len() as u32 - 1).is_err());
    for end in 12..72 {
        assert!(embedded_thumbnail(&b[..end], b.len() as u32).is_err());
    }
}
#[test]
fn missing_and_unsupported() {
    assert_eq!(embedded_thumbnail(b"HEIF", 4).unwrap(), None);
    assert_eq!(embedded_thumbnail(&[255, 216, 255, 217], 4).unwrap(), None);
    let mut b = jpeg(true);
    put32(&mut b, 22, 0, true);
    assert_eq!(embedded_thumbnail(&b, b.len() as u32).unwrap(), None);
    let mut b = jpeg(true);
    put16(&mut b, 36, 1, true);
    assert_eq!(embedded_thumbnail(&b, b.len() as u32).unwrap(), None);
}

#[test]
fn rejects_duplicate_tags_and_directory_cycles() {
    let mut b = jpeg(true);
    put16(&mut b, 52, 0x0201, true);
    assert!(embedded_thumbnail(&b, b.len() as u32).is_err());
    let mut b = jpeg(true);
    put32(&mut b, 22, 8, true);
    assert!(embedded_thumbnail(&b, b.len() as u32).is_err());
}
