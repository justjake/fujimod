//! Typed parts a body's device list attaches: serial endpoints, the lens unit,
//! the physical image sensor, radiometric live frames and the Wi-Fi module.

use serde::{Deserialize, Serialize};

use crate::{Focus, Irqs, Pin, Protocol};

/// Declares a struct with the catalog's derives, strict fields and schema name.
macro_rules! part {
    ($(#[$meta:meta])* $schema:literal $name:ident { $($body:tt)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(deny_unknown_fields)]
        #[cfg_attr(feature = "schema", schemars(rename = $schema))]
        pub struct $name { $($body)* }
    };
}

/// The part on a serial route.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "ConstructionEndpoint"))]
pub enum Endpoint {
    /// A stepping lens unit.
    #[serde(rename = "lens-unit")]
    LensUnit(Box<LensUnit>),
    /// A display panel.
    #[serde(rename = "panel")]
    Panel {
        /// Panel options.
        options: PanelOptions,
    },
    /// A register file, with an optional clock.
    #[serde(rename = "registers")]
    Registers {
        /// Register file options.
        options: RegistersOptions,
    },
    /// An image stabilizer.
    #[serde(rename = "stabilizer")]
    Stabilizer {
        /// Stabilizer options.
        options: StabilizerOptions,
    },
    /// A command and data output stream.
    #[serde(rename = "command-data-output")]
    CommandDataOutput {
        /// Stream options.
        options: CommandDataOutputOptions,
    },
}

part! {
    /// A lens unit on a serial route.
    "ConstructionLensUnit" LensUnit {
        /// Completion interrupts.
        pub completion: Vec<Irqs>,
        /// Focus axis, when the lens drives a physical focus.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub focus: Option<Focus>,
        /// GPIO node.
        pub gpio: String,
        /// Built-in ND filter.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub nd: Option<NdFilter>,
        /// Aperture optics.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub optics: Option<Optics>,
        /// Lens unit options.
        pub options: LensunitOptions,
        /// Focus position wire.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub position: Option<String>,
        /// Pulse-output node.
        pub pulses: String,
    }
}

part! {
    /// Aperture optics: the output wire and `[position, f-number]` rows.
    "ConstructionOptics" Optics {
        /// ND filter wire, when the optics carry one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub nd: Option<String>,
        /// Aperture wire.
        pub output: String,
        /// `[position, f-number]` rows: a motor step position and its f-number.
        pub positions: Vec<(i64, f64)>,
    }
}

part! {
    /// Built-in ND filter.
    "ConstructionNdFilter" NdFilter {
        /// Aperture wire the filter scales.
        pub aperture: String,
        /// Transmission factor while inserted.
        pub factor: f64,
        /// Insert coil mask.
        pub insert_mask: u16,
        /// Register the filter reports through.
        pub register: u16,
        /// Remove coil mask.
        pub remove_mask: u16,
        /// Transmission wire the filter drives.
        pub transmission: String,
    }
}

part! {
    /// A motor's feedback counter.
    "ConstructionCounters" Counters {
        /// Counter channel.
        pub channel: u64,
        /// Divider.
        pub divider: u64,
    }
}

part! {
    /// A home sensor.
    "ConstructionHome" Home {
        /// Sensor pin.
        pub pin: Pin,
        /// Side of the threshold the sensor reads high.
        pub side: String,
        /// Threshold position.
        pub threshold: i64,
    }
}

part! {
    /// A lens motor.
    "ConstructionMotors" Motors {
        /// Feedback counters.
        pub counters: Vec<Counters>,
        /// Home sensor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub home: Option<Home>,
        /// Initial position.
        pub initial_position: i64,
        /// Settle ticks.
        pub settle_ticks: u64,
        /// Ticks per step.
        pub ticks_per_step: u64,
        /// Travel limits.
        pub travel_limits: Vec<i64>,
    }
}

part! {
    /// A phase encoder on GPIO pins.
    "ConstructionLensEncoder" LensEncoder {
        /// Encoder pins.
        pub pins: Vec<Pin>,
        /// Motor steps per encoder phase.
        pub steps_per_phase: u64,
    }
}

part! {
    /// A zoom axis.
    "ConstructionLensZoom" LensZoom {
        /// Feedback counter channel.
        pub counter_channel: u64,
        /// Counter edges per position.
        pub edge_scale: u64,
        /// Home sensor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub home: Option<Home>,
        /// Initial position.
        pub initial_position: i64,
        /// Pulse channel driving it.
        pub pulse_channel: u64,
        /// Travel limits.
        pub travel_limits: Vec<i64>,
    }
}

part! {
    /// Lens unit options.
    "ConstructionLensunitOptions" LensunitOptions {
        /// Phase encoder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub encoder: Option<LensEncoder>,
        /// Motors.
        pub motors: Vec<Motors>,
        /// Serial protocol.
        pub protocol: Protocol,
        /// Zoom axis.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub zoom: Option<LensZoom>,
    }
}

part! {
    /// Panel options.
    "ConstructionPanelOptions" PanelOptions {
        /// Used bit mask.
        pub used_mask: u64,
    }
}

part! {
    /// A register file's clock.
    "ConstructionOptionsClock" OptionsClock {
        /// Initial wall-clock seconds since 2000-01-01.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub initial_seconds: Option<u64>,
        /// Maximum seconds.
        pub maximum_seconds: u64,
        /// Clock registers.
        pub registers: Vec<u64>,
        /// Whether the clock runs at power-on.
        pub started: u64,
        /// Ticks per second.
        pub ticks_per_second: u64,
    }
}

part! {
    /// Register file options.
    "ConstructionRegistersOptions" RegistersOptions {
        /// Clock.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub clock: Option<OptionsClock>,
        /// Whether reads return register values.
        pub readable: bool,
        /// `[register, value]` rows.
        pub registers: Vec<Vec<u64>>,
        /// Status registers.
        pub status_registers: Vec<u64>,
    }
}

/// A named stabilizer operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(rename = "ConstructionStabilizerOperationName")
)]
pub enum StabilizerOperationName {
    /// A register write.
    #[serde(rename = "write")]
    Write,
    /// A select command.
    #[serde(rename = "select")]
    Select,
}

