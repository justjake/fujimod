# Fujifilm camera SDK

The Rust libraries communicate with stock cameras. Applications provide USB
endpoints, sockets, Bluetooth services, timeouts and durable storage. A camera
can offer different features in different connection modes.

| Workflow | Protocol | Starting point |
| --- | --- | --- |
| PC AUTO SAVE | Network discovery, then PTP over Wi-Fi | [fuji-wireless](crates/fuji-wireless/README.md) |
| Tethered RAW conversion | USB RAW CONV./BACKUP RESTORE | [raw-conversion](crates/raw-conversion/README.md) |
| Custom settings for a test chart | USB RAW CONV./BACKUP RESTORE | [chart-slot](crates/raw-conversion/src/chart_slot.rs) |
| Transport and datasets | PTP over USB or byte streams | [ptp](crates/ptp/README.md) |

## Session ownership

Use a single owner for each camera's command channel. Each transaction must
finish before the next one begins. Keep Nagle enabled on Fujifilm TCP streams.
Send the command and its data phase separately. A cancellation during an
in-flight transaction can leave an unread response, so discard the connection
before starting a fresh session.

An object handle belongs to a listing. Save photo identity separately, then
resolve that identity against a fresh listing after reconnecting. Store the
original filename, capture date and byte size before adding metadata. The
imported file's length can change when GPS information is added.
