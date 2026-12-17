// Illustration stem and model name follow apps/web/src/ui/camera-views/specs.ts.
// Launch year and processor (where known). See catalog/bodies/<id>/body.json
// for soc_id and https://www.fujifilm-x.com/global/products/cameras/gfx-50s/.
// X100VI: https://www.fujifilm.com/us/en/news/digital-cameras/fujifilm-debuts-x100vi-mirrorless-digital-camera
// X70: https://www.macfilos.com/2016/01/15/2016-1-15-fuji-x70-press-release/
//
// Use the highest WLAN standard listed in each owner's manual under Specifications.
// https://www.fujifilm-x.com/global/support/manual/cameras/
// https://www.fujifilm-x.com/en-us/products/cameras/x100vi/specifications/ (a/b/g/n/ac, BLE 4.2)
// https://fujifilm-dsc.com/en-int/manual/x70/X70_OMW_EN_S_F_02.pdf#page=158 (b/g/n)
// https://dl.fujifilm-x.com/support/manual/x/fujifilm_xq1_manual_en.pdf
//
// Prefer XApp when supported on updated firmware. X half uses its own app.
// https://www.fujifilm-x.com/global/support/compatibility/software/xapp/
// https://apps.apple.com/us/app/fujifilm-camera-remote/id793063045
// https://www.fujifilm-x.com/global/support/compatibility/cameras/x70/
// https://www.fujifilm-x.com/en-us/support/compatibility/software/x-half-app/
pub(crate) const BODIES: &[(&str, &str, &str, &str)] = &[
    (
        "X-T30-III",
        "X-T30 III",
        "2025 · X-Processor 5",
        "Bluetooth LE · 802.11n · XApp",
    ),
    (
        "X-E5",
        "X-E5",
        "2025 · X-Processor 5",
        "Bluetooth LE · Wi-Fi 5 · XApp",
    ),
    ("X-half", "X half", "2025", "802.11ac · X half App"),
    (
        "GFX100RF",
        "GFX100RF",
        "2025 · X-Processor 5",
        "Bluetooth LE · Wi-Fi 5 · XApp",
    ),
    (
        "X-M5",
        "X-M5",
        "2024 · X-Processor 5",
        "Bluetooth LE · 802.11n · XApp",
    ),
    (
        "X-T50",
        "X-T50",
        "2024 · X-Processor 5",
        "Bluetooth LE · Wi-Fi 5 · XApp",
    ),
    (
        "X100VI",
        "X100VI",
        "2024 · X-Processor 5",
        "Bluetooth 4.2 LE · Wi-Fi 5 · XApp",
    ),
    (
        "GFX100-II",
        "GFX100 II",
        "2023 · X-Processor 5",
        "Bluetooth LE · Wi-Fi 5 · XApp",
    ),
    (
        "X-S20",
        "X-S20",
        "2023 · X-Processor 5",
        "Bluetooth LE · Wi-Fi 5 · XApp",
    ),
    (
        "X-T5",
        "X-T5",
        "2022 · X-Processor 5",
        "Bluetooth LE · Wi-Fi 5 · XApp",
    ),
    (
        "X-H2",
        "X-H2",
        "2022 · X-Processor 5",
        "Bluetooth LE · Wi-Fi 5 · XApp",
    ),
    (
        "X-H2S",
        "X-H2S",
        "2022 · X-Processor 5",
        "Bluetooth LE · Wi-Fi 5 · XApp",
    ),
    (
        "X-T30-II",
        "X-T30 II",
        "2021 · X-Processor 4",
        "Bluetooth LE · 802.11n · XApp",
    ),
    (
        "X-E4",
        "X-E4",
        "2021 · X-Processor 4",
        "Bluetooth LE · 802.11n · XApp",
    ),
    (
        "GFX100S",
        "GFX100S",
        "2021 · X-Processor 4",
        "Bluetooth LE · 802.11n · XApp",
    ),
    (
        "X-S10",
        "X-S10",
        "2020 · X-Processor 4",
        "Bluetooth LE · 802.11n · XApp",
    ),
    (
        "X-T4",
        "X-T4",
        "2020 · X-Processor 4",
        "Bluetooth LE · 802.11n · XApp",
    ),
    (
        "X100V",
        "X100V",
        "2020 · X-Processor 4",
        "Bluetooth LE · 802.11n · XApp",
    ),
    ("X-T200", "X-T200", "2020", "802.11n · Camera Remote"),
    (
        "X-Pro3",
        "X-Pro3",
        "2019 · X-Processor 4",
        "Bluetooth LE · 802.11n · XApp",
    ),
    ("X-A7", "X-A7", "2019", "802.11n · Camera Remote"),
    (
        "X-T30",
        "X-T30",
        "2019 · X-Processor 4",
        "Bluetooth LE · 802.11n · XApp",
    ),
    (
        "GFX-50R",
        "GFX 50R",
        "2018 · X-Processor Pro",
        "Bluetooth LE · 802.11n · XApp",
    ),
    (
        "X-T3",
        "X-T3",
        "2018 · X-Processor 4",
        "Bluetooth LE · 802.11n · XApp",
    ),
    ("XF10", "XF10", "2018", "802.11n · Camera Remote"),
    ("X-T100", "X-T100", "2018", "802.11n · Camera Remote"),
    (
        "X-H1",
        "X-H1",
        "2018 · X-Processor Pro",
        "802.11n · Camera Remote",
    ),
    ("X-A20", "X-A20", "2018", "802.11n · Camera Remote"),
    ("X-A5", "X-A5", "2018", "802.11n · Camera Remote"),
    (
        "X-E3",
        "X-E3",
        "2017 · X-Processor Pro",
        "802.11n · Camera Remote",
    ),
    (
        "X-T20",
        "X-T20",
        "2017 · X-Processor Pro",
        "802.11n · Camera Remote",
    ),
    (
        "X100F",
        "X100F",
        "2017 · X-Processor Pro",
        "802.11n · Camera Remote",
    ),
    (
        "GFX-50S",
        "GFX 50S",
        "2017 · X-Processor Pro",
        "802.11n · Camera Remote",
    ),
    ("X-A10", "X-A10", "2016", "802.11n · Camera Remote"),
    ("X-A3", "X-A3", "2016", "802.11n · Camera Remote"),
    (
        "X-T2",
        "X-T2",
        "2016 · X-Processor Pro",
        "802.11n · Camera Remote",
    ),
    (
        "X-Pro2",
        "X-Pro2",
        "2016 · X-Processor Pro",
        "802.11n · Camera Remote",
    ),
    (
        "X-E2S",
        "X-E2S",
        "2016 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "X70",
        "X70",
        "2016 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "X-T10",
        "X-T10",
        "2015 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "X-A2",
        "X-A2",
        "2015 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "XQ2",
        "XQ2",
        "2015 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "X100T",
        "X100T",
        "2014 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "X30",
        "X30",
        "2014 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "X-T1",
        "X-T1",
        "2014 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "XQ1",
        "XQ1",
        "2013 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "X-E2",
        "X-E2",
        "2013 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "X-A1",
        "X-A1",
        "2013 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    (
        "X-M1",
        "X-M1",
        "2013 · EXR Processor II",
        "802.11n · Camera Remote",
    ),
    ("X100S", "X100S", "2013 · EXR Processor II", ""),
    ("X20", "X20", "2013 · EXR Processor II", ""),
    ("XF1", "XF1", "2012 · EXR Processor", ""),
    ("X-E1", "X-E1", "2012 · EXR Processor Pro", ""),
    ("X-Pro1", "X-Pro1", "2012 · EXR Processor Pro", ""),
    ("X-S1", "X-S1", "2011 · EXR Processor", ""),
    ("X10", "X10", "2011 · EXR Processor", ""),
    ("X100", "X100", "2011 · EXR Processor", ""),
];
