//! The camera description every front door opens a camera from, and the timed
//! inputs a command-line run applies.
//!
//! A host names a catalog body, optionally one of its firmwares, and the
//! session's own choices: settings, storage cards, scene, date, engine and how
//! the camera starts. The same description opens a camera from the MCP server,
//! the Python binding and the command line, whose `--actions` list holds the
//! inputs a run applies at guest times. Host paths in either are relative to
//! the directory of the file they were read from.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Parse JSON `text` as a `T`, naming the field a failure is at: `root.boot:
/// unknown variant ...` rather than only a line and column.
pub fn parse_json<T: serde::de::DeserializeOwned>(text: &str, root: &str) -> Result<T, String> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let value: T = serde_path_to_error::deserialize(&mut deserializer).map_err(|failure| {
        let path = failure.path().to_string();
        let at = if path == "." {
            root.to_owned()
        } else {
            format!("{root}.{path}")
        };
        format!("{at}: {}", failure.into_inner())
    })?;
    deserializer
        .end()
        .map_err(|failure| format!("{root}: {failure}"))?;
    Ok(value)
}

/// Schema URI of a [`CameraDescription`].
pub const CAMERA_SCHEMA_URI: &str =
    "https://fujimod.com/schemas/emulator-camera.generated.schema.json";
/// Schema URI of an [`Actions`] list.
pub const ACTIONS_SCHEMA_URI: &str =
    "https://fujimod.com/schemas/emulator-actions.generated.schema.json";

/// One camera to open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CameraDescription {
    /// Catalog body identity, for example `xh2s`.
    pub body: String,
    /// The body's firmware: a version such as `7.30`, a firmware identity
    /// such as `xh2s-730`, or `none` for an empty flash. Omitted, the newest
    /// firmware the catalog has for the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    /// Named camera settings the firmware's settings record writes before the
    /// first instruction, such as `{"language": "en", "setup": "done"}`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, String>,
    /// The card in the first SD slot. Omitted, one empty SD card is inserted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sd_card: Option<StorageCard>,
    /// The card in the second SD slot, on a body that has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sd_card_2: Option<StorageCard>,
    /// The card in the CFexpress Type B slot, on a body that has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfexpress_card: Option<StorageCard>,
    /// The camera clock at power-on, `YYYY-MM-DDTHH:MM:SS` local time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// Host path of a scene document the sensor sees, in place of the run's
    /// declared scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    /// The picture the camera sees: `bars` for colour bars, `video:…` or
    /// `fifo:…` for a live source, `none` for the flat stand-in, and otherwise
    /// the host path of an uncompressed 24- or 32-bit BMP, relative to the
    /// description. Omitted, the flat stand-in. An unreadable BMP refuses the
    /// open. It can be changed while the camera runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// How bright the picture is, in stops relative to the sensor model's
    /// reference: a picture holds relative levels only, so a scene meant to be
    /// as bright or as dim as a real one (a RAF's own scene, at the brightness
    /// the camera metered) declares it here. Finite, within ±30. Omitted, 0.
    /// It can be changed while the camera runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture_ev: Option<f64>,
    /// The lens position at which the picture is in focus: `N` in lens units,
    /// or `N%` of the lens travel from its low end. A position outside the
    /// travel cannot be reached, which is how a run asks for an autofocus
    /// failure. Omitted, the picture is in focus at every lens position. It
    /// can be changed while the camera runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture_focus: Option<String>,
    /// A virtual MT5931 access point and its attached network, using the
    /// options validated by the Wi-Fi model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_point: Option<serde_json::Map<String, serde_json::Value>>,
    /// A virtual phone that joins the camera's own MT5931 network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<serde_json::Map<String, serde_json::Value>>,
    /// Host path of the lens on an EXR II body's X-mount, relative to the
    /// description: a JSON lens description whose identification record and
    /// catalogs are binary files beside it. Omitted, the mount is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    /// Scheduler engine: `unicorn` or `hypervisor`. Omitted, the run's engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// CPU execution policy. Omitted, `exact`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_policy: Option<ExecutionPolicyName>,
    /// How the camera starts with FujiMod. Omitted, `stock`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot: Option<BootPreset>,
    /// Hold a power-on combination from the body's controls, such as `sd`,
    /// `firmware_update` or `service`, from power-on. A `stock` boot only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<String>,
    /// Start at the native loader with a RAM image at address zero, in place
    /// of the boot ROM. A `stock` boot only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader_image: Option<LoaderImage>,
    /// Host path of a saved image of the internal flash's stage-1 blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash_image: Option<String>,
    /// Host path of a saved committed internal-flash image, restored before
    /// the first instruction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nand_image: Option<String>,
    /// The firmware's update and boot ROM as host files, in place of the
    /// firmware library's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware_files: Option<FirmwareFiles>,
    /// Host path of the application startup plan an X-Processor 4 or
    /// X-Processor Pro firmware starts from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application_plan: Option<String>,
    /// External face detector results in place of the passive face bank:
    /// `empty`, `box64x20` or `box172x120`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_result_profile: Option<crate::RunFaceResultProfile>,
    /// Microphone input the guest's audio receive channel reads:
    /// `declared-silent-stereo-pcm48000`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_input_profile: Option<crate::RunAudioInputProfile>,
    /// Virtual ticks of one RAW readback, in place of the body's still
    /// readout timing; movie readout reads a smaller frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_readback_ticks: Option<u64>,
    /// Virtual ticks of one image output DMA, in place of the body's timing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_work_data_ticks: Option<u64>,
    /// Physical RAM ranges whose accesses the processors' data-cache model
    /// follows, so a stale or dirty line exposed through the uncached alias of
    /// that memory is refused. Omitted, nothing is checked (every load and
    /// store of a checked range takes a slow path). A checked camera runs the
    /// Unicorn CPU backend, boots without the boot cache, and is EXR II only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data_cache_checked: Vec<DataCacheRange>,
    /// Charge each processor's data-cache fills and write-backs to its
    /// virtual time, at the cycles the body's catalog record declares.
    /// Omitted, false. Every load and store to RAM then takes a slow path;
    /// a timed camera runs the Unicorn CPU backend, boots without the boot
    /// cache, and is EXR II only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub data_cache_timing: bool,
    /// Catalog overlays of the firmware's run configuration.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlays: Vec<String>,
    /// Run to REC before returning. Omitted, true; false returns before the
    /// first instruction with the power-on holds applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_to_rec: Option<bool>,
    /// Restore a saved boot with the same inputs, and save this one. Omitted,
    /// true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_cache: Option<bool>,
    /// Host path of a checkpoint file to restore instead of booting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
}

