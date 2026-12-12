//! Bounded, dependency-free stellar focus measurements on linear luminance.
//! See STAR_FOCUS.md for sampling, confidence and source limitations.

pub const MAX_ROI_PIXELS: usize = 262_144;
#[derive(Debug, Clone, Copy)]
pub struct Plane<'a> {
    pub samples: &'a [f32],
    pub width: usize,
    pub height: usize,
    /// Samples between rows, including any padding.
    pub stride: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Roi {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub detection_sigma: f64,
    /// In the caller's linear luminance units.
    pub min_peak_above_background: f64,
    /// Samples at or above this value reject the detected source.
    pub saturation: f64,
    pub min_pixels: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            detection_sigma: 5.0,
            min_peak_above_background: 1e-6,
            saturation: 1.0,
            min_pixels: 3,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Diagnostic {
    InvalidPlane,
    InvalidRoi,
    InvalidOptions,
    NonFiniteOrNegative,
    NoStar,
    TooSmall,
    Clipped,
    Saturated,
    MultipleSources,
    LowConfidence,
}
impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Diagnostic {}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measurement {
    pub half_flux_diameter: f64,
    /// Pixel-center coordinates in the full plane, with the first pixel at 0,0.
    pub centroid: (f64, f64),
    pub background: f64,
    /// Border median absolute deviation scaled by 1.4826.
    pub noise: f64,
    pub flux: f64,
    pub pixels: usize,
    /// Heuristic peak-to-noise score, not a probability or uncertainty interval.
    pub confidence: f64,
}
fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    }
}

/// Measure one isolated star in a selected ROI, capped at MAX_ROI_PIXELS.
/// Only ROI samples are examined; padding and unrelated pixels are ignored.
/// Flux below max(5-sigma by default, 1% of peak) is excluded. Use the same
/// ROI, exposure, sampling and options throughout a sweep. No image decoding,
/// gamma correction, lens movement or camera I/O is performed.
pub fn measure(plane: Plane<'_>, roi: Roi, options: Options) -> Result<Measurement, Diagnostic> {
    if plane.width == 0
        || plane.height == 0
        || plane.stride < plane.width
        || (plane.height - 1)
            .checked_mul(plane.stride)
            .and_then(|v| v.checked_add(plane.width))
            .is_none_or(|n| n > plane.samples.len())
    {
        return Err(Diagnostic::InvalidPlane);
    }
    let count = roi
        .width
        .checked_mul(roi.height)
        .ok_or(Diagnostic::InvalidRoi)?;
    if roi.width < 5
        || roi.height < 5
        || count > MAX_ROI_PIXELS
        || roi.x.checked_add(roi.width).is_none_or(|v| v > plane.width)
        || roi
            .y
            .checked_add(roi.height)
            .is_none_or(|v| v > plane.height)
    {
        return Err(Diagnostic::InvalidRoi);
    }
    if !options.detection_sigma.is_finite()
        || options.detection_sigma <= 0.0
        || !options.min_peak_above_background.is_finite()
        || options.min_peak_above_background <= 0.0
        || !options.saturation.is_finite()
        || options.saturation <= 0.0
        || options.min_pixels < 2
        || options.min_pixels > count
    {
        return Err(Diagnostic::InvalidOptions);
    }
    let mut values = Vec::with_capacity(count);
    let mut border = Vec::new();
    for y in 0..roi.height {
        for x in 0..roi.width {
            let value = f64::from(plane.samples[(roi.y + y) * plane.stride + roi.x + x]);
            if !value.is_finite() || value < 0.0 {
                return Err(Diagnostic::NonFiniteOrNegative);
            }
            values.push(value);
            if x == 0 || y == 0 || x + 1 == roi.width || y + 1 == roi.height {
                border.push(value);
            }
        }
    }
    let background = median(&mut border);
    for v in &mut border {
        *v = (*v - background).abs();
    }
    let noise = median(&mut border) * 1.4826;
    let peak_index = (0..count)
        .max_by(|a, b| values[*a].total_cmp(&values[*b]))
        .unwrap();
    let peak = values[peak_index] - background;
    let floor = (options.detection_sigma * noise).max(options.min_peak_above_background);
    if peak <= floor {
        return Err(Diagnostic::NoStar);
    }
    let threshold = floor.max(peak * 0.01);
    let mut visited = vec![false; count];
    let mut source = vec![peak_index];
    visited[peak_index] = true;
    let mut cursor = 0;
    while cursor < source.len() {
        let index = source[cursor];
        cursor += 1;
        let x = index % roi.width;
        let y = index / roi.width;
        if x == 0 || y == 0 || x + 1 == roi.width || y + 1 == roi.height {
            return Err(Diagnostic::Clipped);
        }
        if values[index] >= options.saturation {
            return Err(Diagnostic::Saturated);
        }
        for dy in -1isize..=1 {
            for dx in -1isize..=1 {
                let neighbor = (y as isize + dy) as usize * roi.width + (x as isize + dx) as usize;
                if !visited[neighbor] && values[neighbor] - background > threshold {
                    visited[neighbor] = true;
                    source.push(neighbor);
                }
            }
        }
    }
    if source.len() < options.min_pixels {
        return Err(Diagnostic::TooSmall);
    }
    // A separate bright source makes this selected ROI ambiguous. Very faint
    // noise peaks do not disqualify an otherwise isolated source.
    if values
        .iter()
        .enumerate()
        .any(|(i, v)| !visited[i] && *v - background > floor.max(peak * 0.25))
    {
        return Err(Diagnostic::MultipleSources);
    }
    let mut flux = 0.0;
    let mut cx = 0.0;
    let mut cy = 0.0;
    for &i in &source {
        let weight = values[i] - background;
        flux += weight;
        cx += (i % roi.width) as f64 * weight;
        cy += (i / roi.width) as f64 * weight;
    }
    cx /= flux;
    cy /= flux;
    let mut radial: Vec<_> = source
        .iter()
        .map(|&i| {
            let dx = (i % roi.width) as f64 - cx;
            let dy = (i / roi.width) as f64 - cy;
            // Finite pixel area: a pixel's second radial moment is 1/6 px².
            (
                (dx * dx + dy * dy + 1.0 / 6.0).sqrt(),
                values[i] - background,
            )
        })
        .collect();
    radial.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut accumulated = 0.0;
    let mut previous = 0.0;
    let mut radius = 0.0;
    for (r, weight) in radial {
        if accumulated + weight >= flux / 2.0 {
            radius = previous + (r - previous) * (flux / 2.0 - accumulated) / weight;
            break;
        }
        accumulated += weight;
        previous = r;
    }
    let confidence = peak / (peak + floor);
    Ok(Measurement {
        half_flux_diameter: 2.0 * radius,
        centroid: (cx + roi.x as f64, cy + roi.y as f64),
        background,
        noise,
        flux,
        pixels: source.len(),
        confidence,
    })
}

