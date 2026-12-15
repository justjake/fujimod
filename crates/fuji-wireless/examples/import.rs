//! Durable PC AUTO SAVE caller. See examples/README.md for usage and recovery.
use fujimod_fuji_wireless::{
    Client, Error, PTP_PORT, connect,
    discovery::{Purpose, listener::Listener},
    import,
    storage::{Disk, Tagging},
};
use fujimod_photo_metadata::{GeotagOptions, Track};
use futures_lite::io::AssertAsync;
use std::{
    fs,
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    const NAME: &str = "FUJIMOD";
    if args == ["--register"] {
        let camera = Listener::bind(Purpose::Register, NAME)?
            .wait(Duration::from_secs(600), || false)?
            .offer
            .camera;
        eprintln!("Answered registration from {camera} as {NAME}");
        return Ok(());
    }
    if (args.len() != 2 && args.len() != 5) || args[0] == "--register" {
        return Err("usage: import --register | (HOST:PORT | --listen) DIRECTORY [TRACK.gpx UTC_OFFSET_SECONDS CLOCK_CORRECTION_SECONDS]".into());
    }
    let (track, options) = if args.len() == 5 {
        (
            Some(Track::from_gpx(&fs::read(&args[2])?)?),
            GeotagOptions {
                fallback_utc_offset_seconds: Some(args[3].parse()?),
                clock_correction_seconds: args[4].parse()?,
                max_gap_seconds: 300,
                ..Default::default()
            },
        )
    } else {
        (None, GeotagOptions::default())
    };
    let mut disk = Disk::open(&args[1])?.on_published(|publication, tagging| {
        if !matches!(tagging, Tagging::Disabled | Tagging::Written) {
            eprintln!("{} GPS {tagging:?}", publication.path.display());
        }
    });
    if let Some(track) = track {
        disk = disk.with_geotagging(track, options, 256 * 1024 * 1024);
    }
    let addresses: Vec<_> = if args[0] == "--listen" {
        vec![
            (
                Listener::bind(Purpose::Import, NAME)?
                    .wait(Duration::from_secs(600), || false)?
                    .offer
                    .camera,
                PTP_PORT,
            )
                .into(),
        ]
    } else {
        args[0].to_socket_addrs()?.collect()
    };
    if addresses.is_empty() {
        return Err("no socket addresses".into());
    }
    let started = Instant::now();
    let stream = loop {
        let mut connected = None;
        for address in &addresses {
            if let Ok(s) = TcpStream::connect_timeout(address, Duration::from_secs(3)) {
                connected = Some(s);
                break;
            }
        }
        if let Some(s) = connected {
            break s;
        }
        if started.elapsed() > Duration::from_secs(600) {
            return Err("camera connection timed out".into());
        }
        std::thread::sleep(Duration::from_secs(1));
    };
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    futures_lite::future::block_on(async {
        let client = Client {
            name: NAME.into(),
            guid: *b"fujimod-import-1",
        };
        let (session, camera) = connect(AssertAsync::new(stream), &client).await?;
        let camera_id = camera.name;
        let result = import::receive(session, &camera_id, &mut disk, |p| {
            eprint!(
                "\rSaved {}/{}; {} / {} bytes",
                p.saved, p.total, p.bytes, p.size
            );
            true
        })
        .await?;
        eprintln!("\nImported {} photos", result.saved);
        Ok::<_, Error>(())
    })?;
    Ok(())
}