part! {
    /// The RAM bank a stabilizer write fills.
    "ConstructionRamBank" RamBank {
        /// RAM bank.
        pub bank: u64,
    }
}

part! {
    /// A write into a stabilizer RAM bank.
    "ConstructionRamWrite" RamWrite {
        /// The bank.
        pub ram_write: RamBank,
    }
}

/// A stabilizer command's operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
#[cfg_attr(
    feature = "schema",
    schemars(rename = "ConstructionStabilizerOperation")
)]
pub enum StabilizerOperation {
    /// A named operation.
    Named(StabilizerOperationName),
    /// A RAM bank write.
    RamWrite(RamWrite),
}

part! {
    /// A stabilizer command.
    "ConstructionStabilizerCommand" StabilizerCommand {
        /// Payload bits.
        pub bits: u64,
        /// Command code.
        pub code: u64,
        /// Operation.
        pub kind: StabilizerOperation,
    }
}

part! {
    /// Stabilizer options.
    "ConstructionStabilizerOptions" StabilizerOptions {
        /// Commands it accepts.
        pub commands: Vec<StabilizerCommand>,
        /// Status word.
        pub status: u64,
        /// Telemetry word.
        pub telemetry: u64,
    }
}

part! {
    /// Command and data output stream options.
    "ConstructionCommandDataOutputOptions" CommandDataOutputOptions {
        /// Command prefix byte.
        pub command_prefix: u64,
        /// Data prefix byte.
        pub data_prefix: u64,
        /// Payload bytes.
        pub payload_bytes: u64,
    }
}

part! {
    /// An SDIO module.
    "ConstructionModule" Module {
        /// Firmware bytes the module loads.
        pub firmware_bytes: u64,
        /// MT5931 replies.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub mt5931: Option<Mt5931>,
        /// Protocol.
        pub protocol: String,
    }
}

part! {
    /// MT5931 module replies.
    "ConstructionMt5931" Mt5931 {
        /// Capability reply bytes. Absent when the body's reply is not
        /// measured: the module then refuses the capability query (command
        /// 0x80).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub capability_reply: Option<Vec<u8>>,
        /// MAC address bytes.
        pub mac_address: Vec<u8>,
    }
}

part! {
    /// Sensor radiometric calibration.
    "ConstructionSensorCalibration" SensorCalibration {
        /// Color sample weights.
        pub color_sample_weights: Vec<u64>,
        /// Full-scale code.
        pub full_scale: u64,
        /// Reference white per color.
        pub reference_white: Vec<u64>,
        /// Exposure that saturates the sensor.
        pub saturation_lux_seconds: f64,
    }
}

