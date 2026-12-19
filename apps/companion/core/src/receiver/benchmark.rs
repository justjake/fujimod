//! Signed control records bracket an unframed TCP payload. Never feed that
//! payload to the protobuf reader, the photo importer or the diagnostic log.
use super::{Body, CHUNK, Connection, DEADLINE, Decision, Detail, Result, Session, Stage};
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

pub(super) fn validate(
    conn: Connection,
    reports: u32,
    depth: Option<u32>,
    size: u32,
) -> Result<()> {
    let detail = match (reports, depth, size) {
        (1, Some(1), 1..=67_108_864) => return Ok(()),
        (1, Some(1), 0) => Detail::BadLength,
        (1, Some(1), _) => Detail::Oversized,
        (1, _, _) => Detail::InvalidDepth,
        _ => Detail::WrongFrame,
    };
    conn.benchmark(detail, size, 0, Duration::ZERO);
    Err("Invalid benchmark length or hello".into())
}

pub(super) fn run(
    stream: &mut std::net::TcpStream,
    session: &Session,
    size: u32,
    conn: Connection,
    stopped: impl Fn() -> bool,
) -> Result<Duration> {
    conn.run(Stage::ConfigureTransfer, || {
        Ok(stream.set_read_timeout(Some(DEADLINE))?)
    })?;
    receive(stream, session, size, conn, stopped)
}

fn receive(
    stream: &mut (impl Read + Write),
    session: &Session,
    size: u32,
    conn: Connection,
    stopped: impl Fn() -> bool,
) -> Result<Duration> {
    let mut buffer = vec![0; CHUNK];
    let mut received = 0;
    conn.benchmark(Detail::Started, size, 0, Duration::ZERO);
    if stopped() {
        conn.benchmark(Detail::Stopped, size, 0, Duration::ZERO);
        return Err("Benchmark stopped".into());
    }
    session
        .send(stream, 2, Some(Body::Decision(Decision::Want as i32)))
        .inspect_err(|e| conn.benchmark(Detail::classify(e.as_ref()), size, 0, Duration::ZERO))?;
    let start = Instant::now();
    while received < size {
        if stopped() {
            conn.benchmark(Detail::Stopped, size, received, start.elapsed());
            return Err("Benchmark stopped".into());
        }
        let limit = buffer.len().min((size - received) as usize);
        match stream.read(&mut buffer[..limit]) {
            Ok(0) => {
                conn.benchmark(Detail::Eof, size, received, start.elapsed());
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
            }
            Ok(n) => received += n as u32,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                conn.benchmark(Detail::classify(&e), size, received, start.elapsed());
                return Err(e.into());
            }
        }
    }
    let elapsed = start.elapsed();
    session
        .send(
            stream,
            u32::MAX,
            Some(Body::Decision(Decision::BenchmarkDone as i32)),
        )
        .inspect_err(|e| conn.benchmark(Detail::classify(e.as_ref()), size, received, elapsed))?;
    conn.benchmark(Detail::Success, size, received, elapsed);
    Ok(elapsed)
}

#[cfg(test)]
mod tests {
    use super::super::{Request, diagnostics::EVENTS, read_offer};
    use super::*;

    #[test]
    fn requires_signed_size_and_one_depth_one_report() {
        let session = Session::new(&[7; 32], &[2; 64]);
        let hello = [14, 18, 12, 8, 1, 16, 0, 24, 0, 32, 0, 40, 1, 48, 1];
        for (size, count, depth, tamper, expected) in [
            (1, 1, 1, false, Detail::Success),
            (67_108_864, 1, 1, false, Detail::Success),
            (0, 1, 1, false, Detail::BadLength),
            (67_108_865, 1, 1, false, Detail::Oversized),
            (1, 0, 1, false, Detail::WrongFrame),
            (1, 2, 1, false, Detail::WrongFrame),
            (1, 1, 2, false, Detail::InvalidDepth),
            (1, 1, 1, true, Detail::BadTag),
        ] {
            let mut wire = hello.repeat(count);
            if count > 0 {
                wire[4] = depth;
            }
            session
                .send(&mut wire, 1, Some(Body::BenchmarkBytes(size)))
                .unwrap();
            if tamper {
                *wire.last_mut().unwrap() ^= 1;
            }
            let result = read_offer(&mut wire.as_slice(), &session, Connection::accepted());
            if expected == Detail::Success {
                assert_eq!(result.unwrap(), Request::Benchmark(size));
            } else {
                assert!(result.is_err());
            }
            assert_eq!(EVENTS.take().last().unwrap().2, expected);
        }
    }

    struct Peer {
        available: usize,
        read_calls: usize,
        output: Vec<u8>,
        fail_write_at: Option<usize>,
        timeout: bool,
    }
    impl Read for Peer {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.read_calls += 1;
            if self.available == 0 && self.timeout {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let n = self.available.min(buf.len()).min(65_537);
            self.available -= n;
            Ok(n)
        }
    }
    impl Write for Peer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.fail_write_at == Some(self.output.len()) {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.output.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn raw_reads_are_bounded_and_only_a_sent_done_completes() {
        let session = Session::new(&[7; 32], &[2; 64]);
        let size = 2 * CHUNK + 17;
        for (available, fail_write_at, timeout, stop, expected, received) in [
            (size + 1, None, false, false, Detail::Success, size),
            (size - 1, None, false, false, Detail::Eof, size - 1),
            (42, None, true, false, Detail::Timeout, 42),
            (size, Some(0), false, false, Detail::IO, 0),
            (size, Some(19), false, false, Detail::IO, size),
            (size, None, false, true, Detail::Stopped, 0),
        ] {
            let mut peer = Peer {
                available,
                read_calls: 0,
                output: vec![],
                fail_write_at,
                timeout,
            };
            let result = receive(
                &mut peer,
                &session,
                size as u32,
                Connection::accepted(),
                || stop,
            );
            assert_eq!(result.is_ok(), expected == Detail::Success);
            assert_eq!(peer.available, available - received);
            assert!(peer.read_calls <= 6);
            let events = EVENTS.take();
            let &(_, stage, detail, bytes) = events.last().unwrap();
            assert_eq!(
                (stage, detail, bytes),
                (Stage::Benchmark, expected, received as u32)
            );
            assert_eq!(events.len(), 3); // accepted, benchmark started, outcome
            let mut wire = peer.output.as_slice();
            if received > 0 {
                assert_eq!(
                    session.read(&mut wire, 2, |_| {}).unwrap(),
                    Some(Body::Decision(1))
                );
            }
            if result.is_ok() {
                assert_eq!(
                    session.read(&mut wire, u32::MAX, |_| {}).unwrap(),
                    Some(Body::Decision(3))
                );
            }
            assert!(wire.is_empty());
        }
    }
}
