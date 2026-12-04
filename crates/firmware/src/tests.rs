use super::*;

#[test]
fn recompress_preserves_unmodified_tokens_and_prevents_dictionary_edit_propagation() {
    let original = stream(&[1, b'A', 0x80, 0x1f, 0x80, 0x1f], 31);
    let mut replacement = vec![b'A'; 31];
    assert_eq!(recompress(&original, &replacement).unwrap(), original);
    for index in [0, 1, 15, 16, 30] {
        replacement[index] = b'B';
        let packed = recompress(&original, &replacement).unwrap();
        assert_eq!(decompress(&packed).unwrap().0, replacement);
        replacement[index] = b'A';
    }
    assert!(recompress(&original, b"short").is_err());
    assert!(recompress(&original[..21], &replacement).is_err());
}
fn stream(body: &[u8], size: u32) -> Vec<u8> {
    let packed = body.len() as u32 + 20;
    [
        [size, packed, packed.div_ceil(0x4000), 0x4000, 4]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
        body.to_vec(),
    ]
    .concat()
}
fn put(data: &mut [u8], offset: usize, values: &[u32]) {
    for (i, v) in values.iter().enumerate() {
        data[offset + i * 4..offset + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
}
#[test]
fn tokens_and_scan() {
    let encoded = stream(&[1, b'A', 0x80, 0x1f], 16);
    let (data, c) = decompress(&encoded).unwrap();
    assert_eq!(data, b"AAAAAAAAAAAAAAAA");
    assert_eq!((c.literals, c.matches), (1, 1));
    let candidates = scan(&invert(&encoded));
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].decoded, data);
    assert_eq!(invert(&invert(&encoded)), encoded);
    let raw: Vec<u8> = (0..2047).map(|i| (i * 37 + 19) as u8).collect();
    let mut body = Vec::new();
    for c in raw.chunks(127) {
        body.push(c.len() as u8);
        body.extend(c);
    }
    body.extend([255, 255]);
    assert_eq!(
        decompress(&stream(&body, 2062)).unwrap().0,
        [raw.clone(), raw[..15].to_vec()].concat()
    );
}
#[test]
fn method4_back_references_repeat_overlapping_periods() {
    for distance in 1..=16 {
        let pattern: Vec<u8> = (1..=distance).collect();
        for length in 1..=15 {
            let mut body = vec![distance];
            body.extend(&pattern);
            body.extend([0x80 | (distance >> 4), (distance << 4) | length]);
            let size = u32::from(distance + length);
            let expected: Vec<u8> = pattern
                .iter()
                .copied()
                .cycle()
                .take(size as usize)
                .collect();
            let (bytes, compression) = decompress(&stream(&body, size)).unwrap();
            assert_eq!(bytes, expected, "distance {distance}, length {length}");
            assert_eq!((compression.literals, compression.matches), (1, 1));
        }
    }
}

#[test]
fn complemented_method4_preserves_decoded_bytes_and_errors() {
    let encoded = stream(&[2, b'A', b'B', 0x80, 0x27], 9);
    for len in 0..=encoded.len() {
        assert_eq!(
            decode_method4::<0xff>(&invert(&encoded[..len])),
            decompress(&encoded[..len])
        );
    }
    for offset in 0..encoded.len() {
        let mut damaged = encoded.clone();
        damaged[offset] ^= 0x55;
        assert_eq!(
            decode_method4::<0xff>(&invert(&damaged)),
            decompress(&damaged)
        );
    }
}

