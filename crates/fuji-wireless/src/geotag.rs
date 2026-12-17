//! Opt-in legacy D500 writes and experimental Camera Remote negotiation.
use crate::{Error, Result, gallery::Profile};
use fujimod_ptp::{Session, Transport};

pub const LOCATION: u16 = 0xd500;

/// The transcript's location string. The two unqualified M/K fields are
/// preserved at their recorded zero values; this is not an altitude/speed API.
#[derive(Clone, PartialEq, Eq)]
pub struct LegacyLocation(String);

impl std::fmt::Debug for LegacyLocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LegacyLocation(<redacted>)")
    }
}

impl LegacyLocation {
    /// Construct coordinates in degrees/minutes with six fractional minute
    /// digits. `timestamp` is exactly `YYYY:MM:DD HH:MM:SS.sss`; its time zone
    /// must be chosen by the caller because the transcript does not establish it.
    pub fn from_degrees(latitude: f64, longitude: f64, timestamp: &str) -> Result<Self> {
        fn coordinate(value: f64, limit: u32, width: usize) -> Result<String> {
            if !value.is_finite() || value.abs() > f64::from(limit) {
                return Err(invalid());
            }
            let minutes = (value.abs() * 60_000_000.0).round() as u64;
            Ok(format!(
                "{:0width$}{:02}.{:06}",
                minutes / 60_000_000,
                minutes / 1_000_000 % 60,
                minutes % 1_000_000
            ))
        }
        let lat = coordinate(latitude, 90, 2)?;
        let lon = coordinate(longitude, 180, 3)?;
        Self::parse(&format!(
            "{lat},{} {lon},{} 00000.00,M 000.0,K {timestamp}",
            if latitude.is_sign_negative() {
                'S'
            } else {
                'N'
            },
            if longitude.is_sign_negative() {
                'W'
            } else {
                'E'
            }
        ))
    }

    /// Validate the recorded fixed-width grammar without rounding or accepting
    /// extra fields, nonzero unqualified fields, embedded NULs or trailing text.
    pub fn parse(text: &str) -> Result<Self> {
        let b = text.as_bytes();
        if b.len() != 71 || !text.is_ascii() {
            return Err(invalid());
        }
        fn number(b: &[u8]) -> Option<u32> {
            b.iter().try_fold(0, |n, c| {
                c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0'))
            })
        }
        fn coord(b: &[u8], degrees: usize, limit: u32) -> bool {
            let Some(d) = number(&b[..degrees]) else {
                return false;
            };
            let Some(m) = number(&b[degrees..degrees + 2]) else {
                return false;
            };
            let Some(f) = number(&b[degrees + 3..]) else {
                return false;
            };
            b[degrees + 2] == b'.' && m < 60 && d <= limit && (d != limit || (m == 0 && f == 0))
        }
        if !coord(&b[..11], 2, 90)
            || b[11] != b','
            || !matches!(b[12], b'N' | b'S')
            || b[13] != b' '
            || !coord(&b[14..26], 3, 180)
            || b[26] != b','
            || !matches!(b[27], b'E' | b'W')
            || &b[28..48] != b" 00000.00,M 000.0,K "
        {
            return Err(invalid());
        }
        let t = &b[48..];
        if t[4] != b':'
            || t[7] != b':'
            || t[10] != b' '
            || t[13] != b':'
            || t[16] != b':'
            || t[19] != b'.'
        {
            return Err(invalid());
        }
        let fields = [
            number(&t[..4]),
            number(&t[5..7]),
            number(&t[8..10]),
            number(&t[11..13]),
            number(&t[14..16]),
            number(&t[17..19]),
            number(&t[20..]),
        ];
        let [
            Some(y),
            Some(m),
            Some(d),
            Some(h),
            Some(min),
            Some(sec),
            Some(_ms),
        ] = fields
        else {
            return Err(invalid());
        };
        let days = match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => {
                if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
                    29
                } else {
                    28
                }
            }
            _ => 0,
        };
        if y == 0 || d == 0 || d > days || h > 23 || min > 59 || sec > 59 {
            return Err(invalid());
        }
        Ok(Self(text.into()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// PTP string: one-byte UTF-16 unit count including NUL, then LE units.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(145);
        fujimod_ptp::write_string(&mut bytes, &self.0);
        bytes
    }
}
fn invalid() -> Error {
    Error::Protocol("invalid legacy D500 location string".into())
}

/// Send exactly one D500 property write on an already prepared legacy session.
/// No access request, mode switch, retry, periodic update or cleanup is inferred.
/// The caller owns transport deadlines. A successful reply acknowledges the
/// property write, not that subsequent images contain GPS metadata.
pub async fn write<T: Transport>(
    session: &mut Session<T>,
    profile: Profile,
    location: &LegacyLocation,
) -> Result<()> {
    if !matches!(profile, Profile::Legacy | Profile::LegacyRemote) {
        return Err(Error::Protocol(
            "D500 location writes are established only for legacy Wi-Fi".into(),
        ));
    }
    session
        .call(
            fujimod_ptp::SET_DEVICE_PROP_VALUE,
            &[u32::from(LOCATION)],
            Some(&location.encode()),
        )
        .await?;
    Ok(())
}

/// Experimental Camera Remote sequence. The public transcript identifies
/// client state 10 and GPS version 2. Never negotiate on a transfer offer.
pub async fn send<T: Transport>(
    session: &mut Session<T>,
    access: crate::client::Access,
    location: impl FnOnce() -> Option<LegacyLocation>,
) -> Result<()> {
    use crate::gallery::{get, negotiate, set};
    const GPS_VERSION: u16 = 0xdf31;
    let n = negotiate(session, access.polls, access.interval).await?;
    if n.profile() == Profile::XApp || !matches!(n.camera_state, 2 | 6 | 11) {
        return Err(Error::Protocol(
            "expected legacy Camera Remote access".into(),
        ));
    }
    set(session, crate::CLIENT_STATE, &10u16.to_le_bytes()).await?;
    let version = get(session, GPS_VERSION).await?;
    if version != 2u32.to_le_bytes() {
        return Err(Error::Protocol("unsupported legacy GPS version".into()));
    }
    set(session, GPS_VERSION, &version).await?;
    let fix = location().ok_or(Error::Canceled)?;
    write(session, n.profile(), &fix).await
}
