//! An ATA endpoint on the EXR II SATA link that serves an SD card through a
//! program its host uploads.
//!
//! The endpoint answers the host's task file like an ATA device. Before it
//! holds a program it accepts only the upload, vendor command `0xF7` (PIO data
//! out of `count` sectors). The program is opaque: the model counts and hashes
//! its bytes and never inspects them. With a program, it accepts vendor
//! command `0xFB`, a bridge register write (register `lba_high | (device & 0xf)
//! << 8`, value `features | count << 8 | lba_low << 16 | lba_mid << 24`), and
//! vendor command `0xD1`, a status query. Setting bit 0 of bridge register
//! `0x24` starts the bridge; a started bridge with a card in its slot then
//! serves the card through IDENTIFY DEVICE, READ and WRITE SECTORS (EXT) and
//! READ and WRITE DMA (EXT).
//!
//! The command set is what the bridge answers with the program its body's
//! firmware uploads; the model assumes every upload behaves that way. The
//! status query's reply is a declared option, because no measured reply is
//! recorded. IDENTIFY data reports the card's capacity, LBA48 and DMA support,
//! and bit 0 of word 149 while the bridge is started; its other words, the
//! product strings included, read zero. Any other command, or a command in a
//! state the model does not describe (no program, not started, no card, or
//! still busy), refuses.

use fujimod_emulator_devices::Cx;
use fujimod_emulator_devices::parts::sd_card::{Card, SECTOR};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Declared bridge behavior.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Options {
    /// Ticks the bridge stays busy for each command and each sector.
    pub command_ticks: u64,
    /// Device register of the status query's reply (vendor command `0xD1`).
    pub status_reply_device: u8,
}

/// Status register bits.
pub const BSY: u8 = 0x80;
pub const DRDY: u8 = 0x40;
pub const DSC: u8 = 0x10;
pub const DRQ: u8 = 0x08;
pub const ERR: u8 = 0x01;
const READY: u8 = DRDY | DSC;
/// Error register: sector address not found.
const IDNF: u8 = 0x10;
/// Error register: command aborted.
const ABRT: u8 = 0x04;

const UPLOAD: u8 = 0xf7;
const REGISTER_WRITE: u8 = 0xfb;
const STATUS_QUERY: u8 = 0xd1;
const IDENTIFY: u8 = 0xec;
const READ_SECTORS: u8 = 0x20;
const READ_SECTORS_EXT: u8 = 0x24;
const WRITE_SECTORS: u8 = 0x30;
const WRITE_SECTORS_EXT: u8 = 0x34;
const READ_DMA: u8 = 0xc8;
const READ_DMA_EXT: u8 = 0x25;
const WRITE_DMA: u8 = 0xca;
const WRITE_DMA_EXT: u8 = 0x35;

/// Bridge register whose bit 0 starts the bridge.
const START_REGISTER: u32 = 0x24;

/// One task-file register written by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskRegister {
    Features,
    Count,
    LbaLow,
    LbaMid,
    LbaHigh,
    Device,
}

