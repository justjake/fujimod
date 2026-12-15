//! Properties for shooting and camera information. Refresh descriptors after
//! changing modes or physical dials. A successful write alone doesn't prove
//! that a camera changed its setting.
use fujimod_ptp::{self as ptp, DeviceInfo, Error, Property, Result, Session, Transport, Value};

macro_rules! controls {
    ($($group:ident { $($control:ident = $code:literal,)+ })+) => {
        /// Functional categories for selecting a subset of a camera's controls.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Group { $($group,)+ }

        /// Property identifiers, independent of the camera's current access flags.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(u16)]
        pub enum Control { $($($control = $code,)+)+ }

        impl Control {
            /// Catalog order, across all models. For one session use [advertised].
            pub const ALL: &'static [Self] = &[$($(Self::$control,)+)+];

            const fn lookup(code: u16) -> Option<Self> {
                match code {
                    $($($code => Some(Self::$control),)+)+
                    _ => None,
                }
            }
            pub const fn group(self) -> Group {
                match self {
                    $($(Self::$control => Group::$group,)+)+
                }
            }
        }
    };
}

// See README.md for the PTP tables. Keep session actions, bank selectors,
// password, reset and mode-specific aliases out of the general control API.
controls! {
    Exposure {
        FNumber = 0x5007,
        Metering = 0x500b,
        ExposureTime = 0x500d,
        ExposureProgram = 0x500e,
        Iso = 0x500f,
        Compensation = 0x5010,
        LiveViewIso = 0xd02a,
        MovieIso = 0xd02b,
        TNumber = 0xd02f,
        AutoExposureLock = 0xd114,
        AutoIso1 = 0xd115,
        AutoIso2 = 0xd116,
        AutoIso3 = 0xd117,
        ExposureStep = 0xd118,
        CompensationStep = 0xd119,
        CenterMeteringRange = 0xd11b,
        ProgramShift = 0xd205,
        AutoExposureLock2 = 0xd213,
        Aperture = 0xd218,
        ShutterSpeed = 0xd219,
        IsoDialHigh1 = 0xd332,
        IsoDialHigh2 = 0xd333,
    }
    Drive {
        CaptureDelay = 0x5012,
        Drive = 0x5013,
        BurstCount = 0x5018,
        BurstInterval = 0x5019,
        TimelapseCount = 0x501a,
        TimelapseInterval = 0x501b,
        RecordingMode = 0xd019,
        ExposureDelay = 0xd102,
        ShutterPriority1 = 0xd10a,
        ShutterPriority2 = 0xd10b,
        Bracketing = 0xd12e,
        BracketChange = 0xd12f,
        BracketOrder = 0xd130,
        BracketSelection = 0xd131,
        ReleaseMode = 0xd201,
        BracketFrames = 0xd202,
        BracketFrames2 = 0xd203,
        BracketStep = 0xd204,
    }
    Flash {
        Flash = 0x500c,
        RedEyeCorrection = 0xd021,
        FlashTuneSpeed = 0xd11f,
        FlashShutterLimit = 0xd120,
        BuiltInFlashMode = 0xd121,
        ManualFlashMode = 0xd122,
        RepeatingFlash1 = 0xd123,
        RepeatingFlash2 = 0xd124,
        RepeatingFlash3 = 0xd125,
        FlashCommander1 = 0xd126,
        FlashCommander2 = 0xd127,
        FlashCommander3 = 0xd128,
        FlashCommander4 = 0xd129,
        FlashCommander5 = 0xd12a,
        FlashCommander6 = 0xd12b,
        FlashCommander7 = 0xd12c,
        ModelingFlash = 0xd12d,
    }
    Focus {
        DepthOfFieldScale = 0xd028,
        FocusDistance = 0x5009,
        FocusMode = 0x500a,
        FocusMetering = 0x501c,
        MacroMode = 0xd01d,
        FaceDetection = 0xd020,
        EyeAf = 0xd024,
        FocusGrid = 0xd025,
        ManualFocusAssist = 0xd026,
        InterlockAeAf = 0xd027,
        AfIlluminator = 0xd112,
        FocusPosition = 0xd171,
        FocusMeteringMode = 0xd17c,
        FocusAreas = 0xd206,
        AfStatus = 0xd209,
        FullTimeManualFocus = 0xd323,
        FocusPoint = 0xd347,
        InstantAf = 0xd34a,
        PreAf = 0xd34b,
        AfLockMode = 0xd34f,
        FocusCheck = 0xd35e,
        FocusScaleUnit = 0xd35f,
        FocusArea1 = 0xd372,
        FocusArea2 = 0xd373,
        FocusArea3 = 0xd374,
        FocusLimiter = 0xd390,
        FocusArea = 0xd395,
    }
    Lens {
        FocalLength = 0x5008,
        DigitalZoom = 0x5016,
        ZoomPosition = 0xd170,
        LensStabilizationSwitch = 0xd346,
        Stabilization = 0xd351,
        Lens = 0xd36d,
        LensZoomRange = 0xd38c,
        LensApertures = 0xd38d,
        LensFocalLengths = 0xd38e,
    }
    Image {
        ImageSize = 0x5003,
        Compression = 0x5004,
        WhiteBalance = 0x5005,
        RgbGain = 0x5006,
        Contrast = 0x5014,
        Sharpness = 0x5015,
        EffectMode = 0x5017,
        FilmSimulation = 0xd001,
        FilmSimulationTune = 0xd002,
        DynamicRange = 0xd007,
        ColorMode = 0xd008,
        ColorSpace = 0xd00a,
        WhiteBalanceTune1 = 0xd00b,
        WhiteBalanceTune2 = 0xd00c,
        ColorTemperature = 0xd017,
        ImageQuality = 0xd018,
        NoiseReduction = 0xd01c,
        RawCompression = 0xd022,
        GrainEffect = 0xd023,
        ColorChrome = 0xd029,
        WideDynamicRange = 0xd02e,
        ColorChromeBlue = 0xd030,
        MonochromeMagentaGreen = 0xd031,
        Clarity = 0xd032,
        MonochromeWarmCool = 0xd104,
        CropMode = 0xd16f,
        SmoothSkin = 0xd189,
        FujiImageSize = 0xd1a5,
        AspectRatio = 0xd241,
        HighlightTone = 0xd320,
        ShadowTone = 0xd321,
        LongExposureNoiseReduction = 0xd322,
        LensModulationOptimizer = 0xd34d,
    }
    Display {
        LiveViewBrightness = 0xd01a,
        ThroughImageZoom = 0xd01b,
        LiveViewStyle = 0xd01e,
        PreviewTime = 0xd103,
        FrameGuideMode = 0xd106,
        ViewfinderWarning = 0xd107,
        AutoImageRotation = 0xd108,
        DetectImageRotation = 0xd109,
        LiveViewQuality = 0xd173,
        LiveViewSize = 0xd174,
        LiveViewCondition = 0xd175,
        LiveViewExposure = 0xd177,
        LiveViewWhiteBalance = 0xd178,
        LiveViewWhiteBalanceGain = 0xd179,
        LiveViewTuning = 0xd17a,
        CropAreaFrame = 0xd17e,
        ViewMode1 = 0xd33f,
        ViewMode2 = 0xd340,
        DisplayInfoMode = 0xd343,
        DateTimeDisplayFormat = 0xd352,
        EvfAutoRotate = 0xd358,
        ExposurePreview = 0xd359,
        DisplayBrightness1 = 0xd35a,
        DisplayBrightness2 = 0xd35b,
        DisplayChroma1 = 0xd35c,
        DisplayChroma2 = 0xd35d,
        CustomDisplayInfo = 0xd36e,
        CustomPreviewTime = 0xd371,
        FrameGuideGrid1 = 0xd375,
        FrameGuideGrid2 = 0xd376,
        FrameGuideGrid3 = 0xd377,
        FrameGuideGrid4 = 0xd378,
    }
    Media {
        Artist = 0x501e,
        Copyright = 0x501f,
        Comment = 0xd100,
        FrameNumberSequence = 0xd15b,
        CommentWriteSetting = 0xd161,
        ExtendedComment = 0xd167,
        MediaRecord = 0xd20c,
        MediaCapacity = 0xd20d,
        FreeBuffer = 0xd20e,
        MediaStatus = 0xd211,
        CopyrightText = 0xd215,
        CopyrightText2 = 0xd216,
        RemainingShots = 0xd229,
        MovieRemaining = 0xd22a,
        Photographer = 0xd237,
        FileNamePrefix1 = 0xd365,
        FileNamePrefix2 = 0xd366,
    }
    Setup {
        Clock = 0x5011,
        Illumination = 0xd105,
        Beep = 0xd113,
        AeAfLockButton = 0xd132,
        CenterButton = 0xd133,
        MultiSelectorButton = 0xd134,
        CommandDialSetting1 = 0xd147,
        CommandDialSetting2 = 0xd148,
        CommandDialSetting3 = 0xd149,
        CommandDialSetting4 = 0xd14a,
        ButtonsAndDials = 0xd14b,
        WorldClock = 0xd157,
        TimeDifference1 = 0xd158,
        TimeDifference2 = 0xd159,
        Language = 0xd15a,
        VideoMode = 0xd15c,
        VideoOutput = 0xd168,
        LockButtonMode = 0xd34e,
        MicJackMode = 0xd350,
        AeAfLockKey = 0xd353,
        CrossKey = 0xd354,
        SilentMode = 0xd355,
        PlaybackSound = 0xd356,
        FunctionButton = 0xd361,
        SensorCleanTiming = 0xd363,
        AutoPowerOff = 0xd364,
    }
    Device {
        Battery = 0x5001,
        FirmwareVersion = 0xd153,
        ShotCount = 0xd154,
        ShutterExchangeCount = 0xd155,
        UsbMode = 0xd16e,
        RawConditionCode = 0xd186,
        RawCompatibilityCode = 0xd187,
        Priority = 0xd207,
        DeviceName = 0xd20b,
        DeviceError = 0xd21b,
        BatteryLevel = 0xd242,
        ShutterCount = 0xd310,
        BatteryInfo = 0xd36a,
        BatteryInfo2 = 0xd36b,
    }
}

