//! A single SDK discovery session. Only packets and virtual timestamps cross
//! threads. The board and the guest execution budget stay on the owner thread.
#[path = "phone/journal.rs"]
mod journal;
use super::{
    sc,
    smp::{self, Action},
};
use fujimod_fuji_bluetooth::{
    Camera, CameraTime, Error, FujiBle, GattClient, LocationFix, Options, Registration,
    att::{Bearer, Client},
};
pub use journal::Pending;
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::Duration,
};

pub const ADDRESS: [u8; 6] = [7, 8, 9, 10, 11, 12];

enum Request {
    BeforeShutter,
    BeforeImport,
    Credentials(fujimod_fuji_bluetooth::WifiCredentials),
    Secure(Duration, mpsc::Sender<Duration>),
    Send(Vec<u8>),
    Receive(Duration),
}

struct Link {
    requests: SyncSender<Request>,
    replies: Receiver<(Duration, Option<Vec<u8>>)>,
    now: Duration,
}

impl Bearer for Link {
    fn send(&mut self, frame: Vec<u8>) -> Result<(), Error> {
        self.requests
            .try_send(Request::Send(frame))
            .map_err(|e| Error::Transport(e.to_string()))
    }

    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, Error> {
        self.requests
            .send(Request::Receive(self.now.saturating_add(timeout)))
            .map_err(|_| Error::Canceled)?;
        let (now, frame) = self.replies.recv().map_err(|_| Error::Canceled)?;
        self.now = now;
        Ok(frame)
    }

    fn secure(&mut self, timeout: Duration) -> Result<(), Error> {
        let (done, wait) = mpsc::channel();
        self.requests
            .send(Request::Secure(self.now.saturating_add(timeout), done))
            .map_err(|_| Error::Canceled)?;
        self.now = wait.recv().map_err(|_| Error::Canceled)?;
        Ok(())
    }

