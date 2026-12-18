//! Typed identity-based hardware and firmware reference records.
//!
//! The records contain device facts and named references. They never contain
//! another record's filename or an input asset's location.

use crate::provenance::Evidence;
use fujimod_catalog_identity::{validate_id, validate_sha256};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const SOC_SCHEMA_URI: &str = "https://fujimod.com/schemas/soc.schema.json";
pub const SOC_BLOCK_SCHEMA_URI: &str = "https://fujimod.com/schemas/soc-block.schema.json";
pub const PART_SCHEMA_URI: &str = "https://fujimod.com/schemas/part.schema.json";
pub const BODY_SCHEMA_URI: &str = "https://fujimod.com/schemas/body.schema.json";
pub const FIRMWARE_SCHEMA_URI: &str = "https://fujimod.com/schemas/firmware.schema.json";

/// A processor architecture described by a system-on-chip record.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum ProcessorArchitecture {
    /// 32-bit ARM processor architecture.
    Arm32,
    /// 64-bit ARM processor architecture.
    Aarch64,
}

/// A named system-on-chip record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct Soc {
    /// Stable schema URI for this SoC record.
    #[serde(rename = "$schema")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "\"https://fujimod.com/schemas/soc.schema.json\"")
    )]
    pub schema_uri: String,
    /// SoC record version.
    pub schema: u32,
    /// Stable SoC identity.
    pub id: String,
    /// CPU execution architecture implemented by the SoC.
    pub architecture: ProcessorArchitecture,
    /// Processor cores and their hardware reset configuration.
    pub processors: Vec<ProcessorCore>,
    /// Addressable memory regions owned by this SoC.
    pub memory_regions: Vec<MemoryRegion>,
    /// Address and register blocks exposed by the SoC.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<SocBlock>,
    /// Clock domains exposed by the SoC.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clocks: Vec<ClockDomain>,
    /// Additional family-specific hardware parameters, when specified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "SocHardware | null")
    )]
    pub hardware: Option<crate::soc::SocHardware>,
    /// CPU address-space mappings used to construct a processor graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mappings: Vec<AddressMapping>,
    /// DMA address-space mappings used to construct a processor graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dma_mappings: Vec<DmaMapping>,
    /// Named hardware-decoder states and supported selections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decoders: Vec<AddressDecoder>,
    /// Hardware reset and coprocessor setup facts.
    pub reset: SocReset,
}

impl Soc {
    /// The measured byte every DRAM cell holds at power-on, when a camera
    /// measured one.
    pub fn power_on_ram_fill(&self) -> Option<u8> {
        self.memory_regions
            .iter()
            .filter(|region| region.kind == MemoryKind::Dram)
            .find_map(|region| region.power_on_ram_fill.as_ref())
            .map(|fill| fill.byte)
    }

    /// Validate the record's schema identity and internal references.
    pub fn validate(&self, selected_id: &str) -> Result<(), String> {
        if self.schema != 1 || self.schema_uri != SOC_SCHEMA_URI || self.id != selected_id {
            return Err("SoC schema or identity differs".into());
        }
        validate_id(&self.id)?;
        let mut processors = BTreeSet::new();
        let mut affinities = BTreeSet::new();
        for core in &self.processors {
            validate_id(&core.id)?;
            for evidence in &core.evidence {
                evidence.validate()?;
            }
            if !processors.insert(core.id.as_str()) {
                return Err(format!("SoC {} repeats processor {}", self.id, core.id));
            }
            let Some(aprofile) = &core.aprofile else {
                continue;
            };
            let expected = match aprofile {
                AProfileState::Armv7a { .. } => ProcessorModel::CortexA7,
                AProfileState::Armv8a { .. } => ProcessorModel::CortexA53,
            };
            if core.model != expected {
                return Err(format!(
                    "SoC {} processor {} A-profile state does not match its model",
                    self.id, core.id
                ));
            }
            match aprofile {
                AProfileState::Armv7a { caches, .. } => {
                    if caches.l1_data_bytes == 0
                        || caches.l1_instruction_bytes == 0
                        || caches.l2_bytes == 0
                    {
                        return Err(format!(
                            "SoC {} processor {} declares an empty cache",
                            self.id, core.id
                        ));
                    }
                }
                AProfileState::Armv8a {
                    affinity,
                    counter_clock_id,
                    pmu_clock_id,
                    ..
                } => {
                    if !affinities.insert(*affinity) {
                        return Err(format!("SoC {} repeats a processor affinity", self.id));
                    }
                    for clock in [counter_clock_id, pmu_clock_id] {
                        if !self.clocks.iter().any(|item| item.id == *clock) {
                            return Err(format!(
                                "SoC {} processor {} refers to missing clock {clock}",
                                self.id, core.id
                            ));
                        }
                    }
                }
            }
        }
        for core in &self.processors {
            if let Some(clock_id) = &core.clock_id
                && !self.clocks.iter().any(|clock| clock.id == *clock_id)
            {
                return Err(format!(
                    "SoC {} processor {} refers to missing clock {clock_id}",
                    self.id, core.id
                ));
            }
            if core.mprofile.is_some() && core.model != ProcessorModel::CortexM4 {
                return Err(format!(
                    "SoC {} processor {} M-profile state does not match its model",
                    self.id, core.id
                ));
            }
        }
        let mut blocks = BTreeSet::new();
        for block in &self.blocks {
            validate_id(&block.id)?;
            if !blocks.insert(block.id.as_str()) {
                return Err(format!("SoC {} repeats block {}", self.id, block.id));
            }
        }
        // A located block owns its address. Legacy `peripheral-window-*` fallbacks
        // carry no evidence and stay exempt until each processor's migration
        // replaces them, but two located blocks may never share a base.
        let mut located_bases = BTreeMap::new();
        for block in self
            .blocks
            .iter()
            .filter(|block| !block.evidence.is_empty())
        {
            if let Some(other) = located_bases.insert(block.base, block.id.as_str()) {
                return Err(format!(
                    "SoC {} blocks {other} and {} share base {:#x}",
                    self.id, block.id, block.base
                ));
            }
        }
        let mut mapping_ids = BTreeSet::new();
        for mapping in &self.mappings {
            validate_id(&mapping.id)?;
            if !mapping_ids.insert(mapping.id.as_str()) {
                return Err(format!(
                    "SoC {} repeats address mapping {}",
                    self.id, mapping.id
                ));
            }
        }
        let cores: BTreeSet<_> = processors.iter().copied().collect();
        let mut dma_ids = BTreeSet::new();
        for mapping in &self.dma_mappings {
            validate_id(&mapping.id)?;
            if !dma_ids.insert(mapping.id.as_str()) {
                return Err(format!(
                    "SoC {} repeats DMA mapping {}",
                    self.id, mapping.id
                ));
            }
        }
        for block in &self.blocks {
            let mut interrupt_outputs = BTreeSet::new();
            for interrupt in &block.interrupts {
                validate_id(&interrupt.output)?;
                if let Some(core) = &interrupt.core
                    && !cores.contains(core.as_str())
                {
                    return Err(format!(
                        "SoC {} block {} interrupt output {} names absent core {}",
                        self.id, block.id, interrupt.output, core
                    ));
                }
                if !interrupt_outputs.insert(interrupt.output.as_str()) {
                    return Err(format!(
                        "SoC {} block {} repeats interrupt output {}",
                        self.id, block.id, interrupt.output
                    ));
                }
            }
        }
        let mut view_addresses = BTreeSet::new();
        for block in &self.blocks {
            for view in &block.views {
                if !cores.contains(view.core.as_str()) {
                    return Err(format!(
                        "SoC {} block {} view names absent core {}",
                        self.id, block.id, view.core
                    ));
                }
                if !view_addresses.insert((view.core.as_str(), view.address)) {
                    return Err(format!("SoC {} repeats a block view address", self.id));
                }
            }
        }
        for decoder in &self.decoders {
            validate_id(&decoder.id)?;
            let mut choice_ids = BTreeSet::new();
            for choice in &decoder.choices {
                validate_id(&choice.id)?;
                if !choice_ids.insert(choice.id.as_str()) {
                    return Err(format!(
                        "SoC {} decoder {} repeats choice {}",
                        self.id, decoder.id, choice.id
                    ));
                }
            }
            for selection in std::iter::once(&decoder.initial)
                .chain(decoder.choices.iter().map(|choice| &choice.selection))
            {
                for mapping in &selection.processors {
                    if !mapping_ids.contains(mapping.as_str()) {
                        return Err(format!(
                            "SoC {} decoder {} refers to missing address mapping {mapping}",
                            self.id, decoder.id,
                        ));
                    }
                }
                for mapping in &selection.dma_mappings {
                    if !dma_ids.contains(mapping.as_str()) {
                        return Err(format!(
                            "SoC {} decoder {} refers to missing DMA mapping {mapping}",
                            self.id, decoder.id
                        ));
                    }
                }
            }
        }
        for clock in &self.clocks {
            validate_id(&clock.id)?;
            if let Some(parent) = &clock.parent_id
                && !self.clocks.iter().any(|candidate| candidate.id == *parent)
            {
                return Err(format!("SoC {} refers to missing clock {parent}", self.id));
            }
        }
        for block in &self.blocks {
            if let Some(ip) = &block.ip {
                validate_id(ip)?;
            }
            if let Some(parent) = &block.parent_block_id {
                validate_id(parent)?;
            }
            crate::ip::validate_register_layout(&block.registers, Some(block.size))?;
            if !block.registers.is_empty() && block.evidence.is_empty() {
                return Err(format!(
                    "SoC {} block {} has a register layout without evidence",
                    self.id, block.id
                ));
            }
            for evidence in &block.evidence {
                evidence.validate()?;
            }
            if let Some(clock_id) = &block.clock_id
                && !self.clocks.iter().any(|clock| clock.id == *clock_id)
            {
                return Err(format!(
                    "SoC {} block {} refers to missing clock {clock_id}",
                    self.id, block.id
                ));
            }
            if let Some(core_id) = &block.processor_core_id
                && (block.kind != SocBlockKind::InterruptController
                    || !self.processors.iter().any(|core| core.id == *core_id))
            {
                return Err(format!(
                    "SoC {} block {} has an invalid processor-core attachment",
                    self.id, block.id
                ));
            }
            if let Some(device) = &block.device {
                if !device.allowed_for(block.kind) {
                    return Err(format!(
                        "SoC {} block {} device model is not allowed by its kind",
                        self.id, block.id
                    ));
                }
                match device {
                    crate::soc::BlockDevice::Dma {
                        channels,
                        request_mux_block_id,
                        ..
                    } => {
                        if !blocks.contains(request_mux_block_id.as_str()) {
                            return Err(format!(
                                "SoC {} DMA block {} refers to missing request multiplexer {}",
                                self.id, block.id, request_mux_block_id
                            ));
                        }
                        if *channels == 0 {
                            return Err(format!(
                                "SoC {} DMA block {} has no channels",
                                self.id, block.id
                            ));
                        }
                    }
                    crate::soc::BlockDevice::SerialFlash {
                        aperture_block_id, ..
                    } => {
                        if !blocks.contains(aperture_block_id.as_str()) {
                            return Err(format!(
                                "SoC {} serial flash block {} refers to missing aperture {}",
                                self.id, block.id, aperture_block_id
                            ));
                        }
                    }
                    crate::soc::BlockDevice::ImagingInputBuffer {
                        sram_region_id,
                        bank_bytes,
                        ..
                    } => {
                        if !self
                            .memory_regions
                            .iter()
                            .any(|item| item.id == *sram_region_id)
                            || *bank_bytes == 0
                        {
                            return Err(format!(
                                "SoC {} input buffer {} has invalid SRAM banks",
                                self.id, block.id
                            ));
                        }
                    }
                    crate::soc::BlockDevice::GicV2 {
                        cpu_interface_block_id,
                        lines,
                        ..
                    } => {
                        if !self.blocks.iter().any(|item| {
                            item.id == *cpu_interface_block_id
                                && item.kind == SocBlockKind::InterruptController
                        }) {
                            return Err(format!(
                                "SoC {} GIC block {} refers to missing CPU interface {}",
                                self.id, block.id, cpu_interface_block_id
                            ));
                        }
                        if *lines == 0 {
                            return Err(format!(
                                "SoC {} GIC block {} has no lines",
                                self.id, block.id
                            ));
                        }
                    }
                    crate::soc::BlockDevice::GicV3 {
                        redistributor_block_id,
                        lines,
                        ..
                    } => {
                        if !self.blocks.iter().any(|item| {
                            item.id == *redistributor_block_id
                                && item.kind == SocBlockKind::InterruptController
                        }) {
                            return Err(format!(
                                "SoC {} GIC block {} refers to missing redistributor {}",
                                self.id, block.id, redistributor_block_id
                            ));
                        }
                        if *lines == 0 {
                            return Err(format!(
                                "SoC {} GIC block {} has no lines",
                                self.id, block.id
                            ));
                        }
                    }
                    crate::soc::BlockDevice::StillEngine { evidence, .. }
                    | crate::soc::BlockDevice::KbEngine { evidence, .. }
                    | crate::soc::BlockDevice::Dsp { evidence, .. } => {
                        for item in evidence {
                            item.validate()?;
                        }
                    }
                    crate::soc::BlockDevice::FilterEngine {
                        memory_types_block_id,
                        evidence,
                        ..
                    } => {
                        if !blocks.contains(memory_types_block_id.as_str()) {
                            return Err(format!(
                                "SoC {} filter engine {} refers to missing memory-type block {}",
                                self.id, block.id, memory_types_block_id
                            ));
                        }
                        for item in evidence {
                            item.validate()?;
                        }
                    }
                    crate::soc::BlockDevice::CountdownTimer {
                        channels,
                        counter_block_id,
                        ..
                    } => {
                        if !blocks.contains(counter_block_id.as_str()) {
                            return Err(format!(
                                "SoC {} countdown timer {} refers to missing counter block {}",
                                self.id, block.id, counter_block_id
                            ));
                        }
                        if *channels == 0 {
                            return Err(format!(
                                "SoC {} countdown timer {} has no channels",
                                self.id, block.id
                            ));
                        }
                    }
                    crate::soc::BlockDevice::ControlRequest { request_offset, .. }
                    | crate::soc::BlockDevice::ControlGroup { request_offset, .. } => {
                        if *request_offset >= block.size {
                            return Err(format!(
                                "SoC {} control block {} has its request word outside its window",
                                self.id, block.id
                            ));
                        }
                    }
                    crate::soc::BlockDevice::HdmiTransmitter {
                        hot_plug_block_id, ..
                    } => {
                        if !self.blocks.iter().any(|other| {
                            &other.id == hot_plug_block_id
                                && matches!(
                                    other.device,
                                    Some(crate::soc::BlockDevice::CableStatus { .. })
                                )
                        }) {
                            return Err(format!(
                                "SoC {} HDMI transmitter {} names no cable-status block {}",
                                self.id, block.id, hot_plug_block_id
                            ));
                        }
                    }
                    crate::soc::BlockDevice::JpegCodec {
                        memory_type_block_id: Some(memory_type_block_id),
                        ..
                    } => {
                        if !blocks.contains(memory_type_block_id.as_str()) {
                            return Err(format!(
                                "SoC {} JPEG block {} refers to missing memory-type block {}",
                                self.id, block.id, memory_type_block_id
                            ));
                        }
                    }
                    crate::soc::BlockDevice::UsbCondition { .. }
                    | crate::soc::BlockDevice::JpegCodec { .. }
                    | crate::soc::BlockDevice::Display { .. }
                    | crate::soc::BlockDevice::SerialDma { .. }
                    | crate::soc::BlockDevice::CompanionDma { .. }
                    | crate::soc::BlockDevice::SensorCommand { .. }
                    | crate::soc::BlockDevice::ImagingReceiver { .. }
                    | crate::soc::BlockDevice::ControlBus { .. }
                    | crate::soc::BlockDevice::SecondaryBus { .. }
                    | crate::soc::BlockDevice::Nand { .. }
                    | crate::soc::BlockDevice::LoaderDma { .. }
                    | crate::soc::BlockDevice::Decompressor { .. }
                    | crate::soc::BlockDevice::Usb { .. }
                    | crate::soc::BlockDevice::UsbPhy { .. }
                    | crate::soc::BlockDevice::SdHostClock { .. }
                    | crate::soc::BlockDevice::Gpio { .. }
                    | crate::soc::BlockDevice::Adc { .. }
                    | crate::soc::BlockDevice::Dmp { .. }
                    | crate::soc::BlockDevice::Movdc { .. }
                    | crate::soc::BlockDevice::IoGroups { .. }
                    | crate::soc::BlockDevice::Spi { .. }
                    | crate::soc::BlockDevice::IntervalTimer { .. }
                    | crate::soc::BlockDevice::RegisterBlock { .. }
                    | crate::soc::BlockDevice::Pl330 { .. }
                    | crate::soc::BlockDevice::SerialPort { .. }
                    | crate::soc::BlockDevice::FaceDetection { .. }
                    | crate::soc::BlockDevice::SdHost { .. }
                    | crate::soc::BlockDevice::XppUsb { .. }
                    | crate::soc::BlockDevice::DisplayOutput { .. }
                    | crate::soc::BlockDevice::PllClocks { .. }
                    | crate::soc::BlockDevice::ImagingControl { .. }
                    | crate::soc::BlockDevice::ImagingStatistics { .. }
                    | crate::soc::BlockDevice::HdmiTx { .. }
                    | crate::soc::BlockDevice::FrameSync { .. }
                    | crate::soc::BlockDevice::ResetGates { .. }
                    | crate::soc::BlockDevice::DramController { .. }
                    | crate::soc::BlockDevice::PowerControl { .. }
                    | crate::soc::BlockDevice::ByteI2c { .. }
                    | crate::soc::BlockDevice::I2c { .. }
                    | crate::soc::BlockDevice::XppSd { .. }
                    | crate::soc::BlockDevice::H264Encoder { .. }
                    | crate::soc::BlockDevice::Xp5Timer { .. }
                    | crate::soc::BlockDevice::Xp5TimerExtended { .. }
                    | crate::soc::BlockDevice::SerialFlashAperture { .. }
                    | crate::soc::BlockDevice::SerialFlashController { .. }
                    | crate::soc::BlockDevice::FlashStorageDma { .. }
                    | crate::soc::BlockDevice::Gates { .. }
                    | crate::soc::BlockDevice::ClockBanks { .. }
                    | crate::soc::BlockDevice::PanelPll { .. }
                    | crate::soc::BlockDevice::GeneralDma { .. }
                    | crate::soc::BlockDevice::AudioDma { .. }
                    | crate::soc::BlockDevice::Xp5Gpio { .. }
                    | crate::soc::BlockDevice::Xp5Adc { .. }
                    | crate::soc::BlockDevice::Temperature { .. }
                    | crate::soc::BlockDevice::InterprocessorMailbox { .. }
                    | crate::soc::BlockDevice::AudioSerial { .. }
                    | crate::soc::BlockDevice::MemoryConfiguration { .. }
                    | crate::soc::BlockDevice::DdrPhy { .. }
                    | crate::soc::BlockDevice::CableStatus { .. }
                    | crate::soc::BlockDevice::SdInterface { .. }
                    | crate::soc::BlockDevice::SdhciUhs2 { .. }
                    | crate::soc::BlockDevice::DisplayOutputLink { .. }
                    | crate::soc::BlockDevice::Renderer { .. }
                    | crate::soc::BlockDevice::ImagingPhy { .. }
                    | crate::soc::BlockDevice::ImagingInput { .. }
                    | crate::soc::BlockDevice::ImagingResize { .. }
                    | crate::soc::BlockDevice::ImagingPaf { .. }
                    | crate::soc::BlockDevice::ImagingPreview { .. }
                    | crate::soc::BlockDevice::ImagingRifpIo { .. }
                    | crate::soc::BlockDevice::ImagingRifp { .. }
                    | crate::soc::BlockDevice::ImagingTnr { .. }
                    | crate::soc::BlockDevice::ImagingFcnv { .. }
                    | crate::soc::BlockDevice::ImagingFilterScaler { .. }
                    | crate::soc::BlockDevice::ImagingRzl2 { .. }
                    | crate::soc::BlockDevice::ImagingResz { .. }
                    | crate::soc::BlockDevice::InputCapture { .. }
                    | crate::soc::BlockDevice::Pl011 { .. }
                    | crate::soc::BlockDevice::Pl022 { .. }
                    | crate::soc::BlockDevice::Completion { .. }
                    | crate::soc::BlockDevice::VideoCodec { .. }
                    | crate::soc::BlockDevice::ImagingBuffer { .. }
                    | crate::soc::BlockDevice::BootControl { .. }
                    | crate::soc::BlockDevice::Xp5ImagingStatistics { .. }
                    | crate::soc::BlockDevice::ImagingDsp { .. }
                    | crate::soc::BlockDevice::UnmodeledBusDrain { .. }
                    | crate::soc::BlockDevice::BankCommand { .. }
                    | crate::soc::BlockDevice::RegisterStorage { .. } => {}
                }
            }
        }
        let block_by_id: BTreeMap<_, _> = self
            .blocks
            .iter()
            .map(|block| (block.id.as_str(), block))
            .collect();
        let mut children: BTreeMap<&str, Vec<(u64, u64, &str)>> = BTreeMap::new();
        for block in &self.blocks {
            let Some(parent_id) = &block.parent_block_id else {
                continue;
            };
            let mut current = parent_id.as_str();
            let mut seen = BTreeSet::new();
            loop {
                if !seen.insert(current) {
                    return Err(format!(
                        "SoC {} block {} has a parent cycle",
                        self.id, block.id
                    ));
                }
                let parent = block_by_id.get(current).ok_or_else(|| {
                    format!(
                        "SoC {} block {} refers to missing parent block {current}",
                        self.id, block.id
                    )
                })?;
                match &parent.parent_block_id {
                    Some(next) => current = next,
                    None => break,
                }
            }
            let parent = block_by_id[parent_id.as_str()];
            let parent_end = parent
                .base
                .checked_add(parent.size)
                .ok_or_else(|| format!("SoC {} block {} extent overflows", self.id, parent.id))?;
            let child_end = block
                .base
                .checked_add(block.size)
                .ok_or_else(|| format!("SoC {} block {} extent overflows", self.id, block.id))?;
            if block.base < parent.base || child_end > parent_end {
                return Err(format!(
                    "SoC {} block {} lies outside its parent block {parent_id}",
                    self.id, block.id
                ));
            }
            children
                .entry(parent_id)
                .or_default()
                .push((block.base, child_end, block.id.as_str()));
        }
        for (parent_id, mut siblings) in children {
            siblings.sort_unstable();
            if siblings.windows(2).any(|pair| pair[0].1 > pair[1].0) {
                return Err(format!(
                    "SoC {} blocks nested in {parent_id} overlap",
                    self.id
                ));
            }
        }
        let mut has_power_on_fill = false;
        for region in &self.memory_regions {
            validate_id(&region.id)?;
            if let Some(fill) = &region.power_on_ram_fill {
                if region.kind != MemoryKind::Dram {
                    return Err(format!(
                        "SoC {} region {} declares a power-on fill outside DRAM",
                        self.id, region.id
                    ));
                }
                if has_power_on_fill {
                    return Err(format!(
                        "SoC {} declares a power-on fill on more than one region",
                        self.id
                    ));
                }
                has_power_on_fill = true;
                fill.evidence.validate()?;
            }
            let mut consumers = BTreeSet::new();
            for consumer in &region.consumers {
                validate_id(consumer)?;
                if !consumers.insert(consumer.as_str()) {
                    return Err(format!(
                        "SoC {} region {} repeats consumer {consumer}",
                        self.id, region.id
                    ));
                }
            }
        }
        for mapping in &self.mappings {
            if !cores.contains(mapping.core.as_str()) {
                return Err(format!(
                    "SoC {} address mapping refers to missing core {}",
                    self.id, mapping.core
                ));
            }
        }
        for write in &self.reset.coprocessor_writes {
            if !cores.contains(write.core.as_str()) {
                return Err(format!(
                    "SoC {} reset refers to missing core {}",
                    self.id, write.core
                ));
            }
        }
        Ok(())
    }
}

