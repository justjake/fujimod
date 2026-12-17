//! Declared reset inputs kept separately from physical hardware references.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// An explicitly empty device-reference set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetEmpty"))]
pub struct Empty {}

/// Declared adc input facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetAdcInput"))]
pub struct AdcInput {
    /// Declared ambient celsius, for converters with thermal channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_celsius: Option<u64>,
    /// Declared basis.
    pub basis: String,
    /// Declared samples.
    pub samples: Vec<u64>,
    /// Declared thermal channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_channels: Option<Vec<u64>>,
}

/// Declared select facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSelect"))]
pub struct Select {
    /// Declared active high.
    pub active_high: bool,
    /// Declared pin.
    pub pin: u64,
    /// Declared port.
    pub port: u64,
}

/// Declared sd card format facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSdCardFormat"))]
pub struct SdCardFormat {
    /// Declared filesystem.
    pub filesystem: String,
    /// Declared label.
    pub label: String,
    /// Declared partition start.
    pub partition_start: u64,
    /// Declared sectors per cluster.
    pub sectors_per_cluster: u64,
}

/// Declared card facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetCard"))]
pub struct Card {
    /// Declared sd card format.
    pub sd_card_format: SdCardFormat,
    /// Declared sd card present.
    pub sd_card_present: bool,
    /// Declared sd card profile.
    pub sd_card_profile: String,
    /// Declared sd card sectors.
    pub sd_card_sectors: u64,
}

/// Declared interval facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetInterval"))]
pub struct Interval {
    /// Declared kind.
    pub kind: String,
    /// Declared lower.
    pub lower: u64,
    /// Declared upper.
    pub upper: u64,
}

/// Declared exe m facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetKeyOverride"))]
pub struct KeyOverride {
    /// Declared channel.
    pub channel: u64,
    /// Declared interval.
    pub interval: Interval,
    /// Declared kind.
    pub kind: String,
}

/// Explicit electrical predicates selected for a named control during a rehearsal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetControlOverride"))]
pub struct ControlOverride {
    /// Logical key identities and their electrical predicates.
    pub input: BTreeMap<String, Vec<KeyOverride>>,
}

/// Declared gpio gpio facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetPadLevel"))]
pub struct PadLevel {
    /// Declared level.
    pub level: u64,
    /// Declared pin.
    pub pin: u64,
    /// Declared port.
    pub port: u64,
}

/// Declared external inputs facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetExternalInputs"))]
pub struct ExternalInputs {
    /// Declared gpio.
    pub gpio: Vec<PadLevel>,
}

/// Declared code witnesses facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetCodeWindow"))]
pub struct CodeWindow {
    /// Extent of the hash-identified source window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// Declared address.
    pub address: u64,
    /// Declared sha256.
    pub sha256: String,
}

/// Declared diagnostics facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetDiagnostic"))]
pub struct Diagnostic {
    /// Declared address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u64>,
    /// Declared name.
    pub name: String,
    /// Declared offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    /// Declared pointer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<u64>,
    /// Declared size.
    pub size: u64,
}

/// Declared result query facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetResultQuery"))]
pub struct ResultQuery {
    /// Declared address.
    pub address: u64,
    /// Declared class offset.
    pub class_offset: u64,
    /// Declared position offset.
    pub position_offset: u64,
    /// Declared valid offset.
    pub valid_offset: u64,
}

/// Declared firmwares facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetAutofocusObservations"))]
pub struct AutofocusObservations {
    /// Declared code witnesses.
    pub code_witnesses: Vec<CodeWindow>,
    /// Declared complete state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complete_state: Option<u64>,
    /// Declared diagnostics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<Vec<Diagnostic>>,
    /// Declared primary states.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_states: Option<u64>,
    /// Declared rec ui.
    pub rec_ui: u64,
    /// Declared result query.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_query: Option<ResultQuery>,
    /// Declared sample slots.
    pub sample_slots: Vec<u64>,
    /// Declared system.
    pub system: u64,
    /// Declared ui.
    pub ui: u64,
}

/// Declared shutter facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetShutter"))]
pub struct Shutter {
    /// Declared active level.
    pub active_level: u64,
    /// Declared pin.
    pub pin: u64,
    /// Declared port.
    pub port: u64,
}

/// Declared autofocus gate facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetAutofocusGate"))]
pub struct AutofocusGate {
    /// Declared boot entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_entry: Option<String>,
    /// Declared card.
    pub card: Card,
    /// Declared completion hold ticks.
    pub completion_hold_ticks: u64,
    /// Declared control overrides.
    pub control_overrides: BTreeMap<String, ControlOverride>,
    /// Declared external inputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_inputs: Option<ExternalInputs>,
    /// Declared firmwares.
    pub firmwares: BTreeMap<String, AutofocusObservations>,
    /// Declared first boot instructions.
    pub first_boot_instructions: u64,
    /// Declared key hold ticks.
    pub key_hold_ticks: u64,
    /// Declared key release ticks.
    pub key_release_ticks: u64,
    /// Declared restart instructions.
    pub restart_instructions: u64,
    /// Declared scan instructions.
    pub scan_instructions: u64,
    /// Declared scene settle ticks.
    pub scene_settle_ticks: u64,
    /// Declared setup keys.
    pub setup_keys: Vec<String>,
    /// Declared shutter.
    pub shutter: Shutter,
}

/// SD card in the slot at power-on: identity, size and filesystem.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSdCardInput"))]
pub struct SdCardInput {
    /// Declared basis.
    pub basis: String,
    /// Declared filesystem format.
    pub format: SdCardFormat,
    /// The card offers high speed (CMD6 group 1 function 1).
    pub high_speed: bool,
    /// Relative card address the card publishes.
    pub rca: u64,
    /// Declared 512-byte sectors.
    pub sectors: u64,
}

/// The card in the slot of one SD host at power-on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSdSlotCard"))]
pub struct SdSlotCard {
    /// The card.
    pub card: SdCardInput,
    /// Base of the SD host whose slot holds the card.
    pub host_base: u64,
    /// Whether the card is in the slot at power-on. Omitted, true. An empty
    /// slot keeps its SD host, and a run's card for that slot fills it.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub present: bool,
}

fn yes() -> bool {
    true
}

fn is_yes(value: &bool) -> bool {
    *value
}

/// Refresh-rate level the DRAM device reports to its controller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetDramRefreshInput"))]
pub struct DramRefreshInput {
    /// Declared basis.
    pub basis: String,
    /// Three-bit refresh-rate level.
    pub level: u64,
}

/// A register-file part on an I2C bus at power-on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetI2cPartInput"))]
pub struct I2cPartInput {
    /// 7-bit address the part acknowledges.
    pub address: u64,
    /// Declared basis.
    pub basis: String,
    /// Bus index on the SoC's I2C controllers.
    pub bus: u64,
    /// Register values are sent least-significant byte first.
    pub little_endian: bool,
    /// Declared register values, as register and value pairs.
    pub registers: Vec<(u64, u64)>,
    /// Bits of the first written byte that select the register.
    pub select_mask: u64,
    /// Bytes per register: 1 or 2.
    pub width: u64,
    /// Explicit X-T20 input touch-panel protocol on this endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touch_panel: Option<Xt20TouchPanelInput>,
}

/// Input-ready and report-register wiring for the X-T20 touch controller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Xt20TouchPanelInput {
    /// First byte register of the 10-byte touch report.
    pub report_register: u64,
    /// Shared interrupt line raised when the report is ready.
    pub input_ready_irq: u64,
}

/// A byte I2C controller present on the body, with at most one peer on its bus.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetByteI2cInput"))]
pub struct ByteI2cInput {
    /// Declared basis.
    pub basis: String,
    /// Touch chip answering on this bus. At most one of `touch_chip` and `register_chip` is
    /// declared; the bus has no peer when both are absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touch_chip: Option<TouchChipInput>,
    /// Register-file chip answering on this bus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub register_chip: Option<RegisterChipInput>,
}