    fn now(&self) -> Duration {
        self.now
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    Discover,
    Pair,
    Register,
    Prompts,
    Location,
    Sync,
    Shutter,
    Geotag,
    Wifi,
    WifiAfterCapture,
}
// Synthetic input shared with the EXIF check. No host location is used.
pub const FIX: LocationFix = LocationFix {
    latitude_e7: 123_456_789,
    longitude_e7: -234_567_890,
    altitude_m: 80,
    utc: CameraTime {
        year: 2026,
        month: 5,
        day: 4,
        hour: 12,
        minute: 34,
        second: 56,
    },
};

// This run checks the full value written to X-E5. The SDK deliberately
// leaves additional state bytes on other camera models uninterpreted.
fn check_location_readback(flag: &[u8]) -> Result<(), Error> {
    if flag != [1, 0] {
        return Err(Error::Malformed("unexpected location sync readback"));
    }
    Ok(())
}

fn discover(link: Link, goal: Goal) -> Result<(), Error> {
    let requests = link.requests.clone();
    let client = Client::discover(link, 247, Duration::from_secs(2))?;
    if !futures_lite::future::block_on(client.has(FujiBle::IDENTITY))? {
        return Err(Error::Missing(FujiBle::IDENTITY));
    }
    if goal == Goal::Pair {
        return futures_lite::future::block_on(client.secure());
    }
    if goal == Goal::Discover {
        return Ok(());
    }
    let mut camera = Camera::new(client, Options::default());
    futures_lite::future::block_on(async {
        use fujimod_fuji_bluetooth::device::{SyncRequest, XAppTime};
        camera.register(Registration::Secure, "FUJIMOD").await?;
        if matches!(
            goal,
            Goal::Prompts
                | Goal::Sync
                | Goal::Shutter
                | Goal::Geotag
                | Goal::Wifi
                | Goal::WifiAfterCapture
        ) {
            if !camera.subscribe_pairing_prompts().await? {
                return Err(Error::Unsupported);
            }
            // Accept prompts in either order. The ATT client retains values
            // for the other characteristic. Prompts alone grant no consent.
            for (prompt, id) in [
                (SyncRequest::Clock, FujiBle::DATE_SYNC_STATE),
                (SyncRequest::Location, FujiBle::GEOTAG_UPDATE),
            ] {
                if !camera
                    .next_sync_request(prompt, Duration::from_secs(2))
                    .await?
                {
                    return Err(Error::Timeout(id));
                }
            }
            if matches!(goal, Goal::Sync | Goal::Geotag) {
                camera
                    .sync_xapp_time(XAppTime {
                        utc: FIX.utc,
                        standard_offset_minutes: 0,
                        daylight_saving: false,
                    })
                    .await?;
            }
        }
        if matches!(goal, Goal::Location | Goal::Sync | Goal::Geotag) {
            camera.enable_xapp_location_sync().await?;
            camera.sync_location(FIX).await?;
        }
        // Let the firmware finish processing the last write. A dropped
        // link during this window must still fail the session.
        let transport = camera.into_transport();
        if goal == Goal::Register {
            return transport.delay(Duration::from_millis(750)).await;
        }
        transport.delay(Duration::from_secs(5)).await?;
        if matches!(goal, Goal::Location | Goal::Sync | Goal::Geotag) {
            let flag = transport.read(FujiBle::LOCATION_SYNC_ENABLED).await?;
            check_location_readback(&flag)?;
        }
        let transport = if matches!(goal, Goal::Shutter | Goal::Geotag | Goal::WifiAfterCapture) {
            use fujimod_fuji_bluetooth::remote::{PulseTiming, RemoteButtons};
            // One pulse only. Acknowledgments establish the command exchange.
            // A saved image requires separate observation of the SD card.
            let mut buttons = RemoteButtons::new(
                Camera::new(transport, Options::default()),
                Duration::from_secs(1),
            )?;
            // The observer can inspect the SD card before any pulse
            // packets reach the camera, without advancing guest time.
            requests
                .send(Request::BeforeShutter)
                .map_err(|_| Error::Canceled)?;
            buttons
                .pulse(PulseTiming {
                    focus_hold: Some(Duration::from_millis(500)),
                    shutter_hold: Duration::from_millis(150),
                })
                .await
                .map_err(|failure| failure.release_error.unwrap_or(failure.cause))?;
            let transport = buttons
                .into_camera()
                .map_err(|_| Error::Malformed("remote shutter still held"))?
                .into_transport();
            transport.delay(Duration::from_secs(2)).await?;
            if goal == Goal::WifiAfterCapture {
                // FIFO ordering lets the driver check the saved file before
                // it delivers any Wi-Fi request to the controller.
                requests
                    .send(Request::BeforeImport)
                    .map_err(|_| Error::Canceled)?;
            }
            transport
        } else {
            transport
        };
        if matches!(goal, Goal::Wifi | Goal::WifiAfterCapture) {
            use fujimod_fuji_bluetooth::{OpenNetworkPolicy, WifiFunction, WifiRequest};
            // Credentials stay in the simulation. No host network is joined.
            let credentials = Camera::new(transport, Options::default())
                .wake_wifi(WifiRequest {
                    function: WifiFunction::ImportImage,
                    open_network: OpenNetworkPolicy::Reject,
                })
                .await?;
            requests
                .send(Request::Credentials(credentials))
                .map_err(|_| Error::Canceled)?;
        }
        Ok(())
    })
}

pub enum Step {
    BeforeShutter,
    BeforeImport,
    Credentials(fujimod_fuji_bluetooth::WifiCredentials),
    Compare(u32),
    Encrypt([u8; 16]),
    Send(Vec<u8>),
    Wait,
    Finished,
}

#[derive(Clone, Copy)]
pub struct Peer {
    pub address: [u8; 6],
    pub kind: u8,
    pub numeric: bool,
}

enum Procedure {
    Legacy(smp::Pairing),
    Numeric(Box<sc::Pairing>),
}

struct Security {
    pairing: Procedure,
    confirmation: Option<Action>,
    deadline: Duration,
    done: mpsc::Sender<Duration>,
    encrypting: bool,
}

pub struct Phone {
    journal: Option<journal::Journal>,
    peripheral: Option<Peer>,
    identity: Option<sc::Identity>,
    resume_key: Option<[u8; 16]>,
    resuming: Option<(Duration, mpsc::Sender<Duration>)>,
    security: Option<Security>,
    requests: Receiver<Request>,
    replies: SyncSender<(Duration, Option<Vec<u8>>)>,
    deadline: Option<Duration>,
    worker: Option<thread::JoinHandle<Result<(), Error>>>,
}

impl Phone {
    pub fn new(now: Duration, goal: Goal, peripheral: Option<Peer>) -> Self {
        let (send, requests) = mpsc::sync_channel(2);
        let (replies, receive) = mpsc::sync_channel(0);
        let worker = thread::spawn(move || {
            discover(
                Link {
                    requests: send,
                    replies: receive,
                    now,
                },
                goal,
            )
        });
        Self {
            journal: None,
            identity: None,
            security: None,
            resume_key: None,
            resuming: None,
            peripheral,
            requests,
            replies,
            deadline: None,
            worker: Some(worker),
        }
    }

