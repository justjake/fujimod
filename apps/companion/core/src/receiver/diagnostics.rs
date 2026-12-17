//! Project receiver stages into the shared connection history without wire payloads.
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
    Eof = 3,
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
                io::ErrorKind::UnexpectedEof => Self::Eof,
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
pub(super) struct Connection<'a>(u32, Option<&'a crate::Transfers>, Option<&'a dyn Fn()>);

#[cfg(test)]
thread_local! {
 pub(super) static EVENTS:std::cell::RefCell<Vec<(u32,Stage,Detail,u32)>>=const {std::cell::RefCell::new(Vec::new())};
 pub(super) static REPORTS:std::cell::RefCell<Vec<[u32;6]>>=const {std::cell::RefCell::new(Vec::new())};
}

impl<'a> Connection<'a> {
    pub fn id(self) -> u32 {
        self.0
    }
    pub fn listener(core: Option<&'a crate::Transfers>) -> Self {
        Self(0, core, None)
    }
    pub fn notify(mut self, refresh: &'a dyn Fn()) -> Self {
        self.2 = Some(refresh);
        self
    }
    fn record(self, event: &str, fields: &[(&str, i64)]) {
        if let Some(core) = self.1 {
            let mut monitor = core.monitor();
            if event == "camera.Report" {
                monitor.report = true;
            }
            let mut values =
                std::collections::BTreeMap::from([("connection".to_string(), i64::from(self.0))]);
            values.extend(
                fields
                    .iter()
                    .map(|(name, value)| (name.to_string(), *value)),
            );
            monitor.record(event, values);
        }
    }
    #[cfg(test)]
    pub fn accepted() -> Self {
        Self::new(None)
    }
    pub fn new(core: Option<&'a crate::Transfers>) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let mut id = NEXT.fetch_add(1, Ordering::Relaxed);
        while id == 0 {
            id = NEXT.fetch_add(1, Ordering::Relaxed);
        }
        let conn = Self(id, core, None);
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
        if self.1.is_some() {
            self.record(
                &format!("receiver.{stage:?}"),
                &[
                    ("stage", stage as i64),
                    ("detail", detail as i64),
                    ("value", value.into()),
                ],
            );
        }
        #[cfg(test)]
        EVENTS.with_borrow_mut(|log| log.push((self.0, stage, detail, value)));
        let Some(core) = self.1 else {
            return;
        };
        match detail {
            Detail::Started => (),
            Detail::Success => match stage {
                Stage::Accepted => core
                    .monitor()
                    .history("Incoming connection", format!("#{}", self.0)),
                Stage::Published => core.monitor().history("Saved to library", ""),
                Stage::FirstChunk => core
                    .monitor()
                    .history("First data", format!("{value} bytes")),
                Stage::LastChunk => core
                    .monitor()
                    .history("Photo received", format!("{value} bytes")),
                _ => (),
            },
            Detail::Stopped => core.monitor().history("Stopped", stage.label()),
            _ => core.monitor().failure(stage.label(), detail.label()),
        }
    }