/// A processor core and its hardware reset state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct ProcessorCore {
    /// Core identity within its SoC.
    pub id: String,
    /// Implemented processor model.
    pub model: ProcessorModel,
    /// Whether this core leaves reset when the SoC starts, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released: Option<bool>,
    /// Initial architectural register values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub registers: Vec<RegisterValue>,
    /// Clock domain supplying this core, when specified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_id: Option<String>,
    /// Optional M-profile hardware state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mprofile: Option<MProfileState>,
    /// Optional R-profile hardware state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rprofile: Option<RProfileState>,
    /// Optional A-profile application-processor state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aprofile: Option<AProfileState>,
    /// How this core's facts not recorded elsewhere were established.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<crate::provenance::Evidence>,
}

/// A processor core model supported by the current catalog.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum ProcessorModel {
    /// Cortex-R5F family processor.
    CortexR5f,
    /// Cortex-A7 family processor.
    CortexA7,
    /// Cortex-A53 family processor.
    CortexA53,
    /// Cortex-M4 family processor.
    CortexM4,
}

/// An initial value for an architectural register.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct RegisterValue {
    /// Register selected for initialization.
    pub register: ProcessorRegister,
    /// Initial register value.
    pub value: u64,
}

/// Architectural registers explicitly initialized by a catalog record.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum ProcessorRegister {
    /// Program counter.
    Pc,
    /// Stack pointer.
    Sp,
    /// Program status register.
    Pstate,
    /// Current program status register.
    Cpsr,
}

/// M-profile processor identification state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct MProfileState {
    /// CPUID register value presented by the processor, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpuid: Option<u32>,
    /// Vector-table address after reset.
    pub vector_base: u64,
}

/// R-profile processor identification and TCM state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct RProfileState {
    /// CP14 processor identity register value.
    pub cp14_identity: u32,
    /// ATCM state after reset.
    pub atcm: TcmState,
    /// BTCM state after reset.
    pub btcm: TcmState,
    /// Private, non-coherent write-back L1 data cache, as CCSIDR reports it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_cache: Option<DataCacheGeometry>,
}

/// L1 data-cache geometry.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct DataCacheGeometry {
    /// Line size in bytes.
    pub line_bytes: u32,
    /// Number of sets.
    pub sets: u32,
    /// Associativity.
    pub ways: u32,
    /// What line traffic costs the processor. A run that times its data
    /// cache charges these to virtual time; without them it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<DataCacheTiming>,
}

/// Processor cycles of L1 data-cache line traffic, as camera measurements
/// fit them.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct DataCacheTiming {
    /// Cycles a load or an allocating store waits for a line fill.
    pub fill_cycles: u32,
    /// Cycles a dirty victim's write-back costs.
    pub write_back_cycles: u32,
}

/// A-profile application-processor state, tagged by architecture.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum AProfileState {
    /// ARMv7-A configuration base and cache capacities.
    Armv7a {
        /// Configuration base address presented to the core.
        configuration_base: u64,
        /// Declared cache capacities.
        caches: CacheGeometry,
    },
    /// ARMv8-A identification, affinity and architectural timer wiring.
    Armv8a {
        /// MIDR_EL1 identification value.
        midr_el1: u64,
        /// MPIDR_EL1 affinity value.
        affinity: u64,
        /// Clock domain supplying the architectural counter.
        counter_clock_id: String,
        /// Clock domain supplying the performance monitor.
        pmu_clock_id: String,
        /// Physical architectural timer interrupt line.
        physical_timer_irq: u32,
        /// Virtual architectural timer interrupt line.
        virtual_timer_irq: u32,
    },
}

/// Cache capacities declared for an A-profile core.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct CacheGeometry {
    /// Level-one data-cache capacity.
    pub l1_data_bytes: u64,
    /// Level-one instruction-cache capacity.
    pub l1_instruction_bytes: u64,
    /// Shared level-two cache capacity.
    pub l2_bytes: u64,
}

/// A tightly coupled memory reset state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct TcmState {
    /// TCM capacity in bytes.
    pub bytes: u64,
    /// Address selected by the processor at reset.
    pub reset_address: u64,
}

/// A memory region provided by a SoC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct MemoryRegion {
    /// Region identity within the SoC.
    pub id: String,
    /// Region's physical base address.
    pub base: u64,
    /// Region capacity or a reference to body DRAM capacity.
    pub size: RegionSize,
    /// Hardware memory type.
    pub kind: MemoryKind,
    /// The byte every cell of this region holds at power-on, when a camera
    /// measured it, with the evidence for that measurement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_on_ram_fill: Option<PowerOnFill>,
    /// Devices that consume this region without a register window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consumers: Vec<String>,
}

/// A measured power-on fill byte for a memory region or a body's DRAM.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct PowerOnFill {
    /// The byte every cell holds at power-on.
    pub byte: u8,
    /// How the byte was established.
    pub evidence: Evidence,
}

/// A memory extent with no repeated body-specific capacity.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum RegionSize {
    /// A fixed byte length owned by the SoC.
    Bytes { bytes: u64 },
    /// The selected body's declared DRAM capacity.
    BodyDram,
    /// The selected body's declared DRAM capacity after its first `bytes`,
    /// which the SoC maps separately.
    BodyDramAfter { bytes: u64 },
}

/// Memory technologies exposed by the SoC.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum MemoryKind {
    /// Dynamic random-access memory.
    Dram,
    /// Read-only boot memory.
    Rom,
    /// Static random-access memory.
    Sram,
    /// Tightly coupled processor memory.
    Tcm,
}

/// A named register or address block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SocBlock {
    /// Block identity used by bodies and run inputs.
    pub id: String,
    /// IP record this block instantiates, when the design is shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "string | null")
    )]
    pub ip: Option<String>,
    /// Physical base address of the block.
    pub base: u64,
    /// Addressable block size in bytes.
    pub size: u64,
    /// Block's modeled hardware category.
    pub kind: SocBlockKind,
    /// Containing block, when this block is nested in a larger controller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "string | null")
    )]
    pub parent_block_id: Option<String>,
    /// Processor core directly served by this block, for per-core interrupt controllers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "string | null")
    )]
    pub processor_core_id: Option<String>,
    /// Clock domain supplying this block, when specified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_id: Option<String>,
    /// Device domain that serves this block, when the design assigns one.
    ///
    /// A domain is a separate bus in the emulator; the shared board bus keeps
    /// every block without this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Per-core addresses where processors see this block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<SocBlockView>,
    /// Interrupt outputs raised by this block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interrupts: Vec<SocBlockInterrupt>,
    /// Device model and its typed parameters, when declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "BlockDevice | null")
    )]
    pub device: Option<crate::soc::BlockDevice>,
    /// Register layout of a block with no IP record.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub registers: Vec<crate::ip::BlockRegister>,
    /// How the block's facts were established.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<crate::provenance::Evidence>,
}

/// One block record file under `soc/<id>/blocks/`: the block's fields beside
/// its schema identity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SocBlockRecord {
    /// Stable schema URI for a block record.
    #[serde(rename = "$schema")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "\"https://fujimod.com/schemas/soc-block.schema.json\"")
    )]
    pub schema_uri: String,
    /// Block record version.
    pub schema: u32,
    /// The block's facts.
    #[serde(flatten)]
    pub block: SocBlock,
}

impl SocBlockRecord {
    /// Check the record version, position identity and block identity.
    pub fn validate(&self, file_id: &str) -> Result<(), String> {
        if self.schema != 1 || self.schema_uri != SOC_BLOCK_SCHEMA_URI {
            return Err(format!("block {file_id} schema or version differs"));
        }
        if self.block.id != file_id {
            return Err(format!(
                "block file {file_id} declares identity {}",
                self.block.id
            ));
        }
        Ok(())
    }
}

impl SocBlock {
    /// Refuse a run overlay change to a fact that is not a declared stand-in.
    pub fn require_stand_in_override(&self, field: &str) -> Result<(), String> {
        if self
            .evidence
            .iter()
            .any(crate::provenance::Evidence::permits_override)
        {
            Ok(())
        } else {
            Err(format!(
                "run overlay changes block {} {field}, whose evidence is not a stand-in",
                self.id
            ))
        }
    }
}

/// One processor core's address window into a SoC block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SocBlockView {
    /// Processor core using this view.
    pub core: String,
    /// Processor-visible address.
    pub address: u64,
    /// Offset in the block for a subwindow, when nonzero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "number | null")
    )]
    pub offset: Option<u64>,
}

/// One interrupt output raised by a SoC block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SocBlockInterrupt {
    /// Named output or channel within the block.
    pub output: String,
    /// Interrupt-controller line raised by the output.
    pub line: u32,
    /// Processor core receiving a fixed route; absent when the controller selects it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "string | null")
    )]
    pub core: Option<String>,
    /// Pad level that asserts a pin output's line; absent when the line follows the active
    /// level of the body signal wired to the pad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "boolean | null")
    )]
    pub asserted_level: Option<bool>,
}

/// Hardware block categories represented in the catalog.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum SocBlockKind {
    /// General-purpose input/output controller.
    Gpio,
    /// Analog-to-digital converter.
    Adc,
    /// Interrupt controller.
    InterruptController,
    /// Timer controller.
    Timer,
    /// Direct-memory-access controller.
    Dma,
    /// Serial control-bus controller.
    ControlBus,
    /// General-purpose serial controller.
    SerialController,
    /// Nonvolatile memory controller.
    NandController,
    /// Removable-card controller.
    SdCardController,
    /// USB controller.
    UsbController,
    /// Display controller.
    DisplayController,
    /// Imaging controller.
    ImagingController,
    /// System reset controller.
    ResetController,
    /// Clock controller.
    ClockController,
    /// Memory controller.
    MemoryController,
    /// Audio serial controller.
    AudioController,
    /// Addressable register window with no assigned functional category.
    AddressWindow,
}

/// A SoC clock domain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct ClockDomain {
    /// Clock-domain identity.
    pub id: String,
    /// Clock frequency in hertz, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_hz: Option<u64>,
    /// Parent clock-domain identity, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

/// A processor address-space mapping.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct AddressMapping {
    /// Stable identity used by decoder selections.
    pub id: String,
    /// Processor core using this mapping.
    pub core: String,
    /// Address visible to the processor.
    pub address: u64,
    /// Physical target address.
    pub physical: u64,
    /// Mapping extent, including a body DRAM reference when applicable.
    pub size: RegionSize,
    /// Read, write and execute permission bits.
    pub permissions: u8,
}

/// A DMA address-space mapping.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct DmaMapping {
    /// Stable identity used by decoder selections.
    pub id: String,
    /// DMA-visible address.
    pub address: u64,
    /// Physical target address.
    pub physical: u64,
    /// Mapping extent, including a body DRAM reference when applicable.
    pub size: RegionSize,
    /// Read, write and execute permission bits.
    pub permissions: u8,
}

/// A selectable SoC address decoder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct AddressDecoder {
    /// Decoder identity.
    pub id: String,
    /// Initially selected target IDs.
    pub initial: DecoderSelection,
    /// Other supported named decoder states.
    pub choices: Vec<DecoderChoice>,
}

/// The processor and DMA routes selected by a decoder state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct DecoderSelection {
    /// Processor address mappings selected by this state.
    pub processors: Vec<String>,
    /// DMA mapping identities selected by this state.
    pub dma_mappings: Vec<String>,
}

/// A named alternate decoder state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct DecoderChoice {
    /// Choice identity selected by a hardware strap or control.
    pub id: String,
    /// Routes enabled by this choice.
    pub selection: DecoderSelection,
}

/// Hardware state applied when a SoC leaves reset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SocReset {
    /// Optional secondary-core release register.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<CoreRelease>,
    /// Coprocessor register writes applied during reset.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coprocessor_writes: Vec<CoprocessorWrite>,
}

/// A secondary-core release condition.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct CoreRelease {
    /// Release register address.
    pub register: u64,
    /// Register bit set when the core is released.
    pub mask: u32,
    /// Interrupt or reset source used to release the core.
    pub source: u32,
    /// Reset vector address selected on release.
    pub target: u64,
}

/// A CP15 or CP14 coprocessor register write during reset.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct CoprocessorWrite {
    /// Processor core receiving the write.
    pub core: String,
    /// Coprocessor selector.
    pub cp: u8,
    /// Register width selector.
    pub wide: bool,
    /// Secure-state selector.
    pub secure: u8,
    /// CRn selector.
    pub crn: u8,
    /// CRm selector.
    pub crm: u8,
    /// Opcode selector 1.
    pub opc1: u8,
    /// Opcode selector 2.
    pub opc2: u8,
    /// Bits set in the selected register.
    pub set_bits: u64,
}

/// A named camera body and its physical components.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct Body {
    /// Stable schema URI for this body record.
    #[serde(rename = "$schema")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "\"https://fujimod.com/schemas/body.schema.json\"")
    )]
    pub schema_uri: String,
    /// Body record version.
    pub schema: u32,
    /// Stable body identity.
    pub id: String,
    /// SoC identity implemented by this body.
    pub soc_id: String,
    /// Installed DRAM capacity in bytes, when established by hardware evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "number | null")
    )]
    pub dram_bytes: Option<u64>,
    /// The byte this body's DRAM holds at power-on, when a camera measured a
    /// value that differs from its processor's DRAM region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_on_ram_fill: Option<PowerOnFill>,
    /// Optional body-specific physical attachments and signal routing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "BodyHardware | null")
    )]
    pub hardware: Option<crate::assembly::BodyHardware>,
    /// Body-mapped RAM extents when the board exposes a non-default memory map.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ram_regions: Vec<BodyRamRegion>,
    /// Optional installed NAND geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nand: Option<NandGeometry>,
    /// Optional sensor assembly and its physical characteristics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor: Option<SensorAssembly>,
    /// Optional lens assembly and its physical characteristics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<LensAssembly>,
    /// Optional display assembly and its physical characteristics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayAssembly>,
    /// Optional MCU endpoint and its body-specific serial wiring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microcontroller: Option<MicrocontrollerAssembly>,
    /// Optional power-controller endpoint and its body-specific wiring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_control: Option<PowerControlAssembly>,
    /// The power supply and external inputs used for cold reconstruction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_supply: Option<PowerSupplyBinding>,
    /// Optional removable-card slot and its body-specific contacts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_slot: Option<CardSlotAssembly>,
    /// The removable storage slots the body has, in the order the camera
    /// numbers them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub storage_slots: Vec<StorageSlot>,
    /// Storage resources and physical RAM ranges that survive loss of power.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub durable_media: Vec<DurableMedium>,
    /// Physical control-bus devices installed in this body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub control_bus_chips: Vec<ControlBusChip>,
    /// Declared physical control and peripheral connections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<BodyConnection>,
    /// Reusable part identities installed in this body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// Processor blocks this board leaves unconnected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub absent_blocks: Vec<String>,
    /// Physical links between named body connections and SoC blocks or parts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wiring: Vec<BodyWiring>,
}

