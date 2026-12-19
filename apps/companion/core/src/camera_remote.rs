//! The camera hosts this network. Only one worker may use its PTP session at a time.
use fujimod_fuji_wireless::{client::Purpose, native};
use std::{future::pending, net::Ipv4Addr, time::Duration};

// Both callers run on dedicated worker threads. A location update can wait
// for discovery to finish, but a probe should yield to an active update.
pub(crate) static SESSION: std::sync::Mutex<()> = std::sync::Mutex::new(());

// A UDP connect resolves the route without sending a datagram. Only attempt
// Camera Remote on its local subnet, never on a paired delivery peer address.
const CAMERA: Ipv4Addr = Ipv4Addr::new(192, 168, 0, 1);
pub(crate) fn candidate(ip: Ipv4Addr) -> bool {
    fujimod_fuji_wireless::camera_remote_local(ip)
        || (cfg!(all(feature = "studio", target_abi = "sim")) && ip == Ipv4Addr::LOCALHOST)
}

fn camera_route() -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket
        .connect((CAMERA, fujimod_fuji_wireless::PTP_PORT))
        .ok()?;
    let std::net::IpAddr::V4(local) = socket.local_addr().ok()?.ip() else {
        return None;
    };
    fujimod_fuji_wireless::camera_remote_local(local).then_some(local)
}

pub(crate) async fn open(
    purpose: Purpose,
    wifi: Option<Ipv4Addr>,
) -> Result<native::Direct, String> {
    let mut endpoints = camera_route().map(|local| (CAMERA, local));
    if cfg!(all(feature = "studio", target_abi = "sim")) && wifi == Some(Ipv4Addr::LOCALHOST) {
        endpoints = Some((Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST));
    }
    let (camera, local) = endpoints
        .filter(|(_, ip)| wifi.is_none_or(|expected| expected == *ip))
        .ok_or("Join the camera’s Wi-Fi network in Settings first.")?;
    native::open(
        camera,
        Some(local),
        "Fujimod",
        purpose,
        Duration::from_secs(6),
        pending(),
    )
    .await
    .map_err(|error| format!("Couldn’t connect to the camera at {camera}. {error}"))
}

/// Check only the remote greeting and PTP session. No mode changes or capture.
pub(crate) fn check(wifi: Ipv4Addr) -> Result<String, String> {
    let _guard = SESSION.try_lock().map_err(|_| "Camera Remote is busy.")?;
    futures_lite::future::block_on(check_session(wifi))
}

async fn check_session(wifi: Ipv4Addr) -> Result<String, String> {
    let mut link = open(Purpose::Remote, Some(wifi)).await?;
    let name = link.camera.name.trim();
    link.session
        .close(Duration::from_secs(2))
        .await
        .map_err(|_| "The camera did not confirm closing the session.")?;
    if name.is_empty() {
        return Err("The camera did not report a name.".into());
    }
    Ok(name.into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn never_send_a_greeting_over_an_unmatched_route() {
        let error = super::check(std::net::Ipv4Addr::LOCALHOST).unwrap_err();
        assert!(error.contains("Wi-Fi"));
    }
}
