# Tether battery observations

`battery::read(&mut session, limits, canceled)` reads fresh DeviceInfo from the
same session, then at most four advertised battery descriptors: `5001`, `D242`,
`D36A` and `D36B`. Their descriptor current values are the samples. The module
never sets priority, changes USB mode, writes a property, or probes an
unadvertised property. Call it on the application's already-established tether
session. Values are sequential observations, not an atomic snapshot.

Each `Reading` preserves its `Control` and one of: not advertised, the original
unsupported/general-error response, the full typed descriptor plus structural
encoding, or opaque descriptor bytes. Busy and transport errors propagate;
they are not evidence of absence. Wrong property codes and oversized responses
fail. Unsupported/trailing descriptor layouts remain opaque. The response limit
is applied before dataset parsing; configure transport response-allocation
limits and deadlines too. Cancellation is checked before each transaction,
including DeviceInfo, and never issues a camera command. Dropping an in-flight
future follows the transport's interruption/poisoning contract.

## Evidence and exact decoding scope

| Public observation                                                                       | SDK treatment                                                                                        |
| ---------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| GFX100RF 1.12: D36A UINT32 value 10; D36B string `53,0,0`                                | Preserve D36A unchanged; decode the three unsigned decimal fields of D36B without assigning meaning. |
| GFX100S 1.10: D36A UINT32 value 10, descriptor range 0..16777215; D36B string `53,0,0,0` | Preserve D36A unchanged; decode the four unsigned decimal fields of D36B without assigning meaning.  |
| GFX100RF D242 descriptor refused with 2002; GFX100S 5001/D242 refused with 200A          | Report the refusal; do not guess a fallback.                                                         |
| Other firmware/models, unexpected types or string shapes                                 | Preserve typed/raw data and return `Encoding::Opaque`.                                               |

The GFX100RF evidence is the [tether descriptor table](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/data/gfx100rf_tether_propdesc.tsv)
and [tether notes](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md)
at commit `4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c`. The GFX100S observation
is the [libgphoto2 camera dump](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/cameras/fuji-gfx-100s.txt)
at `29e59e2d03620cb65da0ebde4ea4113a697757ca`; its header identifies firmware
1.10. No serial number from that source is reproduced. The same revision's
[X100VI dump](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/cameras/fuji-x100vi.txt)
records refused battery queries, so it does not justify the GFX string decoder
on that model.

These sources establish string shape and numeric types, not field meanings.
The module therefore does **not** label 53 as a percentage, zero as an absent
battery, D36A as charging state, or D36B as a grip battery. It does not convert a
5001/D242 range or enumeration to a percentage. The pure `decode` function is
available for offline observations with an explicitly supplied identity; `read`
selects that identity from its fresh camera response rather than caller metadata.
This is model/firmware qualification, not cryptographic identity authentication.

[fuji-bridge's XApp mapping](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/session.rs#L201-L215)
uses D242 levels 6–11 and 5001 levels 1–3. It is explicitly an XApp mapping;
these values are not transplanted into USB tether observations. Generic
libgphoto2 percentage formatting likewise does not establish a Fujifilm-specific
unit or a linear battery scale.

Synthetic tests reproduce these descriptor forms and responses, unexpected
firmware/shapes, bounded parsing, wrong-property rejection and cancellation.
No hardware testing or percentage calibration is claimed.
