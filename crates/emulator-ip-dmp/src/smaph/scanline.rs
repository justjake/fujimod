//! Coverage on the DMP's eighth-pixel grid.
//! Fill crossings and stroke distances use integer arithmetic so CPU and GPU
//! paths classify shared and collinear sample points identically.

use std::collections::HashMap;
use std::sync::Arc;

pub(super) type Point = [f64; 2];
type GridPoint = [i32; 2];
pub(super) type Edge = [i32; 4];

/// Quantized path edges and raster state shared by CPU and GPU coverage.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct CoverageInput {
    pub bounds: [usize; 4],
    pub samples: u32,
    pub edges: Vec<Edge>,
    pub stroke_radius: Option<i32>,
    pub nonzero: bool,
}

const GRID_SCALE: f64 = 8.0;
const MAX_GRID_COORDINATE: i32 = 16_383;

pub(super) fn grid_coordinate(value: f64) -> i32 {
    if !value.is_finite() {
        return 0;
    }
    (value * GRID_SCALE).round().clamp(
        -f64::from(MAX_GRID_COORDINATE),
        f64::from(MAX_GRID_COORDINATE),
    ) as i32
}

pub(super) fn sample_grid(pixel: usize, index: u32, samples: u32) -> i64 {
    let numerator = (u64::from(index) * 2 + 1) * 4;
    let offset = (numerator + u64::from(samples) / 2) / u64::from(samples);
    pixel as i64 * 8 + offset as i64
}

impl CoverageInput {
    pub(super) fn new(
        contours: &[Vec<Point>],
        bounds: [usize; 4],
        samples: u32,
        stroke: Option<f64>,
        nonzero: bool,
    ) -> Self {
        let grid_contours: Vec<Vec<GridPoint>> = contours
            .iter()
            .map(|points| {
                points
                    .iter()
                    .map(|point| [grid_coordinate(point[0]), grid_coordinate(point[1])])
                    .collect()
            })
            .collect();
        let mut edges = Vec::new();
        if stroke.is_some() {
            for points in &grid_contours {
                edges.extend(
                    points
                        .windows(2)
                        .map(|pair| [pair[0][0], pair[0][1], pair[1][0], pair[1][1]]),
                );
            }
        } else {
            for points in grid_contours.iter().filter(|points| points.len() >= 3) {
                edges.extend((0..points.len()).map(|index| {
                    let a = points[index];
                    let b = points[(index + 1) % points.len()];
                    [a[0], a[1], b[0], b[1]]
                }));
            }
        }
        let bounds = if bounds[0] >= bounds[1] || bounds[2] >= bounds[3] {
            [0; 4]
        } else {
            bounds
        };
        Self {
            bounds,
            samples,
            edges,
            stroke_radius: stroke.map(grid_coordinate),
            nonzero,
        }
    }

    pub(super) fn output_len(&self) -> Result<usize, String> {
        self.bounds[1]
            .saturating_sub(self.bounds[0])
            .checked_mul(self.bounds[3].saturating_sub(self.bounds[2]))
            .ok_or_else(|| "SMAPH coverage extent overflow".into())
    }
}

const COVERAGE_CACHE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub(super) struct CoverageCache {
    images: HashMap<CoverageInput, Arc<[u32]>, std::hash::BuildHasherDefault<FxHasher>>,
    bytes: usize,
}

/// The rustc Fx hash. Keys are local geometry, so SipHash's
/// flood resistance buys nothing and its cost showed in window profiles.
#[derive(Default)]
struct FxHasher(u64);

impl std::hash::Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.write_u64(u64::from_le_bytes(chunk.try_into().unwrap()));
        }
        for &byte in chunks.remainder() {
            self.write_u64(u64::from(byte));
        }
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }
    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}

impl CoverageCache {
    pub(super) fn image(&mut self, input: &CoverageInput) -> Arc<[u32]> {
        if let Some(image) = self.images.get(input) {
            return image.clone();
        }
        let image: Arc<[u32]> = coverage_image(input).into();
        let bytes = std::mem::size_of::<(CoverageInput, Arc<[u32]>)>()
            + std::mem::size_of_val(input.edges.as_slice())
            + std::mem::size_of_val(&*image);
        if bytes <= COVERAGE_CACHE_BYTES {
            if self.bytes + bytes > COVERAGE_CACHE_BYTES {
                self.images.clear();
                self.bytes = 0;
            }
            self.bytes += bytes;
            self.images.insert(input.clone(), image.clone());
        }
        image
    }
}

