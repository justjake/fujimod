//! SDHCI host for a one-function Wi-Fi module. No memory outside
//! the programmed SDMA extent is inspected. Timing is declared.
use crate::{Operation, Protocol, WifiModule};
use fujimod_emulator_devices::{Cx, Device, bus::InterruptLine};
use fujimod_emulator_ip::sdhci::Clocks;
use fujimod_emulator_ip::sdhci::registers::Registers;
use fujimod_emulator_ip::sdhci::sdio;
pub use sdio::Options;
use serde::{Deserialize, Serialize};
pub struct Wiring {
    pub module: WifiModule,
    pub irq: InterruptLine,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum State {
    Idle,
    Ready,
    Standby,
    Transfer,
}
#[derive(Serialize, Deserialize)]
struct Request {
    state: State,
    response: u32,
    operation: Option<Operation>,
    due: Option<u64>,
    dma: Option<u64>,
    write: bool,
    quantity: usize,
    pio: bool,
    pio_reads: usize,
    gates: [u16; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fifo_address: Option<u32>,
}
/// Blocks one CMD53 may move through the host's staging buffer.
const SCRATCH_BLOCKS: usize = 32;
const SCRATCH_BYTES: usize = SCRATCH_BLOCKS * 512;

pub struct SdioHost {
    base: u64,
    name: &'static str,
    options: Options,
    module: WifiModule,
    irq: InterruptLine,
    clocks: Clocks,
    regs: Registers,
    response: [u8; 16],
    state: State,
    request: Option<Request>,
    scratch: [u8; SCRATCH_BYTES],
    buffered_io: bool,
}
impl SdioHost {
    pub fn new(
        base: u64,
        name: &'static str,
        options: Options,
        wiring: Wiring,
    ) -> Result<Self, String> {
        if base & 3 != 0
            || base > u32::MAX as u64 - 0x108
            || options.transfer_ticks == 0
            || options.rca == 0
            || options.ram_bytes == 0
            || options.ram_bytes > 0x20000000
        {
            return Err("Invalid SDIO timing, RCA or RAM extent".into());
        }
        let clocks = Clocks::new(&[(base + 0x2c, options.clock_ticks)])?;
        Ok(Self {
            base,
            name,
            options,
            module: wiring.module,
            irq: wiring.irq,
            clocks,
            regs: Registers::new(),
            response: [0; 16],
            state: State::Idle,
            request: None,
            scratch: [0; SCRATCH_BYTES],
            buffered_io: false,
        })
    }

    pub fn with_buffered_io(mut self) -> Self {
        self.buffered_io = true;
        self
    }