    /// Reconnect to the same externally verified identity using an in-memory SC
    /// key. Discovery and registration are fresh; there is no pairing fallback.
    pub fn resume(now: Duration, goal: Goal, key: [u8; 16]) -> Self {
        let mut phone = Self::new(now, goal, None);
        phone.resume_key = Some(key);
        phone
    }

    /// Take the negotiated SC peer identity once pairing has completed.
    pub fn take_identity(&mut self) -> Option<sc::Identity> {
        self.identity.take()
    }

    pub fn confirm(&mut self) -> Result<(), String> {
        let security = self.security.as_mut().ok_or("no pairing in progress")?;
        let Procedure::Numeric(pairing) = &mut security.pairing else {
            return Err("numeric comparison requires Secure Connections".into());
        };
        security.confirmation = Some(pairing.confirm()?);
        Ok(())
    }

    /// Run until an input is due, the camera needs to run, or discovery ends.
    /// Dropping the channels on any board failure also cancels a blocked receive.
    pub fn step(
        &mut self,
        now: Duration,
        encrypted: bool,
        mut take: impl FnMut() -> Result<Option<Vec<u8>>, String>,
    ) -> Result<Step, String> {
        if self.resume_key.is_some() && encrypted {
            return Err("reconnect requires a new unencrypted link".into());
        }
        loop {
            if let Some((end, done)) = &self.resuming {
                if now > *end {
                    return Err("reconnect encryption timeout".into());
                }
                if encrypted {
                    done.send(now).map_err(|_| "reconnect canceled")?;
                    self.resuming = None;
                } else {
                    if let Some(frame) = take()? {
                        if let Some(response) = signaling_response(&frame)? {
                            return Ok(Step::Send(response));
                        }
                        return Err("unexpected data while reconnecting encryption".into());
                    }
                    return Ok(Step::Wait);
                }
            }
            if let Some(security) = self.security.as_mut() {
                if now > security.deadline {
                    return Err("SMP pairing timeout".into());
                }
                let action = if let Some(action) = security.confirmation.take() {
                    action
                } else if let Procedure::Numeric(p) = &mut security.pairing
                    && let Some(outbound) = p.next_outbound()
                {
                    // step() resumes only after delivery of the previous PDU.
                    outbound
                } else if security.encrypting && encrypted {
                    security.encrypting = false;
                    match &mut security.pairing {
                        Procedure::Legacy(p) => p.encrypted()?,
                        Procedure::Numeric(p) => p.encrypted()?,
                    }
                } else {
                    let Some(frame) = take()? else {
                        return Ok(Step::Wait);
                    };
                    if frame.get(2..4) != Some(&[6, 0]) {
                        if let Some(response) = signaling_response(&frame)? {
                            return Ok(Step::Send(response));
                        }
                        return Err("unexpected ATT data during pairing".into());
                    }
                    if usize::from(u16::from_le_bytes([frame[0], frame[1]])) != frame.len() - 4 {
                        return Err("bad SMP frame size".into());
                    }
                    match &mut security.pairing {
                        Procedure::Legacy(p) => p.receive(&frame[4..])?,
                        Procedure::Numeric(p) => p.receive(&frame[4..])?,
                    }
                };
                match action {
                    Action::Send(bytes) => return Ok(smp_send(bytes)),
                    Action::Encrypt(key) => {
                        security.encrypting = true;
                        return Ok(Step::Encrypt(key));
                    }
                    Action::Compare(number) => return Ok(Step::Compare(number)),
                    Action::Wait => continue,
                    Action::Complete => {
                        security.done.send(now).map_err(|_| "pairing canceled")?;
                        if let Procedure::Numeric(pairing) = &mut security.pairing {
                            self.identity = pairing.take_identity();
                        }
                        let deadline = security.deadline;
                        self.security = None;
                        self.secured(deadline, now);
                    }
                }
            }
            if let Some(end) = self.deadline {
                let frame = if now > end { None } else { take()? };
                if frame.is_none() && now < end {
                    return Ok(Step::Wait);
                }
                if let Some(bytes) = frame.as_deref()
                    && let Some(response) = signaling_response(bytes)?
                {
                    // The SDK's outstanding ATT receive and its deadline remain owned
                    // by the worker; signaling must not complete or extend that wait.
                    return Ok(Step::Send(response));
                }
                self.received(end, now, &frame);
                self.replies.send((now, frame)).map_err(|e| e.to_string())?;
                self.deadline = None;
            }
            match self.requests.recv() {
                Ok(Request::Secure(deadline, done)) => {
                    if let Some(key) = self.resume_key.take() {
                        if now > deadline {
                            return Err("reconnect encryption timeout".into());
                        }
                        self.resuming = Some((deadline, done));
                        return Ok(Step::Encrypt(key));
                    }
                    let peer = self
                        .peripheral
                        .take()
                        .ok_or("unexpected security request")?;
                    let (pairing, request) = if peer.numeric {
                        let sc = sc::Pairing::new(ADDRESS, peer.address, peer.kind)?;
                        let request = sc.request();
                        (Procedure::Numeric(Box::new(sc)), request)
                    } else {
                        // Reproducible simulation input. No production keys or radio.
                        let mut nonce = now.as_nanos().to_le_bytes();
                        nonce[10..].copy_from_slice(&peer.address);
                        let legacy = smp::Pairing::new(ADDRESS, peer.address, peer.kind, nonce);
                        let request = legacy.request();
                        (Procedure::Legacy(legacy), request)
                    };
                    self.security = Some(Security {
                        confirmation: None,
                        pairing,
                        deadline,
                        done,
                        encrypting: false,
                    });
                    return Ok(smp_send(request));
                }
                Ok(Request::BeforeShutter) => {
                    self.capture_boundary(false);
                    return Ok(Step::BeforeShutter);
                }
                Ok(Request::BeforeImport) => {
                    self.capture_boundary(true);
                    return Ok(Step::BeforeImport);
                }
                Ok(Request::Credentials(credentials)) => return Ok(Step::Credentials(credentials)),
                Ok(Request::Send(bytes)) => {
                    self.sent(&bytes);
                    return Ok(Step::Send(bytes));
                }
                Ok(Request::Receive(deadline)) => self.deadline = Some(deadline),
                Err(_) => {
                    self.worker
                        .take()
                        .ok_or("phone already finished")?
                        .join()
                        .map_err(|_| "SDK worker panicked")?
                        .map_err(|e| e.to_string())?;
                    return Ok(Step::Finished);
                }
            }
        }
    }
}

fn smp_send(pdu: Vec<u8>) -> Step {
    let mut frame = (pdu.len() as u16).to_le_bytes().to_vec();
    frame.extend([6, 0]);
    frame.extend(pdu);
    Step::Send(frame)
}

// Bluetooth Core 5.4, Vol 3 Part A §§4.20–4.21:
// https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host/logical-link-control-and-adaptation-protocol-specification.html
// This example keeps the controller's fixed connection parameters. Declining is
// a host response, not an HCI connection update or an ATT response.
fn signaling_response(frame: &[u8]) -> Result<Option<Vec<u8>>, String> {
    if frame.len() < 4 || usize::from(u16::from_le_bytes([frame[0], frame[1]])) != frame.len() - 4 {
        return Err("malformed L2CAP frame".into());
    }
    match u16::from_le_bytes([frame[2], frame[3]]) {
        4 => Ok(None),
        5 => {
            // A single request: code, nonzero identifier, length 8, four u16s.
            if frame.len() != 16 || frame[4] != 0x12 || frame[5] == 0 || frame[6..8] != [8, 0] {
                return Err("unsupported or malformed LE signaling request".into());
            }
            Ok(Some(vec![6, 0, 5, 0, 0x13, frame[5], 2, 0, 1, 0]))
        }
        cid => Err(format!("unhandled L2CAP channel {cid:#06x}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_readback_matches_the_complete_enable_value() {
        check_location_readback(&[1, 0]).unwrap();
        for bad in [&[][..], &[0, 0], &[1], &[1, 1], &[1, 0, 0]] {
            assert!(check_location_readback(bad).is_err());
        }
    }

    fn frame(mut pdu: Vec<u8>) -> Vec<u8> {
        let mut bytes = vec![pdu.len() as u8, 0, 4, 0];
        bytes.append(&mut pdu);
        bytes
    }

    #[test]
    fn discovers_identity_only_after_reading_all_declarations() {
        let mut phone = Phone::new(Duration::ZERO, Goal::Discover, None);
        let mut row = vec![9, 21, 1, 0, 2, 2, 0];
        row.extend(FujiBle::IDENTITY.as_u128().to_le_bytes());
        let mut reply = None;
        for (request, response) in [
            (vec![2, 247, 0], vec![3, 23, 0]),
            (vec![8, 1, 0, 255, 255, 3, 40], row),
            (vec![8, 2, 0, 255, 255, 3, 40], vec![1, 8, 2, 0, 10]),
        ] {
            let step = phone
                .step(Duration::ZERO, false, || Ok(reply.take()))
                .unwrap();
            assert!(matches!(step, Step::Send(bytes) if bytes == frame(request)));
            assert!(matches!(
                phone.step(Duration::ZERO, false, || Ok(None)).unwrap(),
                Step::Wait
            ));
            let end = phone.deadline;
            let mut update = Some(vec![12, 0, 5, 0, 0x12, 7, 8, 0, 24, 0, 40, 0, 0, 0, 200, 0]);
            assert!(matches!(
                phone.step(Duration::from_millis(1), false, || Ok(update.take())).unwrap(),
                Step::Send(bytes) if bytes == [6, 0, 5, 0, 0x13, 7, 2, 0, 1, 0]
            ));
            assert_eq!(phone.deadline, end);
            reply = Some(frame(response));
        }
        assert!(matches!(
            phone
                .step(Duration::ZERO, false, || Ok(reply.take()))
                .unwrap(),
            Step::Finished
        ));
    }

    fn resume_discovery(phone: &mut Phone) -> Option<Vec<u8>> {
        let mut row = vec![9, 21, 1, 0, 2, 2, 0];
        row.extend(FujiBle::IDENTITY.as_u128().to_le_bytes());
        let mut reply = None;
        for (request, response) in [
            (vec![2, 247, 0], vec![3, 23, 0]),
            (vec![8, 1, 0, 255, 255, 3, 40], row),
            (vec![8, 2, 0, 255, 255, 3, 40], vec![1, 8, 2, 0, 10]),
        ] {
            assert!(
                matches!(phone.step(Duration::ZERO,false,||Ok(reply.take())).unwrap(), Step::Send(v) if v==frame(request))
            );
            reply = Some(frame(response));
        }
        reply
    }
    #[test]
    fn resume_rediscovers_then_waits_for_new_encryption() {
        let mut phone = Phone::resume(Duration::ZERO, Goal::Pair, [0x42; 16]);
        let mut reply = resume_discovery(&mut phone);
        assert!(
            matches!(phone.step(Duration::ZERO,false,||Ok(reply.take())).unwrap(),Step::Encrypt(k) if k==[0x42;16])
        );
        assert!(matches!(
            phone.step(Duration::ZERO, false, || Ok(None)).unwrap(),
            Step::Wait
        ));
        assert!(matches!(
            phone
                .step(Duration::from_millis(1), true, || panic!(
                    "no inbound needed"
                ))
                .unwrap(),
            Step::Finished
        ));
    }
    #[test]
    fn resume_timeout_and_stale_encryption_do_not_pair() {
        let mut phone = Phone::resume(Duration::ZERO, Goal::Pair, [0x42; 16]);
        assert!(
            phone
                .step(Duration::ZERO, true, || panic!("stale"))
                .err()
                .unwrap()
                .contains("new unencrypted")
        );
        let mut reply = resume_discovery(&mut phone);
        assert!(matches!(
            phone
                .step(Duration::ZERO, false, || Ok(reply.take()))
                .unwrap(),
            Step::Encrypt(_)
        ));
        let end = phone.resuming.as_ref().unwrap().0;
        assert!(
            phone
                .step(end + Duration::from_millis(1), true, || panic!("expired"))
                .err()
                .unwrap()
                .contains("timeout")
        );
        assert!(phone.security.is_none());
        assert!(phone.resume_key.is_none());
    }

    #[test]
    fn refuses_malformed_or_other_signaling() {
        let valid = vec![12, 0, 5, 0, 0x12, 255, 8, 0, 24, 0, 40, 0, 0, 0, 200, 0];
        assert_eq!(signaling_response(&valid).unwrap().unwrap()[5], 255);
        for len in 0..valid.len() {
            assert!(signaling_response(&valid[..len]).is_err());
        }
        for (index, value) in [(0, 11), (2, 6), (4, 0x13), (5, 0), (6, 7), (7, 1)] {
            let mut bad = valid.clone();
            bad[index] = value;
            assert!(signaling_response(&bad).is_err());
        }
        let mut extra = valid.clone();
        extra.push(0);
        extra[0] += 1;
        assert!(signaling_response(&extra).is_err());
        assert!(
            signaling_response(&frame(vec![3, 23, 0]))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn signaling_does_not_extend_att_deadline() {
        let mut phone = Phone::new(Duration::ZERO, Goal::Discover, None);
        assert!(matches!(
            phone.step(Duration::ZERO, false, || Ok(None)).unwrap(),
            Step::Send(_)
        ));
        let mut update = Some(vec![12, 0, 5, 0, 0x12, 1, 8, 0, 24, 0, 40, 0, 0, 0, 200, 0]);
        assert!(matches!(
            phone
                .step(Duration::from_secs(1), false, || Ok(update.take()))
                .unwrap(),
            Step::Send(_)
        ));
        assert_eq!(phone.deadline, Some(Duration::from_secs(2)));
        assert!(
            matches!(phone.step(Duration::from_secs(3), false, || panic!("expired")).err(), Some(e) if e.contains("timeout"))
        );
    }

    #[test]
    fn virtual_deadline_rejects_a_late_reply() {
        let mut phone = Phone::new(Duration::from_secs(4), Goal::Discover, None);
        assert!(matches!(
            phone
                .step(Duration::from_secs(4), false, || Ok(None))
                .unwrap(),
            Step::Send(_)
        ));
        assert!(
            matches!(phone.step(Duration::from_secs(7), false, || panic!("late frame")).err(), Some(e) if e.contains("timeout"))
        );
    }
}