/// A chip with one-byte register addresses: the first byte of a write selects a register,
/// later bytes write and reads return from it, and the register advances after each byte.
/// Only declared registers exist; an access to any other fails the run. At most 128
/// registers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetRegisterChipInput"))]
pub struct RegisterChipInput {
    /// Seven-bit bus address.
    pub address: u8,
    /// Register values at power-on, as register and value pairs.
    pub registers: Vec<(u8, u8)>,
    /// Declared basis.
    pub basis: String,
}

/// A touch chip with 16-bit register addresses and an input-ready interrupt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetTouchChipInput"))]
pub struct TouchChipInput {
    /// Seven-bit bus address.
    pub address: u8,
    /// First register of the eleven-byte report.
    pub report_register: u16,
    /// Register that returns a counter changing on each read.
    pub heartbeat_register: u16,
    /// Register that gates reporting: nonzero enables, zero disables.
    pub mode_register: u16,
    /// Register that restarts the chip when it is written with `restart_value`; the chip answers
    /// with a new input-ready edge.
    pub restart_register: u16,
    /// Value that restarts the chip when written to the restart register.
    pub restart_value: u8,
    /// Registers that accept writes, including the mode and restart registers.
    pub writable_registers: Vec<u16>,
    /// Slot IDs reported for contacts 0 and 1.
    pub contact_ids: [u8; 2],
    /// Interrupt line raised for each input-ready edge.
    pub input_ready_irq: u32,
    /// Host virtual ticks per second; a positive multiple of 100.
    pub ticks_per_second: u64,
    /// Declared basis.
    pub basis: String,
}

/// An X-mount lens attached at power-on, answering on its serial link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetLensInput"))]
pub struct LensInput {
    /// Declared basis.
    pub basis: String,
    /// Contact levels the attached lens presents, as bank, pin and level.
    pub contacts: Vec<(u64, u64, bool)>,
    /// Ticks a focus drive holds the ready line low.
    pub drive_ticks: u64,
    /// External interrupt line of the ready pin.
    pub line: u64,
    /// Information page the lens sends in a read session, as hex (at most
    /// 128 bytes).
    pub page: String,
    /// Ticks between samples of the body's power output.
    pub poll_ticks: u64,
    /// Serial port base of the link.
    pub port: u64,
    /// The body's power output: bank, register and bit.
    pub power: (u64, u64, u64),
    /// Ready pin: bank and pin.
    pub ready: (u64, u64),
    /// Ticks from power-on until the lens pulls the ready line low.
    pub ready_ticks: u64,
    /// The body's stored records for this lens, placed with a user profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration: Option<LensRegistration>,
    /// Ticks the ready line stays low during the lens's initialization.
    pub release_ticks: u64,
    /// Command replies, as command and data pairs.
    pub replies: Vec<(u64, u64)>,
}

/// Body flash records of a registered lens: an asset holding the bytes of
/// each flash region in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetLensRegistration"))]
pub struct LensRegistration {
    /// Asset identity in the configuration assets.
    pub asset: String,
    /// Declared basis.
    pub basis: String,
    /// Flash regions the asset fills, as offset and size.
    pub regions: Vec<(u64, u64)>,
    /// SHA-256 of the asset.
    pub sha256: String,
}

/// The shutter's motor and position sensors on the GPIO banks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetShutterInput"))]
pub struct ShutterInput {
    /// Declared basis.
    pub basis: String,
    /// External interrupt line the sensors' edges reach.
    pub line: u64,
    /// Bank and register of the motor pins' mode bits.
    pub mode: (u64, u64),
    /// The two motor pins.
    pub motor: (u64, u64),
    /// Ticks between samples of the motor modes.
    pub poll_ticks: u64,
    /// Sensor levels in the order the turning motor reaches them.
    pub positions: Vec<Vec<bool>>,
    /// Sensor inputs as bank and pin.
    pub sensors: Vec<(u64, u64)>,
    /// Ticks per motor step.
    pub step_ticks: u64,
}

/// Keys whose GPIO inputs also reach external interrupt lines.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetKeyLines"))]
pub struct KeyLinesInput {
    /// Declared basis.
    pub basis: String,
    /// External interrupt line, GPIO bank and pin of each key.
    pub lines: Vec<(u64, u64, u64)>,
    /// Ticks between samples of the key inputs.
    pub poll_ticks: u64,
}

/// GPIO pads wired to level-sensitive processor interrupt inputs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetGpioInterrupts"))]
pub struct GpioInterruptsInput {
    /// Declared basis.
    pub basis: String,
    /// Pad of each interrupt input and its active level.
    pub routes: Vec<GpioInterruptRoute>,
}

/// One GPIO pad held onto a processor interrupt input while at its active level.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetGpioInterruptRoute"))]
pub struct GpioInterruptRoute {
    /// GPIO bank.
    pub port: u64,
    /// Pin within the bank.
    pub pin: u64,
    /// Processor interrupt input.
    pub line: u64,
    /// Whether the input is asserted while the pad is high.
    pub active_high: bool,
}

/// Command dials whose quadrature phases drive countdown timer channels' count inputs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetCountdownDials"))]
pub struct CountdownDialsInput {
    /// Declared basis.
    pub basis: String,
    /// Each dial and the channel that counts it.
    pub dials: Vec<CountdownDial>,
}

/// Command dials whose quadrature phases are analog levels on pairs of ADC channels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetAdcDials"))]
pub struct AdcDialsInput {
    /// Declared basis.
    pub basis: String,
    /// Each dial and the two channels that carry its phases.
    pub dials: Vec<AdcDial>,
}

/// One command dial whose two phase lines are ADC channels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetAdcDial"))]
pub struct AdcDial {
    /// Physical control id the host turns.
    pub control: String,
    /// ADC channels of the two phase lines (phase bit 1, then bit 0).
    pub channels: [u64; 2],
    /// Sample of a phase line at its low level.
    pub low: u16,
    /// Sample of a phase line at its high level.
    pub high: u16,
    /// Ticks between successive edges of one turn.
    pub phase_ticks: u64,
    /// Gray-code phase at rest (first channel in bit 1, second in bit 0).
    pub rest_phase: u8,
}

/// One command dial wired to a countdown timer channel's count inputs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetCountdownDial"))]
pub struct CountdownDial {
    /// Physical control id the host turns.
    pub control: String,
    /// Countdown timer channel that counts its edges.
    pub channel: u64,
    /// Ticks between successive edges of one turn.
    pub phase_ticks: u64,
    /// Gray-code phase at rest (A in bit 1, B in bit 0).
    pub rest_phase: u8,
}

/// Frame period of the imaging pipeline: the frame sync, the statistics
/// engine and the frame laws of the imaging register blocks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetImagingFrames"))]
pub struct ImagingFramesInput {
    /// Declared basis.
    pub basis: String,
    /// Frame period in device ticks.
    pub period_ticks: u64,
}

/// Instruction throughput of each core against the tick clock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetExecutionClock"))]
pub struct ExecutionClock {
    /// Declared basis.
    pub basis: String,
    /// Instructions per tick as numerator and denominator.
    pub instructions_per_tick: (u64, u64),
}

/// PLLs running at kernel entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetPllInput"))]
pub struct PllInput {
    /// Declared basis.
    pub basis: String,
    /// Indices of the PLLs already powered, enabled and locked.
    pub running: Vec<u64>,
}

/// Declared gpio input facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetGpioInput"))]
pub struct GpioInput {
    /// Declared basis.
    pub basis: String,
    /// Declared levels.
    pub levels: Vec<u64>,
    /// External pad readback mask per bank for input-direction data reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_readback: Option<[u16; 16]>,
}

/// Declared inputs gpio facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetInputsGpio"))]
pub struct InputsGpio {
    /// Declared boot source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_source: Option<u64>,
    /// Declared gpio inputs.
    pub gpio_inputs: BTreeMap<String, u64>,
    /// Declared profile name.
    pub profile_name: String,
}

