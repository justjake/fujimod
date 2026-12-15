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
    inbox.subscribe(A, S, false).unwrap();
    inbox.subscribe(B, S, false).unwrap();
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
        inbox.subscribe(B, S, false).unwrap(); // Repeated subscription preserves FIFO.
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
        assert!(matches!(
            inbox.subscribe(A, B, false),
            Err(Error::Malformed(_))
        ));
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
            inbox.subscribe(A, S, false).unwrap();
            assert_eq!(inbox.next(A, timeout).await, Err(Error::Limit));
        }
    });
}

#[test]
fn unsubscribe_and_resubscribe_discard_stale_values_preserve_others() {
    run(async {
        let mut inbox = make(vec![value(A, 1), value(B, 2), value(A, 3)], 4, false);
        inbox.unsubscribe(A);
        inbox.drain().await.unwrap();
        assert!(!inbox.subscribed(A, S, false).unwrap());
        inbox.subscribe(A, S, false).unwrap();
        assert!(inbox.subscribed(A, S, false).unwrap());
        assert!(inbox.subscribed(A, S, true).is_err());
        assert!(inbox.subscribed(A, B, false).is_err());
        assert_eq!(inbox.next(A, Duration::ZERO).await.unwrap(), None);
        assert_eq!(inbox.next(B, Duration::ZERO).await.unwrap(), Some(vec![2]));
    });
}

#[test]
fn drain_is_bounded_and_unsubscribe_releases_queue_capacity() {
    run(async {
        let mut inbox = make(vec![value(B, 1)], 1, false);
        inbox.drain().await.unwrap();
        inbox.unsubscribe(B);
        inbox.subscribe(B, S, true).unwrap();
        assert_eq!(inbox.next(B, Duration::ZERO).await.unwrap(), None);
        let mut infinite = Inbox::new(
            Box::pin(Script {
                values: VecDeque::new(),
                end: false,
                repeat: true,
            }),
            1,
        );
        assert_eq!(infinite.drain().await, Err(Error::Limit));
    });
}

#[test]
fn wait_any_routes_both_prompts_and_prioritizes_queued_order() {
    run(async {
        let mut inbox = make(vec![value(B, 1), value(B, 2), value(A, 3)], 4, false);
        inbox.drain().await.unwrap();
        assert_eq!(
            inbox.next_any(&[A, B], Duration::ZERO).await.unwrap(),
            Some((A, vec![3]))
        );
        assert_eq!(
            inbox.next_any(&[B, A], Duration::ZERO).await.unwrap(),
            Some((B, vec![1]))
        );
        assert_eq!(
            inbox.next_any(&[A, B], Duration::ZERO).await.unwrap(),
            Some((B, vec![2]))
        );
        let mut inbox = make(vec![value(B, 4)], 4, false);
        assert_eq!(
            inbox.next_any(&[A, B], Duration::ZERO).await.unwrap(),
            Some((B, vec![4]))
        );
    });
}

#[test]
fn canceled_wait_any_preserves_other_subscription_values() {
    run(async {
        let mut inbox = make(vec![value(B, 7)], 2, false);
        let mut waiting = Box::pin(inbox.next_any(&[A], Duration::from_secs(60)));
        assert!(poll_once(&mut waiting).await.is_none());
        drop(waiting);
        assert_eq!(
            inbox.next_any(&[B, A], Duration::ZERO).await.unwrap(),
            Some((B, vec![7]))
        );
    });
}