impl Body {
    /// Validate the record's schema identity and component references.
    pub fn validate(&self, selected_id: &str) -> Result<(), String> {
        if self.schema != 1 || self.schema_uri != BODY_SCHEMA_URI || self.id != selected_id {
            return Err("body schema or identity differs".into());
        }
        validate_id(&self.id)?;
        validate_id(&self.soc_id)?;
        if self.dram_bytes == Some(0) {
            return Err(format!("body {} has no DRAM capacity", self.id));
        }
        if let Some(fill) = &self.power_on_ram_fill {
            fill.evidence.validate()?;
        }
        if let Some(hardware) = &self.hardware {
            hardware.validate(self)?;
        }
        let mut region_ids = BTreeSet::new();
        let mut region_extents = Vec::new();
        let mut dram_region_bytes = 0u64;
        for region in &self.ram_regions {
            validate_id(&region.id)?;
            if region.bytes == 0
                || region.base.checked_add(region.bytes).is_none()
                || !region_ids.insert(region.id.as_str())
                || !matches!(region.kind, MemoryKind::Dram | MemoryKind::Sram)
            {
                return Err(format!("body {} has an invalid RAM region", self.id));
            }
            if region.kind == MemoryKind::Dram {
                dram_region_bytes = dram_region_bytes
                    .checked_add(region.bytes)
                    .ok_or_else(|| format!("body {} DRAM extent overflows", self.id))?;
            }
            region_extents.push((region.base, region.base + region.bytes));
        }
        region_extents.sort_unstable();
        if region_extents.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return Err(format!("body {} RAM regions overlap", self.id));
        }
        if self
            .dram_bytes
            .is_some_and(|dram_bytes| dram_region_bytes != 0 && dram_region_bytes != dram_bytes)
        {
            return Err(format!(
                "body {} DRAM regions differ from its capacity",
                self.id
            ));
        }
        let mut slots = BTreeSet::new();
        for slot in &self.storage_slots {
            if !slots.insert(slot.id) || slot.basis.trim().is_empty() {
                return Err(format!(
                    "body {} repeats a storage slot or declares one without a basis",
                    self.id
                ));
            }
        }
        let mut durable_resources = Vec::new();
        let mut retained_ram = Vec::new();
        for medium in &self.durable_media {
            match medium {
                DurableMedium::Card { resource }
                | DurableMedium::Nand { resource }
                | DurableMedium::Flash { resource } => {
                    durable_resources.push(resource.as_str());
                }
                DurableMedium::Ram { base, bytes } => {
                    let end = base
                        .checked_add(*bytes)
                        .filter(|end| end > base)
                        .ok_or("invalid retained RAM range")?;
                    retained_ram.push((*base, end));
                }
            }
        }
        unique_ids(durable_resources, "durable resource")?;
        if let Some(supply) = &self.power_supply {
            validate_id(&supply.resource)?;
            if let Some(gpio) = &supply.gpio_hold {
                validate_id(gpio)?;
                if supply.hold_clock.is_some() || supply.serial_hold.is_some() {
                    return Err(format!("body {} has multiple supply hold sources", self.id));
                }
            }
            if let Some(controller) = &supply.alarm_controller {
                validate_id(controller)?;
            }
            if let Some(clock) = &supply.hold_clock {
                validate_id(clock)?;
            }
            if let Some(serial) = &supply.serial_hold {
                validate_id(&serial.controller)?;
                let registers = &serial.retained_registers;
                let distinct = registers.iter().collect::<BTreeSet<_>>();
                if supply.hold_clock.is_some()
                    || serial.register >= 0x80
                    || registers.iter().any(|&register| register >= 0x80)
                    || distinct.len() != registers.len()
                {
                    return Err(format!(
                        "body {} has an invalid serial supply hold",
                        self.id
                    ));
                }
            }
            unique_ids(
                supply.logic_inputs.iter().map(String::as_str),
                "retained logic input",
            )?;
            if let Some(switch) = &supply.switch {
                validate_id(&switch.control)?;
                validate_id(&switch.on)?;
            }
        }
        retained_ram.sort_unstable();
        if retained_ram.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return Err(format!("body {} has overlapping retained RAM", self.id));
        }
        unique_ids(self.parts.iter().map(String::as_str), "body part")?;
        unique_ids(
            self.absent_blocks.iter().map(String::as_str),
            "body absent block",
        )?;
        unique_ids(
            self.connections.iter().map(|item| item.id.as_str()),
            "body connection",
        )?;
        for connection in &self.connections {
            if let Some(evidence) = &connection.evidence {
                evidence.validate()?;
            }
        }
        unique_ids(
            self.control_bus_chips.iter().map(|item| item.id.as_str()),
            "control-bus endpoint",
        )?;
        for chip in &self.control_bus_chips {
            validate_id(&chip.id)?;
            validate_id(&chip.controller_id)?;
            if chip.address > 0x7f || chip.polarity_selector > 1 {
                return Err(format!(
                    "body {} has an invalid control-bus endpoint {}",
                    self.id, chip.id
                ));
            }
        }
        for connection_id in [
            self.sensor.as_ref().map(|item| item.connection_id.as_str()),
            self.lens.as_ref().map(|item| item.connection_id.as_str()),
            self.display
                .as_ref()
                .map(|item| item.connection_id.as_str()),
            self.microcontroller
                .as_ref()
                .map(|item| item.connection_id.as_str()),
            self.power_control
                .as_ref()
                .map(|item| item.connection_id.as_str()),
            self.card_slot
                .as_ref()
                .map(|item| item.connection_id.as_str()),
        ]
        .into_iter()
        .flatten()
        {
            if !self.connections.iter().any(|item| item.id == connection_id) {
                return Err(format!(
                    "body {} component refers to missing connection {connection_id}",
                    self.id
                ));
            }
        }
        for connection_id in self
            .lens
            .as_ref()
            .into_iter()
            .flat_map(|lens| {
                lens.home_connections
                    .iter()
                    .map(|home| home.connection_id.as_str())
                    .chain(lens.encoder_connection_id.iter().map(String::as_str))
                    .chain(std::iter::once(lens.route.select_connection_id.as_str()))
            })
            .chain(
                self.display
                    .as_ref()
                    .and_then(|display| display.route.as_ref())
                    .map(|route| route.select_connection_id.as_str()),
            )
            .chain(
                self.microcontroller
                    .as_ref()
                    .map(|mcu| mcu.select_connection_id.as_str()),
            )
            .chain(
                self.power_control
                    .as_ref()
                    .map(|power| power.select_connection_id.as_str()),
            )
        {
            if !self.connections.iter().any(|item| item.id == connection_id) {
                return Err(format!(
                    "body {} wiring refers to missing connection {connection_id}",
                    self.id
                ));
            }
        }
        for link in &self.wiring {
            validate_id(&link.source_id)?;
            validate_id(&link.target_id)?;
        }
        Ok(())
    }
}

/// A body-specific mapped RAM extent.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct BodyRamRegion {
    /// Stable region identity within the body.
    pub id: String,
    /// Physical base address of the region.
    pub base: u64,
    /// Region capacity in bytes.
    pub bytes: u64,
    /// Memory type exposed by the body.
    pub kind: MemoryKind,
}

/// A constructed supply and the external inputs that cross a cold boot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct PowerSupplyBinding {
    pub resource: String,
    /// Connect a switch-wake supply to this EXR II clock's supply-hold output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_clock: Option<String>,
    /// SoC GPIO block whose declared latch releases this XP5 rail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpio_hold: Option<String>,
    /// SoC serial controller carrying the XP5 wake-alarm part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alarm_controller: Option<String>,
    /// Connect the supply to a write on the body's checksum serial controller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial_hold: Option<SerialSupplyHold>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<PowerSwitchBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logic_inputs: Vec<String>,
}

/// Checksum power-controller registers that act on the external supply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SerialSupplyHold {
    /// SoC block carrying the power-controller endpoint.
    pub controller: String,
    pub register: u8,
    pub off_value: u16,
    /// Register words kept by the external power-controller part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retained_registers: Vec<u8>,
}

/// The physical control and position connected to the supply's wake input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct PowerSwitchBinding {
    pub control: String,
    pub on: String,
}

/// A storage resource or RAM range that survives loss of power.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum DurableMedium {
    /// External card slot. A run may omit its controller.
    Card { resource: String },
    /// Internal NAND.
    Nand { resource: String },
    /// Internal flash storage exposed through a flash aperture or controller.
    Flash { resource: String },
    /// Retained physical RAM range, including any bytes outside CPU mappings.
    Ram { base: u64, bytes: u64 },
}

/// NAND geometry installed in a camera body or storage part.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct NandGeometry {
    /// Total main-area capacity in bytes.
    pub bytes: u64,
    /// Main-area page size in bytes.
    pub page_bytes: u32,
    /// Pages per erase block.
    pub pages_per_block: u32,
    /// Spare-area size per page in bytes.
    pub spare_bytes: u32,
}

/// A camera sensor assembly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SensorAssembly {
    /// Reusable sensor part identity.
    pub part_id: String,
    /// Body connection identity carrying sensor control and data signals.
    pub connection_id: String,
    /// Body-specific serial control-bus endpoint, when documented.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_bus: Option<ControlBusAttachment>,
}

/// Control-bus route for one physical part installed in a camera body.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct ControlBusAttachment {
    /// Descriptor-table polarity selector, when established for the installed device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity_selector: Option<u32>,
    /// SoC control-bus block identity.
    pub controller_id: String,
    /// Controller channel index.
    pub channel: u8,
    /// Seven-bit endpoint address.
    pub address: u8,
}

/// Sensor image and timing geometry.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SensorRaster {
    /// Sensor output width in pixels.
    pub width: u32,
    /// Sensor output height in pixels.
    pub height: u32,
    /// Active image area as `[x, y, width, height]`.
    pub image_area: [u32; 4],
    /// Sensor clock frequency in hertz when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_clock_hz: Option<u64>,
}

/// Radiometric, timing and projection facts of an image sensor. Each value is a
/// declared catalog input; its basis is recorded in the part document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SensorRadiometry {
    /// Unity-gain ADC saturation in lux-seconds.
    pub saturation_lux_seconds: f64,
    /// Declared white-pixel luminance in candela per square metre for scene input.
    pub white_luminance: f64,
    /// Ticks per second of the sensor frame clock.
    pub ticks_per_second: u64,
    /// Sensor scan period in ticks.
    pub period_ticks: u64,
    /// Output index of the sensor's shutter signal.
    pub shutter_output: u32,
    /// Leaf-shutter closing delay as `(aperture coordinate, seconds)` pairs.
    pub shutter_closing_delay_seconds: Vec<(f64, f64)>,
    /// Rolling readout references, one per readout mode.
    pub rolling_references: Vec<SensorRollingReference>,
    /// Invalid readouts while a sensor drive-mode change acquires sync.
    pub mode_change_frames: u8,
    /// Full preview readout field in sensor command-window coordinates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_field: Option<[u32; 2]>,
    /// Lens projection onto the sensor.
    pub projection: SensorProjection,
}

/// One rolling-readout reference of an image sensor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SensorRollingReference {
    /// Readout mode register value.
    pub mode: u8,
    /// Horizontal timing word.
    pub horizontal: u32,
    /// Vertical timing word.
    pub vertical: u32,
    /// Readout line count.
    pub lines: u32,
}

/// Lens projection onto an image sensor, as an ideal thin-lens approximation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SensorProjection {
    /// Focal length in millimetres.
    pub focal_length_mm: f64,
    /// Subject distance in millimetres.
    pub subject_distance_mm: f64,
    /// Sensor width in millimetres.
    pub sensor_width_mm: f64,
    /// Illumination falloff across the image.
    pub relative_illumination: SensorIllumination,
}

/// Image-circle illumination model of a sensor projection.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum SensorIllumination {
    /// No falloff across the image.
    Uniform,
    /// Cosine-fourth falloff across the image.
    CosineFourth,
    /// Measured radial falloff, 1 / (1 + r2 rho^2 + r4 rho^4), with rho the
    /// image-plane radius over the sensor half-diagonal.
    RadialPolynomial {
        /// Coefficient of rho^2.
        r2: f64,
        /// Coefficient of rho^4.
        r4: f64,
    },
}

/// A sensor's physical control-bus connection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SensorControlInterface {
    /// Register-address width in bits.
    pub register_address_bits: u8,
    /// Data width in bits.
    pub data_bits: u8,
}

/// A body lens assembly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct LensAssembly {
    /// Reusable lens part identity.
    pub part_id: String,
    /// Body connection identity carrying lens control signals.
    pub connection_id: String,
    /// Body-specific serial route to the lens controller.
    pub route: SerialRoute,
    /// Body-specific pulse-controller wiring for this lens.
    pub pulse: PulseInterface,
    /// Documented aperture positions and their optical output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iris: Option<IrisOptics>,
    /// Documented focus-axis response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<FocusAxis>,
    /// Body connections wired to motor home switches.
    pub home_connections: Vec<LensHomeConnection>,
    /// Body connection wired to the optional rotary encoder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoder_connection_id: Option<String>,
}

/// A body connection attached to one lens motor's home-switch input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct LensHomeConnection {
    /// Motor index within the installed lens part.
    pub motor: u8,
    /// Body connection carrying the home-switch signal.
    pub connection_id: String,
}

/// Aperture positions and their optical output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct IrisOptics {
    /// Named optical quantity produced by the aperture.
    pub output: OpticalQuantity,
    /// Aperture positions and their f-number values.
    pub positions: Vec<AperturePosition>,
    /// Minimum and maximum mechanical positions.
    pub travel_limits: [i32; 2],
}

/// An aperture mechanism position and f-number.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct AperturePosition {
    /// Mechanical position value.
    pub position: i32,
    /// Optical f-number at this position.
    pub f_number: f64,
}

/// Named optical quantities exposed by a lens assembly.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum OpticalQuantity {
    /// Lens focus position.
    LensFocus,
    /// Lens aperture value.
    LensAperture,
}

/// A focus-axis model.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FocusAxis {
    /// Named optical quantity produced by focus motion.
    pub output: OpticalQuantity,
    /// Focus position representing infinity.
    pub infinity_position: i32,
    /// Focus steps per millimeter.
    pub steps_per_mm: f64,
}

/// A body display assembly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct DisplayAssembly {
    /// Reusable panel or display-controller part identity.
    pub part_id: String,
    /// Body connection identity carrying display data.
    pub connection_id: String,
    /// Body-specific serial wiring for this panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<SerialRoute>,
}

/// A body-specific attachment for a microcontroller part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct MicrocontrollerAssembly {
    /// Reusable microcontroller part identity.
    pub part_id: String,
    /// Body connection identity carrying MCU signals.
    pub connection_id: String,
    /// SoC serial controller block identity.
    pub controller_id: String,
    /// Channel selected on the controller.
    pub channel: u8,
    /// Transfer word width used by this attachment.
    pub word_bits: u8,
    /// Body connection identity controlling chip select.
    pub select_connection_id: String,
}

/// A body-specific attachment for a power-control part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct PowerControlAssembly {
    /// Reusable power-control part identity.
    pub part_id: String,
    /// Body connection identity carrying power-control signals.
    pub connection_id: String,
    /// SoC serial controller block identity.
    pub controller_id: String,
    /// Channel selected on the controller.
    pub channel: u8,
    /// Body connection controlling chip select.
    pub select_connection_id: String,
}

/// A body-specific attachment for a removable-card slot part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct CardSlotAssembly {
    /// Reusable card-slot part identity.
    pub part_id: String,
    /// Body connection identity for the card data interface.
    pub connection_id: String,
    /// Body connection identity carrying card-detect state.
    pub detect_connection_id: String,
    /// Body connection identity carrying write-protect state.
    pub write_protect_connection_id: String,
    /// SoC removable-card controller block, when implemented.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "string | null")
    )]
    pub controller_id: Option<String>,
}

/// One removable storage slot of a body.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct StorageSlot {
    /// The slot's name in an open request.
    pub id: StorageSlotId,
    /// The slot's label on the body, when the body labels its slots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "string | null")
    )]
    pub label: Option<String>,
    /// Where the slot comes from: the camera's published specification, or
    /// for a synthetic body, why it has the slot.
    pub basis: String,
}

/// The kind and place of a removable storage slot.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum StorageSlotId {
    /// The first SD card slot.
    SdCard,
    /// The second SD card slot.
    #[serde(rename = "sd_card_2")]
    SdCard2,
    /// The CFexpress Type B slot.
    CfexpressCard,
}

impl StorageSlotId {
    /// The slot's name in an open request.
    pub fn name(self) -> &'static str {
        match self {
            Self::SdCard => "sd_card",
            Self::SdCard2 => "sd_card_2",
            Self::CfexpressCard => "cfexpress_card",
        }
    }
}

/// Display orientation relative to the camera body.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum DisplayOrientation {
    /// Fixed landscape panel.
    Landscape,
    /// Fixed portrait panel.
    Portrait,
    /// Panel that can tilt relative to the body.
    Tilting,
}

/// A physical body connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct BodyConnection {
    /// Connection identity referenced by body wiring and run inputs.
    pub id: String,
    /// Physical connection category.
    pub kind: ConnectionKind,
    /// Electrical or physical signals carried by the connection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signals: Vec<ConnectionSignal>,
    /// How the wiring was established, when it is not inherited from a part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Evidence>,
}

/// Physical connection categories.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum ConnectionKind {
    /// User button or control switch.
    Control,
    /// USB cable or host connection.
    Usb,
    /// HDMI cable or display connection.
    Hdmi,
    /// SD card slot.
    SdCard,
    /// Wired remote or microphone connector.
    Remote,
    /// Hot-shoe accessory connector.
    HotShoe,
    /// External power connector.
    ExternalPower,
    /// Battery-door interlock.
    BatteryDoor,
    /// Sensor data or control connection.
    Sensor,
    /// Lens or actuator connection.
    Lens,
    /// Display data or control connection.
    Display,
    /// Microcontroller connection.
    Microcontroller,
    /// Serial power-control endpoint.
    PowerControl,
}

/// One electrical signal exposed by a body connection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum ConnectionSignal {
    /// A GPIO pin with an active logic level.
    Gpio {
        port: u8,
        pin: u8,
        active_level: bool,
    },
    /// An ADC channel and threshold.
    Adc {
        channel: u8,
        #[serde(default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        threshold: Option<u16>,
    },
    /// A named SoC block signal.
    Block {
        block_id: String,
        signal: BlockSignal,
    },
    /// A routed serial control channel.
    Serial {
        block_id: String,
        channel: u8,
        address: u8,
    },
    /// Direct interrupt wire to a processor interrupt-controller input.
    Interrupt { controller_id: String, line: u32 },
    /// One countdown-timer channel driven as a quadrature input.
    CountdownTimer {
        block_id: String,
        channel: u8,
        rest_phase: u8,
    },
    /// Contact reported as bits of a register read through a serial controller.
    SerialStatus {
        block_id: String,
        register: u8,
        mask: u16,
    },
    /// A contact on a mounted X-mount lens's physical aperture ring.
    LensApertureRing,
}

/// Named control signals carried by SoC blocks.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum BlockSignal {
    /// Presence or cable-detect signal.
    Detect,
    /// Write-protect signal.
    WriteProtect,
    /// Data ready signal.
    DataReady,
    /// Clock output.
    Clock,
}

/// A physical wire between a body connection, part, or SoC block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct BodyWiring {
    /// Source component identity.
    pub source_id: String,
    /// Target component identity.
    pub target_id: String,
    /// Named signal carried by the wire.
    pub signal: WireSignal,
    /// Seven-bit address of the target on a control bus, for a wire from a bus controller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u8>,
}

/// Named physical wire types.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum WireSignal {
    /// GPIO line.
    Gpio,
    /// ADC input.
    Adc,
    /// Serial control data.
    SerialData,
    /// Serial control clock.
    SerialClock,
    /// Sensor image data.
    ImageData,
    /// Display output data.
    DisplayData,
    /// MCU command and response.
    Microcontroller,
    /// Memory card data and control.
    Storage,
    /// Pulse-counter or timer input.
    Pulse,
    /// Power or reset state.
    Power,
}

/// A physical control-bus device installed in a camera body.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct ControlBusChip {
    /// Stable endpoint identity within this body.
    pub id: String,
    /// SoC control-bus block identity carrying this device.
    pub controller_id: String,
    /// Control-bus channel index.
    pub channel: u8,
    /// Seven-bit device address.
    pub address: u8,
    /// Polarity selector for this device.
    pub polarity_selector: u8,
}

/// A reusable physical or protocol component referenced by a body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct Part {
    /// Stable schema URI for this part record.
    #[serde(rename = "$schema")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "\"https://fujimod.com/schemas/part.schema.json\"")
    )]
    pub schema_uri: String,
    /// Part record version.
    pub schema: u32,
    /// Stable reusable part identity.
    pub id: String,
    /// Typed physical or protocol model for this part.
    pub model: PartModel,
    /// Declared board attachment for this reusable part assembly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "PartAttachment | null")
    )]
    pub attachment: Option<crate::parts::PartAttachment>,
}

