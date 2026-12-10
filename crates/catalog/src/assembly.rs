//! Physical attachments and reusable endpoint protocols for camera assemblies.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::provenance::Evidence;

/// Additional body-specific physical wiring.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct BodyHardware {
    /// The board: its device list and the controllers, imaging and controls
    /// it models. A body has one, the same every time it is opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "BodyBoard | null")
    )]
    pub board: Option<crate::profiles::BodyBoard>,
    /// The reset inputs the board rests at when it powers on: switch and pad
    /// levels, battery and control ADC levels and the companion parts' replies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "Record<string, unknown> | null")
    )]
    pub reset_inputs: Option<fujimod_catalog_run_inputs::HardwareReset>,
    /// The processor's resting startup inputs: pad, ADC, power and serial
    /// levels by block and part. Cable and card state here is the resting one;
    /// a camera description connects or inserts them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        all(target_arch = "wasm32", not(target_os = "emscripten")),
        tsify(type = "RunInputs | null")
    )]
    pub inputs: Option<fujimod_catalog_run_inputs::RunInputs>,
    /// Per-byte times of the control buses; none is measured.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bus_byte_times: Vec<fujimod_catalog_run_inputs::RunBusByteTime>,
    /// Serial blocks emulated with the polled transport in place of their full model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub polled_serial_blocks: Vec<String>,
    /// Imaging input blocks whose word 15 reports idle while their run bit is
    /// clear: an inferred stand-in the recording task waits for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub idle_status_blocks: Vec<String>,
    /// MOVDC blocks that finish the frame in progress when the start bit is cleared (cause bit
    /// 0 at its end, no next frame) instead of dropping it: the stop the firmware's frame count
    /// waits for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_end_stop_blocks: Vec<String>,
    /// Serial blocks whose companion interrupt line is unknown and never
    /// observed (no pending-register read); a raised interrupt reaches no input.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unobserved_interrupt_blocks: Vec<String>,
    /// SD clock dividers the stock driver programs; a faster clock than its step refuses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sd_clock_steps: Vec<fujimod_catalog_run_inputs::RunSdClockSteps>,
    /// Serial endpoints and their processor-side connections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub serial_attachments: Vec<SerialAttachment>,
    /// Connections between GPIO output and input pads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gpio_feedback: Vec<GpioFeedback>,
    /// Named keypad positions and their declared analog sample levels.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keypad_samples: BTreeMap<String, u16>,
    /// Body connections carrying thermal sensor voltages.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thermal_connection_ids: Vec<String>,
    /// The lens mount's serial controller, connector pads and mounted lens, when the body has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_mount: Option<LensMount>,
    /// An XP4 SPI controller, its lens connector and its pad-to-GIC ready route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp4_lens_mount: Option<Xp4LensMount>,
    /// The sensor-shift stage, its position sensor's capture channel and its coil drive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stabilizer: Option<StabilizerMount>,
    /// A fixed lens's focus motor that the companion core servos: its drive, encoder and
    /// home pad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_servo: Option<FocusServo>,
    /// General-timer channels the command dials clock with their detent pulses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dial_counters: Option<DialCounters>,
    /// Addresses the firmware reads to drain the bus past this body's DRAM map.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bus_drain: Vec<BusDrain>,
    /// Removable-card slots wired to SoC card hosts and their contacts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub card_slots: Vec<CardSlotWiring>,
}

/// A removable-card slot on one SoC card host: the contacts the host's slot drives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct CardSlotWiring {
    /// SoC card-host block the slot belongs to.
    pub controller_id: String,
    /// Connection whose one GPIO pad is at its active level while a card is inserted.
    pub detect_connection_id: String,
}

/// One discarded read the firmware issues to drain its write buffers: the
/// first address past the body's DRAM map, which only the board knows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct BusDrain {
    /// Physical address of the four-byte read; word aligned.
    pub address: u64,
    /// SoC processors whose firmware issues the read.
    pub processor_ids: Vec<String>,
    /// Evidence the address comes from.
    pub basis: String,
}

