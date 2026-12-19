//! Send a JPEG to a paired receiver. The provisioning key stays out of argv and logs.
//! cargo run --locked --example live -- PHONE[:PORT] RECEIVE.BIN JPEG YYYYMMDDThhmmss [DSCF0001.JPG] [DEPTH]
#[path = "../src/receiver/live_protocol.rs"]
mod live_protocol;
use live_protocol::{Body, CHUNK, Decision, Offer, Session};
use prost::bytes::Bytes;
use std::{
    env, fs,
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn reply(stream: &mut TcpStream, session: &Session, record: u32) -> Result<Decision> {
    match session.read(stream, record, |_| {})? {
        Some(Body::Decision(value)) => Ok(Decision::try_from(value)?),
        _ => Err("Invalid reply".into()),
    }
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if !(4..=6).contains(&args.len()) {
        return Err(
            "Usage: live PHONE[:PORT] RECEIVE.BIN JPEG YYYYMMDDThhmmss [DSCF0001.JPG] [DEPTH]"
                .into(),
        );
    }
    let (host, port) = args[0].split_once(':').unwrap_or((&args[0], "55743"));
    let phone = host.parse::<Ipv4Addr>()?;
    let port = port.parse::<u16>()?;
    let depth = args.get(5).map_or(Ok(1), |d| d.parse::<u32>())?;
    if !(1..=64).contains(&depth) {
        return Err("Queue depth must be 1 to 64".into());
    }
    let mut pairing: [u8; 36] = fs::read(&args[1])?
        .try_into()
        .map_err(|_| "Invalid pairing file")?;
    let bytes = Bytes::from(fs::read(&args[2])?);
    let date = &args[3];
    fujimod_photo_metadata::CaptureTime::parse_ptp(date)?;
    let name = args.get(4).map_or("DSCF0001.JPG", String::as_str);
    if name.len() != 12
        || !name.ends_with(".JPG")
        || date.len() != 15
        || !bytes.starts_with(&[0xff, 0xd8, 0xff])
        || bytes.len() < 4
        || bytes.len() > 64 * 1024 * 1024
    {
        return Err("Invalid name, timestamp or image".into());
    }
    let timeout = Duration::from_secs(20);
    let mut stream = TcpStream::connect_timeout(&(phone, port).into(), timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut challenges = [0; 64];
    getrandom::fill(&mut challenges[..32]).map_err(|_| "No entropy")?;
    stream.write_all(&challenges[..32])?;
    let mut hello = Vec::new();
    prost::Message::encode_length_delimited(
        &live_protocol::Frame {
            body: Some(Body::Advisory(live_protocol::Advisory {
                depth: Some(depth),
                ..Default::default()
            })),
            ..Default::default()
        },
        &mut hello,
    )?;
    stream.write_all(&hello)?;
    stream.read_exact(&mut challenges[32..])?;
    let key: [u8; 32] = pairing[..32].try_into()?;
    let session = Session::new(&key, &challenges);
    pairing.fill(0);
    if session.read(&mut stream, 0, |_| {})?.is_some() {
        return Err("Invalid proof".into());
    }
    let offer = Offer {
        erase_token: Default::default(),
        filename: name.into(),
        capture_date: date.clone(),
        size: bytes.len() as u32,
        depth,
    };
    session.send(&mut stream, 1, Some(Body::Offer(offer)))?;
    match reply(&mut stream, &session, 2)? {
        Decision::Want => {}
        Decision::Stored => {
            println!("Already saved. Sent 0 image bytes.");
            return Ok(());
        }
        _ => return Err("Unexpected decision".into()),
    }
    for (index, chunk) in bytes.chunks(CHUNK).enumerate() {
        session.send(
            &mut stream,
            index as u32 + 3,
            Some(Body::Jpeg(bytes.slice_ref(chunk))),
        )?;
    }
    if reply(&mut stream, &session, u32::MAX)? != Decision::Stored {
        return Err("Missing receipt".into());
    }
    println!("Saved {} bytes.", bytes.len());
    Ok(())
}
