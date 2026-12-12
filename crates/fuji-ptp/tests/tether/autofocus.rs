use super::*;
use fujimod_fuji_ptp::{
    focus::Cell,
    tether::{FocusArea, FocusResult},
};

fn area_descriptor(writable: bool, step: &str) -> Exchange {
    let mut bytes = vec![0x95, 0xd3, 0xff, 0xff, u8::from(writable)];
    write_string(&mut bytes, "/a,b,c/x,y,z/1,1,1");
    write_string(&mut bytes, "2,0,3");
    bytes.push(1);
    for v in ["-6,-4,1", "6,4,6", step] {
        write_string(&mut bytes, v);
    }
    read(GET_DEVICE_PROP_DESC, &[0xd395], bytes)
}

fn area(x: i32, y: i32, size: u16) -> FocusArea {
    FocusArea {
        cell: Cell {
            horizontal: x,
            vertical: y,
        },
        size,
    }
}

#[test]
fn refreshes_grid_and_checks_each_axis_and_readback() {
    block_on(async {
        let mut set_area = call(SET_DEVICE_PROP_VALUE, &[0xd395]);
        set_area.write = Some(Value::String("-4,3,6".into()).encode().unwrap());
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            area_descriptor(true, "2,1,1"),
            area_descriptor(false, "1,1,1"),
            area_descriptor(true, "1,0,1"),
            area_descriptor(true, "1,1,1,1"),
            area_descriptor(true, "2,1,1"),
            area_descriptor(true, "1,1,1"),
            area_descriptor(true, "1,1,1"),
            Exchange {
                write: set_area.write.clone(),
                ..call(SET_DEVICE_PROP_VALUE, &[0xd395])
            },
            read(
                GET_DEVICE_PROP_VALUE,
                &[0xd395],
                Value::String("2,0,3".into()).encode().unwrap(),
            ),
            area_descriptor(true, "1,1,1"),
            set_area,
            read(
                GET_DEVICE_PROP_VALUE,
                &[0xd395],
                Value::String("-4,3,6".into()).encode().unwrap(),
            ),
            get(0xd207, 1),
        ]);
        let mut t = Tether::usb(&mut s, timing()).await.unwrap();
        let desc = t.focus_area().await.unwrap();
        assert_eq!(desc.current, area(2, 0, 3));
        assert!(desc.contains(area(-6, -4, 1)));
        assert!(desc.contains(area(6, 4, 6)));
        assert!(!desc.contains(area(i32::MIN, 0, 1)));
        assert!(!desc.contains(area(0, -5, 1)));
        assert!(!desc.contains(area(0, 0, 0)));
        assert!(!desc.contains(area(0, 0, 7)));
        assert!(t.set_focus_area(area(0, 0, 3)).await.is_err());
        assert!(t.focus_area().await.is_err());
        assert!(t.focus_area().await.is_err());
        assert!(t.set_focus_area(area(-5, 0, 1)).await.is_err());
        t.set_focus_area(area(2, 0, 3)).await.unwrap();
        assert!(t.set_focus_area(area(-4, 3, 6)).await.is_err());
        t.set_focus_area(area(-4, 3, 6)).await.unwrap();
        t.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    })
}

fn focus_steps(model: &str, mode: u16, actions: &[u16]) -> Vec<Exchange> {
    let mut body = info_bytes(&[0xd208, 0xd209, 0x500a]);
    body.truncate(body.len() - 3);
    write_string(&mut body, model);
    body.extend([0; 2]);
    let mut descriptor = vec![8, 0xd2, 4, 0, 1, 4, 3, 4, 3, 2];
    descriptor.extend((actions.len() as u16).to_le_bytes());
    for value in actions {
        descriptor.extend(value.to_le_bytes());
    }
    vec![
        get(0xd16e, 5),
        get(0xd207, 2),
        read(GET_DEVICE_INFO, &[], body),
        get(0x500a, mode),
        read(GET_DEVICE_PROP_DESC, &[0xd208], descriptor),
    ]
}
#[test]
fn focus_and_unlock_follow_model_mode_and_reported_status() {
    block_on(async {
        for (model, mode, start, stop) in [
            ("X-Pro2", 0x8001, 0x9100, 1),
            ("GFX100RF", 0x8002, 0x9300, 5),
            ("GFX100RF", 1, 0xa000, 6),
        ] {
            let mut steps = focus_steps(model, mode, &[start, stop]);
            steps.extend([set(0xd208, start), capture()]);
            let expected = if model == "X-Pro2" {
                FocusResult::Unconfirmed
            } else {
                steps.extend([get(0xd209, 1), get(0xd209, 2)]);
                FocusResult::Locked
            };
            steps.extend([set(0xd208, stop), capture(), get(0xd207, 1)]);
            let mut s = session(steps);
            let mut t = Tether::usb(&mut s, timing()).await.unwrap();
            assert_eq!(t.autofocus().await.unwrap(), expected);
            t.release().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}
#[test]
fn requires_unlock_capability_and_cleans_up_failed_or_timed_out_focus() {
    block_on(async {
        for statuses in [vec![], vec![3], vec![1, 1, 1]] {
            let mut steps = focus_steps(
                "GFX100RF",
                0x8001,
                if statuses.is_empty() {
                    &[0x9300]
                } else {
                    &[0x9300, 5]
                },
            );
            if !statuses.is_empty() {
                steps.extend([set(0xd208, 0x9300), capture()]);
                steps.extend(statuses.into_iter().map(|v| get(0xd209, v)));
                steps.extend([set(0xd208, 5), capture()]);
            }
            steps.push(get(0xd207, 1));
            let mut s = session(steps);
            let mut t = Tether::usb(&mut s, timing()).await.unwrap();
            assert!(t.autofocus().await.is_err());
            t.release().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}