/// Declared power facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetPower"))]
pub struct Power {
    /// Further display panels on the serial bus, after `panel_contract`'s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_panels: Option<Vec<PanelRoute>>,
    /// Declared adc samples.
    pub adc_samples: Vec<u64>,
    /// Declared boot reply.
    pub boot_reply: u64,
    /// Declared mcu registers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcu_registers: Option<Vec<u64>>,
    /// Declared panel contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_contract: Option<PanelContract>,
    /// Declared profile name.
    pub profile_name: String,
    /// Declared spi0 input profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spi0_input_profile: Option<String>,
    /// Declared spi endpoints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spi_endpoints: Option<Vec<SerialEndpointInputs>>,
    /// Declared spi status registers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spi_status_registers: Option<Vec<Vec<u64>>>,
}

/// One further write-only display panel on the serial bus.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetPanelRoute"))]
pub struct PanelRoute {
    /// Why this panel and its route are believed.
    pub basis: String,
    /// GPIO levels that select the panel, each `[port, pin, level]`.
    pub selection: Vec<Vec<u64>>,
    /// Serial control and configuration words, without the busy bit.
    pub transport: Vec<u64>,
}

/// Declared hardwarereset inputs facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetHardwareresetInputs"))]
pub struct HardwareresetInputs {
    /// Declared gpio.
    pub gpio: InputsGpio,
    /// Declared mcu packet basis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcu_packet_basis: Option<String>,
    /// Declared mcu packet hex.
    pub mcu_packet_hex: String,
    /// Declared power.
    pub power: Power,
    /// Whether a USB cable is connected at power-on: a run's choice; a body
    /// rests with none.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub usb_connected: bool,
}

/// Declared words facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetWords"))]
pub struct Words {
    /// Declared name.
    pub name: String,
    /// Declared offset.
    pub offset: u64,
    /// Declared value.
    pub value: u64,
}

/// Declared loader handoff facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetLoaderHandoff"))]
pub struct LoaderHandoff {
    /// Declared address.
    pub address: u64,
    /// Declared basis.
    pub basis: String,
    /// Declared fill.
    pub fill: u64,
    /// Declared size.
    pub size: u64,
    /// Declared words.
    pub words: Vec<Words>,
    /// Whether RAM also holds the stock loader's copy of the update's section table at its
    /// located address, as the loader leaves it before entering the kernel.
    #[serde(default, skip_serializing_if = "is_false")]
    pub section_table: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Declared processed frame input facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetProcessedFrameInput"))]
pub struct ProcessedFrameInput {
    /// Declared basis.
    pub basis: String,
    /// Declared frame period ticks.
    pub frame_period_ticks: u64,
    /// Declared luma.
    pub luma: u64,
}

/// Declared statistics scene facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetStatisticsScene"))]
pub struct StatisticsScene {
    /// Declared black level.
    pub black_level: u64,
    /// Declared luma.
    pub luma: u64,
    /// Declared name.
    pub name: String,
    /// Declared samples per cell.
    pub samples_per_cell: u64,
    /// Declared signal shift.
    pub signal_shift: u64,
}

/// Declared sensor input facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSensorInput"))]
pub struct SensorInput {
    /// Declared basis.
    pub basis: String,
    /// Declared frame active ticks.
    pub frame_active_ticks: u64,
    /// Declared frame period ticks.
    pub frame_period_ticks: u64,
    /// Accept the sensor command block's single-read DMA descriptor.
    #[serde(default, skip_serializing_if = "is_false")]
    pub single_read_descriptor: bool,
    /// Declared statistics scene.
    pub statistics_scene: StatisticsScene,
}

/// Contents behind a memory-mapped flash read aperture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetFlashApertureContents"))]
pub struct FlashApertureContents {
    /// Declared basis.
    pub basis: String,
    /// Declared contents.
    pub contents: String,
    /// NOR device that accepts erase and page-program commands, when declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nor: Option<FlashApertureNor>,
}

/// Declared NOR register device and array behind one flash-aperture chip select.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetFlashApertureNor"))]
pub struct FlashApertureNor {
    /// Declared basis.
    pub basis: String,
    /// Chip select, each covering half of the aperture.
    pub chip_select: u64,
    /// Enhanced volatile configuration register value after reset.
    pub enhanced_volatile_reset: u64,
    /// Bytes the identification command (0x9f) returns, manufacturer first;
    /// without them the command refuses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identification: Vec<u8>,
    /// Declared erase ticks.
    pub erase_ticks: u64,
    /// Declared page bytes.
    pub page_bytes: u64,
    /// Declared page ticks.
    pub page_ticks: u64,
    /// Ticks until a register write completes.
    pub register_write_ticks: u64,
}

/// Declared serial flash geometry facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSerialFlashGeometry"))]
pub struct SerialFlashGeometry {
    /// Declared basis.
    pub basis: String,
    /// Declared erase bytes.
    pub erase_bytes: u64,
    /// Declared erase ticks.
    pub erase_ticks: u64,
    /// Declared page bytes.
    pub page_bytes: u64,
    /// Declared page ticks.
    pub page_ticks: u64,
}

/// Declared serial flash facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSerialFlash"))]
pub struct SerialFlash {
    /// Declared basis.
    pub basis: String,
    /// Declared contents.
    pub contents: String,
    /// Declared geometry.
    pub geometry: SerialFlashGeometry,
    /// Declared jedec id.
    pub jedec_id: u64,
}

/// Declared power registers facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetPowerRegisters"))]
pub struct PowerRegisters {
    /// Declared ambient celsius.
    pub ambient_celsius: u64,
    /// Declared basis.
    pub basis: String,
    /// Declared chip select.
    pub chip_select: Select,
    /// Declared inputs.
    pub inputs: BTreeMap<String, u64>,
    /// Declared rtc basis.
    pub rtc_basis: String,
    /// Declared rtc ticks per second.
    pub rtc_ticks_per_second: u64,
}

/// Declared disable writes facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetDisableWrites"))]
pub struct DisableWrites {
    /// Declared register.
    pub register: u64,
    /// Declared value.
    pub value: u64,
}

/// Declared wake alarm facts: writing 1 to `enable` arms the countdown last
/// written to the stored register `seconds`, and writing 0 disarms it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetPowerAlarm"))]
pub struct PowerAlarm {
    /// Declared basis.
    pub basis: String,
    /// Declared enable register.
    pub enable: u64,
    /// Declared stored countdown register.
    pub seconds: u64,
}

/// Declared strobe facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetStrobe"))]
pub struct Strobe {
    /// Declared clear from ticks.
    pub clear_from_ticks: u64,
    /// Declared mask.
    pub mask: u64,
    /// Declared set through ticks.
    pub set_through_ticks: u64,
}

/// Declared rtc facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetRtc"))]
pub struct Rtc {
    /// Declared commit value.
    pub commit_value: u64,
    /// Declared control.
    pub control: u64,
    /// Declared initial control.
    pub initial_control: u64,
    /// Declared initial seconds.
    pub initial_seconds: u64,
    /// Declared read high.
    pub read_high: u64,
    /// Declared read low.
    pub read_low: u64,
    /// Declared retained valid mask.
    pub retained_valid_mask: u64,
    /// Declared stage high.
    pub stage_high: u64,
    /// Declared stage low.
    pub stage_low: u64,
    /// Initial value of each staging register; defaults to zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_staged_word: Option<u16>,
    /// Declared strobe.
    pub strobe: Strobe,
    /// Declared ticks per second.
    pub ticks_per_second: u64,
    /// Declared valid mask.
    pub valid_mask: u64,
    /// Optional subset of stored words required for each retained commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_commit_group: Option<Vec<u8>>,
    /// Allow reading the staged seconds halves.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stage_readback: bool,
    /// Allow a repeated retained commit when no retained words were rewritten.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub idempotent_retained_commit: bool,
}

/// Declared stock write-backs a checksum power peer accepts. None of them
/// changes another register or supplies a power effect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetPowerPeerRules"))]
pub struct PowerPeerRules {
    /// Declared basis.
    pub basis: String,
    /// Fixed inputs that accept a write of exactly their declared value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub echo_input_writes: Vec<u64>,
    /// Bits an echoed input's write may set or clear, by register (decimal
    /// keys). The write changes nothing; reads keep the declared input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_write_masks: Option<BTreeMap<String, u64>>,
    /// Plain words outside the retained commit: a write stores, a read returns it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stored_registers: Vec<u64>,
}

/// Declared power checksum registers facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetPowerChecksumRegisters"))]
pub struct PowerChecksumRegisters {
    /// Declared wake alarm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alarm: Option<PowerAlarm>,
    /// Declared basis.
    pub basis: String,
    /// Declared chip select.
    pub chip_select: Select,
    /// Declared disable writes.
    pub disable_writes: Vec<DisableWrites>,
    /// Declared inputs.
    pub inputs: BTreeMap<String, u64>,
    /// Bits driven by external contacts of the peer.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub input_masks: BTreeMap<String, u16>,
    /// Declared retained registers.
    pub retained_registers: Vec<u64>,
    /// Declared rtc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtc: Option<Rtc>,
    /// Declared stock write-back rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<PowerPeerRules>,
}

/// A fixed/protocol SPI input or an explicitly unknown peer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSpiInputs"))]
pub enum SpiInputs {
    Fixed(Box<FixedSpiInputs>),
    Unknown(UnknownSpiInput),
}

/// Explicit peer that must refuse unmodeled traffic, without an assumed level.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UnknownSpiInput {
    #[serde(deserialize_with = "nonempty_basis")]
    #[cfg_attr(feature = "schema", schemars(schema_with = "basis_schema"))]
    pub basis: String,
    #[serde(deserialize_with = "deserialize_true")]
    #[cfg_attr(feature = "schema", schemars(schema_with = "true_schema"))]
    pub unknown_peer: bool,
}
fn nonempty_basis<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = String::deserialize(d)?;
    if value.trim().is_empty() {
        Err(serde::de::Error::custom("basis must be nonempty"))
    } else {
        Ok(value)
    }
}
#[cfg(feature = "schema")]
fn basis_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "string", "pattern": "\\S"})
}
fn deserialize_true<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let value = bool::deserialize(d)?;
    if value {
        Ok(true)
    } else {
        Err(serde::de::Error::custom("unknown_peer must be true"))
    }
}
#[cfg(feature = "schema")]
fn true_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"const": true})
}

