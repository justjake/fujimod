//! Bounded remote shooting lifecycle. See `REMOTE.md` for socket ownership.
use crate::{Error, Result, gallery::Profile, remote};
use fujimod_ptp::{Event, EventSource, Property, Session, Transport, Value};
use futures_lite::{future, io::AsyncRead};
use std::{future::Future, time::Duration};

/// Select the entry sequence explicitly; these are not interchangeable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    LegacyDirect,
    LegacyGallery,
    XApp,
}

/// Connect to the same camera as the command session. Implementations own all
/// address selection and socket options. Event is connected before video.
#[allow(async_fn_in_trait)]
pub trait Connector {
    type Stream: AsyncRead + Unpin;
    async fn connect(&mut self, port: u16) -> Result<Self::Stream>;
}

/// Apply a deadline and caller cancellation to one operation. Canceling an
/// in-flight command/read leaves its underlying session/reader poisoned.
pub async fn bounded<T>(
    timeout: Duration,
    canceled: impl Future<Output = ()>,
    operation: impl Future<Output = Result<T>>,
) -> Result<T> {
    future::or(
        async {
            future::or(
                async {
                    canceled.await;
                    Err(Error::Canceled)
                },
                async {
                    if !timeout.is_zero() {
                        futures_timer::Delay::new(timeout).await;
                    }
                    Err(Error::Timeout("remote operation".into()))
                },
            )
            .await
        },
        operation,
    )
    .await
}

