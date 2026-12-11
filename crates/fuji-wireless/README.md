# fujimod-fuji-wireless

Fujifilm's Wi-Fi protocols over byte streams the caller opens. The crate holds
no sockets and no runtime, so the same code runs in a phone app, on a desktop
and in tests.

## Connection

A client connects to the camera's TCP port 55740 and sends an 82-byte
request: length, type 1, protocol `0x8f53e4f2`, a 16-byte client GUID and the
client's name in UTF-16LE. The camera answers type 2 with its GUID and name,
or type 5 to refuse. From then on the stream carries PTP containers exactly as
USB does (`fujimod_ptp::StreamTransport`), and the session opens with
transaction 1.

## Camera state

`GetDevicePropValue(0xD212)` returns the properties that changed since the
last call: a 16-bit count, then a 16-bit code and 32-bit value for each.
`0xDF00` is the camera's state and `0xDF01` the client's.

## PC AUTO SAVE

The camera joins the network, broadcasts `DISCOVER` and imports into the
registered PC. Once it opens the PTP connection to the PC's client, the
camera's state is 3. The client sets its own state to 3, echoes
`0xDF23` (the PC AUTO SAVE protocol version) and enables exact file sizes
(`0xD227` = 1), then lists, describes and downloads the objects the camera
offers.

## Tests

Unit tests run the protocol against scripted camera bytes. The integration
test opens an emulated X100T 1.11 from its update file alone, with the
emulator's virtual PC on the access point. The virtual PC answers the
camera's discovery and registration, and its loopback bridge carries the
library's connection to the camera's port 55740.
