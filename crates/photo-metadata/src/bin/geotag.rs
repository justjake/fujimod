//! A small file-oriented caller of the metadata library. Output is create-new.
use fujimod_photo_metadata::{GeotagOptions, GeotagOutcome, Track};
use std::{
    fs::{self, OpenOptions},
    io::Write,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if !(5..=6).contains(&args.len()) || args.get(5).is_some_and(|s| s != "--overwrite-gps") {
        return Err("usage: geotag TRACK.gpx INPUT OUTPUT UTC_OFFSET_SECONDS CLOCK_CORRECTION_SECONDS [--overwrite-gps]".into());
    }
    let track = Track::from_gpx(&fs::read(&args[0])?)?;
    let bytes = fs::read(&args[1])?;
    let options = GeotagOptions {
        fallback_utc_offset_seconds: Some(args[3].parse()?),
        clock_correction_seconds: args[4].parse()?,
        max_gap_seconds: 300,
        overwrite_existing: args.len() == 6,
        ..Default::default()
    };
    match track.geotag(&bytes, options)? {
        GeotagOutcome::Skipped(reason) => println!("Skipped: {reason:?}"),
        GeotagOutcome::Written(bytes) => {
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&args[2])?;
            out.write_all(&bytes)?;
            out.sync_all()?;
            println!("Wrote {} bytes", bytes.len());
        }
    }
    Ok(())
}
