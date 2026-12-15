//! Profile-driven operations whose public references do not specify universal wire encodings.
use super::*;

/// A body/firmware-qualified acknowledged GATT write. Supply bytes from a public
/// protocol reference or trace, never infer them from an operation's enum value.
#[derive(Debug, Clone)]
pub struct Command {
    pub characteristic: Uuid,
    pub value: Vec<u8>,
}
#[derive(Debug, Clone, Default)]
pub struct RemoteProfile {
    pub movie_start: Option<Command>,
    pub movie_stop: Option<Command>,
    pub zoom_wide: Option<Command>,
    pub zoom_tele: Option<Command>,
    pub zoom_stop: Option<Command>,
    pub standby: Option<Command>,
    pub wake: Option<Command>,
}
#[derive(Debug, Clone, Copy)]
pub enum RemoteAction {
    MovieStart,
    MovieStop,
    ZoomWide,
    ZoomTele,
    ZoomStop,
    Standby,
    Wake,
}
/// Opaque read characteristic for camera vitals. The caller defines its schema.
#[derive(Debug, Clone)]
pub struct VitalsProfile {
    pub characteristic: Uuid,
    pub maximum_bytes: usize,
}
/// A notification stream profile for activity log records; no guessed record schema.
#[derive(Debug, Clone)]
pub struct ActivityProfile {
    pub characteristic: Uuid,
    pub indication: bool,
    pub start: Command,
    pub stop: Command,
    pub maximum_record_bytes: usize,
}
impl<G: GattClient> Camera<G> {
    async fn command(&self, command: &Command) -> Result<(), Error> {
        if command.value.is_empty() || command.value.len() > self.gatt.maximum_write_len() {
            return Err(Error::Invalid("command length"));
        }
        self.require(&[command.characteristic]).await?;
        self.gatt
            .write(command.characteristic, &command.value)
            .await
    }
    pub async fn remote(
        &mut self,
        profile: &RemoteProfile,
        action: RemoteAction,
    ) -> Result<(), Error> {
        let command = match action {
            RemoteAction::MovieStart => &profile.movie_start,
            RemoteAction::MovieStop => &profile.movie_stop,
            RemoteAction::ZoomWide => &profile.zoom_wide,
            RemoteAction::ZoomTele => &profile.zoom_tele,
            RemoteAction::ZoomStop => &profile.zoom_stop,
            RemoteAction::Standby => &profile.standby,
            RemoteAction::Wake => &profile.wake,
        };
        self.command(command.as_ref().ok_or(Error::Unsupported)?)
            .await
    }
    pub async fn read_vitals(&mut self, profile: &VitalsProfile) -> Result<Vec<u8>, Error> {
        self.require(&[profile.characteristic]).await?;
        let data = self.gatt.read(profile.characteristic).await?;
        if data.len() > profile.maximum_bytes {
            return Err(Error::Limit);
        }
        Ok(data)
    }
    pub async fn start_activity_log(&mut self, profile: &ActivityProfile) -> Result<(), Error> {
        self.require(&[profile.characteristic]).await?;
        self.gatt
            .subscribe(profile.characteristic, profile.indication)
            .await?;
        self.drain(profile.characteristic).await?;
        self.command(&profile.start).await
    }
    pub async fn next_activity_record(
        &mut self,
        profile: &ActivityProfile,
    ) -> Result<Vec<u8>, Error> {
        let data = self.value(profile.characteristic).await?;
        if data.len() > profile.maximum_record_bytes {
            return Err(Error::Limit);
        }
        Ok(data)
    }
    pub async fn stop_activity_log(&mut self, profile: &ActivityProfile) -> Result<(), Error> {
        self.command(&profile.stop).await
    }
}
