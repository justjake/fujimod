//! X-S20 advertised bank snapshot map. See ../../XS20.md for evidence limits.
use super::{Capabilities, Identity, Property};
use crate::recipe::Setting;
use fujimod_ptp::{DeviceInfo, GET_DEVICE_PROP_VALUE, SET_DEVICE_PROP_VALUE};
use std::collections::BTreeMap;

impl Capabilities {
    /// Construct an opaque C1–C4 snapshot map from caller-obtained DeviceInfo.
    ///
    /// Only advertised bank properties are read. Smooth Skin is excluded even
    /// if advertised; the public X-S20 report explicitly refuses that property.
    /// Firmware/serial are retained for the existing per-read identity check,
    /// but no firmware-qualified semantic values or writes are inferred.
    /// `settings::read(..., Target::Slot(n))` reads USB mode and changes D18C
    /// to select the slot. It does not restore the previous selection.
    /// Live reads, recipe writes and renaming remain unavailable. Use
    /// `read_advertised_slot` for optional advertised names and checked selection;
    /// `read_slot` unconditionally requests a name outside this map.
    pub fn xs20_bank_snapshot(info: &DeviceInfo) -> Result<Self, String> {
        if info.manufacturer != "FUJIFILM" || info.model != "X-S20" {
            return Err("X-S20 snapshot requires matching DeviceInfo identity".into());
        }
        if info.device_version.trim().is_empty() {
            return Err("X-S20 snapshot requires reported firmware identity".into());
        }
        for operation in [GET_DEVICE_PROP_VALUE, SET_DEVICE_PROP_VALUE] {
            if !info.operations.contains(&operation) {
                return Err("X-S20 snapshot requires advertised property operations".into());
            }
        }
        for code in [0xd16e, 0xd18c] {
            if !info.properties.contains(&code) {
                return Err("X-S20 snapshot requires advertised USB mode and bank selector".into());
            }
        }
        let properties: BTreeMap<_, _> = super::SETTING_CODES
            .iter()
            .copied()
            .filter(|(setting, code, _)| {
                *setting != Setting::SmoothSkin && info.properties.contains(code)
            })
            .map(|(setting, code, _)| {
                (
                    setting,
                    Property {
                        slot_code: Some(code),
                        live_code: None,
                        values: BTreeMap::new(),
                        requires: BTreeMap::new(),
                    },
                )
            })
            .collect();
        if properties.is_empty() {
            return Err("X-S20 has no advertised snapshot properties".into());
        }
        Ok(Self {
            identity: Identity {
                model: info.model.clone(),
                firmware: info.device_version.clone(),
                serial: info.serial_number.clone(),
            },
            slots: 4,
            selector: Some(0xd18c),
            required_usb_mode: 6,
            properties,
            write_order: Vec::new(),
            qualification: String::new(),
        })
    }
}
