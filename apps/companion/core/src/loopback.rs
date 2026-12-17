//! Exercise the same receiver entry points used by the Apple shell.
use super::*;
use crate::{Publication, browse::Action, fm_prepare_photo};
#[path = "../examples/camera/peer.rs"]
mod peer;
use fujimod_fuji_wireless::PTP_PORT;
use peer::{TIMEOUT, accept, offer, serve};
use std::{
    env, fs, io,
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    thread,
};
struct Sink {
    folder: PathBuf,
    events: mpsc::Sender<String>,
    token: *mut Receiver,
    app: *const Runtime,
    completed: u8,
    manual: bool,
}

extern "C" fn callback(
    context: *mut c_void,
    _: *const u8,
    _: usize,
    published: *mut Publication,
) -> bool {
    let sink = unsafe { &mut *context.cast::<Sink>() };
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
        let status = unsafe { &*sink.app }.transfers.receiver();
        let phase = format!("{:?}", status.phase).to_ascii_lowercase();
        let action = |value: Action| {
            let bytes = bincode::serialize(&value).unwrap();
            unsafe { fm_gallery_action(&*sink.token, bytes.as_ptr(), bytes.len()) }
        };
        let requests = &unsafe { &*sink.app }.transfers.registrations;
        if let Some(prompt) = requests.prompt() {
            sink.events
                .send(format!("confirm {}", prompt.camera))
                .unwrap();
            requests.decide(prompt.id, prompt.camera != "DECLINED");
            return true;
        }
        if let Some(offer) = status.offer {
            if sink.completed == 0 {
                // A stale button press must not authorize the next batch. Enter
                // Review only after the camera has connected and offered files.
                action(Action::ImportAll {
                    offer: offer.wrapping_sub(1),
                });
                let transfers = unsafe { &*sink.app }.transfers.clone();
                thread::spawn(move || {
                    thread::sleep(std::time::Duration::from_millis(250));
                    transfers.review(Some(status.camera));
                });
            } else {
                action(Action::ImportAll { offer });
            }
            sink.events.send("offered".into()).unwrap();
            return true;
        }
        if !sink.manual && phase == "registered" && status.camera == "FUJIFILM-X70-TEST" {
            unsafe { &*sink.app }
                .transfers
                .review(Some(status.camera.clone()));
        }
        if let Some(g) = &status.gallery {
            if !g.loading && !g.done {
                if !g.selected.contains_key(&1) {
                    if g.items[0].handle != 2 || g.items[0].preview.is_none() {
                        sink.events.send("bad order".into()).unwrap();
                    }
                    action(Action::Toggle { handle: 1 });
                } else {
                    action(Action::Download);
                }
            }
            return true;
        }
        if phase == "complete" {
            // Return to automatic import for the repeat offer.
            unsafe { &*sink.app }.transfers.review(None);
            sink.completed += 1;
            if sink.completed == 2 {
                unsafe { fm_receiver_stop(&*sink.token) }
            }
        }
        if phase != "importing" {
            sink.events.send(phase).unwrap()
        }
    }
    true
}

#[test]
#[ignore = "requires exclusive use of the PC AUTO SAVE ports"]
fn register_import_and_repeat() {
    // Exercise discovery and playback both before and after QR pairing.
    for paired in [false, true] {
        registration_session(paired, 0, false);
        registration_session(paired, 0, true);
    }
    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    registration_session(true, occupied.local_addr().unwrap().port(), false);
}

fn registration_session(paired: bool, port: u16, manual: bool) {
    let (send, events) = mpsc::channel();
    let receive = || events.recv_timeout(TIMEOUT).unwrap();
    let path = env::temp_dir().join(format!("companion-peer-{}", std::process::id()));
    let folder = path.clone();
    let receiver = thread::spawn(move || {
        let app = fm_new(false);
        unsafe { &*app }
            .transfers
            .confirm_imports
            .store(manual, Ordering::Release);
        let token = fm_receiver_new(0);
        // SAFETY: only this thread owns the newly allocated receiver. Request
        // a loopback port, never the device's paired TCP port.
        unsafe { (*token).loopback_port = Some(port) };
        let key = [7u8; 32];
        let mut sink = Sink {
            folder,
            events: send,
            token,
            app,
            completed: 0,
            manual,
        };
        {
            let folder = CString::new(sink.folder.as_os_str().as_encoded_bytes()).unwrap();

            unsafe {
                fm_receive(
                    &*app,
                    &*token,
                    folder.as_ptr(),
                    c"ABCDEFGHIJKLMNOPQRSTUVWXYZ".as_ptr(),
                    std::ptr::null(),
                    &[1; 16],
                    if paired { &key } else { std::ptr::null() },
                    std::ptr::null(),
                    false,
                    std::ptr::from_mut(&mut sink).cast(),
                    callback,
                )
            }
        }
        let service = &unsafe { &*app }.transfers;
        assert_eq!(service.listener_issue.lock().unwrap().is_some(), port != 0);
        assert_eq!(
            service.registrations.known(),
            ["SECOND", "FUJIFILM-X70-TEST"]
        );
        unsafe {
            fm_receiver_free(token);
            fm_free(app);
        }
    });
    let ip = Ipv4Addr::LOCALHOST;
    assert_eq!(receive(), "listening");
    assert!(peer::offer_named(ip, "*", "DECLINED").is_err());
    assert_eq!(receive(), "confirm DECLINED");
    assert_eq!(receive(), "listening");
    peer::offer_named(ip, "*", "SECOND").unwrap();
    assert_eq!(receive(), "confirm SECOND");
    assert_eq!(receive(), "registered");
    // The same camera can register again without asking the user.
    peer::offer_named(ip, "*", "SECOND").unwrap();
    assert_eq!(receive(), "registered");
    offer(ip, "*").unwrap();
    assert_eq!(receive(), "confirm FUJIFILM-X70-TEST");
    assert_eq!(receive(), "registered");
    let ptp = TcpListener::bind((ip, PTP_PORT)).unwrap();
    // The peer serves the same bytes as the thumbnail and the original.
    let thumbnail = b"\xff\xd8\xff\xfe\x00\x04cb\xff\xd9";
    for attempt in 0..2 {
        offer(ip, "ABCDEFGHIJKLMNOPQRSTUVWXYZ").unwrap();
        assert_eq!(receive(), "connecting");
        let original = vec![55; 1_048_601];
        let mut images = vec![original.as_slice()];
        if attempt == 0 {
            images.push(thumbnail);
        }
        serve(accept(&ptp, ip).unwrap(), &images, "20261212T090000").unwrap();
        if manual {
            assert_eq!(receive(), "offered");
        }
        if attempt == 0 {
            assert_eq!(receive(), "delivered");
        }
        assert_eq!(receive(), "complete");
    }
    receiver.join().unwrap();
    let cache = path.join("thumbnails");
    let cached = fs::read_dir(&cache)
        .unwrap()
        .collect::<io::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(cached.len(), 1);
    let preview = cached[0].path();
    assert_eq!(fs::read(&preview).unwrap(), thumbnail);
    fs::remove_file(preview).unwrap();
    fs::remove_dir(cache).unwrap();
    let entries = fs::read_dir(&path)
        .unwrap()
        .collect::<io::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(entries.len(), 1);
    fs::remove_file(entries[0].path()).unwrap();
    fs::remove_dir(path).unwrap();
}