    /// Reset the host registers and outstanding command. The external SDIO
    /// module keeps its state until its supply is removed or it is reset.
    pub fn hardware_reset(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        self.request = None;
        self.regs = Registers::new();
        self.response = [0; 16];
        self.clocks.write(cx, self.base + 0x2c, 2, 0);
        self.signal(cx)
    }
    fn signal(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        if self.module.interrupt() {
            self.regs.set(0x30, self.regs.get(0x30) | 0x100);
        }
        self.irq.drive(
            cx,
            self.regs.asserted()
                || self.module.interrupt()
                    && self.regs.get(0x34) & self.regs.get(0x38) & 0x100 != 0,
        )
    }
    fn plan(&mut self, cx: &mut Cx<'_>, word: u32, arg: u32) -> Result<Request, String> {
        let command = word >> 24 & 63;
        let rca = (self.options.rca as u32) << 16;
        let mut r = Request {
            state: self.state,
            response: 0,
            operation: None,
            due: None,
            dma: None,
            write: false,
            quantity: 0,
            pio: false,
            pio_reads: 0,
            fifo_address: None,
            gates: [
                self.regs.get(0x34),
                self.regs.get(0x36),
                self.regs.get(0x38),
                self.regs.get(0x3a),
            ],
        };
        match command {
            5 if word == 0x05020000
                && matches!(self.state, State::Idle | State::Ready)
                && [0, 0x200000].contains(&arg) =>
            {
                r.response = 0x10200000 | if arg != 0 { 0x80000000 } else { 0 };
                r.state = if arg != 0 { State::Ready } else { State::Idle };
            }
            3 if word == 0x031a0000 && self.state == State::Ready && arg == 0 => {
                r.response = rca;
                r.state = State::Standby;
            }
            7 if word == 0x071b0000
                && matches!(self.state, State::Standby | State::Transfer)
                && [0, rca].contains(&arg) =>
            {
                r.response = if arg != 0 { 0x900 } else { 0x600 };
                r.state = if arg != 0 {
                    State::Transfer
                } else {
                    State::Standby
                };
            }
            52 if self.state == State::Transfer
                && word
                    == if arg & 0x80000000 != 0 {
                        0x341a0000
                    } else {
                        0x341a0010
                    } =>
            {
                let op = self.module.direct(arg)?;
                r.response = op.response;
                r.operation = Some(op);
            }
            53 if self.state == State::Transfer
                && self.module.protocol() != Protocol::Enumeration =>
            {
                let write = arg & 0x80000000 != 0;
                let function = arg >> 28 & 7;
                let block = arg & 0x08000000 != 0;
                let increment = arg & 0x04000000 != 0;
                let address = arg >> 9 & 0x1ffff;
                let count = arg & 511;
                let expected = if block {
                    if write { 0x353a0023 } else { 0x353a0033 }
                } else if write {
                    0x353a0001
                } else {
                    0x353a0011
                };
                let buffered_io = self.buffered_io && word == expected & !1;
                let legacy_pio = !self.buffered_io && word == 0x353a0010;
                let pio = buffered_io || legacy_pio;
                let block_size = if self.buffered_io {
                    self.regs.get(4) & 0xfff
                } else {
                    self.regs.get(4)
                };
                let quantity = if block {
                    count as usize * 512
                } else if count == 0 {
                    512
                } else {
                    count as usize
                };
                if function != 1
                    || increment
                    || legacy_pio && (write || block || quantity % 4 != 0)
                    || !pio && word != expected
                    || block
                        && (count == 0
                            || count as usize > SCRATCH_BLOCKS
                            || block_size != 512
                            || self.regs.get(6) as u32 != count
                            || self.module.block_size() != 512)
                    || !block
                        && (block_size as u32 != if count == 0 { 512 } else { count }
                            || self.regs.get(6) != 0)
                {
                    return Err(format!(
                        "Unsupported Wi-Fi CMD53 grammar word={word:#x} arg={arg:#x} block_size={} blocks={} function_block={}",
                        self.regs.get(4),
                        self.regs.get(6),
                        self.module.block_size()
                    ));
                }
                r.quantity = quantity;
                r.write = write;
                r.pio = pio;
                if pio {
                    if self.module.block_size() != 512 {
                        return Err("Wi-Fi PIO requires 512-byte function block".into());
                    }
                    if buffered_io {
                        r.fifo_address = Some(address);
                    }
                    if !write {
                        r.operation = Some(self.module.vendor(address, false, &[], quantity)?);
                    }
                } else {
                    let address_dma = self.regs.word(0) as u64;
                    let physical = if (0x40000000..0x60000000).contains(&address_dma) {
                        address_dma & 0x3fffffff
                    } else {
                        address_dma
                    };
                    // The SDMA buffer boundary (block size bits 12-14) pauses a
                    // transfer with a DMA interrupt; the driver resumes it at the
                    // next boundary. X100T 1.11 stages up to 2560 bytes across a
                    // 4 KiB boundary (0x18e5e40) with that interrupt enabled, and
                    // 15-block (7680-byte) transmits once a smartphone client
                    // selects remote mode. The
                    // buffer is contiguous, so it is moved in one transfer: the
                    // same memory effect, without the pause interrupt (declared).
                    if address_dma & 31 != 0
                        || quantity > SCRATCH_BYTES
                        || physical + quantity as u64 > self.options.ram_bytes
                        || self.regs.get(0x28) & 0x18 != 0
                    {
                        return Err(format!(
                            "Wi-Fi SDMA extent or alignment unsupported (dma={address_dma:#x} physical={physical:#x} quantity={quantity} ram={:#x} control={:#x})",
                            self.options.ram_bytes,
                            self.regs.get(0x28)
                        ));
                    }
                    if write {
                        cx.ram_read(physical, &mut self.scratch[..quantity])?;
                    }
                    r.dma = Some(physical);
                    r.operation = Some(self.module.vendor(
                        address,
                        write,
                        &self.scratch[..if write { quantity } else { 0 }],
                        quantity,
                    )?);
                }
            }
            _ => {
                return Err(format!(
                    "Unsupported Wi-Fi SDIO command {command}/{word:#x}"
                ));
            }
        }
        Ok(r)
    }
    fn start(&mut self, cx: &mut Cx<'_>, word: u32) -> Result<(), String> {
        // The card-interrupt bit reports a pending function interrupt and does
        // not block a new command. Command/data completion must be ACKed.
        if self.request.is_some() || self.regs.get(0x30) & !0x100 != 0 || self.regs.get(0x32) != 0 {
            return Err(format!(
                "SDIO command requires idle host and ACKed status (request={} normal={:#x} error={:#x})",
                self.request.is_some(),
                self.regs.get(0x30),
                self.regs.get(0x32)
            ));
        }
        if self.clocks.read(cx, self.base + 0x2c, 2) & 7 != 7 || self.regs.get(0x2e) & 15 != 14 {
            return Err("SDIO command before clock/timeout setup".into());
        }
        let signal = if word >> 24 & 63 == 53
            && if self.buffered_io {
                word & 1 != 0
            } else {
                word != 0x353a0010
            } {
            2
        } else {
            1
        };
        if self.regs.get(0x34) & signal == 0 {
            return Err("SDIO completion status disabled".into());
        }
        let mut r = self.plan(cx, word, self.regs.word(8))?;
        r.due = Some(
            cx.now()
                .checked_add(self.options.transfer_ticks)
                .ok_or("SDIO deadline overflow")?,
        );
        self.regs.put_word(12, word);
        self.request = Some(r);
        Ok(())
    }
    fn complete(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        if self
            .request
            .as_ref()
            .is_none_or(|r| r.due.is_none_or(|due| due > cx.now()))
        {
            return Ok(());
        }
        let mut r = self.request.take().unwrap();
        r.due = None;
        if let Some(op) = r.operation.take() {
            if !r.write
                && let Some(address) = r.dma
            {
                if op.data.is_empty() {
                    cx.ram_write(address, &op.response.to_le_bytes())?;
                } else {
                    cx.ram_write(address, &op.data)?;
                }
            }
            if r.pio {
                r.operation = Some(op);
            } else {
                self.module.commit(op);
            }
        }
        self.state = r.state;
        self.response = [0; 16];
        self.response[..4].copy_from_slice(&r.response.to_le_bytes());
        if r.pio {
            let ready = if r.fifo_address.is_some() {
                if r.write { 0x10 } else { 0x20 }
            } else {
                0
            };
            self.request = Some(r);
            self.regs.set(
                0x30,
                self.regs.get(0x30) | 1 | (ready & self.regs.get(0x34)),
            );
        } else {
            if r.quantity != 0 {
                self.regs.set(6, 0);
            }
            self.regs.set(
                0x30,
                self.regs.get(0x30) | if r.quantity != 0 { 3 } else { 1 },
            );
        }
        self.signal(cx)
    }
    fn buffered_transfer(&mut self, cx: &mut Cx<'_>, value: Option<u32>) -> Result<u32, String> {
        let r = self.request.as_mut().ok_or("Wi-Fi FIFO without request")?;
        let address = r
            .fifo_address
            .ok_or("Wi-Fi FIFO without buffered request")?;
        if r.due.is_some() || r.write != value.is_some() {
            return Err("Wi-Fi FIFO not ready for this direction".into());
        }
        let offset = r.pio_reads * 4;
        let bytes = (r.quantity - offset).min(4);
        let mut word = [0; 4];
        let mut operation = None;
        if let Some(value) = value {
            self.scratch[offset..offset + bytes].copy_from_slice(&value.to_le_bytes()[..bytes]);
            if offset + bytes == r.quantity {
                operation = Some(self.module.vendor(
                    address,
                    true,
                    &self.scratch[..r.quantity],
                    r.quantity,
                )?);
            }
        } else {
            let op = r.operation.as_ref().unwrap();
            let response = op.response.to_le_bytes();
            let data = if op.data.is_empty() {
                &response[..]
            } else {
                &op.data
            };
            let end = (offset + bytes).min(data.len());
            if offset < end {
                word[..end - offset].copy_from_slice(&data[offset..end]);
            }
            if offset + bytes == r.quantity {
                operation = r.operation.take();
            }
        }
        if let Some(op) = operation {
            self.module.commit(op);
            self.request = None;
            self.regs.set(6, 0);
            self.regs.set(0x30, self.regs.get(0x30) | 2);
            self.signal(cx)?;
        } else {
            r.pio_reads += 1;
        }
        Ok(u32::from_le_bytes(word))
    }

