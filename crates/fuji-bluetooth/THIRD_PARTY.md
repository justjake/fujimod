# Public protocol sources and licenses

This crate is GPL-2.0-only. MIT notices for adapted source follow unchanged.

- [fuji-bridge BLE implementation](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/ble.rs): UUID table, advertisement and secure status/backup flow basis.
- [furble](https://github.com/gkoh/furble/tree/0cac22aacc3d9ef250be40849118af78a5f39f27/lib/furble): Fujifilm.cpp/.h, FujifilmBasic.cpp and FujifilmSecure.cpp; shutter/focus, GPS layout and registration.
- [FujiKit](https://github.com/maam00/fujikit/tree/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/BLE): FujiBLE.swift, FujiBLERestore.swift and BLEBackupPayload.swift; restore framing/handshake, standby advertisement and AP-state interpretation. Protocol claims remain qualified by its documentation.
- [fffw](https://github.com/tiredboffin/fffw/tree/ccee949884a6dad10095231441e4d608c10e59f0/ffbt): public GATT tables and README consulted for capability boundaries; no unpublished implementation used.

## fuji-bridge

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

## furble

MIT License

Copyright (c) 2020 Guo-Rong Koh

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

## FujiKit

MIT License

Copyright (c) 2026 Dial In contributors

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

Activity/vitals payload support independently implements the format descriptions
in [fffw's Bluetooth wiki](https://github.com/tiredboffin/fffw/wiki/Notes-on-Bluetooth)
(page last edited May 5, 2025), and the JSON field examples in
[tiredboffin/fffw](https://github.com/tiredboffin/fffw/tree/ccee949884a6dad10095231441e4d608c10e59f0/ffbt/camera).
No sample identifiers or upstream implementation code were copied.
Movie-mode documentation references
[iinde/slr-remote](https://github.com/iinde/slr-remote/tree/78d0130ee5dc7967cfe729cc266dc16d22826e2c),
README and `firmware/lib/core/src/modes.cpp`, as behavioral evidence only.

Optional `device` APIs are independently implemented from public protocol facts
in [mwgo/FFSync](https://github.com/mwgo/FFSync/tree/886c61be52ae4693df9c82f56b93c7fe55cb2f29)
(MIT, copyright 2026 Marcin Wojas): `FujifilmGeo.kt`, `CameraLinkService.kt`
and `FujifilmGeoTest.kt`. Lens-read UUIDs and usage reference
[ggfplanet/FrameWinder](https://github.com/ggfplanet/FrameWinder/tree/921cda9e4a5271bb14b4a30bb6618d8439aa1c8c),
`Sources/FrameWinderCore/CameraBLEUUIDs.swift` and `CameraBLESession.swift`.
No upstream implementation code was copied for these APIs. The speed field
from FFSync is confined to the explicit XApp operation. Default GPS writes
retain the furble layout. Power state remains opaque.
