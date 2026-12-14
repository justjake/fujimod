use super::*;

#[test]
fn output_dma_latency_is_independent_of_the_scene_frame_period() {
    for (latency, frame) in [(1024, 400000), (321, 480000)] {
        let mut resolved =
            ResolvedConfiguration::with_overlays("x70-110-rec", &["x70-110-browser-camera".into()])
                .unwrap();
        resolved
            .configuration
            .preset
            .as_mut()
            .unwrap()
            .factory_options
            .image_work_data_ticks = Some(latency);
        run_scene(&mut resolved).frame_period_ticks = frame;
        let run = prepared(resolved).unwrap();
        for bank in ["image_output_0", "image_output_1"] {
            assert_eq!(model(&run, bank)["options"]["clock"]["ticks"], latency);
            // A still's one-shot readout keeps the body's declared latency.
            assert_eq!(
                model(&run, bank)["options"]["still_clock"]["ticks"],
                400_000
            );
        }
        assert_eq!(model(&run, "live_frames")["options"]["period_ticks"], frame);
    }
    let browser = prepare("x70-110-rec", &["x70-110-browser-camera".into()]).unwrap();
    let base = prepare("x70-110-rec", &[]).unwrap();
    for bank in ["image_output_0", "image_output_1"] {
        assert_eq!(model(&browser, bank)["options"]["clock"]["ticks"], 1024);
        assert_eq!(
            model(&browser, bank)["options"]["still_clock"]["ticks"],
            400_000
        );
        assert_eq!(model(&base, bank)["options"]["clock"]["ticks"], 400000);
        assert!(model(&base, bank)["options"]["still_clock"].is_null());
    }
}

#[test]
fn exr2_output_dma_completes_within_one_live_sensor_frame() {
    // The X-E2 and X-E2S live sensor frames start every 220015 ticks. An
    // output bank still busy with one frame skips the next, so a latency of
    // a whole 400000-tick scene frame completed only every other frame.
    for firmware in ["xe2-411", "xe2s-111"] {
        let run = prepare(firmware, &[]).unwrap();
        for bank in ["image_output_0", "image_output_1"] {
            let ticks = model(&run, bank)["options"]["clock"]["ticks"]
                .as_u64()
                .unwrap();
            assert!(ticks < 220015, "{firmware} {bank}: {ticks}");
            // A still's one-shot readout keeps the body's latency; stock waits
            // for that completion before it programs the still pipeline.
            assert_eq!(
                model(&run, bank)["options"]["still_clock"]["ticks"],
                400_000
            );
        }
    }
}

#[test]
fn xt1_pulse_unit_counts_at_the_stock_24_mhz_channel_clock() {
    // Stock sizes its interval timers for a 24 MHz channel clock, as on the
    // X-E2 and X-E2S; the guest timebase is 12 MHz. Timers counting once per
    // tick ran twice as long and a stock still never left its capture state.
    let run = prepare("xt1-552", &[]).unwrap();
    assert_eq!(
        model(&run, "peripheral_8_pulseoutputs")["options"]["counts_per_tick"],
        2
    );
}
