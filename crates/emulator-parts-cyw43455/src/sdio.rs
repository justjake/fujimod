//! SDIO command arguments at the selected-device boundary.
//!
//! [CYW43455 §9.1](https://www.infineon.com/assets/row/public/documents/30/49/infineon-cyw43455-datasheet-en.pdf#page=43)
//! specifies the three function limits. See also the
//! [CCCR and FBR registers](https://github.com/torvalds/linux/blob/v6.18/include/linux/mmc/sdio.h)
//! and [WLAN FIFO transfers](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L511-L626).
//!
//! Call at the host transfer deadline. The host owns selection, SDIO response
//! framing and DMA. Configuration bytes outside the modeled registers require
//! explicit input. The virtual firmware gates function 2 readiness.

pub mod cis;
mod clock;

use clock::Clock;

use crate::backplane::Backplane;
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_ip::sdhci::sdio::State;
use fujimod_emulator_parts_cyw43455_fullmac::station::Station;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MASK: u32 = 0x1ffff;
// Broadcom vendor CCCR. The driver programs CMD14 support (bit 1),
// extended CMD14 (bit 2) and no-decode (bit 3) during power management.
// https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.h#L31-L36
const BRCM_CARDCAP: u32 = 0xf0;
const CARDCAP_MASK: u8 = 0x0e;
// https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/sbsdio.h#72
// Linux brcmfmac F1 GPIO select, output and enable. No pins are
// connected on this virtual bus. Interrupt delivery stays in-band.
// https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.h#L63-L68
const GPIO_SELECT: u32 = 0x10005;
const GPIO_ENABLE: u32 = 0x10007;
const WATERMARK: u32 = 0x10008;
const DEVICE_CTL: u32 = 0x10009;
const MES_BUSY_CTL: u32 = 0x1001d;
const WATERMARK_MASK: u8 = 0x7f;
const ENABLE_BLOCK_WATERMARK: u8 = 0x10;
const ACTIVE_ONLY: u8 = 0x04;
const DEVICE_MASK: u8 = ENABLE_BLOCK_WATERMARK | ACTIVE_ONLY;
const SLEEP_CSR: u32 = 0x1001f;
const KEEP_SDIO_ON: u8 = 1;
const DEVICE_ON: u8 = 2;
const CHIP_CLOCK: u32 = 0x1000e;
// Broadcom bcmdhd sbsdio.h, lines 53 and 145–150. Bits 0..3 enable
// pull-ups on D0, D1, D2 and CMD respectively.
// https://android.googlesource.com/kernel/msm/+/b25668b0a8d7683319d5d8210b417dbb205d1c7f/drivers/net/wireless/bcmdhd/include/sbsdio.h#145
const SDIO_PULLUP: u32 = 0x1000f;
const PULLUP_MASK: u8 = 0x0f;
const CLOCK_CONTROL: u8 = 0x3f;
const ALP_AVAILABLE: u8 = 0x40;
const HT_AVAILABLE: u8 = 0x80;
const LIMITS: [usize; 3] = [32, 64, 512];

fn block_register(address: u32) -> Option<(usize, usize)> {
    match address {
        0x10 | 0x11 | 0x110 | 0x111 | 0x210 | 0x211 => {
            Some(((address >> 8) as usize, (address & 1) as usize))
        }
        _ => None,
    }
}

// DHD programs these FIFO thresholds over CMD52. CMD53 completion is
// atomic here, so no inter-block busy period is observable.
// https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#795
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FifoControl {
    watermark: u8,
    device: u8,
    mes_busy: u8,
}

