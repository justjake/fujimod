//! EL3 startup on Unicorn before an EL1-only receiving engine.
//!
//! Adapted from justjake/fujimod#1147 (0c00899710, 8de7878216). The Hypervisor
//! engine and Dynarmic A64 run guest EL0 and EL1 only, while a ROM, SD card or
//! setup start enters each A53 at EL3. Such a start runs on Unicorn until every A53 has left
//! EL2/EL3 for the operating system; then the stopped Unicorn session is
//! checkpointed and restored into a receiving session opened from the same
//! inputs. Both sessions build the receiving board's device graph
//! (`Handover::Source`), so everything except the A53 cores restores as saved;
//! the cores travel as backend-neutral ARMv8-A state. A core running the
//! Cortex-A53 reference model refuses, as does a boundary with a live exclusive
//! reservation: the stages run on until none is live. The EL3 firmware left
//! behind is not carried: a later SMC, HVC or return to EL3 stops the
//! receiving run.
use super::handover_cache::{Boundary, Entry, HandoverCache};
use super::{Handover, Startup};
use fujimod_catalog_configuration::{RunEngine, RunStart};
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator::board::{Board, bus::Mode};
use fujimod_emulator_cpu::{
    ExecutionPolicy, Model, Register,
    arm64::checkpoint::{Portable, State},
};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Guest time the EL3 stages may take before the handover gives up.
const STAGE_GUEST_SECONDS: u64 = 120;
/// SCR_EL3 (op0 3, op1 6, CRn 1, CRm 1, op2 0).
const SCR_EL3: u16 = 0xf088;
/// HCR_EL2 (op0 3, op1 4, CRn 1, CRm 1, op2 0).
const HCR_EL2: u16 = 0xe088;
/// SCR_EL3 IRQ, FIQ and EA: exceptions taken to EL3 instead of EL1.
const SCR_EL3_ROUTING: u64 = 0b1110;
/// HCR_EL2 VM, FMO, IMO, AMO, TGE: stage-2 or exception routing to EL2.
const HCR_EL2_TRAPS: u64 = 1 | 0b111 << 3 | 1 << 27;

/// The engine a configuration runs on.
fn engine(configuration: &ResolvedConfiguration) -> RunEngine {
    configuration
        .configuration
        .execution
        .as_ref()
        .map_or(RunEngine::Unicorn, |execution| execution.engine)
}

/// Whether a run of this configuration in `mode` under `policy` starts above
/// EL1 on a board whose A53 cores run EL0 and EL1 only, and so runs its first
/// stages on Unicorn.
pub(crate) fn needed(
    configuration: &ResolvedConfiguration,
    mode: Mode,
    policy: ExecutionPolicy,
) -> Result<bool, String> {
    if !matches!(
        configuration.start,
        RunStart::Rom | RunStart::RomFlash | RunStart::SdCard | RunStart::Setup
    ) {
        return Ok(false);
    }
    // The receiving board decides from the same processor graph.
    let supported = fujimod_emulator_board_graph::supports_parallel_windows(
        &configuration.reference,
        crate::cpu_backend(configuration),
    )?;
    Ok(fujimod_emulator_xp5_board::boot::a53_el1_only(
        engine(configuration),
        mode,
        policy,
        supported,
    ))
}

/// An opened XP5 camera and the boundary its run is measured from.
pub struct Handed {
    pub camera: crate::Camera,
    /// Guest tick and instruction counts at power-on, before any EL3 stages;
    /// `None` when the camera opened directly.
    pub origin: Option<(u64, Vec<u64>)>,
}

/// Open an XP5 start, running its EL3 stages on Unicorn first when it is a
/// start above EL1 on an EL1-only engine. `cache`, when given, saves and reuses the
/// handed-over board under the caller's directory and native build identity.
pub fn open_with_handover(
    configuration: ResolvedConfiguration,
    request: Startup,
    cache: Option<&HandoverCache>,
) -> Result<Handed, String> {
    if !needed(&configuration, request.mode, request.execution_policy)? {
        return Ok(Handed {
            camera: crate::open(configuration, crate::StartupInputs::Xp5(request))?,
            origin: None,
        });
    }
    let (camera, origin, _) = open(&configuration, request, None, cache)?;
    Ok(Handed {
        camera,
        origin: Some(origin),
    })
}

fn exception_level(board: &Board, core: usize) -> Result<u64, String> {
    Ok((board.read_register(core, Register::Pstate)? >> 2) & 3)
}

