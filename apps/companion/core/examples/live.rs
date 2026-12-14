//! Send a JPEG to a paired receiver. The provisioning key stays out of argv and logs.
//! cargo run --locked --example live -- PHONE RECEIVE.BIN JPEG YYYYMMDDThhmmss [DSCF0001.JPG]
#[path = "../src/receiver/live_protocol.rs"]
mod live_protocol;
use live_protocol::Session;
use std::{
    env, fs,
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn reply(stream: &mut TcpStream, session: &Session, record: u32) -> Result<u8> {
    Ok(session
        .read(stream, record, 1)
        .map_err(|_| "Invalid reply")?[0])
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if !(4..=5).contains(&args.len()) {
        return Err("Usage: live PHONE RECEIVE.BIN JPEG YYYYMMDDThhmmss [DSCF0001.JPG]".into());
    }
    let phone = args[0].parse::<Ipv4Addr>()?;
    let mut pairing: [u8; 36] = fs::read(&args[1])?
        .try_into()
        .map_err(|_| "Invalid pairing file")?;
    let bytes = fs::read(&args[2])?;
    let date = &args[3];
    fujimod_photo_metadata::CaptureTime::parse_ptp(date)?;
    let name = args.get(4).map_or("DSCF0001.JPG", String::as_str);
    if name.len() != 12
        || !name.ends_with(".JPG")
        || date.len() != 15
        || !bytes.starts_with(&[0xff, 0xd8, 0xff])
        || bytes.len() > 64 * 1024 * 1024
    {
        return Err("Invalid name, timestamp or image".into());
    }
    let timeout = Duration::from_secs(20);
    let mut stream = TcpStream::connect_timeout(&(phone, 55743).into(), timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut challenges = [0; 64];
    getrandom::fill(&mut challenges[..32]).map_err(|_| "No entropy")?;
    stream.write_all(&challenges[..32])?;
    stream.read_exact(&mut challenges[32..])?;
    let key: [u8; 32] = pairing[..32].try_into()?;
    let session = Session::new(&key, &challenges);
    pairing.fill(0);
    session
        .read(&mut stream, 0, 0)
        .map_err(|_| "Unpaired receiver")?;
    let mut metadata = format!("{name}{date}").into_bytes();
    metadata.extend((bytes.len() as u32).to_be_bytes());
    session.send(&mut stream, 1, &metadata)?;
    match reply(&mut stream, &session, 2)? {
        1 => {}
        2 => {
            println!("Already saved. Sent 0 image bytes.");
            return Ok(());
        }
        _ => return Err("Unexpected decision".into()),
    }
    for (index, chunk) in bytes.chunks(8192).enumerate() {
        session.send(&mut stream, index as u32 + 3, chunk)?;
    }
    if reply(&mut stream, &session, u32::MAX)? != 2 {
        return Err("Missing receipt".into());
    }
    println!("Saved {} bytes.", bytes.len());
    Ok(())
}
