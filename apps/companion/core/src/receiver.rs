mod live;
use crate::{
    Event, Shell,
    browse::{self, Actions},
    stage::Inbox,
};
use fujimod_fuji_wireless::{
    Client, PTP_PORT, connect,
    discovery::{self, Discover, Purpose, Request},
    import,
};
use futures_lite::{future::block_on, io::AssertAsync};
#[cfg(target_os = "macos")]
pub use live::benchmark_once;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket},
    path::PathBuf,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const DEADLINE: Duration = Duration::from_secs(15);
pub(super) struct Options {
    pub folder: PathBuf,
    pub name: String,
    pub camera: Option<String>,
    pub guid: [u8; 16],
    pub live_key: Option<[u8; 32]>,
    pub loopback_port: Option<u16>,
    pub direct: Option<String>,
    pub trace: bool,
}

fn header(stream: &mut impl Read, last: &[u8]) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    for _ in 0..4096 {
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        buf.push(byte[0]);
        if discovery::complete(&buf)
            && (last.is_empty()
                || buf.split(|&b| b == b'\n').any(|s| {
                    s.get(..last.len())
                        .is_some_and(|p| p.eq_ignore_ascii_case(last))
                }))
        {
            return Ok(buf);
        }
    }
    Err("Camera response too large".into())
}

fn open(ip: Ipv4Addr, port: u16) -> io::Result<TcpStream> {
    let socket = TcpStream::connect_timeout(&(ip, port).into(), DEADLINE)?;
    socket.set_read_timeout(Some(DEADLINE))?;
    socket.set_write_timeout(Some(DEADLINE))?;
    // Leave Nagle enabled. Real bodies need separate PTP command and data reads.
    Ok(socket)
}

fn handshake(offer: &Discover, opts: &Options, shell: &Shell) -> Result<String> {
    let ip = offer.camera;
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, offer.purpose.port()))?;
    listener.set_nonblocking(true)?;
    let mut notify = open(ip, discovery::NOTIFY_PORT)?;
    notify.write_all(&offer.notify(&opts.name))?;
    if !discovery::accepted(&header(&mut notify, b"")?) {
        return Err("Camera refused destination".into());
    }
    drop(notify);
    let start = Instant::now();
    while start.elapsed() < DEADLINE && !shell.stopped() {
        let (mut stream, address) = match listener.accept() {
            Ok(x) => x,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        if address.ip() != ip {
            continue;
        }
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(DEADLINE))?;
        stream.set_write_timeout(Some(DEADLINE))?;
        let last: &[u8] = match offer.purpose {
            Purpose::Register => b"DSCMODEL:",
            Purpose::Import => b"DSCPORT:",
        };
        let request = Request::parse(&header(&mut stream, last)?)?;
        let name = request
            .camera_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or("Missing camera name")?;
        if request.purpose != offer.purpose || opts.camera.as_deref().is_some_and(|c| c != name) {
            return Err("Unexpected camera. Check the PC AUTO SAVE destination.".into());
        }
        if shell.stopped() {
            return Err("Stopped".into());
        }
        stream.write_all(request.answer())?;
        return Ok(name.into());
    }
    Err("Timed out waiting for the camera".into())
}

fn resume_listening(shell: &Shell, error: &(dyn std::error::Error + 'static)) {
    // A canceled offer (including a held import) already has a UI state.
    if !matches!(
        error.downcast_ref::<fujimod_fuji_wireless::Error>(),
        Some(fujimod_fuji_wireless::Error::Canceled)
    ) {
        shell.event(Event::Failed(error.to_string()));
    }
    shell.event(Event::Listen(false));
}

pub(super) fn run(
    opts: Options,
    shell: &Shell,
    actions: &Actions,
    #[cfg(unix)] wake: Option<&std::os::unix::net::UnixStream>,
) -> Result<()> {
    let live = live::Listener::bind(&opts, Some(shell.core))?;
    // A QR pairing and a stock registration have independent identities. Only
    // explicit registration may answer a new camera's PC AUTO SAVE handshake.
    if let Some(listener) = &live
        && opts.camera.is_none()
    {
        return paired_loop(
            listener,
            shell,
            #[cfg(unix)]
            wake,
        );
    }
    let registering = opts.camera.is_none();
    let purpose = if registering {
        Purpose::Register
    } else {
        Purpose::Import
    };
    if opts.name.is_empty()
        || opts.name.len() > 25
        || !opts
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err("Invalid destination name".into());
    }
    let pc = || -> Result<()> {
        if let Some(address) = opts.direct.as_deref() {
            let ip: Ipv4Addr = address
                .parse()
                .map_err(|_| "Check the camera IPv4 address.")?;
            if !(ip.is_private()
                || ip.is_link_local()
                || (cfg!(debug_assertions) || cfg!(test)) && ip.is_loopback())
            {
                return Err("Use a local camera address.".into());
            }
            let mut listener = discovery::listener::Listener::bind(purpose, &opts.name)?;
            return known_camera(&mut listener, ip, live.as_ref(), &opts, shell, actions);
        }
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, purpose.port()))?;
        socket.set_read_timeout(Some(if live.is_some() {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(2)
        }))?;
        shell.event(Event::Listen(registering));
        let mut buf = [0; 4096];
        let start = Instant::now();
        while !shell.stopped() {
            if !registering {
                browse::waiting(shell, actions);
            }
            if registering && start.elapsed() > Duration::from_secs(120) {
                return Err("Registration timed out".into());
            }
            if let Some(listener) = &live
                && !shell.core.receiver().choose
                && let Err(error) = listener.accept(shell)
                && !shell.stopped()
            {
                resume_listening(shell, error.as_ref());
            }
            let (len, source) = match socket.recv_from(&mut buf) {
                Ok(x) => x,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let Ok(offer) = Discover::parse(purpose.port(), &buf[..len]) else {
                continue;
            };
            if source.ip() != offer.camera
                || !offer.is_for(&opts.name)
                || (!registering && offer.importer.is_none())
            {
                continue;
            }
            if registering {
                shell.event(Event::Registered(handshake(&offer, &opts, shell)?));
                return Ok(());
            }
            browse::waiting(shell, actions);
            if let Err(error) = receive_offer(&offer, &opts, shell, actions) {
                if shell.stopped() {
                    break;
                }
                resume_listening(shell, error.as_ref());
            }
        }
        Ok(())
    };
    match (pc(), live.as_ref()) {
        (Err(error), Some(listener)) if !shell.stopped() => {
            // A bad address or unavailable discovery socket must not disable paired delivery.
            resume_listening(shell, error.as_ref());
            paired_loop(
                listener,
                shell,
                #[cfg(unix)]
                wake,
            )
        }
        (result, _) => result,
    }
}