/// A physical serial endpoint attached to one SoC controller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SerialAttachment {
    /// Installed part identity.
    pub part_id: String,
    /// SoC serial-controller block identity.
    pub controller_id: String,
    /// Connection carrying endpoint data.
    pub connection_id: String,
    /// Connection selecting the endpoint, when declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub select_connection_id: Option<String>,
    /// Connection whose one GPIO pad, at its active level, switches the endpoint from its
    /// register protocol to programming its own flash, when the endpoint has that mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub programming_mode_connection_id: Option<String>,
    /// Size in bytes of the endpoint's own flash that programming mode erases and writes;
    /// declared exactly when `programming_mode_connection_id` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub programming_flash_bytes: Option<u64>,
}

/// An interchangeable-lens mount: its serial controller and connector pads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct LensMount {
    /// SoC serial controller carrying lens commands.
    pub controller_id: String,
    /// Connection whose pad reads low while a lens is attached.
    pub detect_connection_id: String,
    /// Connections whose pads read the lens-type pattern before power.
    pub sense_connection_ids: [String; 3],
    /// Connections driving the lens supplies, in power-up order.
    pub supply_connection_ids: [String; 2],
    /// Connection whose pad the lens pulls low while busy.
    pub ready_connection_id: String,
    /// Pad function that routes the ready pad to its interrupt lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_function: Option<u32>,
    /// Interrupt line raised when ready falls.
    pub ready_low_line: u32,
    /// Interrupt line raised when ready rises.
    pub ready_high_line: u32,
    /// Lens mounted on the body, when one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_part_id: Option<String>,
}

/// An XP4 X-mount connector, with ready wired through its GPIO bank.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct Xp4LensMount {
    /// SoC SPI controller carrying X-mount commands.
    pub controller_id: String,
    pub detect_connection_id: String,
    pub sense_connection_ids: Vec<String>,
    pub supply_connection_ids: [String; 2],
    /// Connection carrying the ready GPIO pad and its GIC interrupt.
    pub ready_connection_id: String,
    pub lens_part_id: String,
    pub mounted: bool,
    /// MISO level when the lens is not driving the bus.
    pub miso_high: bool,
    /// The lens supplies follow the supply pads' data register alone. Otherwise a pad set in either of its
    /// bank's first two registers counts as driven.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supply_data_only: bool,
}

/// How a sensor-shift stage is wired: its position sensor and its coil drive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct StabilizerMount {
    /// Installed stage part.
    pub part_id: String,
    /// Input-capture block reading the stage's position sensor.
    pub capture_block_id: String,
    /// Capture channel of that block.
    pub capture_channel: u8,
    /// Extended-timer general channels whose PWM drives each axis's coil.
    pub drive_channels: [u8; 3],
}

/// A fixed lens's focus motor: the companion core drives it with one extended-timer PWM
/// channel, counts its encoder on a general-timer channel and finds home on a GPIO pad.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FocusServo {
    /// Installed focus-motor part.
    pub part_id: String,
    /// Extended-timer general channel whose PWM drives the motor bridge.
    pub drive_channel: u8,
    /// Connections whose GPIO pads carry the PWM to the bridge.
    pub drive_connection_ids: Vec<String>,
    /// General-timer channel counting the motor's encoder.
    pub position_channel: u8,
    /// The counter falls while the motor turns in the direction its drive calls forward.
    pub position_inverted: bool,
    /// Connection whose one GPIO pad is the lens's home sensor.
    pub home_connection_id: String,
    /// How the wiring was established.
    pub basis: String,
}

/// General-timer channels clocked by the command dials' detent pulses instead of the timer
/// clock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct DialCounters {
    /// General-timer channels, 0 to 15.
    pub channels: Vec<u8>,
    /// How the channels were established.
    pub basis: String,
}