/// The host side of a DMA transfer: the host's descriptor engine.
pub trait Dma {
    /// Move `bytes` from the bridge into guest memory.
    fn write_memory(&mut self, cx: &mut Cx<'_>, bytes: &[u8]) -> Result<(), String>;
    /// Move `length` bytes from guest memory to the bridge.
    fn read_memory(&mut self, cx: &mut Cx<'_>, length: usize) -> Result<Vec<u8>, String>;
}

/// A register's current value and the one before it (the LBA48 high bytes).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Shadow {
    current: u8,
    previous: u8,
}
impl Shadow {
    fn write(&mut self, value: u8) {
        self.previous = self.current;
        self.current = value;
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Operation {
    Upload,
    RegisterWrite,
    StatusQuery,
    Identify,
    ReadPio,
    WritePio,
    ReadDma,
    WriteDma,
}

/// What the bridge does when its busy time ends.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Step {
    /// Execute a command without data.
    Execute,
    /// Present the next sector for the host to read.
    Present,
    /// Accept the next sector from the host.
    Accept,
    /// Store the sector the host wrote.
    Store,
    /// Move every sector by DMA.
    Move,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Transfer {
    operation: Operation,
    command: u8,
    lba: u64,
    /// Sectors still to move, the current one included.
    remaining: u32,
    /// The current sector.
    sector: Vec<u8>,
    /// Bytes of `sector` the host has read or written.
    cursor: usize,
    /// The program bytes received so far.
    program: Vec<u8>,
    /// Bridge register and value of a register write.
    register: (u32, u32),
    step: Option<Step>,
}

/// The uploaded program, by size and hash.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Program {
    pub bytes: usize,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct State {
    features: Shadow,
    count: Shadow,
    lba: [Shadow; 3],
    device: u8,
    status: u8,
    error: u8,
    intrq: bool,
    program: Option<Program>,
    registers: BTreeMap<u32, u32>,
    transfer: Option<Transfer>,
    due: Option<u64>,
}
impl Default for State {
    fn default() -> Self {
        let mut state = Self {
            features: Shadow::default(),
            count: Shadow::default(),
            lba: [Shadow::default(); 3],
            device: 0,
            status: READY,
            error: 0,
            intrq: false,
            program: None,
            registers: BTreeMap::new(),
            transfer: None,
            due: None,
        };
        state.signature();
        state
    }
}
impl State {
    /// The task file after a link reset: the ATA device signature, ready.
    fn signature(&mut self) {
        self.count = Shadow {
            current: 1,
            previous: 0,
        };
        self.lba = [
            Shadow {
                current: 1,
                previous: 0,
            },
            Shadow::default(),
            Shadow::default(),
        ];
        self.device = 0;
        self.error = 1;
        self.status = READY;
        self.intrq = false;
        self.transfer = None;
        self.due = None;
    }
}

pub struct CardBridge {
    options: Options,
    state: State,
}

impl CardBridge {
    pub fn new(options: Options) -> Result<Self, String> {
        if options.command_ticks == 0 {
            return Err("card bridge command_ticks must be positive".into());
        }
        Ok(Self {
            options,
            state: State::default(),
        })
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn restore(&mut self, state: State) {
        self.state = state;
    }

    pub fn program(&self) -> Option<&Program> {
        self.state.program.as_ref()
    }

    pub fn registers(&self) -> &BTreeMap<u32, u32> {
        &self.state.registers
    }

    pub fn busy(&self) -> bool {
        self.state.transfer.is_some()
    }

    pub fn interrupt(&self) -> bool {
        self.state.intrq
    }

    pub fn next_deadline(&self) -> Option<u64> {
        self.state.due
    }

    /// The alternate status register: status without acknowledging.
    pub fn alternate_status(&self) -> u8 {
        self.state.status
    }

    /// The status register; reading it acknowledges the interrupt.
    pub fn read_status(&mut self) -> u8 {
        self.state.intrq = false;
        self.state.status
    }

    pub fn read_register(&self, register: TaskRegister) -> u8 {
        match register {
            TaskRegister::Features => self.state.error,
            TaskRegister::Count => self.state.count.current,
            TaskRegister::LbaLow => self.state.lba[0].current,
            TaskRegister::LbaMid => self.state.lba[1].current,
            TaskRegister::LbaHigh => self.state.lba[2].current,
            TaskRegister::Device => self.state.device,
        }
    }

    pub fn write_register(&mut self, register: TaskRegister, value: u8) -> Result<(), String> {
        if self.state.status & (BSY | DRQ) != 0 {
            return Err("card bridge task file written while busy".into());
        }
        match register {
            TaskRegister::Features => self.state.features.write(value),
            TaskRegister::Count => self.state.count.write(value),
            TaskRegister::LbaLow => self.state.lba[0].write(value),
            TaskRegister::LbaMid => self.state.lba[1].write(value),
            TaskRegister::LbaHigh => self.state.lba[2].write(value),
            TaskRegister::Device => self.state.device = value,
        }
        Ok(())
    }

    /// The host resets the link (COMRESET). The program and the bridge
    /// registers stay; the task file returns to the device signature.
    pub fn link_reset(&mut self) {
        self.state.signature();
    }

    fn lba28(&self) -> (u64, u32) {
        let s = &self.state;
        let lba = u64::from(s.lba[0].current)
            | u64::from(s.lba[1].current) << 8
            | u64::from(s.lba[2].current) << 16
            | u64::from(s.device & 0xf) << 24;
        let count = match s.count.current {
            0 => 256,
            count => u32::from(count),
        };
        (lba, count)
    }

    fn lba48(&self) -> (u64, u32) {
        let s = &self.state;
        let lba = (0..3).fold(0u64, |lba, i| {
            lba | u64::from(s.lba[i].current) << (8 * i)
                | u64::from(s.lba[i].previous) << (8 * i + 24)
        });
        let count = match u32::from(s.count.current) | u32::from(s.count.previous) << 8 {
            0 => 65536,
            count => count,
        };
        (lba, count)
    }

    /// The host writes the command register.
    pub fn command(
        &mut self,
        now: u64,
        command: u8,
        card: &Card,
        present: bool,
    ) -> Result<(), String> {
        if self.state.status & (BSY | DRQ) != 0 || self.state.transfer.is_some() {
            return Err(format!(
                "card bridge command {command:#04x} issued while busy"
            ));
        }
        let (operation, (lba, count)) = match command {
            UPLOAD => (Operation::Upload, self.lba28()),
            _ if self.state.program.is_none() => {
                return Err(format!(
                    "card bridge command {command:#04x} issued before a program upload"
                ));
            }
            REGISTER_WRITE => (Operation::RegisterWrite, (0, 0)),
            STATUS_QUERY => (Operation::StatusQuery, (0, 0)),
            _ if !self.started() => {
                return Err(format!(
                    "card bridge command {command:#04x} issued before the bridge started"
                ));
            }
            _ if !present => {
                return Err(format!(
                    "card bridge command {command:#04x} issued with no card in the slot"
                ));
            }
            IDENTIFY => (Operation::Identify, (0, 1)),
            READ_SECTORS => (Operation::ReadPio, self.lba28()),
            READ_SECTORS_EXT => (Operation::ReadPio, self.lba48()),
            WRITE_SECTORS => (Operation::WritePio, self.lba28()),
            WRITE_SECTORS_EXT => (Operation::WritePio, self.lba48()),
            READ_DMA => (Operation::ReadDma, self.lba28()),
            READ_DMA_EXT => (Operation::ReadDma, self.lba48()),
            WRITE_DMA => (Operation::WriteDma, self.lba28()),
            WRITE_DMA_EXT => (Operation::WriteDma, self.lba48()),
            _ => return Err(format!("unmodeled card bridge command {command:#04x}")),
        };
        let s = &self.state;
        let register = (
            u32::from(s.lba[2].current) | u32::from(s.device & 0xf) << 8,
            u32::from(s.features.current)
                | u32::from(s.count.current) << 8
                | u32::from(s.lba[0].current) << 16
                | u32::from(s.lba[1].current) << 24,
        );
        let step = match operation {
            Operation::Upload | Operation::WritePio => Step::Accept,
            Operation::Identify | Operation::ReadPio => Step::Present,
            Operation::ReadDma | Operation::WriteDma => Step::Move,
            Operation::RegisterWrite | Operation::StatusQuery => Step::Execute,
        };
        let in_card = matches!(
            operation,
            Operation::ReadPio | Operation::WritePio | Operation::ReadDma | Operation::WriteDma
        );
        self.state.error = 0;
        self.state.intrq = false;
        self.state.transfer = Some(Transfer {
            operation,
            command,
            lba,
            remaining: count,
            sector: Vec::new(),
            cursor: 0,
            program: Vec::new(),
            register,
            step: Some(step),
        });
        if in_card && (lba > u64::from(u32::MAX) || card.range(lba as u32, count).is_err()) {
            // The address lies beyond the card: fail once the command's busy time ends.
            self.state.transfer = None;
            self.state.status = BSY;
            self.state.due = Some(now + self.options.command_ticks);
            self.state.error = IDNF;
            return Ok(());
        }
        self.state.status = BSY;
        self.state.due = Some(now + self.options.command_ticks);
        Ok(())
    }

    fn started(&self) -> bool {
        self.state
            .registers
            .get(&START_REGISTER)
            .is_some_and(|value| value & 1 != 0)
    }

    /// Finish the busy time when it is due.
    pub fn advance(
        &mut self,
        cx: &mut Cx<'_>,
        card: &mut Card,
        present: bool,
        dma: &mut dyn Dma,
    ) -> Result<(), String> {
        if self.state.due.is_none_or(|due| cx.now() < due) {
            return Ok(());
        }
        self.state.due = None;
        let Some(mut transfer) = self.state.transfer.take() else {
            // A command whose address failed: report the error.
            self.complete(READY | ERR);
            return Ok(());
        };
        let step = transfer
            .step
            .take()
            .ok_or("card bridge has no pending step")?;
        match step {
            Step::Execute => {
                match transfer.operation {
                    Operation::RegisterWrite => {
                        self.state
                            .registers
                            .insert(transfer.register.0, transfer.register.1);
                    }
                    Operation::StatusQuery => {
                        self.state.features = Shadow::default();
                        self.state.count = Shadow::default();
                        self.state.lba = [Shadow::default(); 3];
                        self.state.device = self.options.status_reply_device;
                    }
                    _ => return Err("card bridge executes a data command without data".into()),
                }
                self.complete(READY);
            }
            Step::Present => {
                if !present {
                    return Err("card bridge lost its card during a transfer".into());
                }
                transfer.sector = match transfer.operation {
                    Operation::Identify => identify(card.sectors()),
                    _ => card.sector(transfer.lba as u32)?.to_vec(),
                };
                transfer.cursor = 0;
                self.state.transfer = Some(transfer);
                self.state.status = READY | DRQ;
                self.state.intrq = true;
            }
            Step::Accept => {
                transfer.sector.clear();
                self.state.transfer = Some(transfer);
                self.state.status = READY | DRQ;
                self.state.intrq = false;
            }
            Step::Store => {
                match transfer.operation {
                    Operation::Upload => transfer.program.extend_from_slice(&transfer.sector),
                    _ => {
                        if !present {
                            return Err("card bridge lost its card during a transfer".into());
                        }
                        card.reserve_write(transfer.lba as u32, 1)?;
                        card.write_bytes(transfer.lba * SECTOR as u64, &transfer.sector)?;
                    }
                }
                transfer.lba += 1;
                transfer.remaining -= 1;
                if transfer.remaining == 0 {
                    if transfer.operation == Operation::Upload {
                        self.state.program = Some(Program {
                            bytes: transfer.program.len(),
                            sha256: hex(&Sha256::digest(&transfer.program)),
                        });
                    }
                    self.complete(READY);
                } else {
                    transfer.sector.clear();
                    self.state.transfer = Some(transfer);
                    self.state.status = READY | DRQ;
                    self.state.intrq = true;
                }
            }
            Step::Move => {
                if !present {
                    return Err("card bridge lost its card during a transfer".into());
                }
                let offset = transfer.lba * SECTOR as u64;
                let length = transfer.remaining as usize * SECTOR;
                if transfer.operation == Operation::ReadDma {
                    let mut bytes = vec![0; length];
                    card.read_bytes(offset, &mut bytes)?;
                    dma.write_memory(cx, &bytes)?;
                } else {
                    let bytes = dma.read_memory(cx, length)?;
                    card.reserve_write(transfer.lba as u32, transfer.remaining)?;
                    card.write_bytes(offset, &bytes)?;
                }
                self.complete(READY);
            }
        }
        Ok(())
    }

    fn complete(&mut self, status: u8) {
        self.state.transfer = None;
        self.state.status = status;
        if status & ERR != 0 && self.state.error == 0 {
            self.state.error = ABRT;
        }
        self.state.intrq = true;
    }

    /// The host reads the data port.
    pub fn read_data(&mut self, now: u64) -> Result<u16, String> {
        let transfer = self
            .state
            .transfer
            .as_mut()
            .filter(|t| {
                t.step.is_none() && matches!(t.operation, Operation::Identify | Operation::ReadPio)
            })
            .ok_or("card bridge data port read with no sector to read")?;
        let word = u16::from_le_bytes([
            transfer.sector[transfer.cursor],
            transfer.sector[transfer.cursor + 1],
        ]);
        transfer.cursor += 2;
        if transfer.cursor == SECTOR {
            transfer.remaining -= 1;
            transfer.lba += 1;
            if transfer.remaining == 0 {
                self.state.transfer = None;
                self.state.status = READY;
            } else {
                transfer.step = Some(Step::Present);
                self.state.status = BSY;
                self.state.due = Some(now + self.options.command_ticks);
            }
        }
        Ok(word)
    }

    /// The host writes the data port.
    pub fn write_data(&mut self, now: u64, word: u16) -> Result<(), String> {
        let transfer = self
            .state
            .transfer
            .as_mut()
            .filter(|t| {
                t.step.is_none() && matches!(t.operation, Operation::Upload | Operation::WritePio)
            })
            .ok_or("card bridge data port written with no sector to accept")?;
        transfer.sector.extend_from_slice(&word.to_le_bytes());
        if transfer.sector.len() == SECTOR {
            transfer.step = Some(Step::Store);
            self.state.status = BSY;
            self.state.due = Some(now + self.options.command_ticks);
        }
        Ok(())
    }

    /// The transfer's command, while one is in progress.
    pub fn transfer_command(&self) -> Option<u8> {
        self.state.transfer.as_ref().map(|t| t.command)
    }
}

/// IDENTIFY DEVICE data of a started bridge serving a card of `sectors` sectors.
fn identify(sectors: u32) -> Vec<u8> {
    let mut words = [0u16; 256];
    // LBA and DMA supported.
    words[49] = 0x0300;
    let lba28 = sectors.min(0x0fff_ffff);
    words[60] = lba28 as u16;
    words[61] = (lba28 >> 16) as u16;
    // Command sets supported (word 83) and enabled (word 86): 48-bit addressing.
    words[83] = 0x4400;
    words[86] = 0x0400;
    words[100] = sectors as u16;
    words[101] = (sectors >> 16) as u16;
    // The bridge reports its card ready.
    words[149] = 1;
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
