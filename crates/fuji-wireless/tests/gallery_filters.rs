use fujimod_fuji_wireless::{EVENTS, OBJECT_COUNT, gallery::*};
use fujimod_ptp::{
    Container, ContainerKind, GET_DEVICE_PROP_VALUE, RESPONSE_OK, SET_DEVICE_PROP_VALUE, Session,
    Transport,
};
use futures_lite::future::block_on;
use std::collections::VecDeque;
struct Step {
    code: u16,
    params: Vec<u32>,
    write: Option<Vec<u8>>,
    reply: Vec<u8>,
}
fn get(prop: u16, reply: Vec<u8>) -> Step {
    Step {
        code: GET_DEVICE_PROP_VALUE,
        params: vec![prop as u32],
        write: None,
        reply,
    }
}
fn set(prop: u16, write: Vec<u8>) -> Step {
    Step {
        code: SET_DEVICE_PROP_VALUE,
        params: vec![prop as u32],
        write: Some(write),
        reply: vec![],
    }
}
struct Script {
    steps: VecDeque<Step>,
    pending: VecDeque<Container<Vec<u8>>>,
    write: Option<Vec<u8>>,
}
impl Script {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            steps: steps.into(),
            pending: VecDeque::new(),
            write: None,
        }
    }
    fn done(self) {
        assert!(self.steps.is_empty());
        assert!(self.pending.is_empty());
        assert!(self.write.is_none());
    }
}
impl Transport for Script {
    async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
        if c.kind == ContainerKind::Data {
            assert_eq!(self.write.take().unwrap(), c.payload);
            return Ok(());
        }
        let step = self.steps.pop_front().expect("unexpected command");
        assert_eq!(c.code, step.code);
        let params: Vec<u8> = step.params.iter().flat_map(|p| p.to_le_bytes()).collect();
        assert_eq!(c.payload, params);
        self.write = step.write;
        if !step.reply.is_empty() {
            self.pending.push_back(Container {
                kind: ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload: step.reply,
            });
        }
        self.pending.push_back(Container {
            kind: ContainerKind::Response,
            code: RESPONSE_OK,
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(())
    }
    async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
        Ok(self.pending.pop_front().unwrap())
    }
}