/// A declared electrical feedback connection between GPIO pads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct GpioFeedback {
    /// Body connection exposing the output pad.
    pub output_connection_id: String,
    /// Body connection exposing the input pad.
    pub input_connection_id: String,
    /// Time from the output rising to the input reading high, when the far end answers late.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rise_ns: Option<u64>,
    /// Whether the far end holds the input high once it has answered, whatever the output does later.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub latch_high: bool,
}

impl BodyHardware {
    /// Validate installed parts and all physical connection identities.
    pub fn validate(&self, body: &crate::reference::Body) -> Result<(), String> {
        if let Some(board) = &self.board {
            if let Some(graph) = &board.graph {
                graph.validate()?;
            }
            for (id, inputs) in &board.native_device_inputs {
                fujimod_catalog_identity::validate_id(id)?;
                inputs.validate()?;
            }
        }
        if let Some(inputs) = &self.inputs {
            inputs.validate()?;
            if let fujimod_catalog_run_inputs::RunInputs::Exr2(inputs) = inputs
                && (inputs.settings.is_some()
                    || inputs.first_start.is_some()
                    || inputs.usb.connected
                    || inputs.card.present)
            {
                return Err(format!(
                    "body {} resting inputs declare settings, a first start, a connected cable \
                     or an inserted card; those belong to the camera description",
                    body.id
                ));
            }
        }
        if let Some(linked) = self
            .reset_inputs
            .as_ref()
            .and_then(|reset| reset.xp4_storage_dma_linked.as_ref())
        {
            linked
                .validate()
                .map_err(|error| format!("body {}: {error}", body.id))?;
        }
        if let Some(audio) = self
            .reset_inputs
            .as_ref()
            .and_then(|reset| reset.xp4_storage_dma_audio.as_ref())
        {
            audio
                .validate()
                .map_err(|error| format!("body {}: {error}", body.id))?;
        }
        if let Some(timing) = self
            .reset_inputs
            .as_ref()
            .and_then(|reset| reset.xp4_sensor_frame_timing.as_ref())
        {
            timing
                .validate()
                .map_err(|error| format!("body {}: {error}", body.id))?;
        }
        if let Some(video) = self
            .reset_inputs
            .as_ref()
            .and_then(|reset| reset.xp4_video.as_ref())
        {
            video
                .validate()
                .map_err(|error| format!("body {}: {error}", body.id))?;
        }
        if let Some(develop) = self
            .reset_inputs
            .as_ref()
            .and_then(|reset| reset.xp4_still_develop.as_ref())
        {
            develop
                .validate()
                .map_err(|error| format!("body {}: {error}", body.id))?;
        }
        let connection = |id: &str| {
            body.connections
                .iter()
                .any(|item| item.id == id)
                .then_some(())
                .ok_or_else(|| {
                    format!(
                        "body {} hardware refers to missing connection {id}",
                        body.id
                    )
                })
        };
        for attachment in &self.serial_attachments {
            if !body.parts.contains(&attachment.part_id) {
                return Err(format!(
                    "body {} serial attachment refers to an uninstalled part",
                    body.id
                ));
            }
            connection(&attachment.connection_id)?;
            if let Some(id) = &attachment.select_connection_id {
                connection(id)?;
            }
            match (
                &attachment.programming_mode_connection_id,
                attachment.programming_flash_bytes,
            ) {
                (None, None) => {}
                (Some(id), Some(bytes)) if bytes > 0 => connection(id)?,
                _ => {
                    return Err(format!(
                        "body {} serial attachment {} declares programming mode without both a \
                         mode connection and a nonzero flash size",
                        body.id, attachment.part_id
                    ));
                }
            }
        }
        let mut slot_controllers = std::collections::BTreeSet::new();
        for slot in &self.card_slots {
            fujimod_catalog_identity::validate_id(&slot.controller_id)?;
            if !slot_controllers.insert(slot.controller_id.as_str()) {
                return Err(format!(
                    "body {} declares two card slots on {}",
                    body.id, slot.controller_id
                ));
            }
            connection(&slot.detect_connection_id)?;
        }
        if let Some(mount) = &self.lens_mount {
            for id in std::iter::once(&mount.detect_connection_id)
                .chain(&mount.sense_connection_ids)
                .chain(&mount.supply_connection_ids)
                .chain(std::iter::once(&mount.ready_connection_id))
            {
                connection(id)?;
            }
            if let Some(lens) = &mount.lens_part_id
                && !body.parts.contains(lens)
            {
                return Err(format!(
                    "body {} mounts an uninstalled lens {lens}",
                    body.id
                ));
            }
        }
        if let Some(mount) = &self.xp4_lens_mount {
            for id in std::iter::once(&mount.detect_connection_id)
                .chain(&mount.sense_connection_ids)
                .chain(&mount.supply_connection_ids)
                .chain(std::iter::once(&mount.ready_connection_id))
            {
                connection(id)?;
            }
            if !body.parts.contains(&mount.lens_part_id) {
                return Err(format!(
                    "body {} mounts an uninstalled lens {}",
                    body.id, mount.lens_part_id
                ));
            }
        }
        if let Some(stage) = &self.stabilizer
            && !body.parts.contains(&stage.part_id)
        {
            return Err(format!(
                "body {} wires an uninstalled stabilizer {}",
                body.id, stage.part_id
            ));
        }
        if let Some(servo) = &self.focus_servo {
            if !body.parts.contains(&servo.part_id) {
                return Err(format!(
                    "body {} wires an uninstalled focus motor {}",
                    body.id, servo.part_id
                ));
            }
            if servo.drive_channel > 5 || servo.position_channel > 15 || servo.basis.is_empty() {
                return Err(format!("body {} has an invalid focus servo", body.id));
            }
            for id in servo
                .drive_connection_ids
                .iter()
                .chain([&servo.home_connection_id])
            {
                connection(id)?;
            }
        }
        if let Some(dials) = &self.dial_counters {
            let mut seen = std::collections::BTreeSet::new();
            if dials.channels.is_empty()
                || dials.basis.is_empty()
                || dials
                    .channels
                    .iter()
                    .any(|channel| *channel > 15 || !seen.insert(*channel))
            {
                return Err(format!("body {} has invalid dial counters", body.id));
            }
        }
        for feedback in &self.gpio_feedback {
            connection(&feedback.output_connection_id)?;
            connection(&feedback.input_connection_id)?;
        }
        for id in &self.thermal_connection_ids {
            connection(id)?;
        }
        let mut drain_addresses = std::collections::BTreeSet::new();
        for drain in &self.bus_drain {
            if drain.address % 4 != 0
                || drain.address.checked_add(4).is_none()
                || drain.processor_ids.is_empty()
                || drain.basis.is_empty()
            {
                return Err(format!("body {} has an invalid bus drain", body.id));
            }
            if !drain_addresses.insert(drain.address) {
                return Err(format!("body {} repeats a bus drain address", body.id));
            }
            let mut seen = std::collections::BTreeSet::new();
            for id in &drain.processor_ids {
                fujimod_catalog_identity::validate_id(id)?;
                if !seen.insert(id) {
                    return Err(format!("body {} bus drain repeats processor {id}", body.id));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensDescription {
    /// Display name the lens reports.
    pub name: String,
    pub source: XMountLensSource,
    pub optics: XMountLensOptics,
    pub motion: XMountLensMotion,
    pub link: XMountLensLink,
    pub records: XMountLensRecords,
    #[serde(default)]
    pub electrical: XMountLensElectrical,
    pub timing: XMountLensTiming,
    /// Present for an invented lens, whose records are generated from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<XMountLensIdentity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum XMountLensSource {
    Captured,
    Invented,
}

/// What the lens is, optically. Ring stops come from it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensOptics {
    /// Focal lengths at the short and long ends, in millimetres.
    pub focal_mm: [f64; 2],
    /// Widest F-number at the short and long ends.
    pub widest_f: [f64; 2],
    pub smallest_f: f64,
    pub aperture_ring: bool,
    pub stabilizer: bool,
    pub closest_focus_cm: u16,
    #[serde(default)]
    pub defocus_circle_um: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensAxis {
    pub min: i16,
    pub max: i16,
    pub initial: i16,
    pub units_per_ms: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensMotion {
    pub focus: XMountLensAxis,
    pub aperture: XMountLensAxis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensReply {
    pub family: u16,
    pub payload: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensLink {
    pub parameters: u16,
    pub status: u16,
    pub detail_status: u16,
    pub focus_ring: u16,
    #[serde(default)]
    pub replies: Vec<XMountLensReply>,
    #[serde(default)]
    pub operation_families: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensCatalog {
    pub selector: u8,
    #[serde(default)]
    pub attributes: u8,
    pub data: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensRecords {
    pub identification: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended: Option<String>,
    #[serde(default)]
    pub catalogs: Vec<XMountLensCatalog>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensElectrical {
    #[serde(default)]
    pub sense_unpowered: Vec<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensTiming {
    pub startup_us: u64,
    pub busy_us: u64,
    pub operation_us: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct XMountLensIdentity {
    pub model_code: String,
    pub class_code: String,
    pub serial: String,
    #[serde(default = "one")]
    pub zoom_steps: u8,
}
fn one() -> u8 {
    1
}

/// Reusable endpoint protocols with no processor addresses or startup state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum PeripheralPart {
    /// Focus actuator accepting serial commands.
    FocusActuator,
    /// Iris actuator accepting serial commands.
    IrisActuator,
    /// Audio serial output endpoint.
    AudioSerialOutput,
    /// Imaging serial output endpoint.
    ImagingSerialOutput,
    /// Image sensor programmed through eight-byte register command packets, streaming to the
    /// processor's image receiver. Every field is a fact of the sensor chip.
    ImageSensor {
        /// Register bits that must be set before the sensor answers a register read; absent,
        /// reads are not gated.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        read_gate: Option<SensorRegisterBits>,
        /// Register bits that hold the sensor in standby: it streams once it has been
        /// programmed and these bits are clear. They are set at reset. Absent, the sensor
        /// streams once programmed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        standby_gate: Option<SensorRegisterBits>,
        /// A readout whose frame length follows the sensor's frame-length register, when
        /// decoded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fast_readout: Option<SensorFastReadout>,
        /// A readout whose frame length follows the sensor command block's timing generator
        /// (+0x194 lines, +0x198 clocks per line), when decoded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generator_timing: Option<SensorGeneratorTiming>,
        /// How these facts were established.
        basis: String,
    },
    /// Full-duplex framed peer whose frame repeats the last command frame it received.
    FramedCommandPeer {
        /// Frame the peer sends before its first command.
        initial_frame: u32,
    },
    /// Sensor-shift stage with a position sensor and voice-coil drive.
    StabilizerStage {
        /// Delay from the segment-end word to the latched capture.
        latency_ns: u64,
        /// Raw sample of each axis at stage position zero.
        center: [u16; 3],
        /// Stage position of each axis at rest, in raw counts from center.
        rest: [i32; 3],
        /// First-order lag of the stage: position moves by (command - position) >> lag_shift.
        lag_shift: u8,
        /// Displacement (raw counts) per PWM count of drive, per axis.
        drive_gain: [i32; 3],
    },
    /// Display panel programmed over a chip-selected serial port.
    DisplayPanelSerial,
    /// HDMI output connector of the body, driven by the processor's HDMI transmitter. A sink
    /// plugged into it (a run input) drives hot plug and answers EDID and SCDC reads over DDC;
    /// a body without this part has no sink to present.
    HdmiConnector,
    /// Interchangeable X-mount lens on a body's lens mount.
    XMountLens {
        /// The lens description and its record files, boxed: it is much
        /// larger than the other peripheral variants.
        #[serde(flatten)]
        lens: Box<XMountLensDescription>,
    },
    /// Power-controller register protocol.
    PowerController {
        /// Registers this controller answers and what each carries.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        registers: Vec<PowerControllerRegister>,
        /// Transport the controller speaks, when located.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transport: Option<PowerControllerTransport>,
        /// USB port detection this controller answers, when located.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port_detection: Option<PowerPortDetection>,
    },
    /// Serial calibration-register protocol.
    SerialCalibrationRegisters,
    /// BIS configuration-register protocol.
    BisConfigurationRegisters,
    /// LSM6DS configuration-register protocol.
    Lsm6dsConfigurationRegisters,
    /// ICM-42688 configuration-register protocol.
    Icm42688ConfigurationRegisters,
    /// Serial register file addressed by a command word, of unknown function.
    SerialCommandRegisters {
        /// Word width, 8 or 16 bits.
        bits: u8,
        /// Motorola SPI mode 0..3.
        mode: u8,
        /// Command bits that mark a read, when the command word encodes one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        read_flag: Option<u16>,
        /// Data words one transaction carries at most, when bounded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data_words: Option<u16>,
        /// MISO level while the part is written.
        miso_high: bool,
    },
    /// Serial device not yet identified: it accepts every frame and answers a fixed level.
    UnidentifiedSerialDevice {
        /// MISO level it answers.
        miso_high: bool,
    },
    /// Battery fuel gauge on a control bus.
    FuelGauge,
    /// TMD2772 ambient-light and proximity sensor on a control bus.
    Tmd2772Proximity,
    /// Control-bus device of unknown function whose registers read back their last write.
    RetainedRegisters,
    /// Touch panel controller on a control bus, answering what a touch task reads, with no
    /// finger on it.
    TouchPanel,
    /// DC focus motor of a fixed lens, run as a velocity plant: its position follows the PWM
    /// drive it receives.
    FocusMotor {
        /// Encoder counts per second for each PWM count of drive.
        gain: i64,
        /// Position above which the home sensor reads high.
        home_above: i64,
        /// How these values were established.
        basis: String,
    },
    /// Lens image-stabilizer command and status protocol.
    Stabilizer {
        /// Supported command encodings.
        commands: Vec<StabilizerCommand>,
        /// Status register value exposed by this endpoint.
        status: u32,
        /// Telemetry register address exposed by this endpoint.
        telemetry: u32,
    },
    /// Command/data serial output endpoint.
    CommandDataOutput {
        /// Prefix byte used for command transfers.
        command_prefix: u8,
        /// Prefix byte used for data transfers.
        data_prefix: u8,
        /// Maximum data payload size in bytes.
        payload_bytes: u32,
    },

    /// Serial NOR flash geometry and device identification, when declared.
    SerialNorFlash {
        /// JEDEC identification value, when supplied by the part definition.
        #[serde(default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        jedec_id: Option<u32>,
        /// Erase-unit capacity in bytes, when declared.
        #[serde(default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        erase_bytes: Option<u64>,
        /// Program-page capacity in bytes, when declared.
        #[serde(default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        page_bytes: Option<u64>,
        /// Sample-point window and miss byte of the controller's read states, when declared.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sampling: Option<NorSampling>,
    },

    /// Serial NAND flash geometry and device identification, when declared.
    SerialNandFlash {
        /// JEDEC identification value, when supplied by the part definition.
        #[serde(default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        jedec_id: Option<u32>,
        /// Program-page capacity in bytes, when declared.
        #[serde(default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        page_bytes: Option<u64>,
        /// Pages per erase block, when declared.
        #[serde(default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        pages_per_block: Option<u64>,
        /// Spare bytes per page, when declared.
        #[serde(default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        spare_bytes: Option<u64>,
    },
}

/// Bits of one image-sensor register.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SensorRegisterBits {
    /// Sensor register address.
    pub register: u16,
    /// Bits of that register; nonzero.
    pub mask: u8,
}

/// An image-sensor readout of decoded line length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SensorFastReadout {
    /// Value of sensor register 0x01 that selects the readout.
    pub readout: u8,
    /// Length of one line of that readout.
    pub line_ns: u64,
}

/// Frame timing driven by the sensor command block's timing generator (+0x194 lines, +0x198
/// clocks per line) in one decoded readout (register 0x01).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct SensorGeneratorTiming {
    /// Value of sensor register 0x01 that selects the timed readout.
    pub readout: u8,
    /// Sensor register holding the low byte of the shutter line (the next register holds the high
    /// byte); values 0 and 1 mark a mechanically shuttered still readout.
    pub shutter_register: u16,
    /// Sensor timing-generator clock frequency in Hz.
    pub clock_hz: u64,
}

/// One register range a power controller answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct PowerControllerRegister {
    /// First register number this role covers.
    pub first: u8,
    /// Consecutive register numbers this role covers.
    #[serde(default = "one_register", skip_serializing_if = "is_one_register")]
    pub count: u8,
    /// What the firmware reads or writes there.
    pub role: PowerControllerRole,
    /// How the role was established.
    pub evidence: Evidence,
}

/// What a power-controller register carries.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum PowerControllerRole {
    /// Cold-boot reason the loader copies into its handoff block.
    BootReason,
    /// Accessory command selector.
    AccessoryCommand,
    /// Accessory status word.
    AccessoryStatus,
    /// Battery monitor's raw sample.
    BatterySample,
    /// RTC control word.
    RtcControl,
    /// RTC seconds, low word.
    RtcSecondsLow,
    /// RTC seconds, high word.
    RtcSecondsHigh,
    /// RTC seconds staged for a clock load, low word.
    RtcStageLow,
    /// RTC seconds staged for a clock load, high word.
    RtcStageHigh,
    /// One word of the stored settings header.
    SettingsHeader,
    /// USB port-detection request.
    PortDetectionRequest,
    /// USB port-detection result.
    PortDetectionResult,
    /// USB power status word.
    UsbPowerStatus,
}

/// How a power controller exchanges registers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub enum PowerControllerTransport {
    /// One register selector per exchange over a 24-bit frame.
    DirectRegister,
    /// Four 8-bit frames: register and write flag, two data bytes, checksum.
    ChecksumPowerSpi {
        /// Bits of the first frame carrying the register number.
        register_mask: u8,
        /// Bits of the first frame marking a write.
        write_mask: u8,
        /// Data bytes in each frame, most significant first.
        data_bytes: u8,
        /// Sum the four request bytes reach modulo 256.
        request_sum: u8,
    },
}

/// USB port detection a power controller answers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct PowerPortDetection {
    /// Register receiving the request word.
    pub request_register: u8,
    /// Word written to the request register.
    pub request_value: u16,
    /// Register returning the detection result.
    pub result_register: u8,
    /// Bits of the result the firmware tests.
    pub accept_mask: u16,
    /// Result the firmware accepts as a detected port.
    pub accept_value: u16,
}

/// Sample-point window and miss byte of a serial NOR read state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct NorSampling {
    /// Lowest sample index that captures data.
    pub sample_first: u8,
    /// Highest sample index that captures data.
    pub sample_last: u8,
    /// Byte the array returns for a sampled miss.
    pub miss_byte: u8,
    /// How the window was established.
    pub evidence: Evidence,
}

fn one_register() -> u8 {
    1
}

fn is_one_register(count: &u8) -> bool {
    *count == 1
}

/// A command accepted by a lens stabilizer endpoint.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
pub struct StabilizerCommand {
    /// Command address.
    pub code: u8,
    /// Payload width in bits.
    pub bits: u8,
    /// Command operation.
    pub operation: StabilizerCommandOperation,
}

/// Operation performed by a lens stabilizer command.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
pub enum StabilizerCommandOperation {
    /// Write a register value.
    Write,
    /// Select an endpoint bank.
    Select,
    /// Write a register in a named RAM bank.
    RamWrite {
        /// RAM bank selected by the command.
        bank: u8,
    },
}