    pub fn benchmark(
        self,
        detail: Detail,
        expected: u32,
        received: u32,
        elapsed: std::time::Duration,
    ) {
        let us = i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX);
        self.record(
            "receiver.Benchmark",
            &[
                ("stage", Stage::Benchmark as i64),
                ("detail", detail as i64),
                ("value", expected.into()),
                ("bytes", received.into()),
                ("elapsedUs", us),
                ("speed", i64::from(received) * 1000 / us.max(1)),
            ],
        );
        #[cfg(test)]
        EVENTS.with_borrow_mut(|log| log.push((self.0, Stage::Benchmark, detail, received)));
        if let Some(core) = self.1 {
            let mut monitor = core.monitor();
            match detail {
                Detail::Started => {
                    monitor.history(Stage::Benchmark.label(), format!("{expected} bytes"))
                }
                Detail::Success => {
                    monitor.contacted();
                    let speed = f64::from(received) / elapsed.as_secs_f64().max(0.000001) / 1000.;
                    monitor.history(
                        "Benchmark complete",
                        format!(
                            "{received} bytes in {} ms · {speed:.0} KB/s",
                            elapsed.as_millis()
                        ),
                    );
                }
                _ => monitor.failure(Stage::Benchmark.label(), detail.label()),
            }
        }
    }

    // A pre-authentication report cannot identify a peer or change queue progress.
    pub fn report(self, a: &Advisory) {
        let depth = a.depth.unwrap_or_default();
        let retries = a.retries.unwrap_or_default();
        let failure = a.last_failure.unwrap_or_default();
        let joins = a.wifi_joins.unwrap_or_default();
        let attempt = a.attempt.unwrap_or_default();
        self.record(
            "camera.Report",
            &[
                ("depth", depth.into()),
                ("retries", retries.into()),
                ("lastFailure", failure.into()),
                ("joins", joins.into()),
                ("attempt", attempt.into()),
            ],
        );
        if let Some(refresh) = self.2 {
            refresh();
        }
        #[cfg(test)]
        REPORTS.with_borrow_mut(|log| log.push([self.0, depth, retries, failure, joins, attempt]));
        if let Some(core) = self.1 {
            core.monitor().history("Camera report · unverified",
                format!("{depth} queued · {retries} retries · error {failure} · {joins} Wi-Fi joins · attempt {attempt}"));
        }
    }
}
impl Stage {
    fn label(self) -> &'static str {
        match self {
            Self::Accepted => "Connection",
            Self::ConfigureSocket => "Socket setup",
            Self::ReadNonce => "Camera handshake",
            Self::GenerateNonce => "Nonce generation",
            Self::SendProof => "Pairing proof",
            Self::ReadOffer => "Read offer",
            Self::VerifyOffer => "Authenticate camera",
            Self::ValidateMetadata => "Photo metadata",
            Self::Authenticated => "Authenticated",
            Self::OpenInbox => "Open inbox",
            Self::Resume => "Prepare file",
            Self::SendWant => "Request transfer",
            Self::ReadTransfer => "Receive data",
            Self::FirstChunk => "First data",
            Self::LastChunk => "Last data",
            Self::WriteChunk => "Write file",
            Self::FinalizeFile => "Finalize file",
            Self::Photos => "Photo library",
            Self::Published => "Saved",
            Self::RecordReceipt => "Record receipt",
            Self::Recorded => "Recorded",
            Self::Duplicate => "Duplicate",
            Self::SendStored => "Confirm duplicate",
            Self::SendReceipt => "Send receipt",
            Self::Replied => "Replied",
            Self::Bind => "Bind listener",
            Self::Poll => "Wait for connection",
            Self::Accept => "Accept connection",
            Self::ConfigureTransfer => "Configure transfer",
            Self::Advisory => "Camera report",
            Self::Benchmark => "RAM benchmark",
        }
    }
}
impl Detail {
    fn label(self) -> &'static str {
        match self {
            Self::Success => "Success",
            Self::Started => "Started",
            Self::Timeout => "Timed out",
            Self::Eof => "Connection closed",
            Self::IO => "Network error",
            Self::Entropy => "Randomness unavailable",
            Self::BadLength => "Invalid length",
            Self::Oversized => "Message too large",
            Self::Decode => "Unreadable message",
            Self::BadTag => "Pairing key mismatch or damaged message",
            Self::WrongFrame => "Unexpected message",
            Self::InvalidMetadata => "Invalid photo details",
            Self::TooManyAdvisories => "Too many updates",
            Self::InvalidDepth => "Invalid queue depth",
            Self::InvalidChunk => "Invalid chunk size",
            Self::InvalidJPEG => "Invalid JPEG",
            Self::Stopped => "Stopped",
            Self::RecordLimit => "Too many records",
            Self::Storage => "Storage error",
            Self::PhotosFailed => "Could not save photo",
            Self::MissingPreparation => "Missing publication record",
            Self::Encode => "Could not encode message",
            Self::InvalidPairing => "Invalid pairing",
        }
    }
}