#[test]
fn malformed_tokens() {
    for (body, size) in [
        (vec![0], 0),
        (vec![3, b'A'], 3),
        (vec![0x80], 1),
        (vec![0x80, 0x1f], 15),
        (vec![1, b'A', 0x80, 0x0f], 16),
        (vec![1, b'A', 0x80, 0x10], 1),
        (vec![1, b'A'], 0),
        (vec![1, b'A'], 2),
        (vec![], u32::MAX),
    ] {
        assert!(decompress(&stream(&body, size)).is_err());
    }
    let valid = stream(&[1, b'A'], 1);
    for n in 0..valid.len() {
        assert!(decompress(&valid[..n]).is_err());
    }
    for offset in [8, 12, 16] {
        let mut bad = valid.clone();
        put(&mut bad, offset, &[7]);
        assert!(decompress(&bad).is_err());
    }
}
#[test]
fn headers_raw_and_typed_image() {
    for bits in [32, 64] {
        let mut data = Vec::new();
        for v in [0u64, 0x1000, 64, 0x1020, 0, 0, 0, 0xaaaaffff] {
            data.extend_from_slice(&v.to_le_bytes()[..bits / 8]);
        }
        data.resize(64, 0);
        let spec = RawSpec {
            offset: 0,
            size: 64,
            base: 0x1000,
            header_bits: Some(bits as u8),
            entry: Some(0x1020),
            architecture_bits: bits as u8,
        };
        assert_eq!(raw(&data, &spec).unwrap(), data);
        assert!(raw(&data, &RawSpec { size: 65, ..spec }).is_err());
        assert!(
            raw(
                &data,
                &RawSpec {
                    architecture_bits: 0,
                    ..spec
                }
            )
            .is_err()
        );
        let image = decode(
            &invert(&data),
            &[Mapping {
                name: "code".into(),
                offset: 0,
                size: 64,
                base: 0x1000,
                executable: true,
                encoding: Encoding::Raw,
            }],
        )
        .unwrap();
        assert_eq!(image.units[0].bytes, data);
        assert_eq!(image.units.len(), 1);
        assert_eq!(image.units[0].base, 0x1000);
        assert!(image.units[0].executable);
    }
    assert!(inner_header(&[0; 64]).is_none());
    assert!(extent(&[], u64::MAX, 2).is_err());
}
fn overlay_fixture() -> Vec<u8> {
    let mut data = vec![0; 0x20004];
    put(&mut data, 0, &[0x40001040, 0x40001100]);
    put(
        &mut data,
        0x40,
        &[4, 0x2000, 4, 0, 0, 0x200, 0x20000, 0x20, 1],
    );
    put(&mut data, 0x64, &[6, 0, 0, 0, 0, 0x20000, 0x20000, 0x20, 0]);
    put(&mut data, 0x88, &[u32::MAX]);
    put(&mut data, 0x100, &[0x40001120, 0x40000, 0x20000]);
    put(&mut data, 0x120, &[0, 0x40000, 4, 0, 0, 0x48]);
    put(&mut data, 0x138, &[1, 0x40000, 4, 0, 0, 0x49]);
    put(&mut data, 0x150, &[u32::MAX]);
    data[0x20000..].copy_from_slice(b"code");
    data
}
fn parse_overlays(data: &[u8]) -> Result<Vec<Overlay>> {
    overlays(
        data,
        &OverlayTable {
            offset: 0,
            base: 0x1000,
            size: 0x200,
            alias: 0x40000000,
            flash_dat_bias: 0,
            section_id: 6,
            streams: &[(0x2000, 0x200)],
        },
    )
}
#[test]
fn bounded_overlay_tables() {
    let data = overlay_fixture();
    let rows = parse_overlays(&data).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].dat_offset, 0x20000);
    assert_eq!(rows[0].address, rows[1].address);
    for (offset, value) in [
        (0, 0x40000900),
        (0, 0x40001041),
        (0x120 + 12, 1),
        (0x120 + 8, 0x20001),
        (0x100 + 8, 0),
        (0x64, 4),
        (0x40 + 20, 0x201),
        (0x150, 0),
    ] {
        let mut bad = data.clone();
        put(&mut bad, offset, &[value]);
        assert!(parse_overlays(&bad).is_err(), "{offset:x}");
    }
}
#[test]
fn outer_headers_and_signed_trailer() {
    for (kind, size) in [(4, 0x25c), (5, 0x268), (6, 0x27c), (8, 0x2bc)] {
        let mut data = vec![0; size];
        put(&mut data, 0, &[kind]);
        put(&mut data, 0x204, &[1, 0x23]);
        if kind == 8 {
            data.extend([0x30, 6, 2, 1, 1, 2, 1, 2]);
        }
        let h = outer_header(&data).unwrap();
        assert_eq!(h.payload_offset, size);
        assert_eq!(h.version_minor, 0x23);
        assert_eq!(h.signature_der.is_some(), kind == 8);
        if kind == 8 {
            assert_eq!(h.signed_bytes.unwrap().len(), size);
            data.pop();
            assert!(outer_header(&data).is_err());
        }
        assert!(outer_header(&data[..size - 1]).is_err());
    }
    for der in [
        &[0x30, 6, 2, 1, 0x80, 2, 1, 1][..],
        &[0x30, 7, 2, 2, 0, 1, 2, 1, 1][..],
    ] {
        assert!(!valid_signature_der(der));
    }
}