/// Declared fixed-level spi input facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetFixedSpiInputs"))]
pub struct FixedSpiInputs {
    /// Declared basis.
    pub basis: String,
    /// Declared level.
    pub level: String,
    /// Declared power checksum registers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_checksum_registers: Option<PowerChecksumRegisters>,
    /// Declared power registers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_registers: Option<PowerRegisters>,
    /// Declared in-body stabilizer controller on this port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stabilizer_link: Option<StabilizerLink>,
}

/// One GPIO pad.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetGpioPad"))]
pub struct GpioPad {
    /// Pin within the bank.
    pub pin: u64,
    /// GPIO bank.
    pub port: u64,
}

/// Declared in-body stabilizer controller behind one SPI port: its GPIO
/// wiring, its boot delay and its command replies. The link protocol is
/// observed behavior; the boot delay and reply data are declared.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetStabilizerLink"))]
pub struct StabilizerLink {
    /// Declared basis.
    pub basis: String,
    /// Virtual ticks from the reset release to the ready pad going low.
    pub boot_ticks: u64,
    /// Outputs that power the controller while all are high.
    pub power: Vec<GpioPad>,
    /// Input pad the controller reports on; its declared GPIO input level is
    /// its idle level.
    pub ready: GpioPad,
    /// Reply data by decimal command id; an id not listed replies 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replies: Option<BTreeMap<String, u64>>,
    /// Declared block transfers (a virtual loader peer); without them the
    /// link has its four-byte frames only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader: Option<StabilizerLoader>,
    /// Output that holds the controller in reset while high.
    pub reset: GpioPad,
    /// Chip-select output and its active level.
    pub select: Select,
}

/// Declared block transfers of a virtual in-body stabilizer controller: block
/// read and write sessions opened by link commands, packets of one block each
/// (see `fujimod_emulator_xp4_io::stabilizer_link`). The controller side is
/// not measured.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetStabilizerLoader"))]
pub struct StabilizerLoader {
    /// Declared basis.
    pub basis: String,
    /// Data bytes of one block packet: a power of two.
    pub block_bytes: u64,
    /// Virtual ticks from power applied with the reset output high to the
    /// ready pad going low (the loader start).
    pub boot_ticks: u64,
    /// Virtual ticks the ready pad stays low after a programming step.
    pub busy_ticks: u64,
    /// Value of never-written bytes.
    pub erased: u64,
    /// Command id that opens a read session; data bits 3..0 select a region.
    pub read_command: u64,
    /// Flash address each read selector (decimal) reads from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_regions: Option<BTreeMap<String, u64>>,
    /// Command ids that open a write session, in order: block count, address
    /// high half, address low half.
    pub write_commands: Vec<u64>,
}

/// Declared temperature input facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetTemperatureInput"))]
pub struct TemperatureInput {
    /// Declared basis.
    pub basis: String,
    /// Declared millicelsius.
    pub millicelsius: u64,
}

/// One register of a declared sub-CPU register file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSubCpuRegister"))]
pub struct SubCpuRegister {
    /// Declared name.
    pub name: String,
    /// Register number, bits 14..8 of a send word.
    pub register: u64,
    /// Value after reset.
    pub value: u64,
}

/// Declared register-file peer behind one serial port.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSubCpu"))]
pub struct SubCpuInputs {
    /// Declared basis.
    pub basis: String,
    /// Serial port base address.
    pub port: u64,
    /// Registers that do not read zero after reset.
    pub registers: Vec<SubCpuRegister>,
    /// First of sixteen consecutive registers holding the stock user-profile
    /// header, which a selected profile fills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_header: Option<u64>,
    /// Seconds count kept in the register file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<SubCpuClock>,
}

/// USB port of a body: VBUS reaches a GPIO input pin, and a host on the data
/// lines negotiates `speed` ("high" or "super").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetUsbCable"))]
pub struct UsbCableInput {
    /// Declared basis.
    pub basis: String,
    /// GPIO bank of the VBUS input.
    pub vbus_bank: u64,
    /// GPIO pin of the VBUS input.
    pub vbus_pin: u64,
    /// Link speed a host negotiates.
    pub speed: String,
}

/// USB PHY programming-port state at reset: the 32 indexed register bytes and
/// the parallel-interface configuration word.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetUsbPhy"))]
pub struct UsbPhyInput {
    /// Declared basis.
    pub basis: String,
    /// Parallel-interface configuration word.
    pub parallel: u64,
    /// Register bytes selected by the control word's index.
    pub registers: Vec<u8>,
}

/// Seconds count in four consecutive sub-CPU registers, least significant
/// byte first, that advances with device time while its hold register's bit 0
/// is set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSubCpuClock"))]
pub struct SubCpuClock {
    /// Declared basis.
    pub basis: String,
    /// First of the four count registers.
    pub first: u64,
    /// Register whose bit 0 runs the count.
    pub hold: u64,
    /// Count at power-on.
    pub seconds: u64,
    /// Device ticks per second.
    pub ticks_per_second: u64,
}

/// Declared byte-frame register peer behind one serial port.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetBatteryGauge"))]
pub struct BatteryGaugeInputs {
    /// Declared basis.
    pub basis: String,
    /// Serial port base address.
    pub port: u64,
    /// Sixteen-bit registers, named by the even command byte, that do not
    /// read zero after reset.
    pub registers: Vec<SubCpuRegister>,
}

