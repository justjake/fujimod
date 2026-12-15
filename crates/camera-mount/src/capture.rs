//! No SD card work while stock captures or saves a photo. A body's card
//! record lists stock RAM that reads nonzero from the shutter press until the
//! photo files are written; every operation waits for it to clear.
use fujimod_catalog_card::BusyRange;
use fujimod_usb::{
    Error, Result,
    ff80::{
        Session,
        commands::memory::{Address, DebugMemoryLimits, MemoryRange},
    },
    operations::memory,
};
use std::{
    num::NonZeroU32,
    time::{Duration, Instant},
};

/// How long to wait for a capture to finish, and how often to look.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wait {
    pub limit: Duration,
    pub interval: Duration,
}
impl Wait {
    pub const CAPTURE: Self = Self {
        limit: Duration::from_secs(30),
        interval: Duration::from_millis(250),
    };
}

/// Return once every busy range reads zero. A range that cannot be read
/// refuses at once; one that stays busy past the wait limit refuses then.
pub(crate) async fn wait_for_idle(
    session: &mut Session,
    limits: DebugMemoryLimits,
    ranges: &[BusyRange],
    wait: Wait,
) -> Result<()> {
    if ranges.is_empty() {
        return Ok(());
    }
    let started = Instant::now();
    loop {
        let mut busy = None;
        for range in ranges {
            let raw = NonZeroU32::new(range.size)
                .ok_or(Error::InvalidLength)
                .and_then(|size| MemoryRange::new(Address(range.address), size));
            let bytes = match raw {
                Ok(raw) => memory::read_range(session, raw, limits).await,
                Err(error) => Err(error),
            }
            .map_err(|error| {
                Error::Card(format!(
                    "Cannot read the camera's capture state ({}): {error}",
                    range.name
                ))
            })?;
            if bytes.iter().any(|b| *b != 0) {
                busy = Some(&range.name);
                break;
            }
        }
        let Some(name) = busy else {
            return Ok(());
        };
        if started.elapsed() + wait.interval > wait.limit {
            return Err(Error::Card(format!(
                "The camera is still capturing, saving or changing mode ({name}) after {} s; \
                 try again once it has finished",
                wait.limit.as_secs()
            )));
        }
        std::thread::sleep(wait.interval);
    }
}

#[cfg(test)]
mod tests;
