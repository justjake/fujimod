//! GFX100S 2.13 body stabilizer startup on the XP4 SPI2 byte interface.
mod firmware;
mod operating;
mod secondary;
#[cfg(test)]
mod tests;
mod upload;
pub use firmware::{BoardConfig, Config};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
const CHECKPOINT: &str = "gfx100s-bis-spi2/1";
use crate::spi::Input;
use fujimod_emulator_devices::checkpoint::Checkpoint;
use serde_json::{Value, json};
use upload::{Disposition, Receiver, Spec};

const VERSION: u32 = 0x14 << 6;
const BANK_TYPE: u32 = 0xc0 << 6;
const ACK: u32 = 0x0800_8000;
const BUSY: u32 = 1 << 20;
// Type 0x181, parameter 0x000F: task 2 selects group 7 with the low bit set.
const CAPTURE_GROUP7: u32 = 0x000f_6040;
const PAGE_SHIFT: u32 = 11;
const PAGE: usize = 1 << PAGE_SHIFT;
const BANK_BYTES: usize = 8 * PAGE;
const FRAME: usize = PAGE + 3;

fn checked_word(fields: u32) -> u32 {
    let sum: u32 = [27, 22, 17, 12, 7]
        .iter()
        .map(|shift| (fields >> shift) & 31)
        .sum();
    let check = (sum + ((fields >> 6) & 1)) & 31;
    (fields & !63) | (check << 1)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum Bank {
    Packaged,
    Retained,
    Both,
}
impl Bank {
    fn pages(self) -> u16 {
        if matches!(self, Self::Both) { 16 } else { 8 }
    }
    fn descriptor(self) -> u32 {
        let fields = (1 << 15) | (PAGE_SHIFT << 11) | u32::from(self.pages());
        checked_word((fields << 16) | BANK_TYPE)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum Command {
    Version,
    Bank(Bank),
    Shutdown,
    Operating(operating::Request),
    Describe(Spec),
    Start(Spec),
    CaptureGroup7,
}
impl Command {
    fn parse(fields: u32) -> Option<Self> {
        match fields {
            VERSION => Some(Self::Version),
            CAPTURE_GROUP7 => Some(Self::CaptureGroup7),
            0x0004_3000 => Some(Self::Bank(Bank::Retained)),
            0x0008_3000 => Some(Self::Bank(Bank::Packaged)),
            0x0001_3000 => Some(Self::Bank(Bank::Both)),
            0x0008_20c0 => Some(Self::Shutdown),
            _ => Spec::decode(fields)
                .map(Self::Describe)
                .or_else(|| operating::Request::parse(fields).map(Self::Operating)),
        }
    }
    fn kind(self) -> u32 {
        match self {
            Self::Version => VERSION,
            Self::CaptureGroup7 => CAPTURE_GROUP7 & 0xffc0,
            Self::Bank(_) => BANK_TYPE,
            Self::Shutdown => 0x20c0,
            Self::Operating(request) => request.kind(),
            Self::Describe(_) => upload::DESCRIBE,
            Self::Start(_) => upload::START,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum Phase {
    Request,
    ShutdownStopped,
    Compare {
        at: u64,
        cmd: Command,
    },
    Status {
        cmd: Command,
        busy: bool,
    },
    Data(Command),
    DataAck(Command),
    PreparePage {
        at: Option<u64>,
        bank: Bank,
        index: u16,
    },
    Bulk {
        bank: Bank,
        index: u16,
    },
    FinishBank {
        at: Option<u64>,
    },
    PrepareUpload {
        at: Option<u64>,
    },
    ReceivingUpload,
    ApplyUpload {
        at: Option<u64>,
    },
    UploadStopped(Disposition),
    FrameError {
        at: u64,
        code: u32,
    },
    Resync,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Timing {
    pub compare: u64,
    pub worker: Option<u64>,
    pub bank_worker: Option<u64>,
    pub page_worker: Option<u64>,
    pub error: u64,
}

pub struct Stabilizer {
    packaged: Vec<u8>,
    retained: Vec<u8>,
    bank_identity: [u8; 32],
    retained_sha256: String,
    timing: Timing,
    page_tx: Vec<u8>,
    state: State,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    completed_at: Option<u64>,
    #[serde(default)]
    previous_type: Option<u32>,
    #[serde(default)]
    secondary: Option<u16>,
    #[serde(default)]
    secondary_requested: Option<u64>,
    #[serde(default)]
    operating_readback: operating::Readback,
    #[serde(default)]
    link: Option<secondary::Link>,
    #[serde(default)]
    forward_on_ack: Option<operating::Request>,
    sequence: u8,
    upload: Option<Receiver>,
    phase: Phase,
    word_rx: [u8; 4],
    page_request: [u8; 2],
    position: usize,
    last_tick: Option<u64>,
    worker_commit: Option<u64>,
    // None until the original final type acknowledgement would commit selection [7, 1].
    #[serde(default)]
    group7_sample: Option<[u32; 2]>,
}

fn deadline(tick: u64, delay: Option<u64>) -> Result<Option<u64>, String> {
    delay
        .map(|d| {
            tick.checked_add(d)
                .ok_or_else(|| "completion time overflow".into())
        })
        .transpose()
}

impl Stabilizer {
    fn new(packaged: &[u8], retained: &[u8], timing: Timing) -> Result<Self, String> {
        if packaged.len() != BANK_BYTES || retained.len() != BANK_BYTES {
            return Err("parameter windows must each contain exactly 16 KiB".into());
        }
        let bank_identity = Sha256::new()
            .chain_update(packaged)
            .chain_update(retained)
            .finalize()
            .into();
        Ok(Self {
            packaged: packaged.to_vec(),
            retained: retained.to_vec(),
            timing,
            bank_identity,
            retained_sha256: format!("{:x}", Sha256::digest(retained)),
            page_tx: Vec::new(),
            state: State {
                completed_at: None,
                previous_type: None,
                secondary: None,
                secondary_requested: None,
                operating_readback: operating::Readback::default(),
                link: None,
                forward_on_ack: None,
                sequence: 0,
                upload: None,
                phase: Phase::Request,
                word_rx: [0; 4],
                page_request: [0; 2],
                position: 0,
                last_tick: None,
                worker_commit: None,
                group7_sample: None,
            },
        })
    }

    fn busy_at(&self, tick: u64) -> bool {
        self.state.completed_at.is_none_or(|at| tick < at)
    }

    fn phase_at(&self, tick: u64) -> Result<Phase, String> {
        if self.state.worker_commit.is_some_and(|commit| tick < commit) {
            return Err("sample precedes committed upload work".into());
        }
        if self.state.position != 0 {
            return Ok(self.state.phase);
        }
        match self.state.phase {
            Phase::Compare { at, cmd } if tick >= at => Ok(Phase::Status {
                cmd,
                busy: matches!(cmd, Command::Shutdown) || self.busy_at(at),
            }),
            Phase::Compare { .. } => Err("no acknowledged transmit word armed yet".into()),
            Phase::PreparePage {
                at: Some(at),
                bank,
                index,
            } if tick >= at => Ok(Phase::Bulk { bank, index }),
            Phase::FinishBank { at: Some(at) } if tick >= at => Ok(Phase::Request),
            Phase::PreparePage { .. } | Phase::FinishBank { .. } => {
                Err("bank worker has not armed a transfer".into())
            }
            Phase::PrepareUpload { at: Some(at) } if tick >= at => Ok(Phase::ReceivingUpload),
            Phase::PrepareUpload { .. } | Phase::ApplyUpload { .. } => {
                Err("upload worker has not armed a transfer".into())
            }
            Phase::ShutdownStopped => Err("shutdown suffix beyond qualified acknowledgement".into()),
            Phase::UploadStopped(reason) => {
                Err(format!("upload has no next armed transfer: {reason:?}"))
            }
            Phase::FrameError { at, .. } if tick >= at => Ok(Phase::Resync),
            phase => Ok(phase),
        }
    }

    fn armed_word(&self, phase: Phase) -> Result<u32, String> {
        Ok(match phase {
            Phase::Request => 0,
            Phase::Status { cmd, busy } => {
                let prior_sequence = if self.previous_type(cmd).is_some() {
                    (u32::from(self.state.sequence.wrapping_sub(1) & 7)) << 24
                } else {
                    0
                };
                checked_word(ACK | prior_sequence | cmd.kind() | if busy { BUSY } else { 0 })
            }
            Phase::Data(Command::Operating(request)) => {
                checked_word(request.response(
                    self.state.operating_readback,
                    self.state.secondary,
                    self.state.group7_sample,
                )?)
            }
            Phase::Data(Command::Shutdown) => checked_word(0x0008_20c0),
            Phase::Data(Command::CaptureGroup7) => checked_word(CAPTURE_GROUP7),
            Phase::Data(Command::Version) => checked_word(
                (u32::from(u16::from_be_bytes([self.retained[0], self.retained[1]])) << 16)
                    | VERSION,
            ),
            Phase::Data(Command::Bank(bank)) => bank.descriptor(),
            Phase::Data(Command::Describe(spec)) => checked_word(spec.fields()),
            Phase::Data(Command::Start(_)) => checked_word(upload::START),
            Phase::DataAck(_) => checked_word(ACK | (u32::from(self.state.sequence) << 24)),
            Phase::FrameError { code, .. } => checked_word(ACK | (code << 16)),
            Phase::Resync => 0xc33ca55a,
            _ => return Err("no ordinary word at this boundary".into()),
        })
    }

    fn schedule_command(&mut self, cmd: Command, tick: u64) -> Result<Phase, String> {
        let at = tick
            .checked_add(self.timing.compare)
            .ok_or("compare time overflow")?;
        if matches!(cmd, Command::Operating(operating::Request::SecondaryRead))
            && let Some(link) = self.state.link.as_mut()
        {
            link.request_read(tick)?;
        }
        self.state.secondary = None;
        self.state.secondary_requested =
            matches!(cmd, Command::Operating(operating::Request::SecondaryRead)).then_some(tick);
        self.state.previous_type = None;
        let delay = if matches!(cmd, Command::Operating(operating::Request::SecondaryRead)) {
            None
        } else if matches!(cmd, Command::Bank(_)) {
            self.timing.bank_worker
        } else {
            self.timing.worker
        };
        self.state.completed_at = deadline(tick, delay)?;
        Ok(Phase::Compare { at, cmd })
    }

    fn previous_type(&self, cmd: Command) -> Option<u32> {
        // A pre-extension checkpoint of the overlapping upload START has this implicit predecessor.
        self.state
            .previous_type
            .or(if matches!(cmd, Command::Start(_)) {
                Some(upload::DESCRIBE)
            } else {
                None
            })
    }

    fn attach_reset_disabled_secondary(&mut self) {
        self.state.link = Some(secondary::Link::default());
    }

    fn forward(&mut self, cmd: Command, tick: u64) -> Result<(), String> {
        if let (Some(link), Command::Operating(request)) = (self.state.link.as_mut(), cmd) {
            link.acknowledge(request, tick)?;
        }
        Ok(())
    }

    /// Request identity for the connected secondary producer. Byte completion times are unique on this port.
    pub fn pending_secondary_read(&self) -> Option<u64> {
        self.state.secondary_requested
    }

    /// The inter-controller producer calls this after its successful read has completed.
    /// A missing completion leaves BUSY asserted. Old and duplicate completions cannot release a new request.
    pub fn complete_secondary_read(
        &mut self,
        request: u64,
        tick: u64,
        result: u16,
    ) -> Result<(), String> {
        if self.state.link.is_some()
            || self.pending_secondary_read() != Some(request)
            || tick < request
            || self.state.last_tick.is_none_or(|last| tick < last)
        {
            return Err("No matching pending GFX100S secondary read at this time".into());
        }
        self.state.secondary_requested = None;
        self.state.secondary = Some(result);
        self.state.completed_at = Some(tick);
        Ok(())
    }

    // An independent worker can complete after the last SPI clock, including on an idle bus.
    fn service_until(&mut self, tick: u64) {
        if let Some(link) = self.state.link.as_mut() {
            while link.deadline().is_some_and(|due| due <= tick) {
                if let Some((request, at, value)) = link.transfer() {
                    // The active read identity is also held by its queued inner command.
                    if self.state.secondary_requested == Some(request) {
                        self.state.secondary_requested = None;
                        self.state.completed_at = Some(at);
                        self.state.secondary = Some(value);
                    }
                }
            }
        }
        if let Phase::ApplyUpload { at: Some(at) } = self.state.phase {
            if tick >= at {
                self.state.worker_commit = Some(at);
                self.state.phase = match self.state.upload.as_mut().expect("active upload").finish()
                {
                    Disposition::More => Phase::ReceivingUpload,
                    Disposition::Complete | Disposition::EarlyTerminal => Phase::Request,
                    reason => Phase::UploadStopped(reason),
                };
            }
        }
    }
    fn next_word(&mut self, phase: Phase, word: u32, tick: u64) -> Result<Phase, String> {
        let fields = word & !63;
        if matches!(phase, Phase::Request) {
            let cmd = Command::parse(fields)
                .ok_or_else(|| format!("unqualified ordinary request {word:08x}"))?;
            if word != checked_word(word) {
                let code = if word & 1 == 1 { 1 } else { 2 };
                let at = tick
                    .checked_add(self.timing.error)
                    .ok_or("error timer overflow")?;
                return Ok(Phase::FrameError { code, at });
            }
            return self.schedule_command(cmd, tick);
        }
        if word != checked_word(word) {
            return Err("invalid ordinary word checksum or reserved bit".into());
        }
        match phase {
            Phase::Status { cmd, busy }
                if fields
                    == (ACK
                        | self.previous_type(cmd).unwrap_or(BUSY)
                        | (u32::from(self.state.sequence) << 24)) =>
            {
                if let Some(prior) = self.state.forward_on_ack {
                    self.forward(Command::Operating(prior), tick)?;
                    self.state.forward_on_ack = None;
                }
                Ok(if busy {
                    Phase::Status {
                        cmd,
                        busy: self.busy_at(tick),
                    }
                } else {
                    Phase::Data(cmd)
                })
            }
            Phase::Data(cmd) if fields != 0 => {
                // The camera may send a new command while shifting out the preceding typed response.
                let following = match cmd {
                    Command::Describe(spec) if fields == upload::START => Command::Start(spec),
                    Command::Operating(operating::Request::Axis(1)) if fields == CAPTURE_GROUP7 => {
                        Command::CaptureGroup7
                    }
                    Command::Operating(_) | Command::Version => operating::Request::parse(fields)
                        .filter(|request| {
                            !matches!(request, operating::Request::Group7(_))
                                || matches!(
                                    cmd,
                                    Command::Operating(
                                        operating::Request::Axis(1)
                                            | operating::Request::Set(0x0000_3fc0)
                                    )
                                )
                        })
                        .map(Command::Operating)
                        .ok_or("unqualified overlapping operating command")?,
                    _ => return Err("unqualified overlapping command".into()),
                };
                let next = self.schedule_command(following, tick)?;
                self.state.previous_type = Some(cmd.kind());
                if let Command::Operating(request) = cmd {
                    self.state.forward_on_ack = Some(request);
                }
                self.state.sequence = (self.state.sequence + 1) & 7;
                Ok(next)
            }
            Phase::Data(cmd) if fields == 0 => Ok(Phase::DataAck(cmd)),
            Phase::DataAck(cmd) if fields == ACK | cmd.kind() => {
                self.forward(cmd, tick)?;
                let phase = match cmd {
                    Command::Version | Command::Operating(_) => Phase::Request,
                    Command::CaptureGroup7 => {
                        // The matching final ACK offers original task-1 mail 0x11B8.
                        self.state.group7_sample =
                            Some(self.state.operating_readback.sample_group7());
                        Phase::Request
                    }
                    Command::Start(spec) => {
                        if self.state.upload.is_some() {
                            return Err("subsequent upload initialization unqualified".into());
                        }
                        let at = deadline(tick, self.timing.page_worker)?;
                        self.state.upload = Some(Receiver::new(spec));
                        Phase::PrepareUpload { at }
                    }
                    Command::Describe(_) => {
                        return Err("descriptor requires a qualified following command".into());
                    }
                    Command::Bank(bank) => Phase::PreparePage {
                        at: deadline(tick, self.timing.page_worker)?,
                        bank,
                        index: 0,
                    },
                    Command::Shutdown => Phase::ShutdownStopped,
                };
                self.state.sequence = (self.state.sequence + 1) & 7;
                self.state.previous_type = None;
                Ok(phase)
            }
            _ => Err(format!("unqualified {phase:?} word {word:08x}")),
        }
    }

    fn arm_page(&mut self, bank: Bank, index: u16) {
        // The terminal FFFF reply uses page zero of the first selected window.
        let page = if index == 0xffff {
            0
        } else {
            usize::from(index)
        };
        let bytes = match bank {
            Bank::Retained => &self.retained,
            Bank::Both if page >= 8 => &self.retained,
            Bank::Packaged | Bank::Both => &self.packaged,
        };
        let offset = (page % 8) * PAGE;
        self.page_tx.clear();
        self.page_tx.extend_from_slice(&index.to_be_bytes());
        self.page_tx
            .extend_from_slice(&bytes[offset..offset + PAGE]);
        let sum = self.page_tx.iter().fold(0u8, |sum, v| sum.wrapping_add(*v));
        self.page_tx.push(sum);
    }

    fn shift_page(&mut self, bank: Bank, index: u16, tx: u8, tick: u64) -> Result<u8, String> {
        if self.state.position == 0 {
            self.arm_page(bank, index);
        }
        let rx = self.page_tx[self.state.position];
        if self.state.position < 2 {
            self.state.page_request[self.state.position] = tx;
        }
        if self.state.position + 1 == FRAME {
            let requested = u16::from_be_bytes(self.state.page_request);
            let at = deadline(tick, self.timing.page_worker)?;
            self.state.phase = match requested {
                0xff00 => Phase::FinishBank { at },
                n if n < bank.pages() || n == 0xffff => Phase::PreparePage { at, bank, index: n },
                _ => return Err(format!("page {requested:04x} outside qualified bank")),
            };
            self.state.position = 0;
        } else {
            self.state.phase = Phase::Bulk { bank, index };
            self.state.position += 1;
        }
        Ok(rx)
    }
}

impl Stabilizer {
    fn decode(&self, data: &Checkpoint) -> Result<State, String> {
        if !data.blobs().is_empty() || !data.children().is_empty() || data.bytes() > 64 * 1024 {
            return Err("Invalid GFX100S BIS checkpoint extent".into());
        }
        let (identity, timing, state): ([u8; 32], Timing, State) = data.decode(CHECKPOINT)?;
        let bulk = matches!(state.phase, Phase::Bulk { .. } | Phase::ReceivingUpload);
        let upload_phase = matches!(
            state.phase,
            Phase::PrepareUpload { .. }
                | Phase::ReceivingUpload
                | Phase::ApplyUpload { .. }
                | Phase::UploadStopped(_)
        );
        let allowed_byte = if bulk { FRAME } else { 4 };
        if identity != self.bank_identity
            || timing != self.timing
            || state.sequence > 7
            || state.position >= allowed_byte
            || (state.position > 0 && state.last_tick.is_none())
            || (upload_phase && state.upload.is_none())
            || state.upload.as_ref().is_some_and(|r| !r.valid())
        {
            return Err("Invalid GFX100S BIS checkpoint configuration or position".into());
        }
        if state.link.is_some() != self.state.link.is_some()
            || state.link.as_ref().is_some_and(|l| {
                !l.valid() || l.pending_reads().next() != state.secondary_requested
            })
            || state.forward_on_ack.is_some_and(|r| !r.valid())
        {
            return Err("Invalid GFX100S secondary checkpoint configuration".into());
        }
        let active = match state.phase {
            Phase::Compare { cmd, .. }
            | Phase::Status { cmd, .. }
            | Phase::Data(cmd)
            | Phase::DataAck(cmd) => Some(cmd),
            _ => None,
        };
        if state.group7_sample.is_some_and(|sample| sample[1] & 0xffff != 0)
            || (matches!(active, Some(Command::CaptureGroup7))
                && state.previous_type.is_some_and(|kind| kind != 0x0a80))
        {
            return Err("Invalid GFX100S group-7 sample or predecessor".into());
        }
        if let Some(Command::Operating(request)) = active {
            if !request.valid() {
                return Err("Invalid GFX100S operating request in checkpoint".into());
            }
        }
        if let Some(request) = state.secondary_requested {
            if !matches!(
                active,
                Some(Command::Operating(operating::Request::SecondaryRead))
            ) || state.secondary.is_some()
                || state.completed_at.is_some()
                || state.last_tick.is_none_or(|last| request > last)
                || !matches!(state.phase, Phase::Compare { .. } | Phase::Status { .. })
            {
                return Err("Invalid pending GFX100S secondary read in checkpoint".into());
            }
        } else if matches!(
            active,
            Some(Command::Operating(operating::Request::SecondaryRead))
        ) && (state.secondary.is_none() || state.completed_at.is_none())
        {
            return Err("Missing GFX100S secondary result in checkpoint".into());
        }
        if state
            .previous_type
            .is_some_and(|ty| ty > 0x7fc0 || ty & 63 != 0)
        {
            return Err("Invalid previous GFX100S command type".into());
        }
        match state.phase {
            Phase::Compare { cmd, .. }
            | Phase::Status { cmd, .. }
            | Phase::Data(cmd)
            | Phase::DataAck(cmd)
                if matches!(cmd, Command::Describe(s)|Command::Start(s) if Spec::decode(s.fields()).is_none()) =>
            {
                return Err("Invalid GFX100S BIS checkpoint upload descriptor".into());
            }
            Phase::PreparePage { bank, index, .. } | Phase::Bulk { bank, index }
                if index != 0xffff && index >= bank.pages() =>
            {
                return Err("Invalid GFX100S BIS checkpoint page".into());
            }
            Phase::Compare { .. }
            | Phase::PreparePage { .. }
            | Phase::FinishBank { .. }
            | Phase::PrepareUpload { .. }
            | Phase::ApplyUpload { .. }
            | Phase::UploadStopped(_)
            | Phase::ShutdownStopped
                if state.position != 0 =>
            {
                return Err("Invalid GFX100S BIS pending byte position".into());
            }
            _ => (),
        }
        Ok(state)
    }
}

impl Input for Stabilizer {
    fn exchange(&mut self, bits: u32, tx: u16, tick: u64) -> Result<u16, String> {
        if bits != 8 || tx > 255 {
            return Err("expected one 8-bit SPI transfer".into());
        }
        if self.state.last_tick.is_some_and(|p| p >= tick) {
            return Err("non-increasing byte completion time".into());
        }
        self.service_until(tick);
        let phase = self.phase_at(tick)?;
        let rx = if matches!(phase, Phase::ReceivingUpload) {
            let at = if self.state.position + 1 == FRAME {
                deadline(tick, self.timing.page_worker)?
            } else {
                None
            };
            let rx = self
                .state
                .upload
                .as_mut()
                .expect("active upload")
                .byte(self.state.position, tx as u8);
            self.state.position += 1;
            self.state.phase = if self.state.position == FRAME {
                self.state.position = 0;
                Phase::ApplyUpload { at }
            } else {
                Phase::ReceivingUpload
            };
            rx
        } else if let Phase::Bulk { bank, index } = phase {
            self.shift_page(bank, index, tx as u8, tick)?
        } else {
            if matches!(phase, Phase::FrameError { .. } | Phase::Resync) {
                return Err("subsequent recovery transfer unqualified".into());
            }
            let rx = self.armed_word(phase)?.to_be_bytes()[self.state.position];
            let mut word = self.state.word_rx;
            word[self.state.position] = tx as u8;
            if self.state.position == 3 {
                self.state.phase = self.next_word(phase, u32::from_be_bytes(word), tick)?;
                self.state.position = 0;
            } else {
                self.state.phase = phase;
                self.state.position += 1;
            }
            self.state.word_rx = word;
            rx
        };
        self.state.last_tick = Some(tick);
        Ok(u16::from(rx))
    }
    fn next_deadline(&self) -> Option<u64> {
        let upload = match self.state.phase {
            Phase::ApplyUpload { at } => at,
            _ => None,
        };
        upload
            .into_iter()
            .chain(self.state.link.as_ref().and_then(secondary::Link::deadline))
            .min()
    }
    fn advance(&mut self, tick: u64) {
        self.service_until(tick);
    }
    fn save(&self) -> Value {
        let mut value = json!({"kind":"gfx100s-bis","phase":format!("{:?}",self.state.phase),"byte":self.state.position,
            "sequence":self.state.sequence,"retained_bank_sha256":self.retained_sha256,
            "upload":self.state.upload.as_ref().map(Receiver::summary)});
        if let Some(link) = self.state.link.as_ref() {
            value["secondary"] = link.summary();
        }
        if let Some(sample) = self.state.group7_sample {
            value["group7_sample"] = json!(sample);
        }
        value
    }
    fn restore(&mut self, _: &Value) -> Result<(), String> {
        Err("GFX100S BIS requires a typed checkpoint".into())
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(CHECKPOINT, &(self.bank_identity, self.timing, &self.state))
    }
    fn validate_checkpoint(&self, data: &Checkpoint) -> Result<(), String> {
        self.decode(data).map(|_| ())
    }
    fn restore_checkpoint(&mut self, data: &Checkpoint) -> Result<(), String> {
        let state = self.decode(data)?;
        self.page_tx.clear();
        if let Phase::Bulk { bank, index } = state.phase {
            if state.position != 0 {
                self.arm_page(bank, index);
            }
        }
        self.state = state;
        Ok(())
    }
}
