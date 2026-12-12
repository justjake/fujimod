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
        dev.download_to(&mut out).await.unwrap();
        assert_eq!(out.declared, out.data.len());
        assert!(crate::jpeg::inspect(&out.data).is_ok());
        assert_eq!(dev.state(), State::Downloaded(16));
        assert!(dev.start(&look()).await.is_err());
        dev.acknowledge_saved().await.unwrap();
        assert!(dev.acknowledge_saved().await.is_err());
        dev.start(&Settings::default()).await.unwrap();
        assert_eq!(dev.wait(Duration::ZERO).await.unwrap(), Some(17));
        let second = dev.download().await.unwrap();
        assert_ne!(out.data, second);
        let camera = s.close().await.unwrap().into_inner();
        assert_eq!(camera.profile.get(Field::FilmSimulation), Some(1));
        assert_eq!((camera.uploads, camera.conversions), (1, 2));
        assert_eq!(camera.objects.len(), 2);
        assert_eq!(camera.objects[&2], [42]);
        assert_eq!(camera.objects[&17], second);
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
        assert!(dev.download().await.unwrap().starts_with(&[255, 216]));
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
