//! Send a JPEG to a paired receiver. The provisioning key stays out of argv and logs.
//! cargo run --locked --example live -- PHONE RECEIVE.BIN JPEG YYYYMMDDThhmmss [DSCF0001.JPG]
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead};
use hkdf::Hkdf;
use sha2::Sha256;
use std::{
    env, fs,
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn nonce(record: u32) -> Nonce {
    let mut value = Nonce::default();
    value[8..].copy_from_slice(&record.to_be_bytes());
    value
}
fn reply(stream: &mut TcpStream, cipher: &ChaCha20Poly1305, record: u32) -> Result<u8> {
    let mut bytes = [0; 17];
    stream.read_exact(&mut bytes)?;
    Ok(cipher
        .decrypt(&nonce(record), bytes.as_ref())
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
    let mut salt = [0; 64];
    getrandom::fill(&mut salt[..32]).map_err(|_| "No entropy")?;
    stream.write_all(&salt[..32])?;
    stream.read_exact(&mut salt[32..])?;
    let mut key = [0; 32];
    Hkdf::<Sha256>::new(Some(&salt), &pairing[..32])
        .expand(b"FujiMod REC v1", &mut key)
        .unwrap();
    pairing.fill(0);
    let cipher = ChaCha20Poly1305::new((&key).into());
    let mut tag = [0; 16];
    stream.read_exact(&mut tag)?;
    cipher
        .decrypt(&nonce(0), tag.as_ref())
        .map_err(|_| "Unpaired receiver")?;
    let mut metadata = format!("{name}{date}").into_bytes();
    metadata.extend((bytes.len() as u32).to_be_bytes());
    stream.write_all(
        &cipher
            .encrypt(&nonce(1), metadata.as_ref())
            .map_err(|_| "Metadata encryption failed")?,
    )?;
    match reply(&mut stream, &cipher, 2)? {
        1 => {}
        2 => {
            println!("Already saved. Sent 0 image bytes.");
            return Ok(());
        }
        _ => return Err("Unexpected decision".into()),
    }
    for (index, chunk) in bytes.chunks(8192).enumerate() {
        stream.write_all(
            &cipher
                .encrypt(&nonce(index as u32 + 3), chunk)
                .map_err(|_| "Image encryption failed")?,
        )?;
    }
    if reply(&mut stream, &cipher, u32::MAX)? != 2 {
        return Err("Missing receipt".into());
    }
    println!("Saved {} bytes.", bytes.len());
    Ok(())
}
