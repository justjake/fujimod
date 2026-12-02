//! The SDIO host interface used by SoC wrappers and supplied by a registered model.
use fujimod_emulator_devices::{Cx, Device, bus::InterruptLine};
use serde::Deserialize;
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