fn system(board: &Board, core: usize, encoding: u16) -> Result<u64, String> {
    board.read_register(
        core,
        Register::Arm64System(fujimod_emulator_cpu::arm::SystemRegister::from_encoding(
            encoding,
        )),
    )
}

/// The A53 cores, and the exception level of each.
fn a53_levels(board: &Board) -> Result<Vec<(usize, u64)>, String> {
    let mut levels = Vec::new();
    for core in 0.. {
        let Ok(cpu) = board.cpu(core) else { break };
        if cpu.model() == Model::ArmV8A {
            levels.push((core, exception_level(board, core)?));
        }
    }
    if levels.is_empty() {
        return Err("engine handover needs A53 cores".into());
    }
    Ok(levels)
}

/// Refuse a handover whose EL2/EL3 configuration the receiving engine cannot
/// reproduce: exception routing above EL1 or stage-2 translation. A register
/// that cannot be read refuses too: the check cannot vouch for it.
fn check_el3_configuration(board: &Board, core: usize) -> Result<(), String> {
    let scr = system(board, core, SCR_EL3).map_err(|error| {
        format!("engine handover: CPU{core} SCR_EL3 cannot be read to check it: {error}")
    })?;
    if scr & SCR_EL3_ROUTING != 0 {
        return Err(format!(
            "engine handover: CPU{core} SCR_EL3={scr:#x} routes exceptions to EL3"
        ));
    }
    let hcr = system(board, core, HCR_EL2).map_err(|error| {
        format!("engine handover: CPU{core} HCR_EL2 cannot be read to check it: {error}")
    })?;
    if hcr & HCR_EL2_TRAPS != 0 {
        return Err(format!(
            "engine handover: CPU{core} HCR_EL2={hcr:#x} enables EL2 translation or routing"
        ));
    }
    Ok(())
}

/// Each A53 as a portable core with its explicit model; other processors keep
/// their saved state. Every A53 must already be at EL0 or EL1.
fn portable_cores(board: &Board) -> Result<Vec<Option<Arc<[u8]>>>, String> {
    let mut states = Vec::new();
    for core in 0.. {
        let Ok(cpu) = board.cpu(core) else { break };
        if cpu.model() != Model::ArmV8A {
            states.push(None);
            continue;
        }
        check_el3_configuration(board, core)?;
        // Only native cores hand over for now: a Cortex-A53 reference model's
        // state is not converted into the receiving engine's native state.
        if cpu.aarch64_model_state()?.is_some() {
            return Err(format!(
                "engine handover: CPU{core} runs the Cortex-A53 reference model; \
                 only unmodeled cores hand over"
            ));
        }
        let portable = Portable::new(State::capture(cpu)?, None)?;
        states.push(Some(Arc::<[u8]>::from(portable.encode()?)));
    }
    Ok(states)
}

