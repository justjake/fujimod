//! SDH30 host in SDIO mode. The programmed command, DMA geometry and address
//! are latched together. Only the endpoint interprets SDIO function registers.
//! Register references: Linux 4.9.92 drivers/mmc/host/{sdhci.h,sdhci_f_sdh30.c}
//! and Fujifilm ff230002 linux-marble patches 0004 (AHB, IO_CONTROL2) and 0041 (eSD).
mod adma;
mod input;
use super::{Clocks, registers::Registers, sdio::Transfer};
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const ADMA_ADDRESS: usize = 0x58;
const ADMA32: u16 = 0x10;
// F_SDH30_MSEL_O_1_8 in IO_CONTROL2. This host output is independent
// of SDIO OCR negotiation and the standard HOST_CONTROL2 signaling bit.
const MSEL: u32 = 1 << 18;
const CLOCK: u64 = 0x2c;
const STATUS: usize = 0x30;
const ENABLE: usize = 0x34;
const SIGNAL: usize = 0x38;
const CARD_IRQ: u32 = 1 << 8;
const ERROR: u32 = 1 << 15;
const TIMEOUT: u32 = 1 << 16;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub irq: u32,
    pub ticks_per_ms: u64,
    pub clock_ticks: u64,
    pub transfer_ticks: u64,
    pub base_mhz: u8,
    pub ahb_reset: u16,
    pub esd_reset: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub word: u32,
    pub argument: u32,
    pub size: u16,
    pub count: u16,
}