impl FifoControl {
    fn access(&mut self, address: u32, write: Option<u8>) -> Option<Result<u8, String>> {
        let (register, mask) = match address {
            WATERMARK => (&mut self.watermark, WATERMARK_MASK),
            DEVICE_CTL => (&mut self.device, DEVICE_MASK),
            // Seven threshold bits and the enable bit.
            MES_BUSY_CTL => (&mut self.mes_busy, u8::MAX),
            _ => return None,
        };
        if let Some(value) = write {
            if value & !mask != 0 {
                return Some(Err(format!(
                    "unsupported FIFO control {address:#x} = {value:#x}"
                )));
            }
            *register = value;
        }
        Some(Ok(*register))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sdio {
    #[serde(default)]
    fifo_control: FifoControl,
    #[serde(default)]
    gpio: [u8; 3],
    backplane: Backplane,
    station: Option<Station>,
    fifo_address: u32,
    read_only: BTreeMap<u32, u8>,
    #[serde(default)]
    cis_fill: Option<u8>,
    enabled: u8,
    // The virtual device starts with no optional command modes enabled.
    #[serde(default)]
    command_modes: u8,
    #[serde(default)]
    keep_sdio_on: bool,
    #[serde(default)]
    clock_control: u8,
    #[serde(default)]
    clock_available: u8,
    #[serde(default)]
    clock: Option<Clock>,
    // No assumed pad state before the first write.
    #[serde(default)]
    pullups: Option<u8>,
    interrupts: u8,
    width: u8,
    block: [[u8; 2]; 3],
}

impl Sdio {
    pub fn checkpoint(&self) -> Result<Checkpoint, String> {
        if let Some(station) = &self.station {
            station.validate_state()?;
        }
        Checkpoint::encode("cyw43455-sdio-v1", self)
    }
    fn decode(&self, saved: &Checkpoint) -> Result<Self, String> {
        if !saved.children().is_empty() || !saved.blobs().is_empty() {
            return Err("unexpected SDIO checkpoint attachments".into());
        }
        let other: Self = saved.decode("cyw43455-sdio-v1")?;
        if self.fifo_address != other.fifo_address
            || self.read_only != other.read_only
            || self.cis_fill != other.cis_fill
            || other.fifo_control.watermark & !WATERMARK_MASK != 0
            || other.fifo_control.device & !DEVICE_MASK != 0
            || other.clock_control & !CLOCK_CONTROL != 0
            || !matches!(other.clock_available, 0 | ALP_AVAILABLE | 0xc0)
            || other.pullups.is_some_and(|bits| bits & !PULLUP_MASK != 0)
            || other.command_modes & !CARDCAP_MASK != 0
            || other.enabled & !6 != 0
            || other.interrupts & !7 != 0
            || !matches!(other.width, 0 | 2)
        {
            return Err("SDIO checkpoint configuration or registers differ".into());
        }
        match (self.clock, other.clock) {
            (Some(current), Some(saved)) if other.clock_available == 0 => {
                current.validate(saved, other.clock_control)?;
            }
            (None, None) => {}
            _ => return Err("SDIO clock source differs".into()),
        }
        // Block-size bytes may legitimately be partially programmed.
        self.backplane.compatible(&other.backplane)?;
        match (&self.station, &other.station) {
            (Some(current), Some(saved)) => current.compatible(saved)?,
            (None, None) => {}
            _ => return Err("SDIO station attachment differs".into()),
        }
        Ok(other)
    }
    pub fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.decode(saved).map(drop)
    }
    pub fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        *self = self.decode(saved)?;
        Ok(())
    }
    /// The caller declares the F2 FIFO address and read-only F0 bytes,
    /// including any card information structure (CIS) tuples to expose.
    pub fn new(
        backplane: Backplane,
        station: Station,
        fifo_address: u32,
        read_only: BTreeMap<u32, u8>,
    ) -> Result<Self, String> {
        Self::with_station(backplane, Some(station), fifo_address, read_only)
    }

    /// Expose the SDIO transport without an associated WLAN peer. F2 FIFO
    /// accesses require a station and are refused in this configuration.
    pub fn unassociated(
        backplane: Backplane,
        fifo_address: u32,
        read_only: BTreeMap<u32, u8>,
    ) -> Result<Self, String> {
        Self::with_station(backplane, None, fifo_address, read_only)
    }

