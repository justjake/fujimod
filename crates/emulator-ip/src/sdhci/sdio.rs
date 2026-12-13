//! The SDIO host interface used by SoC wrappers and supplied by a registered model.
use fujimod_emulator_devices::{Cx, Device, bus::InterruptLine};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub transfer_ticks: u64,
    pub clock_ticks: u64,
    pub rca: u16,
    pub ram_bytes: u64,
}

pub trait Host: Device {
    fn hardware_reset(&mut self, cx: &mut Cx<'_>) -> Result<(), String>;
}

pub type Constructor =
    fn(u64, &'static str, Options, Value, InterruptLine) -> Result<Box<dyn Host>, String>;
static CONSTRUCTOR: OnceLock<Constructor> = OnceLock::new();

pub fn register(constructor: Constructor) {
    CONSTRUCTOR.get_or_init(|| constructor);
}

pub fn build(
    base: u64,
    name: &'static str,
    options: Options,
    module: Value,
    irq: InterruptLine,
) -> Result<Box<dyn Host>, String> {
    let constructor = CONSTRUCTOR
        .get()
        .ok_or("SDIO host constructor is not registered")?;
    constructor(base, name, options, module, irq)
}

/// For commands without a data phase, direction, DMA, block count enable and
/// multiple-block selection can remain from the preceding transfer. Preserve
/// Auto CMD and reserved bits so strict command validation can reject them.
/// Linux 4.9.92 drivers/mmc/host/sdhci.c, sdhci_set_transfer_mode.
pub fn command_without_data(word: u32) -> u32 {
    word & !0x33
}

/// Checked CMD53 argument and host block-register agreement. Endpoint policy
/// still decides which functions, addresses and increment modes are supported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub write: bool,
    pub function: u8,
    pub increment: bool,
    pub address: u32,
    pub block_mode: bool,
    pub bytes: usize,
}

impl Transfer {
    /// `function_block_size` is the selected function's current FBR value.
    /// The caller supplies the effective host block size (without SDMA boundary
    /// bits), host block count, and staging-buffer ceiling. Byte mode count zero
    /// means 512 bytes. Indefinite block mode is unsupported.
    ///
    /// CMD53 fields follow Linux v6.18 `drivers/mmc/core/sdio_ops.c`:
    /// <https://github.com/torvalds/linux/blob/v6.18/drivers/mmc/core/sdio_ops.c>
    pub fn decode(
        argument: u32,
        host_block_size: u16,
        host_block_count: u16,
        function_block_size: u16,
        max_bytes: usize,
    ) -> Result<Self, String> {
        let block_mode = argument & (1 << 27) != 0;
        let count = (argument & 511) as usize;
        let bytes = if block_mode {
            if count == 0
                || function_block_size == 0
                || host_block_size != function_block_size
                || usize::from(host_block_count) != count
            {
                return Err("CMD53 block size or count mismatch".into());
            }
            count
                .checked_mul(usize::from(function_block_size))
                .ok_or("CMD53 size overflow")?
        } else {
            let bytes = if count == 0 { 512 } else { count };
            if usize::from(host_block_size) != bytes || host_block_count != 0 {
                return Err("CMD53 byte size or host block count mismatch".into());
            }
            bytes
        };
        if bytes > max_bytes {
            return Err("CMD53 exceeds transfer buffer".into());
        }
        Ok(Self {
            write: argument & (1 << 31) != 0,
            function: ((argument >> 28) & 7) as u8,
            increment: argument & (1 << 26) != 0,
            address: (argument >> 9) & 0x1ffff,
            block_mode,
            bytes,
        })
    }

