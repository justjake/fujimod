//! Pure focus-grid geometry; no camera defaults or PTP serialization.
//!
//! Evidence: Junsudo/fuji-ptp-notes, TETHER.md §6, revision
//! 4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c documents GFX100RF sensor-pixel
//! pitch and upward-positive vertical coordinates. All geometry remains caller supplied.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryError {
    InvalidBounds,
    InvalidTransform,
    OutsideFrame,
    OutsideGrid,
    InvalidRegion,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub horizontal: i32,
    pub vertical: i32,
}
/// Rectangle in sensor pixels, or normalized display coordinates when returned
/// by `region_in_frame`. Coordinates describe continuous edges, not pixel indices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl Rect {
    fn valid(self) -> bool {
        [
            self.x,
            self.y,
            self.width,
            self.height,
            self.x + self.width,
            self.y + self.height,
        ]
        .iter()
        .all(|n| n.is_finite())
            && self.width > 0.0
            && self.height > 0.0
    }
}
/// Sensor position of grid (0,0), frame pitch, and vertical direction. Sensor
/// coordinates increase right/down; `vertical_up` inverts the grid's vertical axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SensorTransform {
    pub origin_x: f64,
    pub origin_y: f64,
    pub pitch_x: f64,
    pub pitch_y: f64,
    pub vertical_up: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusGrid {
    min: Cell,
    max: Cell,
    transform: SensorTransform,
}
impl FocusGrid {
    /// Bounds are inclusive and may describe either the full or a cropped grid.
    pub fn new(min: Cell, max: Cell, transform: SensorTransform) -> Result<Self, GeometryError> {
        if min.horizontal > max.horizontal || min.vertical > max.vertical {
            return Err(GeometryError::InvalidBounds);
        }
        if ![
            transform.origin_x,
            transform.origin_y,
            transform.pitch_x,
            transform.pitch_y,
        ]
        .iter()
        .all(|n| n.is_finite())
            || transform.pitch_x <= 0.0
            || transform.pitch_y <= 0.0
        {
            return Err(GeometryError::InvalidTransform);
        }
        let grid = Self {
            min,
            max,
            transform,
        };
        for cell in [min, max] {
            let (x, y) = grid.sensor_position(cell)?;
            if !x.is_finite() || !y.is_finite() {
                return Err(GeometryError::InvalidTransform);
            }
        }
        Ok(grid)
    }
    fn contains(self, cell: Cell) -> bool {
        (self.min.horizontal..=self.max.horizontal).contains(&cell.horizontal)
            && (self.min.vertical..=self.max.vertical).contains(&cell.vertical)
    }
    pub fn sensor_position(self, cell: Cell) -> Result<(f64, f64), GeometryError> {
        if !self.contains(cell) {
            return Err(GeometryError::OutsideGrid);
        }
        let t = self.transform;
        Ok((
            t.origin_x + f64::from(cell.horizontal) * t.pitch_x,
            t.origin_y
                + f64::from(cell.vertical) * t.pitch_y * if t.vertical_up { -1.0 } else { 1.0 },
        ))
    }
    /// Map a normalized point inside the displayed image to its nearest permitted
    /// cell. Ties round away from grid zero; points beyond the grid clamp to its
    /// inclusive bounds. `frame` is the visible sensor crop, excluding UI letterboxing.
    pub fn cell_at(self, x: f64, y: f64, frame: Rect) -> Result<Cell, GeometryError> {
        if !frame.valid() {
            return Err(GeometryError::InvalidTransform);
        }
        if !x.is_finite()
            || !y.is_finite()
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            return Err(GeometryError::OutsideFrame);
        }
        let t = self.transform;
        let h = (frame.x + x * frame.width - t.origin_x) / t.pitch_x;
        let v = (frame.y + y * frame.height - t.origin_y) / t.pitch_y
            * if t.vertical_up { -1.0 } else { 1.0 };
        if !h.is_finite() || !v.is_finite() {
            return Err(GeometryError::InvalidTransform);
        }
        Ok(Cell {
            horizontal: h.round().clamp(
                f64::from(self.min.horizontal),
                f64::from(self.max.horizontal),
            ) as i32,
            vertical: v
                .round()
                .clamp(f64::from(self.min.vertical), f64::from(self.max.vertical))
                as i32,
        })
    }
    /// Map a caller-selected region, measured in frame pitches and centered on
    /// `cell`, to a normalized display rectangle. Clip to the visible sensor
    /// crop; return None when entirely hidden. Region dimensions do not encode
    /// camera size/mode enums, whose meanings must be supplied by the caller.
    pub fn region_in_frame(
        self,
        cell: Cell,
        columns: u32,
        rows: u32,
        frame: Rect,
    ) -> Result<Option<Rect>, GeometryError> {
        if !frame.valid() {
            return Err(GeometryError::InvalidTransform);
        }
        if columns == 0 || rows == 0 {
            return Err(GeometryError::InvalidRegion);
        }
        let (x, y) = self.sensor_position(cell)?;
        let width = f64::from(columns) * self.transform.pitch_x;
        let height = f64::from(rows) * self.transform.pitch_y;
        let region = Rect {
            x: x - width / 2.0,
            y: y - height / 2.0,
            width,
            height,
        };
        if !region.valid() {
            return Err(GeometryError::InvalidRegion);
        }
        let left = region.x.max(frame.x);
        let top = region.y.max(frame.y);
        let right = (region.x + width).min(frame.x + frame.width);
        let bottom = (region.y + height).min(frame.y + frame.height);
        if right <= left || bottom <= top {
            return Ok(None);
        }
        Ok(Some(Rect {
            x: (left - frame.x) / frame.width,
            y: (top - frame.y) / frame.height,
            width: (right - left) / frame.width,
            height: (bottom - top) / frame.height,
        }))
    }
}
