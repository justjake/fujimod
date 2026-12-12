//! Properties for shooting and camera information. Refresh descriptors after
//! changing modes or physical dials. A successful write alone doesn't prove
//! that a camera changed its setting.
use fujimod_ptp::{self as ptp, DeviceInfo, Error, Property, Result, Session, Transport, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum Control {
    Battery = 0x5001,
    ImageSize = 0x5003,
    WhiteBalance = 0x5005,
    FNumber = 0x5007,
    FocalLength = 0x5008,
    FocusMode = 0x500a,
    Metering = 0x500b,
    Flash = 0x500c,
    ExposureTime = 0x500d,
    ExposureProgram = 0x500e,
    Iso = 0x500f,
    Compensation = 0x5010,
    Clock = 0x5011,
    Drive = 0x5013,
    FocusMetering = 0x501c,
    Artist = 0x501e,
    Copyright = 0x501f,
    FilmSimulation = 0xd001,
    ColorTemperature = 0xd017,
    ImageQuality = 0xd018,
    RawCompression = 0xd022,
    FocusGrid = 0xd025,
    Comment = 0xd100,
    UsbMode = 0xd16e,
    ZoomPosition = 0xd170,
    FocusPosition = 0xd171,
    LiveViewQuality = 0xd173,
    LiveViewSize = 0xd174,
    LiveViewExposure = 0xd177,
    LiveViewWhiteBalance = 0xd178,
    ReleaseMode = 0xd201,
    BracketFrames = 0xd202,
    BracketStep = 0xd204,
    Priority = 0xd207,
    AfStatus = 0xd209,
    MediaRecord = 0xd20c,
    FreeBuffer = 0xd20e,
    MediaStatus = 0xd211,
    CopyrightText = 0xd215,
    Aperture = 0xd218,
    ShutterSpeed = 0xd219,
    RemainingShots = 0xd229,
    MovieRemaining = 0xd22a,
    Photographer = 0xd237,
    BatteryLevel = 0xd242,
    ShutterCount = 0xd310,
    FocusPoint = 0xd347,
    ExposurePreview = 0xd359,
    BatteryInfo = 0xd36a,
    GripBatteryInfo = 0xd36b,
    Lens = 0xd36d,
    FocusArea = 0xd395,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Unknown,
    Unsupported,
    Readable,
    Writable,
    Verified,
}

/// A descriptor observed on this connection. Verification applies to the
/// value returned by a specific operation, not all values of that property.
#[derive(Debug, Clone)]
pub struct Observed {
    pub control: Control,
    pub support: Support,
    pub descriptor: Option<Property>,
}
impl Observed {
    pub async fn inspect<T: Transport>(s: &mut Session<T>, control: Control) -> Result<Self> {
        let descriptor = match s.property(control as u16).await {
            Ok(p) => Some(p),
            Err(Error::Response {
                code: ptp::DEVICE_PROP_NOT_SUPPORTED,
                ..
            }) => None,
            Err(e) => return Err(e),
        };
        let support = match &descriptor {
            None => Support::Unsupported,
            Some(p) if p.writable => Support::Writable,
            Some(_) => Support::Readable,
        };
        Ok(Self {
            control,
            support,
            descriptor,
        })
    }
}

/// Query only the selected, advertised controls. Some configurations expose
/// values without a descriptor. Those remain unknown until explicitly probed.
pub async fn inspect<T: Transport>(
    s: &mut Session<T>,
    info: &DeviceInfo,
    controls: &[Control],
) -> Result<Vec<Observed>> {
    let mut out = Vec::with_capacity(controls.len());
    for &control in controls {
        out.push(
            if info.properties.contains(&(control as u16))
                && info.operations.contains(&ptp::GET_DEVICE_PROP_DESC)
            {
                Observed::inspect(s, control).await?
            } else {
                Observed {
                    control,
                    support: Support::Unknown,
                    descriptor: None,
                }
            },
        );
    }
    Ok(out)
}

pub async fn change<T: Transport>(
    s: &mut Session<T>,
    control: Control,
    value: &Value,
) -> Result<Observed> {
    if matches!(control, Control::Priority | Control::UsbMode) {
        return Err(Error::Protocol(
            "connection state is managed by the session".into(),
        ));
    }
    let mut descriptor = s.property(control as u16).await?;
    if descriptor.current != *value {
        s.set_property(&descriptor, value).await?;
        descriptor.current = s.value(descriptor.code, descriptor.data_type).await?;
        if descriptor.current != *value {
            return Err(Error::Protocol(format!(
                "{control:?} read back as {:?}, requested {value:?}",
                descriptor.current
            )));
        }
    }
    Ok(Observed {
        control,
        support: Support::Verified,
        descriptor: Some(descriptor),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsbMode {
    Tether,
    RawConversion,
    Webcam,
    Other(u32),
}
pub async fn usb_mode<T: Transport>(s: &mut Session<T>) -> Result<UsbMode> {
    let data = s
        .call(ptp::GET_DEVICE_PROP_VALUE, &[Control::UsbMode as u32], None)
        .await?
        .data;
    let mode = match data.as_slice() {
        [v] => u32::from(*v),
        [a, b] => u16::from_le_bytes([*a, *b]).into(),
        [a, b, c, d] => u32::from_le_bytes([*a, *b, *c, *d]),
        _ => return Err(Error::Protocol("unexpected USB mode width".into())),
    };
    Ok(match mode {
        5 => UsbMode::Tether,
        6 => UsbMode::RawConversion,
        8 => UsbMode::Webcam,
        v => UsbMode::Other(v),
    })
}

/// Older camera-remote sessions expose relative steps instead of descriptors.
#[derive(Clone, Copy, Debug)]
#[repr(u16)]
pub enum Step {
    Shutter = 0x902c,
    Aperture = 0x902d,
    Compensation = 0x902e,
}
pub async fn step<T: Transport>(s: &mut Session<T>, control: Step, increase: bool) -> Result<()> {
    s.call(control as u16, &[increase.into()], None).await?;
    Ok(())
}
