//! A Hypervisor start whose first stages run above EL1.
//!
//! The Hypervisor engine runs guest EL0 and EL1 only, while a ROM, SD card or
//! setup start enters each A53 at EL3. Such a start runs on Unicorn until every
//! A53 has left EL2/EL3 for the operating system, then the stopped Unicorn
//! session is checkpointed and restored into a Hypervisor session opened from
//! the same inputs. Both sessions lay out the Hypervisor board's scheduler
//! windows and device graph (`Handover::Source`), so everything except the
//! A53 cores restores as saved; the cores travel as backend-neutral ARMv8-A
//! state. The EL3 firmware left behind is not carried: a later SMC, HVC or
//! return to EL3 stops the Hypervisor run with an error.
use super::{Handover, Startup};
use fujimod_catalog_configuration::{RunEngine, RunStart};
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator::board::Board;
use fujimod_emulator_cpu::{Model, Register, arm64::checkpoint::State};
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

/// Whether a Hypervisor run of this configuration starts above EL1 and so
/// runs its first stages on Unicorn.
pub(crate) fn needed(configuration: &ResolvedConfiguration) -> bool {
    configuration
        .configuration
        .execution
        .as_ref()
        .is_some_and(|execution| execution.engine == RunEngine::Hypervisor)
        && matches!(
            configuration.start,
            RunStart::Rom | RunStart::SdCard | RunStart::Setup
        )
}

/// The Hypervisor session and the boundary its run is measured from.
pub(crate) struct Handed {
    pub camera: crate::Camera,
    /// Guest tick and instruction counts at power-on, before the EL3 stages.
    pub origin: (u64, Vec<u64>),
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

/// Refuse a handover whose EL2/EL3 configuration the Hypervisor engine
/// cannot reproduce: exception routing above EL1 or a stage-2 translation.
fn check_el3_configuration(board: &Board, core: usize) -> Result<(), String> {
    match system(board, core, SCR_EL3) {
        Ok(scr) if scr & SCR_EL3_ROUTING != 0 => {
            return Err(format!(
                "engine handover: CPU{core} SCR_EL3={scr:#x} routes exceptions to EL3"
            ));
        }
        Ok(_) => (),
        Err(error) => eprintln!("FUJIMOD XP5 handover: CPU{core} SCR_EL3 unreadable: {error}"),
    }
    match system(board, core, HCR_EL2) {
        Ok(hcr) if hcr & HCR_EL2_TRAPS != 0 => Err(format!(
            "engine handover: CPU{core} HCR_EL2={hcr:#x} enables EL2 translation or routing"
        )),
        Ok(_) => Ok(()),
        Err(error) => {
            eprintln!("FUJIMOD XP5 handover: CPU{core} HCR_EL2 unreadable: {error}");
            Ok(())
        }
    }
}

/// Run the EL3 stages on Unicorn and return the Hypervisor session that
/// continues from the first boundary where every A53 is at EL0 or EL1.
pub(crate) fn open(
    configuration: &ResolvedConfiguration,
    request: Startup,
) -> Result<Handed, String> {
    let wall_start = Instant::now();
    let mut source = configuration.clone();
    source.override_engine(RunEngine::Unicorn)?;
    let mut source_request = request.clone();
    source_request.handover = Some(Handover::Source);
    let crate::Camera {
        mut session,
        ticks_per_second,
        quantum,
        ..
    } = crate::open(source, crate::StartupInputs::Xp5(source_request))?;
    let origin = (session.board.now(), session.board.instruction_counts());
    let limits = crate::host::Limits::new(
        &session,
        None,
        Some(Duration::from_secs(STAGE_GUEST_SECONDS)),
        ticks_per_second,
    )?;
    // Check the cores every guest millisecond; a core that reaches EL1 early
    // keeps running on Unicorn until the last one arrives.
    let slice = (ticks_per_second / 1_000).max(1);
    loop {
        let levels = a53_levels(&session.board)?;
        if levels.iter().all(|&(_, level)| level <= 1) {
            break;
        }
        if limits.reached(&session) {
            let cores = levels
                .iter()
                .map(|&(core, level)| {
                    let pc = session.board.read_register(core, Register::Pc).unwrap_or(0);
                    format!("CPU{core} EL{level} pc={pc:#x}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "engine handover: the A53 cores did not all reach EL1 within \
                 {STAGE_GUEST_SECONDS} guest seconds on Unicorn ({cores})"
            ));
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
    // Free the Unicorn board's memory before the Hypervisor board maps its own.
    drop(session);
    let stage_wall = wall_start.elapsed();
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
    eprintln!(
        "FUJIMOD XP5 handover: Unicorn ran the EL3 stages to {:.3} guest s ({instructions} instructions, {} A53 at EL{:?}) in {:.3} s; Hypervisor continues ({:.3} s total)",
        handover_tick.saturating_sub(origin.0) as f64 / ticks_per_second as f64,
        levels.len(),
        levels.iter().map(|&(_, level)| level).collect::<Vec<_>>(),
        stage_wall.as_secs_f64(),
        wall_start.elapsed().as_secs_f64(),
    );
    Ok(Handed { camera, origin })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hypervisor_starts_that_enter_above_el1_hand_over() {
        let sd_card = || {
            ResolvedConfiguration::with_overlays("xh2-533", &["xh2-533-sd-card-start".into()])
                .unwrap()
        };
        let mut configuration = sd_card();
        configuration
            .override_engine(RunEngine::Hypervisor)
            .unwrap();
        assert!(needed(&configuration));
        configuration.override_engine(RunEngine::Unicorn).unwrap();
        assert!(!needed(&configuration));
        // The loader start enters the operating system at EL1 and stays on HVF.
        let mut loader = ResolvedConfiguration::bundled("xh2-533").unwrap();
        loader.override_engine(RunEngine::Hypervisor).unwrap();
        assert_eq!(loader.start, RunStart::Loader);
        assert!(!needed(&loader));
    }
}
