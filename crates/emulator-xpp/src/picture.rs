//! The board's picture (the camera's `picture`,
//! [`fujimod_emulator_imaging::frame::scene_of`]) as the X-Processor Pro
//! models read it: the sensor read-out, the live-view film, the still
//! developer and the zone statistics.
//!
//! A board that declares a daylight conversion ([`Daylight`]) reads the
//! picture as an ordinary photo lit by daylight: each pixel's linear sRGB goes
//! to CIE XYZ and through the camera's color matrix to the camera's own light
//! per site, scaled so a white surface's green sites read the declared white.
//! The models then treat it as camera-raw light: their white-balance
//! references go flat, so the firmware's own white balance decides its color,
//! and the zone statistics measure it against the wall's camera-space
//! radiance. Without one, the picture is light rendered under the declared
//! wall, as a caller's host image is by default.
use fujimod_emulator_devices::Cx;
use fujimod_emulator_imaging::frame::Scene;
use std::sync::Arc;

/// sRGB (D65) primaries to CIE XYZ (IEC 61966-2-1).
const XYZ_FROM_SRGB: [[f64; 3]; 3] = [
    [0.412_456_4, 0.357_576_1, 0.180_437_5],
    [0.212_672_9, 0.715_152_2, 0.072_175_0],
    [0.019_333_9, 0.119_192_0, 0.950_304_1],
];

/// A daylight photo's conversion to the camera's own light.
pub struct Daylight {
    /// Linear sRGB to camera (R, G, B), with the white scale folded in.
    matrix: [[f64; 3]; 3],
}

impl Daylight {
    /// `color_matrix` is the camera's D65 color matrix, CIE XYZ to camera
    /// (R, G, B), row by row, in ten-thousandths (the DNG `ColorMatrix`
    /// form); `white` is the light of a white surface's green sites on the
    /// sensor's 16383 scale.
    pub fn new(color_matrix: [i32; 9], white: u16) -> Result<Self, String> {
        let matrix: [[f64; 3]; 3] = std::array::from_fn(|row| {
            std::array::from_fn(|column| {
                (0..3)
                    .map(|k| {
                        f64::from(color_matrix[3 * row + k]) / 10_000. * XYZ_FROM_SRGB[k][column]
                    })
                    .sum()
            })
        });
        let green: f64 = matrix[1].iter().sum();
        if !(1..=16383).contains(&white) || green <= 0. {
            return Err("a daylight conversion needs a white level and a green response".into());
        }
        let scale = f64::from(white) / 16383. / green;
        Ok(Self {
            matrix: matrix.map(|row| row.map(|value| value * scale)),
        })
    }

    /// One sRGB pixel of a daylight photo as the camera's light, coded back
    /// to sRGB bytes, the form a camera-raw picture takes. Light outside the
    /// camera's range clamps.
    pub fn convert(&self, pixel: [u8; 3]) -> [u8; 3] {
        let l = pixel.map(crate::statistics::linear);
        self.matrix
            .map(|row| encode(row[0] * l[0] + row[1] * l[1] + row[2] * l[2]))
    }

    /// Convert a row of sRGB pixels in place.
    pub fn convert_row(&self, row: &mut [u8]) {
        for pixel in row.as_chunks_mut::<3>().0 {
            *pixel = self.convert(*pixel);
        }
    }

    /// The white-balance reference a camera-raw picture develops at: the
    /// green gain in every channel, so the programmed gains act absolutely.
    pub fn reference(reference: [u32; 3]) -> [u32; 3] {
        [reference[1]; 3]
    }
}

/// Linear light, 0..1, as an sRGB byte.
fn encode(linear: f64) -> u8 {
    let l = linear.clamp(0., 1.);
    let s = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1. / 2.4) - 0.055
    };
    (s * 255.).round() as u8
}

/// The board's picture and its luminance factor
/// ([`fujimod_emulator_imaging::frame::scene_luminance`]), when it shows one.
pub(crate) fn board_picture(cx: &Cx<'_>) -> Option<(Arc<Scene>, f64)> {
    let scene = fujimod_emulator_imaging::frame::scene_of(cx)?;
    Some((scene, fujimod_emulator_imaging::frame::scene_luminance(cx)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The X-T20's D65 color matrix as LibRaw lists it.
    pub(crate) const XT20_MATRIX: [i32; 9] =
        [11434, -4948, -1210, -3746, 12042, 1903, -666, 1479, 5235];

    #[test]
    fn a_daylight_photo_reads_as_the_cameras_light_per_site() {
        let daylight = Daylight::new(XT20_MATRIX, 9666).unwrap();
        // White's green reads the declared 9666 of 16383 (sRGB byte 202); red
        // and blue take daylight's 0.436 and 0.620 of it. An 18 % grey and
        // black follow.
        assert_eq!(daylight.convert([255, 255, 255]), [139, 202, 163]);
        assert_eq!(daylight.convert([119, 119, 119]), [62, 93, 73]);
        assert_eq!(daylight.convert([0, 0, 0]), [0, 0, 0]);
        let mut row = [255, 255, 255, 0, 0, 0];
        daylight.convert_row(&mut row);
        assert_eq!(row, [139, 202, 163, 0, 0, 0]);
        assert!(Daylight::new(XT20_MATRIX, 0).is_err());
        assert!(Daylight::new([0; 9], 9666).is_err());
        assert_eq!(Daylight::reference([1138, 604, 1096]), [604; 3]);
    }
}
