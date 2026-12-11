//! The declared X-Pro2 input-capture bank: the page the driver polls and
//! acknowledges beside the DMA destination its transmit port presents to the
//! PL330. The exchange is observed on X-Pro2 5.11: the startup worker stores
//! two words to the channel's transmit register through the PL330, polls the
//! channel's status word and waits for the bank's status line. A body
//! declares the endpoint as its hardware input (`capture`); where it is
//! undeclared the page stays unmapped and a boot that reaches it refuses.
//!
//! The model answers only the located words: every channel frame's control
//! word reads back what was written, every status word reads its bits and
//! clears bits 0 and 16 by write-back, and an unlocated word in the page is
//! still refused. A transmit word only produces a completion when its pair
//! arrives, `completion_ticks` after the second; that delay is a declared
//! bracketed test value, not measured hardware timing.
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_ip_arm::pl330;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Declared endpoint: the bank page that holds the channel registers, the
/// channel whose transmit register the DMA program stores to, the interrupt
/// line the bank's status output drives, and how long a request waits for its
/// answer.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    /// Base of the input-capture bank page that holds the channel registers.
    pub base: u64,
    /// Channel whose transmit register the DMA program stores to.
    pub channel: u8,
    /// Interrupt line the bank's status output drives.
    pub irq: u32,
    /// Ticks between an admitted request and its answer. Declared, not measured.
    pub completion_ticks: u64,
}

/// The DMA end of the declared data port. The DMA source and the register
/// device share only a count of complete words; no guest PC, call site or
/// firmware state selects a completion. A bus-master write has no device
/// context, so this only records the arrival and the device services it.
#[derive(Clone)]
pub struct Transmit {
    /// The channel's transmit register, from the declaration.
    word: u64,
    words: Arc<Mutex<u64>>,
}
impl pl330::Source for Transmit {
    fn contains(&self, address: u64, len: usize) -> bool {
        address == self.word && (4..=12).contains(&len) && len.is_multiple_of(4)
    }
    fn read(&self, _: u64, _: usize) -> Result<Vec<u8>, String> {
        Err("X-Pro2 channel-2 data port is write-only".into())
    }
    fn writable(&self) -> bool {
        true
    }
    fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        if !self.contains(address, bytes.len()) {
            return Err("Invalid X-Pro2 channel-2 data-port write".into());
        }
        // A bus-master burst of N words is N transmit words; the guest's stock
        // program brings exactly two, one request.
        let mut held = self
            .words
            .lock()
            .map_err(|_| "X-Pro2 channel-2 port lock poisoned")?;
        *held = held
            .checked_add(u64::try_from(bytes.len() / 4).map_err(|_| "word count overflow")?)
            .ok_or("X-Pro2 channel-2 word count overflow")?;
        Ok(())
    }
}

/// Kind of an answered word in the bank page.
#[derive(Clone, Copy, PartialEq)]
enum Word {
    /// A word that reads back what the driver wrote.
    Stored,
    /// A per-channel status word, cleared by writing its bits back.
    Status,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BankState {
    /// Answered words of the page, by offset: stored writes and status bits.
    registers: BTreeMap<u64, u32>,
    completions: Vec<u64>,
    /// Words admitted since the last complete two-word request. The stock DMA
    /// program stores two words per request, so a lone word is not a request
    /// and waits for its partner rather than answering or failing.
    #[serde(default)]
    pending: u8,
}

/// CPU-visible registers of the declared capture bank. The observed status
/// word is write-one-to-clear for bits 0 and 16; this model produces only bit
/// 0 and drives the bank's declared status line with it.
pub struct Channel2 {
    base: u64,
    /// Offset of the status word of the channel the declaration names, the only
    /// one this model produces a completion for.
    transmit_status: u64,
    /// Line the bank's status output drives.
    irq: u32,
    completion_ticks: u64,
    port: Transmit,
    state: BankState,
}
impl Channel2 {
    pub const WINDOW: u64 = 0x100;
    const CHANNELS: u64 = 5;
    const CHANNEL_STRIDE: u64 = 0x20;
    const CONTROL: u64 = 0xa0;
    const ACK: u32 = 1 | (1 << 16);

    /// Which words of the page the guest can reach. Every channel frame carries
    /// a control word the driver writes before submitting and a status word it
    /// polls and clears by writing bits back; the bank control word at 0xa0
    /// reads back what was written. Nothing else in the page is located, so
    /// nothing else is answered, and an access to it is still refused.
    fn word(offset: u64) -> Option<Word> {
        if offset == Self::CONTROL {
            return Some(Word::Stored);
        }
        if offset >= Self::CHANNELS * Self::CHANNEL_STRIDE {
            return None;
        }
        match offset % Self::CHANNEL_STRIDE {
            0 => Some(Word::Stored),
            0xc => Some(Word::Status),
            _ => None,
        }
    }

