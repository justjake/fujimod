//! EXR II SATA/ATA host register block at 0x9FEC0000, and the device on its
//! link.
//!
//! The host keeps its configuration registers and declares the physical link
//! state instead of recognizing the firmware: configuration writes are
//! retained, the declared link is active, and the controller reports its
//! initialization complete after the register sequence starts it.
//!
//! With no declared device on the link, the ATA task-file status reports no
//! attached medium (`0x00`, so a driver's bounded ready polls expire) and no
//! ATA command, PIO transfer, DMA descriptor or interrupt is fabricated.
//!
//! A body whose card slot sits behind a bridge on the link declares the
//! bridge ([`card_bridge`](crate::card_bridge)). The host then forwards its
//! task file (`+0x204`..`+0x21c`), 16-bit data port (`+0x200`), alternate
//! status (`+0x238` reads) and link reset (`+0x248` low nibble 1, then 0) to
//! the bridge, moves DMA sectors through its descriptor table (`+0x80`, eight
//! bytes per entry: address, then length in bits 0..15 with 0 meaning 64 KiB
//! and bit 31 marking the last entry; `+0x08` bit 0 starts the engine and bit
//! 3 selects memory to device), and drives its interrupt line while the
//! bridge's interrupt is pending (`+0x2b0` bit 0, acknowledged by a status
//! read, masked by device control `+0x238` bit 1) or a DMA has completed
//! (`+0x0c` bit 0, write one to clear).
//!
//! Every other offset in the window refuses through `Cx::unmodeled`, and a
//! configuration this model does not declare refuses construction.

use crate::card_bridge::{self, CardBridge, TaskRegister};
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::parts::card_contacts::Contacts;
use fujimod_emulator_devices::parts::sd_card::Card;
use fujimod_emulator_devices::parts::sd_card::faults::{DataFault, DataFaultEvent};
use fujimod_emulator_devices::{Cx, Device, bus::InterruptLine};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const BASE: u64 = 0x9fec_0000;
pub const SIZE: u64 = 0x10000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Options {
    /// The card bridge on the link, when the body has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_bridge: Option<card_bridge::Options>,
}

/// The card slot behind a declared bridge.
pub struct Wiring {
    pub card: Card,
    pub contacts: Contacts,
    pub irq: InterruptLine,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    /// Retained configuration words, keyed by word-aligned byte offset.
    words: BTreeMap<u32, u32>,
    /// Set by the initialization register sequence and cleared by its
    /// write-one-to-clear status bit.
    ready: bool,
}

/// Host state that only exists with a device on the link.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Link {
    /// DMA completion status, `+0x0c` bit 0.
    dma_done: bool,
    /// `+0x248` low nibble holds the link in reset.
    resetting: bool,
    /// The interrupt line's driven level.
    irq_level: bool,
}

struct Attached {
    bridge: CardBridge,
    link: Link,
    card: Card,
    contacts: Contacts,
    irq: InterruptLine,
}

pub struct SataHost {
    state: State,
    attached: Option<Attached>,
}

/// Link status: the declared active link (bits 8..15 = 0x100) and the ready
/// low nibble (3). These are physical link state, not a firmware handshake.
const LINK_ACTIVE: u32 = 0x0100 | 0x3;
/// Controller initialization complete in the interrupt/status register.
const CONTROLLER_READY: u32 = 1 << 26;
/// Device control bit the driver polls while the controller is busy.
const DEVICE_CONTROL_BUSY: u32 = 1 << 7;
/// Device control: interrupts disabled (nIEN).
const DEVICE_CONTROL_NIEN: u32 = 1 << 1;
/// DMA control: engine started, and memory-to-device direction.
const DMA_START: u32 = 1;
const DMA_TO_DEVICE: u32 = 1 << 3;
/// Bounds one descriptor table walk.
const MAX_DESCRIPTORS: usize = 4096;

impl SataHost {
    pub fn new(options: Options, wiring: Option<Wiring>) -> Result<Self, String> {
        let attached = match (options.card_bridge, wiring) {
            (None, None) => None,
            (Some(bridge), Some(wiring)) => Some(Attached {
                bridge: CardBridge::new(bridge)?,
                link: Link::default(),
                card: wiring.card,
                contacts: wiring.contacts,
                irq: wiring.irq,
            }),
            (Some(_), None) => {
                return Err(
                    "a SATA card bridge needs its card, contacts and interrupt line".into(),
                );
            }
            (None, Some(_)) => return Err("SATA card wiring needs a declared card bridge".into()),
        };
        Ok(Self {
            state: State::default(),
            attached,
        })
    }

    fn word_offset(address: u64) -> Result<u32, ()> {
        let offset = address.checked_sub(BASE).ok_or(())?;
        if offset >= SIZE {
            return Err(());
        }
        Ok((offset & !3) as u32)
    }