impl Part {
    /// Validate the record's schema identity.
    pub fn validate(&self, selected_id: &str) -> Result<(), String> {
        if self.schema != 1 || self.schema_uri != PART_SCHEMA_URI || self.id != selected_id {
            return Err("part schema or identity differs".into());
        }
        validate_id(&self.id)?;
        if let Some(attachment) = &self.attachment {
            attachment.validate()?;
        }
        if let PartModel::LensMechanism {
            motors,
            motor_counters,
            ..
        } = &self.model
        {
            let mut assignments = BTreeSet::new();
            if motor_counters.iter().any(|counter| {
                usize::from(counter.motor) >= motors.len()
                    || counter.divider == 0
                    || !assignments.insert((counter.motor, counter.channel))
            }) {
                return Err(format!(
                    "lens part {} has an invalid counter assignment",
                    self.id
                ));
            }
        }
        if let PartModel::Microcontroller {
            registers,
            packet_registers,
            clock_registers,
            status_register,
            initial_registers,
        } = &self.model
        {
            if registers.count == 0
                || registers.width_bytes != 1
                || packet_registers.count != 16
                || packet_registers.width_bytes != 1
                || clock_registers.count != 4
                || clock_registers.width_bytes != 1
            {
                return Err(format!(
                    "MCU part {} has an invalid register layout",
                    self.id
                ));
            }
            let in_range = |range: &RegisterRange, address: u32| {
                address >= range.first && address < range.first.saturating_add(range.count)
            };
            let window_in_range = |window: &RegisterRange| {
                window.first >= registers.first
                    && window.first.saturating_add(window.count)
                        <= registers.first.saturating_add(registers.count)
            };
            let intersects = |left: &RegisterRange, right: &RegisterRange| {
                left.first < right.first.saturating_add(right.count)
                    && right.first < left.first.saturating_add(left.count)
            };
            if !window_in_range(packet_registers)
                || !window_in_range(clock_registers)
                || intersects(packet_registers, clock_registers)
            {
                return Err(format!(
                    "MCU part {} has overlapping register windows",
                    self.id
                ));
            }
            let mut initial = BTreeSet::new();
            for address in initial_registers {
                if !in_range(registers, *address)
                    || in_range(packet_registers, *address)
                    || in_range(clock_registers, *address)
                    || *status_register == Some(*address)
                    || !initial.insert(address)
                {
                    return Err(format!(
                        "MCU part {} has an invalid auxiliary register address",
                        self.id
                    ));
                }
            }
            if status_register.is_some_and(|address| {
                !in_range(registers, address)
                    || in_range(packet_registers, address)
                    || in_range(clock_registers, address)
            }) {
                return Err(format!(
                    "MCU part {} has an invalid status register address",
                    self.id
                ));
            }
        }
        if let PartModel::Peripheral { interface } = &self.model {
            match interface {
                crate::assembly::PeripheralPart::PowerController {
                    registers,
                    transport,
                    port_detection,
                    wake_alarm,
                } => {
                    let mut taken = [false; 128];
                    for row in registers {
                        if row.count == 0 || u16::from(row.first) + u16::from(row.count) > 128 {
                            return Err(format!(
                                "power controller {} has an invalid register range",
                                self.id
                            ));
                        }
                        for register in row.first..row.first + row.count {
                            if std::mem::replace(&mut taken[usize::from(register)], true) {
                                return Err(format!(
                                    "power controller {} repeats register {register}",
                                    self.id
                                ));
                            }
                        }
                        row.evidence.validate()?;
                    }
                    if let Some(port) = port_detection
                        && (port.accept_mask == 0
                            || port.accept_value & !port.accept_mask != 0
                            || u16::from(port.request_register) >= 128
                            || u16::from(port.result_register) >= 128
                            || !taken[usize::from(port.request_register)]
                            || !taken[usize::from(port.result_register)])
                    {
                        return Err(format!(
                            "power controller {} has an invalid port detection",
                            self.id
                        ));
                    }
                    if let Some(alarm) = wake_alarm {
                        if [alarm.seconds_low, alarm.seconds_high, alarm.enable]
                            .iter()
                            .any(|register| *register >= 128)
                            || alarm.seconds_low == alarm.seconds_high
                            || [alarm.seconds_low, alarm.seconds_high].contains(&alarm.enable)
                        {
                            return Err(format!(
                                "power controller {} has an invalid wake alarm",
                                self.id
                            ));
                        }
                        alarm.evidence.validate()?;
                    }
                    if let Some(crate::assembly::PowerControllerTransport::ChecksumPowerSpi {
                        register_mask,
                        write_mask,
                        data_bytes,
                        request_sum,
                    }) = transport
                        && (*register_mask == 0
                            || write_mask & register_mask != 0
                            || *data_bytes != 2
                            || *request_sum != 0xff)
                    {
                        return Err(format!(
                            "power controller {} has an invalid checksum transport",
                            self.id
                        ));
                    }
                }
                crate::assembly::PeripheralPart::SerialNorFlash {
                    sampling: Some(sampling),
                    ..
                } => {
                    if sampling.sample_first > sampling.sample_last || sampling.sample_last > 15 {
                        return Err(format!(
                            "serial NOR part {} has an invalid sample window",
                            self.id
                        ));
                    }
                    sampling.evidence.validate()?;
                }
                crate::assembly::PeripheralPart::XMountLens { lens } => {
                    use crate::assembly::XMountLensSource;
                    let optics = &lens.optics;
                    let records = &lens.records;
                    let invented = lens.source == XMountLensSource::Invented;
                    if lens.name.trim().is_empty()
                        || lens.timing.startup_us == 0
                        || lens.timing.busy_us == 0
                        || lens.timing.operation_us == 0
                        || !optics.focal_mm.iter().all(|f| f.is_finite() && *f > 0.0)
                        || !optics.widest_f.iter().all(|f| f.is_finite() && *f >= 1.0)
                        || !optics.smallest_f.is_finite()
                        || optics.smallest_f < optics.widest_f[0].max(optics.widest_f[1])
                        || optics.closest_focus_cm == 0
                        || records.identification.is_empty()
                        || invented != lens.identity.is_some()
                        || records.catalogs.iter().enumerate().any(|(index, catalog)| {
                            catalog.selector > 15
                                || catalog.attributes > 31
                                || catalog.data.is_empty()
                                || records.catalogs[..index]
                                    .iter()
                                    .any(|other| other.selector == catalog.selector)
                        })
                        || lens.link.replies.iter().enumerate().any(|(index, reply)| {
                            reply.family == 0
                                || reply.family > 0x1ff
                                || lens.link.replies[..index]
                                    .iter()
                                    .any(|other| other.family == reply.family)
                        })
                    {
                        return Err(format!("X-mount lens part {} is invalid", self.id));
                    }
                }
                crate::assembly::PeripheralPart::ImageSensor {
                    read_gate,
                    standby_gate,
                    fast_readout,
                    generator_timing,
                    still_optical_black: _,
                    basis,
                } if read_gate
                    .iter()
                    .chain(standby_gate)
                    .any(|gate| gate.mask == 0)
                    || fast_readout
                        .is_some_and(|readout| readout.readout == 0 || readout.line_ns == 0)
                    || generator_timing
                        .is_some_and(|timing| timing.readout == 0 || timing.clock_hz == 0)
                    || (fast_readout.is_some() && generator_timing.is_some())
                    || basis.trim().is_empty() =>
                {
                    return Err(format!("image sensor part {} is invalid", self.id));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// A closed set of reusable physical part models.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum PartModel {
    /// A serially controlled optical lens mechanism.
    LensMechanism {
        /// Lens protocol and electrical timing.
        protocol: LensProtocol,
        /// Protocol direction polarity, when declared.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction_high: Option<bool>,
        /// Protocol behavior when a command requests a stop.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_response: Option<LensStopResponse>,
        /// Protocol-specific clock modes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clock_modes: Option<Vec<LensClockMode>>,
        /// Protocol period in guest ticks, when specified.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        period_ticks: Option<u64>,
        /// Pulse-counter channels assigned to each lens motor by the part protocol.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        motor_counters: Vec<LensMotorCounter>,
        /// Lens motors and their travel/response mechanics.
        motors: Vec<LensMotor>,
        /// Optional physical encoder input.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        encoder: Option<PartEncoder>,
        /// Optional zoom mechanism.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<ZoomMechanism>,
    },
    /// A multi-pin contact actuator.
    ContactActuator {
        /// Supported drive values and resulting contact state.
        positions: Vec<ContactPosition>,
        /// Time required for a contact transition to settle.
        settle_ticks: u64,
    },
    /// A serial output endpoint.
    SerialOutput {
        /// Serial output endpoint category.
        endpoint: SerialOutputKind,
    },
    /// A microcontroller packet endpoint.
    Microcontroller {
        /// Register address range used by the endpoint.
        registers: RegisterRange,
        /// Register window populated by the firmware command packet.
        packet_registers: RegisterRange,
        /// Register window containing the clock counter.
        clock_registers: RegisterRange,
        /// Status register exposed by the endpoint, when present.
        #[serde(default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        status_register: Option<u32>,
        /// Other explicitly initialized register addresses accepted by a run.
        initial_registers: Vec<u32>,
    },
    /// A byte-addressed register bank carried in sixteen-bit SPI words.
    SerialRegisterBank {
        /// Register addresses admitted by this protocol bank.
        registers: Vec<u8>,
        /// Whether read commands are supported by this bank.
        readable: bool,
    },
    /// A power-control endpoint with named startup inputs.
    PowerControl {
        /// SPI status registers exposed by the power controller.
        status_registers: Vec<StatusRegister>,
    },
    /// An SD card slot and its physical contacts.
    SdCardSlot,
    /// An image sensor protocol and pixel-array component.
    ImageSensor {
        /// Sensor raster geometry.
        raster: SensorRaster,
        /// Sensor register and control-bus interface.
        control: SensorControlInterface,
        /// Color-filter array pattern.
        color_filter: Vec<u8>,
        /// Black-level value.
        black_level: u32,
        /// Full-scale value.
        full_scale: u32,
        /// Per-channel reference-white values.
        reference_white: Vec<u32>,
        /// Radiometric, timing and projection facts; absent for a sensor without a declared exposure model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(
            all(target_arch = "wasm32", not(target_os = "emscripten")),
            tsify(type = "SensorRadiometry | null")
        )]
        radiometry: Option<SensorRadiometry>,
    },
    /// A display panel endpoint.
    DisplayPanel {
        /// Display raster width in pixels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        /// Display raster height in pixels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        /// Display orientation relative to the body.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        orientation: Option<DisplayOrientation>,
        /// Display endpoint serial protocol.
        serial: SerialOutputKind,
        /// Number of panel register bits used by the endpoint.
        used_mask: u32,
    },
    /// A reusable serial or register peripheral endpoint.
    Peripheral {
        /// Closed protocol model for the endpoint.
        interface: crate::assembly::PeripheralPart,
    },
    /// A motor-driven contact cam with a release latch. The attachment's
    /// initial position is its run time at reset.
    ContactCam {
        /// Drive value that runs the motor.
        run_drive: u32,
        /// Drive values that hold the cam still.
        hold_drives: Vec<u32>,
        /// Hold drives under which a release input edge releases the latch.
        release_drives: Vec<u32>,
        /// Contact states along motor run time, ascending from 0; the last
        /// is the release latch.
        positions: Vec<ContactCamPosition>,
        /// Run time past the latch tolerated before the drive stops.
        latch_overrun_ticks: u64,
        /// Release input edge to the return to run time 0.
        release_ticks: u64,
    },
}

/// A supported lens serial protocol.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum LensProtocol {
    /// Banked lens protocol.
    Banked,
    /// Three-byte lens protocol.
    ThreeByte,
    /// Mixed-width lens protocol.
    MixedWidth,
    /// Direct-current zoom lens protocol.
    DcZoom,
}

/// Lens command response after a stop request.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LensStopResponse {
    /// Report stopped only after the current movement settles.
    Settled,
}

/// A clocking mode declared by a lens protocol.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
pub enum LensClockMode {
    /// Use a fixed clock selected by the body attachment.
    Fixed,
    /// Clock phases advance through a divided frequency table.
    Divided {
        /// Frequency used to derive the periods.
        ticks_per_second: u64,
        /// Clock periods in picoseconds.
        period_picoseconds: Vec<u64>,
    },
    /// Clock is advanced for each microstep stage.
    MicrostepStages {
        /// Guest ticks per stage quantum.
        ticks_per_quantum: u64,
    },
    /// Clock is advanced for each encoder stage.
    EncoderStages {
        /// Guest ticks per stage quantum.
        ticks_per_quantum: u64,
    },
}

/// A pulse interface required by an optical mechanism.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct PulseInterface {
    /// Counter channels sampled by the mechanism.
    pub counter_channels: Vec<u8>,
    /// Timer channels sampled by the mechanism.
    pub timer_channels: Vec<u8>,
    /// Whether quadrature signals are active.
    pub quadrature: bool,
    /// Initial pulse phase.
    pub initial_phase: u32,
    /// Timer capture channel assigned to this lens, when documented.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_channel: Option<u8>,
}

/// One lens motor and its physical response limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct LensMotor {
    /// Motor's initial position.
    pub initial_position: i32,
    /// Minimum and maximum travel positions.
    pub travel_limits: [i32; 2],
    /// Guest ticks per motor step.
    pub ticks_per_step: u64,
    /// Settling time after motion stops.
    pub settle_ticks: u64,
    /// Optional home-switch pin and threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<HomeSwitch>,
}

/// A lens home-switch input.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct HomeSwitch {
    /// Position threshold used to detect home.
    pub threshold: i32,
    /// Side of the position threshold that asserts home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<HomeSwitchSide>,
}

/// Position comparison used by a lens home switch.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HomeSwitchSide {
    /// Home is asserted above the threshold.
    Above,
    /// Home is asserted below the threshold.
    Below,
}

/// A motor's pulse-counter channel and divider.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LensMotorCounter {
    /// Motor index within the part.
    pub motor: u8,
    /// Counter channel.
    pub channel: u8,
    /// Pulses per counter transition.
    pub divider: u8,
}

/// An optional encoder attached to a physical part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct PartEncoder {
    /// Guest ticks per encoder phase transition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_ticks: Option<u64>,
    /// Initial encoder phase.
    pub rest_phase: u8,
    /// Encoder edges per phase in the declared protocol, when specified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps_per_phase: Option<u32>,
}

/// A zoom mechanism's travel and pulse settings.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct ZoomMechanism {
    /// Zoom mechanism's initial position.
    pub initial_position: i32,
    /// Minimum zoom position.
    pub minimum_position: i32,
    /// Maximum zoom position.
    pub maximum_position: i32,
    /// Guest ticks per zoom pulse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pulse_ticks: Option<u64>,
    /// Counter-to-position scale declared for the zoom mechanism.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_scale: Option<u32>,
    /// Zoom home-switch threshold and polarity, when specified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<HomeSwitch>,
}

/// A pin drive position and its resulting contact states.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct ContactPosition {
    /// Drive value applied to the actuator.
    pub drive: u32,
    /// Resulting contact states.
    pub contacts: Vec<bool>,
}

/// A contact cam position along motor run time and its contact states.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct ContactCamPosition {
    /// Motor run time at which these contact states begin.
    pub run_ticks: u64,
    /// Resulting contact states.
    pub contacts: Vec<bool>,
}

/// A serial bus route to a physical endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SerialRoute {
    /// SoC serial controller block identity.
    pub controller_id: String,
    /// Controller channel identity.
    pub channel: u8,
    /// Endpoint identity on the serial bus.
    pub endpoint_id: String,
    /// Body connection driving chip select.
    pub select_connection_id: String,
    /// Serial clock frequency in hertz, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_hz: Option<u64>,
    /// Word width in bits.
    pub word_bits: u8,
}

/// Serial output endpoint categories.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum SerialOutputKind {
    /// Display panel register endpoint.
    Panel,
    /// Control-bus register endpoint.
    Registers,
    /// Command and data serial endpoint.
    CommandData,
    /// Fixed serial register endpoint.
    Fixed,
}

/// A range of registers exposed by a physical component.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct RegisterRange {
    /// First register address.
    pub first: u32,
    /// Number of consecutive registers.
    pub count: u32,
    /// Register width in bytes.
    pub width_bytes: u8,
}

/// An SPI status register initialized by a physical control part.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct StatusRegister {
    /// Register address.
    pub address: u8,
    /// Initial status byte.
    pub value: u8,
}

/// A firmware content identity.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct ContentIdentity {
    /// Content size in bytes.
    pub size: u64,
    /// Lowercase SHA-256 digest.
    pub sha256: String,
}

impl ContentIdentity {
    /// Validate content size and lowercase SHA-256 syntax.
    pub fn validate(&self) -> Result<(), String> {
        if self.size == 0 || validate_sha256(&self.sha256).is_err() {
            return Err("content identity requires a positive size and lowercase SHA-256".into());
        }
        Ok(())
    }
}

/// A named firmware version and the content identities needed to run it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct Firmware {
    /// Stable schema URI for this firmware record.
    #[serde(rename = "$schema")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "\"https://fujimod.com/schemas/firmware.schema.json\"")
    )]
    pub schema_uri: String,
    /// Firmware record version.
    pub schema: u32,
    /// Stable firmware identity.
    pub id: String,
    /// Body identity that carries this firmware.
    pub body_id: String,
    /// Human-readable firmware version string.
    pub version: String,
    /// How the firmware starts: the entry a camera opens it through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "RunStart | null")
    )]
    pub start: Option<fujimod_catalog_run_inputs::RunStart>,
    /// The DRAM address space the firmware's own memory plan reaches, for a
    /// body whose installed capacity is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "RunDramAddressSpace | null")
    )]
    pub dram_address_space: Option<fujimod_catalog_run_inputs::RunDramAddressSpace>,
    /// Firmware update content, when distributed for this version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<ContentIdentity>,
    /// Boot ROM content and its physical load address, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_rom: Option<BootRomIdentity>,
    /// Firmware installation and loader facts consumed by the emulator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<FirmwareInstallation>,
    /// Generated observation facts consumed by supported runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_facts: Option<FirmwareGeneratedFacts>,
    /// Release mechanism this build uses, when the layouts do not vary it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_release: Option<crate::profiles::ResetRelease>,
    /// Located boot, device and persistent-storage layout facts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "FirmwareLayouts | null")
    )]
    pub layouts: Option<crate::firmware::FirmwareLayouts>,
}

