# Standard PTP events

`Event::parse` accepts one complete USB interrupt event container: a 12-byte
little-endian header followed by zero to three u32 parameters (24 bytes maximum).
It rejects wrong container types, inconsistent lengths, partial parameters and
excess parameters. `Event` retains the original code, transaction ID and parameters.
`Event::kind()` independently interprets standard PTP 1.0 events with exact
parameter counts. Unknown/vendor codes return `EventKind::Unknown(Event)` with
all raw fields. A malformed known event yields an interpretation error; the
original `Event` is still available for diagnostics or qualified vendor handling.

Typed signals include object added/removed/info changed, request object transfer,
storage added/removed/full/info changed, device-property/info changed, device
reset, capture complete, transaction cancellation and unreported status.
`DevicePropChanged` carries a property code, not its new value: query the property
through the command session. `ObjectAdded` and `RequestObjectTransfer` carry real
handles; describe the object before deciding whether/how to transfer it. Neither
signal acknowledges a durable local save. `CaptureComplete` reports the camera's
capture sequence, not download completion. Use the raw transaction ID where the
camera supplies a meaningful association; do not assume events always identify
the most recent command. `UnreportedStatus` calls for reconciliation rather than
inventing which changes were missed. These generic events do not assert that a
particular Fujifilm body/mode emits them.

`UsbInterruptPipe` is a separate caller-owned interrupt IN endpoint; it does not
consume the bulk command/data endpoint. `UsbEventReader` passes a fixed 24-byte
buffer to one interrupt transfer and implements `EventSource`. The adapter must
return a complete event transfer, reject native overflow/truncation, enforce its
own timeout, and cancel outstanding native transfers when the future is dropped.
USB bus packet segmentation belongs to that transfer adapter; this API is not an
arbitrary byte stream or a batch of concatenated events. The reader rejects zero,
short, malformed and oversized transfers without allocating from the advertised
length. Unknown well-formed events leave the reader usable.

The reader marks itself unusable before awaiting I/O. A dropped future, transport
failure or malformed transfer leaves it unusable; subsequent `next_event` calls
fail without reading again. The application must explicitly reestablish/drain its
endpoint as appropriate and reconcile missed camera state before creating a new
reader. `into_inner` returns ownership, not a recovery guarantee. Keeping the
reader outside the canceled future preserves this state. No runtime, hardware
access, polling loop or background task is created by the library.

Public reference: [libgphoto2 ptp.h](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/ptp.h),
USB asynchronous event layout (`_PTPUSBEventContainer`) and PTP 1.0 event codes
`0x4001` through `0x400e`. Implementation is independent; no upstream source was
copied. Synthetic tests cover every typed code, raw preservation, malformed
parameters, fixed allocation bounds, failed reads and future cancellation.
