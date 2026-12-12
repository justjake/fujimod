use fujimod_photo_metadata::{CaptureTime, Location, Track, TrackPoint};

#[test]
fn preserves_clock_precision_and_zone() {
    for (raw, offset, nanos) in [
        ("20240229T235959", None, 0),
        ("20240229T235959Z", Some(0), 0),
        ("20240229T235959.9+0545", Some(20700), 900_000_000),
        ("20240229T235959.1Z", Some(0), 100_000_000),
        ("20240229T235959-0330", Some(-12600), 0),
    ] {
        let t = CaptureTime::parse_ptp(raw).unwrap();
        assert_eq!((t.utc_offset_seconds, t.nanosecond), (offset, nanos));
        assert_eq!(
            t.utc_seconds(None, 0).ok(),
            offset.map(|o| 1709251199 - i64::from(o))
        );
    }
}

#[test]
fn rejects_invalid_dates_offsets_and_truncated_fields() {
    for raw in [
        "",
        "0",
        "20240101",
        "20240101T00000",
        "00000000T000000",
        "20230229T235959",
        "20241231T240000",
        "20241231T000000.",
        "20241231T000000.10",
        "20241231T000000.+0800",
        "20241231T000000+2460",
        "20241231T000000+05:30",
        "20241231T000000+003",
        "20241231T000000۹",
        "20241231T000000Zx",
        "20241231T000000A0000",
        "20241231X000000",
    ] {
        assert!(CaptureTime::parse_ptp(raw).is_err(), "{raw}");
    }
}

#[test]
fn native_location_segments_preserve_gaps() {
    let point = |unix_seconds| TrackPoint {
        unix_seconds,
        nanosecond: 0,
        location: Location {
            latitude: unix_seconds as f64,
            longitude: 0.,
            altitude_meters: None,
        },
    };
    let track =
        Track::from_segments(vec![vec![point(0), point(2)], vec![], vec![point(4)]]).unwrap();
    assert_eq!(track.interpolate(1, 10), Some(point(1).location));
    assert_eq!(track.interpolate(3, 10), None);
    assert_eq!(track.interpolate(4, 10), Some(point(4).location));
    assert!(Track::from_segments(vec![vec![point(4)], vec![point(4)]]).is_err());
}