impl Control {
    /// Resolve only codes with a model-independent meaning. For a descriptor
    /// or event from a known camera, prefer [Self::resolve].
    pub const fn from_code(code: u16) -> Option<Self> {
        match Self::lookup(code) {
            Some(Self::DepthOfFieldScale) => None,
            other => other,
        }
    }

    /// Name an individual property in this model's catalog. A name does not
    /// imply that the property is advertised, available or writable now.
    pub fn resolve(info: &DeviceInfo, code: u16) -> Option<Self> {
        if code == Self::DepthOfFieldScale as u16
            && info.manufacturer == "FUJIFILM"
            && info.model == "GFX100RF"
            && info.device_version == "1.12"
        {
            Some(Self::DepthOfFieldScale)
        } else {
            Self::from_code(code)
        }
    }
}

/// The depth-of-field indicator uses one of two circles of confusion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum DepthOfFieldScale {
    PixelBasis = 1,
    FilmFormatBasis = 2,
}

impl DepthOfFieldScale {
    pub fn from_value(value: &Value) -> Result<Self> {
        match value {
            Value::U16(1) => Ok(Self::PixelBasis),
            Value::U16(2) => Ok(Self::FilmFormatBasis),
            _ => Err(Error::Protocol("unknown depth-of-field scale".into())),
        }
    }
}