/// Declared serial port with nothing attached.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetIdleSerialPort"))]
pub struct IdleSerialPort {
    /// Declared basis.
    pub basis: String,
    /// Serial port base address.
    pub port: u64,
}

/// Declared uniform scene the imaging statistics engine sums.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetZoneStatistics"))]
pub struct ZoneStatistics {
    /// Declared basis.
    pub basis: String,
    /// Red, green and blue sum of every zone.
    pub zone_sums: [u32; 3],
    /// Measured buffers of the same scene.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buffers: Vec<StatisticsBuffer>,
    /// Declared integration value that scales the zone sums: a register
    /// pair the firmware writes to an imaging-side chip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure: Option<ZoneExposure>,
}

/// Integration value of the zone sums: the chip register pair (low byte,
/// high byte) of one select on the imaging control page's register bus.
/// The zone sums scale by value / reference; before the pair is written the
/// sums are the declared ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ZoneExposure {
    /// Declared basis.
    pub basis: String,
    /// Register-bus select (configuration bits 8..12).
    pub select: u8,
    /// Register holding the low byte.
    pub low: u16,
    /// Register holding the high byte.
    pub high: u16,
    /// Value at which the declared zone sums hold.
    pub reference: u32,
}

/// Declared uniform image a live-view output unit writes at each frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetLiveViewImage"))]
pub struct LiveViewImage {
    /// Declared basis.
    pub basis: String,
    /// Base of the live-view output unit.
    pub unit: u64,
    /// Lines written to each buffer.
    pub lines: u32,
    /// Luma, blue-difference and red-difference value of every pixel.
    pub ycbcr: [u8; 3],
    /// Profile of a declared scene the unit writes instead of the uniform
    /// image (the virtual post-ISP scene). Statistics stay with
    /// `zone_statistics`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    /// Host RGB image the unit writes instead of the uniform image (a
    /// post-ISP display source). Statistics stay with `zone_statistics`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_image: Option<LiveViewHostImage>,
    /// Uniform scene developed through the film law and white balance of the
    /// still development's color unit, instead of the fixed `ycbcr` pair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film: Option<LiveViewFilm>,
}

/// Declared pre-film scene of a live-view output unit. The firmware
/// reprograms the color unit 0xfff47000 (film matrix, curves, white-balance
/// gains) for every live-view frame, so the unit develops this scene with the
/// words it holds when the frame completes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetLiveViewFilm"))]
pub struct LiveViewFilm {
    /// Declared basis.
    pub basis: String,
    /// 14-bit linear light of every pixel at the reference white balance.
    pub linear_rgb: [u16; 3],
    /// (R, G, B) gains the firmware programs at which the scene renders
    /// neutral.
    pub white_balance_reference: [u32; 3],
    /// Per-site light of the declared wall in camera space, in the same units
    /// as `linear_rgb`. A caller's picture declared as camera raw light is
    /// relative to it: the zone sums divide by this radiance instead of
    /// `linear_rgb`, and the white-balance references act as flat gains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_raw_radiance: Option<CameraRawRadiance>,
    /// How the camera's picture, an ordinary photo lit by daylight, becomes
    /// the camera's own light: the camera's color matrix and the light of a
    /// white surface. The converted picture is then relative to
    /// `camera_raw_radiance`, which it needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daylight: Option<DaylightPicture>,
}

/// Declared conversion of a display-referred sRGB photo, lit by daylight, to
/// the camera's per-site light.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetDaylightPicture"))]
pub struct DaylightPicture {
    /// Declared basis.
    pub basis: String,
    /// The camera's D65 color matrix, CIE XYZ to camera (R, G, B), row by
    /// row, in ten-thousandths (the DNG `ColorMatrix` form).
    pub color_matrix: [i32; 9],
    /// Light of a white surface's green sites, on the sensor's 16383 scale:
    /// the exposure a photo's white is read at.
    pub white: u16,
}

/// Declared per-site light of the film scene's wall in camera space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetCameraRawRadiance"))]
pub struct CameraRawRadiance {
    /// Declared basis.
    pub basis: String,
    /// (R, G, B) light of the wall's sites in camera space.
    pub radiance: [u16; 3],
}

/// Host RGB image of a live-view output unit: an asset holding rows of red,
/// green and blue bytes, sampled into the programmed buffer at each frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetLiveViewHostImage"))]
pub struct LiveViewHostImage {
    /// Asset identity in the configuration assets.
    pub asset: String,
    /// Declared basis.
    pub basis: String,
    /// Image height in pixels.
    pub height: u32,
    /// SHA-256 of the asset.
    pub sha256: String,
    /// Image width in pixels.
    pub width: u32,
}

/// Declared sensor data of the still read-out: a profile the read-out unit
/// writes into the line count, destination and stride the firmware programmed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetSensorFrame"))]
pub struct SensorFrame {
    /// Declared basis.
    pub basis: String,
    /// Profile of the declared sensor response.
    pub profile: String,
    /// X-Trans site (line, sample) the read-out writes at its buffer origin.
    pub tile_phase: (u8, u8),
}

/// Declared still development: the register blocks that develop the
/// read-out and scale the picture, acting on the registers the firmware
/// programs, with a declared approximation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetStillDevelopment"))]
pub struct StillDevelopment {
    /// Declared basis.
    pub basis: String,
    /// Profile of the declared development and scaling.
    pub profile: String,
    /// Base of the development engine's register block.
    pub developer: u64,
    /// Base of the resizer's register block.
    pub resizer: u64,
    /// X-Trans site (line, sample) of the development engine's first source
    /// sample.
    pub source_phase: (u8, u8),
    /// Base of the color unit's register block, whose programmed film words
    /// the development engine applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u64>,
    /// Base of the still tone unit's register block, whose matrix, curves and
    /// brightness table the still development applies; widths, chroma, luma
    /// bands and white balance stay the color unit's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<u64>,
    /// Base of the still YCbCr unit's register block, whose chroma pair and
    /// luma bands the still development applies in place of the color unit's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ycbcr: Option<u64>,
    /// Declared (R, G, B) white-balance gains at which the scene renders
    /// neutral; the color unit's programmed gains act by their ratio to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub white_balance_reference: Option<[u32; 3]>,
}

/// Declared body calibration records in flash: bytes the firmware reads
/// from its factory calibration stores, placed past the installed update.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetFlashCalibration"))]
pub struct FlashCalibration {
    /// Declared basis.
    pub basis: String,
    /// Records in ascending flash order.
    pub records: Vec<FlashCalibrationRecord>,
}

/// One declared calibration record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetFlashCalibrationRecord"))]
pub struct FlashCalibrationRecord {
    /// Declared basis.
    pub basis: String,
    /// Flash offset of the first byte.
    pub flash: u64,
    /// The bytes, as hexadecimal.
    pub data: String,
}

/// Declared contents of one statistics engine output buffer: an asset
/// holding the little-endian u32 words written each frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetStatisticsBuffer"))]
pub struct StatisticsBuffer {
    /// Asset identity in the configuration assets.
    pub asset: String,
    /// Declared basis.
    pub basis: String,
    /// Engine register holding the buffer's address (+0x1b8..+0x1e4).
    pub output: u64,
    /// SHA-256 of the asset.
    pub sha256: String,
    /// `u32` word indices of the buffer that are linear light sums: the engine
    /// scales them with the scene light and the published exposure, like the
    /// zone sums. Empty: every word is written as declared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub light_words: Vec<u32>,
}

/// Storage DMA channels of the XP4 that follow a linked descriptor list
/// (`+0x24` bit 0) the way an audio channel does, raising their interrupt at
/// the end of the list only. Read by the board option `storage_dma_linked`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetXp4StorageDmaLinked"))]
pub struct Xp4StorageDmaLinked {
    /// Declared basis.
    pub basis: String,
    /// Storage DMA channels (0..15) that follow a linked descriptor list.
    pub channels: Vec<u64>,
}