/// Dedicated readers may be scheduled independently of command operations.
/// Dropping these closes sockets when the caller's stream owns its socket.
pub struct Streams<S> {
    /// D212 changes reported just after open capture, in camera order.
    pub initial_changes: Vec<(u16, u32)>,
    pub events: remote::EventStream<S>,
    pub video: remote::VideoStream<S>,
}
impl<S: AsyncRead + Unpin> Streams<S> {
    pub async fn frame(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<remote::VideoFrame> {
        bounded(timeout, canceled, self.video.next_frame()).await
    }
    pub async fn event(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<Event> {
        bounded(timeout, canceled, async {
            Ok(self.events.next_event().await?)
        })
        .await
    }
}

/// Owns the command session and termination token, including failed setup.
/// Call `stop` even after a stream failure, then drop the independent Streams.
/// Dropping this owner does not perform asynchronous camera I/O.
pub struct Shooting<T> {
    session: Session<T>,
    entry: Entry,
    capture: Option<remote::LiveView>,
    recording: Option<remote::Recording>,
    attempted: bool,
    ready: bool,
}
impl<T: Transport> Shooting<T> {
    pub fn new(session: Session<T>, entry: Entry) -> Self {
        Self {
            session,
            entry,
            capture: None,
            recording: None,
            attempted: false,
            ready: false,
        }
    }
    pub fn capture(&self) -> Option<&remote::LiveView> {
        self.capture.as_ref()
    }
    /// Recover ownership, including a possibly poisoned command transport.
    /// This does not terminate capture: call stop first.
    pub fn into_session(self) -> Session<T> {
        self.session
    }
    pub async fn start<C: Connector>(
        &mut self,
        connector: &mut C,
        max_frame: usize,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<Streams<C::Stream>> {
        if self.attempted || max_frame == 0 {
            return Err(Error::Protocol(
                "remote start requires a fresh owner and a nonzero frame limit".into(),
            ));
        }
        self.attempted = true;
        bounded(timeout, canceled, async {
            self.capture = Some(match self.entry {
                Entry::LegacyDirect => remote::start_legacy(&mut self.session).await?,
                Entry::LegacyGallery => {
                    remote::start(&mut self.session, Profile::LegacyRemote).await?
                }
                Entry::XApp => remote::start(&mut self.session, Profile::XApp).await?,
            });
            let initial_changes = crate::events(&mut self.session).await?;
            futures_timer::Delay::new(Duration::from_millis(50)).await;
            let events = connector.connect(remote::EVENT_PORT).await?;
            let video = connector.connect(remote::VIDEO_PORT).await?;
            self.ready = true;
            Ok(Streams {
                initial_changes,
                events: remote::EventStream::new(events),
                video: remote::VideoStream::new(video, max_frame),
            })
        })
        .await
    }
    fn require_ready(&self) -> Result<()> {
        if self.ready {
            Ok(())
        } else {
            Err(Error::Protocol("remote session is not ready".into()))
        }
    }
    /// Fetch the current descriptor; this also works when the bulk remote
    /// descriptor layout is unknown. No property code translations are guessed.
    pub async fn property(
        &mut self,
        code: u16,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<Property> {
        self.require_ready()?;
        bounded(timeout, canceled, async {
            Ok(self.session.property(code).await?)
        })
        .await
    }
    /// Validate against a freshly fetched descriptor, write, then read back the
    /// camera's accepted value (which may differ from the requested value).
    pub async fn set(
        &mut self,
        code: u16,
        value: &Value,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<Value> {
        self.require_ready()?;
        bounded(timeout, canceled, async {
            let property = self.session.property(code).await?;
            self.session.set_property(&property, value).await?;
            Ok(self.session.value(code, property.data_type).await?)
        })
        .await
    }
    /// Read D212 on the command session independently of the event socket.
    /// Unknown property codes and duplicate entries retain camera order.
    pub async fn poll_changes(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<Vec<(u16, u32)>> {
        self.require_ready()?;
        bounded(timeout, canceled, crate::events(&mut self.session)).await
    }
    /// Request one relative exposure adjustment on a legacy remote session.
    pub async fn step(
        &mut self,
        control: remote::ExposureControl,
        direction: remote::StepDirection,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.require_legacy()?;
        bounded(
            timeout,
            canceled,
            remote::step(&mut self.session, control, direction),
        )
        .await
    }
    /// Legacy still request. Success acknowledges the request, not exposure
    /// completion; consume camera events before requesting a preview.
    pub async fn shutter(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.require_legacy()?;
        bounded(timeout, canceled, remote::shutter(&mut self.session)).await
    }
    fn require_legacy(&self) -> Result<()> {
        self.require_ready()?;
        if self.entry == Entry::XApp {
            return Err(Error::Protocol(
                "legacy shooting controls are not established for XApp".into(),
            ));
        }
        Ok(())
    }
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }
    pub async fn focus(
        &mut self,
        grid: remote::FocusGrid,
        column: u8,
        row: u8,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.require_legacy()?;
        bounded(
            timeout,
            canceled,
            grid.focus(&mut self.session, column, row),
        )
        .await
    }
    pub async fn unlock_focus(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.require_legacy()?;
        bounded(timeout, canceled, remote::unlock_focus(&mut self.session)).await
    }
    pub async fn last_preview(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<Vec<u8>> {
        self.require_legacy()?;
        bounded(timeout, canceled, remote::last_preview(&mut self.session)).await
    }
    pub async fn start_movie(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.require_legacy()?;
        if self.recording.is_some() {
            return Err(Error::Protocol("movie is already recording".into()));
        }
        bounded(timeout, canceled, async {
            self.recording = Some(remote::start_movie(&mut self.session).await?);
            Ok(())
        })
        .await
    }
    pub async fn stop_movie(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        bounded(timeout, canceled, self.finish_movie()).await
    }
    // Cleanup remains available after stop has disabled interactive controls.
    async fn finish_movie(&mut self) -> Result<()> {
        if let Some(recording) = &self.recording {
            remote::stop_movie(&mut self.session, recording).await?;
            self.recording = None;
        }
        Ok(())
    }
    /// Terminate with the original open-capture transaction. Retains the token
    /// on failure for inspection; a poisoned command session requires reconnect.
    pub async fn stop(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.ready = false;
        bounded(timeout, canceled, async {
            self.finish_movie().await?;
            if let Some(capture) = &self.capture {
                remote::stop(&mut self.session, capture).await?;
                self.capture = None;
            }
            Ok(())
        })
        .await
    }
}
