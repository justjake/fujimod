//! Accept a PC AUTO SAVE import from a camera at HOST:PORT and save its new
//! photos to DIRECTORY. A photo counts as saved when DIRECTORY holds a file of
//! its name and size. Retries the connection until the camera listens.
//!
//! `cargo run -p fujimod-fuji-wireless --example import -- HOST:PORT DIRECTORY`
use fujimod_fuji_wireless::{
    Client, abort, begin_import, connect, download, finish, progress, unsaved,
};
use futures_lite::io::AssertAsync;
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(address), Some(directory)) = (args.next(), args.next()) else {
        return Err("usage: import HOST:PORT DIRECTORY".into());
    };
    let directory = Path::new(&directory);
    let started = Instant::now();
    let stream = loop {
        match TcpStream::connect(&address) {
            Ok(stream) => break stream,
            Err(error) if started.elapsed() < Duration::from_secs(600) => {
                eprintln!("waiting for {address}: {error}");
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(error) => return Err(error.into()),
        }
    };
    let client = Client {
        name: "FUJIMOD".into(),
        guid: *b"fujimod-import-1",
    };
    futures_lite::future::block_on(async {
        let (mut session, camera) = connect(AssertAsync::new(stream), &client).await?;
        let count = begin_import(&mut session).await?;
        eprintln!("{} offers {count} photos", camera.name);
        let photos = unsaved(&mut session, count, |photo| {
            std::fs::metadata(directory.join(&photo.filename))
                .is_ok_and(|file| file.len() == u64::from(photo.size))
        })
        .await?;
        let total = photos.len() as u32;
        progress(&mut session, 0, total).await?;
        for (saved, (handle, info)) in photos.iter().enumerate() {
            let saved = saved as u32;
            let bytes = match download(&mut session, *handle, info).await {
                Ok(bytes) => bytes,
                Err(error) => {
                    abort(session, saved, total).await?;
                    return Err(error.into());
                }
            };
            if let Err(error) = std::fs::write(directory.join(&info.filename), &bytes) {
                abort(session, saved, total).await?;
                return Err(error.into());
            }
            eprintln!("{} {} bytes", info.filename, bytes.len());
            progress(&mut session, saved + 1, total).await?;
        }
        finish(session).await?;
        Ok(())
    })
}