#[test]
fn structured_errors_keep_positions_and_values() {
    assert!(matches!(
        extent(&[0; 4], 3, 2),
        Err(Error::Extent {
            offset: 3,
            size: 2,
            available: 4
        })
    ));
    assert!(matches!(
        decompress(&stream(&[0], 0)),
        Err(Error::Literal {
            offset: 20,
            length: 0,
            ..
        })
    ));
    let mut bad = stream(&[1, b'A'], 1);
    put(&mut bad, 16, &[9]);
    assert!(matches!(
        decompress(&bad),
        Err(Error::HeaderValue {
            offset: 16,
            value: 9,
            expected: 4,
            ..
        })
    ));
    let mut data = overlay_fixture();
    put(&mut data, 0, &[0x40001041]);
    assert!(matches!(
        parse_overlays(&data),
        Err(Error::DescriptorPointer {
            address: 0x1041,
            read_size: 4,
            ..
        })
    ));
}

#[test]
fn overlay_descriptors_address_bytes_not_hardware_flash_blocks() {
    let mut data = overlay_fixture();
    data.resize(0x20008, 0);
    put(&mut data, 0x64 + 20, &[0x20004]);
    put(&mut data, 0x100 + 4, &[0x40004]);
    put(&mut data, 0x120 + 4, &[0x40004]);
    put(&mut data, 0x138 + 4, &[0x40004]);
    data[0x20004..].copy_from_slice(b"code");
    let rows = parse_overlays(&data).unwrap();
    assert_eq!(rows[0].dat_offset, 0x20004);
    assert_eq!(rows[0].address, 0x40004);
    assert_eq!(
        extent(&data, rows[0].dat_offset, rows[0].size).unwrap(),
        b"code"
    );
    assert!(parse_overlays(&data[..0x20007]).is_err());
}

fn update_sums_fixture() -> Vec<u8> {
    let mut data = vec![0; 0x274 + 0x80];
    put(&mut data, 0, &[6]);
    put(&mut data, 0x214 + 4 * 3, &[0x60, 0x10]); // trailer
    put(&mut data, 0x214 + 4 * 13, &[0x40, 0x40, 0x20]); // image end, table start and size
    put(&mut data, 0x214 + 4 * 18, &[0x70, 0x08]); // segment a
    put(&mut data, 0x214 + 4 * 21, &[0x78, 0x08]); // segment b
    data
}

#[test]
fn update_sums_complement_decoded_and_raw_byte_sums() {
    let mut data = update_sums_fixture();
    let sums = update_sums(&data).unwrap();
    let computed: Vec<_> = sums.iter().map(|s| (s.name, s.computed)).collect();
    assert_eq!(
        computed,
        [
            ("image", !(0xff * 0x40)),
            ("table", !(0xff * 0x20)),
            ("trailer", !(0xff * 0x10)),
            ("segment-a", u32::MAX),
            ("segment-b", u32::MAX),
        ]
    );
    assert!(sums.iter().all(|s| !s.matches()));
    reseal_update_sums(&mut data).unwrap();
    assert!(update_sums(&data).unwrap().iter().all(UpdateSum::matches));
    let sealed = data.clone();
    reseal_update_sums(&mut data).unwrap();
    assert_eq!(data, sealed);
}

