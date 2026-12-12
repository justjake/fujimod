# Selected property monitoring

`monitor::Monitor` offers caller-driven change polling when a camera's changed-
property operation is unavailable. It uses standard `GetDeviceInfo`,
`GetDevicePropDesc` and descriptor-typed `GetDevicePropValue` reads, through
`fujimod-ptp`. It never writes, subscribes to events, or drains an event queue.

```rust,ignore
let mut monitor = Monitor::new(&[0x5001])?;
let first = monitor.poll(&mut session, || canceled()).await?;
// Wait using the application's runtime and chosen cadence.
let next = monitor.poll(&mut session, || canceled()).await?;
for delta in next.deltas {
    // Explicitly render delta.before / delta.after to the authorized user.
}
```

Select 1–64 unique nonzero, non-wildcard property codes. Only properties and
read operations advertised in fresh device information are queried. Each
successful poll returns all selected states. The first establishes a baseline;
subsequent polls return deltas. Unsupported properties, response refusals and
opaque descriptors are explicit states, not fabricated values. An advertised
property whose descriptor cannot be interpreted is not read using a guessed
type. Raw opaque descriptors are retained privately only to detect drift.

A poll reads a descriptor before and after each typed value. Schema comparison
includes type, write flag, default and form, but excludes the descriptor's
current value. Changes to ordinary values during polling are expected. Device
identity, firmware, functional mode and advertised operations/properties are
checked at both ends. Drift within a poll rejects the poll; context or schema
changes between complete polls produce `RebasedContext` or
`RebasedDescriptors`, with no cross-context deltas. Call `reset()` to explicitly
discard a baseline. Empty serial numbers cannot distinguish identical bodies;
reset on reconnection, including a reconnect to the same model. Snapshots are
sequential observations, not an atomic camera-wide snapshot. A mode that changes
and returns between reads cannot be detected.

There are at most `3 * selected_properties + 2` transactions per poll, no retries,
and no internal loop or timers. Descriptors and values are each capped at 64 KiB after receipt;
configure transport/session receive limits and timeouts to bound allocations
and individual transactions, particularly vendor array values. Cancellation
is checked between transactions and immediately before committing the new
baseline. Dropping the polling future also cannot advance the baseline; follow
the transport's cancellation/recovery rules before reusing that session.
Communication failures and inconsistent replies return sanitized errors and
leave the previous baseline intact. Only DevicePropNotSupported (0x200A) and GeneralError (0x2002), matching
the descriptor visitor, are completed refusal observations. Busy, session and
transaction errors fail the poll without advancing its baseline.

`Debug` for the monitor, poll and states hides property values, descriptors and
identity. Explicit `State::Value` access exposes the typed data to the caller;
treat it as private camera data. Errors omit transport message text.
