//! Stable scalar ABI for the iOS receiver. Never forward error text or wire data.
use super::live_protocol::{Advisory, WireError};
use std::{
    io,
    sync::atomic::{AtomicU32, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Stage {
    Accepted = 1,
    ConfigureSocket = 2,
    ReadNonce = 3,
    GenerateNonce = 4,
    SendProof = 5,
    ReadOffer = 6,
    VerifyOffer = 7,
    ValidateMetadata = 8,
    Authenticated = 9,
    OpenInbox = 10,
    Resume = 11,
    SendWant = 12,
    ReadTransfer = 13,
    FirstChunk = 14,
    LastChunk = 15,
    WriteChunk = 16,
    FinalizeFile = 17,
    Photos = 18,
    Published = 19,
    RecordReceipt = 20,
    Recorded = 21,
    Duplicate = 22,
    SendStored = 23,
    SendReceipt = 24,
    Replied = 25,
    Bind = 26,
    Poll = 27,
    Accept = 28,
    ConfigureTransfer = 29,
    Advisory = 30,
    Benchmark = 31,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Detail {
    Success = 0,
    Started = 1,
    Timeout = 2,
    EOF = 3,
    IO = 4,
    Entropy = 5,
    BadLength = 6,
    Oversized = 7,
    Decode = 8,
    BadTag = 9,
    WrongFrame = 10,
    InvalidMetadata = 11,
    TooManyAdvisories = 12,
    InvalidDepth = 13,
    InvalidChunk = 14,
    InvalidJPEG = 15,
    Stopped = 16,
    RecordLimit = 17,
    Storage = 18,
    PhotosFailed = 19,
    MissingPreparation = 20,
    Encode = 21,
    InvalidPairing = 22,
}

impl Detail {
    pub fn classify(error: &(dyn std::error::Error + 'static)) -> Self {
        if let Some(e) = error.downcast_ref::<io::Error>() {
            return match e.kind() {
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => Self::Timeout,
                io::ErrorKind::UnexpectedEof => Self::EOF,
                _ => Self::IO,
            };
        }
        if let Some(e) = error.downcast_ref::<WireError>() {
            return match e {
                WireError::BadTag => Self::BadTag,
                WireError::Oversized => Self::Oversized,
                WireError::BadLength => Self::BadLength,
            };
        }
        if error.is::<prost::DecodeError>() {
            Self::Decode
        } else if error.is::<prost::EncodeError>() {
            Self::Encode
        } else {
            Self::Storage
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Connection(u32);

#[cfg(test)]
thread_local! {
 pub(super) static EVENTS:std::cell::RefCell<Vec<(u32,Stage,Detail,u32)>>=const {std::cell::RefCell::new(Vec::new())};
 pub(super) static REPORTS:std::cell::RefCell<Vec<[u32;6]>>=const {std::cell::RefCell::new(Vec::new())};
}

impl Connection {
    pub const LISTENER: Self = Self(0);
    pub fn accepted() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let mut id = NEXT.fetch_add(1, Ordering::Relaxed);
        while id == 0 {
            id = NEXT.fetch_add(1, Ordering::Relaxed);
        }
        let conn = Self(id);
        conn.ok(Stage::Accepted);
        conn
    }
    pub fn start(self, stage: Stage) {
        self.emit(stage, Detail::Started, 0);
    }
    pub fn ok(self, stage: Stage) {
        self.emit(stage, Detail::Success, 0);
    }
    pub fn error(self, stage: Stage, error: &(dyn std::error::Error + 'static), value: u32) {
        self.emit(stage, Detail::classify(error), value);
    }
    pub fn emit(self, stage: Stage, detail: Detail, value: u32) {
        #[cfg(target_os = "ios")]
        {
            unsafe extern "C" {
                fn fm_delivery_diagnostic(connection: u32, stage: u32, detail: u32, value: u32);
            }
            // SAFETY: the iOS host accepts copied scalar values synchronously.
            unsafe { fm_delivery_diagnostic(self.0, stage as u32, detail as u32, value) };
        }
        #[cfg(test)]
        EVENTS.with_borrow_mut(|log| log.push((self.0, stage, detail, value)));
        #[cfg(not(any(test, target_os = "ios")))]
        let _ = (self.0, stage, detail, value);
    }

    pub fn benchmark(
        self,
        detail: Detail,
        expected: u32,
        received: u32,
        elapsed: std::time::Duration,
    ) {
        #[cfg(target_os = "ios")]
        {
            unsafe extern "C" {
                fn fm_benchmark_diagnostic(
                    connection: u32,
                    stage: u32,
                    detail: u32,
                    expected: u32,
                    received: u32,
                    elapsed_us: u64,
                );
            }
            // SAFETY: no payload or pointers cross the synchronous scalar callback.
            unsafe {
                fm_benchmark_diagnostic(
                    self.0,
                    Stage::Benchmark as u32,
                    detail as u32,
                    expected,
                    received,
                    elapsed.as_micros() as u64,
                )
            };
        }
        #[cfg(test)]
        EVENTS.with_borrow_mut(|log| log.push((self.0, Stage::Benchmark, detail, received)));
        #[cfg(not(target_os = "ios"))]
        let _ = (Stage::Benchmark, detail, expected, received, elapsed);
    }

    // Unverified camera telemetry never updates authenticated delivery state.
    pub fn report(self, a: &Advisory) {
        let fields = [
            self.0,
            a.depth.unwrap_or_default(),
            a.retries.unwrap_or_default(),
            a.last_failure.unwrap_or_default(),
            a.wifi_joins.unwrap_or_default(),
            a.attempt.unwrap_or_default(),
        ];
        #[cfg(target_os = "ios")]
        {
            unsafe extern "C" {
                fn fm_camera_report(
                    connection: u32,
                    depth: u32,
                    retries: u32,
                    last_failure: u32,
                    wifi_joins: u32,
                    attempt: u32,
                );
            }
            let [id, depth, retries, failure, joins, attempt] = fields;
            // SAFETY: the iOS host accepts copied scalar values synchronously.
            unsafe { fm_camera_report(id, depth, retries, failure, joins, attempt) };
        }
        #[cfg(test)]
        REPORTS.with_borrow_mut(|log| log.push(fields));
        #[cfg(not(any(test, target_os = "ios")))]
        let _ = fields;
    }
}