/// Storage DMA channels of the XP4 that carry sound: a peripheral FIFO side
/// that moves at the far end's pace, linked descriptor lists, and the
/// channel interrupt at the end of a list only. Read by the board option
/// `storage_dma_audio`, with the processor's `cpu-tick` clock as its tick
/// rate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetXp4StorageDmaAudio"))]
pub struct Xp4StorageDmaAudio {
    /// Declared basis.
    pub basis: String,
    /// Storage DMA channels (0..15) that carry sound.
    pub channels: Vec<u64>,
    /// Bytes a second a FIFO side moves.
    pub bytes_per_second: u64,
    /// A linked block completes without raising the channel interrupt; only
    /// the end of the list does.
    pub irq_at_end: bool,
}

impl Xp4StorageDmaAudio {
    /// Refuse an empty basis or channel list, a repeated channel, a channel
    /// outside the sixteen storage DMA channels and a zero byte rate.
    pub fn validate(&self) -> Result<(), String> {
        if self.basis.trim().is_empty() || self.channels.is_empty() || self.bytes_per_second == 0 {
            return Err(
                "XP4 storage DMA audio channels require a basis, a channel and a byte rate".into(),
            );
        }
        let mut seen = std::collections::BTreeSet::new();
        for &channel in &self.channels {
            if channel >= 16 || !seen.insert(channel) {
                return Err(format!(
                    "XP4 storage DMA audio channel {channel} is repeated or out of range"
                ));
            }
        }
        Ok(())
    }
}

/// The frame length of one readout of an XP4 body's image sensor: while
/// sensor register 0x01 holds `readout`, a frame lasts as long as the sensor
/// command block's timing generator programs (lines at +0x194, line length
/// in clocks of `clock_hz` at +0x198), except the still read-out, whose
/// shutter line (the 16-bit word at `shutter_register`) is 0 or 1. Other
/// frames keep the declared stand-in frame period. Read by the board option
/// `imaging_frame_timing`, with the processor's `cpu-tick` clock as its tick
/// rate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetXp4SensorFrameTiming"))]
pub struct Xp4SensorFrameTiming {
    /// Declared basis.
    pub basis: String,
    /// The value of sensor register 0x01 that selects the timed readout.
    pub readout: u8,
    /// Sensor register of the shutter line's low byte (the next one holds the
    /// high byte).
    pub shutter_register: u16,
    /// Clock of the timing generator's line length.
    pub clock_hz: u64,
}

impl Xp4SensorFrameTiming {
    /// Refuse an empty basis and a zero clock.
    pub fn validate(&self) -> Result<(), String> {
        if self.basis.trim().is_empty() || self.clock_hz == 0 {
            return Err("XP4 sensor frame timing requires a basis and a clock".into());
        }
        Ok(())
    }
}

/// Declared XP4 channel-1 dot-LCD DMA transport hypothesis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetXp4DotLcd"))]
pub struct Xp4DotLcd {
    /// Declared basis.
    pub basis: String,
    /// Number of bytes in each DMA transfer (four-byte aligned, up to 16 MiB).
    pub transfer_bytes: u32,
    /// Virtual ticks from DMA start to transfer completion.
    pub delay_ticks: u64,
    /// Keep DMA transfers permanently pending without completing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub never_complete: bool,
    /// Report a transfer error instead of completing normally.
    #[serde(default, skip_serializing_if = "is_false")]
    pub force_error: bool,
}

impl Xp4DotLcd {
    /// Refuse an empty basis, an unaligned or out-of-range transfer length, and
    /// an out-of-range completion delay.
    pub fn validate(&self) -> Result<(), String> {
        if self.basis.trim().is_empty() {
            return Err("XP4 dot-LCD requires a basis".into());
        }
        if self.transfer_bytes == 0
            || self.transfer_bytes > 16 * 1024 * 1024
            || !self.transfer_bytes.is_multiple_of(4)
        {
            return Err("Invalid dot-LCD transfer length".into());
        }
        if !(1..=54_000_000).contains(&self.delay_ticks) {
            return Err("Invalid dot-LCD completion delay".into());
        }
        Ok(())
    }
}

/// The XP4 video unit (an Arm Mali-V61 style host interface; the X-T4 drives
/// it from both its H.264 and H.265 encoder paths). Read by the board option
/// `mali_v61`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetXp4Video"))]
pub struct Xp4Video {
    /// Declared basis.
    pub basis: String,
    /// Register window base.
    pub base: u64,
    /// Interrupt line of the unit.
    pub irq: u64,
    /// Ticks from a doorbell to the pass that answers it (a stand-in).
    pub ticks: u64,
    /// VPU address of the first queue page the driver maps.
    pub queues: u64,
    /// The codec of the recording the unit stands in for. The firmware takes
    /// a header buffer of any other codec as a fault and stops, so this must
    /// match the movie format the run selects (the stock default is H.264).
    pub encoder: Xp4VideoEncoder,
}

/// The codec whose NAL units the stand-in video unit returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "schema", schemars(rename = "ResetXp4VideoEncoder"))]
pub enum Xp4VideoEncoder {
    /// Flat grey H.264 pictures of a stand-in size.
    H264,
    /// Fixed stand-in H.265 NAL units (not a decodable stream).
    H265,
}

impl Xp4Video {
    /// Refuse an empty basis, an unaligned window and a zero answer delay.
    pub fn validate(&self) -> Result<(), String> {
        if self.basis.trim().is_empty() || !self.base.is_multiple_of(0x1000) || self.ticks == 0 {
            return Err(
                "XP4 video unit requires a basis, a page-aligned base and a non-zero delay".into(),
            );
        }
        Ok(())
    }
}

/// The XP4 imaging engine whose block carries the `KB_` trace tags: its
/// register page, the line its completion raises and the run time a start
/// takes. Read by the board option `kb_engine`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetXp4KbEngine"))]
pub struct Xp4KbEngine {
    /// Declared basis.
    pub basis: String,
    /// Register window base.
    pub base: u64,
    /// Interrupt line of the engine's completion.
    pub irq: u64,
    /// Ticks from a start to the engine's completion (a stand-in).
    pub run_ticks: u64,
}

impl Xp4KbEngine {
    /// Refuse an empty basis, an unaligned window and a zero run time.
    pub fn validate(&self) -> Result<(), String> {
        if self.basis.trim().is_empty() || !self.base.is_multiple_of(0x1000) || self.run_ticks == 0
        {
            return Err(
                "XP4 KB engine requires a basis, a page-aligned base and a non-zero run time"
                    .into(),
            );
        }
        Ok(())
    }
}

/// The XP4 still develop from the sensor: a full-height sensor RAW DMA
/// frame is the still picture, written from the host scene, and RECC
/// develops its bands from the picture it recorded through the colour pages
/// the firmware programs (film simulations among them). Read by the board
/// options `imaging_still_scene` and the RECC and RESZ `still_engines` rows,
/// only when the host selects the modelled still data path
/// (`XT5_STILL_PATH=real`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetXp4StillDevelop"))]
pub struct Xp4StillDevelop {
    /// Declared basis.
    pub basis: String,
    /// Optical black margin of the still read-out: samples on the left,
    /// lines at the top.
    pub optical_black: [u32; 2],
    /// Fewest lines a sensor RAW DMA frame has to be a still picture;
    /// shorter frames (live-view strips) keep the plain read-out.
    pub min_lines: u32,
    /// X-Trans site (line, sample) of the first sample of a RAW the firmware
    /// reads back from a RAF file (RAW CONVERSION); absent, such bands refuse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_site: Option<[u8; 2]>,
    /// The sensor's daylight white balance (green, red, blue levels, as the
    /// body's RAF WB_GRBLevelsStandard daylight entry); absent, the X-T5
    /// sensor model's colour response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor_daylight: Option<[u16; 3]>,
    /// Samples each colour statistics cell sums (split 2 : 5 : 2 over the
    /// red, green and blue X-Trans sites), as the firmware counts them when it
    /// subtracts the pedestal; absent, the statistics model's own count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statistics_cell_samples: Option<u32>,
    /// Samples each colour statistics cell sums while the sensor reads out
    /// the still picture (the shutter line of `sensor_exposure` is 0 or 1);
    /// absent, `statistics_cell_samples`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still_statistics_cell_samples: Option<u32>,
    /// How the sensor's registers set the exposure the read-out and the
    /// metering statistics see; absent, the X-T5 gain-only law.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor_exposure: Option<Xp4SensorExposure>,
    /// Level per sample of the optical-black statistics blocks the input
    /// buffer writes at every frame (the firmware measures the still
    /// read-out's black from them); absent, none are written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optical_black_level: Option<u32>,
}