impl Firmware {
    /// Validate the record's schema identity and content digests.
    pub fn validate(&self, selected_id: &str) -> Result<(), String> {
        if self.schema != 1 || self.schema_uri != FIRMWARE_SCHEMA_URI || self.id != selected_id {
            return Err("firmware schema or identity differs".into());
        }
        validate_id(&self.id)?;
        validate_id(&self.body_id)?;
        if let Some(content) = &self.update {
            content.validate()?;
        }
        if let Some(address_space) = &self.dram_address_space {
            address_space.validate()?;
        }
        if let Some(boot_rom) = &self.boot_rom {
            boot_rom.content.validate()?;
        }
        if let Some(installation) = &self.installation {
            let mut section_names = BTreeSet::new();
            for section in &installation.image_sections {
                validate_id(&section.name)?;
                if section.size == 0
                    || section.address.checked_add(section.size).is_none()
                    || validate_sha256(&section.sha256).is_err()
                    || !section_names.insert(section.name.as_str())
                {
                    return Err(format!(
                        "firmware {} has an invalid or repeated mapped section",
                        self.id
                    ));
                }
            }
            if let Some(loader) = &installation.loader_validation
                && (loader.sections.is_empty()
                    || loader
                        .sections
                        .iter()
                        .any(|name| !section_names.contains(name.as_str())))
            {
                return Err(format!(
                    "firmware {} loader validation refers to missing sections",
                    self.id
                ));
            }
            for (address, label) in &installation.entry_labels {
                let address = u64::from_str_radix(address.trim_start_matches("0x"), 16)
                    .map_err(|_| format!("firmware {} has an invalid entry address", self.id))?;
                if address == 0 || label.trim().is_empty() {
                    return Err(format!(
                        "firmware {} has an empty entry label or address",
                        self.id
                    ));
                }
            }
        }
        if let Some(facts) = &self.generated_facts
            && let Some(remote) = &facts.remote
            && (remote
                .get("firmware_id")
                .and_then(serde_json::Value::as_str)
                != Some(&self.id)
                || remote.get("body_id").and_then(serde_json::Value::as_str) != Some(&self.body_id)
                || remote
                    .get("firmware_sha256")
                    .and_then(serde_json::Value::as_str)
                    != self.update.as_ref().map(|content| content.sha256.as_str()))
        {
            return Err("remote facts differ from firmware identity".into());
        }
        if let Some(layouts) = &self.layouts {
            for (profile_name, profile) in &layouts.profiles {
                if let Some(cpus) = &profile.cpu {
                    for cpu in cpus {
                        cpu.validate().map_err(|error| {
                            format!("firmware {} profile {profile_name}: {error}", self.id)
                        })?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// A verified boot ROM image and its load address.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct BootRomIdentity {
    /// Boot ROM content identity.
    pub content: ContentIdentity,
    /// Address where the ROM image is loaded.
    pub address: u64,
}

/// The flash layout used to install a firmware update.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FirmwareInstallation {
    /// Offset from the update input to the flash image.
    pub flash_offset: u64,
    /// Named executable entry addresses consumed by firmware tooling.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub entry_labels: BTreeMap<String, String>,
    /// Loader validation entry and the mapped sections required by the loader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader_validation: Option<FirmwareLoaderValidation>,
    /// Named sections in the installed firmware image.
    pub image_sections: Vec<FirmwareImageSection>,
}

/// A firmware loader entry and the named sections it validates.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FirmwareLoaderValidation {
    /// Firmware entry address validated by the loader.
    pub entry: u64,
    /// Mapped section names required by the validation.
    pub sections: Vec<String>,
}

/// A mapped firmware image section identified by address and content digest.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FirmwareImageSection {
    /// Stable section name.
    pub name: String,
    /// Address where the section is mapped.
    pub address: u64,
    /// Mapped section size in bytes.
    pub size: u64,
    /// SHA-256 of the mapped section.
    pub sha256: String,
    /// Native flash offset, when identified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_flash_offset: Option<u64>,
}

/// Generated firmware facts that inform state observation and initial setup.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FirmwareGeneratedFacts {
    /// Layouts and declarations used by remote camera control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<fujimod_catalog_remote::FirmwareFacts>")
    )]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "unknown")
    )]
    pub remote: Option<serde_json::Value>,
    /// Firmware configuration-block location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<fujimod_catalog_controls::facts::ConfigurationLocation>")
    )]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "unknown")
    )]
    pub cfgdata_location: Option<serde_json::Value>,
    /// Additional playback UI mode values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<fujimod_catalog_controls::facts::AdditionalUiModes>")
    )]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "unknown")
    )]
    pub additional_ui_modes: Option<serde_json::Value>,
    /// Firmware menu-cursor structure base address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_cursor: Option<u64>,
    /// Logical keys used by menu controls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<fujimod_catalog_controls::facts::MenuKeys>")
    )]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "unknown")
    )]
    pub menu_keys: Option<serde_json::Value>,
    /// Uncached alias used to access RAM addresses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncached_alias: Option<u64>,
    /// Hash-identified firmware address ranges used for identity checks.
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Vec<fujimod_catalog_controls::facts::AddressIdentity>")
    )]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "unknown[]")
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identity_checks: Vec<serde_json::Value>,
    /// Addresses and values used to observe firmware readiness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<fujimod_catalog_remote::FirmwareObservation>")
    )]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "unknown")
    )]
    pub observation: Option<serde_json::Value>,
}

/// All resolved reference records for one body and firmware selection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct ResolvedSelection {
    /// Resolved SoC record selected by the body.
    pub soc: Soc,
    /// Resolved body record.
    pub body: Body,
    /// Resolved firmware record.
    pub firmware: Firmware,
    /// Resolved reusable parts referenced by the body.
    pub parts: Vec<Part>,
    /// The body's hand-authored physical controls, when documented.
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<fujimod_catalog_controls::PhysicalControls>")
    )]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "PhysicalControls | null")
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_controls: Option<serde_json::Value>,
    /// The firmware's generated located inputs, when generated.
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<fujimod_catalog_controls::FirmwareControlIds>")
    )]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "unknown")
    )]
    pub control_ids: Option<serde_json::Value>,
    /// Stock first-start menus, when located for this firmware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_start: Option<crate::first_start::FirstStartMenu>,
    /// Exact stock scene names and their firmware-specific IDs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_scene_names: Option<crate::ui_scene_names::UiSceneNames>,
    /// Where the firmware keeps the state that says the camera is at REC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rec_readiness: Option<crate::rec_readiness::RecReadiness>,
    /// How an X-Processor 4 or X-Processor Pro application starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application_startup: Option<crate::application_startup::ApplicationStartup>,
    /// Exact stock setting names and their firmware-specific IDs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_setting_names: Option<crate::ui_setting_names::UiSettingNames>,
    /// Located stock event category codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_event_codes: Option<crate::ui_event_codes::UiEventCodes>,
    /// Stock diagnostic bulk reads, when located for this firmware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bulk: Option<fujimod_catalog_bulk::FirmwareBulk>,
    /// Stock runtime allocation, cache and callback mechanisms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<fujimod_catalog_execution::FirmwareExecution>,
    /// Stock restart over debug USB, when located for this firmware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<fujimod_catalog_restart::FirmwareRestart>,
    /// Optional card files over the debug link, when located for this firmware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_files: Option<fujimod_catalog_card::FirmwareCard>,
    /// Settings-bank layout, when located for this firmware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<fujimod_catalog_settings::FirmwareSettings>,
    /// Stock flash-read contract, when located for this firmware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash: Option<crate::capture::FirmwareFlash>,
    /// Safely readable state regions, when established for this selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<crate::capture::FirmwareState>,
}

/// A checked, ID-indexed catalog of processor, part, body and firmware facts.
#[derive(Clone, Debug, Default)]
pub struct ReferenceCatalog {
    firmware_versions: Vec<crate::firmware_versions::FirmwareVersion>,
    socs: BTreeMap<String, Soc>,
    ips: BTreeMap<String, crate::ip::Ip>,
    parts: BTreeMap<String, Part>,
    bodies: BTreeMap<String, Body>,
    firmwares: BTreeMap<String, Firmware>,
    /// Hand-authored physical controls, keyed by body identity.
    physical_controls: BTreeMap<String, serde_json::Value>,
    /// Generated located inputs, keyed by firmware identity, with their
    /// hand-authored links applied.
    control_ids: BTreeMap<String, serde_json::Value>,
    /// Hand-authored links to located inputs, keyed by firmware identity,
    /// until they are applied.
    control_links: BTreeMap<String, serde_json::Value>,
    first_start: BTreeMap<String, crate::first_start::FirstStartMenu>,
    ui_scene_names: BTreeMap<String, crate::ui_scene_names::UiSceneNames>,
    rec_readiness: BTreeMap<String, crate::rec_readiness::RecReadiness>,
    application_startup: BTreeMap<String, crate::application_startup::ApplicationStartup>,
    ui_setting_names: BTreeMap<String, crate::ui_setting_names::UiSettingNames>,
    ui_event_codes: BTreeMap<String, crate::ui_event_codes::UiEventCodes>,
    osd_items: BTreeMap<String, crate::osd_items::OsdItems>,
    stock_artwork_colors: BTreeMap<String, serde_json::Value>,
    bulk: BTreeMap<String, fujimod_catalog_bulk::FirmwareBulk>,
    execution: BTreeMap<String, fujimod_catalog_execution::FirmwareExecution>,
    nand_boot: BTreeMap<String, crate::nand_boot::FirmwareNandBoot>,
    rom_start: BTreeMap<String, crate::rom_start::FirmwareRomStart>,
    boot_patch: BTreeMap<String, crate::boot_patch::FirmwareBootPatch>,
    boot_roms: BTreeMap<String, crate::boot_rom::BootRom>,
    nand_boot_roms: BTreeMap<String, crate::nand_boot_rom::NandBootRom>,
    restart: BTreeMap<String, fujimod_catalog_restart::FirmwareRestart>,
    memory_reservations:
        BTreeMap<String, fujimod_catalog_memory_reservations::FirmwareMemoryReservations>,
    card_files: BTreeMap<String, fujimod_catalog_card::FirmwareCard>,
    sd_boot_v2: BTreeMap<String, fujimod_catalog_sd_boot_v2::FirmwareSdBootV2>,
    settings: BTreeMap<String, fujimod_catalog_settings::FirmwareSettings>,
    flash: BTreeMap<String, crate::capture::FirmwareFlash>,
    state: BTreeMap<String, crate::capture::FirmwareState>,
    workflows: BTreeMap<String, fujimod_catalog_workflows::WorkflowDefinition>,
}

impl ReferenceCatalog {
    /// Load and validate reference records from a catalog root directory.
    pub fn load(root: impl AsRef<Path>) -> Result<Self, String> {
        let root = root.as_ref();
        let mut catalog = Self::default();
        let versions = root.join("firmware-versions.generated.json");
        if versions.exists() {
            catalog.firmware_versions = crate::firmware_versions::FirmwareVersions::decode(
                &fs::read(&versions).map_err(|e| e.to_string())?,
            )?
            .releases;
        }
        for (path, bytes) in read_json_files(&root.join("ip"))? {
            let value: crate::ip::Ip = decode(&bytes, &path)?;
            value.validate(&value.id)?;
            insert_unique(&mut catalog.ips, value.id.clone(), value, &path)?;
        }
        for (path, value) in read_socs(root)? {
            value.validate(&value.id)?;
            insert_unique(&mut catalog.socs, value.id.clone(), value, &path)?;
        }
        for (path, bytes) in read_json_files(&root.join("parts"))? {
            let value: Part = decode(&bytes, &path)?;
            value.validate(&value.id)?;
            insert_unique(&mut catalog.parts, value.id.clone(), value, &path)?;
        }
        for (path, bytes) in read_json_files(&root.join("bodies"))? {
            catalog.insert_document(ReferenceKind::of_body_file(&path)?, &bytes, &path)?;
        }
        for (path, bytes) in read_json_files(&root.join("boot-roms"))? {
            catalog.insert_document(ReferenceKind::of_boot_rom_file(&path)?, &bytes, &path)?;
        }
        for (path, bytes) in read_json_files(&root.join("firmware"))? {
            // Hand-authored locator inputs are not catalog documents.
            if path.file_name().and_then(|name| name.to_str()) == Some("osd-anchors.json") {
                continue;
            }
            catalog.insert_document(ReferenceKind::of_firmware_file(&path)?, &bytes, &path)?;
        }
        catalog.apply_control_links()?;
        catalog.validate_references()?;
        Ok(catalog)
    }

    /// Load the normalized reference catalog compiled into this library.
    pub fn bundled() -> Result<Self, String> {
        let mut catalog = Self {
            firmware_versions: crate::firmware_versions::FirmwareVersions::bundled()?.releases,
            ..Self::default()
        };
        #[cfg(target_arch = "wasm32")]
        let mut packed = {
            let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/bundled_catalog.zst"));
            zrip::FrameDecoder::new(bytes.as_slice())
        };
        #[cfg(target_arch = "wasm32")]
        let mut document = Vec::new();
        let mut soc_documents: Vec<(PathBuf, Soc)> = Vec::new();
        let mut block_rows: BTreeMap<String, Vec<SocBlock>> = BTreeMap::new();
        for &(kind, path, source) in BUNDLED_CATALOG {
            #[cfg(target_arch = "wasm32")]
            let bytes = {
                use std::io::Read;
                document.resize(source, 0);
                packed.read_exact(&mut document).map_err(|error| {
                    format!("cannot decompress bundled catalog record {path}: {error}")
                })?;
                document.as_slice()
            };
            #[cfg(not(target_arch = "wasm32"))]
            let bytes = source.as_bytes();
            match kind {
                ReferenceKind::Ip => {
                    let value: crate::ip::Ip = decode(bytes, Path::new(path))?;
                    value.validate(&value.id)?;
                    insert_unique(&mut catalog.ips, value.id.clone(), value, Path::new(path))?;
                }
                ReferenceKind::Soc => {
                    let value: Soc = decode(bytes, Path::new(path))?;
                    if !value.blocks.is_empty() {
                        return Err(format!(
                            "{}: processor document declares blocks inline",
                            path
                        ));
                    }
                    soc_documents.push((PathBuf::from(path), value));
                }
                ReferenceKind::SocBlock => {
                    let block_path = Path::new(path);
                    let (soc_id, file_id) = block_path_ids(block_path)?;
                    let record: SocBlockRecord = decode(bytes, block_path)?;
                    record.validate(&file_id)?;
                    block_rows.entry(soc_id).or_default().push(record.block);
                }
                ReferenceKind::Part => {
                    let value: Part = decode(bytes, Path::new(path))?;
                    value.validate(&value.id)?;
                    insert_unique(&mut catalog.parts, value.id.clone(), value, Path::new(path))?;
                }
                kind => catalog.insert_document(kind, bytes, Path::new(path))?,
            }
        }
        for (path, mut value) in soc_documents {
            let rows = block_rows.remove(&value.id).unwrap_or_default();
            value.blocks = ordered_blocks(&value.id, rows)?;
            value.validate(&value.id)?;
            insert_unique(&mut catalog.socs, value.id.clone(), value, &path)?;
        }
        if let Some((soc_id, _)) = block_rows.into_iter().next() {
            return Err(format!(
                "soc/{soc_id}/blocks: block file outside its processor"
            ));
        }
        catalog.apply_control_links()?;
        catalog.validate_references()?;
        Ok(catalog)
    }

