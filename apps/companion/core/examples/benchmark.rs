#[cfg(target_os = "macos")]
mod peer {
    // One loopback connection. Pass a raw test key or a 36-byte RECEIVE.BIN.
    use std::{
        env, fs,
        net::{Ipv4Addr, TcpListener},
    };

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        let mut args = env::args_os().skip(1);
        let file = args.next().ok_or("Usage: benchmark KEY_FILE [PORT]")?;
        let port = args
            .next()
            .map(|s| s.to_string_lossy().parse::<u16>())
            .transpose()?
            .unwrap_or(55743);
        let key = fs::read(file)?;
        if args.next().is_some() || !matches!(key.len(), 32 | 36) || key[..32] == [0; 32] {
            return Err(
                "Expected a 32-byte test key or 36-byte pairing file and optional port".into(),
            );
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        println!("Listening on {}", listener.local_addr()?);
        let (stream, _) = listener.accept()?;
        let (bytes, time) = fujimod_companion::benchmark_once(stream, key[..32].try_into()?)?;
        println!(
            "BENCHMARK_DONE bytes={bytes} elapsedUs={} KB/s={}",
            time.as_micros(),
            u128::from(bytes) * 1000 / time.as_micros().max(1)
        );
        Ok(())
    }
}
#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    peer::run()
}
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("The benchmark peer requires macOS");
    std::process::exit(1);
}
