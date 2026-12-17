# Gallery, remote view and wireless tether

Camera Remote and XApp are Fujifilm app names used here to identify the
older and newer camera-side Wi-Fi protocols. The SDK connects directly to
the camera. Neither app is required. Use `open_detected` when the protocol is
unknown. [PC AUTO SAVE](README.md#pc-auto-save) uses a separate transfer flow.

These modules operate on an already-open `fujimod_ptp::Session`. Platform code
owns BLE handoff, Wi-Fi association, sockets, deadlines and reconnection. Keep
Nagle enabled on the command TCP socket: the existing `StreamTransport` writes
command and data containers separately and must not be replaced with a coalescing
writer. No module reads the environment or opens a socket itself.

`gallery::open` waits for camera-granted access and records advertised revisions before explicitly selecting legacy, legacy remote or XApp negotiation. `open_detected` returns those revisions and selects from advertised properties; `switch_gallery` handles subsequent mode switches. The first XApp gallery entry does not write DF00.
Legacy object handles are session-local positions `1..=D222`. XApp uses the
actual handle array from D621, bounded by a caller limit and checked against
D620. `switch_sd_card` writes the one-byte D244 slot, invalidates the old list
and reinitializes the XApp gallery. Empty SD card slots and rejected camera
operations return the original PTP error; callers can present that state.

XApp initialization performs DF28 negotiation, D226/D227 initialization, the
0x10000001 startup preview requests, filter-property discovery and import-date
request. The gallery retains the date payload and filter schema in `import`.
Use `ImportMetadata::descriptors` to read the active slot's folder choices
and supported ranges. The [libfuji sample](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fujiptp.h#L519)
shows size-prefixed PTP property descriptors. `apply_filter` accepts a PTP
value only when the descriptor allows its type and value. An unknown schema
still permits browsing. The date payload remains opaque.

`prepare_download` sets the requested representation before reading ObjectInfo:
XApp originals use D226=2, resized output uses caller-supplied u16 D22E and
D226=1; D227=1 requests real sizes. `finish_download` resets D227 and returns
XApp compression to 2. The returned size can still describe the original when
requesting resized output. `download_resized` reads bounded partial objects through a marker-aware JPEG parser and stops at the true EOI, skipping EXIF thumbnail payloads and entropy byte stuffing. It runs transfer-property cleanup on success and failure. Legacy resized output is not qualified and returns
an error before writes. Use `download_original` with the same `Destination` as PC AUTO SAVE.
It checks receipts, resumes by original identity, delivers bounded chunks and
restores transfer properties on completion, cancellation or error. Selected and automatic
transfer modes expose distinct DF01 requests and their event status, leaving
polling and transfer policy to the caller.

`remote::start` negotiates remote mode, retrieves property descriptors and
initiates open capture. Keep the returned `LiveView` token: `stop` sends that
exact transaction ID to TerminateOpenCapture. Connect event TCP port 55741 and
video TCP port 55742 after start. `VideoStream` reads an 18-byte header and bounded
payload with fragmented-read support. Header metadata remains opaque.
`EventStream` reads bounded PTP event containers. Failed or canceled reads poison
the stream so framing cannot silently resume halfway through a packet. Socket
reopening, liveness and camera-specific setup timing belong to the caller.

`tether::discovery` produces PCSS/1.0 UDP announcements for port 51562 using an
explicit interface address; the caller chooses its broadcast address and listens
on TCP 51560. `accept` incrementally parses DSC/DSCPORT/CAMERANAME and sends the
source-observed acknowledgment (including its trailing NUL). Validate the
advertised endpoint against the accepted network peer before opening the PTP
session. The codec does not imply trust in a LAN advertisement.

The [legacy location API](GEOTAG.md) supports a single prepared D500 write
and a dedicated experimental Camera Remote session. The latter runs against
a TCP loopback peer and still needs hardware verification. BLE GPS synchronization
lives in `fujimod-fuji-bluetooth`.

## Remote photography

Use `Client::camera_remote` with the BLE client name and local IPv4 address
for Camera Remote or XApp. The response marker can be constant across cameras.
Never treat it as a unique camera identifier. PC AUTO SAVE still accepts a
caller-chosen client GUID.

For direct legacy entry after access is granted, use `remote::start_legacy`.
For switching from the gallery use `remote::start`. Both retain the returned
descriptor bytes and offer legacy decoding through `LiveView::properties`.
Unsupported layouts leave the original bytes accessible. Call
`FocusGrid::focus` with one-based coordinates, then `unlock_focus` to release.
The X-T100 grid is 13 × 7. Other bodies need their own measured dimensions.
Use `shutter`, wait for the camera's capture events, then request
`last_preview`. Keep the token from `start_movie` for `stop_movie`.
An acknowledged command alone cannot establish that the shutter fired.

These legacy packet layouts follow the public
[command definitions](https://github.com/hkr/fuji-cam-wifi-tool/blob/master/lib/include/message.hpp),
[transactions](https://github.com/hkr/fuji-cam-wifi-tool/blob/master/lib/src/commands.cpp)
and [X-T100 grid](https://github.com/hkr/fuji-cam-wifi-tool/blob/master/tool/src/main.cpp)
from fuji-cam-wifi-tool. The fixed client prefix and IPv4 byte order follow
[FujiKit section 5](https://github.com/maam00/fujikit/blob/main/docs/FUJIFILM-PROTOCOL.md).
These are wire-level examples with scripted tests.

## Advertised-port wireless tethering

For the libfuji flow, create a `DiscoveryPlan` with
`DiscoveryProfile::AdvertisedPort`. Bind the TCP listener before broadcasting
the beacon. Supply the accepted stream, its actual IPv4 peer, a client name,
an approval predicate, a command connector, a deadline and cancellation to
`tether::connect_advertised`. Check the expected peer and allowed port in the
predicate. Names and the introduction GUID are untrusted. Use nonblocking
streams and keep TCP Nagle enabled.

The helper requires DSC to match the accepted peer before approval. It replies
with HTTP 200 and a trailing NUL, closes the invitation, waits 100 ms, then
connects once to DSCPORT. It sends the 82-byte introduction with a zero final
GUID word and opens session 1 with transaction 1. The returned `Advertised`
keeps both names and the session. It sends no gallery setup writes.

1. Call `tether::refresh` for the initial handles. Call `tether::poll` on your
   own schedule. A D20E change in D212 triggers one full handle refresh.
   `None` means no refresh and `Some(vec![])` means an empty result. Include
   existing objects when reconciling a missed notification. Apply an explicit
   object-count limit and a deadline to each call. Reconnect on an interrupted
   transaction or a rejected data header.
2. For each desired handle, call `tether::inspect`, check the size against
   free space and create a fresh temporary destination. Camera filenames can
   repeat. Treat them as display text and choose a unique local path.
3. Call `tether::receive` with the inspected metadata and the destination.
   The receiver checks the metadata before and after reading 1 MiB parts.
   On success, sync and publish the file. On error or cancellation, discard
   the temporary output. Matching metadata alone cannot detect a replacement
   with identical fields.
4. This passive flow leaves files in place. A list covering every store
   cannot establish that an object lives in a volatile buffer. Use
   `fuji::tether::Tether` for host-controlled shooting and explicit release
   of verified volatile captures.

Public protocol references include libfuji's
[invitation](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/discovery.c#L429-L484),
[connection timing and transport](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/cli.c#L265-L291),
[session setup](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L468-L521),
[introduction](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L625-L657),
[notification](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L207-L221)
and [download](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L137-L159).
This sequence applies only to the explicitly selected advertised-port flow.

## SDK tether discovery variant

`DiscoveryProfile::Sdk` adds the NUL-terminated beacon and six-line PCSS
invitation layout reported by
[Junsudo's GFX100RF notes](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md#10-wi-fi).
It validates NOTIFY, DSC, CAMERANAME, MX and SERVICE, permits the documented
arbitrary fourth line, and selects port 15740 explicitly. The advertised-port
profile continues requiring DSCPORT. Select the profile from the intended
connection flow; SDK endpoint discovery does not establish the subsequent raw
PTP initialization bytes on that endpoint.

`DiscoveryPlan` computes directed broadcast from the selected address and actual
contiguous netmask, including non-/24 networks. It rejects /31 and /32. Platform
code must bind the chosen interface for broadcasts, the listener and outbound
connections when LAN routes overlap. It also decides whether an advertised
endpoint is acceptable for the connected peer or an intentional relay.

The beacon terminator is independently corroborated by
[FujiKit's discovery message](https://github.com/Junsudo/FujiKit/blob/12a15fb4e7cd436bf0a8442fd6f2c340baf49259/Sources/FujiPTP/FujiDiscoveryMessage.swift).
These additions implement public protocol facts independently; no SDK binaries
or upstream implementation code were incorporated. Tests cover fragmented I/O,
invalid invitations, port selection and subnet calculations; hardware
qualification remains the source's GFX100RF report.

## Sources and license

Wire behavior is adapted from public MIT sources:

- [libfuji fuji.c](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c), [fujiptp.h](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fujiptp.h), and [discovery.c](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/discovery.c): gallery sequences, modes, filters, SD card slots, remote capture, video framing and PCSS discovery.
- [fuji-bridge session.rs](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/session.rs): XApp gallery and resize/real-size preparation.
- [FujiKit protocol documentation](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md): public hardware qualification and resized-length limitations.

The crate remains GPL-2.0-only. Upstream MIT notices for adapted code follow.
MIT License

Copyright (c) 2026 Daniel Cook

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
MIT License

Copyright (c) 2026 Thomas Marchand

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Compatibility and camera-offered transfers

Use `connect_camera_remote` for Camera Remote/XApp introductions. It waits 50 ms
between the acknowledgment and OpenSession, matching
[libfuji's initialization](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L493).
`connect` retains its existing PC AUTO SAVE timing. Neither API changes socket
Nagle settings. Gallery thumbnails now prime the exact handle with GetObjectInfo
immediately before the thumbnail request, following the public
[X100VI compatibility report](https://github.com/maam00/fujikit/blob/main/docs/FUJIFILM-PROTOCOL.md#56-downloading).

An unavailable or malformed XApp D620/D621 list falls back to standard
GetObjectHandles and validates the actual handles. Limits, changed counts,
transport errors and unrelated camera errors are not converted into fallback.
After `apply_filter`, fallback is disabled: returning an unfiltered list would
silently widen the requested scope. Zero, sentinel and duplicate handles fail
validation.

`receive_selected` implements the legacy camera-offered DF00=1 queue. An explicit
state-1 event offers handle 1 again; D222 is not used as its length. The receiver
enters DF01=1, reads the current ObjectInfo, transfers with the shared resumable
Destination, and preserves end-of-transfer events for the next offer. Existing
receipts avoid duplicate output, while the offered bytes are still consumed;
there is no invented skip-acknowledgment command. Offer, event-poll and per-object
byte limits bound the lifecycle. Empty polls do not repeat downloads. Camera exit
from state 1 completes the receiver; END, timeout and cancellation remain explicit
errors. Transfer property D227 is reset after failure or cancellation where the
session still permits commands. The caller owns session closure/reconnection.

This follows libfuji's
[handle-1 event routing](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L198)
and [selected-mode count restriction](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L522).
It does not claim the different client-requested mode 8 or XApp automatic mode 21
has the same queue protocol; their request/status primitives remain available.
Synthetic tests cover repeated handle 1, preserved offer events, duplicates,
cancellation, limits, thumbnail priming, malformed-list fallback, and timing.

XApp original transfers align every partial-read offset down to a 512-byte
boundary, including a resumed prefix and the offset after a short response.
Only bytes beyond the already stored prefix are written; progress counts those
new bytes. Empty or overlap-only answers fail immediately rather than looping,
and a response extending beyond the trusted original size is rejected before
writing. Failure still resets transfer flags and does not publish a receipt.
Legacy gallery and PC AUTO SAVE retain exact offsets. This behavior follows
[FujiKit protocol §5.6](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md#56-downloading),
which cites fuji-bridge's X100VI firmware 1.32 observation of slower unaligned
reads. Scripted tests cover unaligned resume, two short reads at the same aligned
offset, overlap suppression, no-progress/oversized rejection and legacy offsets.

## Capture dates before download

Some cameras report a placeholder date over Wi-Fi. [FujiKit section 5.5](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md)
records `2` in DateCreated on an X100VI. For a bounded selection of gallery
handles, call `gallery::inspect_original` and check `capture_time`. The SDK
requests up to 64 KiB of a JPEG or a 92-byte RAF header followed by up to
64 KiB of its embedded JPEG. It restores the transfer properties after each
inspection. A short prefix, unsupported format or absent EXIF can leave the
date unknown. Keep those files available for manual selection. No timezone
is inferred.

Use `Inspection::download` on the same camera and SD card slot. It rechecks
the handle's storage, format and original photo key before consulting the
destination. The saved list still uses the camera name, file name, original
capture-date string and size. EXIF is for browsing and geotagging only.

## Explicit multi-photo transfer

`download_batch` transfers an explicit selection from an already-open `Gallery`.
Build `BatchItem`s from `Inspection` or original `ObjectInfo` records and retain
their original identity. `BatchSelection` ties the handles to that gallery and
camera name. Limits reject excess items, duplicate/unknown handles, per-file size
and aggregate size before any I/O. Unnamed objects, folders and two originals
with the same filename, date and size are rejected before saving. Each item polls D212 for DF00 changes.
An empty poll retains the current gallery access. A reported state must be
full access (2) for legacy, remote access (6) or the corresponding image
view (11 for Camera Remote, 20 for XApp). Each transfer checks the prepared
original ObjectInfo before receipt lookup, resume or writing. A changed
identity or lost gallery access stops the batch. The batch never selects camera-side mode 8 or 21.

The callback reports whole-batch totals, saved/skipped counts and current-file
progress, and can cancel between transactions or files. Each item has a deadline;
timeout attempts transfer-property cleanup with a separate deadline. Ordinary
completion, cancellation and errors use the existing original-download cleanup.
A command interrupted in flight poisons the PTP session: cleanup may consequently
fail, and both errors are retained. Reconnect and reopen the gallery, inspect the
current handles, then rebuild the explicit selection. `Destination` verifies its
persisted original prefix and durable receipts, so completed photos are skipped
and interrupted files resume without trusting an old numeric handle. The same
rules apply to the legacy selected receiver's destination. Dropping the whole
future does not run asynchronous cleanup; callers should use its callback and
deadlines, or explicitly close the abandoned connection.

The public evidence distinguishes DF01 client requests from DF00 camera states:
libfuji's pinned [client and camera enums](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fujiptp.h#L112-L167)
define client mode 8 (camera selection) and 21 (XApp automatic transfer), but do
not define camera states 8 or 21. [DF41](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fujiptp.h#L108)
is named as remaining automatic transfers; no queue consumer is implemented in
that revision. [D220 processing](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L188-L205)
caches its value while only DF00=1 queues handle 1. These facts do not establish
handle enumeration, completion or acknowledgment for automatic transfer. The
low-level request/status methods remain available, with no inferred automatic
loop. Batch tests are synthetic and cover state/identity changes, receipts,
partial resume, cancellation, aggregate bounds and timeout cleanup.

## Fast browsing metadata

`MetadataReader::new(&mut session, Profile::XApp)` binds a fast-path decision to
that session. Keep the reader across the browsing loop and use `reader.session()`
for other operations on the same connection. `read(handle)` first requests
GetObjectPropValue (`9803`) for size (`DC04`), filename (`DC07`) and creation date
(`DC08`). Sizes accept exact 32- or 64-bit little-endian values; strings require
complete, valid PTP UTF-16 encoding. Names remain untrusted camera text, including
any path separators. An unsupported or malformed required property switches that
reader permanently to ObjectInfo. An unavailable date disables only date queries;
missing dates remain absent. Access, invalid-handle, busy and transport errors
propagate rather than silently changing strategy. Legacy profiles use ObjectInfo.
Use the caller's transport deadlines or `remote_session::bounded` to bound reads.

`BrowseMetadata` is only for browsing. It does not fabricate ObjectInfo fields or
replace the fresh original identity used by inspection, batch download, resume
and receipts. Its size reflects the current transfer representation; an
ObjectInfo fallback can report the camera's placeholder size until D227 is set.
Thumbnail and transfer APIs retain their existing ObjectInfo priming.

After configuring a resized XApp transfer, `resized_size_hint` optionally reads
`D802` through `9803`. It returns a hint only when positive and smaller than the
reported original. Unsupported/malformed values return `None`; unrelated camera
errors propagate. The caller can use this for display estimates. It neither
changes transfer settings nor shortens reads: `download_resized` continues to
require bounded reads and a parsed JPEG end marker.

Independent implementation references:
[fuji-bridge property reads and quick description](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/session.rs#L511-L580),
[per-session fallback](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/session.rs#L1979-L2008),
and [resized-size hint](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/session.rs#L2128-L2149).
These are optional XApp behavior, not evidence for legacy camera resizing.
Synthetic tests cover fast reads, 64-bit sizes, per-session and date-only fallback,
strict text decoding, response classification, legacy behavior and hint bounds.

## Lazy app gallery catalog

`Catalog::new(&mut session, &mut gallery, CatalogLimits { max_objects, max_page,
max_thumbnail_bytes })` borrows an already-open gallery and its streaming-capable
session. Construction validates the bounded handle snapshot and does no camera
I/O. The caller retains the updated Gallery when the catalog is dropped.

`load_page(offset, count, canceled)` loads only missing metadata at those indices
in the camera's handle list. Repeating a loaded page does no I/O. The existing
`MetadataReader` fast-path/fallback decision is retained for this session, even
across refresh and SD card changes. `entry_at` and `entry_by_handle` retrieve
loaded entries without I/O. No thumbnail is fetched implicitly.

`cached_page(offset, count, CatalogOrder::Newest)` orders loaded entries by valid
PTP capture wall clock, newest first. Tenths participate in sorting.
The optional zone is validated and ordering uses local camera time. Absent, malformed
or unsupported date forms appear last. Ties retain list order. Camera handle
ordering is never interpreted as time. Pages report `total`, `loaded`, and
`complete`. Until `complete` is true, the order covers only the loaded metadata. To obtain a global newest page, explicitly load
the bounded metadata pages once. Subsequent sorting and paging reuse the cache.
`CatalogOrder::Camera` preserves the original list order among loaded entries.

`thumbnail(&entry, canceled)` freshly primes the handle, compares its filename
and available capture date, then performs the existing profile-specific thumbnail
operation with a preallocation byte cap. Known finite ObjectInfo sizes are also
compared while the catalog has not changed transfer representation. DC04 sizes
and sizes after an original-mode inspection are not compared against default
thumbnail-priming sizes. `select(&entry, canceled)` performs a
fresh `inspect_original`, including its existing transfer-property cleanup, and
returns a `BatchItem` carrying the original ObjectInfo identity. Browsing size is
not used as original identity because transfer settings can change the reported
representation size. Batch download rechecks this identity again. Metadata cannot
detect replacement by an object with identical metadata.

`refresh(canceled)` invalidates cached entries before relisting. SD card switching
also invalidates before mutation. Failed switches leave an unusable snapshot.
Successful refresh/switch updates the borrowed Gallery. Entry tokens belong to
one catalog revision and cannot be reused after refresh, across catalogs or after
metadata errors. Legacy handles remain positional and session-local. XApp handles
come from the camera's current list. Do not persist either as camera-global IDs.
After any error that interrupts a PTP transaction, reconnect and reopen the gallery.
Refresh alone is for completed transactions whose snapshot became stale.

Cancellation is checked between metadata reads and before explicit operations.
Completed metadata remains cached when paging is canceled. The caller supplies
transport deadlines or cancels an in-flight future, which requires reconnection.

Use `catalog.download(&entries, camera_name, destination, limits, notify)` with
references to the chosen entries. Before each inspection the callback sees
the selection count and `total_bytes == 0`. Each inspection requests original
metadata with a deadline and resets transfer settings. It fetches no thumbnail
or file data. Once the original sizes are known, `download_batch` checks limits
and rechecks each identity before delivery. To supply your own inspected
`BatchItem` values, use `into_parts()` and call `download_batch` directly.

The catalog uses the
existing listing, metadata, thumbnail, inspection and SD card operations documented
and sourced above. Synthetic tests cover caching, date ordering, explicit previews,
selection, revision invalidation, fallback, cancellation and byte/page limits.

## Typed date and rating filters

`FilterDate::new(year, month, day)` validates a Gregorian calendar date.
`DateRange::new(start, Some(end))` encodes `YYYYMMDD-YYYYMMDD`.
Use `DateRange::new(start, None)` for the documented open upper endpoint
`YYYYMMDD-********`. Reversed ranges, impossible dates and wildcard lower
endpoints are rejected. These camera dates carry no time zone. Endpoint
inclusivity is unverified. Use `DateRange::from_value` to decode the current
PTP string from a descriptor.

`StarRatings::new([2, 3, 4, 5])` encodes the 16-bit mask `0x003c`.
Bits 0–5 correspond to ratings 0–5. The decoder rejects unknown bits and
other scalar types. Repeated ratings are harmless. The camera's interpretation
of an empty set is unknown.

Use `apply_typed_filter(session, gallery, TypedFilter::DateRange(range), max_objects)`
or pass `TypedFilter::StarRatings(ratings)`. The active SD card slot's
descriptor must allow the operation. With an active catalog use
`Catalog::apply_filter`. A local validation failure keeps the current page.
A write attempt invalidates the old handles, cached entries and selection
tokens before sending the command. Subsequent refreshes require D620 and
D621 for that SD card slot, including when rebuilding the catalog from
the same gallery. This prevents an unfiltered fallback after a failed write
or an unavailable filtered list. Tests cover descriptor refusals
before writes and handle refreshes after writes. The date forms and rating
mask follow [libfuji's property definitions](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fujiptp.h#L78-L87).
The `GetImageImportDates` response remains opaque.

`SelectionStatus::changes` retains every D212 property update in wire order,
including duplicates and unknown codes. Summary fields hold the last occurrence
from that response or `None` when absent. DF41 reports a count. The current
[automatic transfer declarations](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fujiptp.h#L108-L146)
do not establish how to identify and acknowledge the next image in the queue.

## Streaming resized JPEGs

Use [resized batches](RESIZED_BATCH.md) to save a selection with independent
receipts for each requested rate.

`download_resized_to(session, handle, options, open, notify)` delivers an XApp
resized JPEG to a caller-owned `ResizedSink`, retaining only a bounded partial
response and constant JPEG parser state. `ResizedOptions` contains the caller's
D22E rate, maximum output bytes and partial-request size (at most 1 MiB).
`open` receives ObjectInfo for naming/validation, but its size may describe the
original. Resized output must use separate storage from original receipts and
resume files. No resized offset-resume behavior is inferred.

Implement `ResizedSink::write` to append to an unpublished temporary file and
`finish` to durably publish it. Drop must discard unfinished output. Only bytes
through the JPEG EOI reach the sink. Embedded thumbnail markers, marker
lengths, byte stuffing and split markers are handled incrementally. Successful
transfer-property cleanup precedes `finish`, so cleanup failure cannot publish
an apparently successful resized download. A sink write failure stops further
partial requests and still attempts transfer cleanup.

The progress callback receives bytes delivered and the configured byte limit. Return false to cancel before setup,
between completed PTP transactions, or after the final chunk. Cancellation drops
unfinished output and resets transfer properties. Transport calls still need
adapter deadlines. Dropping the entire future cannot run asynchronous cleanup.
Call `finish_download` on a usable session, or reconnect after a poisoned one.

`download_resized` remains the allocating convenience function over this same
implementation. `jpeg_end` uses the same parser. Tests cover every chunk size
through the synthetic JPEG, trailing padding, cancellation, output bounds,
publication failure prevention and existing buffered fixtures.

XApp setup
and partial-transfer behavior follow [FujiKit sections 5.5–5.6](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md)
and [libfuji's download implementation](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L911-L945).
Legacy resizing, legacy GPS negotiation, and an automatic XApp queue receiver
still need verified wire sequences.

## Camera battery level over XApp Wi-Fi

`Negotiation::xapp_battery` retains the last battery-bearing D212 response
seen while waiting for gallery access when the negotiated profile is XApp.
It costs no extra transactions. Use `XAppBattery::from_events(&changes)` for
an existing XApp event batch. The last occurrence of each code in that batch
wins. An older D242 value cannot mask a newer 5001 sample in a later batch.

For an explicit refresh after gallery setup, `gallery.xapp_battery(session)`
reads D242 (two bytes) and 5001 (one or two bytes) without draining D212.
DevicePropNotSupported leaves that indicator absent. Invalid widths, transport
errors and other responses fail the refresh. Legacy profiles refuse before I/O.

`fraction()` estimates the remaining battery charge using D242 steps 6 through 11 (0.1, 0.2,
0.4, 0.6, 0.8 and 1.0), then falls back to 5001 steps 1 through 3 in thirds.
Unrecognized levels remain raw and yield no estimate. Never use this as an
exact charge measurement or apply it to USB tether descriptors.

The [published XApp mapping](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/session.rs#L201-L215),
[event reads](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/session.rs#L578-L591)
and [Wi-Fi setup reads](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/session.rs#L1034-L1054)
are the basis for this interpretation. Tests use scripted sessions.
