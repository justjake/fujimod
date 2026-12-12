# Owner-reported bank profiles

The GFX100S **2.13** and X-M5 **1.30** profiles use the public
[zgrimz/fujifilm-ptp-reference](https://github.com/zgrimz/fujifilm-ptp-reference/tree/d78c79b7558169bace8cace483daf6975eb148aa)
at that exact revision. These are independent wire-map implementations from
published observations. They start without write qualification; the application
must qualify its camera, persist recovery data, review the diff and approve it.
SDK tests use synthetic values, not hardware.

The [body reports](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/07-cameras.md)
report six GFX100S banks (selecting seven fails) and four X-M5 banks (selecting
five fails). Both answer the bank block even when descriptors fail. Slot values
use two-byte little-endian encodings. The SDK keeps live properties unavailable:
these observations do not qualify their live twins. GFX100S `D1A5` specifically
refuses writes, including its current value.

GFX100S values are restricted to the public September 2.13 bank passes and
accepted writes in the [sanitized packages](https://github.com/zgrimz/fujifilm-ptp-reference/tree/d78c79b7558169bace8cace483daf6975eb148aa/evidence),
plus the body's documented Strong priority value. The separate 1.32 package is
excluded. Image Size 14 maps to L 4:3 using the published static-analysis mapping;
no APS-C size enumeration is inherited. Menu toning endpoints ±18 do not prove
USB endpoint acceptance; only observed 0/+2 WC and 0/−1 MG are exposed.
Remembered Kelvin 10000 under another WB mode is not an active Kelvin trial.

X-M5 has a published owner-report summary, without a sanitized transaction
package at this revision. The profile uses its explicitly menu-confirmed values
and grain probe. The report pools some tone values across both axes, so only
Highlight −0.5, explicitly identified in the encoding chapter, is included.
It does not give numeric WB shifts or the successful housekeeping values; those
have no semantic mapping. All 23 properties remain in raw snapshots. REALA ACE is 20. The Film Simulation dial must be at **C** for a
bank's simulation to apply. The reported C1 was configured for stills; movie
banks and the AUTO UPDATE CUSTOM SETTING state are unestablished.

Read domains retain observations whose writes are not enabled. The built-in
write order excludes WB mode/Kelvin (untracked per-mode shift state), DR and
priority (unknown bank ISO and state gates), Clarity, and Film Simulation
(which can reset other controls). Application qualification alone does not
remove these exclusions. Other settings still require the common dependency
checks and response/readback verification; a successful report from one bank
does not establish universal acceptance.

Both reports identify DR Auto as FFFF. GFX100S accepted DR400 on one bank and
refused it on others without recorded ISO; its stored priority AUTO can appear
OFF at base ISO. X-M5 refused priority AUTO with 201C. No inferred ISO value,
threshold probe, or automatic USB mode change is used.

[Grain evidence](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/03-encodings.md)
distinguishes writes 1–5 from Off readbacks 6/7. Direct 6/7 writes are refused.
Restoring remembered Small requires 2 then 1 and exact readback 6; Large requires
5 then 1 and exact readback 7. Writing 1 alone preserves the current size, not
necessarily the saved size. Recovery must verify the entire saved bank, not
merely the normalized Off label. See the shared settings restoration path.
