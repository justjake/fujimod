//! Bounded resized JPEG delivery using the existing XApp transfer setup.
use super::*;

#[derive(Debug, Clone, Copy)]
pub struct ResizedOptions {
    /// Camera-specific D22E value selected by the caller.
    pub rate: u16,
    pub max_bytes: u32,
    pub part_bytes: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResizedProgress {
    /// JPEG bytes delivered, excluding any bytes following EOI.
    pub bytes: u32,
    /// An application limit, not a camera-reported output size.
    pub limit: u32,
}
/// Unpublished resized output. Drop must discard unfinished output. Only finish
/// publishes it; cleanup of transfer properties succeeds before finish is called.
/// Keep resized output separate from original-photo receipts and resume files.
pub trait ResizedSink {
    type Output;
    fn write(&mut self, bytes: &[u8]) -> Result<()>;
    fn finish(self, bytes: u32) -> Result<Self::Output>;
}

/// Download one XApp resized JPEG without a whole-image allocation. `open` sees
/// ObjectInfo (whose size may describe the original). `notify` may cancel before
/// setup, before each partial request and after the final data chunk. Each PTP
/// transaction finishes before cancellation is observed; adapters own deadlines.
/// On errors/cancellation the unfinished sink is dropped and properties reset.
/// Dropping this future cannot run asynchronous cleanup: use finish_download on
/// a usable session or reconnect. Resized streams do not support offset resume.
pub async fn download_resized_to<T: Transport, S: ResizedSink>(
    s: &mut Session<T>,
    handle: u32,
    options: ResizedOptions,
    open: impl FnOnce(&ObjectInfo) -> Result<S>,
    mut notify: impl FnMut(ResizedProgress) -> bool,
) -> Result<S::Output> {
    if options.part_bytes == 0 || options.part_bytes > 0x10_0000 || options.max_bytes < 4 {
        return Err(Error::Protocol("invalid resized transfer limits".into()));
    }
    let progress = |bytes| ResizedProgress {
        bytes,
        limit: options.max_bytes,
    };
    if !notify(progress(0)) {
        return Err(Error::Canceled);
    }
    let info = prepare_download(
        s,
        Profile::XApp,
        handle,
        TransferSize::Resized { rate: options.rate },
    )
    .await?;
    let result = async {
        let mut sink = open(&info)?;
        let mut parser = Jpeg::default();
        let mut offset = 0;
        loop {
            if !notify(progress(offset)) {
                return Err(Error::Canceled);
            }
            let request = options.part_bytes.min(options.max_bytes - offset);
            if request == 0 {
                return Err(Error::Protocol("resized JPEG exceeds byte limit".into()));
            }
            let reply = s
                .call(
                    fujimod_ptp::GET_PARTIAL_OBJECT,
                    &[handle, offset, request],
                    None,
                )
                .await?;
            if reply.data.is_empty() || reply.data.len() > request as usize {
                return Err(Error::Protocol(
                    "invalid resized partial response length".into(),
                ));
            }
            let end = parser.feed(&reply.data)?;
            let bytes = &reply.data[..end.unwrap_or(reply.data.len())];
            sink.write(bytes)?;
            offset += bytes.len() as u32;
            if end.is_some() {
                if !notify(progress(offset)) {
                    return Err(Error::Canceled);
                }
                return Ok((sink, offset));
            }
        }
    }
    .await;
    let cleanup = finish_download(s, Profile::XApp).await;
    let (sink, bytes) = with_cleanup(result, cleanup)?;
    sink.finish(bytes)
}

pub(super) struct Buffered(pub Vec<u8>);
impl ResizedSink for Buffered {
    type Output = Vec<u8>;
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.0.extend_from_slice(bytes);
        Ok(())
    }
    fn finish(self, _: u32) -> Result<Self::Output> {
        Ok(self.0)
    }
}

#[derive(Default)]
enum State {
    #[default]
    Start,
    Soi,
    Prefix,
    Marker(bool),
    High {
        marker: u8,
        scan: bool,
    },
    Low {
        high: u8,
        marker: u8,
        scan: bool,
    },
    Skip {
        remaining: u16,
        scan: bool,
    },
    Scan,
    End,
}
#[derive(Default)]
pub(super) struct Jpeg {
    state: State,
}
impl Jpeg {
    /// Return the first EOI boundary within this chunk. Constant retained state,
    /// linear total work, including one-byte packets and long marker segments.
    pub(super) fn feed(&mut self, bytes: &[u8]) -> Result<Option<usize>> {
        for (index, &byte) in bytes.iter().enumerate() {
            self.state = match self.state {
                State::Start if byte == 0xff => State::Soi,
                State::Soi if byte == 0xd8 => State::Prefix,
                State::Prefix if byte == 0xff => State::Marker(false),
                State::Scan if byte == 0xff => State::Marker(true),
                State::Scan => State::Scan,
                State::Marker(scan) => match byte {
                    0xff => State::Marker(scan),
                    0 if scan => State::Scan,
                    0xd0..=0xd7 if scan => State::Scan,
                    0xd9 => {
                        self.state = State::End;
                        return Ok(Some(index + 1));
                    }
                    0 | 0xd8 => return Err(Error::Protocol("invalid JPEG marker sequence".into())),
                    1 => {
                        if scan {
                            State::Scan
                        } else {
                            State::Prefix
                        }
                    }
                    marker => State::High { marker, scan },
                },
                State::High { marker, scan } => State::Low {
                    high: byte,
                    marker,
                    scan,
                },
                State::Low { high, marker, scan } => {
                    let length = u16::from_be_bytes([high, byte]);
                    if length < 2 {
                        return Err(Error::Protocol("invalid JPEG segment length".into()));
                    }
                    let scan = marker == 0xda || (scan && marker == 0xdc);
                    if length == 2 {
                        if scan { State::Scan } else { State::Prefix }
                    } else {
                        State::Skip {
                            remaining: length - 2,
                            scan,
                        }
                    }
                }
                State::Skip { remaining: 1, scan } => {
                    if scan {
                        State::Scan
                    } else {
                        State::Prefix
                    }
                }
                State::Skip { remaining, scan } => State::Skip {
                    remaining: remaining - 1,
                    scan,
                },
                State::End => return Ok(Some(0)),
                _ => return Err(Error::Protocol("invalid JPEG marker".into())),
            };
        }
        Ok(None)
    }
}
