//! A LAN peer for measuring delayed reception with a real JPEG.
//! Uses directed discovery so a device without the multicast entitlement can participate.
use fujimod_fuji_wireless::{
    PTP_PORT,
    discovery::{IMPORT_PORT, NOTIFY_PORT, REGISTER_PORT},
};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket},
    thread,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const TIMEOUT: Duration = Duration::from_secs(30);

fn accept(listener: &TcpListener, ip: Ipv4Addr) -> Result<TcpStream> {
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
fn offer(phone: Ipv4Addr, target: &str) -> Result<()> {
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
    socket.send(format!("DISCOVER {target} HTTP/1.1\r\nDSCADDR:{ip}\r\n").as_bytes())?;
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
        "{method} HTTP/1.1\r\nDSCNAME:FUJIFILM-X70-TEST\r\n{field}\r\n"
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

fn serve(mut stream: TcpStream, photos: &[&[u8]], date: &str) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_companion::{
        Publication, fm_app_free, fm_app_new, fm_gallery_action, fm_prepare_photo, fm_receive,
        fm_receiver_free, fm_receiver_new, fm_receiver_stop,
    };
    use serde_json::{Value, json};
    use std::{
        ffi::{CStr, CString, c_char, c_void},
        path::PathBuf,
        sync::mpsc,
    };

    struct Sink {
        folder: PathBuf,
        events: mpsc::Sender<String>,
        token: *mut c_void,
        completed: u8,
    }

    extern "C" fn callback(
        context: *mut c_void,
        text: *const c_char,
        published: *mut Publication,
    ) -> bool {
        let sink = unsafe { &mut *context.cast::<Sink>() };
        let message: Value =
            serde_json::from_slice(unsafe { CStr::from_ptr(text) }.to_bytes()).unwrap();
        if !published.is_null() {
            let data = fs::read(sink.folder.join("incoming.part")).unwrap();
            if data != vec![55; 1_048_601] {
                return false;
            }
            if !unsafe { fm_prepare_photo(published, c"test-asset".as_ptr(), true) } {
                return false;
            }
            sink.events.send("delivered".into()).unwrap();
        } else {
            let phase = message["phase"].as_str().unwrap();
            if phase == "failed" {
                eprintln!("{message}");
            }
            let action = |json: &str| unsafe {
                fm_gallery_action(sink.token.cast(), CString::new(json).unwrap().as_ptr())
            };
            if phase == "listening" {
                if message["choose"] == true {
                    return true;
                }
                action(r#"{"action":"choose","enabled":true}"#);
            }
            if phase == "browsing" {
                let g = &message["gallery"];
                if g["loading"] == false {
                    if g["selected"]["1"].is_null() {
                        if g["items"][0]["handle"] != 2 {
                            sink.events.send("bad order".into()).unwrap();
                        }
                        action(r#"{"action":"toggle","handle":1}"#);
                    } else {
                        action(r#"{"action":"download"}"#);
                    }
                }
                return true;
            }
            if phase == "complete" {
                sink.completed += 1;
                if sink.completed == 2 {
                    unsafe { fm_receiver_stop(sink.token.cast()) }
                }
            }
            if phase != "importing" {
                sink.events.send(phase.into()).unwrap()
            }
        }
        true
    }

    #[test]
    #[ignore = "requires exclusive use of the PC AUTO SAVE ports"]
    fn register_import_and_repeat() {
        let (send, events) = mpsc::channel();
        let receive = || events.recv_timeout(TIMEOUT).unwrap();
        let path = env::temp_dir().join(format!("companion-peer-{}", std::process::id()));
        let folder = path.clone();
        let receiver = thread::spawn(move || {
            let app = fm_app_new();
            let token = fm_receiver_new();
            let mut sink = Sink {
                folder,
                events: send,
                token: token.cast(),
                completed: 0,
            };
            for camera in [None, Some("FUJIFILM-X70-TEST")] {
                let json = json!({"name":"FUJI-TEST","guid":vec![1;16],"folder":sink.folder,"camera":camera});
                let options = CString::new(json.to_string()).unwrap();
                unsafe {
                    fm_receive(
                        app,
                        token,
                        options.as_ptr(),
                        std::ptr::from_mut(&mut sink).cast(),
                        callback,
                    )
                }
            }
            unsafe {
                fm_receiver_free(token);
                fm_app_free(app);
            }
        });
        let ip = Ipv4Addr::LOCALHOST;
        assert_eq!(receive(), "registering");
        offer(ip, "*").unwrap();
        assert_eq!(receive(), "registered");
        assert_eq!(receive(), "listening");
        let ptp = TcpListener::bind((ip, PTP_PORT)).unwrap();
        for attempt in 0..2 {
            offer(ip, "FUJI-TEST").unwrap();
            assert_eq!(receive(), "connecting");
            let original = vec![55; 1_048_601];
            let mut images = vec![original.as_slice()];
            if attempt == 0 {
                images.push(&[255, 216, 99, 98]);
            }
            serve(accept(&ptp, ip).unwrap(), &images, "20261212T090000").unwrap();
            if attempt == 0 {
                assert_eq!(receive(), "delivered");
            }
            assert_eq!(receive(), "complete");
        }
        receiver.join().unwrap();
        let entries = fs::read_dir(&path)
            .unwrap()
            .collect::<io::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(entries.len(), 1);
        fs::remove_file(entries[0].path()).unwrap();
        fs::remove_dir(path).unwrap();
    }
}
