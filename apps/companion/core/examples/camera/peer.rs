use fujimod_fuji_wireless::discovery::{IMPORT_PORT, NOTIFY_PORT, REGISTER_PORT};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket},
    thread,
    time::{Duration, Instant},
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const TIMEOUT: Duration = Duration::from_secs(30);

pub fn accept(listener: &TcpListener, ip: Ipv4Addr) -> Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let start = Instant::now();
    while start.elapsed() < TIMEOUT {
        match listener.accept() {
            Ok((s, peer)) if peer.ip() == ip => {
                s.set_nonblocking(false)?;
                s.set_read_timeout(Some(TIMEOUT))?;
                s.set_write_timeout(Some(TIMEOUT))?;
                return Ok(s);
            }
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50))
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err("Phone did not respond within 30 seconds".into())
}
pub fn offer(phone: Ipv4Addr, target: &str) -> Result<()> {
    offer_named(phone, target, "FUJIFILM-X70-TEST")
}

pub fn offer_named(phone: Ipv4Addr, target: &str, camera: &str) -> Result<()> {
    let registering = target == "*";
    let port = if registering {
        REGISTER_PORT
    } else {
        IMPORT_PORT
    };
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.connect((phone, port))?;
    let ip = socket.local_addr()?.ip();
    let listener = TcpListener::bind((ip, NOTIFY_PORT))?;
    if std::env::var_os("DIRECT_ONLY").is_none() {
        socket.send(format!("DISCOVER {target} HTTP/1.1\r\nDSCADDR:{ip}\r\n").as_bytes())?;
    }
    let mut notify = accept(&listener, phone)?;
    let mut lines = BufReader::new((&notify).take(4096)).lines();
    let importer = lines.nth(2).ok_or("missing importer")??;
    println!("{importer}");
    notify.write_all(b"HTTP/1.1 200 OK\r\n")?;
    drop(notify);
    let mut callback = TcpStream::connect_timeout(&(phone, port).into(), TIMEOUT)?;
    callback.set_read_timeout(Some(TIMEOUT))?;
    let (method, field) = if registering {
        ("REGISTER *", "DSCMODEL:X70")
    } else {
        ("IMPORT /guest", "DSCPORT:55740")
    };
    write!(
        &mut callback,
        "{method} HTTP/1.1\r\nDSCNAME:{camera}\r\n{field}\r\n"
    )?;
    let mut reply = String::new();
    callback.take(4096).read_to_string(&mut reply)?;
    if !reply.starts_with("HTTP/1.1 200 OK") {
        return Err("Request refused".into());
    }
    Ok(())
}
fn container(kind: u16, code: u16, transaction: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = ((12 + payload.len()) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&transaction.to_le_bytes());
    out.extend_from_slice(payload);
    out
}
fn ok(transaction: u32) -> Vec<u8> {
    container(3, 0x2001, transaction, &[])
}
fn data(transaction: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = container(2, 0, transaction, payload);
    out.extend(ok(transaction));
    out
}
fn acknowledgement(name: &str) -> Vec<u8> {
    let mut body = 7u32.to_le_bytes().to_vec();
    body.extend_from_slice(&[0xab; 16]);
    for unit in name.encode_utf16().chain([0]) {
        body.extend_from_slice(&unit.to_le_bytes());
    }
    let mut out = ((8 + body.len()) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend(body);
    out
}
fn events(pairs: &[(u16, u32)]) -> Vec<u8> {
    let mut out = (pairs.len() as u16).to_le_bytes().to_vec();
    for (code, value) in pairs {
        out.extend_from_slice(&code.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}
fn string(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.push((units.len() + 1) as u8);
    for unit in units.iter().chain([&0]) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}
fn object_info(filename: &str, capture_date: &str, size: u32) -> Vec<u8> {
    let mut info = Vec::new();
    info.extend_from_slice(&0x0001_0001u32.to_le_bytes());
    info.extend_from_slice(&0x3801u16.to_le_bytes());
    info.extend_from_slice(&0u16.to_le_bytes());
    info.extend_from_slice(&size.to_le_bytes());
    info.extend_from_slice(&0u16.to_le_bytes());
    for value in [0u32; 7] {
        info.extend_from_slice(&value.to_le_bytes());
    }
    info.extend_from_slice(&0u16.to_le_bytes());
    info.extend_from_slice(&[0; 8]);
    for text in [filename, capture_date, "", ""] {
        string(&mut info, text);
    }
    info
}

fn word(buf: &[u8]) -> u32 {
    u32::from_le_bytes(buf[..4].try_into().unwrap())
}

pub fn serve(mut stream: TcpStream, photos: &[&[u8]], date: &str) -> Result<()> {
    stream.read_exact(&mut [0; 82])?;
    stream.write_all(&acknowledgement("X70"))?;
    let mut first = true;
    let mut setting = None;
    let mut sent = 0;
    loop {
        let mut header = [0; 12];
        stream.read_exact(&mut header)?;
        let len = word(&header);
        if !(12..=4096).contains(&len) {
            return Err("Invalid command length".into());
        }
        let mut body = vec![0; len as usize - 12];
        stream.read_exact(&mut body)?;
        let tx = word(&header[8..]);
        let kind = u16::from_le_bytes([header[4], header[5]]);
        let op = u16::from_le_bytes([header[6], header[7]]);
        let object = || -> Result<(u32, &[u8])> {
            if body.len() < 4 {
                return Err("missing handle".into());
            }
            let handle = word(&body);
            Ok((
                handle,
                *photos
                    .get(handle.wrapping_sub(1) as usize)
                    .ok_or("unknown handle")?,
            ))
        };
        let reply = match (kind, op) {
            (1, 0x1002) => ok(tx),
            (1, 0x1015) if body.len() == 4 => match word(&body) {
                0xd212 if first => {
                    first = false;
                    data(tx, &events(&[(0xdf00, 3), (0xd222, photos.len() as u32)]))
                }
                0xd212 => data(tx, &events(&[])),
                0xdf23 => data(tx, &2u32.to_le_bytes()),
                _ => return Err("Unexpected property".into()),
            },
            (1, 0x1016) if body.len() == 4 => {
                setting = Some(word(&body));
                continue;
            }
            (2, 0x1016) if setting.take() == Some(0xd227) && body == [0, 0] => {
                stream.write_all(&[8, 0, 0, 0, 255, 255, 255, 255])?;
                println!("Finished, {sent} image bytes sent");
                return Ok(());
            }
            (2, 0x1016) => ok(tx),
            (1, 0x1008) => {
                let (handle, jpeg) = object()?;
                let mut info =
                    object_info(&format!("DSCF{handle:04}.JPG"), date, jpeg.len() as u32);
                info[12..14].copy_from_slice(&0x3801u16.to_le_bytes());
                info[14..18].copy_from_slice(&(jpeg.len() as u32).to_le_bytes());
                data(tx, &info)
            }
            (1, 0x100a) => data(tx, object()?.1),
            (1, 0x101b) if body.len() == 12 => {
                let (handle, jpeg) = object()?;
                println!("Original {handle}");
                let offset = word(&body[4..]) as usize;
                let count = word(&body[8..]) as usize;
                let part = jpeg
                    .get(offset..jpeg.len().min(offset + count))
                    .ok_or("Invalid offset")?;
                sent += part.len();
                data(tx, part)
            }
            _ => return Err(format!("Unexpected command {kind}/{op:x}").into()),
        };
        stream.write_all(&reply)?;
    }
}