    /// Simulate the SDPCM interface of a downloaded FullMAC image. The
    /// board supplies a local MAC and reserves a 4 KiB page inside TCM.
    pub fn virtual_fullmac(
        mut backplane: Backplane,
        fifo_address: u32,
        read_only: BTreeMap<u32, u8>,
        mac: [u8; 6],
        shared_base: u32,
    ) -> Result<Self, String> {
        backplane.enable_fullmac(shared_base)?;
        let mut station = Station::unassociated(mac)?;
        station.start_downloaded_transport();
        Self::new(backplane, station, fifo_address, read_only)
    }

    fn with_station(
        backplane: Backplane,
        station: Option<Station>,
        fifo_address: u32,
        read_only: BTreeMap<u32, u8>,
    ) -> Result<Self, String> {
        if fifo_address > MASK
            || read_only.keys().any(|&a| {
                a > MASK || matches!(a, 2..=7 | BRCM_CARDCAP) || block_register(a).is_some()
            })
        {
            return Err("invalid FIFO address or overlapping F0 registers".into());
        }
        Ok(Self {
            backplane,
            station,
            fifo_address,
            read_only,
            cis_fill: None,
            enabled: 0,
            command_modes: 0,
            fifo_control: FifoControl::default(),
            gpio: [0; 3],
            keep_sdio_on: false,
            clock_control: 0,
            clock_available: 0,
            clock: None,
            pullups: None,
            interrupts: 0,
            width: 0,
            block: [[0; 2]; 3],
        })
    }

    /// Supply a uniform value for unwritten bytes of the read-only CIS ROM.
    /// Leave the rest of the F0 address space strict. SDIO 3.00, Table 6-5.
    pub fn with_cis_fill(mut self, byte: u8) -> Self {
        self.cis_fill = Some(byte);
        self
    }

    /// Supply oscillator availability from the board's clock/power model.
    /// HT requires ALP. Requests alone never imply that either clock is ready.
    /// The virtual SDIOD core latches a chip-active interrupt on rising HT.
    pub fn set_clock_available(&mut self, alp: bool, ht: bool) -> Result<(), String> {
        if self.clock.is_some() {
            return Err("SDIO profile drives clock availability".into());
        }
        if ht && !alp {
            return Err("HT availability requires ALP availability".into());
        }
        if ht && self.clock_available & HT_AVAILABLE == 0 {
            self.backplane.chip_active();
        }
        self.clock_available = if ht {
            ALP_AVAILABLE | HT_AVAILABLE
        } else if alp {
            ALP_AVAILABLE
        } else {
            0
        };
        Ok(())
    }

    /// The six writable CHIPCLKCSR control bits, for an external clock model.
    /// FORCE_ALP/HT/ILP are bits 0..2, ALP/HT requests are bits 3..4, and bit 5
    /// disables hardware clock requests. Status bits are excluded.
    pub fn clock_control(&self) -> u8 {
        self.clock_control
    }

    fn pending(&self) -> u8 {
        // F2 owns the FIFO, while the in-band WLAN handler runs on F1.
        // https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L76-L160
        let active_only = self.fifo_control.device & ACTIVE_ONLY != 0;
        let pending = self
            .backplane
            .host_interrupt(active_only)
            .unwrap_or_else(|| !active_only && self.station.as_ref().is_some_and(Station::pending));
        if self.enabled & 6 == 6 && pending {
            2
        } else {
            0
        }
    }

    /// In-band SDIO interrupt. Out-of-band GPIO routing belongs to the board.
    pub fn irq(&self) -> bool {
        self.interrupts & 1 != 0 && self.interrupts & self.pending() != 0
    }

    pub fn dropped(&self) -> u64 {
        self.station.as_ref().map_or(0, Station::dropped)
    }

    // Expose the simulated peer interface only while both SDIO functions
    // are enabled and FullMAC is ready. BSS power, channel and peer state
    // remain under station control. Interrupt masks affect signaling only.
    fn radio_ready(&self) -> bool {
        self.enabled & 6 == 6 && self.backplane.f2_ready()
    }

    fn radio(&self) -> Option<&Station> {
        self.station.as_ref().filter(|_| self.radio_ready())
    }