    /// Registers the stock ATA driver addresses through this host.
    fn supported(offset: u32) -> bool {
        matches!(
            offset,
            0x000
                | 0x004
                | 0x008
                | 0x00c
                | 0x010
                | 0x014
                | 0x078
                | 0x080
                | 0x200
                | 0x204
                | 0x208
                | 0x20c
                | 0x210
                | 0x214
                | 0x218
                | 0x21c
                | 0x238
                | 0x240
                | 0x244
                | 0x248
                | 0x268
                | 0x26c
                | 0x270
                | 0x274
                | 0x2a0
                | 0x2b0
                | 0x2b4
                | 0x2b8
                | 0x700
        )
    }

    fn task_register(offset: u32) -> Option<TaskRegister> {
        Some(match offset {
            0x204 => TaskRegister::Features,
            0x208 => TaskRegister::Count,
            0x20c => TaskRegister::LbaLow,
            0x210 => TaskRegister::LbaMid,
            0x214 => TaskRegister::LbaHigh,
            0x218 => TaskRegister::Device,
            _ => return None,
        })
    }

    fn lane(address: u64, size: u8) -> (u32, u32, u32) {
        let shift = (address as u32 & 3) * 8;
        let width = u32::from(size.min(4));
        let lane_mask = if width >= 4 {
            u32::MAX
        } else {
            (1u32 << (width * 8)) - 1
        };
        (shift, lane_mask, lane_mask << shift)
    }

    fn retained(&self, offset: u32) -> u32 {
        self.state.words.get(&offset).copied().unwrap_or(0)
    }

    /// The word a read presents, before the byte-lane extract.
    fn presented(&self, offset: u32) -> u32 {
        match offset {
            0x004 => self.retained(offset) & !0x100,
            0x00c | 0x200 | 0x21c | 0x2b0 | 0x700 => 0,
            0x238 => self.retained(offset) & !DEVICE_CONTROL_BUSY,
            0x240 => (self.retained(offset) & !(0xff00 | 0xf)) | LINK_ACTIVE,
            0x244 => {
                let mut word = self.retained(offset);
                word &= !CONTROLLER_READY;
                word | if self.state.ready {
                    CONTROLLER_READY
                } else {
                    0
                }
            }
            _ => self.retained(offset),
        }
    }

    fn retain(&mut self, offset: u32, mask: u32, written: u32) {
        let word = self.state.words.entry(offset).or_insert(0);
        *word = (*word & !mask) | written;
    }

    /// Finish due bridge work and drive the interrupt line.
    fn service(&mut self, cx: &mut Cx<'_>) {
        let words = &self.state.words;
        let Some(attached) = self.attached.as_mut() else {
            return;
        };
        let mut engine = Engine {
            words,
            moved: false,
        };
        let present = attached.contacts.present();
        if let Err(reason) = attached
            .bridge
            .advance(cx, &mut attached.card, present, &mut engine)
        {
            cx.fail(reason);
            return;
        }
        if engine.moved {
            attached.link.dma_done = true;
        }
        let level = attached.link.dma_done
            || attached.bridge.interrupt()
                && words.get(&0x238).copied().unwrap_or(0) & DEVICE_CONTROL_NIEN == 0;
        if level != attached.link.irq_level {
            attached.link.irq_level = level;
            if let Err(reason) = attached.irq.drive(cx, level) {
                cx.fail(reason);
            }
        }
    }

    /// A read the bridge answers, or `None` for the host's own registers.
    fn bridge_read(&mut self, cx: &mut Cx<'_>, address: u64, offset: u32, size: u8) -> Option<u64> {
        let attached = self.attached.as_mut()?;
        let exact = address - BASE == u64::from(offset);
        let value = match offset {
            0x00c => u64::from(attached.link.dma_done),
            0x200 if exact && size == 2 => match attached.bridge.read_data(cx.now()) {
                Ok(word) => u64::from(word),
                Err(reason) => {
                    cx.unsupported(reason);
                    0
                }
            },
            0x21c if exact => u64::from(attached.bridge.read_status()),
            0x238 if exact => u64::from(attached.bridge.alternate_status()),
            0x2b0 => u64::from(attached.bridge.interrupt()),
            0x200 | 0x21c | 0x238 => {
                cx.unsupported(format!(
                    "SATA host register {:#x} read at size {size}",
                    address - BASE
                ));
                0
            }
            _ => match Self::task_register(offset) {
                Some(register) if exact => u64::from(attached.bridge.read_register(register)),
                Some(_) => {
                    cx.unsupported(format!("SATA task file read at {:#x}", address - BASE));
                    0
                }
                None => return None,
            },
        };
        let (shift, lane_mask, _) = Self::lane(address, size);
        Some(if offset == 0x00c || offset == 0x2b0 {
            (value >> shift) & u64::from(lane_mask)
        } else {
            value
        })
    }

