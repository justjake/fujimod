//! A single-threaded byte stream driven by explicit simulator steps.
use futures_lite::io::{AsyncRead, AsyncWrite};
use std::{
    cell::RefCell,
    collections::VecDeque,
    io::{self, ErrorKind, Read},
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

const LIMIT: usize = 64 * 1024;

#[derive(Default)]
struct Buffers {
    rx: VecDeque<u8>,
    tx: Vec<u8>,
    reader: Option<Waker>,
    writer: Option<Waker>,
    driver_gone: bool,
    stream_gone: bool,
    write_closed: bool,
}

pub(super) struct Stream(Rc<RefCell<Buffers>>);
pub(super) struct Driver(Rc<RefCell<Buffers>>);

pub(super) fn pipe() -> (Stream, Driver) {
    let buffers = Rc::new(RefCell::new(Buffers::default()));
    (Stream(buffers.clone()), Driver(buffers))
}

impl Driver {
    /// Accept an entire network delivery or none of it.
    pub(super) fn incoming(&mut self, bytes: &[u8]) -> Result<(), String> {
        let mut b = self.0.borrow_mut();
        if b.stream_gone {
            return Err("SDK stream closed".into());
        }
        if bytes.len() > LIMIT - b.rx.len() {
            return Err("SDK receive buffer full".into());
        }
        if !bytes.is_empty() {
            b.rx.extend(bytes);
            let reader = b.reader.take();
            drop(b);
            if let Some(waker) = reader {
                waker.wake();
            }
        }
        Ok(())
    }

    pub(super) fn outgoing(&mut self) -> Vec<u8> {
        let mut b = self.0.borrow_mut();
        let bytes = std::mem::take(&mut b.tx);
        let writer = b.writer.take();
        drop(b);
        if let Some(waker) = writer {
            waker.wake();
        }
        bytes
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        let mut b = self.0.borrow_mut();
        b.driver_gone = true;
        let pending = [b.reader.take(), b.writer.take()];
        drop(b);
        for waker in pending.into_iter().flatten() {
            waker.wake();
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut b = self.0.borrow_mut();
        b.stream_gone = true;
        b.reader = None;
        b.writer = None;
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let mut b = self.0.borrow_mut();
        if buf.is_empty() || !b.rx.is_empty() || b.driver_gone {
            return Poll::Ready(b.rx.read(buf));
        }
        b.reader = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut b = self.0.borrow_mut();
        if b.driver_gone || b.write_closed {
            return Poll::Ready(Err(ErrorKind::BrokenPipe.into()));
        }
        let count = buf.len().min(LIMIT - b.tx.len());
        if count == 0 && !buf.is_empty() {
            b.writer = Some(cx.waker().clone());
            return Poll::Pending;
        }
        b.tx.extend_from_slice(&buf[..count]);
        Poll::Ready(Ok(count))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let mut b = self.0.borrow_mut();
        if b.tx.is_empty() {
            return Poll::Ready(Ok(()));
        }
        if b.driver_gone {
            return Poll::Ready(Err(ErrorKind::BrokenPipe.into()));
        }
        b.writer = Some(cx.waker().clone());
        Poll::Pending
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        std::task::ready!(self.as_mut().poll_flush(cx))?;
        self.0.borrow_mut().write_closed = true;
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        task::Wake,
    };

    #[derive(Default)]
    struct Counter(AtomicUsize);
    impl Wake for Counter {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn incoming_wakes_reader_and_rejects_overflow_atomically() {
        let (mut stream, mut driver) = pipe();
        let count = Arc::new(Counter::default());
        let waker = Waker::from(count.clone());
        let mut cx = Context::from_waker(&waker);
        let mut stream = Pin::new(&mut stream);
        let mut buf = [0; 3];
        assert!(stream.as_mut().poll_read(&mut cx, &mut buf).is_pending());
        driver.incoming(&[]).unwrap();
        assert_eq!(count.0.load(Ordering::Relaxed), 0);
        driver.incoming(b"ab").unwrap();
        assert_eq!(count.0.load(Ordering::Relaxed), 1);
        assert!(driver.incoming(&vec![1; LIMIT - 1]).is_err());
        driver.incoming(b"cd").unwrap();
        drop(driver);
        assert!(matches!(
            stream.as_mut().poll_read(&mut cx, &mut buf),
            Poll::Ready(Ok(3))
        ));
        assert_eq!(&buf, b"abc");
        assert!(matches!(
            stream.as_mut().poll_read(&mut cx, &mut buf),
            Poll::Ready(Ok(1))
        ));
        assert_eq!(buf[0], b'd');
        assert!(matches!(
            stream.poll_read(&mut cx, &mut buf),
            Poll::Ready(Ok(0))
        ));
    }

    #[test]
    fn partial_write_and_close_wait_for_the_driver_to_drain() {
        let (mut stream, mut driver) = pipe();
        let count = Arc::new(Counter::default());
        let waker = Waker::from(count.clone());
        let mut cx = Context::from_waker(&waker);
        let mut stream = Pin::new(&mut stream);
        let bytes = vec![42; LIMIT + 1];
        assert!(matches!(
            stream.as_mut().poll_write(&mut cx, &bytes),
            Poll::Ready(Ok(LIMIT))
        ));
        assert!(stream.as_mut().poll_write(&mut cx, b"x").is_pending());
        assert_eq!(driver.outgoing(), &bytes[..LIMIT]);
        assert_eq!(count.0.load(Ordering::Relaxed), 1);
        assert!(matches!(
            stream.as_mut().poll_write(&mut cx, b"x"),
            Poll::Ready(Ok(1))
        ));
        assert!(stream.as_mut().poll_close(&mut cx).is_pending());
        assert_eq!(driver.outgoing(), b"x");
        assert_eq!(count.0.load(Ordering::Relaxed), 2);
        assert!(matches!(
            stream.as_mut().poll_close(&mut cx),
            Poll::Ready(Ok(()))
        ));
        assert!(
            matches!(stream.poll_write(&mut cx,b"y"),Poll::Ready(Err(e)) if e.kind()==ErrorKind::BrokenPipe)
        );
        driver.incoming(b"reply").unwrap();
    }

    #[test]
    fn dropping_either_endpoint_propagates_closure() {
        let (mut stream, driver) = pipe();
        let count = Arc::new(Counter::default());
        let waker = Waker::from(count.clone());
        let mut cx = Context::from_waker(&waker);
        let mut stream = Pin::new(&mut stream);
        assert!(stream.as_mut().poll_read(&mut cx, &mut [0]).is_pending());
        assert!(matches!(
            stream.as_mut().poll_write(&mut cx, b"abc"),
            Poll::Ready(Ok(3))
        ));
        assert!(stream.as_mut().poll_flush(&mut cx).is_pending());
        drop(driver);
        assert_eq!(count.0.load(Ordering::Relaxed), 2);
        assert!(
            matches!(stream.poll_flush(&mut cx),Poll::Ready(Err(e)) if e.kind()==ErrorKind::BrokenPipe)
        );
        let (stream, mut driver) = pipe();
        drop(stream);
        assert!(driver.incoming(b"abc").is_err());
    }
}
