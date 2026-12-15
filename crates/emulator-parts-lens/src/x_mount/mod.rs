//! One X-mount lens: its description, its link protocol, its optics and its
//! motor motion.
//!
//! Every X-mount body carries this model. The per-processor code is only the
//! connector: the EXR II serial controller, the XP4 lens SPI and the XP5
//! PL022. A lens is described by `catalog/parts/<id>/part.json`, with the
//! record files the body reads sitting beside it, zstd-compressed; a custom
//! lens is the same folder passed by path.
//!
//! Framing is the X-mount link every body uses: 4-byte header and
//! acknowledgment frames with the 5-bit check, replies queued for the next
//! exchange, and a 128-byte bulk read after an identification (0x14),
//! extended record (0x96) or catalog (0xc0) reply. A request the lens does
//! not model and the description does not declare refuses and names it; in
//! discovery mode it answers zero and is logged instead.
use serde::{Deserialize, Serialize};
use std::path::Path;

mod model;
mod records;

pub use model::family;
pub use model::{ApertureStateLayout, PinLevels, Pins, Port, Timing, UNDRIVEN_BYTE};
pub use records::write_generated_records;

/// A read-only data bank selected by command30/tag0.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadCatalog {
    pub selector: u8,
    /// Five raw metadata bits above the eleven-bit block count.
    pub attributes: u8,
    pub data: Vec<u8>,
}
impl ReadCatalog {
    /// The reply word: the five metadata bits above the block count.
    pub fn word(&self) -> u16 {
        ((self.attributes as u16) << 11) | (self.data.len() / CATALOG_BLOCK_BYTES) as u16
    }
}

pub const CATALOG_BLOCK_BYTES: usize = 2048;
pub const IDENTIFICATION_BYTES: usize = 128;

/// A request family answered with one declared payload, whatever the
/// request's payload. It stands in for a command whose effect and reply are
/// not modeled.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FixedReply {
    pub family: u16,
    pub payload: u16,
}

/// What the lens is, optically. Ring stops and the image model come from it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Optics {
    /// Focal lengths at the short and long ends, in millimetres.
    pub focal_mm: [f64; 2],
    /// Widest F-number at the short and long ends.
    pub widest_f: [f64; 2],
    pub smallest_f: f64,
    pub aperture_ring: bool,
    pub stabilizer: bool,
    pub closest_focus_cm: u16,
    /// Diameter of the blur circle on the image plane, in micrometres, when
    /// the focus is wrong by the whole focus travel; 0 when not known.
    #[serde(default)]
    pub defocus_circle_um: u32,
}

/// One motor axis in lens units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Axis {
    pub min: i16,
    pub max: i16,
    pub initial: i16,
    /// Default speed in units per millisecond; zero moves instantly.
    pub units_per_ms: u16,
}
impl Axis {
    fn validate(self) -> Result<(), String> {
        if self.min > self.max || !(self.min..=self.max).contains(&self.initial) {
            return Err("X-mount lens axis needs min <= initial <= max".into());
        }
        Ok(())
    }
    pub fn clamp(self, value: i32) -> i16 {
        value.clamp(self.min as i32, self.max as i32) as i16
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub focus: Axis,
    pub aperture: Axis,
}

/// Fixed words the lens answers with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub parameters: u16,
    pub status: u16,
    pub detail_status: u16,
    pub focus_ring: u16,
    /// Declared stand-in replies for request families this model does not drive.
    #[serde(default)]
    pub replies: Vec<FixedReply>,
    /// Fixed-reply families whose request starts a lens operation at the next sync.
    #[serde(default)]
    pub operation_families: Vec<u16>,
}

/// The bytes the body reads, as files beside the description.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordFiles {
    pub identification: String,
    #[serde(default)]
    pub extended: Option<String>,
    #[serde(default)]
    pub catalogs: Vec<CatalogFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogFile {
    pub selector: u8,
    #[serde(default)]
    pub attributes: u8,
    pub data: String,
}

/// The detect contacts' levels while the lens is unpowered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Electrical {
    #[serde(default)]
    pub sense_unpowered: Vec<bool>,
}

