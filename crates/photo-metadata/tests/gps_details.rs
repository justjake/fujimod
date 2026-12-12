use fujimod_photo_metadata::*;
const TIFF: &[u8] = b"II*\0\x08\0\0\0\0\0\0\0\0\0";
fn details() -> GpsDetails {
    GpsDetails {
        location: Location {
            latitude: -12.25,
            longitude: 179.5,
            altitude_meters: Some(-3.125),
        },
        utc: Some(GpsUtc {
            year: 2024,
            month: 2,
            day: 29,
            hour: 23,
            minute: 59,
            second: 58,
            microsecond: 123456,
        }),
        horizontal_error_meters: Some(2.125),
        speed: Some(GpsSpeed {
            value: 12.125,
            unit: SpeedUnit::Knots,
        }),
        track: Some(GpsDirection {
            degrees: 359.125,
            reference: DirectionReference::TrueNorth,
        }),
        image_direction: Some(GpsDirection {
            degrees: 12.5,
            reference: DirectionReference::MagneticNorth,
        }),
    }
}
#[test]
fn detailed_tiff_roundtrip_both_byte_orders() {
    for tiff in [TIFF, b"MM\0*\0\0\0\x08\0\0\0\0\0\0"] {
        for unit in [
            SpeedUnit::KilometersPerHour,
            SpeedUnit::MilesPerHour,
            SpeedUnit::Knots,
        ] {
            let mut expected = details();
            expected.speed.as_mut().unwrap().unit = unit;
            let out = write_gps_details(tiff, expected).unwrap();
            assert_eq!(read(&out).unwrap().gps_details().unwrap(), Some(expected));
            assert_eq!(&out[8..tiff.len()], &tiff[8..]);
        }
    }
}
#[test]
fn jpeg_and_raf_preserve_image_payloads() {
    let jpeg = b"\xff\xd8\xff\xda\x00\x02image\xff\xd9";
    let out = write_gps_details(jpeg, details()).unwrap();
    assert!(out.ends_with(&jpeg[2..]));
    assert_eq!(read(&out).unwrap().gps_details().unwrap(), Some(details()));
    let mut raf = vec![0; 100];
    raf[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
    raf[84..88].copy_from_slice(&100u32.to_be_bytes());
    raf[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
    raf.extend(jpeg);
    raf.extend(b"raw sensor bytes");
    let out = write_gps_details(&raf, details()).unwrap();
    assert_eq!(&out[92..raf.len()], &raf[92..]);
    assert_eq!(read(&out).unwrap().gps_details().unwrap(), Some(details()));
}
#[test]
fn omitted_details_replace_stale_standard_fields_but_simple_api_preserves_them() {
    let old = write_gps_details(TIFF, details()).unwrap();
    let simple = write_tiff_gps(&old, details().location).unwrap();
    assert_eq!(
        read(&simple).unwrap().gps_details().unwrap(),
        Some(details())
    );
    let fresh = GpsDetails::from(Location {
        altitude_meters: None,
        ..details().location
    });
    let out = write_gps_details(&old, fresh).unwrap();
    let m = read(&out).unwrap();
    assert_eq!(m.gps_details().unwrap(), Some(fresh));
    assert_eq!(
        m.gps.keys().copied().collect::<Vec<_>>(),
        vec![0, 1, 2, 3, 4]
    );
}
#[test]
fn invalid_fix_values_are_rejected_before_writing() {
    for value in [f64::NAN, f64::INFINITY, -0.1, f64::from(u32::MAX) + 1.0] {
        let mut d = details();
        d.horizontal_error_meters = Some(value);
        assert!(write_gps_details(TIFF, d).is_err());
        let mut d = details();
        d.speed.as_mut().unwrap().value = value;
        assert!(write_gps_details(TIFF, d).is_err());
    }
    for value in [f64::NAN, -0.1, 360.0, 400.0] {
        let mut d = details();
        d.track.as_mut().unwrap().degrees = value;
        assert!(write_gps_details(TIFF, d).is_err());
    }
    for t in [
        GpsUtc {
            year: 2023,
            ..details().utc.unwrap()
        },
        GpsUtc {
            second: 60,
            ..details().utc.unwrap()
        },
        GpsUtc {
            microsecond: 1_000_000,
            ..details().utc.unwrap()
        },
    ] {
        let mut d = details();
        d.utc = Some(t);
        assert!(write_gps_details(TIFF, d).is_err());
    }
}
#[test]
fn partial_pairs_bad_rationals_and_bad_refs_fail_readback() {
    let good = read(&write_gps_details(TIFF, details()).unwrap()).unwrap();
    for tag in [7, 29, 12, 13, 14, 15, 16, 17, 5, 6] {
        let mut m = good.clone();
        m.gps.remove(&tag);
        assert!(m.gps_details().is_err(), "tag {tag}");
    }
    let mut m = good.clone();
    m.gps.get_mut(&31).unwrap().bytes[4..].fill(0);
    assert!(m.gps_details().is_err());
    let mut m = good.clone();
    m.gps.get_mut(&12).unwrap().bytes[0] = b'X';
    assert!(m.gps_details().is_err());
    let mut m = good.clone();
    m.gps.get_mut(&29).unwrap().bytes = b"2023:02:29\0".to_vec();
    assert!(m.gps_details().is_err());
    let mut m = good;
    m.gps.remove(&2);
    m.gps.remove(&4);
    assert!(m.gps_details().is_err());
}

#[test]
fn detailed_replacement_retains_unknown_gps_but_removes_other_fix_fields() {
    let mut old = write_gps_details(TIFF, details()).unwrap();
    let root = u32::from_le_bytes(old[4..8].try_into().unwrap()) as usize;
    let gps = u32::from_le_bytes(old[root + 10..root + 14].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes(old[gps..gps + 2].try_into().unwrap()) as usize;
    for i in 0..count {
        let at = gps + 2 + i * 12;
        match u16::from_le_bytes(old[at..at + 2].try_into().unwrap()) {
            31 => old[at..at + 2].copy_from_slice(&0x8000u16.to_le_bytes()),
            12 => old[at..at + 2].copy_from_slice(&8u16.to_le_bytes()),
            _ => {}
        }
    }
    let before = read(&old).unwrap();
    assert!(before.gps.contains_key(&8));
    let fresh = GpsDetails::from(details().location);
    let out = write_gps_details(&old, fresh).unwrap();
    let after = read(&out).unwrap();
    assert!(!after.gps.contains_key(&8));
    assert_eq!(after.gps.get(&0x8000), before.gps.get(&0x8000));
    assert_eq!(after.gps_details().unwrap(), Some(fresh));
}
