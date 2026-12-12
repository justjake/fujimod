//! XApp gallery battery indicators. See GALLERY.md for the source and limits.
use super::{Error, Gallery, Profile, Result, Session, Transport, get};

const MULTI: u16 = 0xd242;
const LEVEL: u16 = 0x5001;

/// One XApp observation. Keep the original codes, even on an unknown scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct XAppBattery {
    pub multi: Option<u32>,
    pub level: Option<u32>,
}

impl XAppBattery {
    /// Decode an existing D212 response without consuming the event queue.
    /// Last occurrence per code wins. Do not mix samples from separate responses.
    pub fn from_events(changes: &[(u16, u32)]) -> Option<Self> {
        let mut sample = Self::default();
        for &(code, value) in changes {
            match code {
                MULTI => sample.multi = Some(value),
                LEVEL => sample.level = Some(value),
                _ => {}
            }
        }
        (sample != Self::default()).then_some(sample)
    }

    /// A coarse display fraction, not a calibrated state of charge. Prefer the
    /// multi-level indication if both are recognized in the same response.
    pub fn fraction(self) -> Option<f64> {
        match self.multi {
            Some(6) => Some(0.1),
            Some(raw @ 7..=11) => Some(f64::from(raw - 6) / 5.0),
            _ => self
                .level
                .filter(|n| (1..=3).contains(n))
                .map(|n| f64::from(n) / 3.0),
        }
    }
}

async fn indicator<T: Transport>(s: &mut Session<T>, code: u16) -> Result<Option<u32>> {
    let bytes = match get(s, code).await {
        Err(Error::Ptp(fujimod_ptp::Error::Response {
            code: fujimod_ptp::DEVICE_PROP_NOT_SUPPORTED,
            ..
        })) => return Ok(None),
        result => result?,
    };
    match bytes.as_slice() {
        [level] if code == LEVEL => Ok(Some(u32::from(*level))),
        [lo, hi] => Ok(Some(u32::from(u16::from_le_bytes([*lo, *hi])))),
        _ => Err(Error::Protocol(
            "unexpected XApp battery property width".into(),
        )),
    }
}

impl Gallery {
    /// Explicit refresh after XApp gallery setup. No event reads, retries or writes.
    pub async fn xapp_battery<T: Transport>(&self, s: &mut Session<T>) -> Result<XAppBattery> {
        if self.profile != Profile::XApp {
            return Err(Error::Protocol(
                "battery indicator requires XApp gallery mode".into(),
            ));
        }
        Ok(XAppBattery {
            multi: indicator(s, MULTI).await?,
            level: indicator(s, LEVEL).await?,
        })
    }
}