    pub fn new(declared: &Options) -> Result<(Self, Arc<Transmit>), String> {
        if declared.completion_ticks == 0 {
            return Err("X-Pro2 channel-2 completion requires nonzero ticks".into());
        }
        if !declared.base.is_multiple_of(0x1000) || declared.channel >= 5 {
            return Err(
                "X-Pro2 channel-2 endpoint needs a page-aligned bank and channel 0-4".into(),
            );
        }
        let word = declared.base + u64::from(declared.channel) * Self::CHANNEL_STRIDE + 4;
        let port = Arc::new(Transmit {
            word,
            words: Arc::new(Mutex::new(0)),
        });
        Ok((
            Self {
                base: declared.base,
                transmit_status: u64::from(declared.channel) * Self::CHANNEL_STRIDE + 0xc,
                irq: declared.irq,
                completion_ticks: declared.completion_ticks,
                port: (*port).clone(),
                state: BankState::default(),
            },
            port,
        ))
    }
    fn offset(&self, address: u64, size: u8) -> Option<u64> {
        (size == 4 && address & 3 == 0)
            .then(|| address.checked_sub(self.base))
            .flatten()
            .filter(|offset| *offset < Self::WINDOW)
    }
    fn status(&self, offset: u64) -> u32 {
        *self.state.registers.get(&offset).unwrap_or(&0)
    }
    fn update_irq(&self, cx: &mut Cx<'_>) {
        cx.set_irq(self.irq, self.status(self.transmit_status) & 1 != 0);
    }
    fn take_words(&self) -> Result<u64, String> {
        let mut words = self
            .port
            .words
            .lock()
            .map_err(|_| "X-Pro2 channel-2 port lock poisoned")?;
        Ok(std::mem::take(&mut *words))
    }
    fn check(&self, state: &BankState) -> Result<(), String> {
        let _ = self;
        if state.completions.windows(2).any(|pair| pair[0] > pair[1])
            || state.pending > 1
            || !state
                .registers
                .keys()
                .all(|offset| Self::word(*offset).is_some())
        {
            return Err("Invalid X-Pro2 channel-2 checkpoint".into());
        }
        Ok(())
    }
}
impl Device for Channel2 {
    fn name(&self) -> &'static str {
        "xpro2-channel-2"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Some(offset) = self.offset(address, size) else {
            cx.unmodeled();
            return 0;
        };
        match Self::word(offset) {
            Some(Word::Status) => u64::from(self.status(offset)),
            Some(Word::Stored) => u64::from(self.status(offset)),
            None => {
                cx.unmodeled();
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some(offset) = self.offset(address, size) else {
            return cx.unmodeled();
        };
        let Ok(value) = u32::try_from(value) else {
            return cx.unmodeled();
        };
        match Self::word(offset) {
            // Write-one-to-clear on the observed bits: the acknowledgement the
            // discovery trace recorded the driver performing.
            Some(Word::Status) => {
                let cleared = self.status(offset) & !(value & Self::ACK);
                self.state.registers.insert(offset, cleared);
                self.update_irq(cx);
            }
            Some(Word::Stored) => {
                self.state.registers.insert(offset, value);
            }
            None => cx.unmodeled(),
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        let words = match self.take_words() {
            Ok(words) => words,
            Err(error) => return cx.fail(error),
        };
        let words = words + u64::from(self.state.pending);
        self.state.pending = (words % 2) as u8;
        for _ in 0..words / 2 {
            let Some(deadline) = cx.now().checked_add(self.completion_ticks) else {
                return cx.fail("X-Pro2 channel-2 completion deadline overflow");
            };
            self.state.completions.push(deadline);
        }
        let complete = self
            .state
            .completions
            .partition_point(|deadline| *deadline <= cx.now());
        if complete != 0 {
            self.state.completions.drain(..complete);
            let next = self.status(self.transmit_status) | 1;
            self.state.registers.insert(self.transmit_status, next);
            self.update_irq(cx);
        }
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        if self.port.words.lock().ok().is_some_and(|words| *words != 0) {
            Some(now)
        } else {
            self.state.completions.first().copied()
        }
    }
    fn save(&self) -> serde_json::Value {
        serde_json::to_value(&self.state).unwrap_or(serde_json::Value::Null)
    }
    fn restore(&mut self, value: &serde_json::Value) -> Result<(), String> {
        let state: BankState =
            serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
        self.check(&state)?;
        self.state = state;
        Ok(())
    }
    fujimod_emulator_devices::checkpoint_state!(state: BankState, Self::check);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::{TestHost, advance, read, write};
    use fujimod_emulator_ip_arm::pl330::{Pl330, Source, Throughput};

    const BANK: u64 = 0xfff2_f000;
    const LINE: u32 = 90;
    const DMA: u64 = 0xfff1_b000;
    const STATUS: u64 = BANK + 2 * 0x20 + 0xc;
    const WORD: u64 = BANK + 2 * 0x20 + 4;

    fn declared(ticks: u64) -> Options {
        Options {
            base: BANK,
            channel: 2,
            irq: LINE,
            completion_ticks: ticks,
        }
    }
    fn level(host: &TestHost) -> bool {
        *host.levels.get(&(0, LINE)).unwrap_or(&false)
    }
    fn host() -> TestHost {
        TestHost {
            ram: vec![0; 0x2000],
            ..TestHost::default()
        }
    }

    /// A board fragment whose only DMA destination is the declared port.
    fn rig() -> (TestHost, Pl330, Channel2) {
        let (device, port) = Channel2::new(&declared(145)).unwrap();
        let dma = Pl330::new(
            DMA,
            vec![207],
            vec![port as std::sync::Arc<_>],
            Throughput {
                setup_ticks: 1,
                bytes_per_tick: 1,
            },
        )
        .unwrap();
        (host(), dma, device)
    }

    /// DMAMOV SAR RAM, DAR the channel's transmit register, CCR 4-byte words,
    /// then `stores` copies of DMALD; DMAWFP; DMASTPS, then DMAFLUSHP; DMAWMB;
    /// DMASEV 0; DMAEND. Two of them are the request the stock program makes.
    pub(crate) fn program(stores: usize) -> Vec<u8> {
        let mut program = vec![0xbc, 0];
        program.extend(0x1000u32.to_le_bytes());
        program.extend([0xbc, 2]);
        program.extend((WORD as u32).to_le_bytes());
        program.extend([0xbc, 1]);
        // Source and destination width 4 bytes, one beat per store, source
        // advancing and the destination register fixed.
        program.extend(0x0081_0205u32.to_le_bytes());
        for _ in 0..stores {
            program.extend([0x04, 0x30, 5 << 3, 0x29, 5 << 3]);
        }
        program.extend([0x38, 5, 0x13, 0x34, 0, 0]);
        program
    }

    /// Trigger the controller, then step the tick clock and serve the engine
    /// until its stores have arrived, and report the tick the last one landed
    /// on. The controller publishes no deadline of its own: a guest polls its
    /// status, so the test steps ticks.
    fn run_stores(h: &mut TestHost, dma: &mut Pl330, port: &Transmit, expected: u64) -> u64 {
        // The start bit ran the program until the engine parked, and each tick
        // the runtime delivers the wake-up the engine scheduled for its thread.
        let mut now = h.now;
        let mut landed = None;
        loop {
            now += 1;
            h.now = now;
            let mut cx = Cx::new(h, 0, 0, 0);
            dma.event(&mut cx, 0);
            assert_eq!(cx.refusal(), None, "the stores reach the port");
            drop(cx);
            if landed.is_none() && *port.words.lock().unwrap() >= expected {
                landed = Some(now);
            }
            // Let the program finish: the guest's own sequence signals an event
            // and ends after the stores.
            if dma.save()["threads"][0]["running"] == serde_json::Value::Bool(false) {
                return landed.unwrap_or_else(|| {
                    panic!(
                        "the transfer ended without storing its {expected} words: {}",
                        dma.save()
                    )
                });
            }
            assert!(
                now < 60,
                "the transfer never stored its {expected} words: {}",
                dma.save()
            );
        }
    }

    fn start(h: &mut TestHost, dma: &mut Pl330, device: &Channel2, stores: usize) -> u64 {
        h.ram[0x1000..0x1010].copy_from_slice(&(0..16u8).map(|i| i + 1).collect::<Vec<_>>());
        let program = program(stores);
        h.ram[0x100..0x100 + program.len()].copy_from_slice(&program);
        write(dma, h, DMA + 0x20, 2);
        write(dma, h, DMA + 0xd08, 0xa20000);
        write(dma, h, DMA + 0xd0c, 0x100);
        write(dma, h, DMA + 0xd04, 0);
        h.now = 5;
        let started = run_stores(h, dma, &device.port, u64::try_from(stores).unwrap());
        assert!(
            started > 5,
            "a paced transfer takes ticks, it is not instantaneous"
        );
        started
    }

    /// A lone transmit word is not a request: it waits for its partner. The
    /// pair answers after the declared delay and drives the declared line; the
    /// acknowledgement the guest performs drops it again.
    #[test]
    fn one_word_waits_a_pair_answers_and_an_acknowledgement_clears_the_line() {
        let (mut device, port) = Channel2::new(&declared(100)).unwrap();
        let mut h = host();
        assert_eq!(port.word, WORD);
        assert!(
            port.write(WORD + 4, &[0; 4]).is_err(),
            "the neighbouring channel"
        );
        assert!(
            port.write(WORD, &[0; 3]).is_err(),
            "a register-sized access"
        );
        assert_eq!(device.next_deadline(10), None, "nothing is pending");

        port.write(WORD, &[1, 2, 3, 4]).unwrap();
        assert_eq!(
            device.next_deadline(10),
            Some(10),
            "the word is served at once"
        );
        advance(&mut device, &mut h, 10);
        assert_eq!(
            read(&mut device, &mut h, STATUS),
            0,
            "one word is no request"
        );
        assert!(!level(&h), "and no line");
        assert_eq!(
            device.next_deadline(11),
            None,
            "it waits instead of timing out"
        );

        port.write(WORD, &[5, 6, 7, 8]).unwrap();
        advance(&mut device, &mut h, 11);
        assert_eq!(device.next_deadline(11), Some(111), "the declared delay");
        assert_eq!(read(&mut device, &mut h, STATUS), 0, "not before it");
        advance(&mut device, &mut h, 111);
        assert_eq!(read(&mut device, &mut h, STATUS), 1);
        assert!(level(&h), "the bank drives its status line");
        write(&mut device, &mut h, STATUS, 1);
        assert_eq!(read(&mut device, &mut h, STATUS), 0);
        assert!(!level(&h), "the acknowledgement drops it");
    }

    /// A real PL330 program storing the stock two words through the port the
    /// board gave the controller answers the request the guest waits on, raises
    /// its line, and the guest's own acknowledgement drops it again.
    #[test]
    fn a_real_pl330_request_of_two_words_completes_and_the_guest_acknowledges() {
        let (mut h, mut dma, mut device) = rig();
        let started = start(&mut h, &mut dma, &device, 2);
        assert_eq!(
            *device.port.words.lock().unwrap(),
            2,
            "the program's two stores arrived as two transmit words"
        );
        // The controller finished the program on its own; the tick the second
        // store landed on is where the bank's request begins.

        // The runtime serves the device because the port holds words.
        assert_eq!(device.next_deadline(started), Some(started));
        advance(&mut device, &mut h, started);
        assert_eq!(
            device.next_deadline(started),
            Some(started + 145),
            "the declared delay"
        );
        assert_eq!(read(&mut device, &mut h, STATUS), 0, "not before the delay");
        advance(&mut device, &mut h, started + 145);
        assert_eq!(read(&mut device, &mut h, STATUS), 1);
        assert!(level(&h), "IRQ 90 is raised for the guest");
        // The driver polls every channel's status, not only the channel it
        // transmits on. One that never transmitted answers zero, and writing
        // its bits back is not an acknowledgement of this request.
        assert_eq!(read(&mut device, &mut h, BANK + 0xc), 0);
        assert_eq!(read(&mut device, &mut h, BANK + 0x2c), 0);
        write(&mut device, &mut h, BANK + 0xc, Channel2::ACK);
        assert_eq!(read(&mut device, &mut h, STATUS), 1);
        assert!(level(&h), "another channel's status was all it cleared");
        write(&mut device, &mut h, STATUS, 1);
        assert_eq!(read(&mut device, &mut h, STATUS), 0);
        assert!(!level(&h), "the guest's acknowledgement drops the line");
    }

    /// One store is a word without a request: it waits for its partner, and the
    /// waiting request is answered when that partner arrives.
    #[test]
    fn one_pl330_store_leaves_the_bank_waiting() {
        let (mut h, mut dma, mut device) = rig();
        let started = start(&mut h, &mut dma, &device, 1);
        assert_eq!(
            *device.port.words.lock().unwrap(),
            1,
            "one store is one word"
        );
        advance(&mut device, &mut h, started);
        assert_eq!(
            read(&mut device, &mut h, STATUS),
            0,
            "one word is no request"
        );
        assert!(!level(&h));
        assert_eq!(
            device.next_deadline(started + 1),
            None,
            "it waits, it does not time out"
        );
        let port = device.port.clone();
        port.write(WORD, &[0x55, 0x66, 0x77, 0x88]).unwrap();
        advance(&mut device, &mut h, started + 1);
        assert_eq!(device.next_deadline(started + 1), Some(started + 146));
    }

    #[test]
    fn a_declaration_needs_a_page_a_channel_and_a_delay() {
        for declaration in [
            {
                let mut d = declared(100);
                d.base = 0xfff2_f004;
                d
            },
            {
                let mut d = declared(100);
                d.channel = 5;
                d
            },
            declared(0),
        ] {
            assert!(Channel2::new(&declaration).is_err(), "{declaration:?}");
        }
    }
}
