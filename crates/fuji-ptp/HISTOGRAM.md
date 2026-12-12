# Live histogram

`histogram::read(&mut session)` performs one direct `GetDevicePropValue` for
`0xD22F` in an already established tether session. It does not change USB mode,
start live view, poll or retry. Unsupported-property and other device responses
are returned to the caller. `Histogram::decode(bytes)` is also available offline.

The payload must be exactly 4,096 bytes: four consecutive channels of 256
little-endian u32 counts. Access them with `channels()[channel][bin]`, using
zero-based channel numbers. Channel color assignments are unverified; they are
not labeled red, green, blue or luminance. The observed descriptor declares an
undefined data type, so the reader deliberately uses the value operation rather
than interpreting the descriptor as a scalar value.

`diagnostics()` returns each channel's u64 sample total, lowest/highest-bin counts
and their fractions of that total. Empty channels have `None` fractions, rather
than a fabricated zero measurement. `equal_totals` reports whether all four totals
agree; unequal totals do not invalidate or normalize the received histogram.
The highest-bin fraction measures this histogram's upper endpoint occupancy,
not calibrated RAW sensor saturation or a promise of recoverable highlights.

Example after establishing a session:

```rust
# async fn example<T: fujimod_ptp::Transport>(session: &mut fujimod_ptp::Session<T>) -> fujimod_ptp::Result<()> {
let histogram = fujimod_fuji_ptp::histogram::read(session).await?;
for channel in histogram.diagnostics().channels {
    println!("Channel {}: {} samples; highest-bin fraction {:?}",
        channel.channel, channel.samples, channel.highest_fraction);
}
# Ok(())
# }
```

Wire facts and channel-order limits follow the MIT-licensed public
[mikefsq/ptp implementation, pinned at 0fe3c68516f8c0fe89c963437bbc385d68620b25](https://github.com/mikefsq/ptp/blob/0fe3c68516f8c0fe89c963437bbc385d68620b25/fuji/settings.go).
This is an independent Rust implementation. Tests use synthetic payloads and
transactions; they establish decoding and error behavior, not camera/firmware
qualification. The API does not infer support from a model name.
