//! Optional device reads and XApp-profile synchronization from public FFSync.
//! See README and THIRD_PARTY for source revisions and qualification.
use crate::{Camera, CameraTime, Error, FujiBle, GattClient, LOCATION, LocationFix, Uuid};
use std::{fmt, time::Duration};

pub const UTC_TIMEZONE: Uuid = Uuid::from_u128(0xc52edbce_1fe2_4ecc_9483_907e6592be9e);
pub const WIFI_MAC: Uuid = Uuid::from_u128(0x49a12959_dfaa_4eb2_89ce_62548ad948f3);
pub const POWER_KEY_STATE: Uuid = Uuid::from_u128(0xf90f7d3a_3b64_45c6_ab21_933900184837);
pub const LENS_NAME: Uuid = Uuid::from_u128(0x68887a7a_10a7_4a4a_aadd_6f9db1abaa0e);
pub const LENS_FIRMWARE: Uuid = Uuid::from_u128(0x621a98d8_6314_4c3e_a683_eea1d6166606);

/// UTC timestamp plus standard (non-DST) zone offset. DST is encoded separately.
#[derive(Debug, Clone, Copy)]
pub struct XAppTime {
    pub utc: CameraTime,
    /// Signed minutes east of UTC. Quarter-hour increments are represented
    /// exactly in the documented hundredths-of-an-hour field.
    pub standard_offset_minutes: i16,
    pub daylight_saving: bool,
}
impl XAppTime {
    pub fn encode(self) -> Result<[u8; 12], Error> {
        // Bound to real time-zone offsets and refuse rounding unsupported fractions.
        if !(-12 * 60..=14 * 60).contains(&self.standard_offset_minutes)
            || self.standard_offset_minutes % 15 != 0
        {
            return Err(Error::Invalid(
                "time zone must be quarter-hour minutes in -12h..+14h",
            ));
        }
        let mut bytes = [0; 12];
        bytes[..7].copy_from_slice(&self.utc.encode()?);
        let offset = i32::from(self.standard_offset_minutes) * 100 / 60;
        bytes[7..11].copy_from_slice(&offset.to_le_bytes());
        bytes[11] = u8::from(self.daylight_saving);
        Ok(bytes)
    }
}
/// Address bytes in display/network order. Formatting is deliberately redacted.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Bssid([u8; 6]);
impl Bssid {
    pub fn octets(self) -> [u8; 6] {
        self.0
    }
    pub fn parse(value: &[u8]) -> Result<Self, Error> {
        let end = value.iter().position(|b| *b == 0).unwrap_or(value.len());
        // FFSync reads ASCII AA-BB-CC-DD-EE-FF and trims whitespace.
        let text = std::str::from_utf8(&value[..end])
            .map_err(|_| Error::Malformed("BSSID ASCII"))?
            .trim();
        let bytes = text.as_bytes();
        if !bytes.is_ascii() || bytes.len() != 17 {
            return Err(Error::Malformed("BSSID length"));
        }
        let mut result = [0; 6];
        for (index, octet) in result.iter_mut().enumerate() {
            if index != 0 && bytes[index * 3 - 1] != b'-' {
                return Err(Error::Malformed("BSSID separator"));
            }
            let hex = &text[index * 3..index * 3 + 2];
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Error::Malformed("BSSID hex"));
            }
            *octet = u8::from_str_radix(hex, 16).map_err(|_| Error::Malformed("BSSID hex"))?;
        }
        Ok(Self(result))
    }
}
impl fmt::Debug for Bssid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Bssid { <redacted> }")
    }
}
/// No power on/off interpretation is inferred from these bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct RawPowerState(Vec<u8>);
impl RawPowerState {
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}
impl fmt::Debug for RawPowerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RawPowerState { <redacted> }")
    }
}
/// A prompt from an XApp-profile camera for a fresh value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncRequest {
    Clock,
    Location,
}

pub(crate) fn xapp_location(fix: LocationFix, speed_cm_per_sec: u32) -> Result<[u8; 23], Error> {
    let speed = i32::try_from(speed_cm_per_sec).map_err(|_| Error::Invalid("location speed"))?;
    let mut bytes = fix.encode()?;
    bytes[12..16].copy_from_slice(&speed.to_le_bytes());
    Ok(bytes)
}

