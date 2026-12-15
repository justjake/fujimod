# PTP object and property management

`Session::num_objects(storage, format, parent)` reads the count from response
parameter 1. Its read filters follow GetObjectHandles: storage `u32::MAX` means
all stores, format 0 means all formats, parent 0 means all objects and parent
`u32::MAX` selects root objects.

`copy_object(info, handle, storage, parent)` returns the new handle from response
parameter 1. `move_object` uses the same arguments and returns unit. Both require
one explicit source handle and logical destination storage; parent 0 means the
storage root. Wildcard handles/stores, physical-store-only IDs and self-parent
requests are rejected before transport. A copy response must contain a new,
nonzero, non-wildcard handle distinct from the source.

`reset_property(info, descriptor)` sends ResetDevicePropValue for exactly one
advertised writable property. It does not substitute a SetDevicePropValue call
with a cached default. There is no all-properties reset helper.

`object_references(handle)` and `set_object_references(info, handle, references)`
implement the MTP reference-list extension, not a base PTP requirement. Lists use
an LE u32 count followed by ordered LE u32 handles. An explicit empty list clears
references on that one object; it does not delete objects. The getter rejects
truncation, trailing bytes and sentinel handles. The setter preserves list order
and rejects sentinel handles before transport.

The new mutations require the corresponding operation in the supplied
`DeviceInfo.operations`; reset also requires its property code in
`DeviceInfo.properties`. Supply fresh information for this device and connection
mode. The capability snapshot is caller-owned, not an identity token. These
helpers do not infer support from a model name, retry mutations or perform
implicit rollback. An invalid reply can be reported after the device has already
performed an operation; callers should inspect state before deciding to retry.
No storage formatting, device reset or bulk destructive command is exposed here.

Protocol facts were checked against public
[libgphoto2 standard operations](https://github.com/gphoto/libgphoto2/blob/master/camlibs/ptp2/ptp.c),
[libmtp reference-list operations](https://github.com/libmtp/libmtp/blob/master/src/ptp.c),
and Android's [MTP responder CopyObject implementation](https://android.googlesource.com/platform/frameworks/av/+/refs/heads/main/media/mtp/MtpServer.cpp).
The Rust implementation is independent; no upstream implementation was copied.
Tests use synthetic transactions and do not qualify a physical camera.