/// A physical RAM range: `size` bytes from `address`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DataCacheRange {
    /// First byte of the range.
    pub address: u64,
    /// Length in bytes; at least one.
    pub size: u64,
}

/// A CPU execution policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionPolicyName {
    /// Deterministic: runs compare instruction for instruction.
    Exact,
    /// Faster where the result cannot differ.
    Interactive,
}

/// How a camera starts with FujiMod.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum BootPreset {
    /// The firmware installed in internal flash.
    Stock,
    /// FujiMod loaded from the SD card by the boot ROM; the card is
    /// `sd_card`, or the current release card when it names no contents.
    SdCard,
    /// FujiMod started from the SD card's autostart installer in internal
    /// flash.
    Autostart,
}

/// A card in one of the body's storage slots.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StorageCard {
    /// Whether the card is in the slot at power-on. Omitted, true.
    #[serde(default = "yes")]
    pub present: bool,
    /// Whether the card's write-protect switch is set. Omitted, false.
    #[serde(default)]
    pub write_protected: bool,
    /// Files on a freshly formatted card, by their full path on the card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<BTreeMap<String, CardFile>>,
    /// Host path of a folder whose tree becomes the card's files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    /// Host path of a raw card image, read without being written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// FAT geometry for a freshly formatted card, in place of the run's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<CardLayout>,
    /// Guest ticks the modeled host charges for each data transfer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer_ticks: Option<u64>,
    /// The modeled SD host's initialization fault.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialization_fault: Option<CardInitializationFault>,
}

/// How the modeled SD host fails a card's initialization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CardInitializationFault {
    /// No fault.
    None,
    /// CMD8 completes with a command timeout and no response.
    RejectCmd8,
    /// This many CMD8 responses, then one CMD8 times out.
    RejectCmd8OnceAfter(u32),
    /// As `reject_cmd8_once_after`, and every CMD3 in stand-by times out, so
    /// the host must identify the card again.
    RejectStandbyCmd3AndCmd8OnceAfter(u32),
}

impl Default for StorageCard {
    fn default() -> Self {
        Self {
            present: true,
            write_protected: false,
            files: None,
            directory: None,
            image: None,
            layout: None,
            transfer_ticks: None,
            initialization_fault: None,
        }
    }
}

fn yes() -> bool {
    true
}

/// One file on a card: a host file, or its bytes in base64.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum CardFile {
    /// A host file.
    Source {
        /// Host path of the file.
        source: String,
    },
    /// Bytes the host already holds.
    Bytes {
        /// The file's bytes, base64-encoded.
        bytes: String,
    },
}

