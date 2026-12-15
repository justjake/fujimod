use super::*;
use crate::{
    fake_camera::FakeCamera,
    profile::{Field, Film},
};
use futures_lite::{future::block_on, io::Cursor};
use ptp::UsbTransport;

#[derive(Default)]
struct Output {
    declared: usize,
    data: Vec<u8>,
    reject: bool,
}
impl ChunkSink for Output {
    fn begin(&mut self, header: ptp::Container<usize>) -> ptp::Result<()> {
        if self.reject {
            return Err(ptp::Error::Protocol("out of space".into()));
        }
        self.declared = header.payload;
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> ptp::Result<()> {
        self.data.extend_from_slice(bytes);
        Ok(())
    }
}
fn look() -> Settings {
    Settings {
        film: Some(Film::ClassicChrome),
        ..Default::default()
    }
}

#[test]
fn one_streamed_upload_yields_multiple_looks_and_only_explicit_cleanup() {
    block_on(async {
        let mut camera = FakeCamera::new(512);
        camera.objects.insert(2, vec![42]);
        let mut s = Session::open(UsbTransport::new(camera)).await.unwrap();
        let size = 1024 * 1024 + 512 - 12;
        let mut input = Cursor::new(vec![7u8; size + 1]);
        let mut dev = Development::upload_from(&mut s, size as u32, &mut input)
            .await
            .unwrap();
        assert_eq!(input.position(), size as u64);
        assert_eq!(dev.camera().model, "X-T5");
        assert_eq!(dev.as_shot().get(Field::FilmSimulation), Some(1));
        assert!(dev.download().await.is_err());
        dev.start(&look()).await.unwrap();
        assert_eq!(dev.wait(Duration::ZERO).await.unwrap(), Some(16));
        assert!(dev.acknowledge_saved().await.is_err());
        let mut out = Output::default();
        assert_eq!(dev.download_to(&mut out).await.unwrap(), Format::Jpeg);
        assert_eq!(out.declared, out.data.len());
        assert!(crate::jpeg::inspect(&out.data).is_ok());
        assert_eq!(dev.state(), State::Downloaded(16));
        assert!(dev.start(&look()).await.is_err());
        dev.acknowledge_saved().await.unwrap();
        assert!(dev.acknowledge_saved().await.is_err());
        dev.start(&Settings::default()).await.unwrap();
        assert_eq!(dev.wait(Duration::ZERO).await.unwrap(), Some(17));
        let second = dev.download().await.unwrap();
        assert_ne!(out.data, second.bytes);
        assert_eq!(second.format, Format::Jpeg);
        let camera = s.close().await.unwrap().into_inner();
        assert_eq!(camera.profile.get(Field::FilmSimulation), Some(1));
        assert_eq!((camera.uploads, camera.conversions), (1, 2));
        assert_eq!(camera.objects.len(), 2);
        assert_eq!(camera.objects[&2], [42]);
        assert_eq!(camera.objects[&17], second.bytes);
    });
}

#[test]
fn invalid_mode_and_size_do_not_upload() {
    block_on(async {
        for (mode, data) in [(5, &[1u8][..]), (6, &[][..])] {
            let mut camera = FakeCamera::new(512);
            camera.usb_mode = mode;
            let mut s = Session::open(UsbTransport::new(camera)).await.unwrap();
            assert!(Development::upload(&mut s, data).await.is_err());
            assert_eq!(s.close().await.unwrap().into_inner().uploads, 0);
        }
    });
}

#[test]
fn rejects_missing_clamped_and_refused_profile_words() {
    block_on(async {
        for case in 0..3 {
            let mut camera = FakeCamera::new(512);
            match case {
                0 => camera.count = 7,
                1 => camera.clamp = Some(Field::FilmSimulation),
                _ => camera.refuse_profile = true,
            }
            let mut s = Session::open(UsbTransport::new(camera)).await.unwrap();
            let mut dev = Development::upload(&mut s, &[5; 128]).await.unwrap();
            assert!(dev.start(&look()).await.is_err());
            assert_eq!(dev.state(), State::Ready);
            assert_eq!(s.close().await.unwrap().into_inner().conversions, 0);
        }
        let mut bad = vec![0; 0x201 + 10];
        bad[0] = 100;
        assert!(Profile(bad).validate_layout().is_err());
    });
}

#[test]
fn timeout_never_attributes_a_late_output_to_another_job() {
    block_on(async {
        let mut camera = FakeCamera::new(512);
        camera.late_conversion = Some(1);
        let mut s = Session::open(UsbTransport::new(camera)).await.unwrap();
        let mut dev = Development::upload(&mut s, &[5; 128]).await.unwrap();
        dev.start(&look()).await.unwrap();
        for _ in 0..4 {
            assert_eq!(dev.wait(Duration::ZERO).await.unwrap(), None);
        }
        assert_eq!(dev.state(), State::Rendering);
        assert!(dev.start(&Settings::default()).await.is_err());
        assert_eq!(dev.wait(Duration::ZERO).await.unwrap(), Some(16));
        assert!(dev.download().await.unwrap().bytes.starts_with(&[255, 216]));
        dev.acknowledge_saved().await.unwrap();
        let camera = s.close().await.unwrap().into_inner();
        assert_eq!(camera.conversions, 1);
        assert!(camera.objects.is_empty());
    });
}

#[test]
fn rejected_sink_leaves_camera_output_intact() {
    block_on(async {
        let mut s = Session::open(UsbTransport::new(FakeCamera::new(64)))
            .await
            .unwrap();
        let mut dev = Development::upload(&mut s, &[5; 128]).await.unwrap();
        dev.start(&look()).await.unwrap();
        dev.wait(Duration::ZERO).await.unwrap();
        let mut out = Output {
            reject: true,
            ..Default::default()
        };
        assert!(dev.download_to(&mut out).await.is_err());
        assert_eq!(dev.state(), State::Uncertain);
        assert!(dev.acknowledge_saved().await.is_err());
        assert!(s.into_inner().into_inner().objects.contains_key(&16));
    });
}

#[test]
fn unexpected_handle_sets_never_select_an_output() {
    block_on(async {
        for handles in [vec![1, 2, 3], vec![2], vec![1, 0], vec![1, u32::MAX]] {
            let mut camera = FakeCamera::new(64);
            for h in handles {
                camera.objects.insert(h, vec![1]);
            }
            let mut s = Session::open(UsbTransport::new(camera)).await.unwrap();
            assert!(
                run::result_handle(&mut s, &BTreeSet::from([1]))
                    .await
                    .is_err()
            );
        }
    });
}

#[test]
fn a_resolved_xt5_slot_develops_and_an_ambiguous_one_stops_before_upload() {
    use fujimod_fuji_ptp::backup::{SettingsFile, xt5::Inspector};
    let mut bytes = vec![0; 0x977c];
    bytes[..24].copy_from_slice(b"FUJIFILMX-BACKUP0100X-T5");
    bytes[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
    bytes[0xa0..0xa4].copy_from_slice(&(0x977cu32 - 0xa8).to_le_bytes());
    let c1 = &mut bytes[0x7c00..];
    for (at, value) in [
        (0x06, 9),
        (0x08, 9),
        (0x22, 4),
        (0x25, 6),
        (0x28, 1),
        (0x4c, 15),
        (0x5c, 1),
        (0x5e, 4),
        (0x5f, 7),
        (0x61, 4),
        (0x63, 7),
        (0x65, 4),
        (0x69, 2),
    ] {
        c1[at] = value;
    }
    let file = SettingsFile::parse(bytes).unwrap();
    let inspector = Inspector::new(&file).unwrap();
    let settings = crate::recipe::from_native_look(&inspector.inspect_look(1).unwrap()).unwrap();
    assert_eq!(settings.film, Some(Film::ClassicChrome));
    assert_eq!(settings.highlight, Some(1.5));
    assert!(crate::recipe::from_native_look(&inspector.inspect_look(7).unwrap()).is_err());
    block_on(async {
        let mut s = Session::open(UsbTransport::new(FakeCamera::new(512)))
            .await
            .unwrap();
        let mut dev = Development::upload(&mut s, &[5; 128]).await.unwrap();
        let invalid = Settings {
            exposure_bias_mev: Some(i32::MIN),
            ..Default::default()
        };
        assert!(dev.start(&invalid).await.is_err());
        dev.start(&settings).await.unwrap();
        dev.wait(Duration::ZERO).await.unwrap();
        let jpeg = dev.download().await.unwrap();
        let summary = crate::jpeg::inspect(&jpeg.bytes).unwrap();
        assert_eq!(summary.maker_note["0x1401"], 11);
        let camera = s.close().await.unwrap().into_inner();
        assert_eq!(camera.conversions, 1);
        assert_eq!(camera.profile.get(Field::Highlight), Some(15));
    });
}

#[test]
fn short_profile_preview_and_full_render_share_upload_and_require_cleanup() {
    block_on(async {
        let mut camera = FakeCamera::new(512);
        camera.xt30 = true;
        camera.model = "X-T30".into();
        camera.firmware = "2.01".into();
        let mut s = Session::open(UsbTransport::new(camera)).await.unwrap();
        let mut dev = Development::upload(&mut s, &[5; 128]).await.unwrap();
        assert_eq!(dev.as_shot().iop_code().as_deref(), Some("FF159502"));
        let unsupported = Settings {
            clarity: Some(2),
            ..look()
        };
        assert!(dev.preview(&unsupported).await.is_err());
        dev.preview(&look()).await.unwrap();
        assert!(dev.start(&look()).await.is_err());
        dev.wait(Duration::ZERO).await.unwrap().unwrap();
        let draft = dev.download().await.unwrap();
        assert_eq!(crate::jpeg::inspect(&draft.bytes).unwrap().width, 3120);
        assert!(dev.start(&look()).await.is_err());
        dev.acknowledge_saved().await.unwrap();
        dev.start(&look()).await.unwrap();
        dev.wait(Duration::ZERO).await.unwrap().unwrap();
        let jpeg = dev.download().await.unwrap();
        assert_eq!(crate::jpeg::inspect(&jpeg.bytes).unwrap().width, 6240);
        dev.acknowledge_saved().await.unwrap();
        let camera = s.close().await.unwrap().into_inner();
        assert_eq!((camera.uploads, camera.conversions), (1, 2));
        assert_eq!(camera.sent_profiles.len(), 2);
        assert_eq!(
            camera.sent_profiles[0].0[605..],
            [0u32, 1, 0, 0, 2, 1].map(u32::to_le_bytes).as_flattened()[..]
        );
        assert_eq!(camera.sent_profiles[1].0[605..], [0; 24]);
    });
}

#[test]
fn changed_iop_stops_before_render_even_with_matching_words() {
    block_on(async {
        let mut camera = FakeCamera::new(512);
        camera.change_dialect = true;
        let mut s = Session::open(UsbTransport::new(camera)).await.unwrap();
        let mut dev = Development::upload(&mut s, &[5; 128]).await.unwrap();
        assert!(dev.start(&look()).await.unwrap_err().contains("IOP"));
        assert_eq!(s.close().await.unwrap().into_inner().conversions, 0);
    });
}

#[test]
fn requests_final_formats_and_reports_camera_substitutions() {
    block_on(async {
        for (format, code, header) in [
            (
                Format::Tiff8,
                9,
                b"II\x2a\0\x08\0\0\0\x01\0\x02\x01\x03\0\x01\0\0\0\x08\0\0\0\0\0\0\0".as_slice(),
            ),
            (
                Format::Tiff16,
                11,
                b"MM\0\x2a\0\0\0\x08\0\x01\x01\x02\0\x03\0\0\0\x01\0\x10\0\0\0\0\0\0",
            ),
            (Format::Heif, 18, b"\0\0\0\x14ftypmif1\0\0\0\0heix"),
        ] {
            for substitute in [false, true] {
                let mut camera = FakeCamera::new(4);
                if !substitute {
                    camera.rendered_bytes = Some(header.to_vec());
                }
                let mut session = Session::open(UsbTransport::new(camera)).await.unwrap();
                let mut dev = Development::upload(&mut session, &[7; 128]).await.unwrap();
                let settings = Settings {
                    output_format: Some(format),
                    ..look()
                };
                assert!(dev.preview(&settings).await.is_err());
                let expected = if substitute { Format::Jpeg } else { format };
                dev.start(&settings).await.unwrap();
                dev.wait(Duration::ZERO).await.unwrap().unwrap();
                let image = dev.download().await.unwrap();
                assert_eq!(image.format, expected);
                if !substitute {
                    assert_eq!(image.bytes, header);
                }
                dev.acknowledge_saved().await.unwrap();
                dev.start(&settings).await.unwrap();
                dev.wait(Duration::ZERO).await.unwrap().unwrap();
                let mut sink = Output::default();
                assert_eq!(dev.download_to(&mut sink).await.unwrap(), expected);
                assert_eq!(image.bytes, sink.data);
                let camera = session.close().await.unwrap().into_inner();
                assert_eq!(camera.objects.len(), 1);
                assert_eq!(camera.sent_profiles.len(), 2);
                assert_eq!(camera.profile.get(Field::FileType), Some(code));
            }
        }
    });
}

#[test]
fn unidentified_result_never_authorizes_delete() {
    block_on(async {
        for streamed in [false, true] {
            let mut camera = FakeCamera::new(4);
            camera.rendered_bytes = Some(vec![0xff, 0xd8]);
            let mut session = Session::open(UsbTransport::new(camera)).await.unwrap();
            let mut dev = Development::upload(&mut session, &[7; 128]).await.unwrap();
            dev.start(&look()).await.unwrap();
            dev.wait(Duration::ZERO).await.unwrap().unwrap();
            if streamed {
                assert!(dev.download_to(&mut Output::default()).await.is_err());
            } else {
                assert!(dev.download().await.is_err());
            }
            assert!(dev.acknowledge_saved().await.is_err());
            assert_eq!(
                session.close().await.unwrap().into_inner().objects[&16],
                [0xff, 0xd8]
            );
        }
    });
}
