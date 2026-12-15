//! Opt-in batch tests with externally encoded input files.
use super::*;

#[test]
#[ignore = "set RENDER_FIXTURES to the four 192x128 images described in README.md"]
fn batch_publishes_independent_outputs_losslessly() {
    let mut s = setup("independent");
    s.file.jobs.truncate(1);
    let root = PathBuf::from(std::env::var_os("RENDER_FIXTURES").unwrap());
    for (name, format) in [
        ("tiff8.tif", Format::Tiff8),
        ("tiff16.tif", Format::Tiff16),
        ("jpeg.jpg", Format::Jpeg),
        ("heif.hif", Format::Heif),
    ] {
        s.options.out = s.dir.join(name);
        s.file.base.output_format = Some(format);
        let mut camera = FakeCamera::new(512);
        let bytes = std::fs::read(root.join(name)).unwrap();
        camera.rendered_bytes = Some(bytes.clone());
        let (result, camera) = run(&s, camera);
        result.unwrap();
        let entry = manifest(&s).pop().unwrap();
        let output = entry.output.unwrap();
        assert_eq!(output.format, format);
        assert_eq!((output.width, output.height), (192, 128), "{name}");
        assert_eq!(output.inspect_error, None);
        assert_eq!(output.file, format!("provia.{}", format.extension()));
        assert_eq!(output.sha256, hex(&Sha256::digest(&bytes)));
        assert_eq!(
            std::fs::read(s.options.out.join(&output.file)).unwrap(),
            bytes
        );
        assert!(camera.objects.is_empty());
    }
    std::fs::remove_dir_all(&s.dir).unwrap();
}