/// Unique known controls in the order advertised by the camera. No I/O.
/// Use [visit_descriptors] to include unknown codes or check current access.
pub fn advertised(info: &DeviceInfo) -> impl Iterator<Item = Control> + '_ {
    unique_codes(info).filter_map(|code| Control::resolve(info, code))
}

fn unique_codes(info: &DeviceInfo) -> impl Iterator<Item = u16> + '_ {
    let mut seen = std::collections::BTreeSet::new();
    info.properties
        .iter()
        .copied()
        .filter(move |code| seen.insert(*code))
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
        if control == Control::DepthOfFieldScale {
            let info = s.device_info().await?;
            if Control::resolve(&info, control as u16) != Some(control)
                || !info.properties.contains(&(control as u16))
                || !info.operations.contains(&ptp::GET_DEVICE_PROP_DESC)
            {
                return Ok(Self {
                    control,
                    support: Support::Unknown,
                    descriptor: None,
                });
            }
        }
        Self::read_descriptor(s, control).await
    }

    async fn read_descriptor<T: Transport>(s: &mut Session<T>, control: Control) -> Result<Self> {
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
            if Control::resolve(info, control as u16) == Some(control)
                && info.properties.contains(&(control as u16))
                && info.operations.contains(&ptp::GET_DEVICE_PROP_DESC)
            {
                Observed::read_descriptor(s, control).await?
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
    for code in unique_codes(info) {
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
    if control == Control::DepthOfFieldScale {
        DepthOfFieldScale::from_value(value)?;
        let info = s.device_info().await?;
        if Control::resolve(&info, control as u16) != Some(control)
            || ![Control::UsbMode, control]
                .iter()
                .all(|c| info.properties.contains(&(*c as u16)))
            || ![
                ptp::GET_DEVICE_PROP_DESC,
                ptp::GET_DEVICE_PROP_VALUE,
                ptp::SET_DEVICE_PROP_VALUE,
            ]
            .iter()
            .all(|op| info.operations.contains(op))
            || usb_mode(s).await? != UsbMode::Tether
        {
            return Err(Error::Protocol(
                "depth-of-field scale unavailable on this camera or mode".into(),
            ));
        }
    }
    let mut descriptor = s.property(control as u16).await?;
    if control == Control::DepthOfFieldScale {
        DepthOfFieldScale::from_value(&descriptor.current)?;
        if !matches!(&descriptor.form, ptp::PropertyForm::Enumeration(values)
            if values.len() == 2 && values.contains(&Value::U16(1)) && values.contains(&Value::U16(2)))
        {
            return Err(Error::Protocol(
                "unexpected depth-of-field scale descriptor".into(),
            ));
        }
    }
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