part! {
    /// `1 + r2·r² + r4·r⁴` illumination falloff.
    "ConstructionRadialPolynomial" RadialPolynomial {
        /// r² coefficient.
        pub r2: f64,
        /// r⁴ coefficient.
        pub r4: f64,
    }
}

part! {
    /// Relative illumination across the image.
    "ConstructionIllumination" Illumination {
        /// Radial polynomial falloff.
        #[serde(rename = "radial-polynomial")]
        pub radial_polynomial: RadialPolynomial,
    }
}

part! {
    /// Lens projection onto the sensor.
    "ConstructionProjection" Projection {
        /// Focal length.
        pub focal_length_mm: f64,
        /// Focus wire.
        pub focus: String,
        /// Relative illumination.
        pub relative_illumination: Illumination,
        /// Sensor width.
        pub sensor_width_mm: f64,
        /// Subject distance.
        pub subject_distance_mm: f64,
    }
}

part! {
    /// Radiometric live frames.
    "ConstructionRadiometric" Radiometric {
        /// Aperture wire.
        pub aperture: String,
        /// Calibration.
        pub calibration: SensorCalibration,
        /// Exposure wire.
        pub exposure: String,
        /// Sensor frame wire.
        pub frames: String,
        /// Image parameter bank.
        pub parameters: String,
        /// Lens projection.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub projection: Option<Projection>,
    }
}

part! {
    /// The sensor's frame clock output.
    "ConstructionFrameClock" FrameClock {
        /// Frame period wire.
        pub output: String,
        /// Ticks per second.
        pub ticks_per_second: u64,
    }
}

part! {
    /// A rolling readout reference.
    "ConstructionRollingReference" RollingReference {
        /// Horizontal period.
        pub horizontal: u64,
        /// Lines.
        pub lines: u64,
        /// Sensor mode.
        pub mode: u64,
        /// Vertical period.
        pub vertical: u64,
    }
}

part! {
    /// The mechanical shutter.
    "ConstructionShutter" Shutter {
        /// `[f-number, seconds]` closing delays.
        pub closing_delay_seconds: Vec<Vec<f64>>,
    }
}

part! {
    /// Sensor readout options.
    "ConstructionSensorReadout" SensorReadout {
        /// Frames a mode change takes.
        pub mode_change_frames: u64,
        /// Pixel clock.
        pub pixel_clock_hz: u64,
        /// Preview field size.
        pub preview_field: Vec<u64>,
        /// Rolling readout references.
        pub rolling_references: Vec<RollingReference>,
        /// Mechanical shutter.
        pub shutter: Shutter,
    }
}

part! {
    /// Sensor controls: exposure, aperture, frame clock and readout.
    "ConstructionSensorControls" SensorControls {
        /// Aperture wire.
        pub aperture: String,
        /// Calibration.
        pub calibration: SensorCalibration,
        /// Exposure wire.
        pub exposure: String,
        /// Frame clock.
        pub frame_clock: FrameClock,
        /// Sensor kind.
        pub kind: String,
        /// Readout options.
        pub options: SensorReadout,
        /// Lens projection.
        pub projection: Projection,
    }
}

part! {
    /// Sensor geometry.
    "ConstructionSensorGeometry" SensorGeometry {
        /// Black level.
        pub black: u64,
        /// Color filter array.
        pub cfa: Vec<u64>,
        /// Full-scale code.
        pub full_scale: u64,
        /// Height.
        pub height: u64,
        /// Image area `[x, y, width, height]`.
        pub image_area: Vec<u64>,
        /// Reference white per color.
        pub reference_white: Vec<u64>,
        /// Width.
        pub width: u64,
    }
}

part! {
    /// A physical image sensor on the image input.
    "ConstructionPhysicalSensor" PhysicalSensor {
        /// Controls.
        pub controls: SensorControls,
        /// Sensor frame wire.
        pub frames: String,
        /// Geometry.
        pub options: SensorGeometry,
    }
}

/// The sensor on an image input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
#[cfg_attr(feature = "schema", schemars(rename = "ConstructionImageSensor"))]
pub enum ImageSensor {
    /// Its frame wire.
    Wire(String),
    /// The physical sensor.
    Physical(Box<PhysicalSensor>),
}

/// The shutter output of an image input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
#[cfg_attr(feature = "schema", schemars(rename = "ConstructionShutterOutput"))]
pub enum ShutterOutput {
    /// Its wire.
    Wire(String),
    /// Its output index.
    Index(u64),
}
