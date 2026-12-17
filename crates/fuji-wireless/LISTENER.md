# Synchronous PC AUTO SAVE listener

`discovery::listener::Listener` promotes the import example's socket adapter to
reusable `std::net` code. The discovery codec and its wire messages are unchanged.

```rust,ignore
use fujimod_fuji_wireless::discovery::{Purpose, listener::Listener};
use std::time::Duration;

let mut listener = Listener::bind(Purpose::Import, "FUJIMOD")?;
let camera = listener.wait(Duration::from_secs(600), || canceled())?;
// camera.offer.camera is the validated camera IPv4 address.
// camera.request.camera_name/model retain callback identity.
// Open the subsequent PTP connection using the separately configured PTP port.
```

`bind` uses the purpose's standard port on all IPv4 interfaces.
`bind_at(purpose, name, SocketAddrV4, notify_port)` supports a specific local
interface and explicit test ports. With local port zero, TCP is bound first and
UDP uses that same allocated port. Both sockets exist before a NOTIFY is sent.
Changing `notify_port` changes the TCP destination, not the codec's observed HOST
header. DSCPORT is only used to recognize the final import header; it is not
interpreted as a PTP port.

Importer names must be 1–26 printable ASCII characters (the PTP name limit) without whitespace,
and cannot be `*`. Validation precedes socket binding. Discovery packets for a
different importer, oversized packets and DSCADDR/source-IP mismatches are
ignored. Only callbacks from the selected offer's camera address are accepted;
malformed, incomplete closed and wrong-purpose callbacks are discarded. Peer
addresses and parsed identity are returned in `Camera`. This is protocol
validation, not authentication.

One overall deadline spans discovery, notification and callback, including
slow/fragmented reads and writes. After a matching offer, `wait` additionally
limits the combined notification/callback handshake to 30 seconds.
`wait_with_handshake_timeout` lets the caller choose that limit. Idle UDP waits check cancellation every 250 ms.
Nonblocking stream reads and writes check every 10 ms. The
native notification connection is async and checks cancellation every 10 ms;
its single connection attempt shares the handshake deadline. On non-native
platforms the blocking connect remains bounded by the remaining deadline. The cancellation callback itself must return promptly.

Cancellation is `io::ErrorKind::Interrupted`, deadline expiration is `TimedOut`,
and camera notification refusal is `InvalidData`. A call does not retry failed
notification handshakes. The caller can call `wait` again while retaining the
bound sockets. Dropping the listener releases both sockets. Nagle settings are
unchanged. No environment reads or additional dependencies are used.

Loopback tests cover registration/import, fragmented headers, mismatched offers,
wrong-purpose callbacks, name rejection, idle cancellation, and overall versus
handshake deadlines during a slow notification response. They exercise synthetic
protocol peers, not hardware qualification.

`wait_approved(timeout, handshake_timeout, approve, canceled)` adds caller
approval. `approve(&Discover, peer, None)` runs before NOTIFY; returning false
ignores that offer without contacting the peer. After parsing the callback,
`approve(&Discover, peer, Some(&Request))` runs before its answer; denial returns
PermissionDenied and closes without accepting registration/import. Both hooks
must return promptly. Existing wait methods intentionally accept both stages.

## Known camera address

On native systems, call `Listener::contact` with a single camera IPv4 address,
an overall timeout, a callback approval function and a cancellation function.
This works without receiving UDP discovery. Start the matching registration
or playback operation on the camera. Only the initial TCP connection is
retried while the camera joins. After NOTIFY, the normal callback address,
purpose and approval checks apply. Match the registered camera name on import.
The address and name alone do not authenticate the camera.
