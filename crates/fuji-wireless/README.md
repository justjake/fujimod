# fujimod-fuji-wireless

Fujifilm's Wi-Fi protocols use byte streams the caller opens. Native apps can
run the [PC AUTO SAVE receiver](RECEIVER.md) on a worker thread or use the
[discovery listener](LISTENER.md) and file destination separately. The protocol code requires no specific async runtime.

## Connection

A client connects to the camera's TCP port 55740 and sends an 82-byte
request: length, type 1, protocol `0x8f53e4f2`, a 16-byte client GUID and the
client's name in UTF-16LE. The camera answers type 2 with its GUID and name,
or type 5 to refuse. From then on the stream carries PTP containers exactly as
USB does (`fujimod_ptp::StreamTransport`), and the session opens with
transaction 1.

## Direct Wi-Fi sessions

After joining a camera network, use [the native example](examples/README.md#direct-wi-fi-commands)
or call `native::open` on Unix or Windows. Pass the camera IPv4 address,
optional expected local IPv4 address, client name, purpose, deadline and a
cancellation future. The connector checks the chosen local address before
sending the introduction. It checks that address again on the same peer's
event and video sockets. TCP Nagle stays enabled. Address checks do not bind a
specific interface or authenticate the access point. For per-socket network
selection supply the platform's own streams and `remote_session::Connector`.

The returned `Direct` owns camera metadata, a `client::CameraSession` and
the connector. An app with its own streams can use `connect_camera_remote`
and `CameraSession::new`. Select the purpose when connecting.

- `Purpose::Browse` supports `open_gallery`. Use `gallery()` for the session
  and current listing. Borrow them for a [Catalog](GALLERY.md#lazy-app-gallery-catalog).
  A remote-capable legacy gallery can switch to `Entry::LegacyGallery`.
- `Purpose::Receive` leaves the initial events untouched. Use `import()`
  with `gallery::receive_selected` for the legacy camera-selected queue.
- `Purpose::Remote` supports direct `Entry::LegacyDirect` or `Entry::XApp`
  through `start_remote`. Supply the connector from this connection. Borrow
  `remote()` for [live view and shooting](REMOTE.md). The SDK verifies the
  profile before mode writes.

Pass `client::Access` to bound access polling. Use operation deadlines and
always call `session.close(per_step_timeout)` after a successful introduction,
including on a failed or canceled mode change. Preserve operation and cleanup
errors separately. Shutdown stops active capture, drops the auxiliary readers
and closes the PTP session. Interrupted transactions require reconnection.
A second close does not repeat completed commands. PC AUTO SAVE uses its own
introduction and finish/abort sequence.

## Camera state

`GetDevicePropValue(0xD212)` returns the properties that changed since the
last call: a 16-bit count, then a 16-bit code and 32-bit value for each.
`0xDF00` is the camera's state and `0xDF01` the client's.

## PC AUTO SAVE

The camera joins the network and broadcasts `DISCOVER` to UDP 51542 to
register a PC, or to UDP 51541 naming the registered PC to import into it.
The PC connects to the camera's TCP 51540 and sends `NOTIFY` with its name;
the camera then connects to the PC's TCP port of the broadcast's number and
sends `REGISTER` or `IMPORT`, which the PC answers before closing. Cameras
write raw bytes into some header values (X70 1.10 ends `HOST` with one), so
the messages are read leniently. The emulator's virtual PC uses the same
`discovery` codec. The `discovery::listener` adapter binds both sockets before
answering, checks peer addresses and returns the camera's parsed request.

After the first successful NOTIFY response, the PC closes its write side.
The emulated X100T 1.11 sends a second HTTP 200 before closing. The native
listener drains replies for up to one second or one quarter of the remaining
handshake time, whichever is shorter. This leaves time for a callback even
if the camera keeps the first connection open. The [loopback tests](tests/listener.rs)
exercise duplicate responses, a held-open socket, cancellation and overflow.

After an import request the PC connects to the camera's PTP port. Once the
camera offers the import, its state is 3 and `0xD222` holds the number of
photos on the SD card. The client sets its own state to 3, echoes `0xDF23`
(the PC AUTO SAVE protocol version) and enables exact file sizes (`0xD227` =
1). Handles are positions `1..=N`, newest last, and change from one import to
the next. The camera keeps no record of what it sent, so the PC keeps its own
list of saved photos, keyed by the camera's name, file name, capture date and
size. `unsaved` checks every position newest first. If an import stopped after
saving only the newest photo, older files are still eligible on the next run. The client reads each photo in 1 MiB parts (`GetPartialObject`) and
shows its progress on the camera as `0xD228` text, `saved/total`.

After the last photo, the client sets `0xD227` to 0 and the camera answers
with the stream's end marker (`08 00 00 00 ff ff ff ff`), shows that the
import completed and closes the connection. After a failure the client shows
`saved/total:ERR(-1)`, sets `0xD227` to 0, closes the session and sends the
end marker itself. A camera whose user cancels sends the end marker in place
of the pending reply. Dropping the connection instead leaves the camera
showing that the connection was lost.

Fujifilm cameras discard a data phase that arrives in the same TCP read as its
command, then wait for it forever. Keep Nagle's algorithm on (no
`TCP_NODELAY`) so the data phase leaves only after the camera acknowledges the
command.

## Tests

Unit tests run the protocol against scripted camera bytes. The camera MCP
crate's `pc_auto_save` test opens an emulated X70 1.10 from its update file
alone, with the emulator's virtual PC on the access point and a photo on the
SD card. It registers the PC through the camera's menus, starts PC AUTO SAVE
and imports the photo with this library through the virtual PC's loopback
bridge to the camera's port 55740; the camera then ends the session and
closes the connection. A second test verifies clean protocol completion when
the single offered photo has already been saved.

The [X100T 1.11 test](../mcp-camera/src/camera/pc_auto_save.rs) registers
the PC and imports one photo. The emulated camera starts with a blank
wireless name. It accepts NOTIFY in this state but never sends REGISTER.
The test selects RESET WIRELESS SETTINGS on the emulated camera to initialize
the name before registration. On failure, the temporary SD card directory
retains the last screen and registration traffic.

Run the tests with `FUJIMOD_FIRMWARE_LIBRARY` set to a library containing
both updates. Each firmware test returns early if its update is unavailable.

```sh
cargo test -p fujimod-mcp-camera --features dynarmic --lib pc_auto_save
```

## Resumable imports

Pass the session and camera name returned by `connect` to `import::receive`.
Its `Destination` supplies a receipt lookup, a validated resume offset, a writer
and a completion callback. Persist the receipt after the file is durable. Use
`SavedList` for a serializable index or provide your own database. Geotagging
may change the local size, so keep the original identity from the listing.

The progress callback can return false to abort between transactions. If the
camera ends the stream, reconnect for a fresh listing. Never reuse an old
handle. An error during abort is returned alongside the original error.

On Unix and Windows, `storage::Disk` implements `Destination` for an
application-controlled local directory. The store holds a writer lock until
dropped. Use one store per directory and avoid unrelated writers. The store
keeps the [example's file and receipt layout](examples/README.md) across runs.

```rust,ignore
let mut destination = Disk::open(folder)?
    .with_geotagging(track, options, max_photo_bytes)
    .on_published(|file, tagging| {
        // Enqueue the durable path and GPS outcome for the application.
        published.send((file.clone(), tagging.clone())).ok();
    });
let progress = import::receive(session, &camera.name, &mut destination, |_| true).await?;
```

Omit `with_geotagging` to publish the original. Allow memory for the input
and rewritten output in addition to the transfer buffer. Above-limit files,
unrecognized extensions, missing track matches and metadata errors keep the
original bytes. The callback reports the outcome after receipt persistence.
Use `lookup(camera, photo)` to obtain the durable path, byte count and stored
SHA-256 on later runs. It checks the receipt, output name and size. It does
not read the file to detect same-size edits. A missing output can be downloaded
again. Preserve a corrupt checkpoint or mismatched receipt for inspection.

The [import example](examples/import.rs) accepts a destination directory and
an optional GPX track. See [gallery and tethering](GALLERY.md) for other
connection modes.