    /// Resolve a body and an explicitly selected firmware by identity.
    pub fn resolve(&self, body_id: &str, firmware_id: &str) -> Result<ResolvedSelection, String> {
        let body = self
            .bodies
            .get(body_id)
            .ok_or_else(|| format!("unknown body identity {body_id}"))?
            .clone();
        let firmware = self
            .firmwares
            .get(firmware_id)
            .ok_or_else(|| format!("unknown firmware identity {firmware_id}"))?
            .clone();
        if firmware.body_id != body.id {
            return Err(format!(
                "firmware {} belongs to body {}, not {}",
                firmware.id, firmware.body_id, body.id
            ));
        }
        let soc = self
            .socs
            .get(&body.soc_id)
            .ok_or_else(|| format!("body {} refers to missing SoC {}", body.id, body.soc_id))?
            .clone();
        let parts = body
            .parts
            .iter()
            .map(|id| {
                self.parts
                    .get(id)
                    .cloned()
                    .ok_or_else(|| format!("body {} refers to missing part {id}", body.id))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ResolvedSelection {
            physical_controls: self.physical_controls.get(&body.id).cloned(),
            control_ids: self.control_ids.get(&firmware.id).cloned(),
            first_start: self.first_start.get(&firmware.id).cloned(),
            ui_scene_names: self.ui_scene_names.get(&firmware.id).cloned(),
            rec_readiness: self.rec_readiness.get(&firmware.id).cloned(),
            application_startup: self.application_startup.get(&firmware.id).cloned(),
            ui_setting_names: self.ui_setting_names.get(&firmware.id).cloned(),
            ui_event_codes: self.ui_event_codes.get(&firmware.id).cloned(),
            bulk: self.bulk.get(&firmware.id).cloned(),
            execution: self.execution.get(&firmware.id).cloned(),
            restart: self.restart.get(&firmware.id).cloned(),
            card_files: self.card_files.get(&firmware.id).cloned(),
            settings: self.settings.get(&firmware.id).cloned(),
            flash: self.flash.get(&firmware.id).cloned(),
            state: self.state.get(&firmware.id).cloned(),
            soc,
            body,
            firmware,
            parts,
        })
    }

    /// Resolve firmware and derive its body and SoC identities.
    pub fn resolve_firmware(&self, firmware_id: &str) -> Result<ResolvedSelection, String> {
        let firmware = self
            .firmwares
            .get(firmware_id)
            .ok_or_else(|| format!("unknown firmware identity {firmware_id}"))?;
        self.resolve(&firmware.body_id, firmware_id)
    }

    /// Return a resolved SoC by its stable identity.
    pub fn soc(&self, id: &str) -> Option<&Soc> {
        self.socs.get(id)
    }

    /// Return a reusable block design by its stable identity.
    pub fn ip(&self, id: &str) -> Option<&crate::ip::Ip> {
        self.ips.get(id)
    }

    /// Return a resolved body by its stable identity.
    pub fn body(&self, id: &str) -> Option<&Body> {
        self.bodies.get(id)
    }

    /// Return a resolved firmware by its stable identity.
    pub fn firmware(&self, id: &str) -> Option<&Firmware> {
        self.firmwares.get(id)
    }

    /// Every firmware identity, in identity order.
    pub fn firmware_ids(&self) -> impl Iterator<Item = &str> {
        self.firmwares.keys().map(String::as_str)
    }

    /// Public/internal release identities, including cameras without execution profiles.
    pub fn firmware_versions(&self) -> &[crate::firmware_versions::FirmwareVersion] {
        &self.firmware_versions
    }

    /// Located bulk profiles, independent of a body or execution profile.
    pub fn bulk_profiles(&self) -> impl Iterator<Item = &fujimod_catalog_bulk::FirmwareBulk> {
        self.bulk.values()
    }

    /// Named stock event category codes, when located for this firmware.
    pub fn ui_event_codes(
        &self,
        firmware_id: &str,
    ) -> Option<&crate::ui_event_codes::UiEventCodes> {
        self.ui_event_codes.get(firmware_id)
    }

    /// Exact stock scene names for a firmware, when its routine was located.
    pub fn ui_scene_names(
        &self,
        firmware_id: &str,
    ) -> Option<&crate::ui_scene_names::UiSceneNames> {
        self.ui_scene_names.get(firmware_id)
    }

    /// Exact stock setting names for a firmware, when its routine was located.
    pub fn ui_setting_names(
        &self,
        firmware_id: &str,
    ) -> Option<&crate::ui_setting_names::UiSettingNames> {
        self.ui_setting_names.get(firmware_id)
    }

    /// Located OSD scene, sprite, and selector records for a firmware.
    pub fn osd_items(&self, firmware_id: &str) -> Option<&crate::osd_items::OsdItems> {
        self.osd_items.get(firmware_id)
    }

    /// Return the generated stock artwork palette and place colors for a firmware release.
    pub fn stock_artwork_colors(&self, firmware_id: &str) -> Option<&serde_json::Value> {
        self.stock_artwork_colors.get(firmware_id)
    }

    /// Return the bulk profile for a firmware release.
    pub fn bulk(&self, firmware_id: &str) -> Option<&fujimod_catalog_bulk::FirmwareBulk> {
        self.bulk.get(firmware_id)
    }

    /// Runtime execution profiles, independent of a feature using them.
    pub fn execution_profiles(
        &self,
    ) -> impl Iterator<Item = &fujimod_catalog_execution::FirmwareExecution> {
        self.execution.values()
    }

    /// Return the runtime-execution profile for a firmware release.
    pub fn execution(
        &self,
        firmware_id: &str,
    ) -> Option<&fujimod_catalog_execution::FirmwareExecution> {
        self.execution.get(firmware_id)
    }

    /// Located NAND bootloader facts, independent of a body or execution profile.
    pub fn nand_boot_profiles(&self) -> impl Iterator<Item = &crate::nand_boot::FirmwareNandBoot> {
        self.nand_boot.values()
    }

    /// Return the NAND bootloader facts for a firmware release.
    pub fn nand_boot(&self, firmware_id: &str) -> Option<&crate::nand_boot::FirmwareNandBoot> {
        self.nand_boot.get(firmware_id)
    }

    /// ROM start facts for a firmware release.
    pub fn rom_start(&self, firmware_id: &str) -> Option<&crate::rom_start::FirmwareRomStart> {
        self.rom_start.get(firmware_id)
    }

    /// Located boot-patch facts, independent of a body or execution profile.
    pub fn boot_patch_profiles(
        &self,
    ) -> impl Iterator<Item = &crate::boot_patch::FirmwareBootPatch> {
        self.boot_patch.values()
    }

    /// Return the boot-patch facts for a firmware release.
    pub fn boot_patch(&self, firmware_id: &str) -> Option<&crate::boot_patch::FirmwareBootPatch> {
        self.boot_patch.get(firmware_id)
    }

    /// Located boot-ROM card facts, keyed by the ROM's SHA-256.
    pub fn boot_rom(&self, sha256: &str) -> Option<&crate::boot_rom::BootRom> {
        self.boot_roms.get(sha256)
    }

    /// Located NAND boot facts of one boot ROM image, keyed by its SHA-256.
    pub fn nand_boot_rom(&self, sha256: &str) -> Option<&crate::nand_boot_rom::NandBootRom> {
        self.nand_boot_roms.get(sha256)
    }

    /// Located restart profiles, independent of a body or execution profile.
    pub fn restart_profiles(
        &self,
    ) -> impl Iterator<Item = &fujimod_catalog_restart::FirmwareRestart> {
        self.restart.values()
    }

    /// Return the restart profile for a firmware release.
    pub fn restart(&self, firmware_id: &str) -> Option<&fujimod_catalog_restart::FirmwareRestart> {
        self.restart.get(firmware_id)
    }

    /// Optional card-file capabilities, independent of an execution profile.
    pub fn card_profiles(&self) -> impl Iterator<Item = &fujimod_catalog_card::FirmwareCard> {
        self.card_files.values()
    }

    pub fn card_files(&self, firmware_id: &str) -> Option<&fujimod_catalog_card::FirmwareCard> {
        self.card_files.get(firmware_id)
    }

    /// Return the XP5 SD boot v2 facts for a firmware release.
    pub fn sd_boot_v2(
        &self,
        firmware_id: &str,
    ) -> Option<&fujimod_catalog_sd_boot_v2::FirmwareSdBootV2> {
        self.sd_boot_v2.get(firmware_id)
    }

    /// Optional located service setup and debug-persistence contract.
    pub fn workflow(
        &self,
        firmware_id: &str,
    ) -> Option<&fujimod_catalog_workflows::WorkflowDefinition> {
        self.workflows.get(firmware_id)
    }

    fn insert_document(
        &mut self,
        kind: ReferenceKind,
        bytes: &[u8],
        path: &Path,
    ) -> Result<(), String> {
        match kind {
            ReferenceKind::SocBlock => Err(format!(
                "{} is a block record beside its processor",
                path.display()
            )),
            ReferenceKind::Ip => {
                let value: crate::ip::Ip = decode(bytes, path)?;
                value.validate(&value.id)?;
                insert_unique(&mut self.ips, value.id.clone(), value, path)
            }
            ReferenceKind::UiEventCodes => {
                let value: crate::ui_event_codes::UiEventCodes = decode(bytes, path)?;
                value.validate()?;
                insert_unique(
                    &mut self.ui_event_codes,
                    value.firmware_id.clone(),
                    value,
                    path,
                )
            }
            ReferenceKind::ApplicationStartup => {
                let value: crate::application_startup::ApplicationStartup = decode(bytes, path)?;
                value.validate()?;
                insert_unique(
                    &mut self.application_startup,
                    value.firmware_id.clone(),
                    value,
                    path,
                )
            }
            ReferenceKind::RecReadiness => {
                let value: crate::rec_readiness::RecReadiness = decode(bytes, path)?;
                value.validate()?;
                insert_unique(
                    &mut self.rec_readiness,
                    value.firmware_id.clone(),
                    value,
                    path,
                )
            }
            ReferenceKind::UiSceneNames => {
                let value: crate::ui_scene_names::UiSceneNames = decode(bytes, path)?;
                value.validate()?;
                insert_unique(
                    &mut self.ui_scene_names,
                    value.firmware_id.clone(),
                    value,
                    path,
                )
            }
            ReferenceKind::UiSettingNames => {
                let value: crate::ui_setting_names::UiSettingNames = decode(bytes, path)?;
                value.validate()?;
                insert_unique(
                    &mut self.ui_setting_names,
                    value.firmware_id.clone(),
                    value,
                    path,
                )
            }
            ReferenceKind::OsdItems => {
                let value: crate::osd_items::OsdItems = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.osd_items, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::StockArtworkColors => {
                let value: serde_json::Value = decode(bytes, path)?;
                let firmware_id = document_string(&value, "firmware_id", path)?;
                insert_unique(&mut self.stock_artwork_colors, firmware_id, value, path)
            }
            ReferenceKind::FirstStart => {
                let value: crate::first_start::FirstStartMenu = decode(bytes, path)?;
                value.validate()?;
                insert_unique(
                    &mut self.first_start,
                    value.firmware_id.clone(),
                    value,
                    path,
                )
            }
            ReferenceKind::Flash => {
                let value: crate::capture::FirmwareFlash = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.flash, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::State => {
                let value: crate::capture::FirmwareState = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.state, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::Settings => {
                let value: fujimod_catalog_settings::FirmwareSettings = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.settings, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::Bulk => {
                let value: fujimod_catalog_bulk::FirmwareBulk = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.bulk, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::Execution => {
                let value: fujimod_catalog_execution::FirmwareExecution = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.execution, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::NandBoot => {
                let value: crate::nand_boot::FirmwareNandBoot = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.nand_boot, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::RomStart => {
                let value: crate::rom_start::FirmwareRomStart = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.rom_start, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::BootPatch => {
                let value: crate::boot_patch::FirmwareBootPatch = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.boot_patch, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::BootRom => {
                let value: crate::boot_rom::BootRom = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.boot_roms, value.sha256.clone(), value, path)
            }
            ReferenceKind::NandBootRom => {
                let value: crate::nand_boot_rom::NandBootRom = decode(bytes, path)?;
                value.validate()?;
                insert_unique(
                    &mut self.nand_boot_roms,
                    value.rom_sha256.clone(),
                    value,
                    path,
                )
            }
            ReferenceKind::Restart => {
                let value: fujimod_catalog_restart::FirmwareRestart = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.restart, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::MemoryReservations => {
                let value: fujimod_catalog_memory_reservations::FirmwareMemoryReservations =
                    decode(bytes, path)?;
                value.validate()?;
                insert_unique(
                    &mut self.memory_reservations,
                    value.firmware_id.clone(),
                    value,
                    path,
                )
            }
            ReferenceKind::SdBootV2 => {
                let value: fujimod_catalog_sd_boot_v2::FirmwareSdBootV2 = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.sd_boot_v2, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::CardFiles => {
                let value: fujimod_catalog_card::FirmwareCard = decode(bytes, path)?;
                value.validate()?;
                insert_unique(&mut self.card_files, value.firmware_id.clone(), value, path)
            }
            ReferenceKind::Workflow => {
                let text = std::str::from_utf8(bytes)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                let value = fujimod_catalog_workflows::WorkflowDefinition::from_document_json(text)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                let firmware_id = value.identity().id().to_owned();
                insert_unique(&mut self.workflows, firmware_id, value, path)
            }
            ReferenceKind::Body => {
                let value: Body = decode(bytes, path)?;
                value.validate(&value.id)?;
                insert_unique(&mut self.bodies, value.id.clone(), value, path)
            }
            ReferenceKind::Firmware => {
                let value: Firmware = decode(bytes, path)?;
                value.validate(&value.id)?;
                insert_unique(&mut self.firmwares, value.id.clone(), value, path)
            }
            ReferenceKind::PhysicalControls => {
                let value: serde_json::Value = decode(bytes, path)?;
                let body_id = document_string(&value, "body_id", path)?;
                insert_unique(&mut self.physical_controls, body_id, value, path)
            }
            ReferenceKind::ControlIds => {
                let value: serde_json::Value = decode(bytes, path)?;
                let firmware_id = document_string(&value, "firmware_id", path)?;
                insert_unique(&mut self.control_ids, firmware_id, value, path)
            }
            ReferenceKind::ControlLinks => {
                let value: serde_json::Value = decode(bytes, path)?;
                let firmware_id = document_string(&value, "firmware_id", path)?;
                insert_unique(&mut self.control_links, firmware_id, value, path)
            }
            ReferenceKind::Soc | ReferenceKind::Part => Err(format!(
                "{} is not a body or firmware document",
                path.display()
            )),
        }
    }

    /// Join each hand-authored input link to its generated located input. A
    /// link fills an electrical interpretation the generator left unset and
    /// corrects a claim; it never repeats a generated fact.
    fn apply_control_links(&mut self) -> Result<(), String> {
        for (firmware_id, links) in std::mem::take(&mut self.control_links) {
            apply_control_links(&mut self.control_ids, &firmware_id, &links)?;
        }
        Ok(())
    }

    fn validate_controls(&self) -> Result<(), String> {
        for (firmware_id, events) in &self.ui_event_codes {
            let update = self
                .firmwares
                .get(firmware_id)
                .and_then(|firmware| {
                    firmware
                        .update
                        .as_ref()
                        .map(|update| update.sha256.as_str())
                })
                .or_else(|| {
                    self.firmware_versions
                        .iter()
                        .find(|release| &release.firmware_id == firmware_id)
                        .map(|release| release.update_sha256.as_str())
                });
            if update != Some(events.firmware_sha256.as_str()) {
                return Err(format!(
                    "event codes differ from update identity {firmware_id}"
                ));
            }
        }
        for (firmware_id, scenes) in &self.ui_scene_names {
            let update = self
                .firmwares
                .get(firmware_id)
                .and_then(|firmware| {
                    firmware
                        .update
                        .as_ref()
                        .map(|update| update.sha256.as_str())
                })
                .or_else(|| {
                    self.firmware_versions
                        .iter()
                        .find(|release| &release.firmware_id == firmware_id)
                        .map(|release| release.update_sha256.as_str())
                });
            if update != Some(scenes.firmware_sha256.as_str()) {
                return Err(format!(
                    "scene names differ from update identity {firmware_id}"
                ));
            }
        }
        for (firmware_id, startup) in &self.application_startup {
            let update = self
                .firmwares
                .get(firmware_id)
                .and_then(|firmware| firmware.update.as_ref())
                .map(|update| update.sha256.as_str());
            if update != Some(startup.firmware_sha256.as_str()) {
                return Err(format!(
                    "application startup differs from update identity {firmware_id}"
                ));
            }
        }
        for (firmware_id, readiness) in &self.rec_readiness {
            let update = self
                .firmwares
                .get(firmware_id)
                .and_then(|firmware| firmware.update.as_ref())
                .map(|update| update.sha256.as_str());
            if update != Some(readiness.firmware_sha256.as_str()) {
                return Err(format!(
                    "REC readiness differs from update identity {firmware_id}"
                ));
            }
        }
        for (firmware_id, settings) in &self.ui_setting_names {
            let update = self
                .firmwares
                .get(firmware_id)
                .and_then(|firmware| {
                    firmware
                        .update
                        .as_ref()
                        .map(|update| update.sha256.as_str())
                })
                .or_else(|| {
                    self.firmware_versions
                        .iter()
                        .find(|release| &release.firmware_id == firmware_id)
                        .map(|release| release.update_sha256.as_str())
                });
            if update != Some(settings.firmware_sha256.as_str()) {
                return Err(format!(
                    "setting names differ from update identity {firmware_id}"
                ));
            }
        }
        for (firmware_id, osd_items) in &self.osd_items {
            let update = self
                .firmwares
                .get(firmware_id)
                .and_then(|firmware| {
                    firmware
                        .update
                        .as_ref()
                        .map(|update| update.sha256.as_str())
                })
                .or_else(|| {
                    self.firmware_versions
                        .iter()
                        .find(|release| &release.firmware_id == firmware_id)
                        .map(|release| release.update_sha256.as_str())
                });
            if update != Some(osd_items.firmware_sha256.as_str()) {
                return Err(format!(
                    "OSD items differ from update identity {firmware_id}"
                ));
            }
        }
        for (firmware_id, colors) in &self.stock_artwork_colors {
            let update = self
                .firmwares
                .get(firmware_id)
                .and_then(|firmware| {
                    firmware
                        .update
                        .as_ref()
                        .map(|update| update.sha256.as_str())
                })
                .or_else(|| {
                    self.firmware_versions
                        .iter()
                        .find(|release| &release.firmware_id == firmware_id)
                        .map(|release| release.update_sha256.as_str())
                });
            let sha256 = colors
                .get("firmware_sha256")
                .and_then(serde_json::Value::as_str);
            if update != sha256 {
                return Err(format!(
                    "stock artwork colors differ from update identity {firmware_id}"
                ));
            }
        }
        for firmware_id in self.first_start.keys() {
            if !self.firmwares.contains_key(firmware_id) {
                return Err(format!(
                    "first-start menu refers to missing firmware {firmware_id}"
                ));
            }
        }
        for firmware_id in self.settings.keys() {
            if !self.firmwares.contains_key(firmware_id) {
                return Err(format!(
                    "settings layout refers to missing firmware {firmware_id}"
                ));
            }
        }
        for firmware_id in self
            .bulk
            .keys()
            .chain(self.nand_boot.keys())
            .chain(self.boot_patch.keys())
            .chain(self.restart.keys())
            .chain(self.memory_reservations.keys())
            .chain(self.card_files.keys())
        {
            if !self.firmwares.contains_key(firmware_id)
                && !self
                    .firmware_versions
                    .iter()
                    .any(|release| &release.firmware_id == firmware_id)
            {
                return Err(format!(
                    "bulk, NAND-boot or restart facts refer to missing firmware {firmware_id}"
                ));
            }
        }
        for (firmware_id, facts) in &self.nand_boot {
            let rom = self.boot_roms.get(&facts.boot_rom).ok_or_else(|| {
                format!(
                    "NAND-boot facts for {firmware_id} refer to missing boot ROM {}",
                    facts.boot_rom
                )
            })?;
            if facts.stage1.load_address != rom.load_address {
                return Err(format!(
                    "NAND-boot facts for {firmware_id} disagree with boot ROM {} on the handoff address",
                    facts.boot_rom
                ));
            }
        }
        for (firmware_id, facts) in &self.boot_patch {
            let firmware = self.firmwares.get(firmware_id).ok_or_else(|| {
                format!("boot-patch facts refer to missing firmware {firmware_id}")
            })?;
            if let Some(update) = &firmware.update
                && update.sha256 != facts.update_sha256
            {
                return Err(format!(
                    "boot-patch facts for {firmware_id} name update {} instead of {}",
                    facts.update_sha256, update.sha256
                ));
            }
        }
        for (firmware_id, facts) in &self.sd_boot_v2 {
            let firmware = self.firmwares.get(firmware_id).ok_or_else(|| {
                format!("SD boot v2 facts refer to missing firmware {firmware_id}")
            })?;
            if let Some(update) = &firmware.update
                && update.sha256 != facts.update_sha256
            {
                return Err(format!(
                    "SD boot v2 facts for {firmware_id} name update {} instead of {}",
                    facts.update_sha256, update.sha256
                ));
            }
        }
        for (firmware_id, facts) in &self.rom_start {
            let firmware = self.firmwares.get(firmware_id).ok_or_else(|| {
                format!("ROM start facts refer to missing firmware {firmware_id}")
            })?;
            if let Some(update) = &firmware.update
                && update.sha256 != facts.update_sha256
            {
                return Err(format!(
                    "ROM start facts for {firmware_id} name update {} instead of {}",
                    facts.update_sha256, update.sha256
                ));
            }
            let soc = self
                .bodies
                .get(&firmware.body_id)
                .and_then(|body| self.socs.get(&body.soc_id));
            let Some(block) = soc.and_then(|soc| {
                soc.blocks
                    .iter()
                    .find(|block| block.id == facts.boot_strap.block_id)
            }) else {
                return Err(format!(
                    "ROM start facts for {firmware_id} name missing block {} of its processor",
                    facts.boot_strap.block_id
                ));
            };
            if block.kind != SocBlockKind::AddressWindow {
                return Err(format!(
                    "ROM start facts for {firmware_id} name block {} of kind {:?}",
                    block.id, block.kind
                ));
            }
        }
        for record in self.nand_boot_roms.values() {
            let known = self.socs.values().any(|soc| {
                soc.blocks
                    .iter()
                    .any(|block| block.id == record.controller_block_id)
            });
            if !known {
                return Err(format!(
                    "NAND boot record {} names missing controller block {}",
                    record.id, record.controller_block_id
                ));
            }
        }
        for (body_id, controls) in &self.physical_controls {
            let needs_body = controls
                .get("controls")
                .and_then(serde_json::Value::as_object)
                .is_some_and(|items| {
                    items.values().any(|control| {
                        control
                            .get("connection_ids")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|ids| !ids.is_empty())
                    })
                })
                || contains_input_binding(controls);
            if !self.bodies.contains_key(body_id) && needs_body {
                let control_id = controls
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown");
                return Err(format!(
                    "physical controls {} require body {body_id} to validate their bindings or connections",
                    control_id
                ));
            }
        }
        for (firmware_id, ids) in &self.control_ids {
            let firmware = self.firmwares.get(firmware_id).ok_or_else(|| {
                format!(
                    "control IDs {} refer to missing firmware {firmware_id}",
                    ids.get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("unknown")
                )
            })?;
            if !self.physical_controls.contains_key(&firmware.body_id) {
                return Err(format!(
                    "control IDs for firmware {firmware_id} have no physical controls for body {}",
                    firmware.body_id
                ));
            }
        }
        Ok(())
    }

    /// Return a resolved reusable part by its stable identity.
    pub fn part(&self, id: &str) -> Option<&Part> {
        self.parts.get(id)
    }

    fn validate_references(&self) -> Result<(), String> {
        for firmware_id in self.flash.keys().chain(self.state.keys()) {
            if !self.firmwares.contains_key(firmware_id) {
                return Err(format!(
                    "capture facts refer to missing firmware {firmware_id}"
                ));
            }
        }
        for (firmware_id, workflow) in &self.workflows {
            let firmware = self.firmwares.get(firmware_id).ok_or_else(|| {
                format!("service workflow refers to missing firmware {firmware_id}")
            })?;
            let update = firmware.update.as_ref().ok_or_else(|| {
                format!("service workflow firmware {firmware_id} has no update identity")
            })?;
            if workflow.identity().digest().hex() != update.sha256 {
                return Err(format!(
                    "service workflow identity differs from firmware {firmware_id}"
                ));
            }
        }
        for release in &self.firmware_versions {
            if let Some(firmware) = self.firmwares.get(&release.firmware_id)
                && (release.version != firmware.version
                    || firmware
                        .update
                        .as_ref()
                        .is_none_or(|update| update.sha256 != release.update_sha256))
            {
                return Err(format!(
                    "firmware version map differs for {}",
                    release.firmware_id
                ));
            }
            if let Some(bulk) = self.bulk.get(&release.firmware_id)
                && (release.product != bulk.product
                    || release.internal_version != bulk.internal_version)
            {
                return Err(format!(
                    "bulk identity differs from firmware version map for {}",
                    release.firmware_id
                ));
            }
            if let Some(restart) = self.restart.get(&release.firmware_id)
                && (release.product != restart.product
                    || release.internal_version != restart.internal_version)
            {
                return Err(format!(
                    "restart identity differs from firmware version map for {}",
                    release.firmware_id
                ));
            }
        }
        for soc in self.socs.values() {
            let block_ids: BTreeSet<_> = soc.blocks.iter().map(|block| block.id.as_str()).collect();
            for block in &soc.blocks {
                if let Some(ip_id) = &block.ip {
                    let ip = self.ips.get(ip_id).ok_or_else(|| {
                        format!(
                            "SoC {} block {} refers to missing IP {ip_id}",
                            soc.id, block.id
                        )
                    })?;
                    if !block.registers.is_empty() && !ip.registers.is_empty() {
                        return Err(format!(
                            "SoC {} block {} declares a register layout its IP already owns",
                            soc.id, block.id
                        ));
                    }
                    if let Some(device) = &ip.device
                        && !device.allowed_for(block.kind)
                    {
                        return Err(format!(
                            "SoC {} block {} IP device model is not allowed by its kind",
                            soc.id, block.id
                        ));
                    }
                }
            }
            for region in &soc.memory_regions {
                for consumer in &region.consumers {
                    if !self.ips.contains_key(consumer)
                        && !block_ids.contains(consumer.as_str())
                        && !self.parts.contains_key(consumer)
                    {
                        return Err(format!(
                            "SoC {} region {} refers to missing consumer {consumer}",
                            soc.id, region.id
                        ));
                    }
                }
            }
        }
        self.validate_controls()?;
        for body in self.bodies.values() {
            if !self.socs.contains_key(&body.soc_id) {
                return Err(format!(
                    "body {} refers to missing SoC {}",
                    body.id, body.soc_id
                ));
            }
            for part_id in &body.parts {
                if !self.parts.contains_key(part_id) {
                    return Err(format!("body {} refers to missing part {part_id}", body.id));
                }
            }
            for (role, part_id, expected_model) in [
                (
                    "sensor",
                    body.sensor.as_ref().map(|item| item.part_id.as_str()),
                    0u8,
                ),
                (
                    "lens",
                    body.lens.as_ref().map(|item| item.part_id.as_str()),
                    1u8,
                ),
                (
                    "display",
                    body.display.as_ref().map(|item| item.part_id.as_str()),
                    2u8,
                ),
                (
                    "microcontroller",
                    body.microcontroller
                        .as_ref()
                        .map(|item| item.part_id.as_str()),
                    3u8,
                ),
                (
                    "power controller",
                    body.power_control
                        .as_ref()
                        .map(|item| item.part_id.as_str()),
                    4u8,
                ),
                (
                    "card slot",
                    body.card_slot.as_ref().map(|item| item.part_id.as_str()),
                    5u8,
                ),
            ] {
                if let Some(part_id) = part_id {
                    if !body.parts.iter().any(|candidate| candidate == part_id) {
                        return Err(format!(
                            "body {} {role} is not listed among its installed parts",
                            body.id
                        ));
                    }
                    let part = &self.parts[part_id];
                    let model_matches = matches!(
                        (expected_model, &part.model),
                        (0, PartModel::ImageSensor { .. })
                            | (1, PartModel::LensMechanism { .. })
                            | (2, PartModel::DisplayPanel { .. })
                            | (3, PartModel::Microcontroller { .. })
                            | (4, PartModel::PowerControl { .. })
                            | (5, PartModel::SdCardSlot)
                    );
                    if !model_matches {
                        return Err(format!(
                            "body {} {role} part {part_id} has an incompatible model",
                            body.id
                        ));
                    }
                }
            }
            for component in [
                body.sensor.as_ref().map(|item| item.part_id.as_str()),
                body.lens.as_ref().map(|item| item.part_id.as_str()),
                body.display.as_ref().map(|item| item.part_id.as_str()),
                body.microcontroller
                    .as_ref()
                    .map(|item| item.part_id.as_str()),
                body.power_control
                    .as_ref()
                    .map(|item| item.part_id.as_str()),
                body.card_slot.as_ref().map(|item| item.part_id.as_str()),
            ]
            .into_iter()
            .flatten()
            {
                if !body.parts.iter().any(|part_id| part_id == component) {
                    return Err(format!(
                        "body {} component refers to undeclared part {component}",
                        body.id
                    ));
                }
            }
            for connection in [
                body.sensor.as_ref().map(|item| item.connection_id.as_str()),
                body.lens.as_ref().map(|item| item.connection_id.as_str()),
                body.display
                    .as_ref()
                    .map(|item| item.connection_id.as_str()),
                body.microcontroller
                    .as_ref()
                    .map(|item| item.connection_id.as_str()),
                body.power_control
                    .as_ref()
                    .map(|item| item.connection_id.as_str()),
                body.card_slot
                    .as_ref()
                    .map(|item| item.connection_id.as_str()),
            ]
            .into_iter()
            .flatten()
            {
                if !body.connections.iter().any(|item| item.id == connection) {
                    return Err(format!(
                        "body {} component refers to missing connection {connection}",
                        body.id
                    ));
                }
            }
            for wiring in &body.wiring {
                let source_exists = body
                    .connections
                    .iter()
                    .any(|item| item.id == wiring.source_id)
                    || body.parts.contains(&wiring.source_id)
                    || self.socs[&body.soc_id]
                        .blocks
                        .iter()
                        .any(|item| item.id == wiring.source_id);
                let target_exists = body
                    .connections
                    .iter()
                    .any(|item| item.id == wiring.target_id)
                    || body.parts.contains(&wiring.target_id)
                    || self.socs[&body.soc_id]
                        .blocks
                        .iter()
                        .any(|item| item.id == wiring.target_id);
                if !source_exists || !target_exists {
                    return Err(format!(
                        "body {} wiring refers to an unknown component",
                        body.id
                    ));
                }
            }
            let soc = &self.socs[&body.soc_id];
            let mut connected = BTreeSet::new();
            if let Some(hardware) = &body.hardware {
                for attachment in &hardware.serial_attachments {
                    connected.insert(attachment.controller_id.as_str());
                }
            }
            for chip in &body.control_bus_chips {
                connected.insert(chip.controller_id.as_str());
            }
            if let Some(bus) = body
                .sensor
                .as_ref()
                .and_then(|sensor| sensor.control_bus.as_ref())
            {
                connected.insert(bus.controller_id.as_str());
            }
            for controller in [
                body.lens
                    .as_ref()
                    .map(|lens| lens.route.controller_id.as_str()),
                body.display
                    .as_ref()
                    .and_then(|display| display.route.as_ref())
                    .map(|route| route.controller_id.as_str()),
                body.microcontroller
                    .as_ref()
                    .map(|mcu| mcu.controller_id.as_str()),
                body.power_control
                    .as_ref()
                    .map(|power| power.controller_id.as_str()),
                body.card_slot
                    .as_ref()
                    .and_then(|slot| slot.controller_id.as_deref()),
            ]
            .into_iter()
            .flatten()
            {
                connected.insert(controller);
            }
            for wiring in &body.wiring {
                connected.insert(wiring.source_id.as_str());
                connected.insert(wiring.target_id.as_str());
            }
            for id in &body.absent_blocks {
                if !soc.blocks.iter().any(|block| block.id == *id) {
                    return Err(format!(
                        "body {} absent block {id} is not a SoC block",
                        body.id
                    ));
                }
                if connected.contains(id.as_str()) {
                    return Err(format!(
                        "body {} lists connected block {id} as absent",
                        body.id
                    ));
                }
            }
            let block_kind = |id: &str, expected: SocBlockKind, role: &str| {
                let block = soc
                    .blocks
                    .iter()
                    .find(|block| block.id == id)
                    .ok_or_else(|| {
                        format!("body {} {role} refers to missing SoC block {id}", body.id)
                    })?;
                if block.kind != expected {
                    return Err(format!(
                        "body {} {role} uses SoC block {id} with the wrong kind",
                        body.id
                    ));
                }
                Ok(())
            };
            if let Some(hardware) = &body.hardware {
                for attachment in &hardware.serial_attachments {
                    block_kind(
                        &attachment.controller_id,
                        SocBlockKind::SerialController,
                        "serial attachment",
                    )?;
                }
                if let Some(mount) = &hardware.xp4_lens_mount {
                    block_kind(
                        &mount.controller_id,
                        SocBlockKind::SerialController,
                        "XP4 lens mount",
                    )?;
                }
                for slot in &hardware.card_slots {
                    block_kind(
                        &slot.controller_id,
                        SocBlockKind::SdCardController,
                        "card slot",
                    )?;
                }
            }
            for chip in &body.control_bus_chips {
                block_kind(
                    &chip.controller_id,
                    SocBlockKind::ControlBus,
                    "control-bus device",
                )?;
            }
            if let Some(sensor_bus) = body
                .sensor
                .as_ref()
                .and_then(|sensor| sensor.control_bus.as_ref())
            {
                block_kind(
                    &sensor_bus.controller_id,
                    SocBlockKind::ControlBus,
                    "sensor",
                )?;
                if sensor_bus.address > 0x7f
                    || body.control_bus_chips.iter().any(|chip| {
                        chip.controller_id == sensor_bus.controller_id
                            && chip.channel == sensor_bus.channel
                            && chip.address == sensor_bus.address
                    })
                {
                    return Err(format!(
                        "body {} sensor control-bus address is invalid or repeated",
                        body.id
                    ));
                }
            }
            if let Some(lens) = &body.lens {
                block_kind(
                    &lens.route.controller_id,
                    SocBlockKind::SerialController,
                    "lens",
                )?;
                if !body.connections.iter().any(|connection| {
                    connection.id == lens.route.select_connection_id
                        && connection
                            .signals
                            .iter()
                            .any(|signal| matches!(signal, ConnectionSignal::Gpio { .. }))
                }) {
                    return Err(format!(
                        "body {} lens route has no GPIO chip-select connection",
                        body.id
                    ));
                }
            }
            if let Some(display) = &body.display
                && let Some(route) = &display.route
            {
                block_kind(
                    &route.controller_id,
                    SocBlockKind::SerialController,
                    "display",
                )?;
                if !body.connections.iter().any(|connection| {
                    connection.id == route.select_connection_id
                        && connection
                            .signals
                            .iter()
                            .any(|signal| matches!(signal, ConnectionSignal::Gpio { .. }))
                }) {
                    return Err(format!(
                        "body {} display route has no GPIO chip-select connection",
                        body.id
                    ));
                }
            }
            if let Some(mcu) = &body.microcontroller {
                block_kind(
                    &mcu.controller_id,
                    SocBlockKind::SerialController,
                    "microcontroller",
                )?;
                if !matches!(mcu.word_bits, 8 | 16 | 32) {
                    return Err(format!(
                        "body {} microcontroller route has an unsupported word width",
                        body.id
                    ));
                }
                if !body.connections.iter().any(|connection| {
                    connection.id == mcu.select_connection_id
                        && connection
                            .signals
                            .iter()
                            .any(|signal| matches!(signal, ConnectionSignal::Gpio { .. }))
                }) {
                    return Err(format!(
                        "body {} microcontroller refers to a missing GPIO chip-select connection {}",
                        body.id, mcu.select_connection_id
                    ));
                }
            }
            if let Some(power) = &body.power_control {
                block_kind(
                    &power.controller_id,
                    SocBlockKind::SerialController,
                    "power controller",
                )?;
                if !body.connections.iter().any(|connection| {
                    connection.id == power.select_connection_id
                        && connection
                            .signals
                            .iter()
                            .any(|signal| matches!(signal, ConnectionSignal::Gpio { .. }))
                }) {
                    return Err(format!(
                        "body {} power controller has no GPIO chip-select connection",
                        body.id
                    ));
                }
            }
            for connection in &body.connections {
                for signal in &connection.signals {
                    let (block_id, kind) = match signal {
                        ConnectionSignal::Block { block_id, .. } => (block_id, None),
                        ConnectionSignal::Serial { block_id, .. } => {
                            (block_id, Some(SocBlockKind::ControlBus))
                        }
                        ConnectionSignal::Interrupt { controller_id, .. } => {
                            (controller_id, Some(SocBlockKind::InterruptController))
                        }
                        ConnectionSignal::CountdownTimer {
                            block_id,
                            channel,
                            rest_phase,
                        } => {
                            if *channel > 15 || *rest_phase > 3 {
                                return Err(format!(
                                    "body {} connection {} has an invalid countdown timer channel",
                                    body.id, connection.id
                                ));
                            }
                            (block_id, Some(SocBlockKind::Timer))
                        }
                        ConnectionSignal::SerialStatus {
                            block_id,
                            register,
                            mask,
                        } => {
                            if *register > 0x7f || *mask == 0 {
                                return Err(format!(
                                    "body {} connection {} has an invalid serial status bit",
                                    body.id, connection.id
                                ));
                            }
                            (block_id, Some(SocBlockKind::SerialController))
                        }
                        ConnectionSignal::Gpio { .. }
                        | ConnectionSignal::Adc { .. }
                        | ConnectionSignal::LensApertureRing => continue,
                    };
                    let block = soc
                        .blocks
                        .iter()
                        .find(|candidate| candidate.id == *block_id);
                    let Some(block) = block else {
                        return Err(format!(
                            "body {} connection {} refers to missing SoC block {block_id}",
                            body.id, connection.id
                        ));
                    };
                    if kind.is_some_and(|expected| block.kind != expected) {
                        return Err(format!(
                            "body {} connection {} uses a SoC block with the wrong kind",
                            body.id, connection.id
                        ));
                    }
                }
            }
            if let Some(card) = &body.card_slot {
                if let Some(controller_id) = &card.controller_id {
                    block_kind(controller_id, SocBlockKind::SdCardController, "card slot")?;
                }
                for connection_id in [
                    &card.detect_connection_id,
                    &card.write_protect_connection_id,
                ] {
                    if !body
                        .connections
                        .iter()
                        .any(|item| item.id == *connection_id)
                    {
                        return Err(format!(
                            "body {} card slot refers to missing contact connection {connection_id}",
                            body.id
                        ));
                    }
                }
            }
        }
        for firmware in self.firmwares.values() {
            self.bodies.get(&firmware.body_id).ok_or_else(|| {
                format!(
                    "firmware {} refers to missing body {}",
                    firmware.id, firmware.body_id
                )
            })?;
        }
        Ok(())
    }
}

fn unique_ids<'a>(ids: impl IntoIterator<Item = &'a str>, label: &str) -> Result<(), String> {
    let mut unique = BTreeSet::new();
    for id in ids {
        validate_id(id)?;
        if !unique.insert(id) {
            return Err(format!("duplicate {label} identity {id}"));
        }
    }
    Ok(())
}

fn insert_unique<T>(
    target: &mut BTreeMap<String, T>,
    id: String,
    value: T,
    path: &Path,
) -> Result<(), String> {
    validate_id(&id)?;
    if target.insert(id.clone(), value).is_some() {
        return Err(format!("duplicate identity {id} in {}", path.display()));
    }
    Ok(())
}

fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8], path: &Path) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|error| format!("{}: {error}", path.display()))
}

fn document_string(value: &serde_json::Value, field: &str, path: &Path) -> Result<String, String> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{}: missing string field {field}", path.display()))
}

/// Apply one firmware's `control-links.json` to its generated control IDs.
fn apply_control_links(
    control_ids: &mut BTreeMap<String, serde_json::Value>,
    firmware_id: &str,
    links: &serde_json::Value,
) -> Result<(), String> {
    use serde_json::Value;
    let document = links.get("id").and_then(Value::as_str).unwrap_or("unknown");
    let inputs = control_ids
        .get_mut(firmware_id)
        .and_then(|ids| ids.get_mut("inputs"))
        .and_then(Value::as_array_mut)
        .ok_or_else(|| {
            format!("control links {document} refer to firmware {firmware_id}, which has no generated control IDs")
        })?;
    let links = links
        .get("inputs")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("control links {document} have no inputs"))?;
    let mut linked = BTreeSet::new();
    for link in links {
        let id = link
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("control links {document} have an input without an id"))?;
        if !linked.insert(id) {
            return Err(format!("control links {document} link input {id} twice"));
        }
        let input = inputs
            .iter_mut()
            .find(|input| input.get("id").and_then(Value::as_str) == Some(id))
            .and_then(Value::as_object_mut)
            .ok_or_else(|| {
                format!("control links {document} name input {id}, which the generated control IDs do not locate")
            })?;
        let mut changed = false;
        if let Some(electrical) = link.get("electrical") {
            if input
                .get("electrical")
                .is_some_and(|value| !value.is_null())
            {
                return Err(format!(
                    "control links {document} set input {id}'s electrical interpretation, which the generated control IDs already set"
                ));
            }
            input.insert("electrical".into(), electrical.clone());
            changed = true;
        }
        if let Some(target) = link.get("target") {
            if input.get("target") == Some(target) {
                return Err(format!(
                    "control links {document} claim input {id} as the generated control IDs already do"
                ));
            }
            input.insert("target".into(), target.clone());
            changed = true;
        }
        if !changed {
            return Err(format!(
                "control links {document} link nothing to input {id}"
            ));
        }
    }
    Ok(())
}

fn contains_input_binding(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(object) => {
            matches!(
                object.get("kind").and_then(serde_json::Value::as_str),
                Some("debug_key" | "native_input")
            ) || object.values().any(contains_input_binding)
        }
        serde_json::Value::Array(items) => items.iter().any(contains_input_binding),
        _ => false,
    }
}

/// Read every processor document and join the block files beside it.
fn read_socs(root: &Path) -> Result<Vec<(PathBuf, Soc)>, String> {
    let directory = root.join("soc");
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(&directory)
        .map_err(|error| format!("could not list {}: {error}", directory.display()))?;
    let mut result = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| format!("could not read {}: {error}", directory.display()))?
            .path();
        if path.is_dir() {
            let Some(soc_id) = path.file_name().and_then(|name| name.to_str()) else {
                return Err(format!(
                    "{}: processor directory has no identity",
                    path.display()
                ));
            };
            let soc_path = path.join("soc.json");
            if !soc_path.is_file() {
                return Err(format!(
                    "{}: block file outside its processor",
                    path.display()
                ));
            }
            let mut value: Soc = decode(
                &fs::read(&soc_path)
                    .map_err(|error| format!("could not read {}: {error}", soc_path.display()))?,
                &soc_path,
            )?;
            if value.id != soc_id {
                return Err(format!(
                    "{}: processor identity {} differs from its directory",
                    soc_path.display(),
                    value.id
                ));
            }
            if !value.blocks.is_empty() {
                return Err(format!(
                    "{}: processor document declares blocks inline",
                    soc_path.display()
                ));
            }
            let blocks = path.join("blocks");
            if blocks.is_dir() {
                value.blocks = read_block_files(&blocks, soc_id)?;
            } else if blocks.exists() {
                return Err(format!("{}: blocks is not a directory", blocks.display()));
            }
            result.push((soc_path, value));
        } else if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            return Err(format!(
                "{}: block file outside its processor",
                path.display()
            ));
        }
    }
    result.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(result)
}

