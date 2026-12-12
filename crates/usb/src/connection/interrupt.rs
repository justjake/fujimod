//! Native optional PTP interrupt endpoint, sharing the claimed interface lifetime.
use super::*;
use nusb::transfer::Interrupt;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Native PTP endpoints. Close the PTP command session before closing `bulk`.
/// Drop `events` to cancel its outstanding native transfer and release its hold
/// on the interface. Either half can outlive the other.
pub struct PtpPipes {
    pub bulk: BulkPipe,
    pub events: Option<fujimod_ptp::UsbEventReader<InterruptPipe>>,
}
// Only final drop releases an owned-device claim. A successful bulk protocol
// close marks it clean; an abandoned/poisoned bulk pipe retains normal fencing.
pub(super) trait LeaseRelease {
    fn release(&mut self);
}
impl LeaseRelease for crate::owner::LocalLease {
    fn release(&mut self) {
        crate::owner::LocalLease::release(self);
    }
}
pub(super) struct SharedLease<L: LeaseRelease = crate::owner::LocalLease> {
    lease: L,
    bulk_closed: AtomicBool,
}
impl<L: LeaseRelease> SharedLease<L> {
    pub(super) fn closed(&self) {
        self.bulk_closed.store(true, Ordering::Release);
    }
}
impl<L: LeaseRelease> Drop for SharedLease<L> {
    fn drop(&mut self) {
        if self.bulk_closed.load(Ordering::Acquire) {
            self.lease.release();
        }
    }
}
impl Connection {
    /// Split native PTP bulk and optional interrupt-IN access without another
    /// interface claim. Multiple interrupt IN endpoints are ambiguous and fail.
    /// Proxy/emulated connections retain bulk behavior and return no events.
    pub fn into_ptp(mut self) -> Result<PtpPipes> {
        if self.uncertain {
            return Err(Error::CompletionUnknown);
        }
        let events = if let Backend::Usb(io) = &mut self.io {
            match interrupt_address(&io.interrupt_addresses)? {
                None => None,
                Some(address) => {
                    let endpoint = io.interface.endpoint::<Interrupt, In>(address)?;
                    let shared = io.lease.take().map(|lease| {
                        Arc::new(SharedLease {
                            lease,
                            bulk_closed: AtomicBool::new(false),
                        })
                    });
                    io.ptp_lease = shared.clone();
                    Some(fujimod_ptp::UsbEventReader::new(InterruptPipe {
                        reader: Reader {
                            endpoint: NativeEndpoint {
                                endpoint,
                                _interface: io.interface.clone(),
                                _lease: shared,
                            },
                            usable: true,
                            timeout: io.timeout,
                        },
                    }))
                }
            }
        } else {
            None
        };
        Ok(PtpPipes {
            bulk: self.into_bulk()?,
            events,
        })
    }
}
fn interrupt_address(addresses: &[u8]) -> Result<Option<u8>> {
    match addresses {
        [] => Ok(None),
        [address] if address & 0x80 != 0 && address & 0x0f != 0 => Ok(Some(*address)),
        _ => Err(Error::InvalidInterface),
    }
}
/// One independently scheduled native interrupt reader. Errors/cancellation
/// poison it. Never reconstruct a reader to reuse a failed native endpoint.
pub struct InterruptPipe {
    reader: Reader<NativeEndpoint>,
}
impl InterruptPipe {
    pub fn is_usable(&self) -> bool {
        self.reader.usable
    }
    /// Cancel and drain pending native completions with a finite deadline.
    /// Dropping also cancels through nusb endpoint destruction. No camera
    /// commands, interface resets, or clear-halt requests are sent.
    pub async fn close(mut self) -> std::result::Result<(), String> {
        self.reader.endpoint.cancel();
        while self.reader.endpoint.endpoint.pending() != 0 {
            timed(self.reader.timeout, async {
                let done = self.reader.endpoint.endpoint.next_complete().await;
                match done.status {
                    Ok(()) | Err(nusb::transfer::TransferError::Cancelled) => Ok(()),
                    Err(error) => Err(format!("USB interrupt drain: {error}")),
                }
            })
            .await?;
        }
        Ok(())
    }
}
impl fujimod_ptp::UsbInterruptPipe for InterruptPipe {
    async fn read_interrupt(&mut self, buffer: &mut [u8]) -> std::result::Result<usize, String> {
        self.reader.read(buffer).await
    }
}
trait EndpointIo {
    fn packet_size(&self) -> usize;
    fn submit(&mut self, length: usize);
    fn cancel(&mut self);
    async fn complete(&mut self) -> std::result::Result<Vec<u8>, String>;
}
struct NativeEndpoint {
    // Drop the endpoint before releasing either the interface or logical lease.
    endpoint: Endpoint<Interrupt, In>,
    _interface: Interface,
    _lease: Option<Arc<SharedLease>>,
}
impl EndpointIo for NativeEndpoint {
    fn packet_size(&self) -> usize {
        self.endpoint.max_packet_size()
    }
    fn submit(&mut self, length: usize) {
        self.endpoint.submit(Buffer::new(length));
    }
    fn cancel(&mut self) {
        self.endpoint.cancel_all();
    }
    async fn complete(&mut self) -> std::result::Result<Vec<u8>, String> {
        let done = self.endpoint.next_complete().await;
        match done.status {
            Ok(()) => Ok(done.buffer[..done.actual_len].to_vec()),
            Err(nusb::transfer::TransferError::Cancelled) => Err("USB interrupt canceled".into()),
            Err(error) => Err(format!("USB interrupt transfer: {error}")),
        }
    }
}
struct Reader<E> {
    endpoint: E,
    usable: bool,
    timeout: Duration,
}
// Cancellation of the read future requests native cancellation immediately;
// its completion is not reused. The caller can close/drain or drop the endpoint.
struct Pending<'a, E: EndpointIo> {
    endpoint: &'a mut E,
    completed: bool,
}
impl<E: EndpointIo> Drop for Pending<'_, E> {
    fn drop(&mut self) {
        if !self.completed {
            self.endpoint.cancel();
        }
    }
}
async fn timed<T>(
    timeout: Duration,
    operation: impl std::future::Future<Output = std::result::Result<T, String>>,
) -> std::result::Result<T, String> {
    futures_lite::future::or(operation, async {
        futures_timer::Delay::new(timeout).await;
        Err("USB interrupt deadline expired".into())
    })
    .await
}
impl<E: EndpointIo> Reader<E> {
    async fn read(&mut self, buffer: &mut [u8]) -> std::result::Result<usize, String> {
        if !self.usable {
            return Err("USB interrupt reader requires a fresh connection".into());
        }
        // Protocol cap is independent of native allocation alignment.
        if buffer.len() != 24 {
            return Err("PTP interrupt buffer must hold 24 bytes".into());
        }
        let packet = self.endpoint.packet_size();
        if packet == 0 || packet > 1024 {
            return Err("invalid interrupt packet size".into());
        }
        self.usable = false;
        self.endpoint.submit(24usize.div_ceil(packet) * packet);
        let mut pending = Pending {
            endpoint: &mut self.endpoint,
            completed: false,
        };
        let bytes = timed(self.timeout, pending.endpoint.complete()).await?;
        pending.completed = true;
        if !(12..=24).contains(&bytes.len()) {
            return Err("invalid PTP interrupt transfer length".into());
        }
        buffer[..bytes.len()].copy_from_slice(&bytes);
        self.usable = true;
        Ok(bytes.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::Future,
        pin::pin,
        sync::{Mutex, atomic::AtomicUsize},
        task::{Context, Poll, Wake, Waker},
    };
    struct Noop;
    impl Wake for Noop {
        fn wake(self: Arc<Self>) {}
    }
    struct Fake {
        packet: usize,
        result: Option<std::result::Result<Vec<u8>, String>>,
        submitted: Arc<Mutex<Vec<usize>>>,
        canceled: Arc<AtomicUsize>,
    }
    impl EndpointIo for Fake {
        fn packet_size(&self) -> usize {
            self.packet
        }
        fn submit(&mut self, size: usize) {
            self.submitted.lock().unwrap().push(size);
        }
        fn cancel(&mut self) {
            self.canceled.fetch_add(1, Ordering::SeqCst);
        }
        async fn complete(&mut self) -> std::result::Result<Vec<u8>, String> {
            match self.result.take() {
                Some(result) => result,
                None => std::future::pending().await,
            }
        }
    }
    fn reader(result: Option<std::result::Result<Vec<u8>, String>>) -> Reader<Fake> {
        Reader {
            endpoint: Fake {
                packet: 64,
                result,
                submitted: Arc::default(),
                canceled: Arc::default(),
            },
            usable: true,
            timeout: Duration::from_millis(2),
        }
    }
    struct TestLease {
        released: Arc<AtomicUsize>,
        dropped: Arc<AtomicUsize>,
    }
    impl LeaseRelease for TestLease {
        fn release(&mut self) {
            self.released.fetch_add(1, Ordering::SeqCst);
        }
    }
    impl Drop for TestLease {
        fn drop(&mut self) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
        }
    }
    #[test]
    fn shared_claim_waits_for_both_halves_and_only_clean_bulk_releases() {
        for clean in [true, false] {
            for event_first in [true, false] {
                let released = Arc::new(AtomicUsize::new(0));
                let dropped = Arc::new(AtomicUsize::new(0));
                let bulk = Arc::new(SharedLease {
                    lease: TestLease {
                        released: released.clone(),
                        dropped: dropped.clone(),
                    },
                    bulk_closed: AtomicBool::new(false),
                });
                let events = bulk.clone();
                if clean {
                    bulk.closed();
                }
                if event_first {
                    drop(events);
                    assert_eq!(dropped.load(Ordering::SeqCst), 0);
                    drop(bulk);
                } else {
                    drop(bulk);
                    assert_eq!(dropped.load(Ordering::SeqCst), 0);
                    drop(events);
                }
                assert_eq!(dropped.load(Ordering::SeqCst), 1);
                assert_eq!(released.load(Ordering::SeqCst), usize::from(clean));
            }
        }
    }
    #[test]
    fn endpoint_selection_is_optional_and_unambiguous() {
        assert_eq!(interrupt_address(&[]).unwrap(), None);
        assert_eq!(interrupt_address(&[0x83]).unwrap(), Some(0x83));
        for addresses in [&[0x81, 0x82][..], &[0x80], &[0x01]] {
            assert!(interrupt_address(addresses).is_err());
        }
    }
    #[test]
    fn aligned_allocation_preserves_actual_event_and_rejects_overflow() {
        futures_lite::future::block_on(async {
            for size in [12, 24, 25, 64, 0, 8] {
                let mut r = reader(Some(Ok(vec![7; size])));
                let mut out = [0; 24];
                let result = r.read(&mut out).await;
                assert_eq!(*r.endpoint.submitted.lock().unwrap(), [64]);
                if (12..=24).contains(&size) {
                    assert_eq!(result.unwrap(), size);
                    assert_eq!(&out[..size], vec![7; size]);
                    assert!(r.usable);
                } else {
                    assert!(result.is_err());
                    assert!(!r.usable);
                }
            }
        });
    }
    #[test]
    fn cancellation_requests_native_cancel_and_forbids_resubmit() {
        let mut r = reader(None);
        let mut out = [0; 24];
        {
            let mut future = pin!(r.read(&mut out));
            let waker = Waker::from(Arc::new(Noop));
            assert!(matches!(
                future.as_mut().poll(&mut Context::from_waker(&waker)),
                Poll::Pending
            ));
        }
        assert!(!r.usable);
        assert_eq!(r.endpoint.canceled.load(Ordering::SeqCst), 1);
        assert!(futures_lite::future::block_on(r.read(&mut out)).is_err());
        assert_eq!(r.endpoint.submitted.lock().unwrap().len(), 1);
    }
    #[test]
    fn timeout_and_transfer_failure_poison_reader() {
        futures_lite::future::block_on(async {
            for result in [None, Some(Err("synthetic disconnect".into()))] {
                let mut r = reader(result);
                assert!(r.read(&mut [0; 24]).await.is_err());
                assert!(!r.usable);
                assert_eq!(r.endpoint.canceled.load(Ordering::SeqCst), 1);
            }
        });
    }
}
