//! Shared host session capabilities for native and browser clients.
//! Host observations never advance guest time or acknowledge device state.
pub mod card;
pub mod checkpoint;
pub mod contact_driver;
pub mod durable;
pub mod history;
pub mod inputs;
pub mod nand;
pub mod power_cycle;
pub mod scanout;
pub mod state;
#[cfg(test)]
mod tests;
pub mod usb;
pub mod usb_host;

use fujimod_emulator::board::Board;
use fujimod_emulator_devices::capability::{HdmiOutput, SerialBackupPower, SerialStatus};
use fujimod_emulator_devices::parts::card_contacts::Contacts;
use fujimod_emulator_exr2_resources::{Resources, SensorFrame};
use std::collections::BTreeMap;

pub use state::SessionState;

/// Hosted synchronization whose scheduling interval is measured in guest ticks.
pub struct WindowAction {
    pub interval: std::num::NonZeroU64,
    pub synchronize: Box<dyn FnMut(&Board) -> Result<(), String>>,
}

pub struct Session {
    pub definition: serde_json::Value,
    pub board: Board,
    pub controls: Option<fujimod_emulator_devices::parts::switch_panel::SwitchPanel>,
    pub contact_driver: Option<contact_driver::Driver>,
    /// Positions the host set before the panel was installed. A loader
    /// start's provisional panel is replaced at REC; the caller's positions
    /// are reapplied to the panel the running firmware loads.
    pub initial_positions: BTreeMap<String, String>,
    pub resources: Resources,
    pub nodes: BTreeMap<String, usize>,
    pub contacts: BTreeMap<String, Contacts>,
    pub power_cycle: Option<power_cycle::PowerCycle>,
    pub window_action: Option<WindowAction>,
    /// Host rendering memo; excluded from checkpoints, fingerprints and modeled state.
    pub recording_frames: std::cell::RefCell<
        BTreeMap<
            (String, usize, bool),
            fujimod_recording::cache::CaptureCache<
                serde_json::Value,
                Option<std::sync::Arc<fujimod_framebuffer::frame::Frame>>,
            >,
        >,
    >,
}
/// Where a camera's picture is in focus ([`Session::set_scene_focus`]).
pub use fujimod_emulator_imaging::focus::SceneFocus;
/// The picture a host names for a camera ([`Session::set_scene_picture`]).
pub use fujimod_emulator_imaging::frame::ScenePicture;

/// One change to what a camera sees ([`Session::change_scene`]).
#[derive(Clone, Debug, PartialEq)]
pub enum SceneChange {
    /// Show this picture.
    Picture(ScenePicture),
    /// Make the picture this many stops brighter than the reference.
    Stops(f64),
    /// Put the picture in focus at this lens position (`None`: everywhere).
    Focus(Option<SceneFocus>),
}

impl SceneChange {
    /// The change in a few words, for diagnostics.
    pub fn describe(&self) -> String {
        match self {
            Self::Picture(picture) => format!("picture {}", picture.describe()),
            Self::Stops(stops) => format!("picture brightness {stops:+} stops"),
            Self::Focus(None) => "picture in focus everywhere".into(),
            Self::Focus(Some(focus)) => format!("picture in focus at {focus:?}"),
        }
    }
}

