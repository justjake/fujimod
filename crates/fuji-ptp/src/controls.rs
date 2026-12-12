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
    CaptureDelay = 0x5012,
    Drive = 0x5013,
    Sharpness = 0x5015,
    FocusMetering = 0x501c,
    Artist = 0x501e,
    Copyright = 0x501f,
    FilmSimulation = 0xd001,
    DynamicRange = 0xd007,
    ColorMode = 0xd008,
    ColorSpace = 0xd00a,
    WhiteBalanceTune1 = 0xd00b,
    WhiteBalanceTune2 = 0xd00c,
    ColorTemperature = 0xd017,
    ImageQuality = 0xd018,
    LiveViewBrightness = 0xd01a,
    ThroughImageZoom = 0xd01b,
    NoiseReduction = 0xd01c,
    FaceDetection = 0xd020,
    RawCompression = 0xd022,
    GrainEffect = 0xd023,
    EyeAf = 0xd024,
    FocusGrid = 0xd025,
    ManualFocusAssist = 0xd026,
    InterlockAeAf = 0xd027,
    MovieIso = 0xd02b,
    WideDynamicRange = 0xd02e,
    Comment = 0xd100,
    FrameGuideMode = 0xd106,
    AfIlluminator = 0xd112,
    AutoExposureLock = 0xd114,
    FirmwareVersion = 0xd153,
    ShotCount = 0xd154,
    WorldClock = 0xd157,
    UsbMode = 0xd16e,
    CropMode = 0xd16f,
    ZoomPosition = 0xd170,
    FocusPosition = 0xd171,
    LiveViewQuality = 0xd173,
    LiveViewSize = 0xd174,
    LiveViewExposure = 0xd177,
    LiveViewWhiteBalance = 0xd178,
    CropAreaFrame = 0xd17e,
    RawConditionCode = 0xd186,
    RawCompatibilityCode = 0xd187,
    ReleaseMode = 0xd201,
    BracketFrames = 0xd202,
    BracketStep = 0xd204,
    ProgramShift = 0xd205,
    Priority = 0xd207,
    AfStatus = 0xd209,
    MediaRecord = 0xd20c,
    MediaCapacity = 0xd20d,
    FreeBuffer = 0xd20e,
    MediaStatus = 0xd211,
    CopyrightText = 0xd215,
    Aperture = 0xd218,
    ShutterSpeed = 0xd219,
    DeviceError = 0xd21b,
    RemainingShots = 0xd229,
    MovieRemaining = 0xd22a,
    Photographer = 0xd237,
    AspectRatio = 0xd241,
    BatteryLevel = 0xd242,
    ShutterCount = 0xd310,
    HighlightTone = 0xd320,
    ShadowTone = 0xd321,
    LongExposureNoiseReduction = 0xd322,
    FullTimeManualFocus = 0xd323,
    LensStabilizationSwitch = 0xd346,
    FocusPoint = 0xd347,
    InstantAf = 0xd34a,
    PreAf = 0xd34b,
    LensModulationOptimizer = 0xd34d,
    Stabilization = 0xd351,
    SilentMode = 0xd355,
    ExposurePreview = 0xd359,
    FocusCheck = 0xd35e,
    FocusScaleUnit = 0xd35f,
    BatteryInfo = 0xd36a,
    GripBatteryInfo = 0xd36b,
    Lens = 0xd36d,
    LensZoomRange = 0xd38c,
    LensApertures = 0xd38d,
    LensFocalLengths = 0xd38e,
    FocusLimiter = 0xd390,
    FocusArea = 0xd395,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Unknown,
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
                code: ptp::DEVICE_PROP_NOT_SUPPORTED | 0x2002,
                ..
            }) => None,
            Err(e) => return Err(e),
        };
        let support = match &descriptor {
            None => Support::Unknown,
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

/// Result for one advertised property. A refusal or an opaque vendor type
/// does not imply that the rest of the camera's controls are unavailable.
#[derive(Debug, PartialEq, Eq)]
pub enum Descriptor {
    Known(Property),
    Refused(u16),
    /// A vendor descriptor for which the SDK has no reliable decoder.
    Opaque(Vec<u8>),
}

/// Visit each unique advertised property once. Break between transactions by
/// returning false. The visitor owns the descriptor so large catalogs can be
/// processed incrementally. Treat all values as private camera data.
pub async fn visit_descriptors<T: Transport>(
    s: &mut Session<T>,
    info: &DeviceInfo,
    mut visit: impl FnMut(u16, Descriptor) -> bool,
) -> Result<()> {
    if !info.operations.contains(&ptp::GET_DEVICE_PROP_DESC) {
        return Err(Error::Protocol("descriptor discovery unavailable".into()));
    }
    let mut seen = std::collections::BTreeSet::new();
    for &code in &info.properties {
        if !seen.insert(code) {
            continue;
        }
        let entry = match s
            .call(ptp::GET_DEVICE_PROP_DESC, &[code.into()], None)
            .await
        {
            Ok(reply) => {
                if !reply.data.starts_with(&code.to_le_bytes()) {
                    return Err(Error::Protocol("wrong property descriptor".into()));
                }
                match Property::parse(&reply.data) {
                    Ok(p) => Descriptor::Known(p),
                    Err(_) => Descriptor::Opaque(reply.data),
                }
            }
            Err(Error::Response {
                code: reason @ (ptp::DEVICE_PROP_NOT_SUPPORTED | 0x2002),
                ..
            }) => Descriptor::Refused(reason),
            Err(e) => return Err(e),
        };
        if !visit(code, entry) {
            break;
        }
    }
    Ok(())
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

/// Fujifilm tether shutter duration uses microseconds, unlike generic PTP's
/// conventional exposure-time unit. No rounding or automatic speed snapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShutterMicros(u32);
impl ShutterMicros {
    pub fn new(duration: std::time::Duration) -> Result<Self> {
        let micros = duration.as_micros();
        if micros == 0
            || micros > u128::from(u32::MAX)
            || !duration.subsec_nanos().is_multiple_of(1000)
        {
            return Err(Error::Protocol(
                "shutter must be an exact nonzero u32 microsecond duration".into(),
            ));
        }
        Ok(Self(micros as u32))
    }
    pub fn duration(self) -> std::time::Duration {
        std::time::Duration::from_micros(u64::from(self.0))
    }
    pub fn value(self) -> Value {
        Value::U32(self.0)
    }
}
/// f-number times 100: f/2.8 is 280. The camera descriptor supplies lens limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApertureHundredths(u16);
impl ApertureHundredths {
    pub fn new(hundredths: u16) -> Result<Self> {
        if hundredths == 0 {
            return Err(Error::Protocol("aperture must be nonzero".into()));
        }
        Ok(Self(hundredths))
    }
    pub fn hundredths(self) -> u16 {
        self.0
    }
    pub fn value(self) -> Value {
        Value::U16(self.0)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompensationMilliEv(pub i16);
impl CompensationMilliEv {
    pub fn value(self) -> Value {
        Value::I16(self.0)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum ExposureProgram {
    Manual = 1,
    AperturePriority = 3,
    ShutterPriority = 4,
    Program = 6,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum FocusMode {
    Manual = 1,
    Single = 0x8001,
    Continuous = 0x8002,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum DriveMode {
    ContinuousHigh = 2,
    ContinuousLow = 3,
    Single = 4,
    MultipleExposure = 5,
    Movie = 8,
    ExposureBracket = 0x0a,
    IsoBracket = 0x0b,
    FocusBracket = 0x0f,
    PixelShift = 0x10,
}

pub async fn shutter<T: Transport>(s: &mut Session<T>, value: ShutterMicros) -> Result<Observed> {
    change(s, Control::ExposureTime, &value.value()).await
}
pub async fn aperture<T: Transport>(
    s: &mut Session<T>,
    value: ApertureHundredths,
) -> Result<Observed> {
    change(s, Control::FNumber, &value.value()).await
}
pub async fn compensation<T: Transport>(
    s: &mut Session<T>,
    value: CompensationMilliEv,
) -> Result<Observed> {
    change(s, Control::Compensation, &value.value()).await
}
pub async fn iso<T: Transport>(s: &mut Session<T>, value: u16) -> Result<Observed> {
    change(s, Control::Iso, &Value::U16(value)).await
}
pub async fn exposure_program<T: Transport>(
    s: &mut Session<T>,
    value: ExposureProgram,
) -> Result<Observed> {
    change(s, Control::ExposureProgram, &Value::U16(value as u16)).await
}
pub async fn focus_mode<T: Transport>(s: &mut Session<T>, value: FocusMode) -> Result<Observed> {
    change(s, Control::FocusMode, &Value::U16(value as u16)).await
}
pub async fn drive_mode<T: Transport>(s: &mut Session<T>, value: DriveMode) -> Result<Observed> {
    change(s, Control::Drive, &Value::U16(value as u16)).await
}
