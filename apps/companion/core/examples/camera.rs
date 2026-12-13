//! A LAN peer for measuring delayed reception with a real JPEG.
//! Uses directed discovery so a device without the multicast entitlement can participate.
#[path = "camera/peer.rs"]
mod peer;
use fujimod_fuji_wireless::PTP_PORT;
use peer::{Result, accept, offer, serve};
use std::{
    env, fs, io,
    net::{Ipv4Addr, TcpListener},
    thread,
    time::Duration,
};
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [ip, action] if action == "register" => offer(ip.parse()?, "*"),
        [mode, ip, target, date, files @ ..] if mode == "gallery" && !files.is_empty() => {
            let phone = ip.parse()?;
            let data = files.iter().map(fs::read).collect::<io::Result<Vec<_>>>()?;
            if data
                .iter()
                .any(|bytes| !bytes.starts_with(&[255, 216]) || bytes.len() > 4 * 1024 * 1024)
            {
                return Err("Use small JPEGs for the test thumbnails".into());
            }
            let images: Vec<_> = data.iter().map(Vec::as_slice).collect();
            let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PTP_PORT))?;
            offer(phone, target)?;
            let stream = accept(&listener, phone)?;
            stream.set_read_timeout(Some(Duration::from_secs(140)))?;
            serve(stream, &images, date)
        }
        [ip, target, file, date, delay] => {
            let phone = ip.parse()?;
            let jpeg = fs::read(file)?;
            if !jpeg.starts_with(&[0xff, 0xd8]) || jpeg.len() > u32::MAX as usize {
                return Err("Expected a JPEG".into());
            }
            thread::sleep(Duration::from_secs(delay.parse()?));
            let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PTP_PORT))?;
            offer(phone, target)?;
            serve(accept(&listener, phone)?, &[&jpeg], date)
        }
        _ => Err(
            "Use PHONE_IP register | PHONE_IP DESTINATION FILE.JPG YYYYMMDDTHHMMSS DELAY_SECONDS"
                .into(),
        ),
    }
}