#[test]
fn update_sum_regions_are_independent() {
    let mut base = update_sums_fixture();
    reseal_update_sums(&mut base).unwrap();
    for (offset, name) in [
        (0x00, "image"),
        (0x45, "table"),
        (0x6f, "trailer"),
        (0x70, "segment-a"),
        (0x7f, "segment-b"),
    ] {
        let mut data = base.clone();
        data[0x274 + offset] = 0x10;
        let moved: Vec<_> = update_sums(&data)
            .unwrap()
            .into_iter()
            .filter(|s| !s.matches())
            .map(|s| s.name)
            .collect();
        assert_eq!(moved, [name]);
    }
}

#[test]
fn update_sums_reject_other_types_and_truncated_regions() {
    let mut data = update_sums_fixture();
    put(&mut data, 0, &[4]);
    assert!(matches!(update_sums(&data), Err(Error::HeaderValue { .. })));
    let mut data = update_sums_fixture();
    data.truncate(0x274 + 0x7f);
    assert!(matches!(update_sums(&data), Err(Error::Extent { .. })));
}
#[test]
fn type_six_payload_follows_the_setup_envelope_when_present() {
    let mut data = vec![0; 0x300];
    put(&mut data, 0, &[6]);
    assert_eq!(outer_header(&data).unwrap().payload_offset, 0x27c);
    put(&mut data, 0x274, &[0, u32::MAX, 0x5555_5555, 0xaaaa_aaaa]);
    assert_eq!(outer_header(&data).unwrap().payload_offset, 0x274);
}

/// Token start offsets of a method-4 stream, counted from its header.
fn token_starts(stream: &[u8]) -> Vec<usize> {
    let packed = u32::from_le_bytes(stream[4..8].try_into().unwrap()) as usize;
    let mut starts = Vec::new();
    let mut cursor = 20;
    while cursor < packed {
        starts.push(cursor);
        cursor += if stream[cursor] < 128 {
            1 + stream[cursor] as usize
        } else {
            2
        };
    }
    assert_eq!(cursor, packed);
    starts
}
fn page_aligned(stream: &[u8]) -> bool {
    let starts = token_starts(stream);
    let packed = u32::from_le_bytes(stream[4..8].try_into().unwrap()) as usize;
    (0x4000..packed)
        .step_by(0x4000)
        .all(|boundary| starts.binary_search(&boundary).is_ok())
}
/// Four pages of five-byte literal runs, each repeated by a fifteen-byte match. The
/// eight-byte groups after the header put the first page boundary inside a literal run.
fn unaligned_original() -> (Vec<u8>, Vec<u8>) {
    let mut body = Vec::new();
    for group in 0..6200u32 {
        body.push(5);
        body.extend((0..5).map(|n| (group * 7 + n) as u8));
        body.extend([0x80, 0x5f]);
    }
    let original = stream(&body, 6200 * 20);
    let decoded = decompress(&original).unwrap().0;
    (original, decoded)
}

#[test]
fn recompress_keeps_every_token_inside_its_page() {
    let (original, decoded) = unaligned_original();
    assert!(!page_aligned(&original));
    let mut replacement = decoded;
    let mut state = 1u32;
    for round in 0..64 {
        for _ in 0..round * 8 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let index = (state >> 8) as usize % replacement.len();
            replacement[index] ^= 0x5a;
        }
        let packed = recompress(&original, &replacement).unwrap();
        assert_eq!(decompress(&packed).unwrap().0, replacement, "round {round}");
        assert!(page_aligned(&packed), "round {round}");
        // Every token already keeps to its page, so a second pass changes nothing.
        assert_eq!(recompress(&packed, &replacement).unwrap(), packed);
    }
}

#[test]
fn literal_runs_fill_any_page_remainder_exactly() {
    for room in 2..=0x4000 {
        let runs = crate::recompress::literal_runs(room);
        assert!(runs.iter().all(|count| (1..=127).contains(count)), "{room}");
        assert_eq!(runs.iter().map(|count| count + 1).sum::<usize>(), room);
    }
}