/// Declared durations in microseconds, so a lens times the same on every body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DescriptionTiming {
    /// From power and released reset until the lens serves frames and pulls ready low.
    pub startup_us: u64,
    /// From then until the ready output returns high.
    pub busy_us: u64,
    /// How long each started operation holds a released ready output low.
    pub operation_us: u64,
}
impl DescriptionTiming {
    pub fn validate(self) -> Result<(), String> {
        if self.startup_us == 0 || self.busy_us == 0 || self.operation_us == 0 {
            return Err("X-mount lens timing durations must be positive".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    Captured,
    Invented,
}

/// The record identity of an invented lens, from which its bytes are generated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    /// Eight-byte ASCII model code at record +0x00.
    pub model_code: String,
    /// Eight-byte ASCII class code at record +0x08.
    pub class_code: String,
    /// Ten-character lens serial number at record +0x50.
    pub serial: String,
    /// Zoom steps in the generated lens data (1 for a prime).
    #[serde(default = "one")]
    pub zoom_steps: u8,
}
fn one() -> u8 {
    1
}

/// A lens description, as `catalog/parts/<id>/part.json` carries it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    pub schema: u32,
    pub id: String,
    pub name: String,
    pub source: Source,
    pub optics: Optics,
    pub motion: Motion,
    pub link: Link,
    pub records: RecordFiles,
    #[serde(default)]
    pub electrical: Electrical,
    pub timing: DescriptionTiming,
    /// Present for an invented lens, whose records are generated from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
}

/// A mounted lens: the description with its record bytes resolved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub id: String,
    pub name: String,
    pub optics: Optics,
    pub motion: Motion,
    pub link: Link,
    pub identification: Vec<u8>,
    /// The extended record; `None` when the lens has none and family 0x96 refuses.
    pub extended: Option<Vec<u8>>,
    pub catalogs: Vec<ReadCatalog>,
    pub electrical: Electrical,
    pub timing: DescriptionTiming,
}

/// Nominal F-numbers x 100 in 1/3 stops from F1 (index = 1/3-stop count).
pub const NOMINAL_F: [u16; 31] = [
    100, 110, 120, 140, 160, 180, 200, 220, 250, 280, 320, 360, 400, 450, 500, 560, 640, 710, 800,
    900, 1000, 1100, 1300, 1400, 1600, 1800, 2000, 2200, 2500, 2900, 3200,
];

/// The 1/3-stop index of an F-number given in tenths (nearest nominal value).
pub fn thirds(f_tenths: u16) -> u8 {
    let f = f_tenths as i32 * 10;
    (0..NOMINAL_F.len())
        .min_by_key(|&i| (NOMINAL_F[i] as i32 - f).abs())
        .unwrap() as u8
}