    /// A write the bridge takes; false for the host's own registers.
    fn bridge_write(
        &mut self,
        cx: &mut Cx<'_>,
        address: u64,
        offset: u32,
        size: u8,
        value: u64,
    ) -> bool {
        let Some(attached) = self.attached.as_mut() else {
            return false;
        };
        let exact = address - BASE == u64::from(offset);
        let byte = value as u8;
        let result = match offset {
            0x00c => {
                let (shift, _, mask) = Self::lane(address, size);
                if ((value as u32) << shift) & mask & 1 != 0 {
                    attached.link.dma_done = false;
                }
                Ok(())
            }
            0x200 if exact && size == 2 => attached.bridge.write_data(cx.now(), value as u16),
            0x21c if exact => {
                let present = attached.contacts.present();
                attached
                    .bridge
                    .command(cx.now(), byte, &attached.card, present)
            }
            0x200 | 0x21c => Err(format!(
                "SATA host register {:#x} written at size {size}",
                address - BASE
            )),
            _ => match Self::task_register(offset) {
                Some(register) if exact => attached.bridge.write_register(register, byte),
                Some(_) => Err(format!("SATA task file written at {:#x}", address - BASE)),
                None => {
                    if offset == 0x248 && exact {
                        // The low nibble holds the link in reset; its release resets the device.
                        let resetting = value & 0xf == 1;
                        if attached.link.resetting && value & 0xf == 0 {
                            attached.bridge.link_reset();
                        }
                        attached.link.resetting = resetting;
                    }
                    return false;
                }
            },
        };
        if let Err(reason) = result {
            cx.unsupported(reason);
        }
        true
    }
}

/// The host's descriptor engine, for one bridge transfer.
struct Engine<'a> {
    words: &'a BTreeMap<u32, u32>,
    moved: bool,
}
impl Engine<'_> {
    fn word(&self, offset: u32) -> u32 {
        self.words.get(&offset).copied().unwrap_or(0)
    }

    /// The descriptor table's extents covering `length` bytes.
    fn extents(
        &self,
        cx: &Cx<'_>,
        length: usize,
        to_device: bool,
    ) -> Result<Vec<(u64, usize)>, String> {
        let control = self.word(0x08);
        if control & DMA_START == 0 {
            return Err("SATA DMA command with its engine stopped".into());
        }
        if (control & DMA_TO_DEVICE != 0) != to_device {
            return Err("SATA DMA engine direction differs from the command".into());
        }
        let mut table = u64::from(self.word(0x80));
        let mut extents = Vec::new();
        let mut covered = 0;
        for _ in 0..MAX_DESCRIPTORS {
            let mut entry = [0u8; 8];
            cx.ram_read(table, &mut entry)?;
            let address = u32::from_le_bytes(entry[0..4].try_into().unwrap());
            let control = u32::from_le_bytes(entry[4..8].try_into().unwrap());
            let size = match control & 0xffff {
                0 => 0x10000,
                size => size as usize,
            };
            let size = size.min(length - covered);
            extents.push((u64::from(address), size));
            covered += size;
            if covered == length {
                return Ok(extents);
            }
            if control & 0x8000_0000 != 0 {
                return Err("SATA DMA descriptor table ends before the transfer".into());
            }
            table += 8;
        }
        Err("SATA DMA descriptor table exceeds its walk bound".into())
    }
}
impl card_bridge::Dma for Engine<'_> {
    fn write_memory(&mut self, cx: &mut Cx<'_>, bytes: &[u8]) -> Result<(), String> {
        let mut used = 0;
        for (address, size) in self.extents(cx, bytes.len(), false)? {
            cx.ram_write(address, &bytes[used..used + size])?;
            used += size;
        }
        self.moved = true;
        Ok(())
    }

    fn read_memory(&mut self, cx: &mut Cx<'_>, length: usize) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0; length];
        let mut used = 0;
        for (address, size) in self.extents(cx, length, true)? {
            cx.ram_read(address, &mut bytes[used..used + size])?;
            used += size;
        }
        self.moved = true;
        Ok(bytes)
    }
}

#[derive(Serialize)]
struct SnapshotRef<'a> {
    state: &'a State,
    bridge: Option<&'a card_bridge::State>,
    link: Option<&'a Link>,
    card: Option<&'a Card>,
    contacts: Option<u8>,
}
#[derive(Deserialize)]
struct Snapshot {
    state: State,
    bridge: Option<card_bridge::State>,
    link: Option<Link>,
    card: Option<Card>,
    contacts: Option<u8>,
}