    /// Validate a combined SDHCI word and its block registers. Linux 4.9.92
    /// mmc_io_rw_extended always programs one host block in byte mode, and
    /// sdhci_set_transfer_mode can use single-block DMA for a one-block
    /// CMD53. The SDIO argument determines byte vs block addressing.
    pub fn decode_dma(
        word: u32,
        argument: u32,
        host_block_size: u16,
        host_block_count: u16,
        function_block_size: u16,
        max_bytes: usize,
    ) -> Result<Self, String> {
        // X-E5 1.12 DHD uses SDHCI MULTI + BLOCK_COUNT_ENABLE even for
        // a four-byte CMD53 with one host block. Neither bit changes the
        // SDIO mode. Reject partial encodings in validate_dma_word.
        let single = host_block_count == 1 && matches!(word & 0x22, 0 | 0x22);
        let blocks = argument & (1 << 27) != 0;
        let count = if single && !blocks {
            0
        } else {
            host_block_count
        };
        let transfer = Self::decode(
            argument,
            host_block_size,
            count,
            function_block_size,
            max_bytes,
        )?;
        // A single block still has to match the programmed FBR and the
        // command count. Only the host transfer-mode bits differ.
        let canonical = match (single, blocks) {
            (true, true) => word | 0x22,
            (true, false) => word & !0x22,
            _ => word,
        };
        transfer.validate_dma_word(canonical)?;
        Ok(transfer)
    }

