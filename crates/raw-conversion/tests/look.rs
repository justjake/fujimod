use fujimod_fuji_ptp::recipe::{Setting, Value};
use fujimod_photo_metadata::{Field, Metadata};
use fujimod_raw_conversion::{
    look::{Import, Source, Unresolved},
    recipe::{ExtractionOptions, WbShiftScale},
};
fn metadata(pair: [i32; 2]) -> Metadata {
    Metadata {
        little_endian: true,
        image: Default::default(),
        exif: Default::default(),
        gps: Default::default(),
        recipe: [
            (
                0x1002,
                Field {
                    tag: 0x1002,
                    kind: 3,
                    count: 1,
                    bytes: 0x100u16.to_le_bytes().to_vec(),
                },
            ),
            (
                0x100a,
                Field {
                    tag: 0x100a,
                    kind: 9,
                    count: 2,
                    bytes: pair.into_iter().flat_map(i32::to_le_bytes).collect(),
                },
            ),
        ]
        .into(),
    }
}
// Independently constructed metadata-only JPEG, with two MakerNote fields.
fn photo(pair: [i32; 2]) -> Vec<u8> {
    fn entry(out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32) {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    let mut maker = b"FUJIFILM".to_vec();
    maker.extend(12u32.to_le_bytes());
    maker.extend(2u16.to_le_bytes());
    entry(&mut maker, 0x1002, 3, 1, 0x100);
    entry(&mut maker, 0x100a, 9, 2, 42);
    maker.extend(0u32.to_le_bytes());
    maker.extend(pair.into_iter().flat_map(i32::to_le_bytes));
    let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
    tiff.extend(1u16.to_le_bytes());
    entry(&mut tiff, 0x8769, 4, 1, 26);
    tiff.extend(0u32.to_le_bytes());
    tiff.extend(1u16.to_le_bytes());
    entry(&mut tiff, 0x927c, 7, maker.len() as u32, 44);
    tiff.extend(0u32.to_le_bytes());
    tiff.extend(maker);
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend(((tiff.len() + 8) as u16).to_be_bytes());
    jpeg.extend(b"Exif\0\0");
    jpeg.extend(tiff);
    jpeg.extend([0xff, 0xd9]);
    jpeg
}
#[test]
fn default_photo_and_metadata_import_do_not_choose_a_scale() {
    let m = metadata([60, -40]);
    let default = Import::from_metadata(&m);
    assert_eq!(
        default,
        Import::from_metadata_with_options(&m, ExtractionOptions::default())
    );
    assert_eq!(default, Source::Photo.read(&photo([60, -40])).unwrap());
    assert_eq!(default.unresolved(), [Unresolved::MakerNote(0x100a)]);
    assert!(
        !default
            .known()
            .settings
            .contains_key(&Setting::WhiteBalanceRed)
    );
    assert!(default.into_recipe().is_err());
}
#[test]
fn explicit_scale_reaches_recipe_and_invalid_values_stay_unresolved() {
    for (pair, policy, expected) in [
        ([60, -40], WbShiftScale::Times20, Some([3, -2])),
        ([-2, 5], WbShiftScale::Direct, Some([-2, 5])),
        ([0, 0], WbShiftScale::Unknown, None),
        ([21, 0], WbShiftScale::Times20, None),
        ([9, 180], WbShiftScale::Heuristic, None),
    ] {
        let options = ExtractionOptions {
            wb_shift_scale: policy,
        };
        let read = Source::PhotoWithOptions(options)
            .read(&photo(pair))
            .unwrap();
        assert_eq!(
            read,
            Import::from_metadata_with_options(&metadata(pair), options)
        );
        if let Some([red, blue]) = expected {
            let recipe = read.into_recipe().unwrap();
            assert_eq!(
                recipe.settings[&Setting::WhiteBalanceRed],
                Value::Integer(red)
            );
            assert_eq!(
                recipe.settings[&Setting::WhiteBalanceBlue],
                Value::Integer(blue)
            );
        } else {
            assert_eq!(read.unresolved(), [Unresolved::MakerNote(0x100a)]);
            assert!(read.into_recipe().is_err());
        }
    }
}