/// Read one processor's block files, ordered by base address then identity.
fn read_block_files(directory: &Path, soc_id: &str) -> Result<Vec<SocBlock>, String> {
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("could not list {}: {error}", directory.display()))?;
    let mut blocks = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| format!("could not read {}: {error}", directory.display()))?
            .path();
        if path.is_dir() {
            return Err(format!(
                "{}: block file outside its processor",
                path.display()
            ));
        }
        if !path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            continue;
        }
        let Some(file_id) = path.file_stem().and_then(|name| name.to_str()) else {
            return Err(format!("{}: block file has no identity", path.display()));
        };
        let record: SocBlockRecord = decode(
            &fs::read(&path)
                .map_err(|error| format!("could not read {}: {error}", path.display()))?,
            &path,
        )?;
        record.validate(file_id)?;
        blocks.push(record.block);
    }
    ordered_blocks(soc_id, blocks)
}

/// Order blocks by base address then identity, refusing repeated identities.
fn ordered_blocks(soc_id: &str, mut blocks: Vec<SocBlock>) -> Result<Vec<SocBlock>, String> {
    blocks.sort_by(|left, right| {
        left.base
            .cmp(&right.base)
            .then_with(|| left.id.cmp(&right.id))
    });
    let mut ids = BTreeSet::new();
    for block in &blocks {
        if !ids.insert(block.id.clone()) {
            return Err(format!(
                "soc/{soc_id}/blocks: duplicate block identity {}",
                block.id
            ));
        }
    }
    Ok(blocks)
}

/// The processor and file identities a bundled block path names.
fn block_path_ids(path: &Path) -> Result<(String, String), String> {
    let parts: Vec<&str> = path.iter().filter_map(|part| part.to_str()).collect();
    let Some(index) = parts.iter().rposition(|part| *part == "soc") else {
        return Err(format!(
            "{}: block file outside its processor",
            path.display()
        ));
    };
    let (Some(soc_id), Some(&"blocks"), Some(file)) = (
        parts.get(index + 1),
        parts.get(index + 2),
        parts.get(index + 3),
    ) else {
        return Err(format!(
            "{}: block file outside its processor",
            path.display()
        ));
    };
    if parts.len() != index + 4 {
        return Err(format!(
            "{}: block file outside its processor",
            path.display()
        ));
    }
    let file_id = Path::new(file)
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{}: block file has no identity", path.display()))?;
    Ok(((*soc_id).to_owned(), file_id.to_owned()))
}

fn read_json_files(directory: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("could not list {}: {error}", directory.display()))?;
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| format!("could not read {}: {error}", directory.display()))?
            .path();
        if path.is_dir() {
            paths.extend(read_json_files(&path)?);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            paths.push((
                path.clone(),
                fs::read(&path)
                    .map_err(|error| format!("could not read {}: {error}", path.display()))?,
            ));
        }
    }
    paths.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(paths)
}

#[derive(Clone, Copy, Debug)]
enum ReferenceKind {
    Ip,
    Soc,
    SocBlock,
    Part,
    Body,
    Firmware,
    PhysicalControls,
    ControlIds,
    ControlLinks,
    FirstStart,
    UiSceneNames,
    RecReadiness,
    ApplicationStartup,
    UiSettingNames,
    UiEventCodes,
    OsdItems,
    StockArtworkColors,
    Bulk,
    Execution,
    NandBoot,
    RomStart,
    BootPatch,
    BootRom,
    NandBootRom,
    CardFiles,
    SdBootV2,
    Restart,
    MemoryReservations,
    Settings,
    Flash,
    State,
    Workflow,
}