    /// Strict combined SDHCI command/transfer-mode word for the supported DMA
    /// subset. Checks the data direction against CMD53 and excludes auto-CMD,
    /// unsupported response modes, and PIO. Hosts can validate PIO separately.
    pub fn validate_dma_word(&self, word: u32) -> Result<(), String> {
        let expected =
            0x353a0001 | if self.write { 0 } else { 0x10 } | if self.block_mode { 0x22 } else { 0 };
        if word != expected {
            return Err("unsupported CMD53 DMA command or direction".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::Transfer;
    fn argument(function: u32, increment: bool, blocks: bool, count: u32) -> u32 {
        (function << 28)
            | (u32::from(increment) << 26)
            | (u32::from(blocks) << 27)
            | (0x8000 << 9)
            | count
    }
    #[test]
    fn independent_functions_and_address_modes() {
        let f1 = Transfer::decode(argument(1, true, true, 2), 64, 2, 64, 1024).unwrap();
        assert_eq!(
            (f1.function, f1.increment, f1.bytes, f1.address),
            (1, true, 128, 0x8000)
        );
        let f2 = Transfer::decode(argument(2, false, true, 2), 512, 2, 512, 1024).unwrap();
        assert_eq!((f2.function, f2.increment, f2.bytes), (2, false, 1024));
        assert!(Transfer::decode(argument(1, true, true, 2), 512, 2, 64, 1024).is_err());
    }
    #[test]
    fn byte_zero_count_and_direction() {
        for write in [false, true] {
            let arg = argument(2, false, false, 0) | (u32::from(write) << 31);
            let t = Transfer::decode(arg, 512, 0, 0, 512).unwrap();
            assert_eq!(t.bytes, 512);
            assert_eq!(t.write, write);
            let word = if write { 0x353a0001 } else { 0x353a0011 };
            assert!(t.validate_dma_word(word).is_ok());
            for bad in [word ^ 0x10, word & !1, word | 4, word ^ (1 << 24)] {
                assert!(t.validate_dma_word(bad).is_err());
            }
        }
    }
    #[test]
    fn single_block_dma_preserves_sdio_mode_and_requires_exact_counts() {
        for block in [false, true] {
            let arg = argument(1, true, block, if block { 1 } else { 64 });
            let decode = |word, count| Transfer::decode_dma(word, arg, 64, count, 64, 128);
            let t = decode(0x353a0011, 1).unwrap();
            assert_eq!((t.block_mode, t.bytes), (block, 64));
            assert!(decode(0x353a0011, 2).is_err());
            for bad in [0x353a0010, 0x353a0001, 0x353a0015, 0x353a0031, 0x353a0013] {
                assert!(decode(bad, 1).is_err());
            }
        }
        let two = argument(1, true, true, 2);
        assert!(Transfer::decode_dma(0x353a0011, two, 64, 2, 64, 128).is_err());
        assert!(Transfer::decode_dma(0x353a0011, two, 64, 1, 64, 128).is_err());
        assert!(Transfer::decode_dma(0x353a0033, two, 64, 2, 64, 128).is_ok());
    }

    #[test]
    fn counted_byte_mode_is_exactly_one_host_block() {
        for write in [false, true] {
            let word = if write { 0x353a0023 } else { 0x353a0033 };
            let arg = argument(1, true, false, 4) | (u32::from(write) << 31);
            let decode = |word, size, count| Transfer::decode_dma(word, arg, size, count, 64, 4);
            let t = decode(word, 4, 1).unwrap();
            assert_eq!((t.block_mode, t.bytes, t.write), (false, 4, write));
            for (size, count) in [(4, 0), (4, 2), (2, 2), (3, 1)] {
                assert!(decode(word, size, count).is_err());
            }
            for bad in [word ^ 0x10, word & !1, word | 4, word & !2, word & !0x20] {
                assert!(decode(bad, 4, 1).is_err());
            }
        }
    }

    #[test]
    fn invalid_sizes_counts_and_block_words() {
        let arg = argument(1, true, true, 2);
        for (size, count, function_size, max) in [
            (64, 1, 64, 128),
            (64, 2, 0, 128),
            (0, 2, 0, 128),
            (64, 2, 64, 127),
        ] {
            assert!(Transfer::decode(arg, size, count, function_size, max).is_err());
        }
        assert!(Transfer::decode(argument(1, true, true, 0), 64, 0, 64, 1024).is_err());
        assert!(Transfer::decode(argument(1, true, false, 3), 4, 0, 64, 1024).is_err());
        assert!(Transfer::decode(argument(1, true, false, 3), 3, 1, 64, 1024).is_err());
        let t = Transfer::decode(arg, 64, 2, 64, 128).unwrap();
        assert!(t.validate_dma_word(0x353a0033).is_ok());
        assert!(t.validate_dma_word(0x353a0023).is_err());
        assert!(t.validate_dma_word(0x353a0011).is_err());
    }
}

/// Selection state for an explicitly declared IO-only SDIO device.
/// Variant serialization matches the existing SDIO host checkpoint state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Idle,
    Ready,
    Standby,
    Transfer,
}

impl State {
    /// Plan only CMD5, CMD3, and CMD7 with the host's strict command words.
    /// `voltage` is one normal OCR supply bit (bits 8..=23). No memory-present,
    /// 1.8 V switching, or negotiated alternative voltage is synthesized.
    pub fn select(
        self,
        word: u32,
        arg: u32,
        functions: u8,
        voltage: u32,
        rca: u16,
    ) -> Result<(Self, u32), String> {
        if !(1..=7).contains(&functions)
            || rca == 0
            || voltage.count_ones() != 1
            || voltage & !0x00ff_ff00 != 0
        {
            return Err("invalid SDIO selection identity or voltage".into());
        }
        let address = u32::from(rca) << 16;
        match (word, self) {
            // SDIO Simplified Specification 3.00 §§3.2–3.3, Table 3-1.
            // The host can offer multiple VDD windows. R4 reports the device's
            // window, never the union. Leave S18A clear even when S18R is set.
            (0x0502_0000, Self::Idle | Self::Ready)
                if arg & !0x01ff_ff00 == 0 && (arg & 0x00ff_ff00 == 0 || arg & voltage != 0) =>
            {
                let ready = arg & voltage != 0;
                Ok((
                    if ready { Self::Ready } else { Self::Idle },
                    (u32::from(functions) << 28) | voltage | if ready { 1 << 31 } else { 0 },
                ))
            }
            (0x031a_0000, Self::Ready) if arg == 0 => Ok((Self::Standby, address)),
            // Linux 4.9.92 mmc_ops.c _mmc_select_card requests R1. Hosts
            // using R1b additionally wait for the busy phase to complete.
            (0x071a_0000 | 0x071b_0000, Self::Standby | Self::Transfer) if arg == address => {
                Ok((Self::Transfer, 0x900))
            }
            (0x071b_0000, Self::Standby | Self::Transfer) if arg == 0 => Ok((Self::Standby, 0x600)),
            _ => Err("unsupported SDIO selection command or state".into()),
        }
    }
}

#[cfg(test)]
mod selection_tests {
    use super::State;
    const VOLTAGE: u32 = 0x20_0000;
    const RCA: u16 = 0x1234;
    #[test]
    fn one_and_two_function_selection_and_deselection() {
        for functions in [1, 2] {
            let select =
                |state: State, word, arg| state.select(word, arg, functions, VOLTAGE, RCA).unwrap();
            let identity = (u32::from(functions) << 28) | VOLTAGE;
            assert_eq!(select(State::Idle, 0x0502_0000, 0), (State::Idle, identity));
            assert_eq!(
                select(State::Idle, 0x0502_0000, VOLTAGE),
                (State::Ready, identity | 0x8000_0000)
            );
            assert_eq!(
                select(State::Ready, 0x0502_0000, 0),
                (State::Idle, identity)
            );
            assert_eq!(
                select(State::Ready, 0x0502_0000, VOLTAGE),
                (State::Ready, identity | 0x8000_0000)
            );
            assert_eq!(
                select(State::Ready, 0x031a_0000, 0),
                (State::Standby, 0x1234_0000)
            );
            assert_eq!(
                select(State::Standby, 0x071b_0000, 0x1234_0000),
                (State::Transfer, 0x900)
            );
            assert_eq!(
                select(State::Transfer, 0x071b_0000, 0x1234_0000),
                (State::Transfer, 0x900)
            );
            assert_eq!(
                select(State::Transfer, 0x071b_0000, 0),
                (State::Standby, 0x600)
            );
            assert_eq!(
                select(State::Standby, 0x071b_0000, 0),
                (State::Standby, 0x600)
            );
        }
    }
    #[test]
    fn host_voltage_range_and_optional_signaling_request_do_not_expand_r4() {
        for functions in [1, 2] {
            let r4 = (u32::from(functions) << 28) | VOLTAGE;
            for request in [0, 1 << 24] {
                let (state, reply) = State::Idle
                    .select(0x0502_0000, request, functions, VOLTAGE, RCA)
                    .unwrap();
                assert_eq!((state, reply), (State::Idle, r4));
                let offer = request | 0x0030_0000;
                assert_eq!(
                    state
                        .select(0x0502_0000, offer, functions, VOLTAGE, RCA)
                        .unwrap(),
                    (State::Ready, r4 | (1 << 31))
                );
                assert!(
                    state
                        .select(0x0502_0000, request | 0x18_0000, functions, VOLTAGE, RCA)
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn invalid_identity_voltage_and_command_order() {
        for (functions, voltage, rca) in [
            (0, VOLTAGE, RCA),
            (8, VOLTAGE, RCA),
            (1, 0, RCA),
            (1, VOLTAGE | 0x10_0000, RCA),
            (1, 1 << 7, RCA),
            (1, 1 << 24, RCA),
            (1, VOLTAGE, 0),
        ] {
            assert!(
                State::Idle
                    .select(0x0502_0000, 0, functions, voltage, rca)
                    .is_err()
            );
        }
        for (state, word, arg) in [
            (State::Idle, 0x031a_0000, 0),
            (State::Ready, 0x071a_0000, 0x1234_0000),
            (State::Standby, 0x071a_0000, 0x1235_0000),
            (State::Standby, 0x071a_0000, 0),
            (State::Ready, 0x071b_0000, 0x1234_0000),
            (State::Transfer, 0x0502_0000, 0),
            (State::Standby, 0x031a_0000, 0),
            (State::Idle, 0x0502_0000, VOLTAGE | 0x80),
            (State::Idle, 0x0502_0000, VOLTAGE | 1 << 25),
            (State::Idle, 0x0502_0000, 0x10_0000),
            (State::Idle, 0x0502_0001, 0),
            (State::Ready, 0x031a_0000, 1),
            (State::Standby, 0x071b_0000, 0x1235_0000),
            (State::Standby, 0x071b_0000, 0x1234_0001),
            (State::Transfer, 0x341a_0000, 0),
        ] {
            assert!(state.select(word, arg, 1, VOLTAGE, RCA).is_err());
        }
    }
}
