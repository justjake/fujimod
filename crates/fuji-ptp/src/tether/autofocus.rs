//! Fujifilm tether focus commands. See the protocol references in README.md.
use super::{ACTION, Control, DataType, Error, Held, Result, Tether, Transport, Value, read16};
use crate::focus::Cell;
use fujimod_ptp::{Property, PropertyForm, SET_DEVICE_PROP_VALUE};

/// Signed grid position and the camera's current AF size code.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct FocusArea {
    pub cell: Cell,
    pub size: u16,
}

fn malformed() -> Error {
    Error::Protocol("invalid Fujifilm focus area".into())
}

impl FocusArea {
    fn parse(value: &Value) -> Result<Self> {
        let Value::String(text) = value else {
            return Err(malformed());
        };
        let mut fields = text.split(',');
        let mut field = || fields.next().ok_or_else(malformed);
        let horizontal = field()?.parse().map_err(|_| malformed())?;
        let vertical = field()?.parse().map_err(|_| malformed())?;
        let size = field()?.parse().map_err(|_| malformed())?;
        if fields.next().is_some() {
            return Err(malformed());
        }
        Ok(Self {
            cell: Cell {
                horizontal,
                vertical,
            },
            size,
        })
    }
    fn value(self) -> Value {
        Value::String(format!(
            "{},{},{}",
            self.cell.horizontal, self.cell.vertical, self.size
        ))
    }
    fn components(self) -> [i64; 3] {
        [
            self.cell.horizontal.into(),
            self.cell.vertical.into(),
            self.size.into(),
        ]
    }
}

/// A fresh D395 description. The current crop and AF mode affect the bounds.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct FocusAreaDescriptor {
    pub current: FocusArea,
    pub minimum: FocusArea,
    pub maximum: FocusArea,
    pub step: FocusArea,
    pub writable: bool,
}

impl FocusAreaDescriptor {
    fn parse(property: &Property) -> Result<Self> {
        let PropertyForm::Range {
            minimum,
            maximum,
            step,
        } = &property.form
        else {
            return Err(malformed());
        };
        let descriptor = Self {
            current: FocusArea::parse(&property.current)?,
            minimum: FocusArea::parse(minimum)?,
            maximum: FocusArea::parse(maximum)?,
            step: FocusArea::parse(step)?,
            writable: property.writable,
        };
        if !descriptor.contains(descriptor.current) {
            return Err(malformed());
        }
        Ok(descriptor)
    }
    pub fn contains(&self, area: FocusArea) -> bool {
        let (min, max, step, value) = (
            self.minimum.components(),
            self.maximum.components(),
            self.step.components(),
            area.components(),
        );
        (0..3).all(|i| {
            step[i] > 0
                && (min[i]..=max[i]).contains(&value[i])
                && (value[i] - min[i]) % step[i] == 0
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusResult {
    /// The AF status property reported successful focus.
    Locked,
    /// The command completed without positive focus confirmation.
    Unconfirmed,
}

impl<T: Transport> Tether<'_, T> {
    pub async fn focus_area(&mut self) -> Result<FocusAreaDescriptor> {
        self.active()?;
        let property = self.session.property(Control::FocusArea as u16).await?;
        FocusAreaDescriptor::parse(&property)
    }

    /// Re-read all three bounds before changing the AF area. This vendor
    /// string range cannot be checked as a standard numeric PTP range.
    pub async fn set_focus_area(&mut self, area: FocusArea) -> Result<()> {
        let descriptor = self.focus_area().await?;
        if !descriptor.writable || !descriptor.contains(area) {
            return Err(Error::Protocol("unavailable focus area".into()));
        }
        if descriptor.current != area {
            self.session
                .call(
                    SET_DEVICE_PROP_VALUE,
                    &[Control::FocusArea as u32],
                    Some(&area.value().encode()?),
                )
                .await?;
            let actual = self
                .session
                .value(Control::FocusArea as u16, DataType::String)
                .await?;
            if FocusArea::parse(&actual)? != area {
                return Err(Error::Protocol("focus area did not verify".into()));
            }
        }
        Ok(())
    }

    /// Run a single AF cycle without exposing a frame. Only use gesture pairs
    /// advertised by the connected camera, including the matching unlock.
    pub async fn autofocus(&mut self) -> Result<FocusResult> {
        self.active()?;
        if self.held != Held::None {
            return Err(Error::Protocol("a button is already held".into()));
        }
        let model = self.session.device_info().await?.model;
        let x_pro2 = model.trim() == "X-Pro2";
        let mode = read16(self.session, Control::FocusMode).await?;
        let (start, stop) = match mode {
            1 => (0xa000, 6),
            0x8001 | 0x8002 if x_pro2 => (0x9100, 1),
            0x8001 | 0x8002 if !model.trim().is_empty() => (0x9300, 5),
            _ => {
                return Err(Error::Protocol(
                    "unrecognized autofocus mode or model".into(),
                ));
            }
        };
        let actions = self.session.property(ACTION as u16).await?;
        if !matches!(actions.form, PropertyForm::Enumeration(_))
            || ![start, stop]
                .iter()
                .all(|v| actions.accepts(&Value::U16(*v)))
        {
            return Err(Error::Protocol("autofocus gesture pair unavailable".into()));
        }
        self.start(Held::Autofocus(stop), start).await?;
        let status = if x_pro2 {
            Ok(FocusResult::Unconfirmed)
        } else {
            self.wait_focus().await
        };
        match (status, self.let_go().await) {
            (Err(cause), Err(cleanup)) => Err(Error::Protocol(format!(
                "{cause}. Autofocus release also failed: {cleanup}"
            ))),
            (Err(error), _) | (_, Err(error)) => Err(error),
            (Ok(result), Ok(())) => Ok(result),
        }
    }
}
