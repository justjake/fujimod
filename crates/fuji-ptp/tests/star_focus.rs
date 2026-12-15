use fujimod_fuji_ptp::star_focus::*;
fn star(width: usize, height: usize, stride: usize, cx: f64, cy: f64, sigma: f64) -> Vec<f32> {
    let mut values = vec![f32::NAN; stride * height];
    for y in 0..height {
        for x in 0..width {
            let radius = (x as f64 - cx).powi(2) + (y as f64 - cy).powi(2);
            values[y * stride + x] = (0.05 + 0.7 * (-radius / (2.0 * sigma * sigma)).exp()) as f32;
        }
    }
    values
}
fn evaluate(values: &[f32], size: usize) -> Result<Measurement, Diagnostic> {
    measure(
        Plane {
            samples: values,
            width: size,
            height: size,
            stride: size,
        },
        Roi {
            x: 0,
            y: 0,
            width: size,
            height: size,
        },
        Options::default(),
    )
}
#[test]
fn gaussian_sizes_centroid_and_best_observed_focus() {
    let mut sweep = Sweep::new(0.8).unwrap();
    for (position, sigma) in [(100, 4.0), (120, 2.0), (140, 3.0)] {
        let values = star(49, 49, 49, 24.2, 23.8, sigma);
        let m = evaluate(&values, 49).unwrap();
        assert!(
            (m.half_flux_diameter - 2.35482 * sigma).abs() < 0.6,
            "{m:?}"
        );
        assert!((m.centroid.0 - 24.2).abs() < 0.1);
        assert!((m.centroid.1 - 23.8).abs() < 0.1);
        assert!((m.background - 0.05).abs() < 0.001);
        sweep.observe(position, Ok(m));
    }
    assert_eq!(sweep.best.as_ref().unwrap().position, 120);
    assert!(!sweep.observe(160, Err(Diagnostic::NoStar)));
    assert_eq!(sweep.best.unwrap().position, 120);
    assert_eq!((sweep.accepted, sweep.rejected), (3, 1));
    assert_eq!(sweep.last_diagnostic, Some(Diagnostic::NoStar));
}
#[test]
fn roi_stride_padding_and_luminance_scale() {
    let values = star(60, 50, 67, 30.3, 25.2, 2.2);
    let roi = Roi {
        x: 10,
        y: 5,
        width: 40,
        height: 40,
    };
    let a = measure(
        Plane {
            samples: &values,
            width: 60,
            height: 50,
            stride: 67,
        },
        roi,
        Options::default(),
    )
    .unwrap();
    let scaled: Vec<_> = values.iter().map(|v| v * 100.0).collect();
    let b = measure(
        Plane {
            samples: &scaled,
            width: 60,
            height: 50,
            stride: 67,
        },
        roi,
        Options {
            saturation: 100.0,
            min_peak_above_background: 1e-4,
            ..Options::default()
        },
    )
    .unwrap();
    assert!((a.half_flux_diameter - b.half_flux_diameter).abs() < 1e-5);
    assert!((a.centroid.0 - 30.3).abs() < 0.1);
}
#[test]
fn explicit_no_star_saturation_clipping_hot_pixel_and_multiple_sources() {
    assert_eq!(evaluate(&vec![0.2; 31 * 31], 31), Err(Diagnostic::NoStar));
    let mut values = star(31, 31, 31, 15.0, 15.0, 2.0);
    values[15 * 31 + 15] = 1.0;
    assert_eq!(evaluate(&values, 31), Err(Diagnostic::Saturated));
    assert_eq!(
        evaluate(&star(31, 31, 31, 1.0, 15.0, 2.0), 31),
        Err(Diagnostic::Clipped)
    );
    let mut hot = vec![0.05; 31 * 31];
    hot[15 * 31 + 15] = 0.7;
    assert_eq!(evaluate(&hot, 31), Err(Diagnostic::TooSmall));
    let a = star(49, 49, 49, 12.0, 24.0, 1.5);
    let b = star(49, 49, 49, 36.0, 24.0, 1.5);
    let pair: Vec<_> = a.iter().zip(b).map(|(x, y)| x + y - 0.05).collect();
    assert_eq!(evaluate(&pair, 49), Err(Diagnostic::MultipleSources));
}
#[test]
fn malformed_planes_and_options_never_panic() {
    let values = star(31, 31, 31, 15.0, 15.0, 2.0);
    let roi = Roi {
        x: 0,
        y: 0,
        width: 31,
        height: 31,
    };
    for plane in [
        Plane {
            samples: &values,
            width: 31,
            height: 31,
            stride: 30,
        },
        Plane {
            samples: &values[..10],
            width: 31,
            height: 31,
            stride: 31,
        },
        Plane {
            samples: &values,
            width: usize::MAX,
            height: 2,
            stride: usize::MAX,
        },
    ] {
        assert_eq!(
            measure(plane, roi, Options::default()),
            Err(Diagnostic::InvalidPlane)
        );
    }
    let plane = Plane {
        samples: &values,
        width: 31,
        height: 31,
        stride: 31,
    };
    assert_eq!(
        measure(
            plane,
            Roi {
                x: usize::MAX,
                ..roi
            },
            Options::default()
        ),
        Err(Diagnostic::InvalidRoi)
    );
    assert_eq!(
        measure(
            plane,
            roi,
            Options {
                detection_sigma: f64::NAN,
                ..Options::default()
            }
        ),
        Err(Diagnostic::InvalidOptions)
    );
    for v in [f32::NAN, f32::INFINITY, -1.0] {
        let mut b = values.clone();
        b[0] = v;
        assert_eq!(evaluate(&b, 31), Err(Diagnostic::NonFiniteOrNegative));
    }
    assert!(Sweep::<u32>::new(f64::NAN).is_err());
}
#[test]
fn background_noise_and_rejected_sweep_remain_explicit() {
    let mut values = star(49, 49, 49, 24.0, 24.0, 2.5);
    for (i, v) in values.iter_mut().enumerate() {
        *v += ((i * 37 % 101) as f32 / 100.0 - 0.5) * 0.01;
    }
    let m = evaluate(&values, 49).unwrap();
    assert!(m.noise > 0.0);
    assert!(m.confidence > 0.8);
    let mut sweep = Sweep::new(1.0).unwrap();
    assert!(!sweep.observe("position", Ok(m)));
    assert!(sweep.best.is_none());
    assert_eq!(sweep.last_diagnostic, Some(Diagnostic::LowConfidence));
}
