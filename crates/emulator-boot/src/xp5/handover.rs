//! A start whose first stages run above EL1, on a board whose A53 cores run
//! guest EL0 and EL1 only.
//!
//! A start whose first stages run above EL1, on a board whose A53 cores run
//! guest EL0 and EL1 only.
//!
//! The Hypervisor engine and Dynarmic A64 run guest EL0 and EL1 only, while a
//! ROM, SD card or setup start enters each A53 at EL3. Such a start runs on
//! Unicorn until every A53 has left EL2/EL3 for the operating system, then the
//! stopped Unicorn session is checkpointed and restored into a session opened
//! from the same inputs on the receiving engine. Both sessions lay out the
//! receiving board's scheduler windows and device graph (`Handover::Source`),
//! so everything except the A53 cores restores as saved; the cores travel as
//! backend-neutral ARMv8-A state. The EL3 firmware left behind is not carried:
//! a later SMC, HVC or return to EL3 stops the receiving run with an error.
use super::handover_cache::{Boundary, Entry, HandoverCache};
use super::{Handover, Startup};
use fujimod_catalog_configuration::{RunEngine, RunStart};
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator::board::{Board, bus::Mode};
use fujimod_emulator_cpu::{ExecutionPolicy, Model, Register, arm64::checkpoint::State};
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

pub(crate) struct Engines {
    source: RunEngine,
    target: RunEngine,
}

/// The engine a configuration runs on.
fn engine(configuration: &ResolvedConfiguration) -> RunEngine {
    configuration
        .configuration
        .execution
        .as_ref()
        .map_or(RunEngine::Unicorn, |execution| execution.engine)
}