    fn radio_mut(&mut self) -> Option<&mut Station> {
        if self.radio_ready() {
            self.station.as_mut()
        } else {
            None
        }
    }

    /// Beacon deadlines are separate from SDIO host polling. Advance the
    /// device with poll before exchanging 802.11 frames (without FCS).
    pub fn next_beacon_ms(&self) -> Option<u64> {
        self.radio().and_then(Station::next_beacon_ms)
    }

    pub fn beacon(&mut self) -> Result<Option<Vec<u8>>, String> {
        self.radio_mut().map_or(Ok(None), Station::beacon)
    }

    pub fn probe_response(
        &mut self,
        channel: u8,
        request: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        self.radio_mut()
            .map_or(Ok(None), |s| s.probe_response(channel, request))
    }

    pub fn association_response(
        &mut self,
        channel: u8,
        request: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        self.radio_exchange(None, |s| s.association_response(channel, request))
    }

    pub fn associated_peer(&self) -> Option<[u8; 6]> {
        self.radio().and_then(Station::associated_peer)
    }

    /// Remove one From DS MPDU for the simulated peer, without its FCS.
    pub fn take_data(&mut self) -> Option<Vec<u8>> {
        self.radio_mut().and_then(Station::take_data)
    }

    /// Deliver a To DS MPDU at the current station clock. Only new host
    /// FIFO entries latch the frame indication, just as in poll.
    pub fn receive_data(&mut self, channel: u8, mpdu: &[u8]) -> Result<bool, String> {
        self.radio_exchange(false, |s| s.receive_data(channel, mpdu))
    }

    fn radio_exchange<T>(
        &mut self,
        inactive: T,
        exchange: impl FnOnce(&mut Station) -> Result<T, String>,
    ) -> Result<T, String> {
        let Some(station) = self.radio_mut() else {
            return Ok(inactive);
        };
        let queued = station.queued_frames();
        let result = exchange(station)?;
        if station.queued_frames() > queued {
            self.backplane.frame_arrived();
        }
        Ok(result)
    }

    pub fn poll(&mut self, now_ms: u64) -> Result<(), String> {
        let mut clock = self.clock;
        if let Some(clock) = &mut clock {
            clock.advance(now_ms)?;
        }
        if let Some(station) = &mut self.station {
            let queued = station.queued_frames();
            station.poll(now_ms)?;
            if station.queued_frames() > queued {
                self.backplane.frame_arrived();
            }
        }
        if let Some(updated) = clock {
            self.update_clock(updated);
        }
        Ok(())
    }

    fn update_clock(&mut self, updated: Clock) {
        if updated.available() & HT_AVAILABLE != 0
            && self
                .clock
                .is_some_and(|old| old.available() & HT_AVAILABLE == 0)
        {
            self.backplane.chip_active();
        }
        self.clock = Some(updated);
    }

    pub fn next_poll_ms(&self) -> Option<u64> {
        self.station
            .as_ref()
            .and_then(Station::next_poll_ms)
            .into_iter()
            .chain(self.clock.and_then(Clock::next_poll_ms))
            .min()
    }

    fn common(&self, address: u32) -> Result<u8, String> {
        if let Some((n, i)) = block_register(address) {
            return Ok(self.block[n][i]);
        }
        match address {
            2 => Ok(self.enabled),
            3 => Ok(if self.backplane.f2_ready() {
                self.enabled
            } else {
                self.enabled & !4
            }),
            4 => Ok(self.interrupts),
            5 => Ok(self.pending()),
            7 => Ok(self.width),
            BRCM_CARDCAP => Ok(self.command_modes),
            _ => self
                .read_only
                .get(&address)
                .copied()
                .or_else(|| {
                    self.cis_fill
                        .filter(|_| (0x1000..0x18000).contains(&address))
                })
                .ok_or_else(|| format!("unmodeled F0 read {address:#x}")),
        }
    }

