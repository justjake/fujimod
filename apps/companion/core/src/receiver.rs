mod live;
use crate::{
    Event, Shell,
    browse::{self, Actions},
    stage::Inbox,
};
use fujimod_fuji_wireless::{
    Client, PTP_PORT, connect,
    discovery::{Discover, Purpose, Request, listener::Listener},
};
use futures_lite::{future::block_on, io::AssertAsync};
#[cfg(target_os = "macos")]
pub use live::benchmark_once;
pub use live::idle_probe_once;
use std::{
    io,
    net::{Ipv4Addr, TcpStream},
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

fn open(ip: Ipv4Addr, port: u16) -> io::Result<TcpStream> {
    let socket = TcpStream::connect_timeout(&(ip, port).into(), DEADLINE)?;
    socket.set_read_timeout(Some(DEADLINE))?;
    socket.set_write_timeout(Some(DEADLINE))?;
    // Leave Nagle enabled. Real bodies need separate PTP command and data reads.
    Ok(socket)
}

fn resume_listening(shell: &Shell, error: &(dyn std::error::Error + 'static)) {
    // A canceled offer (including a held import) already has a UI state.
    if !matches!(
        error.downcast_ref::<fujimod_fuji_wireless::Error>(),
        Some(fujimod_fuji_wireless::Error::Canceled)
    ) {
        shell.event(Event::Failed(error.to_string()));
    }
    shell.event(Event::Listen);
}

pub(super) fn run(
    opts: Options,
    shell: &Shell,
    actions: &Actions,
    #[cfg(unix)] wake: Option<&std::os::unix::net::UnixStream>,
) -> Result<()> {
    // Keep the other service available if one port is occupied. A listener
    // failure lasts for the whole run, even across successful transfers.
    let live = live::Listener::bind(&opts, Some(shell.core));
    *shell.core.listener_issue.lock().unwrap() = live
        .as_ref()
        .err()
        .map(|error| format!("Fujimod unavailable · {error}"));
    let live = live.unwrap_or(None);
    let pc = || -> Result<()> {
        if opts.name.is_empty()
            || opts.name.len() > 25
            || !opts
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err("Invalid destination name".into());
        }
        let direct = opts.direct.as_deref().map(local_address).transpose()?;
        let mut ports = Ports {
            register: Listener::bind(Purpose::Register, &opts.name)?,
            import: Listener::bind(Purpose::Import, &opts.name)?,
        };
        ports.listen(direct, live.as_ref(), &opts, shell, actions)
    };
    let outcome = match (pc(), live.as_ref()) {
        (Err(error), Some(listener)) if !shell.stopped() => {
            // A bad address or unavailable discovery socket must not disable paired delivery.
            *shell.core.listener_issue.lock().unwrap() =
                Some(format!("PC AUTO SAVE unavailable · {error}"));
            shell.event(Event::Listen);
            while !shell.stopped() {
                browse::remote::serve(&opts.folder, shell, actions);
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
        (result, _) => result,
    };
    if let Some(listener) = live {
        listener.stop_probe(shell);
    }
    outcome
}

pub(crate) fn local_address(address: &str) -> Result<Ipv4Addr> {
    let ip: Ipv4Addr = address
        .parse()
        .map_err(|_| "Check the camera IPv4 address.")?;
    if ip.is_private()
        || ip.is_link_local()
        || (cfg!(debug_assertions) || cfg!(test)) && ip.is_loopback()
    {
        return Ok(ip);
    }
    Err("Use a local camera address.".into())
}

struct Ports {
    register: Listener,
    import: Listener,
}

impl Ports {
    fn discover(&self, registered: bool) -> io::Result<Option<Discover>> {
        if let Some(offer) = self.register.try_discover()? {
            return Ok(Some(offer));
        }
        // Only a named destination and a remembered camera may start an import.
        Ok(self
            .import
            .try_discover()?
            .filter(|offer| registered && offer.importer.is_some()))
    }

    fn listen(
        &mut self,
        direct: Option<Ipv4Addr>,
        live: Option<&live::Listener<'_>>,
        opts: &Options,
        shell: &Shell,
        actions: &Actions,
    ) -> Result<()> {
        let mut cameras = shell.core.registrations.known();
        if let Some(name) = &opts.camera
            && !cameras.contains(name)
        {
            cameras.push(name.clone());
            shell.core.registrations.restore(cameras);
        }
        let mut pending = None;
        let mut declined = None;
        shell.event(Event::Listen);
        let service = || {
            if !shell.stopped()
                && let Some(live) = live
                && let Err(error) = live.accept(shell)
                && !shell.stopped()
            {
                resume_listening(shell, error.as_ref());
            }
            shell.stopped()
        };
        while !service() {
            if shell.core.remote_pending() {
                browse::remote::serve(&opts.folder, shell, actions);
                continue;
            }
            let offer = match pending.take() {
                Some(next) => Some(next),
                None => self.discover(shell.core.registrations.has_cameras())?,
            };
            let Some(ip) = offer.as_ref().map(|o| o.camera).or(direct) else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let mut refused = false;
            let mut approve = |peer: std::net::SocketAddr, req: &Request| {
                let Some(name) = req.camera_name.as_deref().filter(|s| valid_name(s)) else {
                    return false;
                };
                if shell.core.registrations.accepts(
                    name,
                    req.purpose == Purpose::Register
                        || shell
                            .core
                            .confirm_imports
                            .load(std::sync::atomic::Ordering::Acquire),
                ) {
                    return true;
                }
                if req.purpose != Purpose::Register {
                    return false;
                }
                // Ignore retransmissions of the same declined request.
                let repeated = declined.as_ref().is_some_and(
                    |(addr, old, when): &(Ipv4Addr, String, Instant)| {
                        *addr == ip && old == name && when.elapsed() < Duration::from_secs(30)
                    },
                );
                if !repeated && shell.core.registrations.confirm(shell, name, peer.ip()) {
                    return true;
                }
                if !repeated {
                    declined = Some((ip, name.to_owned(), Instant::now()));
                }
                refused = true;
                false
            };
            let result = if let Some(offer) = offer {
                let listener = match offer.purpose {
                    Purpose::Register => &mut self.register,
                    Purpose::Import => &mut self.import,
                };
                listener.contact(ip, Duration::from_secs(45), &mut approve, service)
            } else {
                // A cached peer may be offline. Let a different camera's broadcast
                // interrupt that wait, even when a QR pairing already exists.
                let mut discovery_error = None;
                let result = self.import.contact_either(
                    &self.register,
                    ip,
                    Duration::from_secs(180),
                    &mut approve,
                    || {
                        if service() || shell.core.remote_pending() {
                            return true;
                        }
                        match self.discover(shell.core.registrations.has_cameras()) {
                            Ok(Some(next)) if next.camera != ip => pending = Some(next),
                            Err(e) => discovery_error = Some(e),
                            _ => (),
                        }
                        pending.is_some() || discovery_error.is_some()
                    },
                );
                if let Some(e) = discovery_error {
                    return Err(e.into());
                }
                if pending.is_some() || shell.core.remote_pending() {
                    continue;
                }
                result
            };
            if shell.stopped() {
                break;
            }
            let request = match result {
                Ok(req) => req,
                Err(_) if refused => {
                    shell.refresh();
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::TimedOut && direct.is_some() => continue,
                Err(e) => {
                    resume_listening(shell, &e);
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
            };
            let name = request.camera_name.ok_or("Missing camera name")?;
            {
                let mut monitor = shell.core.monitor();
                monitor.activate(&name);
                monitor.contacted();
            }
            if request.purpose == Purpose::Register {
                // Persist only after the positive reply was written successfully.
                shell.event(Event::Registered(name));
                continue;
            }
            if let Err(error) = receive_from(ip, name, opts, shell, actions)
                && !shell.stopped()
            {
                resume_listening(shell, error.as_ref());
            }
        }
        Ok(())
    }
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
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
        monitor.activate(&name);
        monitor.stop();
        monitor.last_stock = None;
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
        browse::receive(session, &name, &mut inbox, shell, actions).await
    })?;
    shell.event(Event::Finished(result));
    Ok(())
}
