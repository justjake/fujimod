# Standard PTP/IP 1.0

`ip` implements standard PTP/IP packet framing on two caller-owned async byte
streams. It is separate from `StreamTransport`, which carries USB-style PTP
containers and is used by Fujifilm's custom Wi-Fi protocol. Do not select this
transport merely because a device listens on port 15740. No Fujifilm model or
firmware is qualified by these scripted tests.

Call `ip::initialize(command, event, &initiator, limits)` after opening both
sockets. It sends InitCommandRequest with the explicit GUID, UTF-16 friendly
name and protocol version; validates InitCommandAck; then binds the event
socket with InitEventRequest and the responder's connection number. The returned
`CommandChannel` implements `Transport` and works with `Session::open`, ordinary
operations and `Session::close`. `Responder` retains the camera's identity,
connection number and version. InitFail returns an error containing its reason.

The command channel buffers a Command until the next Data send or receive
reveals the direction. Uploads use operation phase 2; receive/no-data operations
use phase 1. The command channel implements
[`StreamingTransport`](STREAMING.md). Use `Session::download_to` for large
objects. StartData supplies the size to the sink before delivery. Each Data
or EndData packet is checked for transaction and remaining length before
its payload reaches the sink. A sink failure requires reconnecting.
`Session::upload_from` reads one packet at a time, using a payload buffer of
at most 1 MiB. Even a zero-length upload sends its terminal packet.

`Limits::packet_bytes` bounds each incoming packet and `Limits::data_bytes`
bounds the entire data phase in both directions. Raise the latter explicitly
for RAW files above 64 MiB. An unknown-length sentinel is rejected. Ordinary
`Session::call` uses the same validation and collects the payload in memory.

Poll `EventChannel::next_event` independently while command transactions run.
It decodes events and answers incoming Ping with Pong. The command channel also
answers Ping while reading; its idle `ping` method sends a probe and waits for
Pong. Packet-count limits stop endless keepalive traffic. It permits one
outstanding transaction and does not multiplex command calls.

All incoming packet lengths, data lengths, names, control parameter counts and
packet counts are bounded. Invalid framing, transport failure or cancellation
during I/O poisons the affected channel. Reconnect rather than resuming midway
through a packet. A normal PTP error response completes its transaction and does
not poison framing. Peer cancellation is reported and requires reconnect;
resynchronization and outbound cancellation are not implemented.

The platform adapter owns socket creation, deadlines, interface binding,
connection policy and concurrent event scheduling. This module reads no
process environment, selects no runtime, and changes no socket options.

## Protocol provenance

This is an independent Rust implementation of public packet formats, consulted
against [libgphoto2 ptpip.c](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/ptpip.c)
and [ptp.h](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/ptp.h).
Those references identify PTP/IP 1.0 initialization, operation direction flags,
packet types, data framing and event layout. No source implementation was copied
or translated; the crate remains GPL-2.0-only. The C reference's permissive
handling of truncated packets is not carried over.

Scripted sockets exercise fragmented reads/writes, Unicode names, session open
and close, both transfer directions, exact terminal lengths, event delivery,
keepalives, malformed packets, limits and canceled reads. Tests establish codec
behavior, not camera compatibility.
