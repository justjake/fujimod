# MTP object property lists

`object_list` implements the optional MTP GetObjectPropList operation (`9805`).
Callers supply the current peer's `DeviceInfo`: an absent operation advertisement
rejects the request before I/O. Advertising the operation does not guarantee that
every selector combination is supported; camera error responses propagate. There
are no automatic probes, retries, or fallback operations and no model-based
support claims.

A `Query` sends five parameters in order: object scope, format filter, property
selector, retrieval group, and depth. `Scope::Object(handle)` selects a real
handle; `Root` encodes zero and `All` encodes `FFFFFFFF`. `Format::All` encodes
zero; `Code` selects one object format. `Properties::Single(code)` selects one
property, `All` encodes `FFFFFFFF`, and `Group(nonzero)` sends a zero property
selector with the group in parameter four. `Depth::Levels(0)` includes only the
selected level/object, positive values bound descendant depth, and `All` encodes
`FFFFFFFF`. Reserved numeric sentinels must use their named variants. These are
explicit caller choices; an unrestricted traversal is never substituted for a
rejected restricted request.

```rust
use fujimod_ptp::{object_list::*, ValueLimits};
let query = Query {
    scope: Scope::Object(42),
    format: Format::All,
    properties: Properties::All,
    depth: Depth::Levels(0),
};
let limits = Limits {
    max_bytes: 1024 * 1024,
    max_entries: 4096,
    value: ValueLimits {
        max_value_bytes: 64 * 1024,
        max_array_elements: 4096,
        max_string_units: 255,
    },
};
// session.object_prop_list(&device_info, query, limits).await?
```

`Session::object_prop_list` requires `StreamingTransport`, bounds the advertised
data-phase size before buffering, and checks every delivered chunk. It uses the
existing session transaction and event checks. Errors during reception, or
dropping the future in flight, leave the session pending and require reconnecting.
The caller supplies transport deadlines/cancellation. Parsing errors after a
complete successful transaction do not poison the command channel.

`object_prop_list_buffered` also works with ordinary `Transport`; its parsing
limits apply after the transport has received the container, so configure the
transport's container allocation limit as well. `decode` reads an already-owned
byte slice with the same strict checks. Both methods check directly verifiable
response scope: a single object at depth zero cannot return another handle, and
a single-property request cannot return another property. Format/group/ancestor
membership cannot be inferred from a list that need not include those metadata
fields; those filters remain responder responsibilities.

Datasets contain a 32-bit entry count followed by handle (32-bit), property code
(16-bit), data type (16-bit), and the typed value for every entry. `Entry` preserves
wire order and unknown property codes with known data types. All signed/unsigned
8/16/32/64/128-bit scalars, packed scalar arrays and PTP strings are supported.
`Value::Array` retains its scalar type and packed little-endian data. Unknown data
types, reserved identifiers, duplicate `(handle, property)` pairs, incomplete
values and trailing data are errors, never a partial-success list.

`ValueLimits` bounds packed value bytes, array elements and UTF-16 string units
(including the terminator). String decoding requires a complete count, final NUL,
no embedded NUL and valid surrogate pairs; it does not replace invalid characters.
`DataType::read_bounded` provides this decoder independently. Existing descriptor
and property APIs retain their prior behavior. List entry count and dataset limits
also bound aggregate allocations; the buffered bytes and decoded values coexist
while decoding. No capacity is allocated directly from an unchecked wire count.

Independent implementation based on public primary sources:

- [libmtp request serialization and all/single-depth helpers](https://github.com/libmtp/libmtp/blob/8f776ab1c653912f98b06ca7a26466b8f8fe488c/src/ptp.c#L5342-L5381)
- [libmtp ObjectPropList field layout](https://github.com/libmtp/libmtp/blob/8f776ab1c653912f98b06ca7a26466b8f8fe488c/src/ptp-pack.c#L1267-L1316)
- [AOSP responder's five request parameters](https://android.googlesource.com/platform/frameworks/av/+/4d9da14065fea7bca759f83c419ce10bd1195e83/media/mtp/MtpServer.cpp)
- [mtp_spec 0.1.0 selector documentation](https://docs.rs/mtp_spec/0.1.0/mtp_spec/communication/operation/struct.GetObjectPropList.html)

Synthetic tests exercise typed selectors, all scalar/array widths, strings,
malicious counts, duplicate and mismatched entries, unsupported responses,
fragmented payload delivery, and rejection before oversized payload delivery.
No hardware qualification is implied by these tests.
