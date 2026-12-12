# PC AUTO SAVE import

On a trusted local Wi-Fi network, start registration before selecting PC AUTO
SAVE SETTING on the camera. Choose FUJIMOD and confirm registration there.
Then run the listener before starting PC AUTO SAVE from playback.

```sh
cargo run -p fujimod-fuji-wireless --example import -- --register
cargo run -p fujimod-fuji-wireless --example import -- --listen DIRECTORY
```

The listener accepts one offer. It requires UDP and TCP 51542 for registration
or 51541 for import, checks the announcing and callback IP addresses against
DSCADDR, and connects to TCP 51540 to send NOTIFY. Matching an IP address
does not authenticate a camera. The callback reader expects the observed
DSCMODEL or DSCPORT final header. Use the direct address form when another
service already handles discovery and registration:

```sh
cargo run -p fujimod-fuji-wireless --example import -- HOST:PORT DIRECTORY
```

Optional geotagging takes a GPX track, fallback UTC offset and clock correction
in seconds (a camera running 30 seconds fast needs `-30`):

```sh
cargo run -p fujimod-fuji-wireless --example import -- HOST:PORT DIRECTORY track.gpx -18000 -30
```

The example keeps the socket’s default Nagle behavior, retries connection for up to ten minutes, and
sets 30-second socket I/O deadlines. Run it again after interruption. It uses the
shared `import::receive` state machine rather than duplicating the wire protocol.

Files use a SHA-256 identity prefix and a sanitized camera filename. The identity
contains the PC AUTO SAVE camera name plus the original `Photo` (filename, capture time and
original size), so different named cameras or photos do not overwrite each other. Keep camera names
unique; the receipt contract intentionally uses the PC AUTO SAVE camera name.
Output publication is create-new; a matching existing output is accepted only
after size and SHA-256 verification, allowing recovery between publication and
receipt persistence. A conflicting file is never overwritten.

`.fujimod-import/` stores original `.part` files, atomic JSON checkpoints and
receipts. Every chunk is synced before its checkpoint is atomically replaced.
Resume rehashes the saved prefix before accepting its offset, truncates any
uncommitted tail, and refuses corruption. Receipt lookup checks identity, output name and size without rereading image
contents. The stored SHA-256 is used for publication-conflict recovery. Receipts
retain the camera's original identity and size even when geotagging changes the
output size. After a durable receipt, duplicate unmodified originals and checkpoints are
removed. Distinct originals from changed geotagged outputs remain available for
recovery and manual archiving. Original output digests reuse the transfer’s SHA
state; changed output digests are computed from the tagged bytes already in
memory. Use one importer per
output directory. Metadata identity is not a camera-provided content hash.

Geotagging uses the embedded EXIF time/offset when available and a maximum
five-minute track interval. Existing GPS is preserved. Skips and unsupported
metadata preserve the original bytes and print a reason. The geotagging library
validates GPS and MakerNotes after writing; append-based metadata writes retain
old metadata bytes. Network transfer remains chunked; optional geotagging loads
one completed supported photo into memory, limited to 256 MiB. Movies and larger
files are copied unchanged.

Files are synced before publishing receipts; directory entries are also synced on
Unix. Other platforms use the filesystem's atomic rename/no-clobber behavior and
file syncing. A power loss still requires the filesystem to honor these operations.

Synthetic persistence tests run without a camera:

```sh
cargo test -p fujimod-fuji-wireless --example import
```

## Direct Wi-Fi commands

Use the `wifi` example after joining the camera's network and choosing the
corresponding mode on the camera. Supply the camera's IPv4 address, the local
IPv4 address on that network and the client name shown on the camera. For a
Bluetooth-registered device use the registered name. Each invocation opens a
new session. The camera may require restarting wireless communication.

```sh
cargo run -p fujimod-fuji-wireless --example wifi -- --help
cargo run -p fujimod-fuji-wireless --example wifi -- "$CAMERA_IP" "$LOCAL_IP" "$CLIENT_NAME" list 0 20
```

Replace `list 0 20` with one command from the table.

| Command                                                 | Behavior                                                                                                                                                           |
| ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `list OFFSET COUNT`                                     | Read a zero-based page of 1–100 metadata records in camera order.                                                                                                  |
| `list-dates RANGE OFFSET COUNT`                         | Apply an XApp date filter such as `20260602-20260813` or `'20260602-********'`, then read one page.                                                                |
| `list-stars RATINGS OFFSET COUNT`                       | Apply an XApp rating mask, then read one page. For example, `345` selects three, four and five stars.                                                              |
| `newest COUNT`                                          | Load metadata for the current SD card slot once, then show the newest 1–100 records by capture time. Unknown dates appear last.                                    |
| `thumbnail HANDLE FILE`                                 | Save a thumbnail up to 4 MiB.                                                                                                                                      |
| `resized HANDLE RATE FILE MAX_BYTES`                    | Stream a resized XApp JPEG to a new file under an explicit byte limit. Supply a rate supported by this camera.                                                     |
| `download HANDLE EXPECTED_FILENAME DIRECTORY MAX_BYTES` | Check the current name, inspect the original and save through the resumable file destination.                                                                      |
| `receive DIRECTORY`                                     | Receive the legacy camera-offered queue in state 1. Start image selection on the camera first.                                                                     |
| `frame legacy FILE`                                     | Start legacy direct remote shooting and save one live-view frame. Use `gallery` to enter from a legacy remote-capable gallery or `xapp` for direct XApp live view. |
| `capture legacy PREVIEW_FILE`                           | Request **one exposure** and save the returned preview. Use `gallery` to enter from a legacy remote-capable gallery.                                               |

Handles accept decimal or `0x` hexadecimal. They can change between sessions.
Use the name from the current listing for a download. A name can repeat across
folders or SD cards. For a review-and-import UI, retain one
[gallery catalog](../GALLERY.md#lazy-app-gallery-catalog) throughout selection.
A global newest query can take substantially longer than a single page.
The example limits a gallery to 100,000 handles and each invocation's operation
to 30 minutes. Individual original transfers have a ten-minute deadline.
Use a private directory for downloads and new paths for previews. A preview
file is separate from the camera original. If capture fails, check the camera
before requesting another exposure. The shutter may already have fired.

### Stream a resized XApp JPEG

After listing the current gallery, choose its handle, a camera-qualified resize
rate, a new output file, and a byte limit from 4 to 4,294,967,295.

```sh
cargo run -p fujimod-fuji-wireless --example wifi -- \
  "$CAMERA_IPV4" "$LOCAL_IPV4" TESTAPP \
  resized 0x10000009 2 ./preview.resized.jpg 16777216
```

The camera determines which rates are available. This command
requires XApp gallery mode and a JPEG whose current filename still matches the
listing. It streams at most 1 MiB per request, stops at the actual JPEG EOI, and
uses the caller’s byte limit because the reported size can describe the original.

The temporary file lives beside the requested output. Transfer-property cleanup
must succeed before publication. The file is synchronized and published without
replacement. On Unix the containing directory is also synchronized. If a file
appears at the output path during transfer, publication fails without changing
it. Failed/abandoned transfers discard the temporary file. No original-photo
receipt or resume record is created, and resized output cannot satisfy an
original download receipt. Use a separate preview directory for these outputs.
The 30-minute operation deadline applies. Interrupted previews start over. A directory synchronization failure can be reported
after publication. Inspect the output before choosing another new path.