/// Best measured sample, never an interpolated or extrapolated lens position.
#[derive(Debug, Clone)]
pub struct Best<P> {
    pub position: P,
    pub measurement: Measurement,
}
#[derive(Debug, Clone)]
pub struct Sweep<P> {
    pub best: Option<Best<P>>,
    pub accepted: usize,
    pub rejected: usize,
    pub last_diagnostic: Option<Diagnostic>,
    minimum_confidence: f64,
}
impl<P> Sweep<P> {
    pub fn new(minimum_confidence: f64) -> Result<Self, Diagnostic> {
        if !minimum_confidence.is_finite() || !(0.0..=1.0).contains(&minimum_confidence) {
            return Err(Diagnostic::InvalidOptions);
        }
        Ok(Self {
            best: None,
            accepted: 0,
            rejected: 0,
            last_diagnostic: None,
            minimum_confidence,
        })
    }
    /// Returns true only when this valid sample strictly improves the best HFD.
    /// Equal measurements preserve the earlier position. Invalid frames remain
    /// diagnostics and can never replace a valid best sample.
    pub fn observe(&mut self, position: P, result: Result<Measurement, Diagnostic>) -> bool {
        let measurement = match result {
            Ok(m)
                if m.half_flux_diameter.is_finite()
                    && m.half_flux_diameter > 0.0
                    && m.confidence.is_finite()
                    && (self.minimum_confidence..=1.0).contains(&m.confidence) =>
            {
                m
            }
            result => {
                self.rejected = self.rejected.saturating_add(1);
                self.last_diagnostic = Some(result.err().unwrap_or(Diagnostic::LowConfidence));
                return false;
            }
        };
        self.accepted = self.accepted.saturating_add(1);
        self.last_diagnostic = None;
        if self
            .best
            .as_ref()
            .is_none_or(|best| measurement.half_flux_diameter < best.measurement.half_flux_diameter)
        {
            self.best = Some(Best {
                position,
                measurement,
            });
            true
        } else {
            false
        }
    }
}
