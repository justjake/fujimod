#![cfg(any(
    target_vendor = "apple",
    target_os = "android",
    target_os = "linux",
    target_os = "windows"
))]
use fujimod::camera;
#[path = "../src/camera/ble_native/inbox.rs"]
mod inbox;
use btleplug::api::ValueNotification;
use camera::bluetooth::{Error, Uuid};
use futures_lite::{Stream, future::poll_once};
use inbox::Inbox;
use std::{
    collections::VecDeque,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
const A: Uuid = Uuid::from_u128(1);
const B: Uuid = Uuid::from_u128(2);
const S: Uuid = Uuid::from_u128(3);
struct Script {
    values: VecDeque<ValueNotification>,
    end: bool,
    repeat: bool,
}
impl Stream for Script {
    type Item = ValueNotification;
    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.repeat {
            return Poll::Ready(Some(value(Uuid::from_u128(99), 0)));
        }
        if let Some(value) = self.values.pop_front() {
            Poll::Ready(Some(value))
        } else if self.end {
            Poll::Ready(None)
        } else {
            Poll::Pending
        }
    }
}
fn value(uuid: Uuid, byte: u8) -> ValueNotification {
    ValueNotification {
        uuid,
        service_uuid: S,
        value: vec![byte],
    }
}
fn make(values: Vec<ValueNotification>, capacity: usize, end: bool) -> Inbox {
    let mut inbox = Inbox::new(
        Box::pin(Script {
            values: values.into(),
            end,
            repeat: false,
        }),
        capacity,
    );
    inbox.subscribe(A, S).unwrap();
    inbox.subscribe(B, S).unwrap();
    inbox
}
fn run(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(test);
}
#[test]
fn routes_fifo_and_zero_timeout_without_losing_other_values() {
    run(async {
        let mut inbox = make(vec![value(B, 1), value(B, 2), value(A, 3)], 2, false);
        assert_eq!(inbox.next(A, Duration::ZERO).await.unwrap(), Some(vec![3]));
        inbox.subscribe(B, S).unwrap(); // Repeated subscription preserves FIFO.
        assert_eq!(inbox.next(B, Duration::ZERO).await.unwrap(), Some(vec![1]));
        assert_eq!(inbox.next(B, Duration::ZERO).await.unwrap(), Some(vec![2]));
        assert_eq!(inbox.next(A, Duration::ZERO).await.unwrap(), None);
        assert_eq!(inbox.next(A, Duration::from_millis(1)).await.unwrap(), None);
    });
}
#[test]
fn cancellation_preserves_routed_values() {
    run(async {
        let mut inbox = make(vec![value(B, 7)], 1, false);
        let mut waiting = Box::pin(inbox.next(A, Duration::from_secs(60)));
        assert!(poll_once(&mut waiting).await.is_none());
        drop(waiting);
        assert_eq!(inbox.next(B, Duration::ZERO).await.unwrap(), Some(vec![7]));
    });
}
#[test]
fn overflow_oversized_loss_and_service_mismatch_are_explicit() {
    run(async {
        let mut inbox = make(vec![value(B, 1), value(B, 2)], 1, false);
        assert_eq!(inbox.next(A, Duration::ZERO).await, Err(Error::Limit));
        let mut oversized = value(A, 1);
        oversized.value = vec![0; 513];
        assert_eq!(
            make(vec![oversized], 1, false)
                .next(A, Duration::ZERO)
                .await,
            Err(Error::Limit)
        );
        let mut wrong = value(A, 1);
        wrong.service_uuid = B;
        assert!(matches!(
            make(vec![wrong], 1, false).next(A, Duration::ZERO).await,
            Err(Error::Malformed(_))
        ));
        assert!(matches!(
            make(vec![], 1, true).next(A, Duration::ZERO).await,
            Err(Error::Transport(_))
        ));
        let mut inbox = make(vec![], 1, false);
        assert!(matches!(inbox.subscribe(A, B), Err(Error::Malformed(_))));
        assert_eq!(inbox.next(S, Duration::ZERO).await, Err(Error::Missing(S)));
    });
}
#[test]
fn always_ready_unrelated_stream_has_bounded_work() {
    run(async {
        for timeout in [Duration::ZERO, Duration::from_secs(60)] {
            let mut inbox = Inbox::new(
                Box::pin(Script {
                    values: VecDeque::new(),
                    end: false,
                    repeat: true,
                }),
                1,
            );
            inbox.subscribe(A, S).unwrap();
            assert_eq!(inbox.next(A, timeout).await, Err(Error::Limit));
        }
    });
}
