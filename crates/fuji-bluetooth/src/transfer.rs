use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub name: String,
    pub data: Vec<u8>,
}
#[derive(Debug, Clone, Copy)]
pub struct FileChunk<'a> {
    pub sequence: u16,
    pub payload: &'a [u8],
}
impl<'a> FileChunk<'a> {
    pub fn parse(raw: &'a [u8]) -> Result<Self, Error> {
        if raw.len() < 6 {
            return Err(Error::Malformed("chunk header"));
        }
        let length = u32::from_le_bytes(raw[2..6].try_into().unwrap()) as usize;
        let end = 6usize.checked_add(length).ok_or(Error::Limit)?;
        let payload = raw.get(6..end).ok_or(Error::Malformed("chunk length"))?;
        // Some profiles append a two-byte transport trailer.
        if raw.len() != end && raw.len() != end + 2 {
            return Err(Error::Malformed("chunk trailing data"));
        }
        Ok(Self {
            sequence: word(raw)?,
            payload,
        })
    }
}
pub fn checksum(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |sum, &b| sum.wrapping_add(b as u16))
}
/// Standard XApp upload framing: 120-byte pieces, terminal checksum in body and trailer.
pub fn restore_frames(data: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    if data.is_empty() {
        return Err(Error::Invalid("empty restore"));
    }
    let count = data.len().div_ceil(120);
    if count > 65535 {
        return Err(Error::Limit);
    }
    let sum = checksum(data).to_le_bytes();
    Ok(data
        .chunks(120)
        .enumerate()
        .map(|(i, piece)| {
            let last = i + 1 == count;
            let seq = if last { u16::MAX } else { i as u16 };
            let mut frame = Vec::with_capacity(130);
            frame.extend(seq.to_le_bytes());
            frame.extend(((piece.len() + if last { 2 } else { 0 }) as u32).to_le_bytes());
            frame.extend(piece);
            if last {
                frame.extend(sum);
                frame.extend(sum);
            } else {
                frame.extend([0, 0]);
            }
            frame
        })
        .collect())
}
impl<G: GattClient> Camera<G> {
    async fn transfer_prepare(&self, request: Uuid, state: Uuid) -> Result<(), Error> {
        self.require(&[
            request,
            state,
            FujiBle::FILE_PARTIAL_SIZE,
            FujiBle::FILE_INDEX,
            FujiBle::FILE_INFORMATION,
            FujiBle::FILE_PARTIAL_DATA,
            FujiBle::FILE_TRANSACTION_STATE,
            FujiBle::FILE_TRANSFER_RESULT,
        ])
        .await?;
        self.gatt.subscribe(state, true).await?;
        self.gatt
            .subscribe(FujiBle::FILE_TRANSACTION_STATE, false)
            .await?;
        self.drain(state).await?;
        self.drain(FujiBle::FILE_TRANSACTION_STATE).await?;
        self.gatt.write(request, &[1, 0]).await?;
        if word(&self.value(state).await?)? != 1 {
            return Err(Error::Busy);
        }
        self.gatt
            .write(FujiBle::FILE_PARTIAL_SIZE, &120u32.to_le_bytes())
            .await?;
        self.gatt
            .write(FujiBle::FILE_INDEX, &0u32.to_le_bytes())
            .await?;
        Ok(())
    }
    /// Download settings; a terminal checksum and consistent file size are mandatory.
    pub async fn backup_settings(&mut self) -> Result<Backup, Error> {
        let result = self.backup_inner().await;
        if result.is_err() {
            let _ = self
                .gatt
                .write(FujiBle::FILE_TRANSFER_RESULT, &[0, 0])
                .await;
        }
        result
    }
    async fn backup_inner(&self) -> Result<Backup, Error> {
        self.transfer_prepare(FujiBle::BACKUP_REQUEST, FujiBle::BACKUP_STATE)
            .await?;
        let mut data = Vec::new();
        let mut next = 0u16;
        let mut terminal = false;
        for _ in 0..self.options.max_events {
            let state = word(&self.value(FujiBle::FILE_TRANSACTION_STATE).await?)?;
            match state {
                1 | 2 => {
                    if terminal {
                        return Err(Error::Malformed("chunk after terminal"));
                    }
                    let raw = self.gatt.read(FujiBle::FILE_PARTIAL_DATA).await?;
                    let chunk = FileChunk::parse(&raw)?;
                    if chunk.sequence != u16::MAX && chunk.sequence != next {
                        return Err(Error::Malformed("chunk sequence"));
                    }
                    let payload = if chunk.sequence == u16::MAX {
                        terminal = true;
                        if chunk.payload.len() < 2 {
                            return Err(Error::Malformed("missing checksum"));
                        }
                        &chunk.payload[..chunk.payload.len() - 2]
                    } else {
                        next = next.checked_add(1).ok_or(Error::Limit)?;
                        chunk.payload
                    };
                    if payload.is_empty() && !terminal {
                        return Err(Error::Malformed("empty intermediate chunk"));
                    }
                    if data.len().checked_add(payload.len()).ok_or(Error::Limit)?
                        > self.options.max_file_size
                    {
                        return Err(Error::Limit);
                    }
                    data.extend(payload);
                    if terminal
                        && checksum(&data) != word(&chunk.payload[chunk.payload.len() - 2..])?
                    {
                        return Err(Error::Checksum);
                    }
                }
                3 => {
                    if !terminal {
                        return Err(Error::Malformed("completion without terminal chunk"));
                    }
                    let info = self.gatt.read(FujiBle::FILE_INFORMATION).await?;
                    if info.len() != 44 {
                        return Err(Error::Malformed("file information"));
                    }
                    let size = u32::from_le_bytes(info[40..44].try_into().unwrap()) as usize;
                    if size != data.len() {
                        return Err(Error::Malformed("file size mismatch"));
                    }
                    let name = text(&info[..40])?;
                    self.gatt
                        .write(FujiBle::FILE_TRANSFER_RESULT, &[3, 0])
                        .await?;
                    return Ok(Backup { name, data });
                }
                other => return Err(Error::State(other)),
            }
        }
        Err(Error::Limit)
    }
    /// Restore an opaque backup from this body/firmware. Success means transfer accepted;
    /// application-level setting verification is the caller's responsibility.
    pub async fn restore_settings(&mut self, data: &[u8]) -> Result<(), Error> {
        if data.len() > self.options.max_file_size {
            return Err(Error::Limit);
        }
        let frames = restore_frames(data)?;
        if frames
            .iter()
            .any(|f| f.len() > self.gatt.maximum_write_len())
            || self.gatt.maximum_write_len() < 44
        {
            return Err(Error::Invalid("GATT maximum write length"));
        }
        let result = self.restore_inner(data, &frames).await;
        if result.is_err() {
            let _ = self
                .gatt
                .write(FujiBle::FILE_TRANSFER_RESULT, &[2, 0])
                .await;
        }
        result
    }
    async fn restore_inner(&self, data: &[u8], frames: &[Vec<u8>]) -> Result<(), Error> {
        self.transfer_prepare(RESTORE_REQUEST, RESTORE_STATE)
            .await?;
        let mut info = [0u8; 44];
        info[..10].copy_from_slice(b"backup.dat");
        info[40..].copy_from_slice(&(data.len() as u32).to_le_bytes());
        self.gatt.write(FujiBle::FILE_INFORMATION, &info).await?;
        let state = word(&self.value(FujiBle::FILE_TRANSACTION_STATE).await?)?;
        if state != 1 {
            return Err(Error::State(state));
        }
        for (index, frame) in frames.iter().enumerate() {
            self.gatt.write(FujiBle::FILE_PARTIAL_DATA, frame).await?;
            let state = word(&self.value(FujiBle::FILE_TRANSACTION_STATE).await?)?;
            let expected = if index + 1 == frames.len() { 3 } else { 2 };
            if state != expected {
                return Err(Error::State(state));
            }
        }
        self.gatt
            .write(FujiBle::FILE_TRANSFER_RESULT, &[3, 0])
            .await
    }
}
