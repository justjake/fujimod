use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub name: String,
    /// Expanded settings bytes for format-specific consumers.
    pub data: Vec<u8>,
    /// Exact received bytes, excluding framing and terminal transport checksum.
    pub wire_data: Vec<u8>,
    pub format: TransferFormat,
    /// FILE_INFORMATION size from download (expanded length on compressed bodies).
    pub reported_size: usize,
    pub transport_checksum: u16,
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
        self.backup_settings_with_format(None).await
    }
    /// Supply a known format to reject a damaged compression header instead of
    /// using detection. `None` detects the RFC 1950 zlib header.
    pub async fn backup_settings_with_format(
        &mut self,
        format: Option<TransferFormat>,
    ) -> Result<Backup, Error> {
        let result = self.backup_inner(format).await;
        if result.is_err() {
            let _ = self
                .gatt
                .write(FujiBle::FILE_TRANSFER_RESULT, &[0, 0])
                .await;
        }
        result
    }
    async fn backup_inner(&self, format: Option<TransferFormat>) -> Result<Backup, Error> {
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
                    let payload = decode_payload(&data, Some(size), format, self.payload_limits())?;
                    let name = text(&info[..40])?;
                    self.gatt
                        .write(FujiBle::FILE_TRANSFER_RESULT, &[3, 0])
                        .await?;
                    return Ok(Backup {
                        name,
                        transport_checksum: checksum(&data),
                        data: payload.data,
                        wire_data: data,
                        format: payload.format,
                        reported_size: size,
                    });
                }
                other => return Err(Error::State(other)),
            }
        }
        Err(Error::Limit)
    }
    fn payload_limits(&self) -> PayloadLimits {
        PayloadLimits {
            wire_bytes: self.options.max_file_size,
            expanded_bytes: self.options.max_expanded_size,
        }
    }
    /// Restore a downloaded backup unchanged, preserving the original compression
    /// bytes. Validate both representations and checksum before any GATT writes.
    pub async fn restore_backup(&mut self, backup: &Backup) -> Result<(), Error> {
        if checksum(&backup.wire_data) != backup.transport_checksum {
            return Err(Error::Checksum);
        }
        let decoded = decode_payload(
            &backup.wire_data,
            Some(backup.reported_size),
            Some(backup.format),
            self.payload_limits(),
        )?;
        if decoded.data != backup.data {
            return Err(Error::Malformed("backup representations disagree"));
        }
        self.upload_settings_wire(&backup.wire_data).await
    }
    /// Encode an expanded settings file in the explicitly selected wire format.
    /// The caller validates the body/firmware identity and settings-file checksum.
    pub async fn restore_with_format(
        &mut self,
        data: &[u8],
        format: TransferFormat,
    ) -> Result<(), Error> {
        let wire = encode_payload(data, format, self.payload_limits())?;
        self.upload_settings_wire(&wire).await
    }
    /// Upload exact wire bytes from this body/firmware. For a compressed backup,
    /// pass zlib bytes, not its expanded settings. Prefer `restore_backup` for an
    /// unchanged download. Success means transfer accepted, not settings read-back.
    pub async fn restore_settings(&mut self, data: &[u8]) -> Result<(), Error> {
        decode_payload(data, None, None, self.payload_limits())?;
        self.upload_settings_wire(data).await
    }
    async fn upload_settings_wire(&mut self, data: &[u8]) -> Result<(), Error> {
        if data.len() > self.options.max_file_size || data.len() > u32::MAX as usize {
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
            let result_code = if matches!(result, Err(Error::State(0))) {
                [0, 0]
            } else {
                [2, 0]
            };
            let _ = self
                .gatt
                .write(FujiBle::FILE_TRANSFER_RESULT, &result_code)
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
