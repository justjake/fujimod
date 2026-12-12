use fujimod_raw_conversion::profile::{Field, Profile, ProfilePass};

fn camera(code: &str, count: u16) -> Profile {
    let mut bytes = vec![0; 509 + usize::from(count) * 4];
    bytes[..2].copy_from_slice(&count.to_le_bytes());
    bytes[2] = 8;
    for (i, byte) in code.bytes().enumerate() {
        bytes[3 + 2 * i] = byte;
    }
    bytes[509] = 0xac;
    bytes[513] = 2;
    Profile(bytes)
}

#[test]
fn measured_shapes_keep_opaque_cells_and_bound_fields_by_actual_length() {
    for (code, count, tail) in [
        ("FF129506", 23, &[0u32, 0, 1, 0, 0, 2, 1][..]),
        ("FF129504", 23, &[0; 7]),
        ("FF159502", 24, &[0, 1, 0, 0, 2, 1]),
        ("FF159503", 28, &[0, 0]),
        ("FF189504", 29, &[1]),
    ] {
        let read = camera(code, count);
        let (patched, missing) = read.patch(&[(Field::FilmSimulation, 11), (Field::Clarity, 30)]);
        assert_eq!(missing.is_empty(), count >= 28);
        assert_eq!(patched.0[541], 11);
        let write = patched.for_write(ProfilePass::Initial).unwrap();
        assert_eq!(write.0.len(), 629);
        assert_eq!(write.0[..3], [29, 0, 9]);
        assert_eq!(write.0[3..read.0.len()], patched.0[3..]);
        assert_eq!(
            write.0[read.0.len()..],
            tail.iter()
                .flat_map(|x| x.to_le_bytes())
                .collect::<Vec<_>>()
        );
        let mut echo = write.clone();
        echo.0.truncate(read.0.len());
        read.validate_readback(&write, &echo).unwrap();
        assert_eq!(echo.get(Field::Clarity), patched.get(Field::Clarity));
        read.validate_readback(&write, &write).unwrap();
        read.validate_readback(&write, &patched).unwrap();
        echo.0.pop();
        assert!(read.validate_readback(&write, &echo).is_err());
    }
}

#[test]
fn never_guess_an_extension_for_an_unrecognized_layout() {
    for camera in [
        camera("FF149502", 28),
        camera("FF179502", 29),
        camera("FF999999", 29),
    ] {
        assert_eq!(camera.for_write(ProfilePass::Initial).unwrap(), camera);
    }
    let mut incomplete = camera("FF159502", 24);
    incomplete.0.pop();
    assert!(incomplete.for_write(ProfilePass::Initial).is_err());
    let mut longer = camera("FF189504", 29);
    longer.0.extend([0xcf; 12]);
    assert_eq!(longer.for_write(ProfilePass::Edit).unwrap(), longer);
    let edit = camera("FF189504", 29).for_write(ProfilePass::Edit).unwrap();
    assert_eq!(edit.0[625..], [0; 4]);
}

#[test]
#[ignore = "set LIBFUJI_D185 to the pinned public fp/d185 directory"]
fn reproduce_public_host_writes() {
    let root = std::path::PathBuf::from(std::env::var_os("LIBFUJI_D185").unwrap());
    let profile = |name: &str| Profile(std::fs::read(root.join(format!("{name}.bin"))).unwrap());
    for (input, output, words) in [
        (
            "xh1_d185_initial",
            "xh1_d185_2",
            &[(Field::FilmSimulation, 2)][..],
        ),
        ("xpro3_d185_from_cam", "xpro3_d185_to_cam", &[]),
        (
            "xt5_d185_initial",
            "xt5_d185_2",
            &[(Field::ImageQuality, 3)],
        ),
    ] {
        let (patched, missing) = profile(input).patch(words);
        assert!(missing.is_empty());
        assert_eq!(
            patched.for_write(ProfilePass::Initial).unwrap(),
            profile(output),
            "{input}"
        );
    }
}
