//! Accept one camera trial on loopback. The test key stays out of argv and logs.
//! cargo run --locked --example idle_probe -- KEY_FILE [PORT]
use std::{
    env, fs,
    net::{Ipv4Addr, TcpListener},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let file = args.next().ok_or("Usage: idle_probe KEY_FILE [PORT]")?;
    let port = args
        .next()
        .map(|s| s.to_string_lossy().parse::<u16>())
        .transpose()?
        .unwrap_or(55743);
    let key = fs::read(file)?;
    if args.next().is_some() || !matches!(key.len(), 32 | 36) || key[..32] == [0; 32] {
        return Err("Expected a 32-byte test key or 36-byte pairing file and optional port".into());
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    println!("Listening on {}", listener.local_addr()?);
    let (stream, _) = listener.accept()?;
    fujimod_companion::idle_probe_once(stream, key[..32].try_into()?, |event, fields| {
        println!("{event} {fields:?}");
    })
}
