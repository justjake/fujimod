//! Tethered RAW conversion: a Fujifilm body in USB RAW CONV.
//! mode develops an uploaded RAF with its own processor and returns a rendered image.
pub mod card;
pub mod chart_slot;
pub mod development;
pub mod jpeg;
pub mod look;
pub mod output;
pub mod profile;
pub mod run;

#[cfg(test)]
mod fake_camera;

pub mod recipe;
pub mod xraw;
