use fujimod_photo_metadata::*;
const GPX:&[u8]=br#"<?xml version="1.0"?><gpx version="1.1"><trk><trkseg><trkpt lat="10" lon="179"><ele>5</ele><time>1970-01-01T00:00:00Z</time></trkpt><trkpt lat="20" lon="-179"><ele>15</ele><time>1970-01-01T00:00:10Z</time></trkpt></trkseg></trk></gpx>"#;
fn options() -> GeotagOptions {
    GeotagOptions {
        capture_time: Some(
            CaptureTime::parse("1970:01:01 01:00:05", Some("+01:00"), None).unwrap(),
        ),
        max_gap_seconds: 10,
        ..Default::default()
    }
}
#[test]
fn gpx_geotags_and_checks_roundtrip_and_overwrite_policy() {
    let track = Track::from_gpx(GPX).unwrap();
    let original = b"\xff\xd8\xff\xda\0\x02compressed\xff\xd9";
    let GeotagOutcome::Written(bytes) = track.geotag(original, options()).unwrap() else {
        panic!()
    };
    let location = read(&bytes).unwrap().location().unwrap().unwrap();
    assert_eq!(location.latitude, 15.0);
    assert_eq!(location.longitude, -180.0);
    assert_eq!(location.altitude_meters, Some(10.0));
    assert!(bytes.ends_with(&original[2..]));
    assert_eq!(
        track.geotag(&bytes, options()).unwrap(),
        GeotagOutcome::Skipped(SkipReason::AlreadyTagged)
    );
    let opts = GeotagOptions {
        overwrite_existing: true,
        ..options()
    };
    assert!(matches!(
        track.geotag(&bytes, opts).unwrap(),
        GeotagOutcome::Written(_)
    ));
}
#[test]
fn explicit_skip_reasons_and_clock_correction() {
    let track = Track::from_gpx(GPX).unwrap();
    let jpeg = b"\xff\xd8\xff\xd9";
    assert_eq!(
        track.geotag(jpeg, GeotagOptions::default()).unwrap(),
        GeotagOutcome::Skipped(SkipReason::MissingCaptureTime)
    );
    let mut opts = options();
    opts.capture_time.as_mut().unwrap().utc_offset_seconds = None;
    assert_eq!(
        track.geotag(jpeg, opts).unwrap(),
        GeotagOutcome::Skipped(SkipReason::MissingUtcOffset)
    );
    opts.fallback_utc_offset_seconds = Some(3600);
    opts.clock_correction_seconds = 100;
    assert_eq!(
        track.geotag(jpeg, opts).unwrap(),
        GeotagOutcome::Skipped(SkipReason::NoTrackMatch)
    );
    opts.clock_correction_seconds = -5;
    assert!(matches!(
        track.geotag(jpeg, opts).unwrap(),
        GeotagOutcome::Written(_)
    ));
}
#[test]
fn segment_gaps_never_interpolate() {
    let xml = std::str::from_utf8(GPX)
        .unwrap()
        .replace("</trkpt><trkpt", "</trkpt></trkseg><trkseg><trkpt");
    let track = Track::from_gpx(xml.as_bytes()).unwrap();
    assert!(track.interpolate(5, 100).is_none());
    assert!(track.interpolate(0, 0).is_some());
}
#[test]
fn malformed_gpx_is_rejected() {
    for xml in [
        "<gpx>",
        "<!DOCTYPE gpx><gpx/>",
        "<gpx><trk><trkseg><trkpt lat=\"91\" lon=\"0\"><time>1970-01-01T00:00:00Z</time></trkpt></trkseg></trk></gpx>",
    ] {
        assert!(Track::from_gpx(xml.as_bytes()).is_err())
    }
    let no_zone = std::str::from_utf8(GPX)
        .unwrap()
        .replace("00:00:00Z", "00:00:00");
    assert!(Track::from_gpx(no_zone.as_bytes()).is_err());
    let duplicate = std::str::from_utf8(GPX)
        .unwrap()
        .replace("00:00:10Z", "00:00:00Z");
    assert!(Track::from_gpx(duplicate.as_bytes()).is_err());
}

#[test]
fn matches_subsecond_fixes_within_one_second() {
    let xml = std::str::from_utf8(GPX)
        .unwrap()
        .replace("00:00:00Z", "00:00:05.100Z")
        .replace("00:00:10Z", "00:00:05.900Z");
    let track = Track::from_gpx(xml.as_bytes()).unwrap();
    let mut opts = options();
    opts.capture_time.as_mut().unwrap().nanosecond = 500_000_000;
    let GeotagOutcome::Written(bytes) = track.geotag(b"\xff\xd8\xff\xd9", opts).unwrap() else {
        panic!()
    };
    assert_eq!(
        read(&bytes).unwrap().location().unwrap().unwrap().latitude,
        15.
    );
    assert!(track.interpolate(5, 1).is_none());
    assert!(track.interpolate_at(5, 500_000_000, 0).is_none());
}
