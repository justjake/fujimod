# FujiMod Companion

The first target is an iPhone receiving photographs from an X70 1.10 or X100T
1.11. The camera starts PC AUTO SAVE. A SwiftUI shell owns location access and
Photos delivery. A portable Crux core manages the shooting session and uses
`fujimod-fuji-wireless` for registration and imports.

## Development plan

- Depend on the camera SDK's resumable import interface.
- Exercise the receiver with a local peer and test interrupted imports,
  capture-time location matching and Photos delivery.
- Qualify background reception on a locked, stationary iPhone separately from
  simulator tests. Stock PC AUTO SAVE runs in playback. Transferring while
  shooting requires a separate service on the camera.
