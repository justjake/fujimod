//! X-Processor 4 boards on the shared emulator board: the definition, the
//! catalog builder, the XP4 device models and the session they make.
pub mod catalog;
mod definition;
mod device_build;
mod devices;
mod imaging_frontend_74;
pub mod output_config;
pub mod pulse_output_config;
pub mod gfx100s_sensor_output_slots;
pub mod audio_reset;
pub mod audio_port1_setup;
pub mod gfx100s_e6_geometry;
pub mod gfx100s_table_upload;
pub mod gfx100s_e6_control;
mod dsp;
mod jpeg;
pub mod memory;
pub mod shared;
mod still;

pub use definition::{Definition, NorImmutablePrefix};

use fujimod_emulator_cpu::memory::Backing;
use std::collections::BTreeMap;
