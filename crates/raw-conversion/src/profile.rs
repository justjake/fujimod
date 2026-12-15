//! The RAW conversion profile, device property 0xD185, and the settings a job
//! may change in it. Layout and encodings follow petabyt/libfuji `fp/src/d185.c`
//! and `fp/src/fp.h` (README.md lists what is and is not confirmed).
//!
//! The camera fills the profile from the uploaded RAF. A job patches only the
//! fields it names and leaves every other word, including the header, as the
//! camera reported it.
use crate::output::Format;
use serde::{Deserialize, Serialize};

// The complete table starts at 0x1fd. Field uses the libfuji numbering,
// which skips cell zero. The byte positions do not depend on the header count.
const PROPERTIES: usize = 0x201;

/// Property index in the D185 word list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    ShootingCondition = 0,
    FileType = 1,
    ImageSize = 2,
    ImageQuality = 3,
    ExposureBias = 4,
    DynamicRange = 5,
    WideDynamicRange = 6,
    FilmSimulation = 7,
    Grain = 8,
    ColorChrome = 9,
    WhiteBalanceAsShot = 10,
    WhiteBalanceMode = 11,
    WhiteBalanceShiftRed = 12,
    WhiteBalanceShiftBlue = 13,
    ColorTemperature = 14,
    Highlight = 15,
    Shadow = 16,
    Color = 17,
    Sharpness = 18,
    NoiseReduction = 19,
    LensModulation = 20,
    ColorSpace = 21,
    /// MONOCHROMATIC COLOR warm/cool on monochrome films; a white-balance
    /// word on color films.
    MonochromeWarmCool = 22,
    /// SMOOTH SKIN EFFECT, 1 OFF, 2 WEAK, 3 STRONG like word 24.
    SmoothSkin = 23,
    ColorChromeBlue = 24,
    /// MONOCHROMATIC COLOR magenta/green on monochrome films; a white-balance
    /// word on color films.
    MonochromeMagentaGreen = 25,
    Clarity = 26,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Film {
    Provia,
    Velvia,
    Astia,
    ProNegHi,
    ProNegStd,
    Monochrome,
    MonochromeYe,
    MonochromeR,
    MonochromeG,
    Sepia,
    ClassicChrome,
    Acros,
    AcrosYe,
    AcrosR,
    AcrosG,
    Eterna,
    ClassicNeg,
    EternaBleachBypass,
    NostalgicNeg,
    RealaAce,
}
impl Film {
    fn code(self) -> u32 {
        self as u32 + 1
    }
    /// Films whose words 22 and 25 hold MONOCHROMATIC COLOR.
    pub(crate) fn monochromatic(self) -> bool {
        use Film::*;
        matches!(
            self,
            Monochrome
                | MonochromeYe
                | MonochromeR
                | MonochromeG
                | Acros
                | AcrosYe
                | AcrosR
                | AcrosG
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Strength {
    Off,
    Weak,
    Strong,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GrainSize {
    Small,
    Large,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WhiteBalance {
    AsShot,
    Auto,
    AutoWhitePriority,
    AutoAmbiencePriority,
    /// Selects the camera's stored measurement; does not transfer calibration.
    #[serde(rename = "CUSTOM_1")]
    Custom1,
    #[serde(rename = "CUSTOM_2")]
    Custom2,
    #[serde(rename = "CUSTOM_3")]
    Custom3,
    Daylight,
    Shade,
    #[serde(rename = "FLUORESCENT_1")]
    Fluorescent1,
    #[serde(rename = "FLUORESCENT_2")]
    Fluorescent2,
    #[serde(rename = "FLUORESCENT_3")]
    Fluorescent3,
    Incandescent,
    Underwater,
    /// Needs `color_temperature`.
    Kelvin,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OnOff {
    On,
    Off,
}

/// Every setting a job file may name. Steps are the camera's menu steps.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Explicit D185 Shooting Condition switch (1 ON, 2 OFF). Absent preserves
    /// the uploaded RAF profile. Independent of the white-balance source switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shooting_condition: Option<OnOff>,
    /// Requested final image type. Absent selects JPEG after applying job defaults.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_format: Option<Format>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub film: Option<Film>,
    /// Output size and aspect ratio.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_size: Option<ImageSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_quality: Option<ImageQuality>,
    /// Thousandths of an EV.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure_bias_mev: Option<i32>,
    /// 100, 200 or 400.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dynamic_range: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dynamic_range_priority: Option<Strength>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grain: Option<Strength>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grain_size: Option<GrainSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_chrome: Option<Strength>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_chrome_blue: Option<Strength>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smooth_skin: Option<Strength>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub white_balance: Option<WhiteBalance>,
    /// Kelvin, 2500 to 10000, with `white_balance: KELVIN`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_temperature: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub white_balance_shift_red: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub white_balance_shift_blue: Option<i32>,
    /// Camera menu steps; half steps are allowed where the body offers them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<f64>,
    /// Camera menu steps; half steps are allowed where the body offers them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sharpness: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub noise_reduction: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clarity: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens_modulation: Option<OnOff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_space: Option<ColorSpace>,
    /// MONOCHROMATIC COLOR WC; on monochrome films only, 0 when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monochrome_warm_cool: Option<i32>,
    /// MONOCHROMATIC COLOR MG; on monochrome films only, 0 when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monochrome_magenta_green: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum ImageSize {
    #[serde(rename = "L_3_2")]
    L3x2,
    #[serde(rename = "L_16_9")]
    L16x9,
    #[serde(rename = "L_1_1")]
    L1x1,
    #[serde(rename = "M_3_2")]
    M3x2,
    #[serde(rename = "M_16_9")]
    M16x9,
    #[serde(rename = "M_1_1")]
    M1x1,
    #[serde(rename = "S_3_2")]
    S3x2,
    #[serde(rename = "S_16_9")]
    S16x9,
    #[serde(rename = "S_1_1")]
    S1x1,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ImageQuality {
    Fine,
    Normal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ColorSpace {
    Srgb,
    /// libfuji's "AdobeRGB" code, 3. Unconfirmed, as is code 2 ("Adobe
    /// sRGB"), which `AdobeRgbCode2` requests; Exif ColorSpace (0xA001) in
    /// the manifest shows which one the camera honors.
    AdobeRgb,
    AdobeRgbCode2,
}

impl Settings {
    /// `other`'s fields replace this one's.
    pub fn overlay(&self, other: &Settings) -> Settings {
        Settings {
            shooting_condition: other.shooting_condition.or(self.shooting_condition),
            output_format: other.output_format.or(self.output_format),
            film: other.film.or(self.film),
            image_size: other.image_size.or(self.image_size),
            image_quality: other.image_quality.or(self.image_quality),
            exposure_bias_mev: other.exposure_bias_mev.or(self.exposure_bias_mev),
            dynamic_range: other.dynamic_range.or(self.dynamic_range),
            dynamic_range_priority: other.dynamic_range_priority.or(self.dynamic_range_priority),
            grain: other.grain.or(self.grain),
            grain_size: other.grain_size.or(self.grain_size),
            color_chrome: other.color_chrome.or(self.color_chrome),
            color_chrome_blue: other.color_chrome_blue.or(self.color_chrome_blue),
            smooth_skin: other.smooth_skin.or(self.smooth_skin),
            white_balance: other.white_balance.or(self.white_balance),
            color_temperature: other.color_temperature.or(self.color_temperature),
            white_balance_shift_red: other
                .white_balance_shift_red
                .or(self.white_balance_shift_red),
            white_balance_shift_blue: other
                .white_balance_shift_blue
                .or(self.white_balance_shift_blue),
            highlight: other.highlight.or(self.highlight),
            shadow: other.shadow.or(self.shadow),
            color: other.color.or(self.color),
            sharpness: other.sharpness.or(self.sharpness),
            noise_reduction: other.noise_reduction.or(self.noise_reduction),
            clarity: other.clarity.or(self.clarity),
            lens_modulation: other.lens_modulation.or(self.lens_modulation),
            color_space: other.color_space.or(self.color_space),
            monochrome_warm_cool: other.monochrome_warm_cool.or(self.monochrome_warm_cool),
            monochrome_magenta_green: other
                .monochrome_magenta_green
                .or(self.monochrome_magenta_green),
        }
    }

    /// Resolve the requested type after overlaying job settings.
    pub fn format(&self) -> Format {
        self.output_format.unwrap_or(Format::Jpeg)
    }

    /// The profile words this setting list writes, in field order.
    pub fn words(&self) -> Result<Vec<(Field, u32)>, String> {
        let mut out = Vec::new();
        if let Some(value) = self.shooting_condition {
            out.push((Field::ShootingCondition, on_off(value)));
        }
        out.push((Field::FileType, self.format().code()));
        let tenths = |v: i32, lo: i32, hi: i32, name: &str| {
            if (lo..=hi).contains(&v) {
                Ok((v * 10) as u32)
            } else {
                Err(format!("{name} {v} is outside {lo}..={hi}"))
            }
        };
        // White-balance shifts are plain menu steps: the camera's own as-shot profiles carry a RAF's R+1 B-4 as 1
        // and -4, and it ignored shifts sent as tenths (40, 90).
        let steps = |v: i32, lo: i32, hi: i32, name: &str| {
            if (lo..=hi).contains(&v) {
                Ok(v as u32)
            } else {
                Err(format!("{name} {v} is outside {lo}..={hi}"))
            }
        };
        if let Some(v) = self.image_size {
            out.push((
                Field::ImageSize,
                match v {
                    ImageSize::L3x2 => 7,
                    ImageSize::L16x9 => 8,
                    ImageSize::L1x1 => 9,
                    ImageSize::M3x2 => 4,
                    ImageSize::M16x9 => 5,
                    ImageSize::M1x1 => 6,
                    ImageSize::S3x2 => 1,
                    ImageSize::S16x9 => 2,
                    ImageSize::S1x1 => 3,
                },
            ));
        }
        if let Some(v) = self.image_quality {
            out.push((
                Field::ImageQuality,
                match v {
                    ImageQuality::Fine => 2,
                    ImageQuality::Normal => 3,
                },
            ));
        }
        if let Some(v) = self.exposure_bias_mev {
            // Thirds of an EV up to ±3, as libfuji fp.h FujiExposureBias spells them.
            let thirds = [0, 333, 667, 1000, 1333, 1667, 2000, 2333, 2667, 3000];
            if !thirds.contains(&v.unsigned_abs()) {
                return Err(format!(
                    "exposure bias {v} is not a third of an EV in -3000..=3000"
                ));
            }
            out.push((Field::ExposureBias, v as u32));
        }
        if let Some(v) = self.dynamic_range {
            if ![100, 200, 400].contains(&v) {
                return Err(format!("dynamic range {v}"));
            }
            out.push((Field::DynamicRange, v));
        }
        if let Some(v) = self.dynamic_range_priority {
            out.push((Field::WideDynamicRange, strength(v) - 1));
        }
        if let Some(film) = self.film {
            out.push((Field::FilmSimulation, film.code()));
        }
        if self.grain.is_some() || self.grain_size.is_some() {
            let size = match self.grain_size.unwrap_or(GrainSize::Small) {
                GrainSize::Small => 0,
                GrainSize::Large => 2,
            };
            // Size is encoded only with grain on; OFF plus LARGE would read as STRONG.
            let value = match self.grain.unwrap_or(Strength::Off) {
                Strength::Off => 1,
                g => strength(g) + size,
            };
            out.push((Field::Grain, value));
        }
        if let Some(v) = self.color_chrome {
            out.push((Field::ColorChrome, strength(v)));
        }
        if let Some(v) = self.white_balance {
            // libfuji fp.h FujiWhiteBalance; word 10 = 1 keeps the RAF's own.
            let mode = match v {
                WhiteBalance::AsShot => None,
                WhiteBalance::Auto => Some(0x2),
                WhiteBalance::AutoWhitePriority => Some(0x8020),
                WhiteBalance::AutoAmbiencePriority => Some(0x8021),
                WhiteBalance::Custom1 => Some(0x8008),
                WhiteBalance::Custom2 => Some(0x8009),
                WhiteBalance::Custom3 => Some(0x800a),
                WhiteBalance::Daylight => Some(0x4),
                WhiteBalance::Shade => Some(0x8006),
                WhiteBalance::Fluorescent1 => Some(0x8001),
                WhiteBalance::Fluorescent2 => Some(0x8002),
                WhiteBalance::Fluorescent3 => Some(0x8003),
                WhiteBalance::Incandescent => Some(0x6),
                WhiteBalance::Underwater => Some(0x8),
                WhiteBalance::Kelvin => Some(0x8007),
            };
            out.push((
                Field::WhiteBalanceAsShot,
                if mode.is_some() { 2 } else { 1 },
            ));
            if let Some(mode) = mode {
                out.push((Field::WhiteBalanceMode, mode));
            }
        }
        match (self.white_balance, self.color_temperature) {
            (Some(WhiteBalance::Kelvin), Some(k)) if (2500..=10000).contains(&k) => {
                out.push((Field::ColorTemperature, k))
            }
            (Some(WhiteBalance::Kelvin), k) => {
                return Err(format!(
                    "KELVIN needs color_temperature 2500..=10000, not {k:?}"
                ));
            }
            (_, Some(_)) => return Err("color_temperature needs white_balance KELVIN".into()),
            _ => {}
        }
        if let Some(v) = self.white_balance_shift_red {
            out.push((
                Field::WhiteBalanceShiftRed,
                steps(v, -9, 9, "white balance shift red")?,
            ));
        }
        if let Some(v) = self.white_balance_shift_blue {
            out.push((
                Field::WhiteBalanceShiftBlue,
                steps(v, -9, 9, "white balance shift blue")?,
            ));
        }
        if let Some(v) = self.highlight {
            out.push((Field::Highlight, tenths_f(v, -2.0, 4.0, "highlight")?));
        }
        if let Some(v) = self.shadow {
            out.push((Field::Shadow, tenths_f(v, -2.0, 4.0, "shadow")?));
        }
        if let Some(v) = self.color {
            out.push((Field::Color, tenths(v, -4, 4, "color")?));
        }
        if let Some(v) = self.sharpness {
            out.push((Field::Sharpness, tenths(v, -4, 4, "sharpness")?));
        }
        if let Some(v) = self.noise_reduction {
            // libfuji fp.h FujiNoiseReduction: the camera's own nonmonotonic codes.
            let code = match v {
                4 => 0x5000,
                3 => 0x6000,
                2 => 0x0000,
                1 => 0x1000,
                0 => 0x2000,
                -1 => 0x3000,
                -2 => 0x4000,
                -3 => 0x7000,
                -4 => 0x8000,
                _ => return Err(format!("noise reduction {v} is outside -4..=4")),
            };
            out.push((Field::NoiseReduction, code));
        }
        if let Some(v) = self.lens_modulation {
            out.push((Field::LensModulation, on_off(v)));
        }
        if let Some(v) = self.color_space {
            out.push((
                Field::ColorSpace,
                match v {
                    ColorSpace::Srgb => 1,
                    ColorSpace::AdobeRgb => 3,
                    ColorSpace::AdobeRgbCode2 => 2,
                },
            ));
        }
        let mono = self.film.is_some_and(Film::monochromatic);
        if !mono && (self.monochrome_warm_cool.is_some() || self.monochrome_magenta_green.is_some())
        {
            return Err("MONOCHROMATIC COLOR needs a monochrome film".into());
        }
        if mono {
            let wc = self.monochrome_warm_cool.unwrap_or(0);
            let mg = self.monochrome_magenta_green.unwrap_or(0);
            out.push((
                Field::MonochromeWarmCool,
                tenths(wc, -18, 18, "monochrome warm/cool")?,
            ));
            out.push((
                Field::MonochromeMagentaGreen,
                tenths(mg, -18, 18, "monochrome magenta/green")?,
            ));
        }
        if let Some(v) = self.smooth_skin {
            out.push((Field::SmoothSkin, strength(v)));
        }
        if let Some(v) = self.color_chrome_blue {
            out.push((Field::ColorChromeBlue, strength(v)));
        }
        if let Some(v) = self.clarity {
            out.push((Field::Clarity, tenths(v, -5, 5, "clarity")?));
        }
        Ok(out)
    }
}

fn strength(v: Strength) -> u32 {
    match v {
        Strength::Off => 1,
        Strength::Weak => 2,
        Strength::Strong => 3,
    }
}

/// Tone steps use tenths of a step and accept the half steps the camera offers.
fn tenths_f(v: f64, lo: f64, hi: f64, name: &str) -> Result<u32, String> {
    if !v.is_finite() || v < lo || v > hi {
        return Err(format!("{name} {v} is outside {lo}..={hi}"));
    }
    let tenths = (v * 10.0).round();
    if (v * 2.0 - (v * 2.0).round()).abs() > 1e-6 {
        return Err(format!("{name} {v} is not a half step"));
    }
    Ok((tenths as i32) as u32)
}

fn on_off(v: OnOff) -> u32 {
    match v {
        OnOff::On => 1,
        OnOff::Off => 2,
    }
}

/// Position in the sequence of accepted profile writes for a single uploaded RAF.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfilePass {
    #[default]
    Initial,
    Edit,
}

/// A D185 value as the camera reported it.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile(pub Vec<u8>);

impl Profile {
    /// The eight-character conversion dialect in the captured D185 headers.
    /// Both lengths occur on reads because some cameras count the terminator.
    pub fn iop_code(&self) -> Option<String> {
        if !matches!(self.0.get(2), Some(8 | 9)) || self.0.get(19..21)? != [0, 0] {
            return None;
        }
        self.0
            .get(3..19)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                (pair[1] == 0 && pair[0].is_ascii_alphanumeric()).then_some(char::from(pair[0]))
            })
            .collect()
    }

    pub(crate) fn validate_layout(&self) -> Result<(), String> {
        if self.get(Field::FileType).is_none() {
            return Err("truncated or empty D185 profile".into());
        }
        let full = PROPERTIES + self.count() * 4;
        // A first read can count cell zero. A host write counts from cell one.
        if self.0.len() >= full
            || (matches!(self.0.len(), 601 | 605 | 621 | 625)
                && self.0.len() + 4 == full
                && self.iop_code().is_some())
        {
            Ok(())
        } else {
            Err("inconsistent D185 profile length and count".into())
        }
    }

    /// Serialize an already patched camera profile for a D185 write.
    /// Missing settings must be checked on the original, before expansion.
    /// Preserve uncharacterized dialects and longer profiles byte for byte.
    pub fn for_write(&self, pass: ProfilePass) -> Result<Self, String> {
        self.validate_layout()?;
        // Published X RAW Studio pairs and editor captures, listed in README.md.
        let tail: &[u32] = match (self.iop_code().as_deref(), self.0.len(), self.count(), pass) {
            (Some("FF129506"), 601, 23, _) => &[0, 0, 1, 0, 0, 2, 1],
            (Some("FF129504"), 601, 23, _) => &[0; 7],
            (Some("FF159503"), 621, 28, _) => &[0; 2],
            (Some("FF159502"), 605, 24, ProfilePass::Initial) => &[0, 1, 0, 0, 2, 1],
            (Some("FF159502"), 605, 24, ProfilePass::Edit) => &[0; 6],
            (Some("FF189504"), 625, 29, ProfilePass::Initial) => &[1],
            (Some("FF189504"), 625, 29, ProfilePass::Edit) => &[0],
            _ => return Ok(self.clone()),
        };
        let mut out = self.clone();
        out.0[..2].copy_from_slice(&29u16.to_le_bytes());
        out.0[2] = 9;
        out.0
            .extend(tail.iter().flat_map(|word| word.to_le_bytes()));
        Ok(out)
    }

    /// Compare the post-write layout to the upload and the actual host write.
    /// Some cameras echo the host count in a shorter camera-sized readback.
    pub fn validate_readback(&self, sent: &Self, readback: &Self) -> Result<(), String> {
        self.validate_layout()?;
        sent.validate_layout()?;
        let length = readback.0.len();
        let same_layout = length == self.0.len() && readback.count() == self.count();
        let host_count =
            readback.count() == sent.count() && (length == self.0.len() || length == sent.0.len());
        if !(same_layout || host_count)
            || self.iop_code() != readback.iop_code()
            || self.iop_code() != sent.iop_code()
        {
            return Err("conversion profile layout or IOP code changed".into());
        }
        Ok(())
    }
    /// How many property words the camera's header declares.
    pub fn count(&self) -> usize {
        self.0
            .get(0..2)
            .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize)
    }
    pub fn get(&self, field: Field) -> Option<u32> {
        if field as usize >= self.count() {
            return None;
        }
        let at = PROPERTIES + 4 * field as usize;
        self.0
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
    /// Writes the words this profile has; returns the fields it lacks.
    pub fn patch(&self, words: &[(Field, u32)]) -> (Profile, Vec<Field>) {
        let mut out = self.clone();
        let mut missing = Vec::new();
        for &(field, value) in words {
            if self.get(field).is_none() {
                missing.push(field);
                continue;
            }
            let at = PROPERTIES + 4 * field as usize;
            out.0[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        (out, missing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn profile(count: u16) -> Profile {
        let mut bytes = vec![0u8; PROPERTIES + 4 * count as usize];
        bytes[0..2].copy_from_slice(&count.to_le_bytes());
        Profile(bytes)
    }

    #[test]
    fn libfuji_encodings() {
        let s: Settings = serde_json::from_str(
            r#"{"film":"ACROS_R","grain":"STRONG","grain_size":"LARGE","noise_reduction":-4,
                "monochrome_warm_cool":9,"monochrome_magenta_green":-9,"clarity":-5,
                "color_chrome_blue":"WEAK","smooth_skin":"STRONG","white_balance":"AS_SHOT","color_space":"SRGB",
                "highlight":-1.5}"#,
        )
        .unwrap();
        let w = s.words().unwrap();
        let get = |f| w.iter().find(|(x, _)| *x == f).unwrap().1;
        assert_eq!(get(Field::FilmSimulation), 14);
        assert_eq!(get(Field::Grain), 5);
        assert_eq!(get(Field::NoiseReduction), 0x8000);
        assert_eq!(get(Field::MonochromeWarmCool), 90);
        assert_eq!(get(Field::MonochromeMagentaGreen), (-90i32) as u32);
        assert_eq!(get(Field::Clarity), (-50i32) as u32);
        assert_eq!(get(Field::ColorChromeBlue), 2);
        assert_eq!(get(Field::SmoothSkin), 3);
        assert_eq!(get(Field::WhiteBalanceAsShot), 1);
        assert_eq!(get(Field::Highlight), (-15i32) as u32);
        assert!(!w.iter().any(|(f, _)| *f == Field::WhiteBalanceMode));
        let kelvin: Settings =
            serde_json::from_str(r#"{"white_balance":"KELVIN","color_temperature":5500}"#).unwrap();
        let k = kelvin.words().unwrap();
        assert!(k.contains(&(Field::WhiteBalanceAsShot, 2)));
        assert!(k.contains(&(Field::WhiteBalanceMode, 0x8007)));
        assert!(k.contains(&(Field::ColorTemperature, 5500)));
        let bad = Settings {
            color_temperature: Some(5500),
            ..Default::default()
        };
        assert!(bad.words().is_err());
        assert!(
            Settings {
                highlight: Some(1.25),
                ..Default::default()
            }
            .words()
            .is_err()
        );
        assert_eq!(get(Field::ColorSpace), 1);
        assert_eq!(get(Field::FileType), 7);
    }

    #[test]
    fn adobe_rgb_and_half_step_tones() {
        let s: Settings = serde_json::from_str(
            r#"{"film":"PROVIA","highlight":-1.5,"shadow":0.5,"color_space":"ADOBE_RGB"}"#,
        )
        .unwrap();
        let w = s.words().unwrap();
        let get = |f| w.iter().find(|(x, _)| *x == f).unwrap().1;
        assert_eq!(get(Field::Highlight), (-15i32) as u32);
        assert_eq!(get(Field::Shadow), 5);
        assert_eq!(get(Field::ColorSpace), 3);

        let tenth = Settings {
            highlight: Some(0.1),
            ..Default::default()
        };
        assert!(tenth.words().is_err());
        let quarter: Settings =
            serde_json::from_str(r#"{"film":"PROVIA","highlight":0.25}"#).unwrap();
        assert!(quarter.words().is_err());
    }

    #[test]
    fn white_balance_shifts_are_plain_steps() {
        let s: Settings = serde_json::from_str(
            r#"{"white_balance":"DAYLIGHT","white_balance_shift_red":4,"white_balance_shift_blue":-4}"#,
        )
        .unwrap();
        let words = s.words().unwrap();
        assert!(words.contains(&(Field::WhiteBalanceShiftRed, 4)));
        assert!(words.contains(&(Field::WhiteBalanceShiftBlue, -4i32 as u32)));
    }

    #[test]
    fn color_films_keep_white_balance_words() {
        let s = Settings {
            film: Some(Film::Provia),
            ..Default::default()
        };
        assert!(
            !s.words()
                .unwrap()
                .iter()
                .any(|(f, _)| *f == Field::MonochromeWarmCool)
        );
        let bad = Settings {
            film: Some(Film::Provia),
            monochrome_warm_cool: Some(1),
            ..Default::default()
        };
        assert!(bad.words().is_err());
        assert!(
            Settings {
                clarity: Some(6),
                ..Default::default()
            }
            .words()
            .is_err()
        );
    }

    #[test]
    fn patch_keeps_other_words_and_reports_missing_fields() {
        let mut base = profile(25);
        base.0[PROPERTIES + 4 * 22..PROPERTIES + 4 * 23]
            .copy_from_slice(&0x0902_6000u32.to_le_bytes());
        let (patched, missing) = base.patch(&[(Field::FilmSimulation, 1), (Field::Clarity, 50)]);
        assert_eq!(missing, [Field::Clarity]);
        assert_eq!(patched.get(Field::FilmSimulation), Some(1));
        assert_eq!(patched.get(Field::MonochromeWarmCool), Some(0x0902_6000));
        assert_eq!(patched.0.len(), base.0.len());
    }

    #[test]
    fn overlay_replaces_named_fields_only() {
        let base = Settings {
            clarity: Some(0),
            dynamic_range: Some(100),
            ..Default::default()
        };
        let job = Settings {
            clarity: Some(3),
            film: Some(Film::Velvia),
            ..Default::default()
        };
        let merged = base.overlay(&job);
        assert_eq!(merged.clarity, Some(3));
        assert_eq!(merged.dynamic_range, Some(100));
        assert_eq!(merged.film, Some(Film::Velvia));
    }
}