impl Device for SataHost {
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        let attached = self.attached.as_ref();
        Checkpoint::encode(
            self.name(),
            &SnapshotRef {
                state: &self.state,
                bridge: attached.map(|a| a.bridge.state()),
                link: attached.map(|a| &a.link),
                card: attached.map(|a| &a.card),
                contacts: attached.map(|a| a.contacts.checkpoint_level()),
            },
        )
    }

    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let snapshot: Snapshot = saved.decode(self.name())?;
        let attached = self.attached.is_some();
        if !saved.blobs().is_empty()
            || [
                snapshot.bridge.is_some(),
                snapshot.link.is_some(),
                snapshot.card.is_some(),
                snapshot.contacts.is_some(),
            ]
            .iter()
            .any(|&saved| saved != attached)
        {
            return Err("SATA host snapshot differs from its link device".into());
        }
        Ok(())
    }

    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let snapshot: Snapshot = saved.decode(self.name())?;
        self.state = snapshot.state;
        if let (Some(attached), Some(bridge), Some(link), Some(card), Some(contacts)) = (
            self.attached.as_mut(),
            snapshot.bridge,
            snapshot.link,
            snapshot.card,
            snapshot.contacts,
        ) {
            attached.bridge.restore(bridge);
            attached.link = link;
            attached.card = card;
            attached.contacts.restore_level(contacts);
        }
        Ok(())
    }

    fn fingerprint(&self) -> std::result::Result<Value, String> {
        let mut value = self.save();
        if let Some(attached) = &self.attached {
            value["card"]["nonzero"] = json!(
                attached
                    .card
                    .nonzero_sectors()
                    .map(|(lba, bytes)| (lba, card_bridge_hash(bytes)))
                    .collect::<Vec<_>>()
            );
        }
        Ok(value)
    }

    fn name(&self) -> &'static str {
        "exr2-sata-host"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Ok(offset) = Self::word_offset(address) else {
            cx.unmodeled();
            return 0;
        };
        if !Self::supported(offset) {
            cx.unmodeled();
            return 0;
        }
        self.service(cx);
        if let Some(value) = self.bridge_read(cx, address, offset, size) {
            self.service(cx);
            return value;
        }
        let word = self.presented(offset);
        let (shift, lane_mask, _) = Self::lane(address, size);
        u64::from((word >> shift) & lane_mask)
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Ok(offset) = Self::word_offset(address) else {
            cx.unmodeled();
            return;
        };
        if !Self::supported(offset) {
            cx.unmodeled();
            return;
        }
        self.service(cx);
        if self.bridge_write(cx, address, offset, size, value) {
            self.service(cx);
            return;
        }
        let (shift, _, mask) = Self::lane(address, size);
        let written = ((value as u32) << shift) & mask;
        match offset {
            0x00c => {
                // Write-one-to-clear DMA completion bits; nothing completes.
            }
            0x200 => {
                // PIO data with no medium: retain the byte lanes for observation.
                self.state
                    .words
                    .insert(offset, self.retained(offset) | written);
            }
            0x21c => {
                // Command is write-only; the status read reports no medium.
                self.retain(offset, mask, written);
            }
            0x244 => {
                if written & CONTROLLER_READY != 0 {
                    self.state.ready = false;
                }
                self.retain(offset, mask, written & !CONTROLLER_READY);
            }
            0x2a0 => {
                self.retain(offset, mask, written);
                // The driver starts initialization with a byte write to 0x2a2.
                if address - BASE == 0x2a2 && value & 1 != 0 {
                    self.state.ready = true;
                }
            }
            0x2b0 => {
                // Interrupt status acknowledgements; no events are raised.
            }
            _ => self.retain(offset, mask, written),
        }
        // Device control (+0x238) masks the interrupt line.
        self.service(cx);
    }

    fn advance(&mut self, cx: &mut Cx<'_>) {
        self.service(cx);
    }

    fn event(&mut self, cx: &mut Cx<'_>, _: u64) {
        self.service(cx);
    }

    fn next_deadline(&self, _now: u64) -> Option<u64> {
        self.attached
            .as_ref()
            .and_then(|a| a.bridge.next_deadline())
    }

    fn card_slot(&self) -> Option<&(dyn fujimod_emulator_devices::capability::CardSlot + 'static)> {
        self.attached
            .as_ref()
            .map(|a| a as &(dyn fujimod_emulator_devices::capability::CardSlot + 'static))
    }

    fn card_slot_mut(
        &mut self,
    ) -> Option<&mut (dyn fujimod_emulator_devices::capability::CardSlot + 'static)> {
        self.attached
            .as_mut()
            .map(|a| a as &mut (dyn fujimod_emulator_devices::capability::CardSlot + 'static))
    }

    fn save(&self) -> Value {
        match &self.attached {
            None => json!({"state": self.state}),
            Some(attached) => json!({
                "state": self.state,
                "link": attached.link,
                "bridge": attached.bridge.state(),
                "card": {
                    "present": attached.contacts.present(),
                    "sectors": attached.card.sectors(),
                    "revision": attached.card.revision(),
                    "dirty_sectors": attached.card.dirty_sectors(),
                },
            }),
        }
    }

    fn restore(&mut self, value: &Value) -> Result<(), String> {
        self.state = serde_json::from_value(value["state"].clone())
            .map_err(|error| format!("invalid SATA host state: {error}"))?;
        if let Some(attached) = self.attached.as_mut() {
            attached.link = serde_json::from_value(value["link"].clone())
                .map_err(|error| format!("invalid SATA link state: {error}"))?;
            attached.bridge.restore(
                serde_json::from_value(value["bridge"].clone())
                    .map_err(|error| format!("invalid SATA card bridge state: {error}"))?,
            );
        }
        Ok(())
    }
}

fn card_bridge_hash(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl fujimod_emulator_devices::capability::CardSlot for Attached {
    fn card(&self) -> &Card {
        &self.card
    }
    fn busy(&self) -> bool {
        self.bridge.busy()
    }
    fn readable_card(&self, revision: Option<u64>) -> Result<&Card, String> {
        if !self.contacts.present() {
            return Err("No SD card inserted".into());
        }
        if self.busy() {
            return Err("SD medium is busy".into());
        }
        if revision.is_some_and(|r| r != self.card.revision()) {
            return Err("SD medium revision changed".into());
        }
        Ok(&self.card)
    }
    fn replace_card(&mut self, mut card: Card) -> Result<Card, String> {
        if self.busy() {
            return Err("SD medium is busy".into());
        }
        card.supersede(self.card.revision())?;
        Ok(std::mem::replace(&mut self.card, card))
    }
    fn retain_card(&mut self, card: Card) -> Result<(), String> {
        if self.busy() || card.sectors() != self.card.sectors() {
            return Err("retained SD medium differs or host is busy".into());
        }
        self.card = card;
        Ok(())
    }
    fn initialize_revision(&mut self, revision: u64) -> Result<(), String> {
        if self.busy() {
            return Err("SD medium is busy".into());
        }
        self.card.initialize_revision(revision);
        Ok(())
    }
    fn inject_data_fault(&mut self, _: DataFault) -> Result<(), String> {
        Err("the SATA card bridge models no data faults".into())
    }
    fn clear_data_faults(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn data_faults(&self) -> &[DataFault] {
        &[]
    }
    fn fault_history(&self) -> &[DataFaultEvent] {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::{TestHost, read, write};

    fn host() -> (SataHost, TestHost) {
        (
            SataHost::new(Options::default(), None).unwrap(),
            TestHost::new(),
        )
    }

    #[test]
    fn configuration_writes_are_retained() {
        let (mut sata, mut h) = host();
        write(&mut sata, &mut h, BASE + 0x10, 0x33);
        write(&mut sata, &mut h, BASE + 0x14, 0x9154b);
        write(&mut sata, &mut h, BASE + 0x268, 0x4f);
        write(&mut sata, &mut h, BASE + 0x270, 0x94);
        assert_eq!(read(&mut sata, &mut h, BASE + 0x10), 0x33);
        assert_eq!(read(&mut sata, &mut h, BASE + 0x14), 0x9154b);
        assert_eq!(read(&mut sata, &mut h, BASE + 0x268), 0x4f);
        assert_eq!(read(&mut sata, &mut h, BASE + 0x270), 0x94);
    }

    #[test]
    fn reset_busy_self_clears_and_controller_ready_follows_its_start_register() {
        let (mut sata, mut h) = host();
        assert_eq!(read(&mut sata, &mut h, BASE + 0x4) & 0x100, 0);
        assert_eq!(
            read(&mut sata, &mut h, BASE + 0x244) & u64::from(CONTROLLER_READY),
            0
        );
        let mut cx = h.cx();
        sata.write(&mut cx, BASE + 0x2a2, 1, 1);
        assert_eq!(cx.refusal(), None);
        assert_eq!(
            read(&mut sata, &mut h, BASE + 0x244) & u64::from(CONTROLLER_READY),
            u64::from(CONTROLLER_READY)
        );
        write(&mut sata, &mut h, BASE + 0x244, 0xffff_ffff);
        assert_eq!(
            read(&mut sata, &mut h, BASE + 0x244) & u64::from(CONTROLLER_READY),
            0
        );
    }

    #[test]
    fn declared_link_is_active_and_the_task_file_reports_no_medium() {
        let (mut sata, mut h) = host();
        assert_eq!(
            read(&mut sata, &mut h, BASE + 0x240) & 0xff0f,
            u64::from(LINK_ACTIVE)
        );
        assert_eq!(read(&mut sata, &mut h, BASE + 0x21c), 0);
        write(&mut sata, &mut h, BASE + 0x238, 0x80);
        assert_eq!(
            read(&mut sata, &mut h, BASE + 0x238) & u64::from(DEVICE_CONTROL_BUSY),
            0
        );
        write(&mut sata, &mut h, BASE + 0x2a1, 1);
        assert_eq!(read(&mut sata, &mut h, BASE + 0x2a1), 1);
    }

    #[test]
    fn byte_lanes_merge_within_one_register_word() {
        let (mut sata, mut h) = host();
        let mut cx = h.cx();
        sata.write(&mut cx, BASE + 0x2a1, 1, 1);
        assert_eq!(cx.refusal(), None);
        let mut cx = h.cx();
        sata.write(&mut cx, BASE + 0x2a3, 1, 1);
        assert_eq!(cx.refusal(), None);
        assert_eq!(read(&mut sata, &mut h, BASE + 0x2a0), 0x0100_0100);
    }

    #[test]
    fn unsupported_offsets_refuse() {
        let (mut sata, mut h) = host();
        let mut cx = h.cx();
        sata.write(&mut cx, BASE + 0x300, 4, 0);
        assert!(cx.refusal().is_some());
        let mut cx = h.cx();
        sata.read(&mut cx, BASE + SIZE, 4);
        assert!(cx.refusal().is_some());
        let mut cx = h.cx();
        sata.read(&mut cx, BASE - 4, 4);
        assert!(cx.refusal().is_some());
    }

    mod bridge {
        use super::super::*;
        use fujimod_emulator_devices::parts::sd_card;
        use fujimod_emulator_devices::test_host::ram::{Effect, Ram};
        use sha2::{Digest, Sha256};

        const LINE: u32 = 114;
        const TICKS: u64 = 5;

        fn host(sectors: u32, card: impl FnOnce(&mut Card)) -> (SataHost, Ram) {
            let mut medium = Card::new(sd_card::Options {
                sectors,
                max_dirty_sectors: 64,
            })
            .unwrap();
            card(&mut medium);
            let host = SataHost::new(
                Options {
                    card_bridge: Some(card_bridge::Options {
                        command_ticks: TICKS,
                        status_reply_device: 4,
                    }),
                },
                Some(Wiring {
                    card: medium,
                    contacts: Contacts::new(true, false),
                    irq: InterruptLine::Core {
                        core: 0,
                        line: LINE,
                    },
                }),
            )
            .unwrap();
            (host, Ram::new(0x10000))
        }

        fn rd(m: &mut SataHost, h: &mut Ram, offset: u64, size: u8) -> u64 {
            let mut cx = h.cx();
            let value = m.read(&mut cx, BASE + offset, size);
            assert_eq!(cx.refusal(), None, "read {offset:#x}");
            value
        }

        fn wr(m: &mut SataHost, h: &mut Ram, offset: u64, size: u8, value: u64) {
            let mut cx = h.cx();
            m.write(&mut cx, BASE + offset, size, value);
            assert_eq!(cx.refusal(), None, "write {offset:#x}");
        }

        /// Let the bridge's busy time pass.
        fn wait(m: &mut SataHost, h: &mut Ram) {
            h.now = m.next_deadline(h.now).expect("bridge is busy");
            let mut cx = h.cx();
            m.advance(&mut cx);
            assert_eq!(cx.refusal(), None);
        }

        fn issue(m: &mut SataHost, h: &mut Ram, command: u8, task: [u8; 6]) {
            for (offset, value) in [0x204, 0x208, 0x20c, 0x210, 0x214, 0x218]
                .into_iter()
                .zip(task)
            {
                wr(m, h, offset, 1, value.into());
            }
            wr(m, h, 0x21c, 1, command.into());
            assert_eq!(rd(m, h, 0x238, 1), u64::from(card_bridge::BSY));
        }

        fn irq_levels(h: &mut Ram) -> Vec<bool> {
            h.effects
                .drain(..)
                .filter_map(|effect| match effect {
                    Effect::Irq(LINE, level) => Some(level),
                    _ => None,
                })
                .collect()
        }

        /// Write one sector through the data port and wait for its interrupt.
        fn put_sector(m: &mut SataHost, h: &mut Ram, sector: &[u8]) {
            assert_eq!(rd(m, h, 0x21c, 1) & 0x88, 0x08);
            for pair in sector.chunks(2) {
                wr(
                    m,
                    h,
                    0x200,
                    2,
                    u16::from_le_bytes([pair[0], pair[1]]).into(),
                );
            }
            wait(m, h);
            assert_eq!(rd(m, h, 0x2b0, 2), 1);
            assert_eq!(irq_levels(h), [true]);
            rd(m, h, 0x21c, 1);
            assert_eq!(rd(m, h, 0x2b0, 2), 0);
            assert_eq!(irq_levels(h), [false]);
        }

        fn get_sector(m: &mut SataHost, h: &mut Ram) -> Vec<u8> {
            assert_eq!(rd(m, h, 0x2b0, 2), 1);
            assert_eq!(rd(m, h, 0x21c, 1), 0x58);
            (0..256)
                .flat_map(|_| (rd(m, h, 0x200, 2) as u16).to_le_bytes())
                .collect()
        }

        fn upload(m: &mut SataHost, h: &mut Ram, program: &[u8]) {
            issue(m, h, 0xf7, [0, (program.len() / 512) as u8, 0, 0, 0, 0x40]);
            wait(m, h);
            for sector in program.chunks(512) {
                put_sector(m, h, sector);
            }
            assert_eq!(rd(m, h, 0x21c, 1), 0x50);
        }

        fn register(m: &mut SataHost, h: &mut Ram, register: u32, value: u32) {
            let v = value.to_le_bytes();
            issue(
                m,
                h,
                0xfb,
                [
                    v[0],
                    v[1],
                    v[2],
                    v[3],
                    register as u8,
                    0x40 | (register >> 8) as u8,
                ],
            );
            wait(m, h);
            assert_eq!(rd(m, h, 0x21c, 1), 0x50);
        }

        fn started(sectors: u32, card: impl FnOnce(&mut Card)) -> (SataHost, Ram) {
            let (mut m, mut h) = host(sectors, card);
            upload(&mut m, &mut h, &[0x5a; 1024]);
            register(&mut m, &mut h, 0x24, 1);
            irq_levels(&mut h);
            (m, h)
        }

        #[test]
        fn upload_is_hashed_and_register_writes_are_retained() {
            let (mut m, mut h) = host(0x40_0000, |_| {});
            assert_eq!(rd(&mut m, &mut h, 0x21c, 1), 0x50);
            let program: Vec<u8> = (0..1024u32).map(|i| (i * 7) as u8).collect();
            upload(&mut m, &mut h, &program);
            let hash: String = Sha256::digest(&program)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let bridge = &m.attached.as_ref().unwrap().bridge;
            assert_eq!(bridge.program().unwrap().bytes, 1024);
            assert_eq!(bridge.program().unwrap().sha256, hash);
            register(&mut m, &mut h, 0x50c, 0x006e_0000);
            register(&mut m, &mut h, 0x24, 1);
            assert_eq!(
                m.attached.as_ref().unwrap().bridge.registers(),
                &BTreeMap::from([(0x24, 1), (0x50c, 0x006e_0000)])
            );
        }

        #[test]
        fn identify_reports_the_card_and_the_status_query_its_declared_reply() {
            let (mut m, mut h) = started(0x01da_c000, |_| {});
            issue(&mut m, &mut h, 0xec, [0, 1, 0, 0, 0, 0x40]);
            wait(&mut m, &mut h);
            let data = get_sector(&mut m, &mut h);
            let word = |i: usize| u16::from_le_bytes([data[2 * i], data[2 * i + 1]]);
            assert_eq!(u32::from(word(60)) | u32::from(word(61)) << 16, 0x01da_c000);
            assert_eq!(
                u32::from(word(100)) | u32::from(word(101)) << 16,
                0x01da_c000
            );
            assert_eq!(word(149) & 1, 1);
            assert_eq!(rd(&mut m, &mut h, 0x21c, 1), 0x50);
            issue(&mut m, &mut h, 0xd1, [0; 6]);
            wait(&mut m, &mut h);
            assert_eq!(rd(&mut m, &mut h, 0x21c, 1), 0x50);
            assert_eq!(rd(&mut m, &mut h, 0x218, 1) & 7, 4);
        }

        #[test]
        fn commands_refuse_before_the_upload_and_before_the_start() {
            let (mut m, mut h) = host(0x40_0000, |_| {});
            for task in [0x204, 0x208, 0x20c, 0x210, 0x214] {
                wr(&mut m, &mut h, task, 1, 0);
            }
            let mut cx = h.cx();
            m.write(&mut cx, BASE + 0x21c, 1, 0xec);
            assert!(cx.refusal().unwrap().contains("before a program upload"));
            let (mut m, mut h) = host(0x40_0000, |_| {});
            upload(&mut m, &mut h, &[0; 512]);
            let mut cx = h.cx();
            m.write(&mut cx, BASE + 0x21c, 1, 0xec);
            assert!(cx.refusal().unwrap().contains("before the bridge started"));
            let (mut m, mut h) = started(0x40_0000, |_| {});
            let mut cx = h.cx();
            m.write(&mut cx, BASE + 0x21c, 1, 0x91);
            assert!(
                cx.refusal()
                    .unwrap()
                    .contains("unmodeled card bridge command")
            );
        }

        #[test]
        fn pio_writes_reach_the_card_and_pio_reads_return_them() {
            let (mut m, mut h) = started(0x40_0000, |_| {});
            let sectors: Vec<u8> = (0..1024u32).map(|i| (i % 251) as u8).collect();
            issue(&mut m, &mut h, 0x30, [0, 2, 0x10, 0, 0, 0x40]);
            wait(&mut m, &mut h);
            for sector in sectors.chunks(512) {
                put_sector(&mut m, &mut h, sector);
            }
            let card = &m.attached.as_ref().unwrap().card;
            assert_eq!(card.sector(0x10).unwrap(), &sectors[..512]);
            assert_eq!(card.sector(0x11).unwrap(), &sectors[512..]);
            issue(&mut m, &mut h, 0x20, [0, 2, 0x10, 0, 0, 0x40]);
            wait(&mut m, &mut h);
            let mut read = get_sector(&mut m, &mut h);
            wait(&mut m, &mut h);
            read.extend(get_sector(&mut m, &mut h));
            assert_eq!(read, sectors);
            assert_eq!(rd(&mut m, &mut h, 0x21c, 1), 0x50);
        }

        #[test]
        fn dma_reads_follow_the_descriptor_table_and_complete_on_both_sources() {
            let sectors: Vec<u8> = (0..1024u32).map(|i| (i % 253) as u8).collect();
            let (mut m, mut h) = started(0x40_0000, |card| {
                card.write_bytes(512 * 7, &sectors).unwrap()
            });
            // Two descriptors: 512 bytes at 0x2000, then the rest at 0x3000.
            h.bytes[0x1000..0x1010].copy_from_slice(
                &[0x2000u32, 512, 0x3000, 0x8000_0200]
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect::<Vec<_>>(),
            );
            wr(&mut m, &mut h, 0x80, 4, 0x1000);
            wr(&mut m, &mut h, 0x08, 4, 0x10001);
            issue(&mut m, &mut h, 0xc8, [0, 2, 7, 0, 0, 0x40]);
            wait(&mut m, &mut h);
            assert_eq!(&h.bytes[0x2000..0x2200], &sectors[..512]);
            assert_eq!(&h.bytes[0x3000..0x3200], &sectors[512..]);
            assert_eq!(irq_levels(&mut h), [true]);
            assert_eq!(rd(&mut m, &mut h, 0x2b0, 2), 1);
            assert_eq!(rd(&mut m, &mut h, 0x21c, 1), 0x50);
            assert_eq!(rd(&mut m, &mut h, 0x2b0, 2), 0);
            assert!(irq_levels(&mut h).is_empty());
            assert_eq!(rd(&mut m, &mut h, 0x0c, 4), 1);
            wr(&mut m, &mut h, 0x0c, 4, 1);
            assert_eq!(irq_levels(&mut h), [false]);
            assert_eq!(rd(&mut m, &mut h, 0x0c, 4), 0);
        }

        #[test]
        fn a_read_beyond_the_card_reports_sector_not_found() {
            let (mut m, mut h) = started(0x40_0000, |_| {});
            issue(&mut m, &mut h, 0x20, [0, 1, 0, 0, 0x40, 0x40]);
            wait(&mut m, &mut h);
            assert_eq!(rd(&mut m, &mut h, 0x21c, 1), 0x51);
            assert_eq!(rd(&mut m, &mut h, 0x204, 1), 0x10);
        }

        #[test]
        fn a_link_reset_restores_the_signature_and_keeps_the_program() {
            let (mut m, mut h) = started(0x40_0000, |_| {});
            issue(&mut m, &mut h, 0xec, [0, 1, 0, 0, 0, 0x40]);
            wr(&mut m, &mut h, 0x248, 4, 0x4001);
            wr(&mut m, &mut h, 0x248, 4, 0x4000);
            assert_eq!(m.next_deadline(h.now), None);
            assert_eq!(rd(&mut m, &mut h, 0x21c, 1), 0x50);
            assert_eq!(rd(&mut m, &mut h, 0x208, 1), 1);
            assert_eq!(rd(&mut m, &mut h, 0x20c, 1), 1);
            assert!(m.attached.as_ref().unwrap().bridge.program().is_some());
            issue(&mut m, &mut h, 0xec, [0, 1, 0, 0, 0, 0x40]);
            wait(&mut m, &mut h);
            assert_eq!(get_sector(&mut m, &mut h).len(), 512);
        }

        #[test]
        fn interrupts_are_masked_by_device_control() {
            let (mut m, mut h) = started(0x40_0000, |_| {});
            wr(&mut m, &mut h, 0x238, 1, 2);
            issue(&mut m, &mut h, 0xd1, [0; 6]);
            wait(&mut m, &mut h);
            assert!(irq_levels(&mut h).is_empty());
            wr(&mut m, &mut h, 0x238, 1, 0);
            assert_eq!(irq_levels(&mut h), [true]);
        }

        #[test]
        fn a_checkpoint_restores_a_transfer_in_progress() {
            let (mut m, mut h) =
                started(0x40_0000, |card| card.write_bytes(0, &[0xa5; 512]).unwrap());
            issue(&mut m, &mut h, 0x20, [0, 1, 0, 0, 0, 0x40]);
            wait(&mut m, &mut h);
            rd(&mut m, &mut h, 0x200, 2);
            let saved = m.checkpoint().unwrap();
            let (mut restored, _) = host(0x40_0000, |_| {});
            restored.validate_checkpoint(&saved).unwrap();
            restored.restore_checkpoint(&saved).unwrap();
            assert_eq!(restored.fingerprint().unwrap(), m.fingerprint().unwrap());
            let rest: Vec<u64> = (0..255)
                .map(|_| rd(&mut restored, &mut h, 0x200, 2))
                .collect();
            assert!(rest.iter().all(|&w| w == 0xa5a5));
            assert_eq!(rd(&mut restored, &mut h, 0x21c, 1), 0x50);
            let (unattached, _) = (SataHost::new(Options::default(), None).unwrap(), ());
            assert!(unattached.validate_checkpoint(&saved).is_err());
        }

        #[test]
        fn a_bridge_needs_its_wiring() {
            let options = Options {
                card_bridge: Some(card_bridge::Options {
                    command_ticks: 1,
                    status_reply_device: 1,
                }),
            };
            assert!(SataHost::new(options, None).is_err());
        }
    }
}