/// How a still develop's sensor registers set its exposure: a frame of a
/// known readout exposes its length less the shutter line, at the analog gain
/// 4095 / (4095 - code); a frame whose shutter line is 0 or 1 is the still
/// read-out, which the mechanical shutter times.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetXp4SensorExposure"))]
pub struct Xp4SensorExposure {
    /// Register of the 12-bit gain code's bits 7..0 (the next holds bits 11..8).
    pub gain_register: u16,
    /// Register of the shutter line's low byte (the next holds the high byte).
    pub shutter_register: u16,
    /// Register whose value selects the readout.
    pub readout_register: u16,
    /// Frame length in lines of each known readout: [readout value, lines].
    pub readout_lines: Vec<[u32; 2]>,
    /// Exposed lines that integrate as long as the reference exposure.
    pub reference_lines: u32,
    /// Register the firmware writes when it programs the sensor; before it
    /// has, a zero shutter line isn't a still read-out.
    pub programmed_register: u16,
    /// The still read-out's exposure in thousandths of the last live frame's.
    pub still_permille: u32,
}

impl Xp4StillDevelop {
    /// Refuse an empty basis and a zero line count.
    pub fn validate(&self) -> Result<(), String> {
        if self.basis.trim().is_empty() || self.min_lines == 0 {
            return Err("XP4 still develop requires a basis and a line count".into());
        }
        if self
            .file_site
            .is_some_and(|site| site.iter().any(|&v| v >= 6))
        {
            return Err("XP4 still develop file site must lie in the 6 x 6 X-Trans tile".into());
        }
        if self.sensor_daylight.is_some_and(|l| l.contains(&0))
            || self.statistics_cell_samples.is_some_and(|n| n < 9)
        {
            return Err("XP4 still develop sensor levels and cell samples must be positive".into());
        }
        if self.still_statistics_cell_samples.is_some_and(|n| n < 9)
            || self.optical_black_level == Some(0)
        {
            return Err("XP4 still develop still cells and optical black must be positive".into());
        }
        if let Some(law) = &self.sensor_exposure
            && (law.readout_lines.is_empty()
                || law
                    .readout_lines
                    .iter()
                    .any(|&[mode, lines]| mode > 0xff || lines == 0)
                || law.reference_lines == 0
                || law.still_permille == 0)
        {
            return Err("XP4 sensor exposure needs readouts of 8-bit values and positive lines, reference lines and still exposure".into());
        }
        Ok(())
    }
}