fn paired_loop(
    listener: &live::Listener<'_>,
    shell: &Shell,
    #[cfg(unix)] wake: Option<&std::os::unix::net::UnixStream>,
) -> Result<()> {
    shell.event(Event::Listen(false));
    while !shell.stopped() {
        if let Err(error) = listener.wait_and_accept(
            shell,
            #[cfg(unix)]
            wake,
        ) && !shell.stopped()
        {
            resume_listening(shell, error.as_ref());
        }
    }

    Ok(())
}

// Discovery and data share a worker. During a direct-IP wait, service the
// nonblocking paired listener at the discovery driver's cancellation points.
// Before opening either inbox, the other import has finished and released it.
fn known_camera(
    listener: &mut discovery::listener::Listener,
    ip: Ipv4Addr,
    live: Option<&live::Listener<'_>>,
    opts: &Options,
    shell: &Shell,
    actions: &Actions,
) -> Result<()> {
    let registering = opts.camera.is_none();
    shell.event(Event::Listen(registering));
    while !shell.stopped() {
        let request = listener.contact(
            ip,
            Duration::from_secs(180),
            |_, req| {
                req.camera_name.as_ref().is_some_and(|name| {
                    !name.is_empty() && opts.camera.as_ref().is_none_or(|expected| expected == name)
                })
            },
            || {
                if !registering {
                    browse::waiting(shell, actions);
                }
                if !shell.stopped()
                    && let Some(live) = live
                    && !shell.core.receiver().choose
                    && let Err(error) = live.accept(shell)
                    && !shell.stopped()
                {
                    resume_listening(shell, error.as_ref());
                }
                shell.stopped()
            },
        );
        if shell.stopped() {
            break;
        }
        let request = match request {
            Ok(req) => req,
            Err(e) if live.is_some() && e.kind() == io::ErrorKind::TimedOut => continue,
            Err(e) => {
                return Err(match e.kind() {
                    io::ErrorKind::TimedOut => {
                        "Camera timed out. Check its IP and PC AUTO SAVE menu.".to_string()
                    }
                    io::ErrorKind::PermissionDenied => {
                        "Check Local Network access and the registered camera.".to_string()
                    }
                    _ => format!("PC AUTO SAVE: {e}"),
                }
                .into());
            }
        };
        let name = request.camera_name.ok_or("Missing camera name")?;
        if registering {
            shell.event(Event::Registered(name));
            return Ok(());
        }
        browse::waiting(shell, actions);
        let result = receive_from(ip, name, opts, shell, actions);
        if live.is_none() {
            return result;
        }
        if let Err(e) = result
            && !shell.stopped()
        {
            resume_listening(shell, e.as_ref());
        }
    }
    Ok(())
}

fn receive_offer(offer: &Discover, opts: &Options, shell: &Shell, actions: &Actions) -> Result<()> {
    let name = handshake(offer, opts, shell)?;
    receive_from(offer.camera, name, opts, shell, actions)
}
fn receive_from(
    ip: Ipv4Addr,
    name: String,
    opts: &Options,
    shell: &Shell,
    actions: &Actions,
) -> Result<()> {
    {
        let mut monitor = shell.core.monitor();
        monitor.stop();
        monitor.receiving_stock = true;
    }
    shell.event(Event::Connecting(name.clone()));
    let stream = open(ip, PTP_PORT)?;
    let mut inbox = Inbox::new(&opts.folder, shell)?;
    let client = Client {
        name: opts.name.clone(),
        guid: opts.guid,
    };
    let result = block_on(async {
        let (session, _) = connect(AssertAsync::new(stream), &client).await?;
        if shell.core.receiver().choose {
            return browse::receive(session, &name, &mut inbox, shell, actions).await;
        }
        import::receive(session, &name, &mut inbox, |p| {
            shell.stock_progress(p);
            !shell.stopped()
        })
        .await
    })?;
    shell.event(Event::Finished(result));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_waits_for_the_last_field_and_leaves_trailing_bytes() {
        let mut reader = &b"IMPORT /guest HTTP/1.1\r\nDSCNAME:X70\r\ndscport:55740\r\nextra"[..];
        let result = header(&mut reader, b"DSCPORT:").unwrap();
        assert_eq!(
            Request::parse(&result).unwrap().camera_name.as_deref(),
            Some("X70")
        );
        assert_eq!(reader, b"extra");
        assert!(header(&mut &b"DSCNAME:short\r\n"[..], b"DSCPORT:").is_err());
        assert!(header(&mut &[0; 4097][..], b"").is_err());
    }
}
