//! Read-only X-T5 sample-layout inspection. No firmware version was recorded by
//! the public source; accepting geometry is not camera/firmware qualification.
//! Facts: helios (MIT), KyleOndy/dotfiles at
//! c3455dda025d9c834d5a357bdb9e8923743a05c6/nix/pkgs/helios/FUJI_BLOB_FORMAT.md.
use super::SettingsFile;
mod look;

pub const SOURCE: &str = "https://github.com/KyleOndy/dotfiles/blob/c3455dda025d9c834d5a357bdb9e8923743a05c6/nix/pkgs/helios/FUJI_BLOB_FORMAT.md";
const FIRST: usize = 0x7c00;
const LAST: usize = FIRST + 6 * 0x400;

/// Checksum agreement with the published sample's bias, not authenticity or
/// independent evidence that this body/firmware uses the same checksum rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checksum {
    pub stored: u16,
    pub computed: u16,
    pub matches: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub offset: usize,
    pub raw: u16,
    pub meaning: Option<String>,
}
impl std::fmt::Display for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: {} (raw 0x{:x}, @0x{:x})",
            self.name,
            self.meaning.as_deref().unwrap_or("Unknown"),
            self.raw,
            self.offset
        )
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub number: u8,
    pub name: String,
    pub fields: Vec<Field>,
}
impl std::fmt::Display for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "C{}: {}", self.number, self.name)?;
        for field in &self.fields {
            writeln!(f, "  {field}")?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub slot: u8,
    pub before: Field,
    pub after: Field,
}
/// Borrows immutable file bytes. There is intentionally no editor or restore API.
pub struct Inspector<'a> {
    file: &'a SettingsFile,
}
impl<'a> Inspector<'a> {
    pub fn new(file: &'a SettingsFile) -> Result<Self, String> {
        let len = file.bytes().len();
        // Only the documented 0x7c00 first-anchor geometry. The final record is
        // truncated, but must include the complete name and post-name tag.
        if file.model() != "X-T5" || !(LAST + 0x1ed..LAST + 0x400).contains(&len) {
            return Err("not the documented X-T5 sample geometry (firmware unrecorded)".into());
        }
        let inspector = Self { file };
        for slot in 1..=7 {
            inspector.name(slot)?;
        }
        Ok(inspector)
    }
    pub fn firmware_evidence(&self) -> &'static str {
        "Unrecorded in public source; read-only sample layout"
    }
    fn anchor(slot: u8) -> Result<usize, String> {
        if !(1..=7).contains(&slot) {
            return Err("slot outside C1-C7".into());
        }
        Ok(FIRST + usize::from(slot - 1) * 0x400)
    }
    fn name(&self, slot: u8) -> Result<String, String> {
        let at = Self::anchor(slot)? + 0x1cf;
        let bytes = &self.file.bytes()[at..at + 26];
        let end = bytes
            .iter()
            .position(|b| *b == 0)
            .ok_or("unterminated X-T5 slot name")?;
        if !bytes[..end].iter().all(|b| (0x20..=0x7e).contains(b)) {
            return Err("nonprintable X-T5 slot name; layout not recognized".into());
        }
        Ok(String::from_utf8(bytes[..end].to_vec()).unwrap())
    }
    pub fn checksum(&self) -> Checksum {
        let bytes = self.file.bytes();
        let stored = u16::from_le_bytes([bytes[0xe8], bytes[0xe9]]);
        let computed = bytes
            .iter()
            .enumerate()
            .skip(0xa8)
            .filter(|(at, _)| !(0xe8..0xec).contains(at) && !(0x7b1e..0x7b29).contains(at))
            .fold(0xf936u16, |sum, (_, byte)| {
                sum.wrapping_add(u16::from(*byte))
            });
        Checksum {
            stored,
            computed,
            matches: stored == computed,
        }
    }
    pub fn slot(&self, number: u8) -> Result<Slot, String> {
        let anchor = Self::anchor(number)?;
        let bytes = self.file.bytes();
        let mut fields = Vec::new();
        let mut add = |name: &str, rel: isize, decode: fn(u8) -> Option<String>| {
            let offset = (anchor as isize + rel) as usize;
            let raw = bytes[offset];
            fields.push(Field {
                name: name.into(),
                offset,
                raw: raw.into(),
                meaning: decode(raw),
            });
        };
        add("Film simulation", 0x4c, |r| film_name(r).map(str::to_owned));
        add("White balance", -0x18, |r| {
            choice(
                r,
                &[
                    "Auto",
                    "Auto white priority",
                    "Auto ambience priority",
                    "Daylight",
                    "Shade",
                    "Fluorescent 1",
                    "Fluorescent 2",
                    "Fluorescent 3",
                    "Incandescent",
                    "Underwater",
                    "Color temperature",
                    "Custom",
                ],
            )
        });
        for (label, offset) in [("WB shift red", 6), ("WB shift blue", 8)] {
            add(label, offset, |r| {
                (r <= 18).then(|| format!("{:+}", 9 - i16::from(r)))
            });
        }
        for (label, offset) in [("Monochrome MG", 0x58), ("Monochrome WC", 0x5a)] {
            add(label, offset, |r| {
                (9..=27)
                    .contains(&r)
                    .then(|| format!("{:+}", i16::from(r) - 18))
            });
        }
        add("Dynamic range", 0x5c, |r| {
            choice(r, &["Auto", "100", "200", "400"])
        });
        add("Color", 0x5f, |r| {
            (3..=11)
                .contains(&r)
                .then(|| format!("{:+}", 7 - i16::from(r)))
        });
        add("Sharpness", 0x61, |r| {
            (r <= 8).then(|| format!("{:+}", 4 - i16::from(r)))
        });
        for (name, offset) in [("Highlight", 0x63), ("Shadow", 0x65)] {
            add(name, offset, |r| {
                (r <= 12).then(|| format!("{:+.1}", f32::from(r) / 2.0 - 2.0))
            });
        }
        for (name, offset) in [
            ("Color Chrome", 0x67),
            ("Color Chrome Blue", 0x68),
            ("Smooth skin", 0x6b),
        ] {
            add(name, offset, |r| choice(r, &["Off", "Weak", "Strong"]));
        }
        add("Grain strength", 0x69, |r| {
            choice(r, &["Strong", "Weak", "Off"])
        });
        add("Grain size", 0x6a, |r| choice(r, &["Small", "Large"]));
        add("High ISO NR", 0x22, |r| {
            (r <= 8).then(|| format!("{:+}", i16::from(r) - 4))
        });
        add("Clarity", 0x25, |r| {
            (1..=11)
                .contains(&r)
                .then(|| format!("{:+}", i16::from(r) - 6))
        });
        add("Image format", 0xeb, |r| choice(r, &["JPEG", "HEIF"]));
        add("Image size", 0x26, |r| {
            choice(r, &["Large", "Medium", "Small"])
        });
        add("Aspect ratio", 0x28, |r| {
            choice(r.checked_sub(1)?, &["3:2", "16:9", "1:1"])
        });
        add("RAW recording", 0xe9, |r| {
            choice(r, &["Uncompressed", "Lossless compressed", "Compressed"])
        });
        add("Self-timer", 0x86, |r| choice(r, &["Off", "2 s", "10 s"]));
        add("Shutter type", 0x12e, |r| {
            choice(
                r,
                &[
                    "Mechanical",
                    "Electronic",
                    "Mechanical + electronic",
                    "Electronic front curtain",
                    "Electronic front curtain + mechanical",
                    "Electronic front curtain + mechanical + electronic",
                ],
            )
        });
        add("Focus points", 0x110, |r| choice(r, &["117", "425"]));
        add("Instant AF", 0x12b, |r| choice(r, &["AF-S", "AF-C"]));
        add("AF-C custom set", 0x111, |r| {
            (r <= 4).then(|| (r + 1).to_string())
        });
        add("AF+MF", -0x41, |r| choice(r, &["Off", "On"]));
        add("Long exposure NR", -0x48, |r| choice(r, &["On", "Off"]));
        for bank in 0..3 {
            add(
                &format!("Auto ISO {} default", bank + 1),
                0x92 + bank,
                |r| {
                    const ISO: [u16; 21] = [
                        12800, 10000, 8000, 6400, 5000, 4000, 3200, 2500, 2000, 1600, 1250, 1000,
                        800, 640, 500, 400, 320, 250, 200, 160, 125,
                    ];
                    ISO.get(usize::from(r)).map(ToString::to_string)
                },
            );
            add(
                &format!("Auto ISO {} maximum", bank + 1),
                0x95 + bank,
                |r| (r <= 6).then(|| (12800u16 >> r).to_string()),
            );
            add(
                &format!("Auto ISO {} minimum shutter", bank + 1),
                0x98 + bank,
                |r| {
                    Some(
                        match r {
                            4 => "1/500",
                            7 => "1/250",
                            8 => "1/200",
                            10 => "1/125",
                            13 => "1/60",
                            15 => "1/30",
                            16 => "1/15",
                            17 => "1/8",
                            18 => "1/4",
                            20 => "1 s",
                            26 => "Auto",
                            _ => return None,
                        }
                        .into(),
                    )
                },
            );
        }
        for (name, first, second, decode) in [
            (
                "Image quality",
                anchor + 0x29,
                anchor - 0x4c,
                image_quality as fn(u8, u8) -> Option<&'static str>,
            ),
            ("AF mode", anchor + 0x6c, anchor + 0x70, af_mode),
        ] {
            fields.push(Field {
                name: name.into(),
                offset: first,
                raw: u16::from_le_bytes([bytes[first], bytes[second]]),
                meaning: decode(bytes[first], bytes[second]).map(str::to_owned),
            });
        }
        // Keep the same field ordering in every slot, even when a setting
        // is inactive. A diff compares stored values, independently of mode.
        let offset = anchor - 0x74;
        let raw = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        fields.push(Field {
            name: "Color temperature".into(),
            offset,
            raw,
            meaning: (bytes[anchor - 0x18] == 10 && raw > 0).then(|| format!("{raw} K")),
        });
        Ok(Slot {
            number,
            name: self.name(number)?,
            fields,
        })
    }
    /// Mapped-field diff only; names, unknown offsets and checksum bytes excluded.
    pub fn diff(&self, other: &Self) -> Result<Vec<Change>, String> {
        if self.file.bytes()[..0xa8] != other.file.bytes()[..0xa8] {
            return Err("diff requires identical body/layout headers".into());
        }
        let mut changes = Vec::new();
        for slot in 1..=7 {
            for (before, after) in self
                .slot(slot)?
                .fields
                .into_iter()
                .zip(other.slot(slot)?.fields)
            {
                if before.raw != after.raw {
                    changes.push(Change {
                        slot,
                        before,
                        after,
                    });
                }
            }
        }
        Ok(changes)
    }
}
fn choice(raw: u8, values: &[&str]) -> Option<String> {
    values.get(usize::from(raw)).map(|s| (*s).into())
}
fn film_name(raw: u8) -> Option<&'static str> {
    match raw {
        1 => Some("PROVIA"),
        2 => Some("Astia"),
        4 => Some("Velvia"),
        6 => Some("Sepia"),
        9 => Some("Monochrome"),
        10 => Some("Monochrome+R"),
        11 => Some("Monochrome+Ye"),
        12 => Some("Monochrome+G"),
        13 => Some("PRO Neg. Std"),
        14 => Some("PRO Neg. Hi"),
        15 => Some("Classic Chrome"),
        16 => Some("Classic Neg."),
        17 => Some("Nostalgic Neg."),
        18 => Some("ETERNA"),
        19 => Some("ETERNA Bleach Bypass"),
        21 => Some("ACROS"),
        22 => Some("ACROS+R"),
        23 => Some("ACROS+Ye"),
        24 => Some("ACROS+G"),
        25 => Some("REALA ACE"),
        _ => None,
    }
}
fn image_quality(body: u8, companion: u8) -> Option<&'static str> {
    match (body, companion) {
        (0, 0) => Some("FINE"),
        (1, 0) => Some("NORMAL"),
        (2, 2) => Some("FINE+RAW"),
        (3, 2) => Some("NORMAL+RAW"),
        (4, 1) => Some("RAW"),
        _ => None,
    }
}
fn af_mode(body: u8, all: u8) -> Option<&'static str> {
    match (body, all) {
        (2, 0) => Some("Single point"),
        (3, 0) => Some("Zone"),
        (0, 0) => Some("Wide/Tracking"),
        (0, 1) => Some("All"),
        _ => None,
    }
}