impl Xp4StorageDmaLinked {
    /// Refuse an empty basis or channel list, a repeated channel and a
    /// channel outside the sixteen storage DMA channels.
    pub fn validate(&self) -> Result<(), String> {
        if self.basis.trim().is_empty() || self.channels.is_empty() {
            return Err("XP4 storage DMA linked channels require a basis and a channel".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for &channel in &self.channels {
            if channel >= 16 || !seen.insert(channel) {
                return Err(format!(
                    "XP4 storage DMA linked channel {channel} is repeated or not one of 0..15"
                ));
            }
        }
        Ok(())
    }
}

/// Declared input-capture bank: the page the driver polls and acknowledges,
/// the channel its peripheral program transmits to, and how long a request
/// waits for its answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ResetCapture"))]
pub struct CaptureInputs {
    /// Register base of the bank page.
    pub base: u64,
    /// Channel whose transmit register the DMA program stores to.
    pub channel: u8,
    /// Interrupt line the bank's status output drives.
    pub irq: u64,
    /// Guest ticks a request waits for its answer. Declared, not measured.
    pub completion_ticks: u64,
    /// Declared timing qualification.
    pub timing: String,
    /// Declared basis.
    pub basis: String,
}

/// Declared hardware reset facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HardwareReset {
    /// Declared adc input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adc_input: Option<AdcInput>,
    /// Declared input-capture bank of a X-Processor Pro peripheral channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<CaptureInputs>,
    /// Declared execution clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_clock: Option<ExecutionClock>,
    /// Declared battery gauge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_gauge: Option<BatteryGaugeInputs>,
    /// Declared autofocus gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autofocus_gate: Option<AutofocusGate>,
    /// Declared execution scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_scope: Option<String>,
    /// Declared flash aperture contents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash_aperture: Option<FlashApertureContents>,
    /// Declared gpio input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpio_input: Option<GpioInput>,
    /// Declared PLLs running at kernel entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pll_input: Option<PllInput>,
    /// Declared SD cards in the slots of the SD hosts at power-on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sd_cards: Vec<SdSlotCard>,
    /// Declared serial ports with nothing attached: every byte received
    /// reads 0xff.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub idle_serial_ports: Vec<IdleSerialPort>,
    /// Declared scene for the imaging statistics engine's zone sums.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_statistics: Option<ZoneStatistics>,
    /// Declared live-view image of the same scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_view_image: Option<LiveViewImage>,
    /// Declared sensor frame the still read-out writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor_frame: Option<SensorFrame>,
    /// Declared still development of the read-out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still_development: Option<StillDevelopment>,
    /// Declared calibration records in the body's flash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash_calibration: Option<FlashCalibration>,
    /// Declared register-file parts on the I2C buses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub i2c_parts: Vec<I2cPartInput>,
    /// Declared DRAM refresh-rate level the memory device reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dram_refresh: Option<DramRefreshInput>,
    /// Declared lens on the mount.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<LensInput>,
    /// Declared inputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<HardwareresetInputs>,
    /// Declared kernel unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_unit: Option<String>,
    /// Declared loader handoff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader_handoff: Option<LoaderHandoff>,
    /// Declared processed frame input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processed_frame_input: Option<ProcessedFrameInput>,
    /// Declared sensor input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor_input: Option<SensorInput>,
    /// Declared serial flash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial_flash: Option<SerialFlash>,
    /// Declared XP4 storage DMA channels that follow a linked descriptor list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp4_storage_dma_linked: Option<Xp4StorageDmaLinked>,
    /// Declared XP4 storage DMA channels that carry sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp4_storage_dma_audio: Option<Xp4StorageDmaAudio>,
    /// Declared XP4 video unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp4_video: Option<Xp4Video>,
    /// Declared XP4 imaging engine whose block carries the `KB_` trace tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp4_kb_engine: Option<Xp4KbEngine>,
    /// Declared XP4 still develop from the sensor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp4_still_develop: Option<Xp4StillDevelop>,
    /// Declared frame timing of one XP4 sensor readout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp4_sensor_frame_timing: Option<Xp4SensorFrameTiming>,
    /// Declared XP4 channel-1 dot-LCD DMA transport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp4_dotlcd: Option<Xp4DotLcd>,
    /// Declared shutter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutter: Option<ShutterInput>,
    /// Declared keys on external interrupt lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_lines: Option<KeyLinesInput>,
    /// Declared GPIO pads wired to level-sensitive interrupt inputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpio_interrupts: Option<GpioInterruptsInput>,
    /// Declared command dials on countdown timer channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown_dials: Option<CountdownDialsInput>,
    /// Declared command dials on pairs of ADC channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adc_dials: Option<AdcDialsInput>,
    /// Declared frame period of the imaging pipeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imaging_frames: Option<ImagingFramesInput>,
    /// Byte I2C controllers wired on this body, by bus index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_i2c_inputs: Option<BTreeMap<String, ByteI2cInput>>,
    /// Declared spi inputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spi_inputs: Option<BTreeMap<String, SpiInputs>>,
    /// Declared register-file peer on a serial port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_cpu: Option<SubCpuInputs>,
    /// Declared USB port: the cable's VBUS pin and the link speed a host
    /// negotiates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_cable: Option<UsbCableInput>,
    /// Declared USB PHY programming-port state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_phy_input: Option<UsbPhyInput>,
    /// Declared temperature input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_input: Option<TemperatureInput>,
}

/// Panel transport words, chip-selection conditions, framing and endpoint index.
pub type PanelContract = (Vec<u64>, Vec<u64>, Vec<Option<u64>>, u64);

/// Serial endpoint index, configuration, selection, read support and register inputs.
pub type SerialEndpointInputs = (u64, u64, Vec<u64>, bool, Vec<Vec<u64>>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_spi_peer_requires_an_exclusive_declaration() {
        use serde_json::{from_value, json, to_value};

        let unknown = json!({"unknown_peer": true, "basis": "Controller wiring only"});
        let peer: SpiInputs = from_value(unknown.clone()).unwrap();
        assert!(matches!(peer, SpiInputs::Unknown(_)));
        assert_eq!(to_value(peer).unwrap(), unknown);
        for invalid in [
            json!({"unknown_peer": false, "basis": "Controller wiring only"}),
            json!({"unknown_peer": true, "basis": "  "}),
            json!({"unknown_peer": true, "basis": "Controller wiring only", "level": "low"}),
        ] {
            assert!(from_value::<SpiInputs>(invalid).is_err());
        }
    }

    #[test]
    fn sensor_frame_timing_refuses_no_basis_and_no_clock() {
        let timing = |basis: &str, clock_hz| Xp4SensorFrameTiming {
            basis: basis.into(),
            readout: 0,
            shutter_register: 0x18,
            clock_hz,
        };
        assert!(timing("declared", 72_000_000).validate().is_ok());
        assert!(timing(" ", 72_000_000).validate().is_err());
        assert!(timing("declared", 0).validate().is_err());
    }

    #[test]
    fn audio_storage_channels_refuse_repeats_out_of_range_empty_lists_and_no_rate() {
        let audio = |channels: Vec<u64>, bytes_per_second| Xp4StorageDmaAudio {
            basis: "declared".into(),
            channels,
            bytes_per_second,
            irq_at_end: true,
        };
        assert!(audio(vec![4, 8], 384_000).validate().is_ok());
        assert!(audio(vec![], 384_000).validate().is_err());
        assert!(audio(vec![4, 4], 384_000).validate().is_err());
        assert!(audio(vec![16], 384_000).validate().is_err());
        assert!(audio(vec![4], 0).validate().is_err());
    }

    #[test]
    fn the_video_unit_refuses_an_empty_basis_an_unaligned_base_and_no_delay() {
        let video = |basis: &str, base, ticks| Xp4Video {
            basis: basis.into(),
            base,
            irq: 138,
            ticks,
            queues: 0x1007_9000,
            encoder: Xp4VideoEncoder::H265,
        };
        assert!(video("declared", 0xffe0_0000, 54_000).validate().is_ok());
        assert!(video(" ", 0xffe0_0000, 54_000).validate().is_err());
        assert!(video("declared", 0xffe0_0010, 54_000).validate().is_err());
        assert!(video("declared", 0xffe0_0000, 0).validate().is_err());
    }

    #[test]
    fn linked_storage_channels_refuse_repeats_out_of_range_and_empty_lists() {
        let linked = |channels: Vec<u64>| Xp4StorageDmaLinked {
            basis: "declared".into(),
            channels,
        };
        assert!(linked(vec![1, 4]).validate().is_ok());
        assert!(linked(vec![]).validate().is_err());
        assert!(linked(vec![1, 1]).validate().is_err());
        assert!(linked(vec![16]).validate().is_err());
        let mut unexplained = linked(vec![1]);
        unexplained.basis = " ".into();
        assert!(unexplained.validate().is_err());
    }

    #[test]
    fn dotlcd_sensor_single_read_and_gpio_pad_readback_default_off_and_validate() {
        let gpio: GpioInput = serde_json::from_value(serde_json::json!({
            "basis": "declared",
            "levels": vec![0u64; 16],
        }))
        .unwrap();
        assert!(gpio.pad_readback.is_none());
        let gpio_with_readback = serde_json::json!({
            "basis": "declared",
            "levels": vec![0u64; 16],
            "pad_readback": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 272, 0, 0, 0, 0, 0],
        });
        let parsed_gpio: GpioInput = serde_json::from_value(gpio_with_readback.clone()).unwrap();
        assert_eq!(parsed_gpio.pad_readback.unwrap()[10], 272);
        assert_eq!(
            serde_json::to_value(parsed_gpio).unwrap(),
            gpio_with_readback
        );

        let sensor_base = serde_json::json!({
            "basis": "declared",
            "frame_active_ticks": 450_000,
            "frame_period_ticks": 900_000,
            "statistics_scene": {
                "black_level": 1024,
                "luma": 2048,
                "name": "flat gray",
                "samples_per_cell": 1024,
                "signal_shift": 2,
            }
        });
        let sensor: SensorInput = serde_json::from_value(sensor_base.clone()).unwrap();
        assert!(!sensor.single_read_descriptor);
        assert_eq!(serde_json::to_value(&sensor).unwrap(), sensor_base);
        let mut sensor_opt_in = sensor_base;
        sensor_opt_in["single_read_descriptor"] = true.into();
        let sensor: SensorInput = serde_json::from_value(sensor_opt_in.clone()).unwrap();
        assert!(sensor.single_read_descriptor);
        assert_eq!(serde_json::to_value(sensor).unwrap(), sensor_opt_in);

        let dotlcd = |basis: &str, transfer_bytes, delay_ticks| Xp4DotLcd {
            basis: basis.into(),
            transfer_bytes,
            delay_ticks,
            never_complete: false,
            force_error: false,
        };
        assert!(dotlcd("declared", 256, 64).validate().is_ok());
        assert!(dotlcd(" ", 256, 64).validate().is_err());
        assert!(dotlcd("declared", 0, 64).validate().is_err());
        assert!(dotlcd("declared", 254, 64).validate().is_err());
        assert!(
            dotlcd("declared", 16 * 1024 * 1024 + 4, 64)
                .validate()
                .is_err()
        );
        assert!(dotlcd("declared", 256, 0).validate().is_err());
        assert!(dotlcd("declared", 256, 54_000_001).validate().is_err());
    }
}

#[cfg(test)]
mod rtc_tests {
    use super::Rtc;
    use serde_json::json;

    #[test]
    fn rtc_options_default_off_and_round_trip_when_enabled() {
        let base = json!({"control":100, "read_low":101, "read_high":102,
            "stage_low":103, "stage_high":104, "commit_value":514,
            "valid_mask":2, "retained_valid_mask":1,
            "strobe":{"mask":512, "set_through_ticks":2, "clear_from_ticks":5},
            "initial_control":0, "initial_seconds":0, "ticks_per_second":10});
        let rtc: Rtc = serde_json::from_value(base.clone()).unwrap();
        assert!(!rtc.stage_readback && !rtc.idempotent_retained_commit);
        assert_eq!(rtc.retained_commit_group, None);
        assert_eq!(serde_json::to_value(&rtc).unwrap(), base);
        let mut enabled = base;
        enabled["retained_commit_group"] = json!([31, 32, 33, 34]);
        enabled["stage_readback"] = true.into();
        enabled["idempotent_retained_commit"] = true.into();
        let rtc: Rtc = serde_json::from_value(enabled.clone()).unwrap();
        assert!(rtc.stage_readback && rtc.idempotent_retained_commit);
        assert_eq!(
            rtc.retained_commit_group.as_deref(),
            Some(&[31, 32, 33, 34][..])
        );
        assert_eq!(serde_json::to_value(rtc).unwrap(), enabled);
    }
}
