//! Power cycling an XP5 board: the latch pin releases the supply rail, the
//! power controller's wake alarm restores it, and the controller's registers
//! are what survives. The rebuilt board has fresh processors and devices.
//!
//! The board is rebuilt in place inside the session, so the host's
//! [`Inputs`] stop reaching it. Each rebuilt board's inputs are published to
//! the [`LatestInputs`] handle that [`install`] returns: a host that drives
//! the board takes the handle's value after every run that may have crossed a
//! power cycle and drives that instead of the inputs it held before.
use crate::session::Inputs;
use fujimod_emulator_devices::power_supply::Supply;
use fujimod_emulator_devices::xp5::power_rail::PowerRail;
use fujimod_emulator_session::Session;
use fujimod_emulator_session::durable;
use fujimod_emulator_session::power_cycle::{ColdBoot, ColdEpoch, PowerCycle};
use std::cell::RefCell;
use std::rc::Rc;

/// The inputs of the most recently rebuilt board, taken by the host that
/// drives the board.
pub type LatestInputs = Rc<RefCell<Option<Inputs>>>;

/// How the caller opens one epoch of the board: with the power rail wired into
/// the board's resources and, for every epoch after the first, the epoch
/// (virtual tick and instruction counters) in `OpenOptions::epoch`.
pub type OpenEpoch =
    Box<dyn FnMut(PowerRail, Option<(u64, Vec<u64>)>) -> Result<(Session, Inputs), String>>;

struct Restart {
    open: OpenEpoch,
    latest: LatestInputs,
}
impl ColdBoot for Restart {
    fn build(
        &mut self,
        tick: u64,
        counts: Vec<u64>,
        retained: Vec<u8>,
    ) -> Result<ColdEpoch, String> {
        let rail = PowerRail::cold(&retained)?;
        let (session, inputs) = (self.open)(rail.clone(), Some((tick, counts)))?;
        *self.latest.borrow_mut() = Some(inputs);
        Ok(ColdEpoch {
            session,
            supply: rail.supply(),
        })
    }
}

/// Install the cold constructor on a session opened with `rail`: each later
/// epoch is opened by `open`, which must wire the rail it is given into the
/// board's resources.
pub fn install(
    session: &mut Session,
    rail: &PowerRail,
    media: durable::Spec,
    open: OpenEpoch,
) -> Result<LatestInputs, String> {
    let (builder, latest) = cold_boot(open);
    session.configure_power_cycle(PowerCycle::new(rail.supply(), media, builder))?;
    Ok(latest)
}

/// Rebuild the XP5 rail and publish the new board's physical inputs when it wakes.
pub fn cold_boot(open: OpenEpoch) -> (Box<dyn ColdBoot>, LatestInputs) {
    let latest = LatestInputs::default();
    (
        Box::new(Restart {
            open,
            latest: latest.clone(),
        }),
        latest,
    )
}

/// Open the first epoch with a new power rail and install the cold
/// constructor that opens every later one the same way.
pub fn open_power_cycling(
    mut open: OpenEpoch,
    media: durable::Spec,
) -> Result<(Session, Inputs, LatestInputs), String> {
    let rail = PowerRail::new();
    let (mut session, inputs) = open(rail.clone(), None)?;
    let latest = install(&mut session, &rail, media, open)?;
    Ok((session, inputs, latest))
}

fn supply_of(
    session: &Session,
) -> Result<&fujimod_emulator_devices::power_supply::SharedSupply, String> {
    session
        .power_cycle
        .as_ref()
        .map(PowerCycle::supply)
        .ok_or_else(|| "the board has no power cycle".into())
}

/// The power controller's register bank, as it was last written. It stays
/// readable while the supply is off.
pub fn controller_registers(session: &Session) -> Result<Vec<u16>, String> {
    let kept = supply_of(session)?
        .lock()
        .map_err(|_| "power supply poisoned")?
        .retained()
        .ok_or("the power controller registers are not wired")?;
    if kept.len() != 2 * 128 {
        return Err("this rail retains a subset of the controller registers".into());
    }
    Ok(kept
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect())
}