impl<G: GattClient> Camera<G> {
    /// Opt in to camera prompts without sending time/location values. Both
    /// characteristics use notifications (CCCD 01 00), not indications.
    pub async fn subscribe_sync_request(&self, request: SyncRequest) -> Result<(), Error> {
        let id = match request {
            SyncRequest::Clock => FujiBle::DATE_SYNC_STATE,
            SyncRequest::Location => FujiBle::GEOTAG_UPDATE,
        };
        self.require(&[id]).await?;
        self.gatt.subscribe(id, false).await
    }

    /// Consume one prompt after subscription. A zero timeout polls the queue.
    /// Leaves the other queue intact and never sends a clock or location update.
    pub async fn next_sync_request(
        &self,
        request: SyncRequest,
        timeout: Duration,
    ) -> Result<bool, Error> {
        let id = match request {
            SyncRequest::Clock => FujiBle::DATE_SYNC_STATE,
            SyncRequest::Location => FujiBle::GEOTAG_UPDATE,
        };
        self.require(&[id]).await?;
        Ok(self.gatt.next_value(id, timeout).await?.is_some())
    }

    /// Explicit XApp-profile 12-byte UTC/time-zone format, not legacy local time.
    pub async fn sync_xapp_time(&mut self, time: XAppTime) -> Result<(), Error> {
        let bytes = time.encode()?;
        self.require(&[UTC_TIMEZONE]).await?;
        self.gatt.write(UTC_TIMEZONE, &bytes).await
    }
    /// Send a fresh UTC fix with measured ground speed in centimeters per second.
    /// Select this only for the XApp profile with the FFSync speed layout.
    /// Use `sync_location` to keep bytes 12..16 zero on other profiles.
    pub async fn sync_xapp_location(
        &mut self,
        fix: LocationFix,
        speed_cm_per_sec: u32,
    ) -> Result<(), Error> {
        let bytes = xapp_location(fix, speed_cm_per_sec)?;
        self.require(&[LOCATION]).await?;
        self.gatt.write(LOCATION, &bytes).await
    }

    /// Explicitly enable camera location synchronization: read first, write
    /// 01 00 only when byte zero is zero, matching FFSync. No disable encoding
    /// or meaning for other flag bytes is inferred. Returns whether it wrote.
    pub async fn enable_xapp_location_sync(&mut self) -> Result<bool, Error> {
        let value = self
            .read_device_value(FujiBle::LOCATION_SYNC_ENABLED, 64)
            .await?;
        let first = value
            .first()
            .ok_or(Error::Malformed("empty location synchronization state"))?;
        if *first != 0 {
            return Ok(false);
        }
        self.gatt
            .write(FujiBle::LOCATION_SYNC_ENABLED, &[1, 0])
            .await?;
        Ok(true)
    }
    pub async fn read_wifi_bssid(&mut self) -> Result<Bssid, Error> {
        let value = self.read_device_value(WIFI_MAC, 64).await?;
        Bssid::parse(&value)
    }
    pub async fn read_lens_name(&mut self, max_bytes: usize) -> Result<String, Error> {
        let value = self.read_device_value(LENS_NAME, max_bytes).await?;
        crate::text(&value)
    }
    pub async fn read_lens_firmware(&mut self, max_bytes: usize) -> Result<String, Error> {
        let value = self.read_device_value(LENS_FIRMWARE, max_bytes).await?;
        crate::text(&value)
    }
    pub async fn read_power_key_state(&mut self, max_bytes: usize) -> Result<RawPowerState, Error> {
        Ok(RawPowerState(
            self.read_device_value(POWER_KEY_STATE, max_bytes).await?,
        ))
    }
    async fn read_device_value(&self, id: Uuid, max_bytes: usize) -> Result<Vec<u8>, Error> {
        if max_bytes == 0 {
            return Err(Error::Invalid("device read limit must be nonzero"));
        }
        self.require(&[id]).await?;
        let value = self.gatt.read(id).await?;
        if value.len() > max_bytes {
            return Err(Error::Limit);
        }
        Ok(value)
    }
}
