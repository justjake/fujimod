use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator_devices::{Cx, Device, test_host::recording::RecordingHost};
use fujimod_emulator_xp5_board::{
    board::audio::{AudioSerial, Signal},
    boot::{RunMemory, RunRam, device_windows},
};

#[test]
fn xt50_movie_audio_format_access_uses_the_serial_model() {
    let resolved = ResolvedConfiguration::bundled("xt50-132").unwrap();
    let memory = RunMemory::new([RunRam {
        base: 0,
        size: 0x6800_0000,
        dram: true,
    }])
    .unwrap();
    let windows = device_windows(&resolved, &memory).unwrap();
    for base in [0xff91_c000, 0xff99_1000] {
        let window = windows.iter().find(|window| window.base == base).unwrap();
        assert_eq!(window.kind, "audio-serial");
        let signal: Signal = toml::Value::Table(window.options.clone())
            .try_into()
            .unwrap();
        let mut serial = AudioSerial::new(base, signal).unwrap();
        let mut host = RecordingHost::default();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        // Entering the Movie selection reads the format before configuring it.
        assert_eq!(serial.read(&mut cx, base + 0x0c, 4), 0);
        assert_eq!(cx.refusal(), None);
        serial.write(&mut cx, base + 0x0c, 4, 0x40f);
        assert_eq!(serial.read(&mut cx, base + 0x0c, 4), 0x40f);
        assert_eq!(cx.refusal(), None);
    }
}