    fn configure(&mut self, address: u32, value: u8) -> Result<(), String> {
        if let Some((n, i)) = block_register(address) {
            // The host may write either byte first. Check the combined value
            // when CMD53 actually uses it, including during reconfiguration.
            self.block[n][i] = value;
            return Ok(());
        }
        match address {
            2 if value & !6 == 0 => self.enabled = value,
            4 if value & !7 == 0 => self.interrupts = value,
            7 if matches!(value, 0 | 2) => self.width = value,
            BRCM_CARDCAP if value & !CARDCAP_MASK == 0 => self.command_modes = value,
            _ => return Err(format!("unmodeled F0 write {address:#x}")),
        }
        Ok(())
    }

    /// CMD52, returning the low byte of R5. Read-after-write is explicit.
    /// Uses the most recent poll time for a timed device.
    pub fn direct(&mut self, arg: u32) -> Result<u8, String> {
        self.direct_at(arg, self.clock.map_or(0, Clock::now_ms))
    }

    fn direct_at(&mut self, arg: u32, now_ms: u64) -> Result<u8, String> {
        let write = arg >> 31 != 0;
        let raw = arg & (1 << 27) != 0;
        let function = (arg >> 28) & 7;
        let address = (arg >> 9) & MASK;
        let byte = arg as u8;
        if arg & ((1 << 26) | (1 << 8)) != 0 || (!write && (raw || byte != 0)) {
            return Err("invalid CMD52 argument".into());
        }
        match function {
            0 => {
                if write {
                    self.configure(address, byte)?;
                }
                if !write || raw {
                    self.common(address)
                } else {
                    Ok(byte)
                }
            }
            1 if self.enabled & 2 != 0 => {
                if (GPIO_SELECT..=GPIO_ENABLE).contains(&address) {
                    let latch = &mut self.gpio[(address - GPIO_SELECT) as usize];
                    if write {
                        *latch = byte;
                    }
                    return Ok(*latch);
                }
                if let Some(result) = self.fifo_control.access(address, write.then_some(byte)) {
                    return result;
                }
                if address == SLEEP_CSR {
                    // KSO inhibits sleep. Clearing it does not force the
                    // powered device asleep. DEVON remains read-only.
                    if write {
                        if byte & !(KEEP_SDIO_ON | DEVICE_ON) != 0 {
                            return Err("unsupported SDIO sleep control bits".into());
                        }
                        self.keep_sdio_on = byte & KEEP_SDIO_ON != 0;
                        if !raw {
                            return Ok(byte);
                        }
                    }
                    return Ok(DEVICE_ON | u8::from(self.keep_sdio_on));
                }
                if address == CHIP_CLOCK {
                    // Linux brcmfmac uses CMD52 to request and poll clocks.
                    // Status bits are read-only, including in read-modify-write.
                    // https://github.com/torvalds/linux/blob/adc218676eef25575469234709c2d87185ca223a/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L175-L196
                    // A command can complete at the same tick as a scheduled poll.
                    if let Some(mut clock) = self.clock {
                        clock.advance(now_ms)?;
                        if write {
                            clock.request(byte & CLOCK_CONTROL)?;
                        }
                        self.update_clock(clock);
                    }
                    if write {
                        self.clock_control = byte & CLOCK_CONTROL;
                        if !raw {
                            return Ok(byte);
                        }
                    }
                    return Ok(self.clock_control
                        | self.clock.map_or(self.clock_available, Clock::available));
                }
                if address == SDIO_PULLUP {
                    if write {
                        if byte & !PULLUP_MASK != 0 {
                            return Err("unsupported SDIO pull-up bits".into());
                        }
                        self.pullups = Some(byte);
                    }
                    return self
                        .pullups
                        .ok_or_else(|| "unknown SDIO pull-up state".into());
                }
                if write {
                    self.backplane.write(address, &[byte])?;
                    if !raw {
                        return Ok(byte);
                    }
                }
                let mut result = [0];
                self.backplane.read(address, &mut result)?;
                Ok(result[0])
            }
            _ => Err("disabled or unsupported CMD52 function".into()),
        }
    }

