//! Single-pass files for the batch CLI. Adapters in apps can supply their own
//! asynchronous input and output via development::Development.
use super::{SEND_OBJECT, announce_raf, hex};
use crate::output::{Format, Probe};
use fujimod_ptp::{self as ptp, Session, StreamingTransport};
use futures_lite::io::AssertAsync;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

struct Input<'a> {
    file: File,
    hash: &'a mut Sha256,
}
impl Read for Input<'_> {
    fn read(&mut self, dst: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(dst)?;
        self.hash.update(&dst[..n]);
        Ok(n)
    }
}

pub(super) async fn upload<T: StreamingTransport>(
    session: &mut Session<T>,
    path: &Path,
    log: &mut impl FnMut(&str),
) -> Result<String, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let length = u32::try_from(size).map_err(|_| "RAF over 4 GiB")?;
    log(&format!("uploading {} ({length} bytes)", path.display()));
    let mut hash = Sha256::new();
    let mut source = AssertAsync::new(Input {
        file,
        hash: &mut hash,
    });
    announce_raf(session, length).await?;
    session
        .upload_from(SEND_OBJECT, &[], length, &mut source)
        .await
        .map_err(|e| e.to_string())?;
    Ok(hex(&hash.finalize()))
}

pub(super) struct Image {
    pub format: Format,
    pub name: String,
    pub bytes: usize,
    pub sha256: String,
    pub header: Vec<u8>,
    pub probe: Probe,
}

struct Sink {
    file: File,
    hash: Sha256,
    header: Vec<u8>,
    written: usize,
    probe: Probe,
}
impl ptp::ChunkSink for Sink {
    fn begin(&mut self, c: ptp::Container<usize>) -> ptp::Result<()> {
        if c.payload == 0 {
            return Err(ptp::Error::Protocol("empty converted image".into()));
        }
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> ptp::Result<()> {
        self.file
            .write_all(bytes)
            .map_err(|e| ptp::Error::Transport(e.to_string()))?;
        self.hash.update(bytes);
        self.written += bytes.len();
        self.probe.push(bytes);
        // Only the JPEG metadata reader needs a longer contiguous prefix.
        if self.header.first().is_none_or(|byte| *byte == 0xff) {
            let room = (1 << 20) - self.header.len();
            self.header
                .extend_from_slice(&bytes[..bytes.len().min(room)]);
        }
        Ok(())
    }
}

pub(super) async fn save<T: StreamingTransport>(
    session: &mut Session<T>,
    handle: u32,
    directory: &Path,
    id: &str,
    requested: Format,
) -> Result<Image, String> {
    let partial = directory.join(format!("{id}.partial"));
    let mut sink = Sink {
        file: File::create(&partial).map_err(|e| e.to_string())?,
        hash: Sha256::new(),
        header: Vec::new(),
        written: 0,
        probe: Probe::default(),
    };
    session
        .download_to(ptp::GET_OBJECT, &[handle], &mut sink)
        .await
        .map_err(|e| e.to_string())?;
    sink.file.sync_all().map_err(|e| e.to_string())?;
    drop(sink.file);
    let format = sink
        .probe
        .format()
        .map_err(|error| format!("{error}. Kept {} and the camera result", partial.display()))?;
    let suffix = if format == requested { "" } else { ".fallback" };
    let name = format!("{id}{suffix}.{}", format.extension());
    std::fs::rename(partial, directory.join(&name)).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    File::open(directory)
        .and_then(|dir| dir.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(Image {
        name,
        format,
        bytes: sink.written,
        sha256: hex(&sink.hash.finalize()),
        header: sink.header,
        probe: sink.probe,
    })
}
