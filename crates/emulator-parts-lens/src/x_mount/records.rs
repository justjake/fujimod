//! Generated record bytes of an invented lens.
//!
//! The identification record and the lens-data catalog are generated from the
//! lens identity and optics. A captured lens carries the real files instead.
use super::{
    Axis, CATALOG_BLOCK_BYTES, Description, IDENTIFICATION_BYTES, Identity, Motion, NOMINAL_F,
    Optics, ReadCatalog, Source, thirds,
};
use std::path::Path;

struct GeneratedIdentity<'a> {
    model: &'a str,
    code: [u8; 8],
    class: [u8; 8],
    focal: (u16, u16),
    f_numbers: (u16, u16, u16),
    ois: bool,
    aperture_ring: bool,
    focus: Axis,
    aperture: Axis,
    closest_cm: u16,
    serial: [u8; 10],
    zoom_steps: u8,
}

fn ascii<const N: usize>(value: &str, field: &str) -> Result<[u8; N], String> {
    let bytes = value.as_bytes();
    if bytes.len() > N || !bytes.is_ascii() {
        return Err(format!("lens {field} must be at most {N} ASCII bytes"));
    }
    let mut out = [0u8; N];
    out[..bytes.len()].copy_from_slice(bytes);
    Ok(out)
}

fn tenths(value: f64, field: &str) -> Result<u16, String> {
    let scaled = (value * 10.0).round();
    if !scaled.is_finite() || scaled < 0.0 || scaled > f64::from(u16::MAX) {
        return Err(format!("lens {field} is outside its range"));
    }
    Ok(scaled as u16)
}

pub(super) fn generate(
    identity: &Identity,
    optics: &Optics,
    motion: &Motion,
    id: &str,
    name: &str,
) -> Result<(Vec<u8>, Option<Vec<u8>>, Vec<ReadCatalog>), String> {
    let identity = GeneratedIdentity {
        model: name,
        code: ascii::<8>(&identity.model_code, "model code")?,
        class: ascii::<8>(&identity.class_code, "class code")?,
        focal: (
            tenths(optics.focal_mm[0], "focal length")?,
            tenths(optics.focal_mm[1], "focal length")?,
        ),
        f_numbers: (
            tenths(optics.widest_f[0], "widest F-number")?,
            tenths(optics.widest_f[1], "widest F-number")?,
            tenths(optics.smallest_f, "smallest F-number")?,
        ),
        ois: optics.stabilizer,
        aperture_ring: optics.aperture_ring,
        focus: motion.focus,
        aperture: motion.aperture,
        closest_cm: optics.closest_focus_cm,
        serial: ascii::<10>(&identity.serial, "serial")?,
        zoom_steps: identity.zoom_steps.clamp(1, 100),
    };
    let mut identification = record(&identity);
    let command_bitmap: &[u8] = if id == "xf16-80-lens" {
        // The XP4 lens manager reads the name starting at byte 0x10 and
        // expects the XF16-80 protocol revision and feature flags.
        identification[0x10..0x50].fill(0);
        let name = identity.model.as_bytes();
        identification[0x10..0x10 + name.len()].copy_from_slice(name);
        identification[0x5a..0x68].copy_from_slice(&[
            0x01, 0x48, 0x01, 0x21, 0x02, 0x70, 0x02, 0x71, 0x02, 0x71, 0x89, 0x01, 0x22, 0,
        ]);
        identification[IDENTIFICATION_BYTES - 1] = identification[..IDENTIFICATION_BYTES - 1]
            .iter()
            .fold(0u8, |sum, byte| sum.wrapping_sub(*byte));
        // Supported command families read by the XP4 lens manager.
        &[
            0x01, 0x80, 0x7c, 0x83, 0xd7, 0x01, 0x07, 0x80, 0x01, 0x00, 0x71, 0x01, 0x07, 0x00,
            0x25, 0x01, 0x07, 0x00, 0x00, 0x00, 0x03, 0x03, 0x00, 0x00, 0x01, 0x03, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0xff, 0x07, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x1f, 0x00, 0x01, 0x00, 0x38, 0x00, 0xff, 0x03,
        ]
    } else {
        &[]
    };
    Ok((
        identification,
        Some(extended_record()),
        vec![ReadCatalog {
            selector: 6,
            attributes: 0,
            data: identity.lens_data(command_bitmap),
        }],
    ))
}

