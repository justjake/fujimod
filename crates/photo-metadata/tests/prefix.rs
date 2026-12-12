use fujimod_photo_metadata::{
    Error, Location, raf_preview_range, read, read_jpeg_prefix, write_jpeg_gps,
};

#[test]
fn complete_exif_does_not_require_following_markers() {
    let jpeg = write_jpeg_gps(
        b"\xff\xd8\xff\xd9",
        Location {
            latitude: 1.0,
            longitude: 2.0,
            altitude_meters: None,
        },
    )
    .unwrap();
    let end = jpeg.len() - 2;
    let expected = read(&jpeg).unwrap();
    assert_eq!(read_jpeg_prefix(&jpeg[..end]).unwrap(), expected);
    let mut truncated = jpeg[..end].to_vec();
    truncated.extend([255, 0xe0, 0]);
    assert_eq!(read_jpeg_prefix(&truncated).unwrap(), expected);
    assert!(read(&truncated).is_err());
    for n in 0..end {
        assert!(read_jpeg_prefix(&jpeg[..n]).is_err());
    }
}

#[test]
fn prefix_skips_non_exif_and_checks_boundaries() {
    assert_eq!(
        read_jpeg_prefix(b"\xff\xd8\xff\xd9"),
        Err(Error::MissingExif)
    );
    assert!(read_jpeg_prefix(b"\xff\xd8\xff\xe0\x00\x01").is_err());
    let jpeg = write_jpeg_gps(
        b"\xff\xd8\xff\xd9",
        Location {
            latitude: 1.0,
            longitude: 2.0,
            altitude_meters: None,
        },
    )
    .unwrap();
    let mut prefixed = b"\xff\xd8\xff\xe1\x00\x05XMP".to_vec();
    prefixed.extend_from_slice(&jpeg[2..]);
    assert_eq!(read_jpeg_prefix(&prefixed).unwrap(), read(&jpeg).unwrap());
}

fn header(start: u32, len: u32) -> Vec<u8> {
    let mut bytes = vec![0; 92];
    bytes[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
    bytes[84..88].copy_from_slice(&start.to_be_bytes());
    bytes[88..92].copy_from_slice(&len.to_be_bytes());
    bytes
}
#[test]
fn raf_range_is_checked_against_complete_size() {
    assert_eq!(raf_preview_range(&header(100, 200), 300).unwrap(), 100..300);
    for (start, len, size) in [
        (91, 2, 100),
        (92, 0, 100),
        (92, 1, 100),
        (100, 201, 300),
        (u32::MAX, 2, u32::MAX),
    ] {
        assert!(raf_preview_range(&header(start, len), size).is_err());
    }
    let bytes = header(100, 200);
    for n in 0..92 {
        assert!(raf_preview_range(&bytes[..n], 300).is_err());
    }
    let mut bad = bytes;
    bad[0] = 0;
    assert!(raf_preview_range(&bad, 300).is_err());
}