/// Whether the supply is on, off, or waiting for the board to be rebuilt.
pub fn supply(session: &Session) -> Result<Supply, String> {
    Ok(supply_of(session)?
        .lock()
        .map_err(|_| "power supply poisoned")?
        .supply())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{self, Resources};
    use crate::boot::{self, OpenOptions};
    use fujimod_catalog_configuration::RunEngine;
    use fujimod_emulator::board::bus::Mode;
    use fujimod_emulator::board::factory;
    use fujimod_emulator_devices::graph::DeviceWindow;
    use serde_json::json;

    const GPIO: u64 = 0xff90_7000;
    const SPI: u64 = 0xff91_0000;

    fn windows() -> Vec<DeviceWindow> {
        serde_json::from_value(json!([
            {"kind": "gpio", "base": GPIO, "size": 0x1000,
             "options": {"power_latch": {"port": 9, "pin": 4}}},
            {"kind": "spi-controller", "base": SPI, "size": 0x1000,
             "options": {"source_hz": 48_000_000, "endpoints": [{
                "select": {"port": 12, "pin": 10, "active_high": true},
                "part": {"kind": "power-controller", "rtc_seconds": 0, "rtc_valid": true,
                         "wake_alarm": {"low": 0x25, "high": 0x26, "enable": 0x12,
                                        "enable_value": 0}}}]}}
        ]))
        .unwrap()
    }
    /// Hold the latch pin of port 9, release it, and spin.
    fn graph() -> factory::Graph {
        serde_json::from_value(json!({"processors":[{"model":"armv8a","released":true,
            "registers":[["Pc",0x10000],["Pstate",0x3cd],
                [{"Arm64System":{"op0":3,"op1":6,"crn":1,"crm":1,"op2":0}},0x401],
                [{"Arm64System":{"op0":3,"op1":4,"crn":1,"crm":1,"op2":0}},0x80000000u64],
                [{"X":1},GPIO + 9 * 0x40]],"mprofile":null,"rprofile":null}],
            "ram":[{"base":0x10000,"size":0x10000}],
            "mappings":[{"core":0,"address":0x10000,"physical":0x10000,"size":0x10000,"permissions":7}],
            "dma_mappings":[{"address":0x10000,"physical":0x10000,"size":0x10000,"permissions":3}],
            "peripherals":[{"core":0,"address":GPIO,"physical":GPIO,"size":0x1000},
                           {"core":0,"address":SPI,"physical":SPI,"size":0x1000}],
            "decoders":[],"instructions_per_tick":[1,1]})).unwrap()
    }
    fn open_epoch(
        rail: PowerRail,
        epoch: Option<(u64, Vec<u64>)>,
    ) -> Result<(Session, Inputs), String> {
        let resources = Resources {
            sd: board::sd::resolve(Vec::new(), &Default::default())?,
            counting_dial: None,
            adc_samples: None,
            pins: fujimod_emulator_devices::xp5::pins::Pins::shared(),
            clocks: fujimod_emulator_devices::xp5::panel_clocks::Clocks::new(),
            companion: None,
            storage: None,
            displays: Default::default(),
            pwm: Default::default(),
            power: Some(rail),
            serial_hold: None,
            alarm_controller: Some(SPI),
            power_resource: Some("power-rail".into()),
            film_lut: Default::default(),
        };
        let (session, inputs) = boot::open(OpenOptions {
            definition: json!({"fixture": "power-cycle"}),
            mode: Mode::Strict,
            processors: graph(),
            windows: windows(),
            dials: Default::default(),
            resources,
            engine: RunEngine::Unicorn,
            execution_policy: fujimod_emulator_cpu::ExecutionPolicy::Exact,
            execution_options: Default::default(),
            interrupts: None,
            aprofile: vec![],
            images: vec![],
            scene: None,
            windows_as: None,
            epoch,
        })?;
        session.board.write_physical(0x10000, &release_program())?;
        Ok((session, inputs))
    }
    /// w2 = (1 << 20) | (1 << 4); str w2, [x1]; w3 = 1 << 20; str w3, [x1]; b .
    fn release_program() -> Vec<u8> {
        [
            0x5280_0202u32, // mov w2, #0x10
            0x72a0_0202,    // movk w2, #0x10, lsl 16
            0xb900_0022,    // str w2, [x1]
            0x5280_0003,    // mov w3, #0
            0x72a0_0203,    // movk w3, #0x10, lsl 16
            0xb900_0023,    // str w3, [x1]
            0x1400_0000,    // b .
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect()
    }

    #[test]
    fn latch_release_powers_off_and_the_alarm_rebuilds_the_board_with_the_registers() {
        let (mut session, _inputs, latest) = open_power_cycling(
            Box::new(open_epoch),
            durable::Spec {
                cards: vec![],
                nands: vec![],
                flash: vec![],
            },
        )
        .unwrap();
        assert!(std::sync::Arc::ptr_eq(
            &session.resources.power_supply("power-rail").unwrap(),
            session.power_cycle.as_ref().unwrap().supply(),
        ));
        // The host arms the alarm (2 s) and leaves a marker in the bank.
        let spi = session.nodes[&format!("{SPI:#x}")];
        session
            .board
            .with_device_inputs::<fujimod_emulator_xp5_io::spi::Spi, _>(spi, |spi, _| {
                spi.set_part_input("power-controller", 0x25, 0xffff, 2)?;
                spi.set_part_input("power-controller", 0x30, 0xffff, 0xbeef)?;
                spi.set_part_input("power-controller", 0x12, 0xffff, 0)
            })
            .unwrap();
        assert_eq!(supply(&session).unwrap(), Supply::On);
        session
            .run_with_limits(1_000_000, 128, None, Some(1_000_000_000))
            .unwrap();
        assert!(session.board.is_powered_off());
        assert_eq!(supply(&session).unwrap(), Supply::Off);
        assert_eq!(controller_registers(&session).unwrap()[0x30], 0xbeef);
        assert!(latest.borrow().is_none());
        let counts = session.board.instruction_counts();
        // The alarm is due two seconds after the arming write.
        session
            .run_with_limits(1_000_000, 128, None, Some(2_000_000_000))
            .unwrap();
        assert!(!session.board.is_powered_off());
        assert_eq!(session.board.now(), 2_000_000_000);
        assert_eq!(session.board.instruction_counts(), counts);
        assert!(session.board.epoch_is_unexecuted());
        assert_eq!(supply(&session).unwrap(), Supply::On);
        let registers = controller_registers(&session).unwrap();
        assert_eq!((registers[0x30], registers[0x25]), (0xbeef, 2));
        assert!(latest.borrow_mut().take().is_some());
        // The rebuilt board executes: its guest holds and releases the latch
        // again, and the retained registers are still the controller's.
        session
            .run_with_limits(1_000_000, 128, None, Some(2_500_000_000))
            .unwrap();
        assert!(session.board.is_powered_off());
        assert!(session.board.instruction_counts() > counts);
        assert_eq!(supply(&session).unwrap(), Supply::Off);
        assert_eq!(controller_registers(&session).unwrap()[0x30], 0xbeef);
    }
}
