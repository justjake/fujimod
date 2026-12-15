# Camera workflows: design (agreed with the owner, 2026-10-19)

Camera procedures (service-mode checks, the factory-reset guard, debug mode on
and off, bulk-read setup, mod install) are shared Rust code, so Dev Tools,
the setup pages, Python tools and any other Rust caller run the same checks.

## Layering

**`fujimod-usb` operations: generic mechanisms.** Anything driven only by
addresses, bytes and limits the caller supplies, with no firmware knowledge:

- Verified writes: write, read back, compare; optional check through an alias
  view (`operations::verified`).
- Borrowed callback queries: swap a callback pointer, run a diagnostic query,
  check the reply against accepted status pairs, restore the original once.
  See `operations::borrowed`.
- Region checks: read a range, compare with expected bytes or a SHA-256.
- Bulk/slow probe comparison: for a `DataWindow` and probe addresses, read
  each both ways and fail on any mismatch.
- Configuration byte read/write with readback, for live and stored views.

**`fujimod-workflows`: camera and firmware policy.** It contains no protocol code. It combines `fujimod-usb`
operations with firmware data:

- Firmware tables selected by firmware id (never by model name): addresses,
  expected stock bytes or hashes, write allowlists, cache-helper addresses, the
  bulk window definition, the X70 1.10 range-save adapter.
- Workflows, one module each: `service_mode` (mode check, reset guard),
  `debug_mode` (enter: store `f7=1` keeping stored `a3=0`, read back; leave:
  store `f7=0`), `bulk` (window qualification), `install` (checked mod uploads).
- Ordering and safety rules: check service mode first; arm the guard first;
  verify stock code regions before any write; writes only from the allowlist,
  each read back; at most one storage-write attempt, never retried; callbacks
  restored on every exit path; when completion is uncertain, stop and leave the
  camera state as found.
- Workflows report typed progress events; the Dev Tools log shows them as they
  happen and a CLI can print them.

## Bindings and callers

The JavaScript binding exposes workflows to Dev Tools. The Python binding
exposes the shared mod installation and diagnostic operations. See the
[workflow crate README](workflows/README.md) for the Rust APIs and checks.

## Validation

Workflows are tested against the protocol fixtures and the emulator before any
camera run.

### Planned hardware validation

Battery removal as the service-mode exit has not yet been exercised on a camera.