    fn pio_read(&mut self, cx: &mut Cx<'_>) -> Result<u32, String> {
        let r = self.request.as_mut().ok_or("Wi-Fi PIO without request")?;
        if !r.pio
            || r.due.is_some()
            || r.pio_reads >= 128
            || self.regs.get(0x30) != if r.pio_reads == 0 { 0 } else { 2 }
            || self.regs.get(0x34) != 0xffff
            || self.regs.get(0x38) != 0
        {
            return Err("Wi-Fi PIO requires command ACK and polled data gates".into());
        }
        let op = r.operation.as_ref().unwrap();
        let offset = r.pio_reads * 4;
        let value = if op.data.is_empty() {
            if offset == 0 { op.response } else { 0 }
        } else {
            op.data
                .get(offset..offset + 4)
                .map_or(0, |bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
        };
        r.pio_reads += 1;
        // A 512-byte FIFO drain returns four wire bytes and 127 empty-latch
        // words. This is an explicit unmeasured transport law.
        self.regs.set(0x30, self.regs.get(0x30) | 2);
        if r.pio_reads == 128 {
            let mut r = self.request.take().unwrap();
            self.module.commit(r.operation.take().unwrap());
            self.regs.set(6, 0);
        }
        self.signal(cx)?;
        Ok(value)
    }
    fn store(&mut self, cx: &mut Cx<'_>, o: usize, size: u8, value: u32) -> Result<(), String> {
        if self.buffered_io && o == 0x20 && size == 4 {
            return self.buffered_transfer(cx, Some(value)).map(|_| ());
        }
        if o == 0x24 || (16..32).contains(&o) || o == 0x20 {
            return Err("SDIO response/data/present-state write unsupported".into());
        }
        if matches!(o, 0x30 | 0x32) {
            self.regs.set(o, self.regs.get(o) & !(value as u16));
            return self.signal(cx);
        }
        if o == 0x2e {
            if value & !0x70f != 0 {
                return Err("SDIO reset/timeout bits unsupported".into());
            }
            if value & 0x700 != 0 {
                self.request = None;
                self.regs.set(0x30, 0);
                self.regs.set(0x32, 0);
                self.response = [0; 16];
            }
            self.regs.set(o, value as u16 & 15);
            return self.signal(cx);
        }
        if o == 14 || o == 12 && size == 4 {
            return self.start(
                cx,
                if size == 4 {
                    value
                } else {
                    value << 16 | self.regs.get(12) as u32
                },
            );
        }
        if let Some(r) = &self.request {
            let [normal, error, signal, error_signal] = r.gates;
            let masked = normal & 0xfe3f & 0xffc4;
            // XPP can service a card IRQ while a command is pending. Its
            // handler masks the interrupt gates without changing the command.
            let allowed = (self.buffered_io || r.pio && r.due.is_none())
                && match o {
                    0x34 => [
                        0,
                        0x100,
                        0xffff,
                        normal,
                        normal & 0xfe3f,
                        masked,
                        masked | 0x100,
                    ]
                    .contains(&(value as u16)),
                    0x36 => [0, error].contains(&(value as u16)),
                    0x38 => [0, 0x100, signal].contains(&(value as u16)),
                    0x3a => [0, error_signal].contains(&(value as u16)),
                    _ => false,
                };
            if !allowed {
                return Err("SDIO configuration changed during command".into());
            }
        }
        if o == 0x28 && value & !0xfff != 0
            || o == 4 && value & 0x8000 != 0
            || o == 0x3e && value != 0x4000
            || o == 0x100 && value & !7 != 0
            || o == 0x104 && value != 0
        {
            return Err("Unsupported SDIO host configuration".into());
        }
        let powered = self.regs.get(0x28) & 0x100 != 0;
        if size == 4 {
            self.regs.put_word(o, value);
        } else {
            self.regs.set(o, value as u16);
        }
        // SD Bus Power (Power Control bit 0, register 0x29) going off removes
        // the card's supply: it returns to the idle state and the module
        // loses its downloaded firmware. Stock clears it after the CCCR I/O
        // reset when it stops Wi-Fi, and restarts from CMD5.
        if powered && self.regs.get(0x28) & 0x100 == 0 {
            self.state = State::Idle;
            self.module.power_off();
        }
        self.signal(cx)
    }
}
impl Device for SdioHost {
    fujimod_emulator_devices::checkpoint_fields!(module:WifiModule,clocks:Clocks,regs:Registers,response:[u8;16],state:State,request:Option<Request>,#[serde(with="fujimod_emulator_devices::checkpoint::array")] scratch:[u8;SCRATCH_BYTES]);

    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        Ok(
            serde_json::json!({"module":self.module.fingerprint(),"clocks":self.clocks.save(),"registers":self.regs.0.as_slice(),"response":self.response,"state":self.state,"request":self.request,"scratch":fujimod_emulator_devices::state::bytes(&self.scratch)}),
        )
    }

