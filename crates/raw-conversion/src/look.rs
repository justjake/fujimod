//! Import a single look, keeping source-specific omissions separate from
//! camera compatibility. No device is opened or modified.
use crate::{recipe, xraw};
use fujimod_fuji_ptp::{
    backup::{NativeLook, SettingsFile, legacy, xe5, xt5::Inspector},
    fujikit::Document,
    recipe::{Recipe, Setting},
};

/// Explicit source format. Indices and camera slots start at one.
#[derive(Debug, Clone, Copy)]
pub enum Source<'a> {
    Photo,
    /// Explicit metadata interpretation; unknown scaling remains the default.
    PhotoWithOptions(recipe::ExtractionOptions),
    XRaw(xraw::Format),
    FujiKit {
        look: usize,
    },
    Portable,
    X100viBackup {
        firmware: &'a str,
        slot: u8,
    },
    /// X100F and X-T3 sample layouts. X-T3 imports require a matching checksum.
    LegacyBackup {
        slot: u8,
    },
    /// X-E5 film simulation dial positions FS1 to FS3, separate from C1 to C7.
    Xe5Dial {
        position: u8,
    },
    Xt5Backup {
        slot: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unresolved {
    MakerNote(u16),
    Profile(xraw::RecipeIssue),
    NativeSetting(Setting),
    /// A recorded value disabled by an explicit source setting.
    Inactive(Setting, fujimod_fuji_ptp::recipe::Value),
}

/// A view of recipe settings only. Keep the source document if you need its
/// attribution, notes, exposure suggestions or camera-specific fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    known: Recipe,
    unresolved: Vec<Unresolved>,
}
impl Import {
    fn recorded(mut self) -> Self {
        for setting in fujimod_fuji_ptp::settings::inactive_look_fields(&self.known) {
            if let Some(value) = self.known.settings.remove(&setting) {
                self.unresolved.push(Unresolved::Inactive(setting, value));
            }
        }
        self
    }

    /// Inspect the recognized subset. To accept a partial import after review,
    /// explicitly select or clone these fields. No missing value is defaulted.
    pub fn known(&self) -> &Recipe {
        &self.known
    }
    pub fn unresolved(&self) -> &[Unresolved] {
        &self.unresolved
    }
    /// Fail if a recognized source control could not be represented. This
    /// does not imply that a photo contains every original camera setting.
    pub fn into_recipe(self) -> Result<Recipe, String> {
        if !self.unresolved.is_empty() {
            return Err(format!(
                "review {} unresolved source fields",
                self.unresolved.len()
            ));
        }
        if self.known.settings.is_empty() {
            return Err("no portable settings in source".into());
        }
        Ok(self.known)
    }
    /// For a platform that has already read the metadata or a JPEG prefix.
    pub fn from_metadata(metadata: &fujimod_photo_metadata::Metadata) -> Self {
        Self::from_metadata_with_options(metadata, recipe::ExtractionOptions::default())
    }
    /// Resolve metadata ambiguities only using caller-selected policy.
    pub fn from_metadata_with_options(
        metadata: &fujimod_photo_metadata::Metadata,
        options: recipe::ExtractionOptions,
    ) -> Self {
        let extracted = recipe::from_fujifilm_metadata_with_options(metadata, options);
        Self {
            known: extracted.recipe,
            unresolved: extracted
                .unmapped
                .into_iter()
                .map(Unresolved::MakerNote)
                .collect(),
        }
        .recorded()
    }
    pub fn from_native(look: NativeLook) -> Self {
        Self {
            known: look.recipe,
            unresolved: look
                .unresolved
                .into_keys()
                .map(Unresolved::NativeSetting)
                .collect(),
        }
        .recorded()
    }
    pub fn from_profile(profile: &xraw::Imported) -> Self {
        let report = profile.recipe();
        Self {
            known: report.recipe,
            unresolved: report.issues.into_iter().map(Unresolved::Profile).collect(),
        }
        .recorded()
    }
}