impl ReferenceKind {
    fn of_body_file(path: &Path) -> Result<Self, String> {
        match path.file_name().and_then(|name| name.to_str()) {
            Some("body.json") => Ok(Self::Body),
            Some("controls.json") => Ok(Self::PhysicalControls),
            _ => Err(format!("{} is not a body document", path.display())),
        }
    }

    fn of_boot_rom_file(path: &Path) -> Result<Self, String> {
        match path.file_name().and_then(|name| name.to_str()) {
            Some(name) if name.ends_with(".nand-boot.generated.json") => Ok(Self::NandBootRom),
            Some(name) if name.ends_with(".generated.json") => Ok(Self::BootRom),
            _ => Err(format!("{} is not a boot ROM document", path.display())),
        }
    }

    fn of_firmware_file(path: &Path) -> Result<Self, String> {
        match path.file_name().and_then(|name| name.to_str()) {
            Some("firmware.json") => Ok(Self::Firmware),
            Some("control-ids.generated.json") => Ok(Self::ControlIds),
            Some("control-links.json") => Ok(Self::ControlLinks),
            Some("first-start.generated.json") => Ok(Self::FirstStart),
            Some("ui-scene-names.generated.json") => Ok(Self::UiSceneNames),
            Some("rec-readiness.generated.json") => Ok(Self::RecReadiness),
            Some("application-startup.generated.json") => Ok(Self::ApplicationStartup),
            Some("ui-setting-names.generated.json") => Ok(Self::UiSettingNames),
            Some("ui-event-codes.generated.json") => Ok(Self::UiEventCodes),
            Some("osd-items.generated.json") => Ok(Self::OsdItems),
            Some("stock-artwork-colors.generated.json") => Ok(Self::StockArtworkColors),
            Some("bulk.generated.json") => Ok(Self::Bulk),
            Some("execution.generated.json") => Ok(Self::Execution),
            Some("sd-boot-v2-autostart.generated.json") => Ok(Self::NandBoot),
            Some("rom-start.generated.json") => Ok(Self::RomStart),
            Some("boot-patch.generated.json") => Ok(Self::BootPatch),
            Some("card-files.generated.json") => Ok(Self::CardFiles),
            Some("sd-boot-v2.generated.json") => Ok(Self::SdBootV2),
            Some("restart.generated.json") => Ok(Self::Restart),
            Some("memory-reservations.generated.json") => Ok(Self::MemoryReservations),
            Some("settings.generated.json") => Ok(Self::Settings),
            Some("flash.generated.json") => Ok(Self::Flash),
            Some("state.generated.json") => Ok(Self::State),
            Some("service-workflow.generated.json") => Ok(Self::Workflow),
            _ => Err(format!("{} is not a firmware document", path.display())),
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/bundled_catalog.rs"));

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ui_scene_names_tests {
    use super::*;

    #[test]
    fn loads_scene_document_and_checks_release_identity() {
        let mut catalog = ReferenceCatalog::default();
        let value = serde_json::json!({
            "$schema": crate::ui_scene_names::UI_SCENE_NAMES_SCHEMA_URI,
            "schema": 1,
            "id": "example-100-ui-scene-names",
            "firmware_id": "example-100",
            "firmware_sha256": "a".repeat(64),
            "ui_scene_names": {"UILIB_SUB_SCR_EXAMPLE": 7}
        });
        let bytes = serde_json::to_vec(&value).unwrap();
        let path = Path::new("ui-scene-names.generated.json");
        catalog
            .insert_document(ReferenceKind::of_firmware_file(path).unwrap(), &bytes, path)
            .unwrap();
        assert_eq!(
            catalog
                .ui_scene_names("example-100")
                .unwrap()
                .ui_scene_names["UILIB_SUB_SCR_EXAMPLE"],
            7
        );
        assert!(catalog.validate_controls().is_err());
        catalog
            .firmware_versions
            .push(crate::firmware_versions::FirmwareVersion {
                firmware_id: "example-100".into(),
                product: "EXAMPLE".into(),
                version: "1.00".into(),
                internal_version: "1.00".into(),
                update_sha256: "a".repeat(64),
                download_url: "https://example.com/firmware".into(),
                boot_rom: None,
            });
        catalog.validate_controls().unwrap();
        catalog.firmware_versions[0].update_sha256 = "b".repeat(64);
        assert!(catalog.validate_controls().is_err());
    }
}

#[cfg(test)]
mod ui_setting_names_tests {
    use super::*;

    #[test]
    fn bundles_named_setting_ids() {
        let catalog = ReferenceCatalog::bundled().unwrap();
        let names = &catalog
            .ui_setting_names("x70-110")
            .unwrap()
            .ui_setting_names;
        assert_eq!(names["UI_SETP_NONE"], 0);
        assert_eq!(names["UI_SETP_COLOR_SPACE"], 41);
        assert_eq!(names["UI_SETP_PLAY_ERASE"], 820);
        assert_eq!(names["UI_SET_LAST_READ_FULLPATH"], 842);
    }

    #[test]
    fn loads_setting_document_and_checks_release_identity() {
        let mut catalog = ReferenceCatalog::default();
        let value = serde_json::json!({
            "$schema": crate::ui_setting_names::UI_SETTING_NAMES_SCHEMA_URI,
            "schema": 1,
            "id": "example-100-ui-setting-names",
            "firmware_id": "example-100",
            "firmware_sha256": "a".repeat(64),
            "ui_setting_names": {"UI_SETP_NONE": 0, "UI_SETP_COLOR_SPACE": 41}
        });
        let bytes = serde_json::to_vec(&value).unwrap();
        let path = Path::new("ui-setting-names.generated.json");
        catalog
            .insert_document(ReferenceKind::of_firmware_file(path).unwrap(), &bytes, path)
            .unwrap();
        assert_eq!(
            catalog
                .ui_setting_names("example-100")
                .unwrap()
                .ui_setting_names["UI_SETP_COLOR_SPACE"],
            41
        );
        assert!(catalog.validate_controls().is_err());
        catalog
            .firmware_versions
            .push(crate::firmware_versions::FirmwareVersion {
                firmware_id: "example-100".into(),
                product: "EXAMPLE".into(),
                version: "1.00".into(),
                internal_version: "1.00".into(),
                update_sha256: "a".repeat(64),
                download_url: "https://example.com/firmware".into(),
                boot_rom: None,
            });
        catalog.validate_controls().unwrap();
        catalog.firmware_versions[0].update_sha256 = "b".repeat(64);
        assert!(catalog.validate_controls().is_err());
    }
}

#[cfg(test)]
mod ui_event_codes_tests {
    use super::*;

    #[test]
    fn bundles_named_event_codes() {
        let catalog = ReferenceCatalog::bundled().unwrap();
        for firmware in ["x70-110", "xe2s-111"] {
            let codes = &catalog.ui_event_codes(firmware).unwrap().ui_event_codes;
            assert_eq!(codes["UI_EVTID_REC_SETPARAM"], 0x020d0000);
            assert_eq!(codes["UI_EVTID_SYS_SETPARAM"], 0x01090000);
        }
        assert!(catalog.ui_event_codes("xm1-150").is_none());
    }

    #[test]
    fn loads_event_document_and_checks_release_identity() {
        let mut catalog = ReferenceCatalog::default();
        let value = serde_json::json!({
            "$schema": crate::ui_event_codes::UI_EVENT_CODES_SCHEMA_URI,
            "schema": 1,
            "id": "example-100-ui-event-codes",
            "firmware_id": "example-100",
            "firmware_sha256": "a".repeat(64),
            "ui_event_codes": {"UI_EVTID_EXAMPLE": 34406400}
        });
        let bytes = serde_json::to_vec(&value).unwrap();
        let path = Path::new("ui-event-codes.generated.json");
        catalog
            .insert_document(ReferenceKind::of_firmware_file(path).unwrap(), &bytes, path)
            .unwrap();
        assert_eq!(
            catalog
                .ui_event_codes("example-100")
                .unwrap()
                .ui_event_codes["UI_EVTID_EXAMPLE"],
            34406400
        );
        assert!(catalog.validate_controls().is_err());
        catalog
            .firmware_versions
            .push(crate::firmware_versions::FirmwareVersion {
                firmware_id: "example-100".into(),
                product: "EXAMPLE".into(),
                version: "1.00".into(),
                internal_version: "1.00".into(),
                update_sha256: "a".repeat(64),
                download_url: "https://example.com/firmware".into(),
                boot_rom: None,
            });
        catalog.validate_controls().unwrap();
        catalog.firmware_versions[0].update_sha256 = "b".repeat(64);
        assert!(catalog.validate_controls().is_err());
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use crate::ip::{
        BlockRegister, IP_SCHEMA_URI, RegisterAccess, RegisterField, RegisterFieldValue,
    };
    use crate::provenance::{Evidence, EvidenceAddress, EvidenceKind, EvidenceSpace};

    fn block(id: &str, base: u64, size: u64) -> SocBlock {
        SocBlock {
            id: id.into(),
            ip: None,
            base,
            size,
            kind: SocBlockKind::AddressWindow,
            parent_block_id: None,
            processor_core_id: None,
            clock_id: None,
            domain: None,
            views: vec![],
            interrupts: vec![],
            device: None,
            registers: vec![],
            evidence: vec![],
        }
    }

    fn soc(blocks: Vec<SocBlock>, regions: Vec<MemoryRegion>) -> Soc {
        Soc {
            schema_uri: SOC_SCHEMA_URI.into(),
            schema: 1,
            id: "test-soc".into(),
            architecture: ProcessorArchitecture::Arm32,
            processors: vec![ProcessorCore {
                id: "core0".into(),
                model: ProcessorModel::CortexR5f,
                released: Some(true),
                registers: vec![],
                clock_id: None,
                mprofile: None,
                rprofile: None,
                aprofile: None,
                evidence: vec![],
            }],
            memory_regions: regions,
            blocks,
            clocks: vec![],
            hardware: None,
            mappings: vec![],
            dma_mappings: vec![],
            decoders: vec![],
            reset: SocReset {
                release: None,
                coprocessor_writes: vec![],
            },
        }
    }

    fn register(name: &str, offset: u64, width_bytes: u8) -> BlockRegister {
        BlockRegister {
            name: name.into(),
            offset,
            width_bytes,
            reset: None,
            write_mask: None,
            access: RegisterAccess::ReadWrite,
            fields: vec![],
            reads: None,
        }
    }

    fn stand_in() -> Evidence {
        Evidence {
            kind: EvidenceKind::StandIn,
            firmware_ids: vec![],
            addresses: vec![],
        }
    }

    #[test]
    fn located_blocks_cannot_share_a_base() {
        let mut first = block("first", 0x1000, 0x100);
        first.evidence = vec![stand_in()];
        let mut second = block("second", 0x1000, 0x100);
        second.evidence = vec![stand_in()];
        let error = soc(vec![first, second], vec![])
            .validate("test-soc")
            .unwrap_err();
        assert!(error.contains("share base 0x1000"), "{error}");

        // A legacy fallback without evidence may sit at a located block's base.
        let mut located = block("located", 0x1000, 0x100);
        located.evidence = vec![stand_in()];
        let fallback = block("peripheral-window-00001000", 0x1000, 0x1000);
        soc(vec![located, fallback], vec![])
            .validate("test-soc")
            .unwrap();
    }

    #[test]
    fn block_registers_must_fit_their_window_and_not_overlap() {
        let mut candidate = block("control", 0x1000, 0x100);
        candidate.evidence = vec![stand_in()];
        candidate.registers = vec![register("control", 0, 4)];
        soc(vec![candidate], vec![]).validate("test-soc").unwrap();

        let mut candidate = block("control", 0x1000, 0x100);
        candidate.evidence = vec![stand_in()];
        candidate.registers = vec![register("control", 0x100, 4)];
        assert!(soc(vec![candidate], vec![]).validate("test-soc").is_err());

        let mut candidate = block("control", 0x1000, 0x100);
        candidate.evidence = vec![stand_in()];
        candidate.registers = vec![register("control", 0, 4), register("status", 0, 4)];
        assert!(soc(vec![candidate], vec![]).validate("test-soc").is_err());

        let mut candidate = block("control", 0x1000, 0x100);
        candidate.evidence = vec![stand_in()];
        let mut first = register("control", 0, 4);
        first.fields = vec![RegisterField {
            name: "start".into(),
            bit: 0,
            width_bits: 2,
            values: vec![RegisterFieldValue {
                name: "run".into(),
                value: 1,
            }],
        }];
        candidate.registers = vec![first];
        soc(vec![candidate], vec![]).validate("test-soc").unwrap();

        let mut candidate = block("control", 0x1000, 0x100);
        candidate.evidence = vec![stand_in()];
        let mut first = register("control", 0, 4);
        first.fields = vec![
            RegisterField {
                name: "start".into(),
                bit: 0,
                width_bits: 2,
                values: vec![],
            },
            RegisterField {
                name: "stop".into(),
                bit: 1,
                width_bits: 1,
                values: vec![],
            },
        ];
        candidate.registers = vec![first];
        assert!(soc(vec![candidate], vec![]).validate("test-soc").is_err());

        let mut candidate = block("control", 0x1000, 0x100);
        candidate.registers = vec![register("control", 0, 4)];
        assert!(soc(vec![candidate], vec![]).validate("test-soc").is_err());
    }

    #[test]
    fn nested_blocks_name_a_containing_parent() {
        let mut parent = block("controller", 0x1000, 0x1000);
        let mut child = block("channel", 0x1100, 0x10);
        child.parent_block_id = Some("controller".into());
        soc(vec![parent.clone(), child], vec![])
            .validate("test-soc")
            .unwrap();

        let mut child = block("channel", 0x3000, 0x10);
        child.parent_block_id = Some("controller".into());
        assert!(
            soc(vec![parent.clone(), child], vec![])
                .validate("test-soc")
                .is_err()
        );

        let mut child = block("channel", 0x1100, 0x10);
        child.parent_block_id = Some("missing".into());
        assert!(
            soc(vec![parent.clone(), child], vec![])
                .validate("test-soc")
                .is_err()
        );

        parent.parent_block_id = Some("channel".into());
        let mut child = block("channel", 0x1100, 0x10);
        child.parent_block_id = Some("controller".into());
        assert!(
            soc(vec![parent, child], vec![])
                .validate("test-soc")
                .is_err()
        );

        let parent = block("controller", 0x1000, 0x1000);
        let mut first = block("first", 0x1100, 0x20);
        first.parent_block_id = Some("controller".into());
        let mut second = block("second", 0x1110, 0x20);
        second.parent_block_id = Some("controller".into());
        assert!(
            soc(vec![parent, first, second], vec![])
                .validate("test-soc")
                .is_err()
        );
    }

    #[test]
    fn evidence_is_typed_and_only_stand_ins_allow_overrides() {
        let evidence = Evidence {
            kind: EvidenceKind::Located,
            firmware_ids: vec!["example-100".into()],
            addresses: vec![EvidenceAddress {
                firmware_id: "example-100".into(),
                address: 0x1000,
                space: EvidenceSpace::Code,
            }],
        };
        evidence.validate().unwrap();
        assert!(
            Evidence {
                kind: EvidenceKind::Located,
                firmware_ids: vec![],
                addresses: vec![],
            }
            .validate()
            .is_err()
        );

        let mut candidate = block("control", 0x1000, 0x100);
        assert!(candidate.require_stand_in_override("device").is_err());
        candidate.evidence = vec![evidence];
        assert!(candidate.require_stand_in_override("device").is_err());
        candidate.evidence = vec![stand_in()];
        candidate.require_stand_in_override("device").unwrap();
    }

    #[test]
    fn block_ip_and_region_consumers_resolve_in_the_catalog() {
        let mut catalog = ReferenceCatalog::default();
        let ip = crate::ip::Ip {
            schema_uri: IP_SCHEMA_URI.into(),
            schema: 1,
            id: "shared".into(),
            device: None,
            registers: vec![register("control", 0, 4)],
            parameters: vec!["channels".into()],
            evidence: vec![stand_in()],
        };
        ip.validate("shared").unwrap();
        catalog.ips.insert("shared".into(), ip);

        let mut candidate = block("control", 0x1000, 0x100);
        candidate.ip = Some("shared".into());
        candidate.evidence = vec![stand_in()];
        candidate.registers = vec![register("status", 4, 4)];
        catalog
            .socs
            .insert("test-soc".into(), soc(vec![candidate], vec![]));
        assert!(catalog.validate_references().is_err());

        let mut candidate = block("control", 0x1000, 0x100);
        candidate.ip = Some("shared".into());
        let region = MemoryRegion {
            id: "sram".into(),
            base: 0x2000_0000,
            size: RegionSize::Bytes { bytes: 0x1000 },
            kind: MemoryKind::Sram,
            power_on_ram_fill: None,
            consumers: vec!["shared".into()],
        };
        catalog.socs.insert(
            "test-soc".into(),
            soc(vec![candidate], vec![region.clone()]),
        );
        catalog.validate_references().unwrap();

        let mut missing = region;
        missing.consumers = vec!["missing".into()];
        catalog
            .socs
            .insert("test-soc".into(), soc(vec![], vec![missing]));
        assert!(catalog.validate_references().is_err());
    }

    #[test]
    fn absent_blocks_must_exist_and_stay_unconnected() {
        let mut catalog = ReferenceCatalog::default();
        catalog.socs.insert(
            "test-soc".into(),
            soc(vec![block("gpio", 0x1000, 0x100)], vec![]),
        );
        let body = |absent_blocks: Vec<&str>, wiring: Vec<BodyWiring>| Body {
            schema_uri: BODY_SCHEMA_URI.into(),
            schema: 1,
            id: "test-body".into(),
            soc_id: "test-soc".into(),
            dram_bytes: Some(0x1000),
            power_on_ram_fill: None,
            hardware: None,
            ram_regions: vec![],
            nand: None,
            sensor: None,
            lens: None,
            display: None,
            microcontroller: None,
            power_control: None,
            power_supply: None,
            card_slot: None,
            storage_slots: Vec::new(),
            durable_media: Vec::new(),
            control_bus_chips: vec![],
            connections: vec![],
            parts: vec![],
            absent_blocks: absent_blocks.into_iter().map(str::to_owned).collect(),
            wiring,
        };

        let mut candidate = body(vec!["gpio"], vec![]);
        candidate.validate("test-body").unwrap();
        catalog.bodies.insert("test-body".into(), candidate.clone());
        catalog.validate_references().unwrap();

        candidate = body(vec!["missing"], vec![]);
        catalog.bodies.insert("test-body".into(), candidate);
        assert!(catalog.validate_references().is_err());

        catalog.bodies.insert(
            "test-body".into(),
            body(
                vec!["gpio"],
                vec![BodyWiring {
                    source_id: "gpio".into(),
                    target_id: "gpio".into(),
                    signal: WireSignal::Gpio,
                    address: None,
                }],
            ),
        );
        assert!(catalog.validate_references().is_err());
    }
}

#[cfg(test)]
mod osd_items_tests {
    use super::*;

    #[test]
    fn bundles_x70_scene_sprites_and_disp_custom_selectors() {
        let catalog = ReferenceCatalog::bundled().unwrap();
        let osd_items = catalog.osd_items("x70-110").unwrap();
        assert_eq!(osd_items.source.row_bytes, 28);
        assert_eq!(osd_items.source.row_count, 508);
        assert_eq!(osd_items.source.canvas_packet_bytes, 92);
        assert_eq!(osd_items.scene_variants.len(), 40);
        assert_eq!(osd_items.sprite_records.len(), 6_190);
        assert_eq!(osd_items.disp_custom_selectors.len(), 24);
    }
}

#[cfg(test)]
mod stock_artwork_colors_tests {
    use super::*;

    #[test]
    fn bundles_x70_palette_and_artwork_places() {
        let catalog = ReferenceCatalog::bundled().unwrap();
        let colors = catalog.stock_artwork_colors("x70-110").unwrap();
        assert_eq!(colors["palette"].as_array().unwrap().len(), 170);
        assert_eq!(colors["places"].as_array().unwrap().len(), 3);
        assert_eq!(colors["places"][0]["name"], "q_tile_value");
    }
}