/// Run the EL3 stages on Unicorn and return the receiving camera that
/// continues from the first boundary where every A53 is at EL0 or EL1, with
/// the power-on boundary its run counts from. A start whose inputs match a
/// saved handover resumes the save instead. `wall` bounds host time from the
/// first opened session; the returned deadline continues it for the run.
pub(crate) fn open(
    configuration: &ResolvedConfiguration,
    request: Startup,
    wall: Option<Duration>,
    cache: Option<&HandoverCache>,
) -> Result<(crate::Camera, (u64, Vec<u64>), Option<Instant>), String> {
    let entry = match cache.map(|cache| Entry::for_start(configuration, &request, cache)) {
        Some(Ok(entry)) => Some(entry),
        Some(Err(error)) => {
            eprintln!("FUJIMOD XP5 handover cache: not used: {error}");
            None
        }
        None => None,
    };
    if let Some(entry) = &entry {
        match entry.load() {
            Some((boundary, saved)) => {
                match open_then_start(wall, || resume(configuration, request.clone(), &saved)) {
                    Ok((camera, deadline)) => {
                        eprintln!(
                            "FUJIMOD XP5 handover cache: resumed {} at {:.3} guest s ({} EL3-stage instructions skipped)",
                            entry.path().display(),
                            boundary.tick.saturating_sub(boundary.origin.0) as f64
                                / camera.ticks_per_second as f64,
                            boundary.instructions,
                        );
                        return Ok((camera, boundary.origin, deadline));
                    }
                    Err(error) => {
                        eprintln!(
                            "FUJIMOD XP5 handover cache: {} does not restore ({error}); running the EL3 stages",
                            entry.path().display()
                        );
                        entry.discard();
                    }
                }
            }
            None => eprintln!(
                "FUJIMOD XP5 handover cache: no save at {}",
                entry.path().display()
            ),
        }
    }
    let mut source = configuration.clone();
    let target = engine(configuration);
    source.override_engine(RunEngine::Unicorn)?;
    let mut source_request = request.clone();
    source_request.handover = Some(Handover::Source(target));
    let (
        crate::Camera {
            mut session,
            ticks_per_second,
            quantum,
            ..
        },
        deadline,
    ) = open_then_start(wall, || {
        crate::open(source, crate::StartupInputs::Xp5(source_request))
    })?;
    let origin = (session.board.now(), session.board.instruction_counts());
    let mut limits = crate::host::Limits::new(
        &session,
        None,
        Some(Duration::from_secs(STAGE_GUEST_SECONDS)),
        ticks_per_second,
    )?;
    limits.wall = deadline;
    // Check the cores every guest millisecond; a core that reaches EL1 early
    // keeps running on Unicorn until the last one arrives.
    let slice = (ticks_per_second / 1_000).max(1);
    loop {
        let levels = a53_levels(&session.board)?;
        // A live exclusive reservation cannot move to the receiving engine's
        // monitors; run on until the guest's store-exclusive settles it.
        if levels.iter().all(|&(_, level)| level <= 1)
            && !session.board.exclusive_reservation_live()?
        {
            break;
        }
        if let Some(reason) = limits.stop_reason(&session) {
            let cores = levels
                .iter()
                .map(|&(core, level)| {
                    let pc = session.board.read_register(core, Register::Pc).unwrap_or(0);
                    format!("CPU{core} EL{level} pc={pc:#x}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            let guest =
                session.board.now().saturating_sub(origin.0) as f64 / ticks_per_second as f64;
            return Err(match reason {
                crate::host::StopReason::WallClock => format!(
                    "engine handover: the host deadline passed during the EL3 stages on Unicorn, \
                     at {guest:.3} guest s, before every A53 reached EL1 ({cores})"
                ),
                _ => format!(
                    "engine handover: the A53 cores did not all reach EL1 within \
                     {STAGE_GUEST_SECONDS} guest seconds on Unicorn ({cores})"
                ),
            });
        }
        let until = session.board.now().saturating_add(slice);
        if !limits.step(&mut session, quantum, None, Some(until))? {
            return Err("engine handover: the Unicorn stages went quiescent".into());
        }
        for line in session.board.take_console() {
            println!("{line}");
        }
    }
    let states = portable_cores(&session.board)?;
    let handover_tick = session.board.now();
    let instructions: u64 = session
        .board
        .instruction_counts()
        .iter()
        .sum::<u64>()
        .saturating_sub(origin.1.iter().sum::<u64>());
    let saved = session.export_for_receiver(request.execution_policy)?;
    // Free the Unicorn board's memory before the receiving board maps its own.
    drop(session);
    let mut target_request = request;
    target_request.handover = Some(Handover::Target);
    let mut camera = crate::open(
        configuration.clone(),
        crate::StartupInputs::Xp5(target_request),
    )?;
    let saved = fujimod_emulator_session::checkpoint::Snapshot::rebind_engine(
        &saved,
        &camera.session,
        &states,
    )?;
    let point = camera.session.import_checkpoint(&saved)?;
    camera.session.restore(&point)?;
    if a53_levels(&camera.session.board)?
        .iter()
        .any(|&(_, level)| level > 1)
    {
        return Err("engine handover: a restored A53 is above EL1".into());
    }
    eprintln!(
        "FUJIMOD XP5 handover: Unicorn ran the EL3 stages to {:.3} guest s ({instructions} instructions); {target:?} continues",
        handover_tick.saturating_sub(origin.0) as f64 / ticks_per_second as f64,
    );
    if let Some(entry) = &entry {
        let boundary = Boundary {
            origin: origin.clone(),
            tick: handover_tick,
            instructions,
        };
        match saved
            .to_bytes()
            .and_then(|bytes| entry.store(&boundary, &bytes))
        {
            Ok(size) => eprintln!(
                "FUJIMOD XP5 handover cache: saved {} ({size} bytes)",
                entry.path().display(),
            ),
            Err(error) => eprintln!("FUJIMOD XP5 handover cache: not saved: {error}"),
        }
    }
    Ok((camera, origin, deadline))
}

/// Open a session, then start the host wall-clock budget. Opening reads the
/// firmware, cards and scene; the budget charges only what runs after it.
fn open_then_start<T>(
    wall: Option<Duration>,
    open: impl FnOnce() -> Result<T, String>,
) -> Result<(T, Option<Instant>), String> {
    let opened = open()?;
    Ok((
        opened,
        wall.and_then(|wall| Instant::now().checked_add(wall)),
    ))
}

/// Open the receiving session and restore a saved handover into it. The
/// import refuses a save whose session definition differs from this one's.
fn resume(
    configuration: &ResolvedConfiguration,
    request: Startup,
    saved: &[u8],
) -> Result<crate::Camera, String> {
    let mut target_request = request;
    target_request.handover = Some(Handover::Target);
    let mut camera = crate::open(
        configuration.clone(),
        crate::StartupInputs::Xp5(target_request),
    )?;
    let point = camera.session.import_snapshot(saved)?;
    camera.session.restore(&point)?;
    if a53_levels(&camera.session.board)?
        .iter()
        .any(|&(_, level)| level > 1)
    {
        return Err("the saved A53 state is above EL1".into());
    }
    Ok(camera)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_catalog_configuration::RunCpuBackend;

    #[test]
    fn the_wall_budget_starts_once_the_session_is_open() {
        let setup = Duration::from_millis(40);
        for wall in [
            Duration::ZERO,
            Duration::from_millis(10),
            Duration::from_secs(60),
        ] {
            let before = Instant::now();
            let ((), deadline) = open_then_start(Some(wall), || {
                std::thread::sleep(setup);
                Ok(())
            })
            .unwrap();
            let deadline = deadline.unwrap();
            assert!(
                deadline >= before + setup + wall,
                "{wall:?}: setup was charged against the wall budget"
            );
        }
        assert_eq!(open_then_start(None, || Ok(())).unwrap().1, None);
        assert_eq!(
            open_then_start::<()>(Some(Duration::ZERO), || Err("unopened".into())).unwrap_err(),
            "unopened"
        );
    }

    #[test]
    fn starts_above_el1_hand_over_to_an_el1_only_engine() {
        let interactive = ExecutionPolicy::Interactive;
        let mut configuration =
            ResolvedConfiguration::with_overlays("xh2-533", &["xh2-533-sd-card-start".into()])
                .unwrap();
        configuration
            .override_engine(RunEngine::Hypervisor)
            .unwrap();
        assert_eq!(engine(&configuration), RunEngine::Hypervisor);
        assert!(needed(&configuration, Mode::Strict, interactive).unwrap());
        assert!(needed(&configuration, Mode::Strict, ExecutionPolicy::Exact).unwrap());
        // On Unicorn only Dynarmic A64 in strict interactive windows takes the
        // cores; exact and discovery runs never hand over.
        configuration.override_engine(RunEngine::Unicorn).unwrap();
        assert!(!needed(&configuration, Mode::Strict, ExecutionPolicy::Exact).unwrap());
        assert!(!needed(&configuration, Mode::Discovery, interactive).unwrap());
        // A companion on Unicorn rules windows out, so the A53 cores stay on
        // Unicorn and keep their EL3 start.
        // With the default companion, the host decides.
        let supported = fujimod_emulator_board_graph::supports_parallel_windows(
            &configuration.reference,
            crate::cpu_backend(&configuration),
        )
        .unwrap();
        assert_eq!(
            needed(&configuration, Mode::Strict, interactive).unwrap(),
            supported
                && fujimod_emulator_xp5_board::boot::dynarmic_a64_selected(RunEngine::Unicorn)
        );
        // A Dynarmic companion allows windows, so a host with Dynarmic A64
        // hands the cores over.
        configuration
            .override_cpu_backend(RunCpuBackend::Dynarmic)
            .unwrap();
        if fujimod_emulator_xp5_board::boot::dynarmic_a64_selected(RunEngine::Unicorn) {
            assert!(needed(&configuration, Mode::Strict, interactive).unwrap());
        }
        configuration
            .override_cpu_backend(RunCpuBackend::Unicorn)
            .unwrap();
        assert!(!needed(&configuration, Mode::Strict, interactive).unwrap());
        // The loader start enters the operating system at EL1 and needs none.
        let mut loader = ResolvedConfiguration::bundled("xh2-533").unwrap();
        loader.override_engine(RunEngine::Hypervisor).unwrap();
        assert_eq!(loader.start, RunStart::Loader);
        assert!(!needed(&loader, Mode::Strict, interactive).unwrap());
    }
}