fn gallery(code: u16, kind: u16, current: fujimod_ptp::Value, writable: bool) -> Gallery {
    let mut desc = code.to_le_bytes().to_vec();
    desc.extend(kind.to_le_bytes());
    desc.push(u8::from(writable));
    desc.extend(current.encode().unwrap());
    desc.extend(current.encode().unwrap());
    desc.push(0);
    let mut bytes = 1u32.to_le_bytes().to_vec();
    bytes.extend(((desc.len() + 4) as u32).to_le_bytes());
    bytes.extend(desc);
    Gallery {
        profile: Profile::XApp,
        sd_card_slot: SdCardSlot::One,
        handles: vec![7],
        import: Some(ImportMetadata {
            require_filtered_handles: false,
            filter_properties: bytes,
            dates: vec![0xab],
        }),
    }
}
#[test]
fn dates_roundtrip_and_reject_unknown_or_invalid_forms() {
    use fujimod_ptp::Value;
    for text in [
        "20260602-********",
        "20260602-20260813",
        "20000229-20000229",
    ] {
        let value = Value::String(text.into());
        assert_eq!(DateRange::from_value(&value).unwrap().value(), value);
    }
    for text in [
        "********-20260813",
        "20260229-20260813",
        "19000229-********",
        "20261301-********",
        "20260001-********",
        "00000101-********",
        "20260100-********",
        "20260813-20260602",
        "20260602/20260813",
        "20260602-*******",
        "20260602-20260813Z",
        "２０２６０６０２-********",
    ] {
        assert!(
            DateRange::from_value(&Value::String(text.into())).is_err(),
            "{text}"
        );
    }
    assert!(DateRange::from_value(&Value::U32(20260602)).is_err());
    assert!(FilterDate::new(10000, 1, 1).is_err());
    let date = FilterDate::new(2024, 2, 29).unwrap();
    assert_eq!((date.year(), date.month(), date.day()), (2024, 2, 29));
    let range = DateRange::new(date, None).unwrap();
    assert_eq!(range.start(), date);
    assert_eq!(range.end(), None);
}
#[test]
fn ratings_match_public_mask_without_unknown_bits() {
    use fujimod_ptp::Value;
    let ratings = StarRatings::new([2, 3, 4, 5, 5]).unwrap();
    assert_eq!(ratings.bits(), 0x3c);
    assert!(!ratings.contains(0));
    assert!(!ratings.contains(1));
    assert!(ratings.contains(5));
    assert!(!ratings.contains(16));
    for bits in 0..=63 {
        let value = Value::U16(bits);
        assert_eq!(StarRatings::from_value(&value).unwrap().value(), value);
    }
    for value in [Value::U16(64), Value::U16(65535), Value::U32(60)] {
        assert!(StarRatings::from_value(&value).is_err());
    }
    assert!(StarRatings::new([6]).is_err());
}
#[test]
fn typed_filters_send_exact_values_and_refresh_only_filtered_handles() {
    block_on(async {
        let date = DateRange::new(
            FilterDate::new(2026, 6, 2).unwrap(),
            Some(FilterDate::new(2026, 8, 13).unwrap()),
        )
        .unwrap();
        let ratings = StarRatings::new([2, 3, 4, 5]).unwrap();
        for (code, kind, value, typed) in [
            (0xd601, 0xffff, date.value(), TypedFilter::DateRange(date)),
            (
                0xd603,
                4,
                ratings.value(),
                TypedFilter::StarRatings(ratings),
            ),
        ] {
            let mut g = gallery(code, kind, value.clone(), true);
            let script = Script::new(vec![
                set(code, value.encode().unwrap()),
                get(FILTER_COUNT, 1u32.to_le_bytes().to_vec()),
                get(FILTER_HANDLES, vec![1, 0, 0, 0, 9, 0, 0, 16]),
            ]);
            let mut s = Session::attached(script, 1);
            apply_typed_filter(&mut s, &mut g, typed, 10).await.unwrap();
            assert_eq!(g.handles, [0x10000009]);
            assert_eq!(g.import.as_ref().unwrap().dates, [0xab]);
            s.into_inner().done();
        }
    });
}
#[test]
fn missing_wrong_typed_read_only_and_legacy_filters_send_nothing() {
    block_on(async {
        let filter = TypedFilter::StarRatings(StarRatings::new([5]).unwrap());
        let mut cases = vec![
            gallery(0xd603, 4, fujimod_ptp::Value::U16(0), false),
            gallery(0xd603, 6, fujimod_ptp::Value::U32(0), true),
            gallery(0xd602, 4, fujimod_ptp::Value::U16(0), true),
        ];
        let mut legacy = gallery(0xd603, 4, fujimod_ptp::Value::U16(0), true);
        legacy.profile = Profile::Legacy;
        cases.push(legacy);
        for mut g in cases {
            let mut s = Session::attached(Script::new(vec![]), 1);
            assert!(
                apply_typed_filter(&mut s, &mut g, filter, 10)
                    .await
                    .is_err()
            );
            assert_eq!(g.handles, [7]);
            s.into_inner().done();
        }
    });
}
#[test]
fn selection_status_keeps_duplicates_and_unknown_updates() {
    block_on(async {
        let changes = [
            (OBJECT_COUNT, 3u32),
            (0xeeee, 9),
            (SELECTED_IMAGES, 1),
            (OBJECT_COUNT, 2),
            (AUTO_TRANSFER_REMAINING, 7),
            (0xeeee, 10),
        ];
        let mut bytes = (changes.len() as u16).to_le_bytes().to_vec();
        for (code, value) in changes {
            bytes.extend(code.to_le_bytes());
            bytes.extend(value.to_le_bytes());
        }
        let mut s = Session::attached(Script::new(vec![get(EVENTS, bytes)]), 1);
        let status = selection_status(&mut s).await.unwrap();
        assert_eq!(status.changes, changes);
        assert_eq!(status.object_count, Some(2));
        assert_eq!(status.selection_mode, Some(1));
        assert_eq!(status.automatic_remaining, Some(7));
        assert_eq!(status.camera_state, None);
        s.into_inner().done();
    });
}