pub trait Endpoint: Send + 'static {
    /// None means there was no reply on the bus.
    fn complete(
        &mut self,
        command: Command,
        data: &mut [u8],
        now_ms: u64,
    ) -> Result<Option<u32>, String>;
    /// Optional non-destructive endpoint diagnostics. Never include RAM,
    /// DMA payloads, packet contents or credentials.
    fn diagnostic_registers(&self) -> Vec<(&'static str, u32)> {
        Vec::new()
    }
    /// Optional aggregate outcomes since restore. Only public protocol labels
    /// and numeric summaries belong here, never packet contents or identifiers.
    fn protocol_diagnostics(&self) -> Option<Value> {
        None
    }
    fn irq(&self) -> bool;
    fn poll(&mut self, now_ms: u64) -> Result<(), String>;
    fn next_poll_ms(&self) -> Option<u64>;
    fn checkpoint(&self) -> Result<Checkpoint, String>;
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String>;
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String>;
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Request {
    command: Command,
    dma: u32,
    adma: bool,
    boundary: u8,
    due: u64,
}
impl Request {
    fn transfer(&self) -> Result<Option<Transfer>, String> {
        let c = self.command;
        if c.word & (1 << 21) == 0 {
            return Ok(None);
        }
        if self.boundary > 7 || c.size > 512 {
            return Err("invalid SDH30 DMA geometry".into());
        }
        let remaining = if self.adma {
            512 * 511 // largest finite CMD53 transfer with 512-byte blocks
        } else {
            let span = 4096usize << self.boundary;
            span - (self.dma as usize % span)
        };
        // The endpoint checks the actual function block size before accepting data.
        Transfer::decode_dma(c.word, c.argument, c.size, c.count, c.size, remaining).map(Some)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    base: u64,
    config: Config,
    r: Registers,
    esd: u32,
    #[serde(default)]
    msel_1_8: bool,
    clocks: Clocks,
    pending: Option<Request>,
    irq: bool,
}
impl State {
    fn new(base: u64, config: Config) -> Result<Self, String> {
        if base > 0xffff_f000
            || base & 0xfff != 0
            || config.ticks_per_ms == 0
            || config.transfer_ticks == 0
            || config.base_mhz == 0
        {
            return Err("invalid SDH30 wiring or timing".into());
        }
        let mut r = Registers::new();
        r.set(0x100, config.ahb_reset);
        Ok(Self {
            base,
            config,
            r,
            esd: config.esd_reset,
            msel_1_8: false,
            clocks: Clocks::new(&[(base + CLOCK, config.clock_ticks)])?,
            pending: None,
            irq: false,
        })
    }
    fn io_control2(&self) -> u32 {
        if self.msel_1_8 { MSEL } else { 0 }
    }
    fn request(&self, due: u64) -> Request {
        let adma = self.r.get(0x28) & ADMA32 != 0;
        Request {
            command: Command {
                word: self.r.word(12),
                argument: self.r.word(8),
                size: self.r.get(4) & 0xfff,
                count: self.r.get(6),
            },
            dma: self.r.word(if adma { ADMA_ADDRESS } else { 0 }),
            adma,
            boundary: ((self.r.get(4) >> 12) & 7) as u8,
            due,
        }
    }
}

/// Observations since construction or restore. Keep outside the modeled state
/// so neither checkpoints nor hardware resets depend on the observer.
#[derive(Default, Serialize)]
struct Outcomes {
    replies: u64,
    timeouts: u64,
    no_response_expected: u64,
}

pub struct Sdh30<P> {
    state: State,
    outcomes: std::collections::BTreeMap<u8, Outcomes>,
    port: P,
}
impl<P: Endpoint> Sdh30<P> {
    pub fn new(base: u64, config: Config, port: P) -> Result<Self, String> {
        Ok(Self {
            state: State::new(base, config)?,
            outcomes: Default::default(),
            port,
        })
    }
    fn status(&self) -> u32 {
        let r = &self.state.r;
        let mut status = r.word(STATUS);
        if status >> 16 != 0 {
            status |= ERROR;
        }
        if self.port.irq() {
            status |= r.word(ENABLE) & CARD_IRQ;
        }
        status
    }
    fn signal(&mut self, cx: &mut Cx<'_>) {
        let high = self.status() & self.state.r.word(SIGNAL) & !ERROR != 0;
        if high != self.state.irq {
            self.state.irq = high;
            cx.set_irq(self.state.config.irq, high);
        }
    }
    fn start(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        let s = &mut self.state;
        if s.pending.is_some()
            || s.clocks.read(cx, s.base + CLOCK, 2) & 7 != 7
            || s.r.get(0x28) & 0x100 == 0
        {
            return Err("SDH30 command requires idle bus, power and stable output clock".into());
        }
        let due = cx
            .now()
            .checked_add(s.config.transfer_ticks)
            .ok_or("SDH30 deadline overflow")?;
        let request = s.request(due);
        request.transfer()?;
        s.pending = Some(request);
        cx.schedule(due, 1);
        Ok(())
    }
    fn finish(&mut self, cx: &mut Cx<'_>, request: Request) -> Result<(), String> {
        let c = request.command;
        let transfer = request.transfer()?;
        let mut data = vec![0; transfer.map_or(0, |t| t.bytes)];
        let segments = match transfer {
            None => Vec::new(),
            Some(t) if request.adma => adma::decode(cx, request.dma, t.bytes)?,
            Some(t) => vec![adma::Segment {
                address: request.dma.into(),
                range: 0..t.bytes,
            }],
        };
        if transfer.is_some_and(|t| t.write) {
            for segment in &segments {
                cx.ram_read(segment.address, &mut data[segment.range.clone()])?;
            }
        }
        let reply = self
            .port
            .complete(c, &mut data, cx.now() / self.state.config.ticks_per_ms)
            .map_err(|e| {
                format!(
                    "SDH30 command {:#010x} argument {:#010x}: {e}",
                    c.word, c.argument
                )
            })?;
        let r = &mut self.state.r;
        let status = if reply.is_none() && c.word & 0x30000 != 0 {
            TIMEOUT
        } else {
            if let Some(value) = reply {
                r.put_word(0x10, value);
            }
            if let Some(t) = transfer {
                if !t.write {
                    for segment in segments {
                        cx.ram_write(segment.address, &data[segment.range])?;
                    }
                }
                if !request.adma {
                    r.put_word(0, request.dma.wrapping_add(t.bytes as u32));
                }
                if c.word & 2 != 0 {
                    r.set(6, 0);
                }
            }
            if transfer.is_some() || c.word & 0x30000 == 0x30000 {
                3
            } else {
                1
            }
        };
        r.put_word(STATUS, r.word(STATUS) | (status & r.word(ENABLE)));
        let opcode = ((c.word >> 24) & 63) as u8;
        let counts = self.outcomes.entry(opcode).or_default();
        let counter = if status == TIMEOUT {
            &mut counts.timeouts
        } else if reply.is_some() {
            &mut counts.replies
        } else {
            &mut counts.no_response_expected
        };
        *counter = counter.saturating_add(1);
        Ok(())
    }
    fn poll_at(&self) -> Option<u64> {
        self.port
            .next_poll_ms()
            .map(|ms| ms.saturating_mul(self.state.config.ticks_per_ms))
    }
    fn step(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        self.state.clocks.advance(cx);
        let previous = self.poll_at();
        if let Some(request) = self.state.pending
            && request.due <= cx.now()
        {
            self.finish(cx, request)?;
            self.state.pending = None;
        }
        if self.poll_at().is_some_and(|at| at <= cx.now()) {
            self.port.poll(cx.now() / self.state.config.ticks_per_ms)?;
        }
        self.update_endpoint(cx, previous);
        Ok(())
    }
    fn update_endpoint(&mut self, cx: &mut Cx<'_>, previous: Option<u64>) {
        if let Some(at) = self.poll_at()
            && previous != Some(at)
        {
            cx.schedule(at, 2);
        }
        self.signal(cx);
    }
    fn store(&mut self, cx: &mut Cx<'_>, offset: usize, size: u8, v: u32) -> Result<(), String> {
        let s = &mut self.state;
        let r = &mut s.r;
        if s.pending.is_some() && (offset < 0x10 || matches!(offset, 0x28 | ADMA_ADDRESS)) {
            return Err("SDH30 command already pending".into());
        }
        match (offset, size) {
            (0 | 8 | 0xc | ENABLE | SIGNAL | ADMA_ADDRESS, 4) => r.put_word(offset, v),
            (4 | 6 | 0xc | 0xe | 0x34 | 0x36 | 0x38 | 0x3a, 2) => r.set(offset, v as u16),
            (STATUS, 4) => r.put_word(STATUS, r.word(STATUS) & !v),
            (0x30 | 0x32, 2) => r.set(offset, r.get(offset) & !(v as u16)),
            (0x28, 1) if v & !(7 | u32::from(ADMA32)) == 0 => {
                r.set(0x28, (r.get(0x28) & 0xff00) | v as u16)
            }
            (0x29, 1) if matches!(v, 0 | 1 | 14 | 15) => {
                r.set(0x28, (r.get(0x28) & 0xff) | ((v as u16) << 8))
            }
            (0x2c, 2) => s.clocks.write(cx, s.base + CLOCK, 2, v.into()),
            (0x2e, 1) if v <= 14 => r.set(offset, v as u16),
            (0x2f, 1) if v & !7 == 0 => {
                if v & 1 != 0 {
                    let irq = s.irq;
                    *s = State::new(s.base, s.config)?;
                    s.irq = irq;
                } else {
                    if v & 2 != 0
                        || v & 4 != 0 && s.pending.is_some_and(|p| p.command.word & (1 << 21) != 0)
                    {
                        s.pending = None;
                    }
                    let clear = if v & 2 != 0 { 0x000f0001 } else { 0 }
                        | if v & 4 != 0 { 0x0070003a } else { 0 };
                    r.put_word(STATUS, r.word(STATUS) & !clear);
                }
            }
            (0x3e, 2) if v <= 1 => r.set(offset, v as u16),
            (0x100, 2) if (u32::from(r.get(offset)) ^ v) & !0x5f == 0 => r.set(offset, v as u16),
            (0x114, 4) if v & !MSEL == 0 => s.msel_1_8 = v != 0,
            (0x116, 2) if v & !(MSEL >> 16) == 0 => s.msel_1_8 = v != 0,
            (0x124, 4) if (s.esd ^ v) & !2 == 0 => s.esd = v,
            _ => {
                cx.unmodeled();
                return Ok(());
            }
        }
        if matches!((offset, size), (0xe, 2) | (0xc, 4)) {
            self.start(cx)?;
        }
        self.signal(cx);
        Ok(())
    }
    fn decode(&self, saved: &Checkpoint) -> Result<State, String> {
        if !saved.blobs().is_empty() || saved.children().len() != 1 {
            return Err("invalid SDH30 checkpoint attachments".into());
        }
        let state: State = saved.decode(self.name())?;
        if state.base != self.state.base
            || state.config != self.state.config
            || state.r.word(STATUS) & !(TIMEOUT | 3) != 0
            || (state.r.get(0x100) ^ state.config.ahb_reset) & !0x5f != 0
            || (state.esd ^ state.config.esd_reset) & !2 != 0
            || state.pending.is_some_and(|p| {
                p.due < state.config.transfer_ticks
                    || p != state.request(p.due)
                    || p.transfer().is_err()
            })
        {
            return Err("SDH30 checkpoint wiring or request differs".into());
        }
        let mut clocks = Clocks::new(&[(state.base + CLOCK, state.config.clock_ticks)])?;
        clocks.restore(&state.clocks.save())?;
        self.port.validate_checkpoint(&saved.children()[0])?;
        Ok(state)
    }
}
impl<P: Endpoint> Device for Sdh30<P> {
    fn name(&self) -> &'static str {
        "sdh30-sdio"
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Ok(Checkpoint::encode(self.name(), &self.state)?
            .with_children(vec![self.port.checkpoint()?]))
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.decode(saved).map(drop)
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        let state = self.decode(saved)?;
        self.port.restore_checkpoint(&saved.children()[0])?;
        self.state = state;
        self.outcomes.clear();
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.checkpoint()?.state())
    }
    fn diagnostic_state(&self) -> Value {
        let mut report = self.save();
        report["commands_since_restore"] = json!(self.outcomes);
        if let Some(summary) = self.port.protocol_diagnostics() {
            report["protocol_since_restore"] = summary;
        }
        let registers = self.port.diagnostic_registers();
        if !registers.is_empty() {
            report["endpoint"] = json!(
                registers
                    .into_iter()
                    .collect::<std::collections::BTreeMap<_, _>>()
            );
        }
        report
    }
    fn save(&self) -> Value {
        let s = &self.state;
        // Report host progress without inspecting DMA buffers or endpoint RAM.
        json!({
            "base":s.base, "ahb_config":s.r.get(0x100), "esd_control":s.esd,
            "io_control2":s.io_control2(),
            "clocks":s.clocks.save(), "host_control":s.r.get(0x28) & 255,
            "power_control":s.r.get(0x28)>>8, "command":s.r.get(0xe),
            "transfer_mode":s.r.get(0xc), "block_size":s.r.get(4)&0xfff,
            "block_count":s.r.get(6), "pending_until":s.pending.map(|p|p.due),
            "interrupt_status":self.status(), "interrupt_enable":s.r.word(ENABLE),
            "signal_enable":s.r.word(SIGNAL), "irq":s.irq, "dat1_asserted":self.port.irq(),
        })
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        if let Err(e) = self.step(cx) {
            cx.fail(e);
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        if token <= 2 {
            self.advance(cx);
        } else {
            cx.fail("unknown SDH30 event");
        }
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        [
            self.state.clocks.next_deadline(now),
            self.state.pending.map(|p| p.due),
            self.poll_at(),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.advance(cx);
        let s = &mut self.state;
        let offset = address.wrapping_sub(s.base) as usize;
        let r = &s.r;
        match (offset, size) {
            (0 | 8 | 12 | 16 | 20 | 24 | 28 | ENABLE | SIGNAL | ADMA_ADDRESS, 4) => {
                r.word(offset).into()
            }
            (4 | 6 | 12 | 14 | 0x34 | 0x36 | 0x38 | 0x3a | 0x3c | 0x3e | 0x100, 2) => {
                r.get(offset).into()
            }
            (0x24, 4) => {
                let inhibit = s.pending.map_or(0, |p| {
                    if p.command.word & (1 << 21) != 0 || p.command.word & 0x30000 == 0x30000 {
                        3
                    } else {
                        1
                    }
                });
                // Soldered device, stable detect, idle CMD and data lines.
                // DAT1 carries the in-band interrupt when idle.
                let lines = if self.port.irq() {
                    0x1df0000
                } else {
                    0x1ff0000
                };
                lines | inhibit
            }
            (0x28 | 0x29 | 0x2e | 0x2f, 1) => {
                u64::from((r.get(offset) >> (8 * (offset & 1))) & 255)
            }
            (0x2c, 2) => s.clocks.read(cx, address, size),
            (STATUS, 4) => self.status().into(),
            (0x30 | 0x32, 2) => u64::from((self.status() >> (8 * (offset - STATUS))) & 0xffff),
            // v3, 3.3 V, high speed, SDMA and ADMA2, 512-byte max, 1 MHz timeout.
            (0x40, 4) => 0x01680081 | (u64::from(s.config.base_mhz) << 8),
            (0x44 | 0x48, 4) | (0x54, 1) => 0,
            (0xfe, 2) => 2,
            (0x114, 4) => s.io_control2().into(),
            (0x116, 2) => (s.io_control2() >> 16).into(),
            (0x124, 4) => s.esd.into(),
            _ => {
                cx.unmodeled();
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        self.advance(cx);
        if cx.refusal().is_some() {
            return;
        }
        if !matches!(size, 1 | 2 | 4) || value >= 1u64 << (8 * size) {
            cx.unmodeled();
            return;
        }
        if let Err(e) = self.store(
            cx,
            address.wrapping_sub(self.state.base) as usize,
            size,
            value as u32,
        ) {
            cx.fail(e);
        }
    }
}
