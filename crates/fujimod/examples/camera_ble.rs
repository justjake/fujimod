//! Observe one Fujifilm advertisement. No connection, registration or writes.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use fujimod::camera::{
        ble_native::{self, Limits, Platform},
        bluetooth::workflow::BlePlatform,
    };
    use std::time::Duration;
    let index = std::env::args()
        .nth(1)
        .map(|s| s.parse::<usize>())
        .transpose()?
        .unwrap_or_default();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let adapters = ble_native::adapters(Duration::from_secs(10)).await?;
            let adapter = adapters
                .into_iter()
                .nth(index)
                .ok_or("adapter unavailable")?;
            let mut platform = Platform::new(adapter, Limits::default())?;
            match platform.next_candidate(Duration::from_secs(15)).await? {
                Some(candidate) => {
                    println!("Fujifilm advertisement {:?}", candidate.advertisement.kind)
                }
                None => println!("No Fujifilm advertisement"),
            }
            Ok(())
        })
}
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn main() {
    eprintln!("Use the app's Bluetooth permission and initialization flow.");
}
