//! Signed D171 as used by [libgphoto2](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/config.c#L12791).
//! [GFX100RF observations](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md#6-exposure-focus-and-the-af-grid)
//! include lens-side clamping and travel beyond the reported range.
use super::{Control, DataType, Delay, Error, Held, Result, Tether, Transport, Value, busy};

/// Raw lens units. A match indicates a reported position, not optical focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "check whether the lens reported the requested position"]
pub struct FocusPosition {
    pub requested: i16,
    pub observed: i16,
    /// Read attempts after the write. Zero if already at the target.
    pub attempts: u16,
}

impl FocusPosition {
    pub fn reached(self) -> bool {
        self.requested == self.observed
    }
}

const POSITION: u16 = Control::FocusPosition as u16;

fn position(value: &Value) -> Result<i16> {
    match value {
        Value::I16(v) => Ok(*v),
        _ => Err(Error::Protocol(
            "expected signed D171 focus position".into(),
        )),
    }
}

impl<T: Transport> Tether<'_, T> {
    /// Read the current position in native lens units.
    pub async fn focus_position(&mut self) -> Result<i16> {
        self.active()?;
        position(&self.session.property(POSITION).await?.current)
    }

    /// Request one descriptor-checked move in the current focus mode.
    /// Select manual focus separately if the camera requires it.
    ///
    /// After the settling delay, sample at most `Timing::attempts` times.
    /// A different last position may reflect clamping or ongoing motion.
    /// Busy reads count toward the limit. A final busy response is an error.
    pub async fn set_focus_position(&mut self, requested: i16) -> Result<FocusPosition> {
        self.active()?;
        if self.held != Held::None {
            return Err(Error::Protocol(
                "release the held button before focusing".into(),
            ));
        }
        let descriptor = self.session.property(POSITION).await?;
        let current = position(&descriptor.current)?;
        if current == requested {
            return Ok(FocusPosition {
                requested,
                observed: current,
                attempts: 0,
            });
        }
        self.session
            .set_property(&descriptor, &Value::I16(requested))
            .await?;
        Delay::new(self.timing.settle).await;
        for attempts in 1..=self.timing.attempts {
            if attempts > 1 {
                Delay::new(self.timing.poll).await;
            }
            match self.session.value(POSITION, DataType::I16).await {
                Err(e) if busy(&e) && attempts < self.timing.attempts => continue,
                result => {
                    let observed = position(&result?)?;
                    if observed == requested || attempts == self.timing.attempts {
                        return Ok(FocusPosition {
                            requested,
                            observed,
                            attempts,
                        });
                    }
                }
            }
        }
        unreachable!("tether acquisition rejects zero attempts")
    }
}
