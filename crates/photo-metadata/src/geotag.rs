use crate::{
    CaptureTime, Error, Result, Track, read, write_heif_gps, write_jpeg_gps, write_raf_gps,
    write_tiff_gps,
};
#[derive(Debug, Clone, Copy, Default)]
pub struct GeotagOptions {
    /// Overrides DateTimeOriginal, for example when the image lacks EXIF.
    pub capture_time: Option<CaptureTime>,
    pub fallback_utc_offset_seconds: Option<i32>,
    /// Added to camera time; negative corrects a clock running fast.
    pub clock_correction_seconds: i64,
    /// Largest interpolation interval accepted, in seconds. Zero permits exact points.
    pub max_gap_seconds: u64,
    pub overwrite_existing: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    AlreadyTagged,
    MissingCaptureTime,
    MissingUtcOffset,
    NoTrackMatch,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeotagOutcome {
    Written(Vec<u8>),
    Skipped(SkipReason),
}
impl Track {
    /// Match capture time to the track, rewrite a supported container, then
    /// validate GPS and unchanged EXIF/MakerNote fields before returning bytes.
    pub fn geotag(&self, bytes: &[u8], options: GeotagOptions) -> Result<GeotagOutcome> {
        self.geotag_with_fallback(bytes, options, None)
    }
    /// Use a per-image fallback only when there is no explicit override and
    /// DateTimeOriginal is absent. Invalid metadata still returns an error.
    pub fn geotag_with_fallback(
        &self,
        bytes: &[u8],
        options: GeotagOptions,
        fallback: Option<CaptureTime>,
    ) -> Result<GeotagOutcome> {
        let original = match read(bytes) {
            Ok(m) => Some(m),
            Err(Error::MissingExif) if bytes.starts_with(&[255, 216]) => None,
            Err(e) => return Err(e),
        };
        if !options.overwrite_existing
            && original
                .as_ref()
                .is_some_and(|m| m.gps.contains_key(&2) || m.gps.contains_key(&4))
        {
            return Ok(GeotagOutcome::Skipped(SkipReason::AlreadyTagged));
        }
        let time = match options.capture_time {
            Some(t) => Some(t),
            None => original
                .as_ref()
                .map(|m| m.capture_time())
                .transpose()?
                .flatten()
                .or(fallback),
        };
        let Some(time) = time else {
            return Ok(GeotagOutcome::Skipped(SkipReason::MissingCaptureTime));
        };
        if time.utc_offset_seconds.is_none() && options.fallback_utc_offset_seconds.is_none() {
            return Ok(GeotagOutcome::Skipped(SkipReason::MissingUtcOffset));
        }
        let seconds = time.utc_seconds(
            options.fallback_utc_offset_seconds,
            options.clock_correction_seconds,
        )?;
        let Some(location) = self.interpolate_at(seconds, time.nanosecond, options.max_gap_seconds)
        else {
            return Ok(GeotagOutcome::Skipped(SkipReason::NoTrackMatch));
        };
        let out = if bytes.starts_with(&[255, 216]) {
            write_jpeg_gps(bytes, location)?
        } else if bytes.starts_with(b"FUJIFILMCCD-RAW ") {
            write_raf_gps(bytes, location)?
        } else if bytes.starts_with(b"II") || bytes.starts_with(b"MM") {
            write_tiff_gps(bytes, location)?
        } else {
            write_heif_gps(bytes, location)?
        };
        let checked = read(&out)?;
        let actual = checked
            .location()?
            .ok_or(Error::Invalid("written GPS missing"))?;
        if (actual.latitude - location.latitude).abs() > 1e-8
            || (actual.longitude - location.longitude).abs() > 1e-8
            || match (actual.altitude_meters, location.altitude_meters) {
                (Some(a), Some(b)) => (a - b).abs() > 0.001,
                (None, None) => false,
                _ => true,
            }
        {
            return Err(Error::Invalid("written GPS differs"));
        }
        if let Some(old) = original
            && (old.exif != checked.exif
                || old.recipe != checked.recipe
                || old
                    .image
                    .iter()
                    .any(|(tag, f)| *tag != 0x8825 && checked.image.get(tag) != Some(f))
                || old
                    .gps
                    .iter()
                    .any(|(tag, f)| *tag > 6 && checked.gps.get(tag) != Some(f)))
        {
            return Err(Error::Invalid("metadata changed during geotagging"));
        }
        Ok(GeotagOutcome::Written(out))
    }
}
