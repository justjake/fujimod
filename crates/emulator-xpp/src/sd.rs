//! The X-Processor Pro SD wrapper: reset at +0 and a relocated SDHCI bank.
//! Word accesses are decomposed into the standard registers they cover.
//! Vendor words +0x20, +0x24 and +0xec read back their last write (X-T20
//! 2.11 0xc6592c..0xc65a48 programs bit fields there before the UHS-II
//! attempt); what they configure is not modeled. +0x10 is an update
//! handshake (0xc64ac8): bits 0-5 select and 8-12 value, bit 24 requests the
//! update and bit 26 acknowledges it while bit 24 is set (polled up to 1000
//! times at 0xc64bd8); updates complete at once. An optional reset input
//! line resets the SDHCI bank once per pulse, before the next access.
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_ip::sdhci::host::{self, SdHost};
use fujimod_emulator_ip::sdhci::sdio;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const VENDOR: [u64; 4] = [0x10, 0x20, 0x24, 0xec];
const UPDATE: u64 = 0x10;
const UPDATE_REQUEST: u32 = 1 << 24;
const UPDATE_DONE: u32 = 1 << 26;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub base: u64,
    pub register_offset: u64,
    pub transfer_ticks: u64,
    pub clock_ticks: u64,
    pub reset_ticks: u64,
    pub rca: u16,
    pub ram_bytes: u64,
    /// The card offers high speed (CMD6 group 1 function 1).
    #[serde(default)]
    pub high_speed: bool,
    /// Further DRAM banks SDMA reaches: (physical base, bytes). X-T20 2.11
    /// writes the JPEG file from the second bank (0xbed74000).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ram_banks: Vec<(u64, u64)>,
    /// Optional SD card timing model (diagnostic; see the SDHCI latency
    /// module). Not part of the wiring a checkpoint must match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency: Option<fujimod_emulator_ip::sdhci::latency::Latency>,
}
type Saved = (Options, Option<u64>, BTreeMap<u64, u32>, Option<u64>);
enum Bank {
    Memory(Box<SdHost>),
    Io(Box<dyn sdio::Host>),
}
impl Bank {
    fn hardware_reset(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        match self {
            Self::Memory(host) => host.hardware_reset(cx),
            Self::Io(host) => host.hardware_reset(cx),
        }
    }
    fn device(&self) -> &dyn Device {
        match self {
            Self::Memory(host) => host.as_ref(),
            Self::Io(host) => host.as_ref(),
        }
    }
    fn device_mut(&mut self) -> &mut dyn Device {
        match self {
            Self::Memory(host) => host.as_mut(),
            Self::Io(host) => host.as_mut(),
        }
    }
}
pub struct Controller {
    options: Options,
    host: Bank,
    reset_due: Option<u64>,
    vendor: BTreeMap<u64, u32>,
    reset: Option<(crate::resets::ResetPulses, u64)>,
}
impl Controller {
    pub fn new(
        options: Options,
        card: fujimod_emulator_devices::parts::sd_card::Card,
        contacts: fujimod_emulator_devices::parts::card_contacts::Contacts,
        irq: Option<fujimod_emulator_devices::bus::InterruptLine>,
    ) -> Result<Self, String> {
        if !matches!(options.register_offset, 0x100 | 0x200) || options.reset_ticks == 0 {
            return Err("Invalid X-Processor Pro SD register wiring".into());
        }
        let host_options = host::Options {
            base: options.base,
            protocol: host::Protocol::Sdhc,
            transfer_ticks: options.transfer_ticks,
            clock_ticks: options.clock_ticks,
            rca: options.rca,
            ram_bytes: options.ram_bytes,
            initialization_fault: host::InitializationFault::None,
            latency: options.latency.clone(),
            high_speed: options.high_speed,
            ram_banks: options.ram_banks.clone(),
            dram_alias: true,
            address_high: None,
            speed_dividers: None,
            capabilities_1: None,
            initialized_by_boot_rom: false,
            supply: None,
            // The card holds DAT0 busy while it programs a written block, and
            // the controller keeps command and data inhibit asserted through
            // that window: on the November 2026 X-Pro2 bench a single-block
            // write's transfer complete had still not arrived after 100,000
            // status polls (lab bench notes; sdhci host test
            // pio_write_completes_after_the_card_programming_busy). A card
            // timing model draws its own window, so only the flat window is
            // set here; without it the XPP bank would complete writes
            // synchronously and a caller that issues its next command
            // immediately - the failure the v8c physical run showed - would
            // see an idle controller no real card ever gives it.
            write_busy_ticks: if options.latency.is_some() { 0 } else { 500 },
            retained_registers: vec![],
        };
        let host = if let Some(irq) = irq {
            SdHost::new(
                host_options,
                host::Wiring {
                    card,
                    contacts,
                    irq,
                },
            )?
        } else {
            SdHost::new_polled(host_options, card, contacts)?
        };
        Ok(Self::with_host(options, Bank::Memory(Box::new(host))))
    }
    pub fn new_sdio(
        options: Options,
        module: Value,
        irq: fujimod_emulator_devices::bus::InterruptLine,
    ) -> Result<Self, String> {
        if options.register_offset != 0x100 || options.reset_ticks == 0 {
            return Err("Invalid X-Processor Pro SDIO register wiring".into());
        }
        let host = sdio::build(
            options.base,
            "xpp-sdio-host",
            sdio::Options {
                transfer_ticks: options.transfer_ticks,
                clock_ticks: options.clock_ticks,
                rca: options.rca,
                ram_bytes: options.ram_bytes,
            },
            module,
            irq,
        )?;
        Ok(Self::with_host(options, Bank::Io(host)))
    }
    fn with_host(options: Options, host: Bank) -> Self {
        Self {
            options,
            host,
            reset_due: None,
            vendor: BTreeMap::new(),
            reset: None,
        }
    }
    /// Connect a hardware reset line; pulses before this call are ignored.
    pub fn with_reset(mut self, line: crate::resets::ResetPulses) -> Self {
        let seen = line.count();
        self.reset = Some((line, seen));
        self
    }
    fn transfer(
        &mut self,
        cx: &mut Cx<'_>,
        address: u64,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        if !matches!(size, 1 | 2 | 4) || value.is_some_and(|v| v >> (size * 8) != 0) {
            return Err("SD register access width/value".into());
        }
        self.advance(cx);
        if let Some((line, seen)) = &mut self.reset
            && line.count() != *seen
        {
            *seen = line.count();
            self.reset_due = None;
            self.host.hardware_reset(cx)?;
        }
        let vendor = address.wrapping_sub(self.options.base);
        if size == 4 && VENDOR.contains(&vendor) {
            if let Some(v) = value {
                if vendor == UPDATE && v as u32 & UPDATE_DONE != 0 {
                    return Err("SD update acknowledge is read-only".into());
                }
                self.vendor.insert(vendor, v as u32);
                return Ok(0);
            }
            let word = self.vendor.get(&vendor).copied().unwrap_or(0);
            return Ok(if vendor == UPDATE && word & UPDATE_REQUEST != 0 {
                word | UPDATE_DONE
            } else {
                word
            }
            .into());
        }
        let io = matches!(self.host, Bank::Io(_));
        // Channel 2 is reset with a halfword read-modify-write at 0xc684a4
        // and 0xc684c0 in the X-T20 2.11 SDIO initializer.
        if address == self.options.base && (size == 4 || io && size == 2) {
            if let Some(v) = value {
                if v != 1 {
                    return Err("Unsupported SD wrapper reset command".into());
                }
                self.reset_due = Some(
                    cx.now()
                        .checked_add(self.options.reset_ticks)
                        .ok_or("SD reset deadline overflow")?,
                );
                match &mut self.host {
                    Bank::Memory(host) => host.write(cx, self.options.base + 0x2f, 1, 1),
                    Bank::Io(host) => host.hardware_reset(cx)?,
                }
                cx.schedule(self.reset_due.unwrap(), 0);
            }
            return Ok(u64::from(self.reset_due.is_some()));
        }
        let Some(offset) = address.checked_sub(self.options.base + self.options.register_offset)
        else {
            return Err(format!(
                "SD access outside register bank: +{:#x}/{size}",
                address - self.options.base
            ));
        };
        if offset + u64::from(size) > 0x108 || address & u64::from(size - 1) != 0 {
            return Err("SD register alignment/extent".into());
        }
        if self.reset_due.is_some() {
            return Err("SD register access during wrapper reset".into());
        }
        let address = self.options.base + offset;
        let host = self.host.device_mut();
        if size == 4 && offset == 0x28 {
            if value.is_some_and(|v| v >> 16 != 0) {
                return Err("SD block-gap/wakeup control is unsupported".into());
            }
            if io {
                if let Some(v) = value {
                    host.write(cx, address, 2, v);
                    return Ok(0);
                }
                return Ok(host.read(cx, address, 2));
            }
            if let Some(v) = value {
                host.write(cx, address, 1, v & 255);
                host.write(cx, address + 1, 1, (v >> 8) & 255);
                return Ok(0);
            }
            return Ok(host.read(cx, address, 1) | host.read(cx, address + 1, 1) << 8);
        }
        let atomic_word = matches!(offset, 0 | 12 | 0x20 | 0x24) || offset == 8 && !io;
        if size == 4 && !atomic_word {
            if let Some(v) = value {
                host.write(cx, address, 2, v & 0xffff);
                host.write(cx, address + 2, 2, v >> 16);
                Ok(0)
            } else {
                Ok(host.read(cx, address, 2) | host.read(cx, address + 2, 2) << 16)
            }
        } else if let Some(v) = value {
            host.write(cx, address, size, v);
            Ok(0)
        } else {
            Ok(host.read(cx, address, size))
        }
    }
}
impl Device for Controller {
    fn name(&self) -> &'static str {
        match self.host {
            Bank::Memory(_) => "xpp-sd",
            Bank::Io(_) => "xpp-sdio",
        }
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        match self.transfer(cx, address, size, None) {
            Ok(v) => v,
            Err(e) => {
                cx.fail(e);
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if let Err(e) = self.transfer(cx, address, size, Some(value)) {
            cx.fail(e);
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        if self.reset_due.is_some_and(|t| t <= cx.now()) {
            self.reset_due = None;
        }
        self.host.device_mut().advance(cx);
    }
    fn event(&mut self, cx: &mut Cx<'_>, _: u64) {
        self.advance(cx);
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        self.reset_due
            .into_iter()
            .chain(self.host.device().next_deadline(now))
            .min()
    }
    fn save(&self) -> Value {
        json!({"reset_due":self.reset_due,"vendor":self.vendor,"reset_seen":self.reset.as_ref().map(|r| r.1),"host":self.host.device().save()})
    }
    fn card_slot(&self) -> Option<&(dyn fujimod_emulator_devices::capability::CardSlot + 'static)> {
        self.host.device().card_slot()
    }
    fn card_slot_mut(
        &mut self,
    ) -> Option<&mut (dyn fujimod_emulator_devices::capability::CardSlot + 'static)> {
        self.host.device_mut().card_slot_mut()
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        // The SD host owns the exact card, FIFO, pending command and clocks.
        Ok(fujimod_emulator_devices::checkpoint::Checkpoint::encode(
            self.name(),
            &(
                &self.options,
                self.reset_due,
                &self.vendor,
                self.reset.as_ref().map(|r| r.1),
            ),
        )?
        .with_children(vec![self.host.device().checkpoint()?]))
    }
    fn validate_checkpoint(
        &self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        let (options, _, vendor, seen): Saved = saved.decode(self.name())?;
        let mut wiring = self.options.clone();
        wiring.latency = options.latency.clone();
        if options != wiring {
            return Err("SD wrapper checkpoint wiring differs".into());
        }
        if vendor.keys().any(|offset| !VENDOR.contains(offset))
            || seen.is_some() != self.reset.is_some()
        {
            return Err("SD wrapper checkpoint vendor/reset shape differs".into());
        }
        if saved.children().len() != 1 {
            return Err("SD wrapper checkpoint child count differs".into());
        }
        self.host.device().validate_checkpoint(&saved.children()[0])
    }
    fn restore_checkpoint(
        &mut self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        self.host
            .device_mut()
            .restore_checkpoint(&saved.children()[0])?;
        let (_, due, vendor, seen): Saved = saved.decode(self.name())?;
        self.reset_due = due;
        self.vendor = vendor;
        if let (Some((_, current)), Some(seen)) = (&mut self.reset, seen) {
            *current = seen;
        }
        Ok(())
    }
    fn restore(&mut self, _: &Value) -> Result<(), String> {
        Err("SD wrapper restoration requires its full checkpoint".into())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        // The host fingerprints its card by content; the wrapper adds its
        // own words without encoding the medium a second time.
        let wrapper = fujimod_emulator_devices::checkpoint::Checkpoint::encode(
            self.name(),
            &(
                &self.options,
                self.reset_due,
                &self.vendor,
                self.reset.as_ref().map(|r| r.1),
            ),
        )?;
        Ok(json!({"wrapper":wrapper.state(),"host":self.host.device().fingerprint()?}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::bus::InterruptLine;
    use fujimod_emulator_devices::parts::{
        card_contacts::Contacts,
        sd_card::{Card, Options as CardOptions},
    };
    use fujimod_emulator_devices::test_host::{TestHost, advance, read, write};

    #[test]
    fn channel_two_routes_sdio_enumeration_and_acknowledges_interrupts() {
        use fujimod_emulator_devices::test_host::ram::{Effect, Ram};
        fujimod_emulator_parts_wifi::sdhci::register();

        let base = 0xfff94000;
        let bank = base + 0x100;
        let mut device = Controller::new_sdio(
            Options {
                base,
                register_offset: 0x100,
                transfer_ticks: 10,
                clock_ticks: 2,
                reset_ticks: 3,
                rca: 0x1234,
                ram_bytes: 0x10000,
                high_speed: false,
                ram_banks: vec![],
                latency: None,
            },
            json!({"protocol": "enumeration", "firmware_bytes": 0}),
            InterruptLine::Shared(85),
        )
        .unwrap();
        assert!(device.card_slot().is_none());
        let mut host = Ram::new(0x10000);
        let mut cx = host.cx();
        device.write(&mut cx, base, 2, 1);
        assert_eq!(device.read(&mut cx, base, 2), 1);
        assert_eq!(cx.refusal(), None);
        host.now = 3;
        device.advance(&mut host.cx());
        let write = |d: &mut Controller, h: &mut Ram, offset, width, value| {
            let mut cx = h.cx();
            d.write(&mut cx, bank + offset, width, value);
            assert_eq!(cx.refusal(), None, "register {offset:#x}");
        };
        write(&mut device, &mut host, 0x2c, 2, 5);
        host.now += 2;
        device.advance(&mut host.cx());
        write(&mut device, &mut host, 0x28, 2, 0xf00);
        write(&mut device, &mut host, 0x2e, 2, 14);
        write(&mut device, &mut host, 0x34, 4, 1);
        write(&mut device, &mut host, 0x38, 4, 1);

        for (transfer, command, argument, response) in [
            (0, 0x0502, 0, 0x1020_0000),
            (0, 0x0502, 0x0020_0000, 0x9020_0000),
            (0, 0x031a, 0, 0x1234_0000),
            (0, 0x071b, 0x1234_0000, 0x900),
            (0x10, 0x341a, 0, 0x22),
        ] {
            write(&mut device, &mut host, 8, 4, argument);
            write(&mut device, &mut host, 12, 2, transfer);
            write(&mut device, &mut host, 14, 2, command);
            let mut cx = host.cx();
            assert_eq!(device.read(&mut cx, bank + 0x24, 4) & 1, 1);
            assert_eq!(device.read(&mut cx, bank + 0x30, 2), 0);
            assert_eq!(cx.refusal(), None);
            host.now += 10;
            device.advance(&mut host.cx());
            assert_eq!(host.effects.last(), Some(&Effect::Irq(85, true)));
            let mut cx = host.cx();
            assert_eq!(device.read(&mut cx, bank + 0x24, 4) & 1, 0);
            assert_eq!(device.read(&mut cx, bank + 0x10, 4), response);
            assert_eq!(cx.refusal(), None);
            write(&mut device, &mut host, 0x30, 2, 1);
            assert_eq!(host.effects.last(), Some(&Effect::Irq(85, false)));
        }
    }

    #[test]
    fn relocated_word_bank_initializes_card_and_reads_a_complete_pio_sector() {
        for bank in [0x100, 0x200] {
            let base = 0x80000;
            let registers = base + bank;
            let mut card = Card::new(CardOptions {
                sectors: 0x800000,
                max_dirty_sectors: 4,
            })
            .unwrap();
            let expected: Vec<u8> = (0..512).map(|i| (i % 251) as u8).collect();
            card.write_bytes(0, &expected).unwrap();
            let options = Options {
                base,
                register_offset: bank,
                transfer_ticks: 10,
                clock_ticks: 2,
                reset_ticks: 3,
                rca: 1,
                ram_bytes: 0x10000,
                high_speed: false,
                ram_banks: vec![],
                latency: None,
            };
            let mut d = Controller::new(options, card, Contacts::new(true, false), None).unwrap();
            let mut h = TestHost::new();
            write(&mut d, &mut h, base, 1);
            let reset = d.checkpoint().unwrap();
            assert_eq!(read(&mut d, &mut h, base), 1);
            advance(&mut d, &mut h, 3);
            assert_eq!(read(&mut d, &mut h, base), 0);
            d.restore_checkpoint(&reset).unwrap();
            h.now = 0;
            assert_eq!(read(&mut d, &mut h, base), 1);
            advance(&mut d, &mut h, 3);
            write(&mut d, &mut h, registers + 0x2c, 0x3f03);
            advance(&mut d, &mut h, 5);
            write(&mut d, &mut h, registers + 0x2c, 0x3f07);
            write(&mut d, &mut h, registers + 0x28, 0xf00);
            write(&mut d, &mut h, registers + 0x34, 0xffffffff);
            let command = |d: &mut Controller, h: &mut TestHost, word, arg| {
                write(d, h, registers + 0x30, 0xffffffff);
                write(d, h, registers + 8, arg);
                write(d, h, registers + 12, word);
                let now = h.now + 10;
                advance(d, h, now);
                assert_ne!(read(d, h, registers + 0x30) & 1, 0);
            };
            for (word, arg) in [
                (0, 0),
                (0x081a0000, 0x1aa),
                (0x371a0000, 0),
                (0x29020000, 0x40100000),
                (0x02090000, 0),
                (0x031a0000, 0),
                (0x071b0000, 0x10600),
                (0x101a0000, 512),
                (0x371a0000, 0x10600),
                (0x061a0000, 2),
            ] {
                command(&mut d, &mut h, word, arg);
            }
            write(&mut d, &mut h, registers + 4, 0x10200);
            command(&mut d, &mut h, 0x113a0010, 0);
            write(&mut d, &mut h, registers + 0x30, 0x21);
            let saved = d.checkpoint().unwrap();
            for pass in 0..2 {
                let bytes: Vec<u8> = (0..128)
                    .flat_map(|_| (read(&mut d, &mut h, registers + 0x20) as u32).to_le_bytes())
                    .collect();
                assert_eq!(bytes, expected);
                if pass == 0 {
                    d.restore_checkpoint(&saved).unwrap();
                }
            }
            let now = h.now + 10;
            advance(&mut d, &mut h, now);
            assert_eq!(read(&mut d, &mut h, registers + 0x30) & 2, 2);
        }
    }
    /// Hardware fact (November 2026 X-Pro2 bench and the 2026-11-11 X-H2
    /// observation in the sdhci host tests): after a written block's data
    /// reaches the FIFO the card holds DAT0 busy while it programs, the
    /// controller keeps command and data inhibit asserted, transfer complete
    /// follows the busy period, and a new command issued inside the window
    /// corrupts the firmware's SD traffic (the physical v8c run showed it as
    /// a boot card error). The XPP wrapper therefore draws a programming
    /// window; this pins the shape: FIFO accepted, inhibit still asserted,
    /// transfer complete absent, the next command refused until the window
    /// has passed, idle and complete after it.
    #[test]
    fn card_programming_busy_gates_commands_after_a_pio_write() {
        let base = 0xfff92100;
        let registers = base + 0x100;
        let card = Card::new(CardOptions {
            sectors: 0x800000,
            max_dirty_sectors: 64,
        })
        .unwrap();
        let options = Options {
            base,
            register_offset: 0x100,
            transfer_ticks: 10,
            clock_ticks: 2,
            reset_ticks: 3,
            rca: 1,
            ram_bytes: 0x10000,
            high_speed: false,
            ram_banks: vec![],
            latency: None,
        };
        let mut d = Controller::new(options, card, Contacts::new(true, false), None).unwrap();
        let mut h = TestHost::new();
        write(&mut d, &mut h, base, 1);
        advance(&mut d, &mut h, 3);
        write(&mut d, &mut h, registers + 0x2c, 0x3f03);
        advance(&mut d, &mut h, 8);
        write(&mut d, &mut h, registers + 0x2c, 0x3f07);
        write(&mut d, &mut h, registers + 0x28, 0xf00);
        write(&mut d, &mut h, registers + 0x34, 0xffffffff);
        // Commands retire after the card's response window, well past the
        // model's transfer ticks; advance until the completion interrupt, as
        // the stock driver's status-poll loop does.
        let command = |d: &mut Controller, h: &mut TestHost, word, arg| {
            write(d, h, registers + 0x30, 0xffffffff);
            write(d, h, registers + 8, arg);
            write(d, h, registers + 12, word);
            for _ in 0..40 {
                let now = h.now + 10;
                advance(d, h, now);
                if read(d, h, registers + 0x30) & 1 != 0 {
                    break;
                }
            }
            assert_ne!(read(d, h, registers + 0x30) & 1, 0);
            write(d, h, registers + 0x30, 0xffffffff);
            advance(d, h, h.now + 10); // the buffer-ready transition
        };
        for (word, arg) in [
            (0, 0),
            (0x081a0000, 0x1aa),
            (0x371a0000, 0),
            (0x29020000, 0x40100000),
            (0x02090000, 0),
            (0x031a0000, 0),
            (0x071b0000, 0x10600),
            (0x101a0000, 512),
            (0x371a0000, 0x10600),
            (0x061a0000, 2),
        ] {
            command(&mut d, &mut h, word, arg);
        }
        write(&mut d, &mut h, registers + 4, 0x10200);
        command(&mut d, &mut h, 0x183a0000, 7); // CMD24 single-block write
        let pushed = h.now;
        for i in 0..128 {
            write(&mut d, &mut h, registers + 0x20, 0x5a5a0000 + i);
        }
        advance(&mut d, &mut h, pushed + 1);
        assert_eq!(
            read(&mut d, &mut h, registers + 0x24) & 3,
            3,
            "inhibit during programming"
        );
        assert_eq!(
            read(&mut d, &mut h, registers + 0x30) & 2,
            0,
            "no transfer complete yet"
        );
        let mut cx = h.cx();
        d.write(&mut cx, registers + 12, 4, 0x113a0010); // the next command, issued early
        let refusal = cx
            .refusal()
            .expect("a command inside the programming window is refused");
        assert!(
            refusal.contains("CMD24") || refusal.contains("idle"),
            "{refusal}"
        );
        advance(&mut d, &mut h, pushed + 20); // the block-complete transition
        advance(&mut d, &mut h, pushed + 600); // past the 500-tick programming window
        assert_eq!(
            read(&mut d, &mut h, registers + 0x30) & 2,
            2,
            "transfer complete follows busy"
        );
        assert_eq!(read(&mut d, &mut h, registers + 0x24) & 3, 0);
    }

    #[test]
    fn vendor_words_read_back_and_a_reset_pulse_clears_the_sdhci_bank() {
        let base = 0xfff92000;
        let card = Card::new(CardOptions {
            sectors: 0x800000,
            max_dirty_sectors: 4,
        })
        .unwrap();
        let options = Options {
            base,
            register_offset: 0x200,
            transfer_ticks: 10,
            clock_ticks: 2,
            reset_ticks: 3,
            rca: 1,
            ram_bytes: 0x10000,
            high_speed: false,
            ram_banks: vec![],
            latency: None,
        };
        let mut gates = crate::resets::Gates::new(0xfff0a000).unwrap();
        let mut d = Controller::new(options, card, Contacts::new(true, false), None)
            .unwrap()
            .with_reset(gates.sd_reset(0).unwrap());
        let mut h = TestHost::new();
        write(&mut d, &mut h, base + 0x20, 0x8770);
        write(&mut d, &mut h, base + 0x24, 0x790080c);
        write(&mut d, &mut h, base + 0xec, 1);
        assert_eq!(read(&mut d, &mut h, base + 0x24), 0x790080c);
        write(&mut d, &mut h, base + 0x10, 0x1000501);
        assert_eq!(read(&mut d, &mut h, base + 0x10), 0x5000501);
        write(&mut d, &mut h, base + 0x10, 0x501);
        assert_eq!(read(&mut d, &mut h, base + 0x10), 0x501);
        let half = |d: &mut Controller, h: &mut TestHost, offset: u64, value: Option<u64>| {
            let mut cx = h.cx();
            let result = match value {
                Some(v) => {
                    d.write(&mut cx, base + 0x200 + offset, 2, v);
                    0
                }
                None => d.read(&mut cx, base + 0x200 + offset, 2),
            };
            assert!(cx.refusal().is_none(), "{:?}", cx.refusal());
            result
        };
        half(&mut d, &mut h, 0x28, Some(0xbfc0));
        half(&mut d, &mut h, 0x3e, Some(0x107));
        let saved = d.checkpoint().unwrap();
        let gates_saved = gates.save();
        write(&mut gates, &mut h, 0xfff0a01c, 0x40000);
        write(&mut gates, &mut h, 0xfff0a01c, 0);
        assert_eq!(half(&mut d, &mut h, 0x3e, None), 0);
        assert_eq!(half(&mut d, &mut h, 0x28, None), 0);
        assert_eq!(read(&mut d, &mut h, base + 0x20), 0x8770);
        gates.restore(&gates_saved).unwrap();
        d.restore_checkpoint(&saved).unwrap();
        assert_eq!(half(&mut d, &mut h, 0x3e, None), 0x107);
    }

    #[test]
    fn fingerprint_includes_the_host_and_wrapper_words() {
        use fujimod_emulator_devices::Device;
        let controller = || {
            let card = Card::new(CardOptions {
                sectors: 0x800000,
                max_dirty_sectors: 4,
            })
            .unwrap();
            let options = Options {
                base: 0x80000,
                register_offset: 0x100,
                transfer_ticks: 10,
                clock_ticks: 2,
                reset_ticks: 3,
                rca: 1,
                ram_bytes: 0x10000,
                high_speed: false,
                ram_banks: vec![],
                latency: None,
            };
            Controller::new(options, card, Contacts::new(true, false), None).unwrap()
        };
        let mut a = controller();
        let b = controller();
        assert_eq!(a.fingerprint().unwrap(), b.fingerprint().unwrap());
        a.vendor.insert(0x10, 1);
        assert_ne!(a.fingerprint().unwrap(), b.fingerprint().unwrap());
    }
}