impl Source<'_> {
    /// Decode only the selected format. The caller controls the size of
    /// local photo inputs. Both XML and JSON parsers limit text to 1 MiB.
    pub fn read(self, bytes: &[u8]) -> Result<Import, String> {
        let text = || std::str::from_utf8(bytes).map_err(|_| "expected UTF-8 text");
        let native = || {
            if bytes.len() > 70524 {
                return Err("unsupported native backup length".into());
            }
            SettingsFile::parse(bytes.to_vec())
        };
        let known = match self {
            Self::Photo | Self::PhotoWithOptions(_) => {
                let metadata = fujimod_photo_metadata::read(bytes).map_err(|e| e.to_string())?;
                let options = match self {
                    Self::PhotoWithOptions(options) => options,
                    _ => recipe::ExtractionOptions::default(),
                };
                return Ok(Import::from_metadata_with_options(&metadata, options));
            }
            Self::XRaw(format) => return Ok(Import::from_profile(&xraw::parse(text()?, format)?)),
            Self::FujiKit { look } => {
                let i = look.checked_sub(1).ok_or("look numbers start at one")?;
                let doc = Document::from_json(text()?)?;
                doc.looks()
                    .get(i)
                    .ok_or("requested look is absent")?
                    .recipe
                    .clone()
            }
            Self::Portable => Recipe::from_json(text()?)?,
            Self::X100viBackup { firmware, slot } => {
                return Ok(Import::from_native(native()?.inspect_look(firmware, slot)?));
            }
            Self::LegacyBackup { slot } => {
                let file = native()?;
                let inspector = legacy::Inspector::new(&file)?;
                if inspector.checksum().is_some_and(|sum| !sum.matches) {
                    return Err("X-T3 backup checksum does not match".into());
                }
                return Ok(Import::from_native(inspector.inspect_look(slot)?));
            }
            Self::Xe5Dial { position } => {
                let file = native()?;
                let inspector = xe5::Inspector::new(&file)?;
                return Ok(Import::from_native(inspector.inspect_look(position)?));
            }
            Self::Xt5Backup { slot } => {
                let file = native()?;
                let inspector = Inspector::new(&file)?;
                if !inspector.checksum().matches {
                    return Err("X-T5 backup checksum does not match".into());
                }
                return Ok(Import::from_native(inspector.inspect_look(slot)?));
            }
        };
        let result = Import {
            known,
            unresolved: Vec::new(),
        };
        // A portable patch is explicit user intent. Preserve every request,
        // even if the destination's review will reject a conflict.
        Ok(if matches!(self, Self::Portable) {
            result
        } else {
            result.recorded()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jpeg::synthetic;
    use fujimod_fuji_ptp::{
        recipe::Value,
        settings::{self, Capabilities, Identity, Snapshot, Target},
    };
    use std::collections::BTreeMap;

    #[test]
    fn jpeg_to_portable_to_a_different_cameras_review() {
        let photo = synthetic(
            640,
            480,
            400,
            &[
                (0x1401, 0x600),
                (0x1003, 0),
                (0x100e, 0x280),
                (0x1047, 32),
                (0x104c, 16),
            ],
        );
        let look = Source::Photo.read(&photo).unwrap().into_recipe().unwrap();
        assert_eq!(
            look.settings[&Setting::FilmSimulation],
            Value::Choice("Classic Chrome".into())
        );
        assert_eq!(look.settings[&Setting::NoiseReduction], Value::Integer(-1));
        assert_eq!(
            look.settings[&Setting::Grain],
            Value::Choice("WEAK SMALL".into())
        );
        assert_eq!(look.settings.len(), 4);
        let file = look.to_json().unwrap();
        let reopened = Source::Portable
            .read(file.as_bytes())
            .unwrap()
            .into_recipe()
            .unwrap();
        assert_eq!(reopened, look);
        let identity = Identity {
            model: "X-T5".into(),
            firmware: "4.20".into(),
            serial: "test".into(),
        };
        let caps = Capabilities::documented(identity.clone()).unwrap();
        let before = Snapshot {
            identity,
            target: Target::Slot(2),
            values: [
                (Setting::FilmSimulation, Value::Choice("PROVIA".into())),
                (Setting::NoiseReduction, Value::Integer(1)),
                (Setting::Color, Value::Integer(0)),
                (Setting::Grain, Value::Choice("OFF".into())),
            ]
            .into_iter()
            .map(|(k, v)| (k, caps.properties[&k].values[&v].clone()))
            .collect(),
        };
        let report = settings::review(&caps, &before, &reopened);
        assert!(report.can_plan);
        assert_eq!(report.planned_changes.len(), 4);
        assert!(!report.is_compatible());
        assert_eq!(report.issues, [settings::ReviewIssue::MissingQualification]);
    }

    #[test]
    fn malformed_partial_or_empty_imports_cannot_be_mistaken_for_complete_recipes() {
        let photo = synthetic(320, 200, 100, &[(0x1001, 3), (0x1401, 0xffff)]);
        let import = Source::Photo.read(&photo).unwrap();
        assert_eq!(
            import.known().settings,
            BTreeMap::from([(Setting::Sharpness, Value::Integer(0))])
        );
        assert_eq!(import.unresolved(), [Unresolved::MakerNote(0x1401)]);
        assert!(import.into_recipe().is_err());
        let blank = synthetic(320, 200, 100, &[]);
        assert!(Source::Photo.read(&blank).unwrap().into_recipe().is_err());
        let xml=br#"<ConversionProfile application="XRFC" version="1.12.0.0"><PropertyGroup label="A"><FilmSimulation>Acros</FilmSimulation><Future>99</Future></PropertyGroup></ConversionProfile>"#;
        let profile = Source::XRaw(xraw::Format::Fp3).read(xml).unwrap();
        assert_eq!(profile.known().name, "A");
        assert!(
            matches!(profile.unresolved(),[Unresolved::Profile(issue)] if issue.field=="Future")
        );
        assert!(profile.into_recipe().is_err());
        assert!(Source::Portable.read(xml).is_err());
        assert!(Source::Photo.read(xml).is_err());
        assert!(Source::XRaw(xraw::Format::Fp1).read(&photo).is_err());
    }

    #[test]
    fn picks_one_look_from_a_list_without_exporting_advice() {
        let entry = r#"{"name":"First","film_sim":"Classic Chrome","grain":"Weak Small","color_chrome":"Weak","color_chrome_fx_blue":"Off","white_balance":"Daylight","kelvin":0,"wb_shift_r":2,"wb_shift_b":-3,"dynamic_range":"DR200","highlight":-0.5,"shadow":1.5,"color":1,"sharpness":-1,"noise_reduction":-4,"clarity":0,"why":"Note"}"#;
        let list = format!("[{entry},{}]", entry.replace("First", "Second"));
        let read = |look| Source::FujiKit { look }.read(list.as_bytes());
        for n in [0, 3, usize::MAX] {
            assert!(read(n).is_err());
        }
        let look = read(2).unwrap().into_recipe().unwrap();
        assert_eq!(look.name, "Second");
        assert!(!look.to_json().unwrap().contains("Note"));
        assert!(!look.settings.contains_key(&Setting::Kelvin));
        assert_eq!(look.settings[&Setting::Highlight], Value::HalfSteps(-1));
    }

    #[test]
    fn dial_positions_are_distinct_from_custom_banks_and_same_size_files() {
        let mut bytes = vec![0u8; 70524];
        bytes[..24].copy_from_slice(b"FUJIFILMX-BACKUP0100X-E5");
        bytes[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
        bytes[0xa0..0xa4].copy_from_slice(&(70524u32 - 0xa8).to_le_bytes());
        bytes[1991] = 1;
        bytes[1997] = 0x0f;
        let dial = |position| Source::Xe5Dial { position };
        for (position, film) in [(1, "PROVIA"), (3, "Classic Chrome")] {
            let import = dial(position).read(&bytes).unwrap();
            assert_eq!(
                import.known.settings[&Setting::FilmSimulation],
                Value::Choice(film.into())
            );
        }
        for position in [0, 4, 7] {
            assert!(dial(position).read(&bytes).is_err());
        }
        bytes[20..26].copy_from_slice(b"X100VI");
        assert!(dial(1).read(&bytes).is_err());
    }

    #[test]
    fn legacy_import_checks_the_xt3_checksum_and_preserves_unknown_grain_size() {
        for (model, len) in [("X100F", 5660usize), ("X-T3", 33404)] {
            let mut bytes = vec![0; len];
            bytes[..20].copy_from_slice(b"FUJIFILMX-BACKUP0100");
            bytes[20..20 + model.len()].copy_from_slice(model.as_bytes());
            bytes[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
            bytes[0xa0..0xa4].copy_from_slice(&((len - 0xa8) as u32).to_le_bytes());
            let source = Source::LegacyBackup { slot: 7 };
            if model == "X-T3" {
                assert!(source.read(&bytes).is_err());
                bytes[176..178].copy_from_slice(&0xff56u16.to_le_bytes());
            }
            let imported = source.read(&bytes).unwrap();
            assert!(
                imported
                    .unresolved
                    .contains(&Unresolved::NativeSetting(Setting::Grain))
            );
            assert!(imported.into_recipe().is_err());
        }
    }

    #[test]
    fn native_import_checks_layout_and_keeps_unknowns_out_of_the_recipe() {
        let mut bytes = vec![0u8; 0x977c];
        bytes[..24].copy_from_slice(b"FUJIFILMX-BACKUP0100X-T5");
        bytes[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
        bytes[0xa0..0xa4].copy_from_slice(&(0x977cu32 - 0xa8).to_le_bytes());
        let base = 0x7c00 + 6 * 0x400;
        bytes[base + 0x1cf] = b'G';
        bytes[base + 0x4c] = 255;
        let source = Source::Xt5Backup { slot: 7 };
        assert!(source.read(&bytes).is_err());
        let checksum = Inspector::new(&SettingsFile::parse(bytes.clone()).unwrap())
            .unwrap()
            .checksum()
            .computed;
        bytes[0xe8..0xea].copy_from_slice(&checksum.to_le_bytes());
        let imported = source.read(&bytes).unwrap();
        assert_eq!(imported.known().name, "G");
        assert!(
            imported
                .unresolved()
                .contains(&Unresolved::NativeSetting(Setting::FilmSimulation))
        );
        assert!(imported.into_recipe().is_err());
        assert!(Source::Xt5Backup { slot: 0 }.read(&bytes).is_err());
        assert!(
            Source::X100viBackup {
                firmware: "1.31",
                slot: 7
            }
            .read(&bytes)
            .is_err()
        );
    }

    #[test]
    fn recorded_monochrome_settings_exclude_dormant_color_but_explicit_patches_survive() {
        let xml=br#"<ConversionProfile application="XRFC" version="1.10.0.0"><PropertyGroup><FilmSimulation>Acros</FilmSimulation><Color>3</Color></PropertyGroup></ConversionProfile>"#;
        let import = Source::XRaw(xraw::Format::Fp1).read(xml).unwrap();
        assert!(!import.known().settings.contains_key(&Setting::Color));
        assert_eq!(
            import.unresolved(),
            [Unresolved::Inactive(Setting::Color, Value::Integer(3))]
        );
        let mut patch = import.known().clone();
        patch.settings.insert(Setting::Color, Value::Integer(3));
        let bytes = patch.to_json().unwrap();
        assert_eq!(
            Source::Portable
                .read(bytes.as_bytes())
                .unwrap()
                .into_recipe()
                .unwrap(),
            patch
        );
        patch.settings.remove(&Setting::FilmSimulation);
        assert!(settings::inactive_look_fields(&patch).is_empty());
    }
}