impl Session {
    /// The board's host scene: the picture its imaging models present. A board
    /// without one is given one showing the flat stand-in, which it showed
    /// already.
    pub fn host_scene(&mut self) -> fujimod_emulator_imaging::frame::HostScene {
        use fujimod_emulator_imaging::frame::HostScene;
        if let Some(slot) = self.board.host_scene()
            && let Some(scene) = HostScene::from_slot(&slot)
        {
            return scene.clone();
        }
        let scene = HostScene::default();
        self.board.install_host_scene(scene.slot());
        scene
    }
    /// Show `picture` from the next frame, statistics sample or encode on. A BMP
    /// that cannot be read is refused and the picture stays as it was.
    pub fn set_scene_picture(
        &mut self,
        picture: &fujimod_emulator_imaging::frame::ScenePicture,
    ) -> Result<(), String> {
        let scene = picture.scene("scene picture")?;
        self.host_scene().set(scene);
        Ok(())
    }
    /// Make the picture `stops` brighter than the sensor model's reference from the next
    /// frame, statistics sample or encode on. Refused unless finite and within ±30 stops.
    pub fn set_scene_stops(&mut self, stops: f64) -> Result<(), String> {
        self.host_scene().set_stops(stops)
    }
    /// Put the picture in focus at `focus` from the next frame on (`None`: at every lens
    /// position).
    pub fn set_scene_focus(&mut self, focus: Option<SceneFocus>) {
        self.host_scene().set_focus(focus);
    }
    /// Apply one change to what the camera sees.
    pub fn change_scene(&mut self, change: &SceneChange) -> Result<(), String> {
        match change {
            SceneChange::Picture(picture) => self.set_scene_picture(picture),
            SceneChange::Stops(stops) => self.set_scene_stops(*stops),
            SceneChange::Focus(focus) => {
                self.set_scene_focus(*focus);
                Ok(())
            }
        }
    }
    pub fn logic_input(&mut self, name: &str, high: bool) -> Result<(), String> {
        let level = self.resources.logic_level(name)?;
        let users = self.resources.wire_users(name)?;
        level.drive(high);
        for user in users {
            self.board.inputs_changed(user)?;
        }
        Ok(())
    }
    /// Change an explicitly wired HDMI sink input while processors are
    /// stopped, and deliver the corresponding HPD edge through the
    /// transmitter's native device context.
    pub fn hdmi_connection(
        &mut self,
        sink: &str,
        transmitter: &str,
        connected: bool,
    ) -> Result<(), String> {
        let sink_id = self.node(sink)?;
        let transmitter_id = self.node(transmitter)?;
        self.board
            .device_input::<fujimod_emulator_devices::parts::hdmi_sink::Input, _>(
                sink_id,
                |input, _| {
                    input.set_connected(connected);
                    Ok(())
                },
            )?;
        self.board
            .capability_input::<dyn HdmiOutput, _>(transmitter_id, |device, cx| {
                device.set_connected(cx, connected);
                Ok(())
            })
    }
    pub fn configure_frames(
        &mut self,
        name: &str,
        period: u64,
        cadence: fujimod_emulator_devices::capability::StatisticsCadence,
    ) -> Result<(), String> {
        let now = self.board.now();
        self.board
            .edit_capability::<dyn fujimod_emulator_devices::capability::FrameSource, _>(
                self.node(name)?,
                |frames| frames.configure(period, cadence, now),
            )
    }
    pub fn frame_state(&self, name: &str) -> Result<serde_json::Value, String> {
        self.board
            .inspect_capability::<dyn fujimod_emulator_devices::capability::FrameSource, _>(
                self.node(name)?,
                |frames| Ok(frames.frame_state()),
            )
    }
    /// Observe the latched sensor exposure and its live frame index.
    pub fn frame_exposure(&self, name: &str) -> Result<Option<(u64, f64, f64)>, String> {
        self.board
            .inspect_capability::<dyn fujimod_emulator_devices::capability::FrameSource, _>(
                self.node(name)?,
                |frames| frames.frame_exposure(),
            )
    }
    /// Pure diagnostic sampling of the immutable physical frame before ISP
    /// digital gain, color processing or display encoding. `name` is a frame source.
    pub fn sensor_sample_rgb(
        &self,
        name: &str,
        width: usize,
        height: usize,
    ) -> Result<Vec<u8>, String> {
        self.board
            .inspect_capability::<dyn fujimod_emulator_devices::capability::FrameSource, _>(
                self.node(name)?,
                |frames| frames.sensor_sample_rgb(width, height),
            )
    }
    pub fn serial_state(&self, name: &str) -> Result<serde_json::Value, String> {
        self.board.device_save(self.node(name)?)
    }
    pub fn serial_status_input(
        &mut self,
        name: &str,
        route: usize,
        register: u8,
        value: u16,
    ) -> Result<(), String> {
        self.board
            .edit_capability::<dyn SerialStatus, _>(self.node(name)?, |serial| {
                serial.status_input(route, register, value)
            })
    }
    /// Remove backup power from a serial route on an unexecuted board.
    pub fn serial_backup_power_lost(&mut self, name: &str, route: usize) -> Result<(), String> {
        if self
            .board
            .instruction_counts()
            .into_iter()
            .any(|count| count != 0)
        {
            return Err("backup power loss requires a board before its first instruction".into());
        }
        self.board
            .capability_input::<dyn SerialBackupPower, _>(self.node(name)?, |power, cx| {
                power.backup_power_lost(route, cx.now())
            })
    }
    pub fn node(&self, name: &str) -> Result<usize, String> {
        self.nodes
            .get(name)
            .copied()
            .ok_or_else(|| format!("no such session node {name}"))
    }
    pub fn gpio(&mut self, name: &str, port: u8, pin: u8, high: bool) -> Result<(), String> {
        self.resources.pads(name)?.request(
            fujimod_emulator_devices::parts::pins::Pin { port, pin },
            high,
        )?;
        self.board.inputs_changed(self.node(name)?)
    }
    pub fn gpio_input_levels(&self, name: &str) -> Result<[u32; 16], String> {
        Ok(self.resources.pads(name)?.input_levels())
    }
    pub fn gpio_level(&self, name: &str, port: u8, pin: u8) -> Result<bool, String> {
        self.resources
            .pads(name)?
            .input_level(fujimod_emulator_devices::parts::pins::Pin { port, pin })
    }
    pub fn gpio_pad_state(
        &self,
        name: &str,
        port: u8,
        pin: u8,
    ) -> Result<fujimod_emulator_devices::exr2::gpio::PadState, String> {
        self.resources
            .pads(name)?
            .pad_state(fujimod_emulator_devices::parts::pins::Pin { port, pin })
    }
    /// Turn a dial by whole Gray-code cycles of four edges.
    pub fn rotate(&mut self, name: &str, cycles: i32) -> Result<(), String> {
        let edges = cycles
            .checked_mul(4)
            .ok_or("encoder cycle request exceeds the signal queue bound")?;
        self.rotate_edges(name, edges)
    }
    pub fn rotate_edges(&mut self, name: &str, edges: i32) -> Result<(), String> {
        let now = self.board.now();
        self.board
            .edit_capability::<dyn fujimod_emulator_devices::capability::RotaryInput, _>(
                self.node(name)?,
                |dial| dial.queue_edges(now, edges),
            )
    }
    fn image_inputs_changed(&mut self, name: &str) -> Result<(), String> {
        for user in self.resources.image_users(name)? {
            self.board.inputs_changed(user)?;
        }
        Ok(())
    }
    pub fn rgb(
        &mut self,
        name: &str,
        width: usize,
        height: usize,
        bytes: &[u8],
    ) -> Result<(), String> {
        self.resources
            .images()?
            .prepare_rgb(name, width, height, bytes)?;
        self.image_inputs_changed(name)
    }
    pub fn analytic(&mut self, name: &str) -> Result<(), String> {
        self.resources.images()?.use_analytic(name)?;
        self.image_inputs_changed(name)
    }
    pub fn sensor_image(&mut self, name: &str) -> Result<(), String> {
        self.resources.images()?.use_sensor(name)?;
        self.image_inputs_changed(name)
    }
    pub fn sensor_rgb(
        &self,
        name: &str,
        width: usize,
        height: usize,
        bytes: &[u8],
        white_luminance: f64,
    ) -> Result<(), String> {
        self.resources
            .images()?
            .sensor_rgb(name, width, height, bytes, white_luminance)
    }
    /// Replace sensor radiance with declared charge/read noise at each modeled
    /// sampling site. The external realization is frozen with these RGB pixels.
    pub fn sensor_rgb_noise(
        &self,
        name: &str,
        width: usize,
        height: usize,
        bytes: &[u8],
        white_luminance: f64,
        noise: serde_json::Value,
    ) -> Result<(), String> {
        self.resources.images()?.sensor_rgb_noise(
            name,
            width,
            height,
            bytes,
            white_luminance,
            noise,
        )
    }
    /// Replace a sensor input with an external little-endian U16 RAW raster.
    /// The sensor's programmed window and transfer format still control DMA.
    pub fn sensor_raw16(
        &self,
        name: &str,
        width: usize,
        height: usize,
        bytes: &[u8],
    ) -> Result<(), String> {
        self.resources
            .images()?
            .sensor_raw16(name, width, height, bytes)
    }
    /// Decode a RAF's visible crop as mosaic radiance. Its recorded exposure
    /// is the normalization, so a later exposure scales the sensor counts.
    pub fn decode_raf(&self, bytes: &[u8]) -> Result<SensorFrame, String> {
        self.resources.images()?.decode_raf(bytes)
    }
    /// Install a RAF's visible crop as mosaic radiance.
    pub fn sensor_raf(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let frame = self.decode_raf(bytes)?;
        self.sensor_frame(name, &frame)
    }
    /// Install shared immutable sensor pixels without retaining source file bytes.
    pub fn sensor_frame(&self, name: &str, frame: &SensorFrame) -> Result<(), String> {
        self.resources.images()?.sensor_frame(name, frame)
    }
}