    /// CMD53, with the exact byte extent transferred by the SDIO host.
    /// Reject a bad transfer before touching RAM, the FIFO or the caller buffer.
    pub fn extended(&mut self, arg: u32, bytes: &mut [u8], now_ms: u64) -> Result<(), String> {
        let write = arg >> 31 != 0;
        let function = ((arg >> 28) & 7) as usize;
        let blocks = arg & (1 << 27) != 0;
        let increment = arg & (1 << 26) != 0;
        let address = (arg >> 9) & MASK;
        let count = (arg & 511) as usize;
        let Some(&limit) = LIMITS.get(function) else {
            return Err("unsupported CMD53 function".into());
        };
        if function != 0 && self.enabled & (1 << function) == 0 {
            return Err("disabled CMD53 function".into());
        }
        let size = if blocks {
            let block_size = usize::from(u16::from_le_bytes(self.block[function]));
            if count == 0 || !(1..=limit).contains(&block_size) {
                return Err("unsupported CMD53 block size or infinite transfer".into());
            }
            count * block_size
        } else {
            let size = if count == 0 { 512 } else { count };
            if size > limit {
                return Err("CMD53 byte count exceeds function limit".into());
            }
            size
        };
        if size != bytes.len() {
            return Err("CMD53 host length mismatch".into());
        }
        match (function, increment, write) {
            (0, true, false) => {
                let data = (address..address + size as u32)
                    .map(|a| self.common(a))
                    .collect::<Result<Vec<_>, _>>()?;
                bytes.copy_from_slice(&data);
                Ok(())
            }
            (1, true, true) => {
                let ready = self.backplane.f2_ready();
                self.backplane.write(address, bytes)?;
                if ready != self.backplane.f2_ready()
                    && let Some(station) = &mut self.station
                {
                    station.start_downloaded_transport();
                }
                Ok(())
            }
            (1, true, false) => self.backplane.read(address, bytes),
            // Linux uses sdio_memcpy_toio for TX and sdio_readsb for RX.
            // Both TX addressing modes feed the same FIFO, never RAM.
            // https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L296-L327
            (2, false, _) | (2, true, true) if address == self.fifo_address => {
                if !self.backplane.f2_ready() {
                    return Err("FullMAC firmware has not enabled function 2".into());
                }
                let station = self.station.as_mut().ok_or("F2 FIFO requires a station")?;
                if write {
                    let queued = station.queued_frames();
                    station.write(bytes, now_ms)?;
                    if station.queued_frames() > queued {
                        self.backplane.frame_arrived();
                    }
                    Ok(())
                } else {
                    station.read(bytes)
                }
            }
            _ => Err("unsupported CMD53 direction, address or addressing mode".into()),
        }
    }
}

/// Host-facing command port for an explicitly configured, two-function device.
/// The host owns registers, DMA, scheduling, and calls `complete` only when a
/// transfer has completed. This port performs no memory or board discovery.
pub struct CommandPort {
    device: Sdio,
    selection: Selection,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    state: State,
    voltage: u32,
    rca: u16,
}

impl CommandPort {
    pub(crate) fn control_diagnostics(&self) -> Option<serde_json::Value> {
        self.device
            .station
            .as_ref()
            .and_then(Station::control_diagnostics)
    }

    pub(crate) fn registers(&self) -> Vec<(&'static str, u32)> {
        let d = &self.device;
        let mut regs = d.backplane.registers();
        regs.extend([
            ("io_enable", u32::from(d.enabled)),
            ("interrupt_enable", u32::from(d.interrupts)),
            (
                "chip_clock",
                u32::from(d.clock_control | d.clock.map_or(d.clock_available, Clock::available)),
            ),
            ("keep_sdio_on", u32::from(d.keep_sdio_on)),
            (
                "dropped_frames",
                d.dropped().min(u64::from(u32::MAX)) as u32,
            ),
            (
                "queued_frames",
                d.station.as_ref().map_or(0, |s| s.queued_frames() as u32),
            ),
        ]);
        regs
    }