fn stroke_covers(point: [i64; 2], a: GridPoint, b: GridPoint, radius: i32) -> bool {
    if radius < 0 {
        return false;
    }
    let dx = i64::from(b[0]) - i64::from(a[0]);
    let dy = i64::from(b[1]) - i64::from(a[1]);
    let qx = point[0] - i64::from(a[0]);
    let qy = point[1] - i64::from(a[1]);
    let length_squared = dx * dx + dy * dy;
    let radius_squared = i128::from(radius) * i128::from(radius);
    if length_squared == 0 {
        return i128::from(qx) * i128::from(qx) + i128::from(qy) * i128::from(qy) <= radius_squared;
    }

    let projection = qx * dx + qy * dy;
    if projection <= 0 {
        return i128::from(qx) * i128::from(qx) + i128::from(qy) * i128::from(qy) <= radius_squared;
    }
    if projection >= length_squared {
        let ex = point[0] - i64::from(b[0]);
        let ey = point[1] - i64::from(b[1]);
        return i128::from(ex) * i128::from(ex) + i128::from(ey) * i128::from(ey) <= radius_squared;
    }

    let cross = i128::from(dx) * i128::from(qy) - i128::from(dy) * i128::from(qx);
    cross * cross <= radius_squared * i128::from(length_squared)
}

fn add_sample_span(out: &mut [u32], samples: usize, start: usize, end: usize) {
    let first = start / samples;
    let last = (end - 1) / samples;
    if first == last {
        out[first] += (end - start) as u32;
        return;
    }
    out[first] += (samples - start % samples) as u32;
    for covered in &mut out[first + 1..last] {
        *covered += samples as u32;
    }
    out[last] += ((end - 1) % samples + 1) as u32;
}

#[cfg(test)]
pub(super) fn coverage(
    contours: &[Vec<Point>],
    x0: usize,
    x1: usize,
    y: usize,
    samples: u32,
    stroke: Option<f64>,
    nonzero: bool,
) -> Vec<u32> {
    let input = CoverageInput::new(
        contours,
        [x0, x1, y, y.saturating_add(1)],
        samples,
        stroke,
        nonzero,
    );
    coverage_row(&input, y)
}

pub(super) fn coverage_image(input: &CoverageInput) -> Vec<u32> {
    let [_, _, y0, y1] = input.bounds;
    if let Some(radius) = input.stroke_radius
        && input.samples != 0
    {
        return stroke_rows(input, radius, y0, y1);
    }
    let mut output = Vec::with_capacity(input.output_len().unwrap_or(0));
    for y in y0..y1 {
        output.extend(coverage_row(input, y));
    }
    output
}