/// Pick the startup and continuation engines for an XP5 start entering at EL3
/// on a board whose A53 cores run EL0 and EL1 only in this mode and policy.
pub(crate) fn engines(
    configuration: &ResolvedConfiguration,
    mode: Mode,
    policy: ExecutionPolicy,
) -> Result<Option<Engines>, String> {
    Ok(needed(configuration, mode, policy)?.then(|| Engines {
        source: RunEngine::Unicorn,
        target: engine(configuration),
    }))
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
        RunStart::Rom | RunStart::SdCard | RunStart::Setup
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

/// The receiving session and the boundary its run is measured from.
pub(crate) struct Handed {
    pub camera: crate::Camera,
    /// Guest tick and instruction counts at power-on, before the EL3 stages.
    pub origin: (u64, Vec<u64>),
    /// The host deadline `--wall-seconds` set when the start began.
    pub deadline: Option<Instant>,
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

/// The A53 cores, and whether each has left EL2/EL3.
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

/// Refuse a handover whose EL2/EL3 configuration the receiving engine
/// cannot reproduce: exception routing above EL1 or a stage-2 translation.
/// A register that cannot be read refuses too: the check cannot vouch for it.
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

/// Run the EL3 stages on Unicorn and return the receiving session that
/// continues from the first boundary where every A53 is at EL0 or EL1.
///
/// A start whose inputs match a saved handover skips the EL3 stages and
/// resumes the saved board instead (see `handover_cache`). `wall` bounds the
/// host time from here on, the EL3 stages included; the returned deadline is
/// what remains of it for the receiving run.
pub(crate) fn open(
    configuration: &ResolvedConfiguration,
    request: Startup,
    engines: Engines,
    wall: Option<Duration>,
    cache: Option<&HandoverCache>,
) -> Result<Handed, String> {
    let wall_start = Instant::now();
    let deadline = wall.and_then(|wall| wall_start.checked_add(wall));
    let entry = cache.and_then(
        |cache| match Entry::for_start(configuration, &request, cache) {
            Ok(entry) => Some((entry, cache.max_bytes)),
            Err(error) => {
                eprintln!("FUJIMOD XP5 handover cache: not used: {error}");
                None
            }
        },
    );
    let keyed = wall_start.elapsed();
    if let Some((entry, _)) = &entry {
        match entry.load() {
            Some((boundary, saved)) => match resume(configuration, request.clone(), &saved) {
                Ok(camera) => {
                    eprintln!(
                        "FUJIMOD XP5 handover cache: hit {}: resumed at {:.3} guest s ({} EL3-stage instructions skipped) in {:.3} s (key {:.3} s)",
                        entry.path().display(),
                        boundary.tick.saturating_sub(boundary.origin.0) as f64
                            / camera.ticks_per_second as f64,
                        boundary.instructions,
                        wall_start.elapsed().as_secs_f64(),
                        keyed.as_secs_f64(),
                    );
                    return Ok(Handed {
                        camera,
                        origin: boundary.origin,
                        deadline,
                    });
                }
                Err(error) => {
                    eprintln!(
                        "FUJIMOD XP5 handover cache: {} does not restore ({error}); running the EL3 stages",
                        entry.path().display()
                    );
                    entry.discard();
                }
            },
            None => eprintln!(
                "FUJIMOD XP5 handover cache: miss {}",
                entry.path().display()
            ),
        }
    }
    let receiver = engine(configuration);
    let mut source = configuration.clone();
    source.override_engine(engines.source)?;
    let mut source_request = request.clone();
    source_request.handover = Some(Handover::Source(engines.target));
    let crate::Camera {
        mut session,
        ticks_per_second,
        quantum,
        ..
    } = crate::open(source, crate::StartupInputs::Xp5(source_request))?;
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
        if levels.iter().all(|&(_, level)| level <= 1) {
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
                    "engine handover: --wall-seconds {:.3} elapsed during the EL3 stages on \
                     Unicorn, at {guest:.3} guest s, before every A53 reached EL1 ({cores})",
                    wall.unwrap_or_default().as_secs_f64(),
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
    let board = &session.board;
    let levels = a53_levels(board)?;
    let mut states = Vec::new();
    for core in 0.. {
        let Ok(cpu) = board.cpu(core) else { break };
        if cpu.model() != Model::ArmV8A {
            states.push(None);
            continue;
        }
        check_el3_configuration(board, core)?;
        let state = State::capture(cpu)?;
        eprintln!(
            "FUJIMOD XP5 handover: CPU{core} pc={:#x} pstate={:#x} x19={:#x} vbar_el1={:#x} sctlr_el1={:#x}",
            state.pc(),
            state.pstate(),
            state.registers()[19],
            state.system_register(0xc600).unwrap_or(0),
            state.system_register(0xc080).unwrap_or(0),
        );
        states.push(Some(Arc::<[u8]>::from(state.encode_portable()?)));
    }
    let handover_tick = board.now();
    let instructions: u64 = board.instruction_counts().iter().sum();
    let saved = session.checkpoint(None)?.export_checkpoint()?;
    // Free the Unicorn board's memory before the receiving board maps its own.
    drop(session);
    let stage_wall = wall_start.elapsed();
    let policy = request.execution_policy;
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
    adopt_policy(&mut camera, policy)?;
    eprintln!(
        "FUJIMOD XP5 handover: Unicorn ran the EL3 stages to {:.3} guest s ({instructions} instructions, {} A53 at EL{:?}) in {:.3} s; {} continues ({:.3} s total)",
        handover_tick.saturating_sub(origin.0) as f64 / ticks_per_second as f64,
        levels.len(),
        levels.iter().map(|&(_, level)| level).collect::<Vec<_>>(),
        stage_wall.as_secs_f64(),
        receiving(receiver),
        wall_start.elapsed().as_secs_f64(),
    );
    if let Some((entry, max_bytes)) = &entry {
        let saving = Instant::now();
        let boundary = Boundary {
            origin: origin.clone(),
            tick: handover_tick,
            instructions,
        };
        match saved
            .to_bytes()
            .and_then(|bytes| entry.store(&boundary, &bytes, *max_bytes))
        {
            Ok(size) => eprintln!(
                "FUJIMOD XP5 handover cache: saved {} ({size} bytes) in {:.3} s",
                entry.path().display(),
                saving.elapsed().as_secs_f64()
            ),
            Err(error) => eprintln!("FUJIMOD XP5 handover cache: not saved: {error}"),
        }
    }
    Ok(Handed {
        camera,
        origin,
        deadline,
    })
}

/// What runs the A53 cores after the handover, for the log.
fn receiving(engine: RunEngine) -> &'static str {
    if engine == RunEngine::Unicorn {
        "Dynarmic A64"
    } else {
        "Hypervisor"
    }
}

/// Put the receiving board back on the policy the run asked for. The source
/// board has no scheduler windows and never ran under the requested policy, so
/// its keyframe holds the default, and a restore adopts a keyframe's policy.
/// Left alone, the receiving board would run its windowed processors under
/// the source's policy, in which an ordered-slice spin hold needs a store hook
/// that Dynarmic A64 does not offer.
fn adopt_policy(camera: &mut crate::Camera, policy: ExecutionPolicy) -> Result<(), String> {
    camera.session.board.set_execution_policy(policy)
}

/// Open the receiving session and restore a saved handover into it. The
/// import refuses a save whose session definition differs from this one's.
fn resume(
    configuration: &ResolvedConfiguration,
    request: Startup,
    saved: &[u8],
) -> Result<crate::Camera, String> {
    let policy = request.execution_policy;
    let mut target_request = request;
    target_request.handover = Some(Handover::Target);
    let mut camera = crate::open(
        configuration.clone(),
        crate::StartupInputs::Xp5(target_request),
    )?;
    let point = camera.session.import_snapshot(saved)?;
    camera.session.restore(&point)?;
    adopt_policy(&mut camera, policy)?;
    let levels = a53_levels(&camera.session.board)?;
    if levels.iter().any(|&(_, level)| level > 1) {
        return Err("the saved A53 state is above EL1".into());
    }
    Ok(camera)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_catalog_configuration::RunCpuBackend;

    #[test]
    fn starts_above_el1_hand_over_to_an_el1_only_engine() {
        let interactive = ExecutionPolicy::Interactive;
        let mut configuration =
            ResolvedConfiguration::with_overlays("xh2-533", &["xh2-533-sd-card-start".into()])
                .unwrap();
        configuration
            .override_engine(RunEngine::Hypervisor)
            .unwrap();
        let handover = engines(&configuration, Mode::Strict, interactive)
            .unwrap()
            .unwrap();
        assert_eq!(handover.source, RunEngine::Unicorn);
        assert_eq!(handover.target, RunEngine::Hypervisor);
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
