//! CPU graph assembly from resolved SoC and body facts.
//!
//! This module contains no camera firmware execution policy. Address maps,
//! processor reset state, decoder selections, peripherals, and RAM capacity
//! are read from the selected catalog identities.

use fujimod_catalog::reference::{
    AddressMapping, DecoderSelection, MemoryRegion, ProcessorArchitecture, ProcessorCore,
    ProcessorModel, ProcessorRegister, RegionSize, ResolvedSelection, Soc,
};
use fujimod_catalog_configuration::{RunCpuBackend, RunInstructionRate};
use fujimod_emulator::board::{factory, memory::BusMapping};
use fujimod_emulator_cpu::{Model, Register, arm};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Caller-supplied reset state for one processor in the selected SoC graph.
pub struct ProcessorStart {
    pub processor_id: String,
    pub released: bool,
    /// A released secondary that waits in WFI at its start state until a GIC SGI is
    /// pending for it (assumed boot-ROM wait); false for every other start.
    pub parked_until_sgi: bool,
    pub registers: Vec<(Register, u64)>,
}

fn core_index(soc: &Soc) -> Result<BTreeMap<&str, usize>, String> {
    let mut indexes = BTreeMap::new();
    for (index, processor) in soc.processors.iter().enumerate() {
        if indexes.insert(processor.id.as_str(), index).is_some() {
            return Err(format!("SoC {} repeats processor {}", soc.id, processor.id));
        }
    }
    Ok(indexes)
}

fn extent(size: RegionSize, dram_bytes: u64, label: &str) -> Result<usize, String> {
    let bytes = match size {
        RegionSize::Bytes { bytes } => bytes,
        RegionSize::BodyDram => dram_bytes,
        RegionSize::BodyDramAfter { bytes } => dram_bytes
            .checked_sub(bytes)
            .ok_or_else(|| format!("{label} starts beyond the body's DRAM"))?,
    };
    usize::try_from(bytes).map_err(|_| format!("{label} extent exceeds host address space"))
}

/// CPU apertures cover each processor's mapping pages; device bus windows retain
/// their register bounds.
fn peripheral_pages(
    processors: &[factory::Processor],
    mappings: Vec<factory::Peripheral>,
) -> Result<Vec<factory::Peripheral>, String> {
    let mut pages = BTreeMap::new();
    for mapping in mappings {
        let page = processors
            .get(mapping.core)
            .ok_or("peripheral mapping names an absent processor")?
            .mapping_granule();
        if mapping.size == 0 || mapping.address % page != mapping.physical % page {
            return Err("peripheral mapping requires a nonempty, page-congruent range".into());
        }
        let start = mapping.address & !(page - 1);
        let physical = mapping.physical & !(page - 1);
        let end = mapping
            .address
            .checked_add(mapping.size as u64)
            .and_then(|end| end.checked_add(page - 1))
            .ok_or("peripheral page range overflows")?
            & !(page - 1);
        physical
            .checked_add(end - start)
            .ok_or("peripheral physical page range overflows")?;
        for address in (start..end).step_by(page as usize) {
            let physical = physical + (address - start);
            if pages
                .insert((mapping.core, address), (physical, page))
                .is_some_and(|(old, _)| old != physical)
            {
                return Err("peripheral page has conflicting physical mappings".into());
            }
        }
    }
    let mut runs: Vec<factory::Peripheral> = Vec::new();
    for ((core, address), (physical, page)) in pages {
        if let Some(last) = runs.last_mut()
            && last.core == core
            && last.address + last.size as u64 == address
            && last.physical + last.size as u64 == physical
        {
            last.size = last
                .size
                .checked_add(page as usize)
                .ok_or("peripheral aperture exceeds host address space")?;
        } else {
            runs.push(factory::Peripheral {
                core,
                address,
                physical,
                size: page as usize,
            });
        }
    }
    Ok(runs)
}

fn register(register: ProcessorRegister) -> Register {
    match register {
        ProcessorRegister::Pc => Register::Pc,
        ProcessorRegister::Sp => Register::Sp,
        ProcessorRegister::Pstate => Register::Pstate,
        ProcessorRegister::Cpsr => Register::Arm32(arm::Register::Cpsr),
    }
}

fn factory_model(
    architecture: ProcessorArchitecture,
    model: ProcessorModel,
) -> Result<Model, String> {
    match (architecture, model) {
        (ProcessorArchitecture::Arm32, ProcessorModel::CortexR5f) => Ok(Model::CortexR5F),
        (ProcessorArchitecture::Arm32, ProcessorModel::CortexA7) => Ok(Model::CortexA7),
        (ProcessorArchitecture::Aarch64, ProcessorModel::CortexA53) => Ok(Model::ArmV8A),
        (ProcessorArchitecture::Aarch64, ProcessorModel::CortexM4) => Ok(Model::CortexM4),
        _ => Err("processor model does not match its SoC architecture".into()),
    }
}

/// The backend a processor of `model` gets when the graph is assembled with `cpu_backend`.
fn processor_backend(model: ProcessorModel, cpu_backend: RunCpuBackend) -> RunCpuBackend {
    if supports_dynarmic(model) {
        cpu_backend
    } else {
        RunCpuBackend::Unicorn
    }
}

