//! Translation of discovered btleplug metadata, without device I/O.
use crate::camera::bluetooth::{Advertisement, Error, FujiBle, Uuid, workflow::Candidate};
use btleplug::api::{CharPropFlags, Characteristic, PeripheralProperties};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn candidate<P>(peer: P, props: &PeripheralProperties) -> Option<Candidate<P>> {
    // btleplug separates the company identifier from its manufacturer payload.
    // A payload beginning with company-like bytes still remains a payload.
    let advertisement = match props.manufacturer_data.get(&FujiBle::COMPANY_ID) {
        Some(payload) => Advertisement::parse_payload(payload, &props.services),
        None => Advertisement::parse(&[], &props.services),
    }?;
    let local_name = props
        .advertisement_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .or(props.local_name.as_deref())
        .unwrap_or_default()
        .as_bytes()
        .to_vec();
    Some(Candidate {
        peer,
        local_name,
        advertisement,
    })
}

pub(super) struct Catalog {
    chars: BTreeMap<Uuid, Vec<Characteristic>>,
}
impl Catalog {
    pub(super) fn new(chars: impl IntoIterator<Item = Characteristic>) -> Result<Self, Error> {
        let mut catalog = Self {
            chars: BTreeMap::new(),
        };
        // Identical repeated discovery records describe the same characteristic.
        // Different services or conflicting metadata remain ambiguous at use.
        for characteristic in chars.into_iter().collect::<BTreeSet<_>>() {
            catalog
                .chars
                .entry(characteristic.uuid)
                .or_default()
                .push(characteristic);
        }
        if catalog.chars.is_empty() {
            return Err(Error::Transport("empty Bluetooth discovery".into()));
        }
        Ok(catalog)
    }
    pub(super) fn has(&self, uuid: Uuid) -> bool {
        self.chars.contains_key(&uuid)
    }
    fn unique(&self, uuid: Uuid) -> Result<&Characteristic, Error> {
        match self.chars.get(&uuid).map(Vec::as_slice) {
            None | Some([]) => Err(Error::Missing(uuid)),
            Some([characteristic]) => Ok(characteristic),
            Some(_) => Err(Error::Transport(format!(
                "ambiguous discovered characteristic {uuid}"
            ))),
        }
    }
    fn require(&self, uuid: Uuid, flag: CharPropFlags) -> Result<&Characteristic, Error> {
        let characteristic = self.unique(uuid)?;
        if !characteristic.properties.contains(flag) {
            return Err(Error::Unsupported);
        }
        Ok(characteristic)
    }
    pub(super) fn read(&self, uuid: Uuid) -> Result<&Characteristic, Error> {
        self.require(uuid, CharPropFlags::READ)
    }
    pub(super) fn write(&self, uuid: Uuid) -> Result<&Characteristic, Error> {
        self.require(uuid, CharPropFlags::WRITE)
    }
    pub(super) fn subscription(
        &self,
        uuid: Uuid,
        indication: bool,
    ) -> Result<&Characteristic, Error> {
        let flag = if indication {
            CharPropFlags::INDICATE
        } else {
            CharPropFlags::NOTIFY
        };
        let characteristic = self.require(uuid, flag)?;
        // btleplug 0.13.5 subscribe has no mode parameter. WinRT and Android
        // prefer indications. CoreBluetooth/BlueZ delegate mode choice to the
        // OS. Require an unambiguous mode for portable subscription semantics.
        if characteristic
            .properties
            .contains(CharPropFlags::INDICATE | CharPropFlags::NOTIFY)
        {
            return Err(Error::Unsupported);
        }
        Ok(characteristic)
    }
}

/// One acknowledged ATT write, without relying on backend long-write support.
/// An invalid MTU cannot establish a safe payload size.
pub(super) fn write_limit(mtu: u16) -> usize {
    if mtu < 23 {
        0
    } else {
        usize::from(mtu - 3).min(512)
    }
}