/// Stroke coverage of rows `first..end` inside the bounds. A sample farther
/// than the radius from an edge's widened extent is farther than the radius
/// from the edge, so each edge tests only the sample rows and columns inside
/// that extent.
fn stroke_rows(input: &CoverageInput, radius: i32, first: usize, end: usize) -> Vec<u32> {
    let [x0, x1, _, _] = input.bounds;
    let samples = input.samples;
    let samples_per_pixel = samples as usize;
    let width = x1.saturating_sub(x0);
    let sample_columns = width * samples_per_pixel;
    let sample_rows = end.saturating_sub(first) * samples_per_pixel;
    // Sample coordinates rise with the column and row index.
    let column_x = |column: usize| {
        sample_grid(
            x0 + column / samples_per_pixel,
            (column % samples_per_pixel) as u32,
            samples,
        )
    };
    let row_y = |row: usize| {
        sample_grid(
            first + row / samples_per_pixel,
            (row % samples_per_pixel) as u32,
            samples,
        )
    };
    let at_or_after = |count: usize, value: i64, coordinate: &dyn Fn(usize) -> i64| {
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            if coordinate(middle) < value {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    };
    // Each edge's sample-row and sample-column spans, bucketed by row.
    let mut spans = Vec::new();
    let mut row_counts = vec![0usize; sample_rows + 1];
    for edge in &input.edges {
        let widened = i64::from(radius);
        let left = i64::from(edge[0].min(edge[2])) - widened;
        let right = i64::from(edge[0].max(edge[2])) + widened;
        let top = i64::from(edge[1].min(edge[3])) - widened;
        let bottom = i64::from(edge[1].max(edge[3])) + widened;
        let rows =
            at_or_after(sample_rows, top, &row_y)..at_or_after(sample_rows, bottom + 1, &row_y);
        let columns = at_or_after(sample_columns, left, &column_x)
            ..at_or_after(sample_columns, right + 1, &column_x);
        if rows.is_empty() || columns.is_empty() {
            continue;
        }
        for row in rows.clone() {
            row_counts[row + 1] += 1;
        }
        spans.push((rows, columns, *edge));
    }
    for row in 0..sample_rows {
        row_counts[row + 1] += row_counts[row];
    }
    let mut next = row_counts.clone();
    let mut by_row = vec![0usize; row_counts[sample_rows]];
    for (index, (rows, _, _)) in spans.iter().enumerate() {
        for row in rows.clone() {
            by_row[next[row]] = index;
            next[row] += 1;
        }
    }
    let mut out = vec![0; end.saturating_sub(first) * width];
    let mut covered = vec![false; sample_columns];
    for row in 0..sample_rows {
        let py = row_y(row);
        covered.fill(false);
        for &index in &by_row[row_counts[row]..row_counts[row + 1]] {
            let (_, columns, edge) = &spans[index];
            for column in columns.clone() {
                if !covered[column]
                    && stroke_covers(
                        [column_x(column), py],
                        [edge[0], edge[1]],
                        [edge[2], edge[3]],
                        radius,
                    )
                {
                    covered[column] = true;
                }
            }
        }
        let pixels = &mut out[row / samples_per_pixel * width..][..width];
        for (column, covered) in covered.iter().enumerate() {
            pixels[column / samples_per_pixel] += u32::from(*covered);
        }
    }
    out
}

pub(super) fn coverage_row(input: &CoverageInput, y: usize) -> Vec<u32> {
    let [x0, x1, y0, y1] = input.bounds;
    let mut out = vec![0; x1.saturating_sub(x0)];
    if y < y0 || y >= y1 {
        return out;
    }
    let samples = input.samples;
    if samples == 0 {
        return out;
    }

    if let Some(radius) = input.stroke_radius {
        return stroke_rows(input, radius, y, y + 1);
    }

    // The supported fill grids have evenly spaced sample centers.
    let step = match samples {
        1 => 8,
        2 => 4,
        4 => 2,
        _ => unreachable!("SMAPH fill uses 1, 2 or 4 samples per axis"),
    };
    let first_sample = sample_grid(x0, 0, samples);
    let samples_per_pixel = samples as usize;
    let sample_limit = out.len() * samples_per_pixel;
    for sy in 0..samples {
        let py = sample_grid(y, sy, samples);
        let mut crossings = Vec::<(i64, i64, i32)>::new();
        for edge in &input.edges {
            let ay = i64::from(edge[1]);
            let by = i64::from(edge[3]);
            if (ay <= py && by > py) || (by <= py && ay > py) {
                let dx = i64::from(edge[2]) - i64::from(edge[0]);
                let dy = by - ay;
                let raw_numerator = i64::from(edge[0]) * dy + (py - ay) * dx;
                let denominator = dy.abs();
                let numerator = if dy > 0 {
                    raw_numerator
                } else {
                    -raw_numerator
                };
                crossings.push((numerator, denominator, if dy > 0 { 1 } else { -1 }));
            }
        }
        crossings.sort_unstable_by(|a, b| {
            (i128::from(a.0) * i128::from(b.1)).cmp(&(i128::from(b.0) * i128::from(a.1)))
        });
        let mut winding: i32 = crossings.iter().map(|crossing| crossing.2).sum();
        let mut start = 0;
        for (numerator, denominator, direction) in crossings {
            // Find the first sample at or right of this rational crossing.
            let stride = denominator * step;
            let relative = numerator - first_sample * denominator;
            let end = (relative + stride - 1)
                .div_euclid(stride)
                .clamp(0, sample_limit as i64) as usize;
            let inside = if input.nonzero {
                winding != 0
            } else {
                winding & 1 != 0
            };
            if inside && start < end {
                add_sample_span(&mut out, samples_per_pixel, start, end);
            }
            if end == sample_limit {
                break;
            }
            start = end;
            winding -= direction;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_cache_reuses_only_identical_geometry() {
        let contours = [vec![[1.0, 1.0], [4.0, 1.0], [4.0, 4.0], [1.0, 4.0]]];
        let mut cache = CoverageCache::default();
        let input = CoverageInput::new(&contours, [0, 5, 0, 5], 4, None, true);
        let cached = cache.image(&input);
        assert_eq!(cached.as_ref(), coverage_image(&input));
        assert!(Arc::ptr_eq(&cached, &cache.image(&input.clone())));
        let shifted = CoverageInput::new(&contours, [1, 6, 0, 5], 4, None, true);
        let shifted_image = cache.image(&shifted);
        assert!(!Arc::ptr_eq(&cached, &shifted_image));
        assert_eq!(shifted_image.as_ref(), coverage_image(&shifted));
    }

    fn reference(
        contours: &[Vec<Point>],
        point: [i64; 2],
        stroke: Option<f64>,
        nonzero: bool,
    ) -> bool {
        if let Some(radius) = stroke {
            let radius = grid_coordinate(radius);
            return contours.iter().any(|points| {
                let grid: Vec<GridPoint> = points
                    .iter()
                    .map(|point| [grid_coordinate(point[0]), grid_coordinate(point[1])])
                    .collect();
                grid.windows(2)
                    .any(|edge| stroke_covers(point, edge[0], edge[1], radius))
            });
        }

        let mut winding = 0i32;
        for points in contours {
            let grid: Vec<GridPoint> = points
                .iter()
                .map(|point| [grid_coordinate(point[0]), grid_coordinate(point[1])])
                .collect();
            if grid.len() >= 3 {
                for index in 0..grid.len() {
                    let a = grid[index];
                    let b = grid[(index + 1) % grid.len()];
                    let ay = i64::from(a[1]);
                    let by = i64::from(b[1]);
                    if (ay <= point[1] && by > point[1]) || (by <= point[1] && ay > point[1]) {
                        let dx = i64::from(b[0]) - i64::from(a[0]);
                        let dy = by - ay;
                        let relative = dx * (point[1] - ay) - dy * (point[0] - i64::from(a[0]));
                        if (dy > 0 && relative > 0) || (dy < 0 && relative < 0) {
                            winding += if dy > 0 { 1 } else { -1 };
                        }
                    }
                }
            }
        }
        if nonzero {
            winding != 0
        } else {
            winding & 1 != 0
        }
    }

    fn compare(contours: &[Vec<Point>]) {
        for samples in [1, 2, 4] {
            for stroke in [None, Some(0.0), Some(0.5), Some(2.0)] {
                for nonzero in [false, true] {
                    for y in 0..12 {
                        let got = coverage(contours, 1, 14, y, samples, stroke, nonzero);
                        let want: Vec<u32> = (1..14)
                            .map(|x| {
                                (0..samples)
                                    .flat_map(|sy| (0..samples).map(move |sx| (sy, sx)))
                                    .map(|(sy, sx)| {
                                        u32::from(reference(
                                            contours,
                                            [
                                                sample_grid(x, sx, samples),
                                                sample_grid(y, sy, samples),
                                            ],
                                            stroke,
                                            nonzero,
                                        ))
                                    })
                                    .sum()
                            })
                            .collect();
                        assert_eq!(
                            got, want,
                            "y={y} samples={samples} stroke={stroke:?} nonzero={nonzero}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn holes_shared_vertices_open_paths_and_degenerate_strokes() {
        compare(&[
            vec![[1.5, 1.5], [11.5, 1.5], [11.5, 9.5], [1.5, 9.5]],
            vec![[3.5, 3.5], [8.5, 3.5], [8.5, 7.5], [3.5, 7.5]],
        ]);
        compare(&[
            vec![[2.0, 2.0], [10.0, 10.0], [2.0, 10.0], [10.0, 2.0]],
            vec![[5.0, 5.0], [5.0, 5.0]],
            vec![[0.0, 4.0], [13.0, 4.0]],
        ]);
        compare(&[
            vec![[6.125, 0.125], [6.125, 11.125]],
            vec![[0.125, 6.125], [13.125, 6.125]],
            vec![[6.0, 6.0]],
        ]);
    }

    #[test]
    fn varied_concave_and_intersecting_contours_match_point_law() {
        let mut seed = 123456789u32;
        for _ in 0..24 {
            let mut contours = Vec::new();
            for _ in 0..3 {
                let mut points = Vec::new();
                for _ in 0..8 {
                    let mut point = [0.0; 2];
                    for coordinate in &mut point {
                        seed ^= seed << 13;
                        seed ^= seed >> 17;
                        seed ^= seed << 5;
                        *coordinate = (seed % 128) as f64 / 8.0 - 2.0;
                    }
                    points.push(point);
                }
                contours.push(points);
            }
            compare(&contours);
        }
    }
}