    pub fn new(device: Sdio, voltage: u32, rca: u16) -> Result<Self, String> {
        State::Idle.select(0x0502_0000, 0, 2, voltage, rca)?;
        Ok(Self {
            device,
            selection: Selection {
                state: State::Idle,
                voltage,
                rca,
            },
        })
    }

    /// Choose timed CHIPCLKCSR status instead of external clock updates.
    /// Both delays are positive guest milliseconds. A cold HT request waits
    /// for ALP and then for HT. Removing a request releases it immediately.
    pub fn with_clock_latency(mut self, alp_ms: u64, ht_ms: u64) -> Result<Self, String> {
        if self.device.clock.is_some()
            || self.device.clock_control != 0
            || self.device.clock_available != 0
        {
            return Err("SDIO clocks already configured or active".into());
        }
        self.device.clock = Some(Clock::new(alp_ms, ht_ms)?);
        Ok(self)
    }

    /// Save the selected address and bus state with the device. The host
    /// owns any scheduled command that has not yet reached `complete`.
    pub fn checkpoint(&self) -> Result<Checkpoint, String> {
        Ok(Checkpoint::encode("cyw43455-port-v1", &self.selection)?
            .with_children(vec![self.device.checkpoint()?]))
    }

    fn decode(&self, saved: &Checkpoint) -> Result<(State, Sdio), String> {
        let selection: Selection = saved.decode("cyw43455-port-v1")?;
        if selection.voltage != self.selection.voltage || selection.rca != self.selection.rca {
            return Err("SDIO supply or relative address differs".into());
        }
        let [device] = saved.children() else {
            return Err("SDIO command port requires one device checkpoint".into());
        };
        if !saved.blobs().is_empty() {
            return Err("unexpected SDIO command port blobs".into());
        }
        Ok((selection.state, self.device.decode(device)?))
    }