impl Description {
    /// A named lens this code carries. The catalog parts of the same name hold
    /// the same description.
    pub fn preset(name: &str) -> Option<Self> {
        let (
            id,
            model,
            code,
            class,
            focal,
            f_numbers,
            ois,
            ring,
            focus,
            aperture,
            closest,
            serial,
            zoom_steps,
            timing,
        ) = match name {
            "xf18-55" | "xf18-55-lens" => (
                "xf18-55-lens",
                "XF18-55mmF2.8-4 R LM OIS",
                "EMX1855",
                "XLZSA001",
                [18.0, 55.0],
                [2.8, 4.0, 22.0],
                true,
                true,
                Axis {
                    min: 0,
                    max: 4000,
                    initial: 2000,
                    units_per_ms: 40,
                },
                Axis {
                    min: 0,
                    max: 18,
                    initial: 0,
                    units_per_ms: 2,
                },
                30,
                "EMU1855001",
                8,
                DescriptionTiming {
                    startup_us: 2000,
                    busy_us: 50000,
                    operation_us: 1000,
                },
            ),
            "prime" | "xf35-f2" | "xf35mmf2-r-wr-lens" => (
                "xf35mmf2-r-wr-lens",
                "XF35mmF2 R WR",
                "EMX3520",
                "XLPSA001",
                [35.0, 35.0],
                [2.0, 2.0, 16.0],
                false,
                true,
                Axis {
                    min: 0,
                    max: 2000,
                    initial: 1000,
                    units_per_ms: 50,
                },
                Axis {
                    min: 0,
                    max: 12,
                    initial: 0,
                    units_per_ms: 2,
                },
                35,
                "EMU3520001",
                1,
                DescriptionTiming {
                    startup_us: 2000,
                    busy_us: 20000,
                    operation_us: 1000,
                },
            ),
            "xf23" | "xf23mmf2.8-r-wr" | "xf23mmf2.8-r-wr-lens" => (
                "xf23mmf2.8-r-wr-lens",
                "XF23mmF2.8 R WR",
                "EMX2328",
                "XLPSA001",
                [23.0, 23.0],
                [2.8, 2.8, 16.0],
                false,
                true,
                Axis {
                    min: 0,
                    max: 2000,
                    initial: 1000,
                    units_per_ms: 50,
                },
                Axis {
                    min: 0,
                    max: 9,
                    initial: 0,
                    units_per_ms: 2,
                },
                20,
                "EMU2328001",
                1,
                DescriptionTiming {
                    startup_us: 2000,
                    busy_us: 20000,
                    operation_us: 1000,
                },
            ),
            "xf16-80" | "xf16-80-lens" => (
                "xf16-80-lens",
                "XF16-80mmF4 R OIS WR",
                "LX230A",
                "FLZGW032",
                [16.0, 80.0],
                [4.0, 4.0, 22.0],
                true,
                true,
                Axis {
                    min: 0,
                    max: 4000,
                    initial: 2000,
                    units_per_ms: 40,
                },
                Axis {
                    min: 0,
                    max: 15,
                    initial: 0,
                    units_per_ms: 2,
                },
                35,
                "EMU1680001",
                16,
                DescriptionTiming {
                    startup_us: 1000,
                    busy_us: 1000,
                    operation_us: 1000,
                },
            ),
            _ => return None,
        };
        let replies = model_replies();
        Some(Self {
            schema: 1,
            id: id.into(),
            name: model.into(),
            source: Source::Invented,
            optics: Optics {
                focal_mm: focal,
                widest_f: [f_numbers[0], f_numbers[1]],
                smallest_f: f_numbers[2],
                aperture_ring: ring,
                stabilizer: ois,
                closest_focus_cm: closest,
                defocus_circle_um: 0,
            },
            motion: Motion { focus, aperture },
            link: Link {
                parameters: 0xb801,
                status: 0x04c0,
                detail_status: 0x0014,
                focus_ring: 0xffff,
                replies,
                operation_families: vec![],
            },
            records: RecordFiles {
                identification: "identification.generated.bin.zst".into(),
                extended: Some("extended.generated.bin.zst".into()),
                catalogs: vec![CatalogFile {
                    selector: 6,
                    attributes: 0,
                    data: "catalog-6.generated.bin.zst".into(),
                }],
            },
            electrical: Electrical {
                sense_unpowered: if id == "xf16-80-lens" {
                    vec![true, false, true, true]
                } else {
                    vec![true, false, true]
                },
            },
            timing,
            identity: Some(Identity {
                model_code: code.into(),
                class_code: class.into(),
                serial: serial.into(),
                zoom_steps,
            }),
        })
    }

    /// The description named by a part id, if this code carries one.
    pub fn for_part(id: &str) -> Option<Self> {
        Self::preset(id)
    }
}

/// Families the X-T5 and X-E5 send whose meaning is not modeled; they answer
/// zero. The captured XF23mmF1.4 R answers 0x27 with zero too.
fn model_replies() -> Vec<FixedReply> {
    [
        0x10, 0x11, 0x12, 0x13, 0x15, 0x16, 0x19, 0x2b, 0x31, 0x33, 0x3e, 0x3f, 0xc8, 0xc9, 0x11a,
        0x35, 0x27,
    ]
    .into_iter()
    .map(|family| FixedReply { family, payload: 0 })
    .collect()
}

impl Spec {
    /// A named lens this code carries.
    pub fn preset(name: &str) -> Option<Self> {
        Self::invented(&Description::preset(name)?).ok()
    }

    /// Resolve an invented description into its generated records.
    pub fn invented(description: &Description) -> Result<Self, String> {
        description.clone().into_spec(None)
    }

    /// Load a lens folder (`part.json` and its records) or a standalone
    /// description file whose records sit beside it.
    pub fn load(path: &Path) -> Result<Self, String> {
        let failure = |path: &Path, error: &dyn std::fmt::Display| {
            format!("lens {}: {error}", path.display())
        };
        let (file, directory) = if path.is_dir() {
            (path.join("part.json"), path.to_path_buf())
        } else {
            (
                path.to_path_buf(),
                path.parent().unwrap_or(Path::new(".")).to_path_buf(),
            )
        };
        let text = std::fs::read_to_string(&file).map_err(|error| failure(&file, &error))?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|error| failure(&file, &error))?;
        let description: Description =
            description_from_document(value).map_err(|error| failure(&file, &error))?;
        description.into_spec(Some(&directory))
    }
}

