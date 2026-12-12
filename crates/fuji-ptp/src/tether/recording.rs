//! Descriptor-qualified recording gestures; public provenance in TETHER.md.
use super::*;
use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};

/// Host command outcome, not confirmation of an exposure file or its duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExposureOutcome {
    Released,
    CanceledBeforeStart,
    CanceledAndReleased,
}

impl<T: Transport> Tether<'_, T> {
    async fn require_gestures(&mut self, gestures: &[u16]) -> Result<ptp::Property> {
        self.active()?;
        if self.held != Held::None {
            return Err(Error::Protocol(
                "release held buttons before recording".into(),
            ));
        }
        let descriptor = self.session.property(ACTION as u16).await?;
        if descriptor.data_type != DataType::U16
            || !descriptor.writable
            || !matches!(descriptor.form, ptp::PropertyForm::Enumeration(_))
            || !gestures
                .iter()
                .all(|value| descriptor.accepts(&Value::U16(*value)))
        {
            return Err(Error::Protocol("recording gesture pair unavailable".into()));
        }
        Ok(descriptor)
    }

    /// Begin only when the camera advertises both the existing movie gesture
    /// and its stop. Does not change drive mode or infer recording status.
    pub async fn start_movie(&mut self) -> Result<()> {
        self.require_gestures(&[0x0800, 0x0080]).await?;
        self.start(Held::Movie, 0x0800).await
    }

    /// Descriptor-qualified libgphoto2 bulb sequence. The caller must select
    /// bulb exposure on a qualified body first; no exposure mode is changed.
    /// AF modes require confirmed focus before opening. MF skips autofocus.
    pub async fn start_bulb(&mut self) -> Result<()> {
        let gestures = self.require_gestures(&[0x0500, 0x000c]).await?;
        match read16(self.session, Control::FocusMode).await? {
            1 => {}
            0x8001 | 0x8002 => {
                if !gestures.accepts(&Value::U16(0x0200)) || !gestures.accepts(&Value::U16(0x0004))
                {
                    return Err(Error::Protocol(
                        "bulb autofocus gestures unavailable".into(),
                    ));
                }
                self.start(Held::Half, 0x0200).await?;
                Delay::new(self.timing.settle).await;
                match self.wait_focus().await {
                    Ok(FocusResult::Locked) => {}
                    Ok(FocusResult::Unconfirmed) => {
                        return self
                            .recover(Error::Protocol("bulb autofocus was not confirmed".into()))
                            .await;
                    }
                    Err(error) => return self.recover(error).await,
                }
            }
            _ => return Err(Error::Protocol("unknown focus mode for bulb".into())),
        }
        // Record the closing obligation before either opening transaction.
        self.held = Held::Bulb;
        if let Err(error) = self.gesture(0x0500).await {
            return self.recover(error).await;
        }
        Ok(())
    }

    /// Hold after the opening command completes, then release. `maximum_hold`
    /// is an explicit application limit, not a camera limit or precise exposure
    /// guarantee. Cancellation never drops a PTP transaction: it is checked
    /// before starting and during the hold; cancellation during opening waits
    /// for that bounded transaction/AF sequence, then closes immediately.
    /// Dropping this future requires `let_go`/`release` on a usable session.
    pub async fn bulb_for(
        &mut self,
        hold: Duration,
        maximum_hold: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<ExposureOutcome> {
        self.active()?;
        if self.held != Held::None
            || hold.is_zero()
            || hold > maximum_hold
            || std::time::Instant::now().checked_add(hold).is_none()
        {
            return Err(Error::Protocol("invalid bulb hold or held button".into()));
        }
        let mut canceled = pin!(canceled);
        if poll_fn(|cx| Poll::Ready(canceled.as_mut().poll(cx).is_ready())).await {
            return Ok(ExposureOutcome::CanceledBeforeStart);
        }
        self.start_bulb().await?;
        let mut delay = pin!(Delay::new(hold));
        let was_canceled = poll_fn(|cx| {
            if canceled.as_mut().poll(cx).is_ready() {
                return Poll::Ready(true);
            }
            delay.as_mut().poll(cx).map(|()| false)
        })
        .await;
        self.let_go().await?;
        Ok(if was_canceled {
            ExposureOutcome::CanceledAndReleased
        } else {
            ExposureOutcome::Released
        })
    }
}
