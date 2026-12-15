use flate2::{Compression, write::GzEncoder};
use fujimod_fuji_bluetooth::{Error, PayloadLimits, Vitals, decode_activity};
use std::io::Write;

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}
fn limits() -> PayloadLimits {
    PayloadLimits {
        wire_bytes: 4096,
        expanded_bytes: 4096,
    }
}
#[test]
fn activity_preserves_text_and_checks_both_bounds() {
    let text = "H:\"XLOG\",VER:\"0001\"\nR:\"POW-ON\",TC:25\n";
    let wire = gzip(text.as_bytes());
    assert_eq!(decode_activity(&wire, limits()).unwrap(), text);
    assert_eq!(
        decode_activity(
            &wire,
            PayloadLimits {
                wire_bytes: wire.len() - 1,
                ..limits()
            }
        ),
        Err(Error::Limit)
    );
    assert_eq!(
        decode_activity(
            &wire,
            PayloadLimits {
                expanded_bytes: text.len() - 1,
                ..limits()
            }
        ),
        Err(Error::Limit)
    );
    assert_eq!(
        decode_activity(
            &wire,
            PayloadLimits {
                expanded_bytes: text.len(),
                wire_bytes: wire.len()
            }
        )
        .unwrap(),
        text
    );
}
#[test]
fn rejects_corruption_truncation_trailing_and_multiple_members() {
    let wire = gzip(b"activity");
    for end in 0..wire.len() {
        assert!(
            decode_activity(&wire[..end], limits()).is_err(),
            "prefix {end}"
        );
    }
    let mut corrupt = wire.clone();
    let crc = corrupt.len() - 8;
    corrupt[crc] ^= 1;
    assert!(decode_activity(&corrupt, limits()).is_err());
    let mut trailing = wire.clone();
    trailing.push(0);
    assert!(decode_activity(&trailing, limits()).is_err());
    trailing = wire.clone();
    trailing.extend_from_slice(&wire);
    assert!(decode_activity(&trailing, limits()).is_err());
    assert!(decode_activity(&gzip(&[0xff]), limits()).is_err());
}
#[test]
fn activity_expansion_is_bounded() {
    let wire = gzip(&vec![b'a'; 100_000]);
    assert_eq!(decode_activity(&wire, limits()), Err(Error::Limit));
}
#[test]
fn vitals_preserves_nested_unknown_fields_and_exact_counters() {
    let data = br#"{"total_shot_count":18446744073709551615,"battery_age":{"body":0},"error_log":[],"future":true}"#;
    let vitals = Vitals::parse(data, data.len()).unwrap();
    assert_eq!(vitals.counter("total_shot_count").unwrap(), Some(u64::MAX));
    assert_eq!(vitals.counter("missing").unwrap(), None);
    assert_eq!(vitals.fields()["battery_age"]["body"], 0);
    assert_eq!(vitals.fields()["future"], true);
    assert!(vitals.counter("battery_age").is_err());
    assert!(matches!(
        Vitals::parse(data, data.len() - 1),
        Err(Error::Limit)
    ));
}
#[test]
fn vitals_rejects_invalid_json_and_lossy_counters() {
    for data in [b"[]".as_slice(), b"null", b"{}{}", b"{", &[0xff]] {
        assert!(Vitals::parse(data, 1024).is_err());
    }
    for value in ["-1", "1.5", "18446744073709551616", "null", "\"1\""] {
        let json = format!("{{\"total_shot_count\":{value}}}");
        assert!(
            Vitals::parse(json.as_bytes(), 1024)
                .unwrap()
                .counter("total_shot_count")
                .is_err()
        );
    }
    let deep = format!("{{\"nested\":{}0{}}}", "[".repeat(150), "]".repeat(150));
    assert!(Vitals::parse(deep.as_bytes(), 1024).is_err());
}
