use super::{Capabilities, Snapshot, Target, encoded, get, put};
use crate::recipe::{Recipe, Setting};
use fujimod_ptp::{self as ptp, DeviceInfo, Session, Transport};
use std::collections::{BTreeMap, BTreeSet};

/// A bank read with raw identity-bound values and explicitly qualified decoding.
#[derive(Debug, Clone)]
pub struct BankRead {
    pub snapshot: Snapshot,
    /// None means the peer did not advertise D18D; Some("") is an empty name.
    pub name: Option<String>,
    /// Decoded values only; this is not an active-only portable recipe.
    pub semantic: Recipe,
    /// Settings retained as raw bytes but absent from the supplied semantic map.
    pub unmapped: BTreeSet<Setting>,
}

/// Read one bank using fresh DeviceInfo advertisements and selector readbacks.
///
/// Requires a valid slot and a nonempty, bank-only capability map. After identity
/// and advertisements are checked, validates USB mode, selects the bank and
/// checks D18C before and after all reads. Only D18C is written. Selection is
/// left on this bank even on failure; no recovery writes are attempted.
/// Errors never return a partial snapshot attributed to a possibly wrong bank.
/// D18D names are read only if advertised. Missing required settings fail before
/// any property access rather than silently returning an incomplete snapshot.
/// Selector checks detect changes at those boundaries, not concurrent changes
/// away and back between checks. Callers must serialize camera ownership.
pub async fn read_advertised_slot<T: Transport>(
    session: &mut Session<T>,
    caps: &Capabilities,
    slot: u8,
) -> Result<BankRead, String> {
    if slot == 0 || slot > caps.slots || caps.properties.is_empty() {
        return Err("invalid bank snapshot scope".into());
    }
    let selector = caps.selector.ok_or("bank selector unavailable")?;
    if selector != 0xd18c
        || caps
            .properties
            .values()
            .any(|p| !matches!(p.slot_code, Some(0xd18e..=0xd1a4)))
    {
        return Err("unsupported bank snapshot property map".into());
    }
    let reply = session
        .call(ptp::GET_DEVICE_INFO, &[], None)
        .await
        .map_err(|e| e.to_string())?;
    let info = DeviceInfo::parse(&reply.data).map_err(|e| e.to_string())?;
    if info.manufacturer != "FUJIFILM"
        || info.model != caps.identity.model
        || info.device_version != caps.identity.firmware
        || info.serial_number != caps.identity.serial
    {
        return Err("camera identity differs from bank snapshot map".into());
    }
    if ![ptp::GET_DEVICE_PROP_VALUE, ptp::SET_DEVICE_PROP_VALUE]
        .iter()
        .all(|op| info.operations.contains(op))
        || ![0xd16e, selector]
            .iter()
            .all(|code| info.properties.contains(code))
        || caps
            .properties
            .values()
            .any(|p| !info.properties.contains(&p.slot_code.unwrap()))
    {
        return Err("bank snapshot operations or properties are not advertised".into());
    }
    let mode = get(session, 0xd16e).await?;
    if unsigned(&mode)? != caps.required_usb_mode {
        return Err("camera USB mode differs from snapshot map".into());
    }
    let old = get(session, selector).await?;
    if !matches!(old.len(), 1 | 2 | 4) {
        return Err("unsupported selector width".into());
    }
    put(
        session,
        selector,
        &u32::from(slot).to_le_bytes()[..old.len()],
    )
    .await?;
    // put already verifies the selector before any bank value is read.
    let mut values = BTreeMap::new();
    for (setting, property) in &caps.properties {
        values.insert(*setting, get(session, property.slot_code.unwrap()).await?);
    }
    let name = if info.properties.contains(&0xd18d) {
        let bytes = get(session, 0xd18d).await?;
        let mut reader = ptp::Reader::new(&bytes);
        let name = reader.string().map_err(|e| e.to_string())?;
        if reader.remaining() != 0 {
            return Err("trailing bank name data".into());
        }
        Some(name)
    } else {
        None
    };
    verify_selector(session, selector, slot).await?;
    let snapshot = Snapshot {
        identity: caps.identity.clone(),
        target: Target::Slot(slot),
        values,
    };
    let settings: BTreeMap<_, _> = snapshot
        .values
        .iter()
        .filter_map(|(setting, bytes)| {
            caps.properties[setting]
                .values
                .iter()
                .find(|(value, raw)| {
                    encoded(*setting, value, raw, bytes.len()).is_ok_and(|raw| raw == *bytes)
                })
                .map(|(value, _)| (*setting, value.clone()))
        })
        .collect();
    let unmapped = snapshot
        .values
        .keys()
        .filter(|key| !settings.contains_key(key))
        .copied()
        .collect();
    Ok(BankRead {
        snapshot,
        semantic: Recipe {
            name: name.clone().unwrap_or_default(),
            settings,
        },
        name,
        unmapped,
    })
}
fn unsigned(bytes: &[u8]) -> Result<u64, String> {
    if !matches!(bytes.len(), 1 | 2 | 4 | 8) {
        return Err("unsupported unsigned property width".into());
    }
    Ok(bytes
        .iter()
        .rev()
        .fold(0, |value, byte| (value << 8) | u64::from(*byte)))
}
async fn verify_selector<T: Transport>(
    session: &mut Session<T>,
    code: u16,
    slot: u8,
) -> Result<(), String> {
    if unsigned(&get(session, code).await?)? != u64::from(slot) {
        return Err("bank selector readback changed or ignored".into());
    }
    Ok(())
}
