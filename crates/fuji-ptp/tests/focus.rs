use fujimod_fuji_ptp::focus::*;
fn cell(h: i32, v: i32) -> Cell {
    Cell {
        horizontal: h,
        vertical: v,
    }
}
fn transform() -> SensorTransform {
    SensorTransform {
        origin_x: 5824.0,
        origin_y: 4368.0,
        pitch_x: 812.0,
        pitch_y: 812.0,
        vertical_up: true,
    }
}
fn frame() -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width: 11648.0,
        height: 8736.0,
    }
}
fn grid() -> FocusGrid {
    FocusGrid::new(cell(-6, -4), cell(6, 4), transform()).unwrap()
}
#[test]
fn documented_sensor_pitch_and_vertical_inversion() {
    assert_eq!(
        grid().sensor_position(cell(1, 1)).unwrap(),
        (6636.0, 3556.0)
    );
    assert_eq!(grid().cell_at(0.5, 0.5, frame()).unwrap(), cell(0, 0));
    assert_eq!(grid().cell_at(0.0, 0.0, frame()).unwrap(), cell(-6, 4));
    assert_eq!(grid().cell_at(1.0, 1.0, frame()).unwrap(), cell(6, -4));
    for h in -6..=6 {
        for v in -4..=4 {
            let (x, y) = grid().sensor_position(cell(h, v)).unwrap();
            assert_eq!(
                grid().cell_at(x / 11648.0, y / 8736.0, frame()).unwrap(),
                cell(h, v)
            );
        }
    }
}
#[test]
fn rounding_ties_and_cropped_bounds() {
    let t = SensorTransform {
        origin_x: 0.0,
        origin_y: 0.0,
        pitch_x: 2.0,
        pitch_y: 2.0,
        vertical_up: false,
    };
    let g = FocusGrid::new(cell(-2, -2), cell(2, 2), t).unwrap();
    let f = Rect {
        x: -2.0,
        y: -2.0,
        width: 4.0,
        height: 4.0,
    };
    assert_eq!(g.cell_at(0.75, 0.25, f).unwrap(), cell(1, -1));
    assert_eq!(g.cell_at(0.749, 0.251, f).unwrap(), cell(0, 0));
    let crop = FocusGrid::new(cell(-6, -2), cell(6, 2), transform()).unwrap();
    assert_eq!(crop.cell_at(0.5, 0.0, frame()).unwrap(), cell(0, 2));
}
#[test]
fn regions_scale_clip_and_disappear() {
    let f = Rect {
        x: 5012.0,
        y: 3556.0,
        width: 1624.0,
        height: 1624.0,
    };
    assert_eq!(
        grid().region_in_frame(cell(0, 0), 1, 1, f).unwrap(),
        Some(Rect {
            x: 0.25,
            y: 0.25,
            width: 0.5,
            height: 0.5
        })
    );
    assert_eq!(
        grid().region_in_frame(cell(0, 0), 3, 3, f).unwrap(),
        Some(Rect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0
        })
    );
    assert_eq!(grid().region_in_frame(cell(6, 4), 1, 1, f).unwrap(), None);
}
#[test]
fn rejects_invalid_inputs() {
    assert!(FocusGrid::new(cell(1, 0), cell(0, 0), transform()).is_err());
    for pitch in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MAX] {
        assert!(
            FocusGrid::new(
                cell(-6, -4),
                cell(6, 4),
                SensorTransform {
                    pitch_x: pitch,
                    ..transform()
                }
            )
            .is_err()
        );
    }
    for x in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
        assert!(grid().cell_at(x, 0.5, frame()).is_err());
    }
    assert!(
        grid()
            .cell_at(
                0.5,
                0.5,
                Rect {
                    width: 0.0,
                    ..frame()
                }
            )
            .is_err()
    );
    assert!(grid().region_in_frame(cell(0, 0), 0, 1, frame()).is_err());
    assert!(grid().sensor_position(cell(7, 0)).is_err());
}
