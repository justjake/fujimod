//! Transport-independent Fujifilm BLE protocol. See the crate README for qualification.
pub mod att;
mod uuids;
use async_trait::async_trait;
use std::time::Duration;
pub use uuid::Uuid;
pub use uuids::FujiBle;

pub const SHUTTER: Uuid = Uuid::from_u128(0x7fcf49c6_4ff0_4777_a03d_1a79166af7a8);
pub const TIME: Uuid = Uuid::from_u128(0xb9bfd37f_ccad_4d36_a1ee_018e792b3edf);
pub const LOCATION: Uuid = Uuid::from_u128(0x0f36ec14_29e5_411a_a1b6_64ee8383f090);
pub const RESTORE_REQUEST: Uuid = Uuid::from_u128(0xf1897eb9_a9aa_40f0_8ce6_2fa7915bc459);
pub const RESTORE_STATE: Uuid = Uuid::from_u128(0x4b3a413c_230f_42bc_b3ed_b1db2eadee82);
pub const STANDBY_ADVERT: Uuid = Uuid::from_u128(0x731893f9_744e_4899_b7e3_174106ff2b82);

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("operation canceled")]
    Canceled,
    #[error("Bluetooth permission denied")]
    PermissionDenied,
    #[error("Bluetooth powered off")]
    PoweredOff,
    #[error("Bluetooth disconnected")]
    Disconnected,
    #[error("Bluetooth adapter retired after incomplete cleanup")]
    AdapterRetired,
    /// A failed scan or connection can also fail to release the adapter.
    /// Keep both causes available without printing their transport messages.
    #[error("Bluetooth operation and cleanup both failed")]
    OperationAndCleanup {
        operation: Box<Error>,
        cleanup: Box<Error>,
    },
    #[error("GATT transport: {0}")]
    Transport(String),
    #[error("pairing confirmation pending")]
    PairingPending,
    #[error("missing characteristic {0}")]
    Missing(Uuid),
    #[error("timed out waiting for {0}")]
    Timeout(Uuid),
    #[error("malformed protocol value: {0}")]
    Malformed(&'static str),
    #[error("invalid argument: {0}")]
    Invalid(&'static str),
    #[error("camera is busy")]
    Busy,
    #[error("unexpected transfer state {0}")]
    State(u16),
    #[error("transfer exceeds configured limit")]
    Limit,
    #[error("checksum mismatch")]
    Checksum,
    #[error("operation requires a qualified protocol profile")]
    Unsupported,
}

/// The caller owns connection, bonding, notification queues and timeout enforcement.
/// Writes are acknowledged ATT writes. `next_value` consumes only this UUID's queue;
/// zero timeout is a nonblocking drain. All I/O must have caller-enforced deadlines.
#[async_trait]
pub trait GattClient: Send + Sync {
    /// Return false only after successful service discovery establishes absence.
    /// Incomplete/failed discovery must return an error, never false.
    async fn has(&self, characteristic: Uuid) -> Result<bool, Error>;
    async fn secure(&self) -> Result<(), Error>;
    async fn read(&self, characteristic: Uuid) -> Result<Vec<u8>, Error>;
    async fn write(&self, characteristic: Uuid, value: &[u8]) -> Result<(), Error>;
    async fn subscribe(&self, characteristic: Uuid, indication: bool) -> Result<(), Error>;
    async fn next_value(
        &self,
        characteristic: Uuid,
        timeout: Duration,
    ) -> Result<Option<Vec<u8>>, Error>;
    async fn delay(&self, duration: Duration) -> Result<(), Error>;
    /// Maximum complete characteristic value writable, including adapter long-write support.
    fn maximum_write_len(&self) -> usize;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdvertKind {
    BasicPairing,
    Basic,
    BasicStandby,
    SecurePairing,
    Reconnect,
    Other,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Advertisement {
    pub kind: AdvertKind,
    pub tag: Vec<u8>,
    pub token: Option<[u8; 4]>,
}
impl Advertisement {
    /// Parse the two raw legacy LE advertising fields supplied by a controller.
    /// Only Fujifilm manufacturer data and advertised 128-bit service UUIDs
    /// participate in camera identification.
    pub fn parse_legacy(data: &[u8], scan_response: &[u8]) -> Result<Option<Self>, Error> {
        let mut services = Vec::new();
        let mut manufacturer = None;
        for mut bytes in [data, scan_response] {
            if bytes.len() > 31 {
                return Err(Error::Malformed("legacy advertising length"));
            }
            while let Some((&length, rest)) = bytes.split_first() {
                if length == 0 {
                    if rest.iter().any(|&b| b != 0) {
                        return Err(Error::Malformed("advertising padding"));
                    }
                    break;
                }
                let (field, remaining) = rest
                    .split_at_checked(usize::from(length))
                    .ok_or(Error::Malformed("truncated advertising field"))?;
                bytes = remaining;
                let value = &field[1..];
                match field[0] {
                    0x06 | 0x07 => {
                        let (ids, remainder) = value.as_chunks::<16>();
                        if !remainder.is_empty() {
                            return Err(Error::Malformed("advertised service UUIDs"));
                        }
                        for id in ids {
                            services.push(Uuid::from_u128(u128::from_le_bytes(*id)));
                        }
                    }
                    0xff if value.starts_with(&FujiBle::COMPANY_ID.to_le_bytes()) => {
                        if value.len() < 3 || manufacturer.replace(value).is_some() {
                            return Err(Error::Malformed("camera manufacturer data"));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(Self::parse(manufacturer.unwrap_or_default(), &services))
    }

    /// Manufacturer bytes include the little-endian company identifier.
    pub fn parse(manufacturer: &[u8], services: &[Uuid]) -> Option<Self> {
        if manufacturer.len() < 3 || manufacturer[..2] != FujiBle::COMPANY_ID.to_le_bytes() {
            return services.contains(&FujiBle::FILE_SERVICE).then_some(Self {
                kind: AdvertKind::Basic,
                tag: vec![],
                token: None,
            });
        }
        Self::parse_payload(&manufacturer[2..], services)
    }
    pub fn parse_payload(payload: &[u8], services: &[Uuid]) -> Option<Self> {
        let (&kind, rest) = payload.split_first()?;
        if kind == 2 {
            let token: [u8; 4] = rest.get(..4)?.try_into().ok()?;
            return Some(Self {
                kind: if services.contains(&STANDBY_ADVERT) {
                    AdvertKind::BasicStandby
                } else {
                    AdvertKind::BasicPairing
                },
                tag: vec![],
                token: Some(token),
            });
        }
        let kind = if services.contains(&FujiBle::SECURE_PAIRING_ADVERT) {
            AdvertKind::SecurePairing
        } else if kind == 1
            || services.contains(&FujiBle::RECONNECT_ADVERT)
            || services.contains(&FujiBle::SECURE_PAIR_SERVICE)
        {
            AdvertKind::Reconnect
        } else {
            AdvertKind::Other
        };
        Some(Self {
            kind,
            tag: rest.to_vec(),
            token: None,
        })
    }
    /// Match the complete advertised secure identity, including nonprintable bytes.
    pub fn matches_saved_identity(&self, saved: &[u8]) -> bool {
        !saved.is_empty() && self.tag == saved
    }
}

#[derive(Clone, Copy)]
pub enum Registration {
    Secure,
    Basic([u8; 4]),
}
#[derive(Debug, Clone)]
pub struct Options {
    pub timeout: Duration,
    pub pairing_retries: usize,
    pub retry_delay: Duration,
    /// Maximum bytes transferred on the BLE wire (excluding framing).
    pub max_file_size: usize,
    /// Independent bound on a decompressed settings file.
    pub max_expanded_size: usize,
    pub max_events: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            pairing_retries: 30,
            retry_delay: Duration::from_secs(2),
            max_file_size: 8 * 1024 * 1024,
            max_expanded_size: 8 * 1024 * 1024,
            max_events: 100_000,
        }
    }
}
/// Serialize operations through `&mut self`; do not share a link with another protocol session.
pub struct Camera<G> {
    gatt: G,
    options: Options,
}
impl<G: GattClient> Camera<G> {
    pub fn new(gatt: G, options: Options) -> Self {
        Self { gatt, options }
    }
    pub fn into_transport(self) -> G {
        self.gatt
    }
    /// Subscribe to the paired date-sync and geotag prompts as notifications.
    /// Returns false without subscribing when either characteristic is absent.
    /// Sends no clock, location, or camera setting values. If subscription fails
    /// after the first succeeds, reconnect before retrying to clear partial state.
    pub async fn subscribe_pairing_prompts(&self) -> Result<bool, Error> {
        let date = self.gatt.has(FujiBle::DATE_SYNC_STATE).await?;
        let geotag = self.gatt.has(FujiBle::GEOTAG_UPDATE).await?;
        if !date || !geotag {
            return Ok(false);
        }
        self.gatt.subscribe(FujiBle::DATE_SYNC_STATE, false).await?;
        self.gatt.subscribe(FujiBle::GEOTAG_UPDATE, false).await?;
        Ok(true)
    }
    async fn require(&self, ids: &[Uuid]) -> Result<(), Error> {
        for &id in ids {
            if !self.gatt.has(id).await? {
                return Err(Error::Missing(id));
            }
        }
        Ok(())
    }
    async fn value(&self, id: Uuid) -> Result<Vec<u8>, Error> {
        self.gatt
            .next_value(id, self.options.timeout)
            .await?
            .ok_or(Error::Timeout(id))
    }
    async fn drain(&self, id: Uuid) -> Result<(), Error> {
        for _ in 0..self.options.max_events {
            if self.gatt.next_value(id, Duration::ZERO).await?.is_none() {
                return Ok(());
            }
        }
        Err(Error::Limit)
    }
    /// Use for initial registration AND every reconnect. Secure bonding belongs to the adapter.
    pub async fn register(&mut self, registration: Registration, name: &str) -> Result<(), Error> {
        if name.is_empty() || name.len() > 29 || name.contains('\0') {
            return Err(Error::Invalid(
                "client name must be 1..29 UTF-8 bytes without NUL",
            ));
        }
        if matches!(registration, Registration::Secure) {
            self.gatt.secure().await?;
        }
        self.register_after_security(registration, name).await
    }
    async fn register_after_security(
        &mut self,
        registration: Registration,
        name: &str,
    ) -> Result<(), Error> {
        // The client name follows the token or secure status acknowledgment.
        // Check both writes before sending either on short-MTU connections.
        if self.gatt.maximum_write_len() < (name.len() + 1).max(4) {
            return Err(Error::Limit);
        }
        let first = match registration {
            Registration::Basic(_) => FujiBle::BASIC_TOKEN,
            Registration::Secure => FujiBle::SECURE_STATUS,
        };
        self.require(&[first, FujiBle::IDENTITY]).await?;
        match registration {
            Registration::Basic(token) => self.gatt.write(FujiBle::BASIC_TOKEN, &token).await?,
            Registration::Secure => {
                let mut attempt = 0;
                let status = loop {
                    match self.gatt.read(FujiBle::SECURE_STATUS).await {
                        Err(Error::PairingPending) if attempt < self.options.pairing_retries => {
                            attempt += 1;
                            self.gatt.delay(self.options.retry_delay).await?;
                        }
                        result => break result?,
                    }
                };
                let mut ack: [u8; 4] = status
                    .try_into()
                    .map_err(|_| Error::Malformed("secure status length"))?;
                ack[3] = 0x20;
                self.gatt.write(FujiBle::SECURE_STATUS, &ack).await?;
            }
        }
        let mut name = name.as_bytes().to_vec();
        name.push(0);
        self.gatt.write(FujiBle::IDENTITY, &name).await?;
        for (id, indication) in FujiBle::SUBSCRIPTIONS {
            if self.gatt.has(id).await? {
                self.gatt.subscribe(id, indication).await?;
            }
        }
        Ok(())
    }
    /// Wait for positive AP readiness, then read fresh credentials (secure bodies rotate them).
    pub async fn wake_wifi(&mut self, request: WifiRequest) -> Result<WifiCredentials, Error> {
        self.require(&[FujiBle::INDICATION_1, FujiBle::WIFI_WAKE, FujiBle::SSID])
            .await?;
        let password_present = self.gatt.has(FujiBle::PASSWORD).await?;
        if !password_present && request.open_network == OpenNetworkPolicy::Reject {
            return Err(Error::Invalid(
                "open camera network requires explicit opt-in",
            ));
        }
        self.gatt.subscribe(FujiBle::INDICATION_1, true).await?;
        self.drain(FujiBle::INDICATION_1).await?;
        self.gatt
            .write(FujiBle::WIFI_WAKE, &(request.function as u16).to_le_bytes())
            .await?;
        for _ in 0..self.options.max_events {
            let state = self.value(FujiBle::INDICATION_1).await?;
            match word(&state)? {
                1 | 0x8001 | 0x8003 => {
                    let ssid = text(&self.gatt.read(FujiBle::SSID).await?)?;
                    let authentication = if password_present {
                        let password = text(&self.gatt.read(FujiBle::PASSWORD).await?)?;
                        if password.is_empty() {
                            return Err(Error::Malformed("empty camera Wi-Fi passphrase"));
                        }
                        WifiAuthentication::Passphrase(password)
                    } else {
                        WifiAuthentication::Open
                    };
                    if ssid.is_empty() {
                        return Err(Error::Malformed("empty SSID"));
                    }
                    return Ok(WifiCredentials {
                        ssid,
                        authentication,
                    });
                }
                0 | 0x8000 => return Err(Error::Busy),
                0x8002 => {}
                other => return Err(Error::State(other)),
            }
        }
        Err(Error::Limit)
    }
    pub async fn shutter(&mut self, action: ShutterAction) -> Result<(), Error> {
        self.require(&[SHUTTER]).await?;
        self.gatt.write(SHUTTER, &[1, 0]).await?;
        self.gatt
            .write(SHUTTER, &(action as u16).to_le_bytes())
            .await
    }
    pub async fn sync_time(&mut self, time: CameraTime) -> Result<(), Error> {
        self.gatt.write(TIME, &time.encode()?).await
    }
    /// Coordinates use degrees × 10^7; altitude is meters. Reserved bytes remain zero.
    pub async fn sync_location(&mut self, fix: LocationFix) -> Result<(), Error> {
        self.gatt.write(LOCATION, &fix.encode()?).await
    }
    pub async fn set_location_interval(&mut self, seconds: u16) -> Result<(), Error> {
        self.gatt
            .write(FujiBle::GEOTAG_INTERVAL, &seconds.to_le_bytes())
            .await
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum WifiFunction {
    ImportImage = 1,
    InCameraViewing = 3,
    RemoteShooting = 4,
}
/// Open networks require a deliberate choice by the calling application.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum OpenNetworkPolicy {
    #[default]
    Reject,
    Allow,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WifiRequest {
    pub function: WifiFunction,
    pub open_network: OpenNetworkPolicy,
}
/// Authentication inferred only from successfully discovered GATT capabilities.
#[derive(Clone, PartialEq, Eq)]
pub enum WifiAuthentication {
    Open,
    Passphrase(String),
}
impl std::fmt::Debug for WifiAuthentication {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open => f.write_str("Open"),
            Self::Passphrase(_) => f.write_str("Passphrase(<redacted>)"),
        }
    }
}
pub struct WifiCredentials {
    pub ssid: String,
    pub authentication: WifiAuthentication,
}
impl std::fmt::Debug for WifiCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WifiCredentials { <redacted> }")
    }
}
#[derive(Debug, Clone, Copy)]
#[repr(u16)]
pub enum ShutterAction {
    Release = 0,
    Press = 2,
    Focus = 3,
}
#[derive(Debug, Clone, Copy)]
pub struct CameraTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}
impl CameraTime {
    pub fn encode(self) -> Result<[u8; 7], Error> {
        let leap = self.year.is_multiple_of(4)
            && (!self.year.is_multiple_of(100) || self.year.is_multiple_of(400));
        let days = match self.month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => {
                if leap {
                    29
                } else {
                    28
                }
            }
            _ => 0,
        };
        if self.year == 0
            || self.day == 0
            || self.day > days
            || self.hour > 23
            || self.minute > 59
            || self.second > 59
        {
            return Err(Error::Invalid("date/time"));
        }
        let y = self.year.to_le_bytes();
        Ok([
            y[0],
            y[1],
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
        ])
    }
}
#[derive(Debug, Clone, Copy)]
pub struct LocationFix {
    pub latitude_e7: i32,
    pub longitude_e7: i32,
    pub altitude_m: i32,
    pub utc: CameraTime,
}
impl LocationFix {
    pub fn encode(self) -> Result<[u8; 23], Error> {
        if !(-900_000_000..=900_000_000).contains(&self.latitude_e7)
            || !(-1_800_000_000..=1_800_000_000).contains(&self.longitude_e7)
        {
            return Err(Error::Invalid("coordinates"));
        }
        let mut b = [0; 23];
        b[..4].copy_from_slice(&self.latitude_e7.to_le_bytes());
        b[4..8].copy_from_slice(&self.longitude_e7.to_le_bytes());
        b[8..12].copy_from_slice(&self.altitude_m.to_le_bytes());
        b[16..].copy_from_slice(&self.utc.encode()?);
        Ok(b)
    }
}
fn word(b: &[u8]) -> Result<u16, Error> {
    Ok(u16::from_le_bytes(
        b.get(..2)
            .ok_or(Error::Malformed("u16"))?
            .try_into()
            .unwrap(),
    ))
}
fn text(b: &[u8]) -> Result<String, Error> {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8(b[..end].to_vec()).map_err(|_| Error::Malformed("UTF-8"))
}
mod transfer;
pub use transfer::*;
mod extensions;
pub use extensions::*;

mod payload;
pub use payload::*;

mod telemetry;
pub use telemetry::*;

pub mod workflow;

pub mod bound_backup;

pub mod device;

pub mod remote;

pub mod grip;

pub mod background_sync;