impl Description {
    fn into_spec(self, directory: Option<&Path>) -> Result<Spec, String> {
        if self.schema != 1 || self.id.is_empty() || self.name.is_empty() {
            return Err("lens description schema or identity differs".into());
        }
        self.timing.validate()?;
        self.motion.focus.validate()?;
        self.motion.aperture.validate()?;
        let optics = &self.optics;
        if !optics.focal_mm.iter().all(|f| f.is_finite() && *f > 0.0)
            || !optics.widest_f.iter().all(|f| f.is_finite() && *f >= 1.0)
            || !optics.smallest_f.is_finite()
            || optics.smallest_f < optics.widest_f[0].max(optics.widest_f[1])
            || optics.closest_focus_cm == 0
        {
            return Err("lens optics are invalid".into());
        }
        let (identification, extended, catalogs) = match self.source {
            Source::Captured => {
                let directory = directory
                    .ok_or("a captured lens needs its record files beside its description")?;
                let read = |name: &str| -> Result<Vec<u8>, String> {
                    let path = directory.join(name);
                    let bytes = std::fs::read(&path)
                        .map_err(|error| format!("lens record {}: {error}", path.display()))?;
                    zstd::decode_all(bytes.as_slice())
                        .map_err(|error| format!("lens record {}: {error}", path.display()))
                };
                let identification = read(&self.records.identification)?;
                let extended = self.records.extended.as_deref().map(read).transpose()?;
                let catalogs = self
                    .records
                    .catalogs
                    .iter()
                    .map(|catalog| {
                        Ok(ReadCatalog {
                            selector: catalog.selector,
                            attributes: catalog.attributes,
                            data: read(&catalog.data)?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                (identification, extended, catalogs)
            }
            Source::Invented => {
                let identity = self
                    .identity
                    .as_ref()
                    .ok_or("an invented lens needs an identity")?;
                records::generate(identity, optics, &self.motion, &self.id, &self.name)
                    .map_err(|error| format!("lens {}: {error}", self.id))?
            }
        };
        if identification.len() != IDENTIFICATION_BYTES
            || extended
                .as_ref()
                .is_some_and(|record| record.len() != IDENTIFICATION_BYTES)
        {
            return Err("X-mount identification records must contain 128 bytes".into());
        }
        for (index, catalog) in catalogs.iter().enumerate() {
            if catalog.selector > 15
                || catalog.attributes > 31
                || catalog.data.is_empty()
                || catalog.data.len() % CATALOG_BLOCK_BYTES != 0
                || catalog.data.len() / CATALOG_BLOCK_BYTES > 0x7ff
                || catalogs[..index]
                    .iter()
                    .any(|other| other.selector == catalog.selector)
            {
                return Err("invalid X-mount read catalog geometry/selector/metadata".into());
            }
        }
        for (index, reply) in self.link.replies.iter().enumerate() {
            if reply.family == 0
                || reply.family > 0x1ff
                || model::driven(reply.family)
                || self.link.replies[..index]
                    .iter()
                    .any(|other| other.family == reply.family)
            {
                return Err(format!(
                    "invalid X-mount declared reply family {:#x}",
                    reply.family
                ));
            }
        }
        for (index, family) in self.link.operation_families.iter().enumerate() {
            if self
                .link
                .replies
                .iter()
                .all(|reply| reply.family != *family)
                || self.link.operation_families[..index].contains(family)
            {
                return Err("X-mount operation family needs one declared fixed reply".into());
            }
        }
        Ok(Spec {
            id: self.id,
            name: self.name,
            optics: self.optics,
            motion: self.motion,
            link: self.link,
            identification,
            extended,
            catalogs,
            electrical: self.electrical,
            timing: self.timing,
        })
    }
}

impl Spec {
    /// The aperture-ring wire values above A, from the widest to the smallest
    /// nominal third stop, in F-number tenths. Empty when the lens has no ring.
    pub fn ring_stops(&self) -> Vec<u16> {
        if !self.optics.aperture_ring {
            return vec![];
        }
        let widest = thirds((self.optics.widest_f[0] * 10.0).round() as u16) as usize;
        let smallest = thirds((self.optics.smallest_f * 10.0).round() as u16) as usize;
        if widest > smallest {
            return vec![];
        }
        NOMINAL_F[widest..=smallest]
            .iter()
            .map(|value| value / 10)
            .collect()
    }

    /// The ring stop for an F-number in tenths: 0 for A, then the position
    /// from 1. A stop the lens does not have is refused.
    pub fn ring_stop(&self, f_tenths: u16) -> Result<u16, String> {
        if !self.optics.aperture_ring {
            return Err(format!("lens {} has no aperture ring", self.name));
        }
        if f_tenths == 0 {
            return Ok(0);
        }
        let authority = thirds(f_tenths);
        self.ring_stops()
            .iter()
            .position(|value| thirds(*value) == authority)
            .map(|index| index as u16 + 1)
            .ok_or_else(|| {
                format!(
                    "lens {} has no aperture stop F{:.1}",
                    self.name,
                    f_tenths as f64 / 10.0
                )
            })
    }

    /// The blur circle of a defocus of the whole focus travel, in micrometres,
    /// wide open at the short end, when the description does not state one.
    pub fn defocus_circle_um(&self) -> Option<u32> {
        if self.optics.defocus_circle_um > 0 {
            return Some(self.optics.defocus_circle_um);
        }
        let f = self.optics.focal_mm[0];
        let closest_mm = f64::from(self.optics.closest_focus_cm) * 10.0;
        let shift_mm = f * f / (closest_mm - f).max(f);
        let f_number = self.optics.widest_f[0].max(1.0);
        let um = (shift_mm * 20.0 / 17.0 / f_number * 1000.0).round();
        (um.is_finite() && um > 0.0).then_some(um as u32)
    }

    /// Check every field a port reads. Construction refuses an invalid lens.
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty() || self.name.is_empty() {
            return Err("X-mount lens has no identity".into());
        }
        self.timing.validate()?;
        self.motion.focus.validate()?;
        self.motion.aperture.validate()?;
        let optics = &self.optics;
        if !optics.focal_mm.iter().all(|f| f.is_finite() && *f > 0.0)
            || !optics.widest_f.iter().all(|f| f.is_finite() && *f >= 1.0)
            || !optics.smallest_f.is_finite()
            || optics.smallest_f < optics.widest_f[0].max(optics.widest_f[1])
            || optics.closest_focus_cm == 0
        {
            return Err("lens optics are invalid".into());
        }
        if self.identification.len() != IDENTIFICATION_BYTES
            || self
                .extended
                .as_ref()
                .is_some_and(|record| record.len() != IDENTIFICATION_BYTES)
        {
            return Err("X-mount identification records must contain 128 bytes".into());
        }
        for (index, catalog) in self.catalogs.iter().enumerate() {
            if catalog.selector > 15
                || catalog.attributes > 31
                || catalog.data.is_empty()
                || catalog.data.len() % CATALOG_BLOCK_BYTES != 0
                || catalog.data.len() / CATALOG_BLOCK_BYTES > 0x7ff
                || self.catalogs[..index]
                    .iter()
                    .any(|other| other.selector == catalog.selector)
            {
                return Err("invalid X-mount read catalog geometry/selector/metadata".into());
            }
        }
        for (index, reply) in self.link.replies.iter().enumerate() {
            if reply.family == 0
                || reply.family > 0x1ff
                || model::driven(reply.family)
                || self.link.replies[..index]
                    .iter()
                    .any(|other| other.family == reply.family)
            {
                return Err(format!(
                    "invalid X-mount declared reply family {:#x}",
                    reply.family
                ));
            }
        }
        for (index, family) in self.link.operation_families.iter().enumerate() {
            if self
                .link
                .replies
                .iter()
                .all(|reply| reply.family != *family)
                || self.link.operation_families[..index].contains(family)
            {
                return Err("X-mount operation family needs one declared fixed reply".into());
            }
        }
        if optics.aperture_ring && self.ring_stops().is_empty() {
            return Err("X-mount aperture ring has no stops".into());
        }
        Ok(())
    }
}

/// A part document carries the description under `model.interface`; a
/// standalone description file carries it at the top level.
pub fn description_from_document(mut value: serde_json::Value) -> Result<Description, String> {
    if let Some(model) = value.get("model").cloned() {
        let mut interface = model
            .get("interface")
            .cloned()
            .ok_or("lens part has no interface")?;
        let object = interface
            .as_object_mut()
            .ok_or("lens part interface is not an object")?;
        if object.get("kind").and_then(serde_json::Value::as_str) != Some("x-mount-lens") {
            return Err("part interface is not an X-mount lens".into());
        }
        object.remove("kind");
        object.insert("schema".into(), value["schema"].clone());
        object.insert("id".into(), value["id"].clone());
        if !object.contains_key("name") {
            let id = value["id"].as_str().unwrap_or_default().to_owned();
            object.insert("name".into(), serde_json::Value::String(id));
        }
        value = interface;
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests;
