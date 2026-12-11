//! Accept a PC AUTO SAVE import from a camera at HOST:PORT and save its photos
//! to DIRECTORY. Retries the connection until the camera listens.
//!
//! `cargo run -p fujimod-fuji-wireless --example import -- HOST:PORT DIRECTORY`
use fujimod_fuji_wireless::{Client, begin_import, connect, download, object_handles, object_info};
use futures_lite::io::AssertAsync;
use std::net::TcpStream;
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(address), Some(directory)) = (args.next(), args.next()) else {
        return Err("usage: import HOST:PORT DIRECTORY".into());
    };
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
        eprintln!("connected to {}", camera.name);
        begin_import(&mut session).await?;
        for handle in object_handles(&mut session).await? {
            let info = object_info(&mut session, handle).await?;
            let bytes = download(&mut session, handle).await?;
            eprintln!("{} {} bytes", info.filename, bytes.len());
            std::fs::write(std::path::Path::new(&directory).join(&info.filename), bytes)?;
        }
        Ok(())
    })
}