/// Write the record files an invented description names into `directory`.
pub fn write_generated_records(description: &Description, directory: &Path) -> Result<(), String> {
    if description.source != Source::Invented {
        return Err("only an invented lens has generated records".into());
    }
    let identity = description
        .identity
        .as_ref()
        .ok_or("an invented lens needs an identity")?;
    let (identification, extended, catalogs) = generate(
        identity,
        &description.optics,
        &description.motion,
        &description.id,
        &description.name,
    )?;
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let write = |name: &str, bytes: &[u8]| -> Result<(), String> {
        let path = directory.join(name);
        let compressed = zstd::encode_all(bytes, 19).map_err(|error| error.to_string())?;
        std::fs::write(&path, compressed).map_err(|error| format!("{}: {error}", path.display()))
    };
    write(&description.records.identification, &identification)?;
    if let (Some(name), Some(bytes)) = (&description.records.extended, &extended) {
        write(name, bytes)?;
    }
    for (file, catalog) in description.records.catalogs.iter().zip(&catalogs) {
        if file.selector != catalog.selector {
            return Err(format!(
                "lens {} catalog file selector {} differs from its description",
                description.id, file.selector
            ));
        }
        write(&file.data, &catalog.data)?;
    }
    Ok(())
}

fn record(identity: &GeneratedIdentity<'_>) -> Vec<u8> {
    let mut r = vec![0u8; IDENTIFICATION_BYTES];
    let mut put = |offset: usize, value: u16| {
        r[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
    };
    put(0x68, identity.focal.0);
    put(0x6a, identity.focal.1);
    put(0x6c, identity.f_numbers.0);
    put(0x6e, identity.f_numbers.1);
    put(0x70, identity.f_numbers.2);
    put(0x72, identity.focus.max as u16);
    put(0x74, identity.aperture.max as u16);
    put(0x76, identity.closest_cm);
    r[0x00..0x08].copy_from_slice(&identity.code);
    r[0x08..0x10].copy_from_slice(&identity.class);
    r[0x10..0x18].copy_from_slice(&identity.class);
    r[0x50..0x5a].copy_from_slice(&identity.serial);
    r[0x48] = u8::from(identity.ois) | (u8::from(identity.aperture_ring) << 1);
    r[0x62] = 1; // protocol version 1.00 (table 0x1971540 row 0)
    r[0x63] = 0;
    r[0x64] = 0;
    r[0x65] = 0x02; // extended record present
    let name = identity.model.as_bytes();
    let n = name.len().min(32);
    r[0x20..0x20 + n].copy_from_slice(&name[..n]);
    r[0x40..0x48].copy_from_slice(b"FUJIFILM");
    let sum = r[..IDENTIFICATION_BYTES - 1]
        .iter()
        .fold(0u8, |s, b| s.wrapping_add(*b));
    r[IDENTIFICATION_BYTES - 1] = sum.wrapping_neg();
    r
}

fn extended_record() -> Vec<u8> {
    let mut r = vec![0u8; IDENTIFICATION_BYTES];
    r[0] = 1;
    r[IDENTIFICATION_BYTES - 1] = 0xff;
    r
}

impl GeneratedIdentity<'_> {
    /// Zoom step `z`: focal length in 0.1 mm (geometric interpolation) and
    /// the widest aperture as a 1/3-stop index from F1.
    fn zoom_step(&self, z: usize) -> (u16, u8) {
        let last = (self.zoom_steps.max(1) - 1) as f64;
        let t = if last == 0. { 0. } else { z as f64 / last };
        let (short, long) = (self.focal.0 as f64, self.focal.1 as f64);
        let focal = (short * (long / short).powf(t)).round() as u16;
        let (open_short, open_long) = (thirds(self.f_numbers.0), thirds(self.f_numbers.1));
        let open = (open_short as f64 + (open_long as f64 - open_short as f64) * t).round() as u8;
        (focal, open)
    }

    /// Catalog 6, the lens data the X-T5 body stores in its configuration
    /// memory. Content is generated from this identity; the layout is what the
    /// body reads (static, 4.31 image).
    fn lens_data(&self, command_bitmap: &[u8]) -> Vec<u8> {
        const LENS_BLOCKS: u16 = 39;
        let blocks = LENS_BLOCKS + 4;
        let mut data = vec![0u8; blocks as usize * CATALOG_BLOCK_BYTES];
        let at = |config: u32| -> usize {
            match config {
                0x722000.. => (config - 0x722000) as usize,
                _ => LENS_BLOCKS as usize * CATALOG_BLOCK_BYTES + (config - 0x720000) as usize,
            }
        };
        let mut put = |config: u32, bytes: &[u8]| {
            let offset = at(config);
            data[offset..offset + bytes.len()].copy_from_slice(bytes);
        };
        let le = |values: &[u16]| {
            values
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        put(0x720000, &self.class);
        put(0x720014, &self.serial);
        put(0x720038, b"FUJIFILM");
        let name = self.model.as_bytes();
        put(0x72004a, &name[..name.len().min(63)]);
        if !command_bitmap.is_empty() {
            put(0x7200bf, command_bitmap);
        }
        let steps = self.zoom_steps.clamp(1, 100) as usize;
        let open_short = thirds(self.f_numbers.0);
        let smallest = thirds(self.f_numbers.2);
        let count = (smallest.saturating_sub(open_short) + 1).min(31) as usize;
        put(0x720f80, &[steps as u8]);
        put(0x720f82, &[count as u8]);
        let zoom: Vec<(u16, u8)> = (0..steps).map(|z| self.zoom_step(z)).collect();
        let focal: Vec<u16> = zoom.iter().map(|(f, _)| *f).collect();
        put(0x722134, &le(&focal));
        put(0x7221fd, &le(&focal));
        put(
            0x7222c8,
            &zoom
                .iter()
                .map(|(_, open)| open - open_short)
                .collect::<Vec<_>>(),
        );
        put(0x72232d, &vec![(count - 1) as u8; steps]);
        let f_numbers: Vec<u16> = (0..count)
            .map(|c| NOMINAL_F[open_short as usize + c])
            .collect();
        put(0x722530, &le(&f_numbers));
        let mut index = vec![0xffu8; 31 * steps];
        let mut av = vec![0u16; 31 * steps];
        for z in 0..steps {
            for c in 0..count {
                index[31 * z + c] = c as u8;
                av[31 * z + c] = (((open_short as u32 + c as u32) * 1000 + 1) / 3) as u16;
            }
        }
        put(0x734600, &index);
        put(0x732400, &le(&av));
        let travel = (self.focus.max - self.focus.min) as u32;
        let infinity = self.focus.min as i32 + (travel / 20) as i32;
        put(0x720317, &le(&vec![infinity as u16; steps]));
        let span = travel * 9 / 10;
        let offsets = [span / 8, span / 2, span * 17 / 18, span, span, span];
        for (table, offset) in [
            0x7203e0u32,
            0x7204a9,
            0x720572,
            0x72063b,
            0x720704,
            0x7207cd,
        ]
        .iter()
        .zip(offsets)
        {
            put(*table, &le(&vec![offset as u16; steps]));
        }
        for table in [0x7207f7u32, 0x7208c0, 0x720989] {
            put(table, &le(&vec![offsets[2] as u16; steps]));
        }
        put(0x720a6b, &le(&vec![self.focus.min as u16; steps]));
        put(0x7209a2, &le(&vec![self.focus.max as u16; steps]));
        for table in [0x720cd2u32, 0x720d9b, 0x720b40, 0x720c09] {
            put(table, &le(&vec![(travel / 80) as u16; steps]));
        }
        let scan = (travel * 3 / 2).min(0x7ffe) as u16;
        for table in [
            0x721674u32,
            0x7216c4,
            0x721714,
            0x721764,
            0x7217b4,
            0x721804,
            0x721854,
            0x7218a4,
            0x7218f4,
            0x721944,
            0x721994,
            0x7219e4,
            0x721a34,
            0x721a84,
        ] {
            put(table, &le(&vec![scan; steps]));
        }
        let fastest = (self.focus.units_per_ms as u32 * 1000).min(0x7ffe) as u16;
        put(0x7215a6, &le(&[fastest, fastest]));
        put(0x721213, &[steps as u8]);
        put(0x722640, &le(&[1000]));
        put(0x722643, &le(&vec![(span / 20).max(1) as u16; steps]));
        let near_units = f64::from(offsets[2].max(1));
        let closest_mm = f64::from(self.closest_cm) * 10.;
        let curve: Vec<u16> = zoom
            .iter()
            .flat_map(|(focal, _)| {
                let f = f64::from(*focal) / 10.;
                let shift_mm = f * f / (closest_mm - f).max(f);
                let value = (shift_mm * 100_000. / near_units)
                    .round()
                    .clamp(1., 65_535.) as u16;
                [value; 11]
            })
            .collect();
        put(0x731b00, &le(&curve));
        let grid: Vec<u16> = (1..=6u32).map(|k| (span * k / 6) as u16).collect();
        put(0x72c000, &le(&grid.repeat(steps)));
        // The X-T5 requires the 0xaa55 marker at +0x47 of the first of the
        // last four blocks of selector 6.
        let marker = LENS_BLOCKS as usize * CATALOG_BLOCK_BYTES + 0x47;
        data[marker] = 0x55;
        data[marker + 1] = 0xaa;
        data
    }
}
