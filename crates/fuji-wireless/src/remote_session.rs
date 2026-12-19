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

#[derive(Clone, Copy)]
enum Still {
    Idle,
    AwaitingPreview(u32),
    // Set before polling either wire operation. Dropping the future leaves
    // the operation ambiguous, so neither phase may be replayed.
    Uncertain,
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
    still: Still,
    photo_notifications: Vec<remote::Notification>,
}
impl<T: Transport> Shooting<T> {
    /// Claim the command session before accepting an import. Only call this
    /// for a Fujimod camera with the hotspot remote service installed. A
    /// stock PC Auto Save offer cannot establish support for remote control.
    pub async fn from_fujimod_auto_save(
        mut session: Session<T>,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<Self> {
        bounded(timeout, canceled, crate::autosave::offer(&mut session)).await?;
        Ok(Self::new(session, Entry::LegacyDirect))
    }

    pub fn new(session: Session<T>, entry: Entry) -> Self {
        Self {
            session,
            entry,
            capture: None,
            recording: None,
            attempted: false,
            ready: false,
            still: Still::Idle,
            photo_notifications: Vec::new(),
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
    /// completion. Call finish_photo on this owner with the original event stream.
    pub async fn shutter(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.require_legacy()?;
        if self.capture_pending()
            || self.recording.is_some()
            || !self.photo_notifications.is_empty()
        {
            return Err(Error::Protocol(
                "still capture requires an idle camera".into(),
            ));
        }
        bounded(timeout, canceled, self.request_still()).await
    }
    async fn request_still(&mut self) -> Result<()> {
        let id = self.session.next_transaction();
        self.still = Still::Uncertain;
        remote::shutter(&mut self.session).await?;
        self.still = Still::AwaitingPreview(id);
        Ok(())
    }
    /// Whether an exposure was requested without completing its preview handshake.
    pub fn capture_pending(&self) -> bool {
        !matches!(self.still, Still::Idle)
    }
    /// All notifications consumed by capture, including unrelated ones, in wire
    /// order. Available after success, cancellation, or failure; never discarded.
    pub fn take_capture_notifications(&mut self) -> Vec<remote::Notification> {
        std::mem::take(&mut self.photo_notifications)
    }
    /// Complete the legacy C004 -> C001 -> preview -> 400D handshake once.
    /// An ambiguous failure latches capture_pending until this owner is dropped;
    /// it never resends the shutter. The deadline covers the entire operation.
    pub async fn capture_photo<S: AsyncRead + Unpin>(
        &mut self,
        events: &mut remote::EventStream<S>,
        max_preview: usize,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<Vec<u8>>
    where
        T: fujimod_ptp::StreamingTransport,
    {
        self.require_legacy()?;
        if self.capture_pending()
            || self.recording.is_some()
            || max_preview == 0
            || !self.photo_notifications.is_empty()
        {
            return Err(Error::Protocol(
                "capture requires idle state, a preview limit and drained notifications".into(),
            ));
        }
        bounded(timeout, canceled, async {
            self.request_still().await?;
            self.receive_preview(events, max_preview).await
        })
        .await
    }

    /// Complete a previously acknowledged shutter without requesting another.
    /// Once event consumption starts, an error or cancellation requires reconnect.
    pub async fn finish_photo<S: AsyncRead + Unpin>(
        &mut self,
        events: &mut remote::EventStream<S>,
        max_preview: usize,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<Vec<u8>>
    where
        T: fujimod_ptp::StreamingTransport,
    {
        self.require_legacy()?;
        bounded(timeout, canceled, self.receive_preview(events, max_preview)).await
    }

    async fn receive_preview<S: AsyncRead + Unpin>(
        &mut self,
        events: &mut remote::EventStream<S>,
        max_preview: usize,
    ) -> Result<Vec<u8>>
    where
        T: fujimod_ptp::StreamingTransport,
    {
        let Still::AwaitingPreview(capture_id) = self.still else {
            return Err(Error::Protocol(
                "no acknowledged shutter awaiting a preview".into(),
            ));
        };
        if max_preview == 0 {
            return Err(Error::Protocol("missing capture preview limit".into()));
        }
        self.still = Still::Uncertain;
        self.wait_photo_event(events, 0xc004, capture_id).await?;
        let available = self.wait_photo_event(events, 0xc001, capture_id).await?;
        let size = available.event.params[1] as usize;
        if size == 0 || size > max_preview {
            return Err(Error::Protocol(
                "capture preview size exceeds bounds".into(),
            ));
        }
        let preview_id = self.session.next_transaction();
        let preview = self.session.download_bounded(0x9022, &[], size).await?.data;
        if preview.len() != size {
            return Err(Error::Protocol("capture preview size mismatch".into()));
        }
        self.wait_photo_event(events, 0x400d, preview_id).await?;
        self.still = Still::Idle;
        Ok(preview)
    }
    async fn wait_photo_event<S: AsyncRead + Unpin>(
        &mut self,
        events: &mut remote::EventStream<S>,
        code: u16,
        transaction: u32,
    ) -> Result<remote::Notification> {
        loop {
            if self.photo_notifications.len() >= 64 {
                return Err(Error::Protocol("capture notification limit reached".into()));
            }
            let notification = events.next_notification().await?;
            self.photo_notifications.push(notification.clone());
            if notification.event.transaction != transaction {
                continue;
            }
            if notification.event.code == code {
                return Ok(notification);
            }
            if [0xc004, 0xc001, 0x400d].contains(&notification.event.code) {
                return Err(Error::Protocol(
                    "capture notifications arrived out of order".into(),
                ));
            }
        }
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
        if self.capture_pending() {
            return Err(Error::Protocol("still capture pending".into()));
        }
        bounded(timeout, canceled, remote::last_preview(&mut self.session)).await
    }
    pub async fn start_movie(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.require_legacy()?;
        if self.recording.is_some() || self.capture_pending() {
            return Err(Error::Protocol(
                "movie capture requires an idle camera".into(),
            ));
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
