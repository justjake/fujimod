use fujimod_fuji_bluetooth::*;
fn limits() -> PayloadLimits {
    PayloadLimits {
        wire_bytes: 100_000,
        expanded_bytes: 100_000,
    }
}
#[test]
fn zlib_detects_and_roundtrips_expanded_size() {
    let data = vec![42; 70_524];
    let wire = encode_payload(&data, TransferFormat::Zlib, limits()).unwrap();
    assert!(wire.starts_with(&[0x78, 0x9c]));
    assert!(wire.len() < 1000);
    let decoded = decode_payload(&wire, Some(70_524), None, limits()).unwrap();
    assert_eq!(decoded.format, TransferFormat::Zlib);
    assert_eq!(decoded.data, data);
    assert!(decode_payload(&wire, Some(wire.len()), None, limits()).is_err());
}
#[test]
fn plain_format_preserves_bytes_and_requires_exact_size() {
    let wire = b"FUJIFILMX-BACKUP";
    let result = decode_payload(wire, Some(wire.len()), None, limits()).unwrap();
    assert_eq!(result.format, TransferFormat::Plain);
    assert_eq!(result.data, wire);
    assert!(decode_payload(wire, Some(wire.len() - 1), None, limits()).is_err());
    assert!(decode_payload(wire, Some(wire.len() + 1), None, limits()).is_err());
}
#[test]
fn malformed_zlib_never_falls_back_after_detection() {
    let wire = encode_payload(&[7; 4096], TransferFormat::Zlib, limits()).unwrap();
    for len in 2..wire.len() {
        assert!(decode_payload(&wire[..len], None, None, limits()).is_err());
    }
    let mut corrupt = wire.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    assert!(decode_payload(&corrupt, None, None, limits()).is_err());
    let mut trailing = wire.clone();
    trailing.push(0);
    assert!(decode_payload(&trailing, None, None, limits()).is_err());
    let mut concatenated = wire.clone();
    concatenated.extend(wire);
    assert!(decode_payload(&concatenated, None, None, limits()).is_err());
}
#[test]
fn dictionary_stream_is_recognized_and_refused() {
    let bytes = [0x78, 0x20, 0, 0, 0, 0];
    assert_eq!(detect_format(&bytes), TransferFormat::Zlib);
    assert_eq!(
        decode_payload(&bytes, None, None, limits()),
        Err(Error::Unsupported)
    );
}
#[test]
fn independent_compressed_and_expanded_bounds() {
    let wire = encode_payload(&[1; 70_524], TransferFormat::Zlib, limits()).unwrap();
    assert_eq!(
        decode_payload(
            &wire,
            None,
            None,
            PayloadLimits {
                wire_bytes: wire.len(),
                expanded_bytes: 100
            }
        ),
        Err(Error::Limit)
    );
    assert_eq!(
        decode_payload(
            &wire,
            Some(70_524),
            None,
            PayloadLimits {
                wire_bytes: wire.len() - 1,
                expanded_bytes: 100_000
            }
        ),
        Err(Error::Limit)
    );
    assert_eq!(
        encode_payload(
            &[5; 100],
            TransferFormat::Zlib,
            PayloadLimits {
                wire_bytes: 2,
                expanded_bytes: 100
            }
        ),
        Err(Error::Limit)
    );
    assert_eq!(
        encode_payload(
            &[5; 100],
            TransferFormat::Zlib,
            PayloadLimits {
                wire_bytes: 100,
                expanded_bytes: 99
            }
        ),
        Err(Error::Limit)
    );
}
#[test]
fn explicit_format_prevents_header_misclassification() {
    assert!(decode_payload(b"not zlib", None, Some(TransferFormat::Zlib), limits()).is_err());
    let bytes = [0x78, 0x9c, 1, 2];
    assert!(decode_payload(&bytes, None, None, limits()).is_err());
    assert_eq!(
        decode_payload(&bytes, None, Some(TransferFormat::Plain), limits())
            .unwrap()
            .data,
        bytes
    );
}

#[test]
fn independent_rfc1950_vector_decodes_exactly() {
    // Python zlib.compress(b"hello", 6), including its Adler-32 trailer.
    let wire = [
        0x78, 0x9c, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x06, 0x2c, 0x02, 0x15,
    ];
    assert_eq!(
        decode_payload(&wire, Some(5), Some(TransferFormat::Zlib), limits())
            .unwrap()
            .data,
        b"hello"
    );
}