    fn name(&self) -> &'static str {
        self.name
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        if address == self.base + 0x2c && size == 2 {
            return self.clocks.read(cx, address, size);
        }
        let o = address.wrapping_sub(self.base) as usize;
        if !Registers::valid(o, size) {
            cx.unmodeled();
            return 0;
        }
        self.advance(cx);
        if cx.refusal().is_some() {
            return 0;
        }
        if o == 0x20 {
            let result = if self.buffered_io {
                self.buffered_transfer(cx, None)
            } else {
                self.pio_read(cx)
            };
            return match result {
                Ok(v) => v as u64,
                Err(e) => {
                    cx.fail(e);
                    0
                }
            };
        }
        if o == 0x24 {
            return 0x30000
                | self.request.as_ref().map_or(0, |r| {
                    if r.fifo_address.is_some() && r.due.is_none() {
                        if r.write { 0x400 } else { 0x800 }
                    } else if r.pio && r.due.is_none() {
                        if r.pio_reads == 0 { 0x800 } else { 0 }
                    } else {
                        1
                    }
                });
        }
        if (16..32).contains(&o) {
            return u16::from_le_bytes(self.response[o - 16..o - 14].try_into().unwrap()) as u64;
        }
        if size == 4 {
            self.regs.word(o) as u64
        } else {
            self.regs.get(o) as u64
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if address == self.base + 0x2c && size == 2 {
            if self.request.is_some() {
                cx.fail("SDIO clock changed during command");
            } else {
                self.clocks.write(cx, address, size, value);
            }
            return;
        }
        let o = address.wrapping_sub(self.base) as usize;
        if !Registers::valid(o, size) || value > if size == 4 { u32::MAX as u64 } else { 65535 } {
            cx.unmodeled();
            return;
        }
        self.advance(cx);
        if cx.refusal().is_some() {
            return;
        }
        if let Err(e) = self.store(cx, o, size, value as u32) {
            cx.fail(e);
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        self.clocks.advance(cx);
        if let Err(e) = self.complete(cx) {
            cx.fail(e);
        }
        if self.module.poll_host(cx.now())
            && let Err(e) = self.signal(cx)
        {
            cx.fail(e);
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, _: u64) {
        self.advance(cx);
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        self.request
            .as_ref()
            .and_then(|r| r.due)
            .into_iter()
            .chain(self.clocks.next_deadline(now))
            .chain(self.module.next_host_poll(now))
            .min()
    }
    fn pollable(&self, address: u64, size: u8) -> bool {
        address != self.base + 0x20
            && (Registers::valid(address.wrapping_sub(self.base) as usize, size)
                || address == self.base + 0x2c && size == 2)
    }
}

impl sdio::Host for SdioHost {
    fn hardware_reset(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        SdioHost::hardware_reset(self, cx)
    }
}

/// Register the buffered SDHCI host used by the XPP wrapper.
pub fn register() {
    sdio::register(|base, name, options, module, irq| {
        let options_module = serde_json::from_value(module).map_err(|error| error.to_string())?;
        let module = WifiModule::new(options_module)?;
        Ok(Box::new(
            SdioHost::new(base, name, options, Wiring { module, irq })?.with_buffered_io(),
        ))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::ram::{Effect, Ram};
    const BASE: u64 = 0xfff51000;
    fn model(protocol: Protocol) -> SdioHost {
        SdioHost::new(
            BASE,
            "exr2-sdio",
            Options {
                transfer_ticks: 10,
                clock_ticks: 2,
                rca: 0x1234,
                ram_bytes: 0x10000,
            },
            Wiring {
                module: WifiModule::new(crate::Options {
                    protocol,
                    firmware_bytes: 64,
                    mt5931: (protocol == Protocol::Mt5931).then_some(crate::mt5931::Options {
                        mac_address: [2, 0, 0, 0, 0, 1],
                        access_point: None,
                        capability_reply: None,
                        phone: None,
                    }),
                })
                .unwrap(),
                irq: InterruptLine::Shared(79),
            },
        )
        .unwrap()
    }
    fn write(m: &mut SdioHost, h: &mut Ram, o: u64, v: u64) {
        let mut cx = h.cx();
        m.write(&mut cx, BASE + o, if o == 0 || o == 12 { 4 } else { 2 }, v);
        assert_eq!(cx.refusal(), None, "offset {o:x}");
    }
    fn setup(m: &mut SdioHost, h: &mut Ram) {
        write(m, h, 0x2c, 5);
        h.now = 2;
        m.advance(&mut h.cx());
        write(m, h, 0x2e, 14);
        write(m, h, 0x34, 0xffff);
        write(m, h, 0x38, 0xffff);
    }
    #[test]
    fn timeout_control_is_readable_as_a_halfword() {
        let mut m = model(Protocol::Enumeration);
        let mut h = Ram::new(0);
        write(&mut m, &mut h, 0x2c, 5);
        h.now = 2;
        m.advance(&mut h.cx());
        write(&mut m, &mut h, 0x2e, 14);
        let mut cx = h.cx();
        assert_eq!(m.read(&mut cx, BASE + 0x2e, 2), 14);
        assert_eq!(cx.refusal(), None);
    }
    fn command(m: &mut SdioHost, h: &mut Ram, word: u32, arg: u32) {
        write(m, h, 0x30, 0xffff);
        write(m, h, 8, (arg & 65535) as u64);
        write(m, h, 10, (arg >> 16) as u64);
        write(m, h, 12, word as u64);
    }
    fn due(m: &mut SdioHost, h: &mut Ram) {
        h.now = m.next_deadline(h.now).unwrap();
        let mut cx = h.cx();
        m.advance(&mut cx);
        assert_eq!(cx.refusal(), None);
    }
    #[test]
    fn enumeration_cccr_deadline_and_reset() {
        let mut m = model(Protocol::Enumeration);
        let mut h = Ram::new(0x10000);
        setup(&mut m, &mut h);
        for (word, arg, response) in [
            (0x05020000, 0, 0x10200000),
            (0x05020000, 0x200000, 0x90200000),
            (0x031a0000, 0, 0x12340000),
            (0x071b0000, 0x12340000, 0x900),
            (0x341a0010, 0, 0x22),
            (0x341a0000, 0x80000402, 0),
            (0x341a0010, 0x600, 2),
        ] {
            command(&mut m, &mut h, word, arg);
            h.now += 9;
            m.advance(&mut h.cx());
            assert!(m.request.is_some());
            due(&mut m, &mut h);
            assert_eq!(
                u32::from_le_bytes(m.response[..4].try_into().unwrap()),
                response
            );
            assert_eq!(h.effects.last(), Some(&Effect::Irq(79, true)));
        }
        command(&mut m, &mut h, 0x341a0010, 0);
        write(&mut m, &mut h, 0x2e, 0x70e);
        assert_eq!(m.next_deadline(h.now), None);
        assert_eq!(m.regs.get(0x30), 0);
        assert_eq!(m.response, [0; 16]);
        write(&mut m, &mut h, 8, 0);
        let mut cx = h.cx();
        m.write(&mut cx, BASE + 12, 4, 0x353a0011);
        assert!(cx.refusal().is_some());
        assert!(m.request.is_none());
    }
    #[test]
    fn buffered_io_transfers_radio_registers_without_dma() {
        let mut m = model(Protocol::RomDownload).with_buffered_io();
        let mut h = Ram::new(0);
        setup(&mut m, &mut h);
        m.state = State::Transfer;
        command(&mut m, &mut h, 0x341a0000, 0x80022202);
        due(&mut m, &mut h);
        write(&mut m, &mut h, 4, 0x7004);
        for value in [0x8000, 0] {
            command(&mut m, &mut h, 0x353a0000, 0x90011804);
            due(&mut m, &mut h);
            let mut cx = h.cx();
            assert_eq!(m.read(&mut cx, BASE + 0x24, 4), 0x30400);
            assert_eq!(m.regs.get(0x30) & 2, 0);
            m.write(&mut cx, BASE + 0x20, 4, value);
            assert_eq!(cx.refusal(), None);
            assert_eq!(m.read(&mut cx, BASE + 0x24, 4), 0x30000);
            assert_eq!(m.regs.get(0x30) & 2, 2);
        }
        command(&mut m, &mut h, 0x353a0010, 0x10011804);
        due(&mut m, &mut h);
        let mut cx = h.cx();
        assert_eq!(m.read(&mut cx, BASE + 0x24, 4), 0x30800);
        assert_eq!(m.read(&mut cx, BASE + 0x20, 4), 0x800);
        assert_eq!(cx.refusal(), None);
        assert_eq!(m.regs.get(0x30) & 2, 2);
    }

    #[test]
    fn bootstrap_dma_is_delayed_and_precedes_irq() {
        let mut m = model(Protocol::RomDownload);
        let mut h = Ram::new(0x10000);
        setup(&mut m, &mut h);
        m.state = State::Transfer;
        write(&mut m, &mut h, 0, 0x1000);
        write(&mut m, &mut h, 4, 4);
        h.bytes[0x1000..0x1004].copy_from_slice(&0x8000u32.to_le_bytes());
        command(&mut m, &mut h, 0x353a0001, 0x90000000 | (0x8c << 9) | 4);
        due(&mut m, &mut h);
        h.bytes[0x1000..0x1004].fill(0);
        command(&mut m, &mut h, 0x353a0001, 0x90000000 | (0x8c << 9) | 4);
        due(&mut m, &mut h);
        command(&mut m, &mut h, 0x353a0011, 0x10000000 | (0x8c << 9) | 4);
        assert_eq!(&h.bytes[0x1000..0x1004], &[0; 4]);
        due(&mut m, &mut h);
        assert_eq!(&h.bytes[0x1000..0x1004], &0x800u32.to_le_bytes());
        assert_eq!(
            &h.effects[h.effects.len() - 2..],
            &[Effect::Write(0x1000, 4), Effect::Irq(79, true)]
        );
    }
    fn configured_module(m: &mut SdioHost) {
        for (address, value) in [
            (0x8c, 0x8000u32),
            (0x8c, 0),
            (0x90, 1),
            (0x8c, 1),
            (0x88, 1),
            (0x84, 0xff900000),
        ] {
            let op = m
                .module
                .vendor(address, true, &value.to_le_bytes(), 4)
                .unwrap();
            m.module.commit(op);
        }
        let mut frame = [0x73; 512];
        frame[..4].copy_from_slice(&[68, 0, 0, 0]);
        frame[68..72].fill(0);
        let op = m.module.vendor(0x80, true, &frame, 512).unwrap();
        m.module.commit(op);
        let op = m.module.vendor(0x88, true, &0u32.to_le_bytes(), 4).unwrap();
        m.module.commit(op);
        let op = m.module.direct(0x90000802).unwrap();
        m.module.commit(op);
        let op = m
            .module
            .vendor(0x14, true, &0xffffff0fu32.to_le_bytes(), 4)
            .unwrap();
        m.module.commit(op);
    }
    #[test]
    fn mt5931_dma_fifo_reply_deadline_irq_and_atomic_unknown_command() {
        let mut m = model(Protocol::Mt5931);
        let mut h = Ram::new(0x10000);
        setup(&mut m, &mut h);
        m.state = State::Transfer;
        configured_module(&mut m);
        // Explicit bus transactions: no guest PC, globals, image identity or callbacks.
        write(&mut m, &mut h, 0, 0x1000);
        write(&mut m, &mut h, 4, 20);
        h.bytes[0x1000..0x1014].copy_from_slice(&[
            20, 0, 0, 0x50, 0xc1, 0, 0x91, 0xa5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        command(&mut m, &mut h, 0x353a0001, 0x90005814);
        let before = m.module.fingerprint();
        h.now += 9;
        m.advance(&mut h.cx());
        assert_eq!(m.module.fingerprint(), before);
        due(&mut m, &mut h);
        assert_eq!(
            m.module.vendor(0x50, false, &[], 4).unwrap().response,
            20 << 16
        );
        write(&mut m, &mut h, 0, 0x2000);
        h.bytes[0x2000..0x2018].fill(0xa5);
        command(&mut m, &mut h, 0x353a0011, 0x10006814);
        assert_eq!(&h.bytes[0x2000..0x2018], &[0xa5; 24]);
        due(&mut m, &mut h);
        assert_eq!(
            &h.bytes[0x2000..0x200e],
            &[20, 0, 1, 0, 9, 0x91, 0, 0, 2, 0, 0, 0, 0, 1]
        );
        assert_eq!(&h.bytes[0x2014..0x2018], &[0xa5; 4]);
        assert_eq!(m.module.vendor(0x50, false, &[], 4).unwrap().response, 0);
        assert_eq!(
            &h.effects[h.effects.len() - 2..],
            &[Effect::Write(0x2000, 20), Effect::Irq(79, true)]
        );
        h.bytes[0x1000 + 4] = 0x80;
        write(&mut m, &mut h, 0x30, 0xffff);
        write(&mut m, &mut h, 0, 0x1000);
        write(&mut m, &mut h, 8, 0x5814);
        write(&mut m, &mut h, 10, 0x9000);
        let before = m.module.fingerprint();
        let mut cx = h.cx();
        m.write(&mut cx, BASE + 12, 4, 0x353a0001);
        assert!(
            cx.refusal()
                .unwrap()
                .contains("capability reply unqualified")
        );
        assert!(m.request.is_none());
        assert_eq!(m.module.fingerprint(), before);
    }
    #[test]
    fn mt5931_pio_returns_complete_rx_packet_and_commits_pop_after_drain() {
        let mut m = model(Protocol::Mt5931);
        let mut h = Ram::new(0x10000);
        setup(&mut m, &mut h);
        m.state = State::Transfer;
        configured_module(&mut m);
        let op = m.module.direct(0x80022000).unwrap();
        m.module.commit(op);
        let op = m.module.direct(0x80022202).unwrap();
        m.module.commit(op);
        let packet = [
            20, 0, 0, 0x50, 0xc1, 0, 0x42, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let op = m.module.vendor(0x2c, true, &packet, 20).unwrap();
        m.module.commit(op);
        write(&mut m, &mut h, 4, 20);
        command(&mut m, &mut h, 0x353a0010, 0x10006814);
        due(&mut m, &mut h);
        write(&mut m, &mut h, 0x30, 0xffff);
        write(&mut m, &mut h, 0x38, 0);
        let mut bytes = Vec::new();
        for index in 0..128 {
            let value = m.read(&mut h.cx(), BASE + 0x20, 4) as u32;
            bytes.extend_from_slice(&value.to_le_bytes());
            if index == 4 {
                assert_eq!(
                    m.module.vendor(0x50, false, &[], 4).unwrap().response,
                    20 << 16
                );
            }
        }
        assert_eq!(&bytes[..8], &[20, 0, 1, 0, 9, 0x42, 0, 0]);
        assert_eq!(&bytes[20..], &[0; 492]);
        assert_eq!(m.module.vendor(0x50, false, &[], 4).unwrap().response, 0);
        assert!(m.request.is_none());
    }

    #[test]
    fn pending_card_interrupt_does_not_block_the_next_command() {
        let mut m = model(Protocol::Mt5931);
        let mut h = Ram::new(0x10000);
        setup(&mut m, &mut h);
        m.state = State::Transfer;
        m.regs.set(0x30, 0x100);
        let mut cx = h.cx();
        m.start(&mut cx, 0x341a0010).unwrap();
        assert!(m.request.is_some());
        assert_eq!(cx.refusal(), None);
    }

    #[test]
    fn xpp_card_interrupt_can_mask_gates_during_cmd52() {
        let mut m = model(Protocol::Mt5931).with_buffered_io();
        let mut h = Ram::new(0x10000);
        setup(&mut m, &mut h);
        m.state = State::Transfer;
        command(&mut m, &mut h, 0x341a0000, 0x90000801);
        let deadline = m.request.as_ref().unwrap().due;
        m.regs.set(0x30, 0x100);
        write(&mut m, &mut h, 0x30, 0x100);
        write(&mut m, &mut h, 0x34, 0xfe3f);
        assert_eq!(m.request.as_ref().unwrap().due, deadline);
        let mut cx = h.cx();
        m.write(&mut cx, BASE + 8, 2, 0x1234);
        assert_eq!(
            cx.refusal(),
            Some("SDIO configuration changed during command")
        );
        due(&mut m, &mut h);
        assert!(m.request.is_none());
        assert_eq!(m.regs.get(0x30), 1);
        assert_eq!(u32::from_le_bytes(m.response[..4].try_into().unwrap()), 0);
    }
}