/// A declared FAT geometry for a freshly formatted card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CardLayout {
    /// Sectors on the blank card.
    pub sectors: u32,
    /// One to eleven ASCII bytes.
    pub label: String,
    /// First sector of the FAT partition.
    pub partition_start: u32,
    /// Sectors per FAT cluster: a power of two from 1 to 128.
    pub sectors_per_cluster: u8,
}

/// A RAM image the native loader starts from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LoaderImage {
    /// Host path of the image.
    pub path: String,
    /// SHA-256 of the image, which the open checks.
    pub sha256: String,
}

/// The firmware's two files as host paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FirmwareFiles {
    /// The stock update file.
    pub update: String,
    /// The boot ROM capture, for a firmware whose start runs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_rom: Option<String>,
}

/// The inputs a run applies, in any order; each names its guest time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(transparent)]
pub struct Actions(pub Vec<Action>);

/// One input at a guest time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Action {
    /// Guest milliseconds after the run starts.
    pub at_ms: u64,
    /// What happens then.
    #[serde(flatten)]
    pub input: ActionInput,
}

/// An input a run applies, named as the MCP server's input tools name it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ActionInput {
    /// Press a key and release it after `hold_ms`.
    Press(Press),
    /// Press a key and keep it down until a `release`.
    Hold(Control),
    /// Release a held key.
    Release(Control),
    /// Move a dial, switch or lever to a named position.
    Set(ControlPosition),
    /// Drive a GPIO input pin.
    Gpio(GpioLevel),
    /// Write a 32-bit word to physical memory.
    Poke(MemoryWord),
    /// Move a declared input word of the power peer.
    PowerInput(PowerWord),
    /// Set an ADC channel's sample, as the body's converter reads it.
    Adc(AdcSample),
    /// Connect an HDMI sink to the body's HDMI connector.
    Hdmi(HdmiSink),
    /// Plug a USB cable from a data host into the body's USB port.
    Usb(UsbCable),
    /// Enumerate the body's USB port as a host does once the cable is in:
    /// reset, device and configuration descriptors, strings.
    UsbEnumerate(UsbEnumerate),
    /// Change the picture the camera sees, in the forms of the camera
    /// description's `picture`; a BMP path is relative to the action list.
    Picture(String),
    /// Change how bright the picture is, in stops (the camera description's
    /// `picture_ev`).
    PictureEv(f64),
    /// Change where the picture is in focus (the camera description's
    /// `picture_focus`); `none` puts it in focus at every lens position.
    PictureFocus(String),
    /// After the enumeration, open an ff80 session on the USB port and read
    /// the device information (no memory access).
    Ff80Identify(Ff80Identify),
    /// After the ff80 identification, read a physical memory range over ff80
    /// and report its SHA-256 (compared with `sha256` when given).
    Ff80Read(Ff80Read),
}

/// A key press and its hold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Press {
    /// The key's catalog name, such as `MENU_OK`.
    pub control: String,
    /// Guest milliseconds the key stays down. Omitted, 150.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<u64>,
}

/// A key by its catalog name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Control {
    /// The key's catalog name, such as `MENU_OK`.
    pub control: String,
}

/// A dial, switch or lever and its position.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ControlPosition {
    pub control: String,
    pub position: String,
}

/// A GPIO input level.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GpioLevel {
    pub port: u8,
    pub pin: u8,
    pub high: bool,
}

/// A word written to physical memory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MemoryWord {
    /// Four-byte aligned physical address.
    pub address: u64,
    pub value: u32,
}

/// A declared input word of the power peer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PowerWord {
    pub register: u8,
    pub value: u16,
}

/// An ADC channel and the sample it reads until the next change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AdcSample {
    /// The body's ADC channel.
    pub channel: u8,
    /// The sample the channel reads until the next change.
    pub sample: u16,
}

/// An HDMI sink on the body's connector.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HdmiSink {
    /// Whether the sink is connected; only connecting is modeled.
    pub connected: bool,
}

/// A USB cable from a data host on the body's USB port.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UsbCable {
    /// Whether the cable is plugged in; only plugging in is modeled.
    pub connected: bool,
}

/// A host's enumeration of the USB port; it takes no options.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UsbEnumerate {}

/// An ff80 identification right after the USB enumeration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Ff80Identify {}

/// A memory range read over ff80.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Ff80Read {
    pub address: u32,
    pub size: u32,
    /// Expected SHA-256 of the range, lowercase hex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}