    pub fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.decode(saved).map(drop)
    }

    pub fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        (self.selection.state, self.device) = self.decode(saved)?;
        Ok(())
    }

    // SDIO Simplified Specification 3.00, §§3.1.1, 4.4, Tables 6-2 and 6-4,
    // Figure 6-2. Linux tries a warm reset before it knows if the device
    // has ever been selected. ASx is ignored when RES is set.
    // https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/core/sdio_ops.c#L202-L216
    fn reset_probe(&mut self, argument: u32) -> Result<Option<u32>, String> {
        if self.selection.state != State::Transfer {
            return Ok(None);
        }
        if argument == 0x0c00 {
            // RES and ASx are write-only. Use zero for indeterminate readback.
            return Ok(Some(0));
        }
        if self.device.station.as_ref().is_some_and(Station::pending) {
            return Err("SDIO reset with a pending station reply".into());
        }
        // The SDIOD CoreControl register routes RES to the backplane.
        self.device.backplane.sdio_reset();
        if !self.device.backplane.f2_ready()
            && let Some(station) = &mut self.device.station
        {
            station.start_downloaded_transport();
        }
        self.device.enabled = 0;
        self.device.interrupts = 0;
        self.device.width = 0;
        self.device.command_modes = 0;
        self.device.block = [[0; 2]; 3];
        self.selection.state = State::Idle;
        Ok(Some(argument & 0xff))
    }

    /// Execute an initialization or selection command, CMD52, or strict DMA CMD53.
    /// `host_block_size` excludes SDMA boundary bits. Non-data commands require
    /// an empty byte slice. None means silence on the wire. The host expects
    /// silence for CMD0 and reports a timeout for unanswered probes.
    /// Validate the host request before passing it to the selected function.
    pub fn complete(
        &mut self,
        word: u32,
        argument: u32,
        host_block_size: u16,
        host_block_count: u16,
        bytes: &mut [u8],
        now_ms: u64,
    ) -> Result<Option<u32>, String> {
        use fujimod_emulator_ip::sdhci::sdio::{Transfer, command_without_data};
        let opcode = (word >> 24) & 63;
        match opcode {
            // Native SD CMD0 leaves I/O untouched (§4.4). This SDIO-only
            // device omits optional SEND_IF_COND (Table C-1).
            0 if command_without_data(word) == 0 && argument == 0 && bytes.is_empty() => Ok(None),
            8 if self.selection.state == State::Idle
                && command_without_data(word) == 0x081a_0000
                && matches!(argument, 0xaa | 0x1aa)
                && bytes.is_empty() =>
            {
                Ok(None)
            }
            // Linux deselects with address zero and MMC_RSP_NONE. Leave
            // the response register untouched, as for CMD0.
            7 if command_without_data(word) == 0x0700_0000
                && argument == 0
                && bytes.is_empty()
                && matches!(self.selection.state, State::Standby | State::Transfer) =>
            {
                self.selection.state = State::Standby;
                Ok(None)
            }
            5 | 3 | 7 => {
                if !bytes.is_empty() {
                    return Err("selection command has data".into());
                }
                let (state, response) = self.selection.state.select(
                    command_without_data(word),
                    argument,
                    2,
                    self.selection.voltage,
                    self.selection.rca,
                )?;
                self.selection.state = state;
                Ok(Some(response))
            }
            52 => {
                // CMD52 encodes direction in its argument and returns data in R5.
                if command_without_data(word) != 0x341a_0000 || !bytes.is_empty() {
                    return Err("unsupported CMD52 host word or data".into());
                }
                match argument {
                    // F0 CCCR 0x06 read or plain write with RES set.
                    0x0c00 | 0x8000_0c08..=0x8000_0c0f => self.reset_probe(argument),
                    _ if self.selection.state == State::Transfer => self
                        .device
                        .direct_at(argument, now_ms)
                        .map(|byte| Some(u32::from(byte))),
                    _ => Err("unselected SDIO device".into()),
                }
            }
            53 if self.selection.state == State::Transfer => {
                let function = ((argument >> 28) & 7) as usize;
                let block = self
                    .device
                    .block
                    .get(function)
                    .ok_or("unsupported CMD53 function")?;
                let transfer = Transfer::decode_dma(
                    word,
                    argument,
                    host_block_size,
                    host_block_count,
                    u16::from_le_bytes(*block),
                    bytes.len(),
                )?;
                if transfer.bytes != bytes.len() {
                    return Err("CMD53 caller extent mismatch".into());
                }
                self.device.extended(argument, bytes, now_ms)?;
                Ok(Some(0))
            }
            _ => Err("unsupported command or unselected SDIO device".into()),
        }
    }

    /// Observe completed host clock requests without changing selection.
    pub fn clock_control(&self) -> u8 {
        self.device.clock_control()
    }

    /// Report a board clock transition independently of SDIO command completion.
    pub fn set_clock_available(&mut self, alp: bool, ht: bool) -> Result<(), String> {
        self.device.set_clock_available(alp, ht)
    }

    pub fn irq(&self) -> bool {
        self.device.irq()
    }
    pub fn poll(&mut self, now_ms: u64) -> Result<(), String> {
        self.device.poll(now_ms)
    }
    pub fn next_poll_ms(&self) -> Option<u64> {
        self.device.next_poll_ms()
    }

    /// Peer-facing radio access uses the device clock set by poll. It
    /// never changes SDIO command selection or consumes host FIFO bytes.
    pub fn next_beacon_ms(&self) -> Option<u64> {
        self.device.next_beacon_ms()
    }

    pub fn beacon(&mut self) -> Result<Option<Vec<u8>>, String> {
        self.device.beacon()
    }

    pub fn probe_response(
        &mut self,
        channel: u8,
        request: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        self.device.probe_response(channel, request)
    }

    pub fn association_response(
        &mut self,
        channel: u8,
        request: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        self.device.association_response(channel, request)
    }

    pub fn associated_peer(&self) -> Option<[u8; 6]> {
        self.device.associated_peer()
    }

    pub fn take_data(&mut self) -> Option<Vec<u8>> {
        self.device.take_data()
    }

    pub fn receive_data(&mut self, channel: u8, mpdu: &[u8]) -> Result<bool, String> {
        self.device.receive_data(channel, mpdu)
    }

    pub fn into_inner(self) -> Sdio {
        self.device
    }
}
