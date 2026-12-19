use fujimod_emulator_devices::exr2::{clock, gpio, irq, pulse};
use fujimod_emulator_devices::{bus::InterruptLine, graph::Mapping};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BootEntry {
    Rom,
    Loader,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema: u32,
    pub boot_entry: BootEntry,
    pub wires: BTreeMap<String, WireKind>,
    pub nodes: Vec<Node>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardPins {
    pub gpio: String,
    pub detect: fujimod_emulator_devices::parts::pins::Pin,
    pub present_high: bool,
    pub protect: fujimod_emulator_devices::parts::pins::Pin,
    pub protected_high: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WireKind {
    LogicLevel(bool),
    FramePeriod,
    ImageGrid,
    Focus,
    Exposure,
    Aperture,
    SoftwarePulse,
    Parameters,
    MemoryOutputs,
    Stream,
    OutputChannels,
    IrqRoutes,
    PhaseEdges,
    BridgeRegisters,
    OpticalPosition,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub name: String,
    pub boot_entries: Vec<BootEntry>,
    pub windows: Vec<Mapping>,
    pub dependencies: Vec<String>,
    pub model: Model,
}
/// Clock-gate bits a block needs before its registers answer: the `clock`
/// node's latch word at byte `offset` must hold every bit of `mask`. Other
/// accesses are refused as unclocked, and stop the run when `stall` is set.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatchClockGate {
    pub clock: String,
    pub offset: u32,
    pub mask: u32,
    pub block: String,
    pub stall: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    pub implementation: String,
    pub options: serde_json::Value,
    pub references: BTreeMap<String, String>,
    pub wires: Vec<String>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Card {
    Blank {
        options: serde_json::Value,
    },
    Formatted {
        options: serde_json::Value,
        files: String,
    },
    Retained {
        input: String,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sensor {
    pub options: serde_json::Value,
    pub frames: String,
    pub controls: Option<SensorControls>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SensorControls {
    Xtrans16 {
        options: serde_json::Value,
        calibration: serde_json::Value,
        exposure: String,
        aperture: String,
        projection: Option<serde_json::Value>,
        frame_clock: Option<serde_json::Value>,
    },
    /// Store-only (register high, register low, value) records; no radiometry.
    RegisterRecords {},
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
// Plans are deserialized once and converted immediately; boxing the largest
// field would buy nothing and would change how a missing field is accepted.
#[allow(clippy::large_enum_variant)]
pub enum SerialEndpoint {
    #[serde(rename = "lens-unit")]
    LensUnit {
        options: serde_json::Value,
        pulses: String,
        gpio: String,
        completion: [InterruptLine; 2],
        position: Option<String>,
        optics: Option<Iris>,
        focus: Option<FocusAxis>,
        #[serde(default)]
        nd: Option<NdFilter>,
    },
    Stabilizer {
        options: serde_json::Value,
    },
    Registers {
        options: serde_json::Value,
    },
    WakeRegisters {
        options: serde_json::Value,
        clock: String,
        ticks_per_second: u64,
    },
    Panel {
        options: serde_json::Value,
    },
    CommandDataOutput {
        options: serde_json::Value,
    },
    Fixed {
        options: serde_json::Value,
    },
    WordRegisters {
        options: serde_json::Value,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Iris {
    pub output: String,
    pub positions: Vec<(i64, f64)>,
    /// Optional ND transmission wire (factor on f-number squared, 1 = no filter).
    #[serde(default)]
    pub nd: Option<String>,
}
/// A built-in ND filter on a lens-unit output register: `insert_mask` / `remove_mask`
/// coil pulses move it; while it is in, `transmission` holds `factor` and the
/// `aperture` wire (f-number squared) is scaled by it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NdFilter {
    pub register: u16,
    pub insert_mask: u16,
    pub remove_mask: u16,
    pub factor: f64,
    pub aperture: String,
    pub transmission: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FocusAxis {
    pub output: String,
    pub infinity_position: i64,
    pub steps_per_mm: f64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SerialRoute {
    pub options: serde_json::Value,
    pub gpio: String,
    pub endpoint: SerialEndpoint,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoftwareOutput {
    pub line: u32,
    pub pulse: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputSignal {
    pub gpio: String,
    pub selection: fujimod_emulator_devices::parts::pins::Selection,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
// As above: a transient deserialization value, not a stored plan.
#[allow(clippy::large_enum_variant)]
pub enum Model {
    Power {
        options: super::serial::Options,
        gpio: String,
    },
    Lz {
        options: serde_json::Value,
        base: u64,
        controllers: Vec<String>,
    },
    MemoryDma {
        options: serde_json::Value,
        base: u64,
        routes: String,
    },
    SdhciClocks {
        words: Vec<(u64, u64)>,
    },
    Usb {
        options: serde_json::Value,
        cable: String,
        #[serde(default)]
        endpoints: serde_json::Value,
    },
    Scanout {
        options: serde_json::Value,
    },
    SerialAudioDuplex {
        options: serde_json::Value,
        routes: String,
    },
    SerialAudioReceiver {
        options: serde_json::Value,
        routes: String,
    },
    SerialAudioTransmitter {
        options: serde_json::Value,
        sinks: serde_json::Value,
        routes: String,
    },
    SerialDmaLink {
        options: serde_json::Value,
        input: serde_json::Value,
    },
    XMountLens {
        transport: serde_json::Value,
        pins: serde_json::Value,
        gpio: String,
        controllers: Vec<String>,
        /// The lens description file of the lens on the mount, a run input;
        /// absent, the mount is empty.
        #[serde(default)]
        lens: Option<std::path::PathBuf>,
    },
    SerialDma {
        options: serde_json::Value,
    },
    ImageCombination {
        options: serde_json::Value,
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
    },
    I2c {
        options: serde_json::Value,
        controllers: Vec<String>,
        cable: Option<String>,
        bridge: Option<String>,
    },
    VectorGpu {
        options: serde_json::Value,
        controllers: Vec<String>,
    },
    Nand {
        options: serde_json::Value,
        medium: String,
        #[serde(default)]
        clock_gate: Option<String>,
    },
    ExternalFrames {
        options: serde_json::Value,
        sensor_clock: Option<String>,
        images: String,
        statistics: String,
        activity: Option<InputSignal>,
        position: Option<String>,
        radiometric: Option<serde_json::Value>,
        phase_edges: Option<String>,
        frame_period: Option<String>,
    },
    DisplayTiming {
        options: serde_json::Value,
        clock: String,
        controllers: Vec<String>,
    },
    Dram {
        options: serde_json::Value,
    },
    DramPhy {
        options: serde_json::Value,
    },
    Reset {
        options: serde_json::Value,
    },
    #[serde(rename = "block-98000")]
    Block98000 {
        options: serde_json::Value,
        wiring: serde_json::Value,
    },
    ExrSystemControl {
        options: serde_json::Value,
        wiring: serde_json::Value,
    },
    ExrClocks {
        options: serde_json::Value,
    },
    ExrMemoryInterface,
    Clocks {
        options: clock::Options,
    },
    #[serde(rename = "exr2-interrupt-controller")]
    InterruptController {
        options: irq::Options,
        core: usize,
        base: u64,
        routes: Option<String>,
        software: Vec<SoftwareOutput>,
    },
    CoreRelease {
        options: serde_json::Value,
        core: usize,
        request: String,
    },
    #[serde(rename = "exr2-system-timers")]
    Timers {
        options: serde_json::Value,
        controllers: Vec<String>,
    },
    Adc {
        options: serde_json::Value,
    },
    Gpio {
        options: gpio::Options,
        irqs: Vec<gpio::InputIrq>,
    },
    ContactActuator {
        options: serde_json::Value,
        gpio: String,
    },
    ContactCam {
        options: serde_json::Value,
        gpio: String,
        /// Logic-level wire whose rising edge releases the cam's latch.
        #[serde(default)]
        release: Option<String>,
    },
    #[serde(rename = "exr2-pulse")]
    PulseUnit {
        options: pulse::Options,
        irqs: [Option<InterruptLine>; 12],
    },
    SerialChannel {
        options: serde_json::Value,
        gpio: String,
        endpoint: SerialEndpoint,
    },
    SpiController {
        routes: Vec<SerialRoute>,
    },
    GpioContactResponse {
        options: serde_json::Value,
        gpio: String,
    },
    Encoder {
        options: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gpio: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        adc: Option<String>,
        counter: Option<String>,
    },
    #[serde(rename = "i2c-motor-bridge")]
    I2cMotorBridge {
        options: serde_json::Value,
        registers: String,
        pulses: String,
        gpio: String,
        clock_irq: InterruptLine,
        /// Iris driven by this bridge: physical position to f-number.
        #[serde(default)]
        optics: Option<Iris>,
    },
    Block86000 {
        options: pulse::block86000::Options,
    },
    #[serde(rename = "register-stub")]
    RegisterStub {
        options: fujimod_emulator_devices::exr::register_stub::Options,
        #[serde(default)]
        clock_gate: Option<LatchClockGate>,
    },
    ExrAdc {
        options: fujimod_emulator_devices::exr::adc::Options,
    },
    #[serde(rename = "exr-command-gpu")]
    ExrCommandGpu {
        options: fujimod_emulator_devices::exr::command_gpu::Options,
        /// Completion interrupt output for lists that ask for one.
        #[serde(default)]
        irq: Option<InterruptLine>,
    },
    #[serde(rename = "exr-display-pipe")]
    ExrDisplayPipe {
        options: fujimod_emulator_devices::exr::display_pipe::Options,
        irq: Option<InterruptLine>,
        layer_irq: Option<InterruptLine>,
    },
    Companion {
        options: serde_json::Value,
    },
    Fe80Processing {
        transport: serde_json::Value,
        options: serde_json::Value,
        frames: String,
        routes: String,
    },
    Formatter {
        options: serde_json::Value,
    },
    Hdmi {
        options: serde_json::Value,
        sink: String,
        hot_plug: InterruptLine,
    },
    HdmiSink {
        options: serde_json::Value,
    },
    SerialAudio {
        options: serde_json::Value,
        sinks: serde_json::Value,
    },
    SdHost {
        options: serde_json::Value,
        #[serde(default)]
        clock_gate: Option<String>,
        card: Card,
        pins: Option<CardPins>,
        present: bool,
        protected: bool,
        irq: InterruptLine,
    },
    /// The SATA host, and the card slot behind a declared card bridge.
    SataHost {
        #[serde(default)]
        options: serde_json::Value,
        #[serde(default)]
        card: Option<Card>,
        #[serde(default)]
        pins: Option<CardPins>,
        #[serde(default)]
        present: bool,
        #[serde(default)]
        protected: bool,
        #[serde(default)]
        irq: Option<fujimod_emulator_devices::exr2::irq_routes::Irq>,
    },
    SdioHost {
        options: serde_json::Value,
        module: serde_json::Value,
        irq: InterruptLine,
    },
    UsbEndpoints {
        options: serde_json::Value,
        irq: InterruptLine,
        dma_irq: InterruptLine,
        ram_bytes: u64,
    },
    ImageInput {
        options: serde_json::Value,
        phase_irqs: [fujimod_emulator_devices::exr2::irq_routes::Irq; 3],
        raw_irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
        readback_irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
        shutter_output: Option<usize>,
        sensor: Option<Sensor>,
        parameters: Option<String>,
        memory_outputs: Option<String>,
        statistics_grid: Option<String>,
        frame_period: Option<String>,
        edges: String,
        /// Logic-level wires each comparator output drives: high once it
        /// fires, low when started again.
        #[serde(default)]
        comparator_outputs: [Option<String>; 6],
    },
    OutputChannel {
        options: serde_json::Value,
        base: u64,
        irq: u32,
        channel: usize,
        channels: String,
        routes: String,
        frames: String,
        memory_outputs: Option<String>,
    },
    Statistics {
        options: serde_json::Value,
        routes: String,
        frames: String,
        images: String,
        grid: Option<String>,
    },
    PhaseDetection {
        options: serde_json::Value,
        routes: String,
    },
    WindowAnalysis {
        options: serde_json::Value,
        routes: String,
    },
    Parameters {
        options: serde_json::Value,
        bank: String,
    },
    RawConversion {
        options: serde_json::Value,
    },
    Prefilter {
        options: serde_json::Value,
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
    },
    RawStatistics {
        options: serde_json::Value,
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
    },
    StillProcessor {
        options: serde_json::Value,
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
    },
    Scaler {
        options: serde_json::Value,
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
    },
    Warp {
        options: serde_json::Value,
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
        stream: String,
    },
    ImageTransfer {
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
    },
    AvcCodec {
        options: serde_json::Value,
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
    },
    JpegEncoder {
        options: serde_json::Value,
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
        stream: String,
    },
    JpegDecoder {
        options: serde_json::Value,
        irq: fujimod_emulator_devices::exr2::irq_routes::Irq,
    },
    /// EXR Pro JPEG codec page and its DMA page; options carry both bases and both interrupts.
    ExrProJpeg {
        options: serde_json::Value,
    },
    Block11000 {
        options: serde_json::Value,
    },
    FaceDetector {
        options: serde_json::Value,
        #[serde(default)]
        routes: Option<String>,
    },
    FaceResults {
        profile: serde_json::Value,
        routes: String,
    },
    Adapter {
        adapter: Adapter,
    },
}

impl Model {
    /// The plan's kind tag, which selects the constructor.
    pub fn kind(&self) -> &'static str {
        match self {
            Model::Power { .. } => "power",
            Model::Lz { .. } => "lz",
            Model::MemoryDma { .. } => "memory-dma",
            Model::SdhciClocks { .. } => "sdhci-clocks",
            Model::Usb { .. } => "usb",
            Model::Scanout { .. } => "scanout",
            Model::SerialAudioDuplex { .. } => "serial-audio-duplex",
            Model::SerialAudioReceiver { .. } => "serial-audio-receiver",
            Model::SerialAudioTransmitter { .. } => "serial-audio-transmitter",
            Model::SerialDmaLink { .. } => "serial-dma-link",
            Model::XMountLens { .. } => "x-mount-lens",
            Model::SerialDma { .. } => "serial-dma",
            Model::ImageCombination { .. } => "image-combination",
            Model::I2c { .. } => "i2c",
            Model::VectorGpu { .. } => "vector-gpu",
            Model::Nand { .. } => "nand",
            Model::ExternalFrames { .. } => "external-frames",
            Model::DisplayTiming { .. } => "display-timing",
            Model::Dram { .. } => "dram",
            Model::DramPhy { .. } => "dram-phy",
            Model::Reset { .. } => "reset",
            Model::Block98000 { .. } => "block-98000",
            Model::ExrSystemControl { .. } => "exr-system-control",
            Model::ExrClocks { .. } => "exr-clocks",
            Model::ExrMemoryInterface => "exr-memory-interface",
            Model::Clocks { .. } => "clocks",
            Model::InterruptController { .. } => "exr2-interrupt-controller",
            Model::CoreRelease { .. } => "core-release",
            Model::Timers { .. } => "exr2-system-timers",
            Model::Adc { .. } => "adc",
            Model::Gpio { .. } => "gpio",
            Model::ContactActuator { .. } => "contact-actuator",
            Model::ContactCam { .. } => "contact-cam",
            Model::PulseUnit { .. } => "exr2-pulse",
            Model::SerialChannel { .. } => "serial-channel",
            Model::SpiController { .. } => "spi-controller",
            Model::GpioContactResponse { .. } => "gpio-contact-response",
            Model::Encoder { .. } => "encoder",
            Model::I2cMotorBridge { .. } => "i2c-motor-bridge",
            Model::Block86000 { .. } => "block86000",
            Model::RegisterStub { .. } => "register-stub",
            Model::ExrAdc { .. } => "exr-adc",
            Model::ExrCommandGpu { .. } => "exr-command-gpu",
            Model::ExrDisplayPipe { .. } => "exr-display-pipe",
            Model::Companion { .. } => "companion",
            Model::Fe80Processing { .. } => "fe80-processing",
            Model::Formatter { .. } => "formatter",
            Model::Hdmi { .. } => "hdmi",
            Model::HdmiSink { .. } => "hdmi-sink",
            Model::SerialAudio { .. } => "serial-audio",
            Model::SdHost { .. } => "sd-host",
            Model::SataHost { .. } => "sata-host",
            Model::SdioHost { .. } => "sdio-host",
            Model::UsbEndpoints { .. } => "usb-endpoints",
            Model::ImageInput { .. } => "image-input",
            Model::OutputChannel { .. } => "output-channel",
            Model::Statistics { .. } => "statistics",
            Model::PhaseDetection { .. } => "phase-detection",
            Model::WindowAnalysis { .. } => "window-analysis",
            Model::Parameters { .. } => "parameters",
            Model::RawConversion { .. } => "raw-conversion",
            Model::Prefilter { .. } => "prefilter",
            Model::RawStatistics { .. } => "raw-statistics",
            Model::StillProcessor { .. } => "still-processor",
            Model::Scaler { .. } => "scaler",
            Model::Warp { .. } => "warp",
            Model::AvcCodec { .. } => "avc-codec",
            Model::ImageTransfer { .. } => "image-transfer",
            Model::JpegEncoder { .. } => "jpeg-encoder",
            Model::JpegDecoder { .. } => "jpeg-decoder",
            Model::ExrProJpeg { .. } => "exr-pro-jpeg",
            Model::Block11000 { .. } => "block11000",
            Model::FaceDetector { .. } => "face-detector",
            Model::FaceResults { .. } => "face-results",
            Model::Adapter { .. } => "adapter",
        }
    }

    /// Whether a plan node of `kind` carries an options object.
    ///
    /// Every model variant reads `options` except these structural ones, whose
    /// fields are entirely declared by the construction topology.
    pub fn carries_options(kind: &str) -> bool {
        !matches!(
            kind,
            "adapter"
                | "face-results"
                | "image-transfer"
                | "sdhci-clocks"
                | "spi-controller"
                | "x-mount-lens"
        )
    }
}

impl Model {
    /// The block name and stall policy of a node whose MMIO windows the board
    /// gates on a declared clock.
    pub fn mmio_clock_gate(&self) -> Option<(String, bool)> {
        match self {
            Self::RegisterStub {
                clock_gate: Some(gate),
                ..
            } => Some((gate.block.clone(), gate.stall)),
            _ => None,
        }
    }

    pub fn node_references(&self) -> Vec<&str> {
        let mut refs = vec![];
        match self {
            Self::RegisterStub {
                clock_gate: Some(gate),
                ..
            } => refs.push(gate.clock.as_str()),
            Self::Power { gpio, .. }
            | Self::ContactActuator { gpio, .. }
            | Self::ContactCam { gpio, .. } => refs.push(gpio.as_str()),
            Self::Nand {
                clock_gate: Some(clock),
                ..
            } => refs.push(clock.as_str()),
            Self::SataHost {
                pins: Some(pins), ..
            } => refs.push(pins.gpio.as_str()),
            Self::SdHost {
                pins, clock_gate, ..
            } => {
                if let Some(pins) = pins {
                    refs.push(pins.gpio.as_str());
                }
                if let Some(clock) = clock_gate {
                    refs.push(clock.as_str());
                }
            }
            Self::ExternalFrames {
                activity: Some(signal),
                ..
            } => refs.push(signal.gpio.as_str()),
            Self::DisplayTiming {
                clock, controllers, ..
            } => {
                refs.push(clock.as_str());
                refs.extend(controllers.iter().map(String::as_str));
            }
            Self::Timers { controllers, .. }
            | Self::Lz { controllers, .. }
            | Self::VectorGpu { controllers, .. }
            | Self::I2c { controllers, .. } => {
                refs.extend(controllers.iter().map(String::as_str));
            }
            Self::SerialChannel { gpio, endpoint, .. } => {
                refs.push(gpio.as_str());
                match endpoint {
                    SerialEndpoint::LensUnit { pulses, gpio, .. } => {
                        refs.extend([pulses.as_str(), gpio.as_str()])
                    }
                    SerialEndpoint::WakeRegisters { clock, .. } => refs.push(clock.as_str()),
                    _ => {}
                }
            }
            Self::SpiController { routes } => {
                for route in routes {
                    refs.push(route.gpio.as_str());
                    match &route.endpoint {
                        SerialEndpoint::LensUnit { pulses, gpio, .. } => {
                            refs.extend([pulses.as_str(), gpio.as_str()])
                        }
                        SerialEndpoint::WakeRegisters { clock, .. } => refs.push(clock.as_str()),
                        _ => {}
                    }
                }
            }
            Self::XMountLens {
                gpio, controllers, ..
            } => {
                refs.push(gpio.as_str());
                refs.extend(controllers.iter().map(String::as_str));
            }
            Self::GpioContactResponse { gpio, .. } => refs.push(gpio.as_str()),
            Self::Encoder {
                gpio, adc, counter, ..
            } => {
                refs.extend(gpio.as_deref());
                refs.extend(adc.as_deref());
                refs.extend(counter.as_deref());
            }
            Self::I2cMotorBridge { pulses, gpio, .. } => {
                refs.extend([pulses.as_str(), gpio.as_str()])
            }
            Self::Hdmi { sink, .. } => refs.push(sink.as_str()),
            Self::Adapter { adapter } => {
                refs.extend(adapter.references.values().map(String::as_str))
            }
            _ => (),
        }
        refs
    }
}