/// Whether the SoC's processors, assembled with `cpu_backend`, can run in fixed
/// windows on this host: the graph `assemble_with_starts` builds answers
/// `factory::Graph::supports_parallel_windows` the same way.
pub fn supports_parallel_windows(
    selection: &ResolvedSelection,
    cpu_backend: RunCpuBackend,
) -> Result<bool, String> {
    let soc = &selection.soc;
    let processors = soc
        .processors
        .iter()
        .map(|processor| {
            Ok((
                factory_model(soc.architecture.clone(), processor.model)?,
                processor_backend(processor.model, cpu_backend),
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(factory::windows_supported(processors))
}

fn supports_dynarmic(model: ProcessorModel) -> bool {
    matches!(
        model,
        ProcessorModel::CortexA7 | ProcessorModel::CortexR5f | ProcessorModel::CortexM4
    )
}

fn build_processor(
    processor: &ProcessorCore,
    registers: &[(Register, u64)],
    released: bool,
    parked_until_sgi: bool,
    mprofile: Option<fujimod_emulator::board::mprofile::Config>,
    architecture: ProcessorArchitecture,
    cpu_backend: RunCpuBackend,
) -> Result<factory::Processor, String> {
    let model = factory_model(architecture, processor.model)?;
    let rprofile = processor
        .rprofile
        .as_ref()
        .map(|state| {
            use fujimod_emulator_cpu::armv7r::tcm::{BankOptions, Options as TcmOptions};
            use fujimod_emulator_cpu_unicorn::rprofile::core::Options;
            let bank = |state: fujimod_catalog::reference::TcmState| {
                Ok::<_, String>(BankOptions {
                    bytes: usize::try_from(state.bytes)
                        .map_err(|_| "TCM extent exceeds host address space")?,
                    reset: u32::try_from(state.reset_address)
                        .map_err(|_| "TCM reset address exceeds the R-profile register width")?,
                })
            };
            Ok::<_, String>(Options {
                cp14_identity: state.cp14_identity,
                tcm: TcmOptions {
                    btcm: bank(state.btcm)?,
                    atcm: bank(state.atcm)?,
                },
                data_cache: state.data_cache.map(|cache| {
                    fujimod_emulator_cpu_unicorn::rprofile::data_cache::Options {
                        line_bytes: cache.line_bytes,
                        sets: cache.sets,
                        ways: cache.ways,
                        checked: Vec::new(),
                        timing: None,
                    }
                }),
                ..Default::default()
            })
        })
        .transpose()?;
    Ok(factory::Processor {
        model,
        cpu_backend: processor_backend(processor.model, cpu_backend),
        registers: registers.to_vec(),
        released,
        parked_until_sgi,
        mprofile,
        rprofile,
    })
}

fn memory_region(region: &MemoryRegion, dram_bytes: u64) -> Result<factory::Ram, String> {
    Ok(factory::Ram {
        base: region.base,
        size: extent(
            region.size,
            dram_bytes,
            &format!("memory region {}", region.id),
        )?,
    })
}

fn address_mapping(
    mapping: &AddressMapping,
    cores: &BTreeMap<&str, usize>,
    dram_bytes: u64,
) -> Result<factory::MemoryMap, String> {
    Ok(factory::MemoryMap {
        core: *cores.get(mapping.core.as_str()).ok_or_else(|| {
            format!(
                "address mapping {} names absent core {}",
                mapping.id, mapping.core
            )
        })?,
        address: mapping.address,
        physical: mapping.physical,
        size: extent(
            mapping.size,
            dram_bytes,
            &format!("address mapping {}", mapping.id),
        )?,
        permissions: u32::from(mapping.permissions),
    })
}

fn decoder_selection(
    selection: &DecoderSelection,
    mappings: &BTreeMap<&str, factory::MemoryMap>,
    dma: &BTreeMap<&str, BusMapping>,
    decoder_id: &str,
) -> Result<fujimod_emulator::board::decoder::Choice, String> {
    let processors = selection
        .processors
        .iter()
        .map(|id| {
            mappings.get(id.as_str()).cloned().ok_or_else(|| {
                format!("decoder {decoder_id} refers to absent address mapping {id}")
            })
        })
        .collect::<Result<_, _>>()?;
    let dma = selection
        .dma_mappings
        .iter()
        .map(|id| {
            dma.get(id.as_str())
                .copied()
                .ok_or_else(|| format!("decoder {decoder_id} refers to absent DMA mapping {id}"))
        })
        .collect::<Result<_, _>>()?;
    Ok(fujimod_emulator::board::decoder::Choice { processors, dma })
}

/// Sort `ranges` and merge those that overlap or touch, dropping empty ones.
///
/// A firmware target may declare one region twice or list adjacent regions;
/// the data-cache model wants disjoint `[begin, end)` ranges.
pub fn merge_ranges(ranges: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut sorted: Vec<(u64, u64)> = ranges.iter().copied().filter(|r| r.0 < r.1).collect();
    sorted.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(sorted.len());
    for (begin, end) in sorted {
        match merged.last_mut() {
            Some(last) if begin <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((begin, end)),
        }
    }
    merged
}

/// Make every processor's data-cache model follow `ranges`, physical
/// `[begin, end)` byte ranges, so a stale or dirty line exposed through the
/// uncached alias of that memory is refused instead of passing silently.
///
/// The caches are built with an empty checked list, which checks nothing:
/// following every load and store to RAM costs a slow-path callback each, so a
/// run names the memory it wants checked. An empty `ranges` leaves the graph as
/// it is. A graph whose processors have no data-cache model is refused, so a
/// requested check can never silently be a no-op. The check needs the Unicorn
/// backend; Dynarmic cannot model it and the board build says so.
pub fn check_data_cache(graph: &mut factory::Graph, ranges: &[(u64, u64)]) -> Result<(), String> {
    if ranges.is_empty() {
        return Ok(());
    }
    if let Some(&(begin, end)) = ranges
        .iter()
        .find(|&&(begin, end)| begin >= end || end > 1 << 32)
    {
        return Err(format!(
            "invalid checked data-cache range {begin:#x}..{end:#x}"
        ));
    }
    let merged = merge_ranges(ranges);
    let mut checked = 0;
    for processor in &mut graph.processors {
        if let Some(cache) = processor
            .rprofile
            .as_mut()
            .and_then(|rprofile| rprofile.data_cache.as_mut())
        {
            cache.checked = merged.clone();
            checked += 1;
        }
    }
    if checked == 0 {
        return Err(
            "a data-cache check was requested, but no processor of this board has a \
                    data-cache model"
                .into(),
        );
    }
    Ok(())
}

/// Charge every processor's data-cache fills and write-backs to its virtual
/// time, at the cycles its catalog record declares. The caches then follow
/// every access to RAM, a slow-path callback per load and store, so a run
/// asks for it. A graph whose processors have no data-cache model, or whose
/// catalog record declares no timing, is refused. The model needs the
/// Unicorn backend; Dynarmic cannot run it and the board build says so.
pub fn time_data_cache(
    graph: &mut factory::Graph,
    selection: &ResolvedSelection,
) -> Result<(), String> {
    let mut timed = 0;
    for (index, processor) in graph.processors.iter_mut().enumerate() {
        let Some(cache) = processor
            .rprofile
            .as_mut()
            .and_then(|rprofile| rprofile.data_cache.as_mut())
        else {
            continue;
        };
        let timing = selection
            .soc
            .processors
            .get(index)
            .and_then(|processor| processor.rprofile)
            .and_then(|profile| profile.data_cache)
            .and_then(|cache| cache.timing)
            .ok_or_else(|| {
                format!(
                    "processor {index}'s catalog record declares no data-cache timing \
                     to charge"
                )
            })?;
        cache.timing = Some(fujimod_emulator_cpu_unicorn::rprofile::data_cache::Timing {
            fill_cycles: timing.fill_cycles,
            write_back_cycles: timing.write_back_cycles,
        });
        timed += 1;
    }
    if timed == 0 {
        return Err(
            "data-cache timing was requested, but no processor of this board has a \
             data-cache model"
                .into(),
        );
    }
    Ok(())
}

/// Construct and validate the processor/address graph for one resolved body.
pub fn assemble(
    selection: &ResolvedSelection,
    dram_address_space_limit_bytes: u64,
    rate: RunInstructionRate,
    board_ticks_per_second: Option<u64>,
    cpu_backend: RunCpuBackend,
) -> Result<factory::Graph, String> {
    assemble_with_starts(
        selection,
        dram_address_space_limit_bytes,
        rate,
        board_ticks_per_second,
        cpu_backend,
        &[],
    )
}

/// Construct the checked catalog memory/peripheral graph with caller-owned
/// processor reset state. A processor's declared state supplies what the
/// caller leaves out; a core with neither is refused.
pub fn assemble_with_starts(
    selection: &ResolvedSelection,
    dram_address_space_limit_bytes: u64,
    rate: RunInstructionRate,
    board_ticks_per_second: Option<u64>,
    cpu_backend: RunCpuBackend,
    starts: &[ProcessorStart],
) -> Result<factory::Graph, String> {
    let soc = &selection.soc;
    let body = &selection.body;
    if cpu_backend == RunCpuBackend::Dynarmic
        && !soc.processors.iter().any(|p| supports_dynarmic(p.model))
    {
        return Err(
            "cpu_backend=dynarmic requires a Cortex-A7, Cortex-R5F, or Cortex-M4 processor".into(),
        );
    }
    if dram_address_space_limit_bytes == 0 || !dram_address_space_limit_bytes.is_multiple_of(4096) {
        return Err("DRAM address-space limit must be positive and page-aligned".into());
    }
    if body.soc_id != soc.id {
        return Err("resolved body and SoC identities differ".into());
    }
    let cores = core_index(soc)?;
    let mut start_by_id = BTreeMap::new();
    for start in starts {
        if start_by_id
            .insert(start.processor_id.as_str(), start)
            .is_some()
        {
            return Err(format!(
                "caller repeats reset state for processor {}",
                start.processor_id
            ));
        }
        if !soc
            .processors
            .iter()
            .any(|processor| processor.id == start.processor_id)
        {
            return Err(format!(
                "caller reset state names absent processor {}",
                start.processor_id
            ));
        }
    }
    let processors: Vec<factory::Processor> = soc
        .processors
        .iter()
        .map(|processor| {
            let start = start_by_id.get(processor.id.as_str()).copied();
            let registers = if let Some(start) = start {
                start.registers.clone()
            } else {
                processor
                    .registers
                    .iter()
                    .map(|item| (register(item.register), item.value))
                    .collect::<Vec<_>>()
            };
            let mprofile = if processor.model == ProcessorModel::CortexM4 {
                let profile = processor.mprofile.as_ref().ok_or_else(|| {
                    format!(
                        "SoC {} has no M-profile state for core {}",
                        soc.id, processor.id
                    )
                })?;
                let clock_id = processor.clock_id.as_ref().ok_or_else(|| {
                    format!("SoC {} has no clock for processor {}", soc.id, processor.id)
                })?;
                let clock_hz = soc
                    .clocks
                    .iter()
                    .find(|clock| clock.id == *clock_id)
                    .and_then(|clock| clock.frequency_hz)
                    .ok_or_else(|| {
                        format!("SoC {} has no frequency for clock {clock_id}", soc.id)
                    })?;
                Some(fujimod_emulator::board::mprofile::Config {
                    clock_hz,
                    board_ticks_per_second: board_ticks_per_second
                        .ok_or("M-profile processor requires a run timebase")?,
                    vector_base: u32::try_from(profile.vector_base)
                        .map_err(|_| "M-profile vector base exceeds 32 bits")?,
                })
            } else {
                None
            };
            build_processor(
                processor,
                &registers,
                start
                    .map(|state| state.released)
                    .or(processor.released)
                    .ok_or_else(|| {
                        format!(
                            "SoC {} does not declare the reset-release state for core {}",
                            soc.id, processor.id
                        )
                    })?,
                start.is_some_and(|state| state.parked_until_sgi),
                mprofile,
                soc.architecture.clone(),
                cpu_backend,
            )
        })
        .collect::<Result<_, _>>()?;
    let ram = soc
        .memory_regions
        .iter()
        .map(|region| memory_region(region, dram_address_space_limit_bytes))
        .collect::<Result<_, _>>()?;
    let mapping_by_id = soc
        .mappings
        .iter()
        .map(|mapping| {
            Ok::<_, String>((
                mapping.id.as_str(),
                address_mapping(mapping, &cores, dram_address_space_limit_bytes)?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let mut decoder_mappings = BTreeSet::new();
    let mut initial_mappings = BTreeSet::new();
    let mut decoder_dma = BTreeSet::new();
    let mut initial_dma = BTreeSet::new();
    for decoder in &soc.decoders {
        initial_mappings.extend(decoder.initial.processors.iter().map(String::as_str));
        decoder_mappings.extend(decoder.initial.processors.iter().map(String::as_str));
        initial_dma.extend(decoder.initial.dma_mappings.iter().map(String::as_str));
        decoder_dma.extend(decoder.initial.dma_mappings.iter().map(String::as_str));
        for choice in &decoder.choices {
            decoder_mappings.extend(choice.selection.processors.iter().map(String::as_str));
            decoder_dma.extend(choice.selection.dma_mappings.iter().map(String::as_str));
        }
    }
    let mappings = mapping_by_id
        .iter()
        .filter_map(|(id, mapping)| {
            (!decoder_mappings.contains(id) || initial_mappings.contains(id))
                .then_some(mapping.clone())
        })
        .collect();
    let dma_by_id = soc
        .dma_mappings
        .iter()
        .map(|mapping| {
            Ok::<_, String>((
                mapping.id.as_str(),
                BusMapping {
                    address: mapping.address,
                    physical: mapping.physical,
                    size: extent(
                        mapping.size,
                        dram_address_space_limit_bytes,
                        &format!("DMA mapping {}", mapping.id),
                    )?,
                    permissions: u32::from(mapping.permissions),
                },
            ))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let dma_mappings = dma_by_id
        .iter()
        .filter_map(|(id, mapping)| {
            (!decoder_dma.contains(id) || initial_dma.contains(id)).then_some(*mapping)
        })
        .collect();
    let decoders = soc
        .decoders
        .iter()
        .map(|decoder| {
            let initial =
                decoder_selection(&decoder.initial, &mapping_by_id, &dma_by_id, &decoder.id)?;
            let mut choices = decoder
                .choices
                .iter()
                .map(|choice| {
                    decoder_selection(&choice.selection, &mapping_by_id, &dma_by_id, &decoder.id)
                })
                .collect::<Result<Vec<_>, _>>()?;
            // Control bindings index the declared choices. Reuse a listed reset
            // state, or append an unlisted one without shifting those indexes.
            let initial_index = decoder
                .choices
                .iter()
                .position(|choice| choice.selection == decoder.initial)
                .unwrap_or_else(|| {
                    let index = choices.len();
                    choices.push(initial);
                    index
                });
            Ok::<_, String>(fujimod_emulator::board::decoder::Decoder {
                initial: initial_index,
                choices,
            })
        })
        .collect::<Result<_, _>>()?;
    let mut peripherals = Vec::new();
    for block in &soc.blocks {
        for view in &block.views {
            let core = *cores.get(view.core.as_str()).ok_or_else(|| {
                format!("block {} view names absent core {}", block.id, view.core)
            })?;
            let offset = view.offset.unwrap_or(0);
            if offset >= block.size {
                return Err(format!("block {} view offset exceeds the block", block.id));
            }
            peripherals.push(factory::Peripheral {
                core,
                address: view.address,
                physical: block
                    .base
                    .checked_add(offset)
                    .ok_or("block view physical address overflows")?,
                size: usize::try_from(block.size - offset)
                    .map_err(|_| format!("block {} exceeds host address space", block.id))?,
            });
        }
    }
    let (numerator, denominator) = (rate.numerator, rate.denominator);
    if let Some(drains) = body
        .hardware
        .as_ref()
        .map(|hardware| hardware.bus_drain.as_slice())
    {
        for drain in drains {
            for id in &drain.processor_ids {
                let core = *cores
                    .get(id.as_str())
                    .ok_or_else(|| format!("bus drain names absent core {id}"))?;
                peripherals.push(factory::Peripheral {
                    core,
                    address: drain.address,
                    physical: drain.address,
                    size: 4,
                });
            }
        }
    }
    let peripherals = peripheral_pages(&processors, peripherals)?;
    let graph = factory::Graph {
        processors,
        ram,
        dma_mappings,
        decoders,
        mappings,
        peripherals,
        instructions_per_tick: fujimod_emulator_cpu::timeline::Ratio::new(numerator, denominator)?,
    };
    graph.validate()?;
    Ok(graph)
}

fn processor_model(model: Model) -> &'static str {
    match model {
        Model::CortexR5F => "cortex-r5f",
        Model::CortexA7 => "cortex-a7",
        Model::CortexM4 => "cortex-m4",
        Model::ArmV8A => "armv8a",
    }
}

/// Indexed registers keep their index as data, as `arm::Register` deserializes them.
fn arm_register(register: arm::Register) -> Value {
    match register {
        arm::Register::R(index) => json!({"R": index}),
        arm::Register::D(index) => json!({"D": index}),
        arm::Register::Q(index) => json!({"Q": index}),
        arm::Register::S(index) => json!({"S": index}),
        named => json!(format!("{named:?}")),
    }
}

fn processor_register(register: Register) -> Value {
    match register {
        Register::Diagnostic(value) => json!({"Diagnostic": format!("{value:?}")}),
        Register::Arm32(value) => json!({"Arm32": arm_register(value)}),
        Register::X(value) => json!({"X": value}),
        Register::Pc => json!("Pc"),
        Register::Sp => json!("Sp"),
        Register::SpEl3 => json!("SpEl3"),
        Register::Pstate => json!("Pstate"),
        Register::Fpcr => json!("Fpcr"),
        Register::Fpsr => json!("Fpsr"),
        Register::V(value) => json!({"V": value}),
        Register::Arm64System(value) => json!({
            "Arm64System": {
                "op0": value.op0,
                "op1": value.op1,
                "crn": value.crn,
                "crm": value.crm,
                "op2": value.op2,
            }
        }),
    }
}

fn memory_map(map: &factory::MemoryMap) -> Value {
    json!({
        "core": map.core,
        "address": map.address,
        "physical": map.physical,
        "size": map.size,
        "permissions": map.permissions,
    })
}

fn dma_map(map: &BusMapping) -> Value {
    json!({
        "address": map.address,
        "physical": map.physical,
        "size": map.size,
        "permissions": map.permissions,
    })
}

/// Serialize the validated processor graph in the same closed shape accepted
/// by `factory::Graph` deserialization for native callers.
pub fn value(
    selection: &ResolvedSelection,
    graph: &factory::Graph,
    rate: RunInstructionRate,
) -> Value {
    let processors = graph
        .processors
        .iter()
        .enumerate()
        .map(|(index, processor)| {
            let rprofile = selection.soc.processors[index].rprofile.map(|profile| {
                json!({
                    "cp14_identity": profile.cp14_identity,
                    "tcm": {
                        "btcm": {
                            "bytes": profile.btcm.bytes,
                            "reset": profile.btcm.reset_address,
                        },
                        "atcm": {
                            "bytes": profile.atcm.bytes,
                            "reset": profile.atcm.reset_address,
                        },
                    },
                })
            });
            let mut rprofile = rprofile;
            // The checked ranges and timing are run input, not catalog data:
            // a board rebuilt from this value must keep following them.
            if let Some(cache) = processor
                .rprofile
                .as_ref()
                .and_then(|state| state.data_cache.as_ref())
                .filter(|cache| !cache.checked.is_empty() || cache.timing.is_some())
                && let Some(profile) = rprofile.as_mut()
            {
                profile["data_cache"] = json!({
                    "line_bytes": cache.line_bytes,
                    "sets": cache.sets,
                    "ways": cache.ways,
                    "checked": cache.checked,
                    "timing": cache.timing,
                });
            }
            let mut value = json!({
                "model": processor_model(processor.model),
                "released": processor.released,
                "registers": processor.registers.iter().map(|(register, value)| {
                    json!([processor_register(*register), value])
                }).collect::<Vec<_>>(),
                "mprofile": processor.mprofile.map(|profile| json!({
                    "clock_hz": profile.clock_hz,
                    "board_ticks_per_second": profile.board_ticks_per_second,
                    "vector_base": profile.vector_base,
                })),
                "rprofile": rprofile,
            });
            if processor.cpu_backend != RunCpuBackend::Unicorn {
                value["cpu_backend"] = json!(processor.cpu_backend);
            }
            value
        })
        .collect::<Vec<_>>();
    let decoders = graph
        .decoders
        .iter()
        .map(|decoder| {
            json!({
                "initial": decoder.initial,
                "choices": decoder.choices.iter().map(|choice| {
                    json!({
                        "processors": choice.processors.iter().map(memory_map).collect::<Vec<_>>(),
                        "dma": choice.dma.iter().map(dma_map).collect::<Vec<_>>(),
                    })
                }).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    json!({
        "processors": processors,
        "ram": graph.ram.iter().map(|ram| json!({"base":ram.base,"size":ram.size})).collect::<Vec<_>>(),
        "dma_mappings": graph.dma_mappings.iter().map(dma_map).collect::<Vec<_>>(),
        "decoders": decoders,
        "mappings": graph.mappings.iter().map(memory_map).collect::<Vec<_>>(),
        "peripherals": graph.peripherals.iter().map(|peripheral| json!({
            "core": peripheral.core,
            "address": peripheral.address,
            "physical": peripheral.physical,
            "size": peripheral.size,
        })).collect::<Vec<_>>(),
        "instructions_per_tick": [rate.numerator, rate.denominator],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_catalog::reference::{
        AddressDecoder, Body, DecoderChoice, Firmware, MemoryKind, RProfileState, SocReset,
        TcmState,
    };

    #[test]
    fn a_dram_extent_after_a_leading_page_follows_the_body() {
        let after = RegionSize::BodyDramAfter { bytes: 0x4000 };
        assert_eq!(extent(after, 0x2000_0000, "view").unwrap(), 0x1fff_c000);
        assert_eq!(extent(after, 0x3fff_0000, "view").unwrap(), 0x3ffe_c000);
        assert_eq!(extent(after, 0x4000, "view").unwrap(), 0);
        assert!(
            extent(after, 0x3fff, "view")
                .unwrap_err()
                .contains("beyond the body's DRAM")
        );
    }

    #[test]
    fn peripheral_pages_merge_shared_pages_and_preserve_aliases() {
        let mapping = |core, address, physical, size| factory::Peripheral {
            core,
            address,
            physical,
            size,
        };
        let processor = |model| factory::Processor {
            cpu_backend: RunCpuBackend::Unicorn,
            model,
            registers: vec![],
            released: true,
            parked_until_sgi: false,
            mprofile: None,
            rprofile: None,
        };
        let processors = [
            processor(Model::CortexR5F),
            processor(Model::CortexR5F),
            processor(Model::ArmV8A),
        ];
        let pages = peripheral_pages(
            &processors,
            vec![
                mapping(0, 0x1020, 0x8020, 0x20),
                mapping(0, 0x1080, 0x8080, 0x1000),
                mapping(1, 0x5020, 0x8020, 0x20),
                mapping(2, 0x5020, 0x9020, 0x20),
            ],
        )
        .unwrap();
        assert_eq!(pages.len(), 3);
        assert_eq!(
            (
                pages[0].core,
                pages[0].address,
                pages[0].physical,
                pages[0].size
            ),
            (0, 0x1000, 0x8000, 0x2000)
        );
        assert_eq!(
            (
                pages[1].core,
                pages[1].address,
                pages[1].physical,
                pages[1].size
            ),
            (1, 0x5000, 0x8000, 0x1000)
        );
        assert_eq!(
            (
                pages[2].core,
                pages[2].address,
                pages[2].physical,
                pages[2].size
            ),
            (2, 0x4000, 0x8000, 0x4000)
        );
        // The 4 KiB-congruent alias is not congruent within a 16 KiB page.
        assert!(peripheral_pages(&processors, vec![mapping(2, 0x5020, 0x8020, 0x20)]).is_err());
        assert!(peripheral_pages(&processors, vec![mapping(3, 0x1000, 0x8000, 0x20)]).is_err());
        assert!(peripheral_pages(&processors, vec![mapping(0, 0x1020, 0x8030, 0x20)]).is_err());
        assert!(
            peripheral_pages(
                &processors,
                vec![
                    mapping(0, 0x1000, 0x8000, 0x20),
                    mapping(0, 0x1020, 0x9020, 0x20)
                ]
            )
            .is_err()
        );
        assert!(
            peripheral_pages(&processors, vec![mapping(0, u64::MAX - 15, 0x8ff0, 0x20)]).is_err()
        );
    }

    fn r5(id: &str) -> ProcessorCore {
        ProcessorCore {
            id: id.into(),
            model: ProcessorModel::CortexR5f,
            released: Some(true),
            registers: vec![],
            clock_id: None,
            mprofile: None,
            rprofile: Some(RProfileState {
                cp14_identity: 0,
                atcm: TcmState {
                    bytes: 0,
                    reset_address: 0,
                },
                btcm: TcmState {
                    bytes: 0,
                    reset_address: 0,
                },
                data_cache: None,
            }),
            aprofile: None,
            evidence: vec![],
        }
    }

    #[test]
    fn ranges_are_sorted_merged_and_emptied_of_nothing() {
        assert_eq!(merge_ranges(&[]), vec![]);
        // One region declared twice, adjacent regions and a contained one.
        assert_eq!(
            merge_ranges(&[
                (0x200, 0x300),
                (0x100, 0x200),
                (0x100, 0x200),
                (0x120, 0x180),
                (0x400, 0x400),
                (0x500, 0x600),
            ]),
            vec![(0x100, 0x300), (0x500, 0x600)]
        );
    }

    fn x70_graph() -> factory::Graph {
        let selection = fujimod_catalog::ReferenceCatalog::bundled()
            .unwrap()
            .resolve("x70", "x70-110")
            .unwrap();
        assemble(
            &selection,
            selection.body.dram_bytes.unwrap(),
            RunInstructionRate {
                numerator: 24,
                denominator: 1,
            },
            None,
            RunCpuBackend::Unicorn,
        )
        .unwrap()
    }

    fn checked(graph: &factory::Graph) -> Vec<Vec<(u64, u64)>> {
        graph
            .processors
            .iter()
            .map(|processor| {
                processor
                    .rprofile
                    .as_ref()
                    .and_then(|rprofile| rprofile.data_cache.as_ref())
                    .map(|cache| cache.checked.clone())
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn the_catalog_graph_checks_nothing_until_asked() {
        let mut graph = x70_graph();
        assert_eq!(checked(&graph), vec![vec![], vec![]]);
        check_data_cache(&mut graph, &[]).unwrap();
        assert_eq!(checked(&graph), vec![vec![], vec![]]);
    }

    #[test]
    fn every_core_follows_the_merged_ranges() {
        let mut graph = x70_graph();
        // The X-E2 targets declare a region twice; the spill regions touch no one.
        check_data_cache(
            &mut graph,
            &[
                (0x1f4_0000, 0x1f4_0000 + 0xc_0000),
                (0x39_0000, 0x39_0000 + 0x27_0000),
                (0x39_0000, 0x39_0000 + 0x27_0000),
            ],
        )
        .unwrap();
        let expected = vec![(0x39_0000, 0x60_0000), (0x1f4_0000, 0x200_0000)];
        assert_eq!(checked(&graph), vec![expected.clone(), expected]);
    }

    #[test]
    fn invalid_ranges_are_refused_and_change_nothing() {
        for bad in [(0x100, 0x100), (0x200, 0x100), (0, (1 << 32) + 1)] {
            let mut graph = x70_graph();
            let error = check_data_cache(&mut graph, &[(0x10, 0x20), bad]).unwrap_err();
            assert!(
                error.contains("invalid checked data-cache range"),
                "{error}"
            );
            assert_eq!(checked(&graph), vec![vec![], vec![]]);
        }
    }

    #[test]
    fn a_board_without_a_data_cache_model_refuses_the_check() {
        let mut graph = x70_graph();
        for processor in &mut graph.processors {
            processor.rprofile = None;
        }
        let error = check_data_cache(&mut graph, &[(0x10, 0x20)]).unwrap_err();
        assert!(
            error.contains("no processor of this board has a data-cache model"),
            "{error}"
        );
    }

    #[test]
    fn decoder_selectors_resolve_address_mapping_ids_not_core_ids() {
        let soc = Soc {
            schema_uri: fujimod_catalog::reference::SOC_SCHEMA_URI.into(),
            schema: 1,
            id: "test-soc".into(),
            architecture: ProcessorArchitecture::Arm32,
            processors: vec![r5("core0")],
            memory_regions: vec![MemoryRegion {
                id: "ram".into(),
                base: 0x2000_0000,
                size: RegionSize::Bytes { bytes: 0x2000 },
                kind: MemoryKind::Dram,
                power_on_ram_fill: None,
                consumers: vec![],
            }],
            blocks: vec![],
            clocks: vec![],
            hardware: None,
            mappings: vec![
                AddressMapping {
                    id: "default-window".into(),
                    core: "core0".into(),
                    address: 0,
                    physical: 0x2000_0000,
                    size: RegionSize::Bytes { bytes: 0x1000 },
                    permissions: 7,
                },
                AddressMapping {
                    id: "alternate-window".into(),
                    core: "core0".into(),
                    address: 0,
                    physical: 0x2000_1000,
                    size: RegionSize::Bytes { bytes: 0x1000 },
                    permissions: 7,
                },
            ],
            dma_mappings: vec![
                fujimod_catalog::reference::DmaMapping {
                    id: "default-dma".into(),
                    address: 0,
                    physical: 0x2000_0000,
                    size: RegionSize::Bytes { bytes: 0x1000 },
                    permissions: 3,
                },
                fujimod_catalog::reference::DmaMapping {
                    id: "alternate-dma".into(),
                    address: 0,
                    physical: 0x2000_1000,
                    size: RegionSize::Bytes { bytes: 0x1000 },
                    permissions: 3,
                },
            ],
            decoders: vec![AddressDecoder {
                id: "boot-window".into(),
                initial: DecoderSelection {
                    processors: vec!["default-window".into()],
                    dma_mappings: vec!["default-dma".into()],
                },
                choices: vec![DecoderChoice {
                    id: "alternate".into(),
                    selection: DecoderSelection {
                        processors: vec!["alternate-window".into()],
                        dma_mappings: vec!["alternate-dma".into()],
                    },
                }],
            }],
            reset: SocReset {
                release: None,
                coprocessor_writes: vec![],
            },
        };
        let body = Body {
            schema_uri: fujimod_catalog::reference::BODY_SCHEMA_URI.into(),
            schema: 1,
            id: "test-body".into(),
            soc_id: "test-soc".into(),
            dram_bytes: Some(0x2000),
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
            absent_blocks: vec![],
            wiring: vec![],
        };
        let selection = ResolvedSelection {
            soc,
            body,
            firmware: Firmware {
                schema_uri: fujimod_catalog::reference::FIRMWARE_SCHEMA_URI.into(),
                schema: 1,
                id: "test-firmware".into(),
                body_id: "test-body".into(),
                version: "test".into(),
                start: None,
                dram_address_space: None,
                update: None,
                boot_rom: None,
                installation: None,
                generated_facts: None,
                layouts: None,
                reset_release: None,
            },
            parts: vec![],
            physical_controls: None,
            control_ids: None,
            first_start: None,
            ui_scene_names: None,
            rec_readiness: None,
            application_startup: None,
            ui_setting_names: None,
            ui_event_codes: None,
            bulk: None,
            execution: None,
            restart: None,
            card_files: None,
            settings: None,
            flash: None,
            state: None,
        };
        let graph = assemble(
            &selection,
            0x2000,
            RunInstructionRate {
                numerator: 24,
                denominator: 1,
            },
            None,
            RunCpuBackend::Unicorn,
        )
        .unwrap();
        assert_eq!(graph.mappings.len(), 1);
        assert_eq!(graph.mappings[0].physical, 0x2000_0000);
        assert_eq!(graph.dma_mappings.len(), 1);
        assert_eq!(graph.decoders.len(), 1);
        assert_eq!(graph.decoders[0].initial, 1);
        assert_eq!(graph.decoders[0].choices.len(), 2);
        assert_eq!(
            graph.decoders[0].choices[0].processors[0].physical,
            0x2000_1000
        );
        assert_eq!(graph.decoders[0].choices[0].dma[0].physical, 0x2000_1000);
    }

    #[test]
    fn listed_reset_selection_preserves_rom_and_ram_handoff_indexes() {
        let mut selection = fujimod_catalog::ReferenceCatalog::bundled()
            .unwrap()
            .resolve("x70", "x70-110")
            .unwrap();
        let rate = RunInstructionRate {
            numerator: 24,
            denominator: 1,
        };
        let graph = assemble(
            &selection,
            selection.body.dram_bytes.unwrap(),
            rate,
            None,
            RunCpuBackend::Unicorn,
        )
        .unwrap();
        let decoder = &graph.decoders[0];
        assert_eq!(decoder.initial, 0);
        assert_eq!(decoder.choices.len(), 2);
        assert_eq!(decoder.choices[0].processors[0].physical, 0x8000_0000);
        assert_eq!(decoder.choices[1].processors[0].physical, 0);
        assert_eq!(decoder.choices[1].dma[0].physical, 0);

        selection.soc.decoders[0].initial = selection.soc.decoders[0].choices[1].selection.clone();
        let graph = assemble(
            &selection,
            selection.body.dram_bytes.unwrap(),
            rate,
            None,
            RunCpuBackend::Unicorn,
        )
        .unwrap();
        let decoder = &graph.decoders[0];
        assert_eq!(decoder.initial, 1);
        assert_eq!(decoder.choices.len(), 2);
        assert_eq!(decoder.choices[0].processors[0].physical, 0x8000_0000);
        assert_eq!(decoder.choices[1].processors[0].physical, 0);
    }

    #[test]
    fn xp5_selects_dynarmic_for_the_m4_companion() {
        let selection = fujimod_catalog::ReferenceCatalog::bundled()
            .unwrap()
            .resolve("xt5", "xt5-431")
            .unwrap();
        for processor in &selection.soc.processors {
            let core = build_processor(
                processor,
                &[],
                false,
                false,
                None,
                selection.soc.architecture.clone(),
                RunCpuBackend::Dynarmic,
            )
            .unwrap();
            let expected = match core.model {
                Model::CortexM4 => RunCpuBackend::Dynarmic,
                Model::ArmV8A => RunCpuBackend::Unicorn,
                model => panic!("unexpected XP5 processor model: {model:?}"),
            };
            assert_eq!(core.cpu_backend, expected, "{}", processor.id);
        }
    }

    #[test]
    fn xp5_bodies_map_their_own_bus_drain_on_the_declared_cores() {
        let rate = RunInstructionRate {
            numerator: 24,
            denominator: 1,
        };
        for (body, firmware, drain, limit) in [
            ("x100vi", "x100vi-131", 0x6800_0000u64, 0x6800_0000u64),
            ("xt5", "xt5-431", 0x6000_0000, 0x6000_0000),
        ] {
            let selection = fujimod_catalog::ReferenceCatalog::bundled()
                .unwrap()
                .resolve(body, firmware)
                .unwrap();
            let starts: Vec<ProcessorStart> = selection
                .soc
                .processors
                .iter()
                .map(|processor| ProcessorStart {
                    processor_id: processor.id.clone(),
                    released: processor.id == "core0",
                    parked_until_sgi: false,
                    registers: vec![],
                })
                .collect();
            let graph = assemble_with_starts(
                &selection,
                limit,
                rate,
                Some(1_000_000_000),
                RunCpuBackend::Unicorn,
                &starts,
            )
            .unwrap();
            let other = if drain == 0x6800_0000 {
                0x6000_0000
            } else {
                0x6800_0000
            };
            let cores = |address: u64| {
                graph
                    .peripherals
                    .iter()
                    .filter(|p| (p.physical..p.physical + p.size as u64).contains(&address))
                    .count()
            };
            assert_eq!(cores(drain), 4, "{body}");
            assert_eq!(cores(other), 0, "{body}");
        }
    }

    #[test]
    fn bus_drain_names_only_present_cores() {
        let mut selection = fujimod_catalog::ReferenceCatalog::bundled()
            .unwrap()
            .resolve("xt5", "xt5-431")
            .unwrap();
        selection
            .body
            .hardware
            .as_mut()
            .unwrap()
            .bus_drain
            .first_mut()
            .unwrap()
            .processor_ids = vec!["core9".into()];
        let rate = RunInstructionRate {
            numerator: 24,
            denominator: 1,
        };
        let starts: Vec<ProcessorStart> = selection
            .soc
            .processors
            .iter()
            .map(|processor| ProcessorStart {
                processor_id: processor.id.clone(),
                released: false,
                parked_until_sgi: false,
                registers: vec![],
            })
            .collect();
        let error = assemble_with_starts(
            &selection,
            0x4000_0000,
            rate,
            Some(1_000_000_000),
            RunCpuBackend::Unicorn,
            &starts,
        )
        .err()
        .unwrap();
        assert!(error.contains("core9"), "{error}");
    }
}
