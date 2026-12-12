# Boot chain (located evidence, offline)

Firmware: `FWUP0011.DAT` 2.22, SHA-256
`d51108e476e1028a18472df2797c8d81a22736e0b90a48b02b0ddc278ba91fba`.

- The container begins with a `LENGTH=... C5931 VER=C5931-v98 DVR=2.22` header
  listing sections in order: `ND1`, `IPL`, `PTBL`, `A9262`.
- The IPL is 131072 bytes at container offset `0x01386600`. Its reset vector
  area is consistent with the upstream `reset_release` checks at `0x3fff0000`
  (`e59ff018`) and `0x3fff0020` (`0x00011800`).
- `scripts/verify_xa3_ipl_handoff.py` loads the IPL at `0x23000000` and runs
  from `0x23000190`. A status bit at `0x30000920` lets the stock IPL leave its
  hardware wait loop; the storage read call is replaced with a synthetic
  response at `0x418`. With a successful read the guest reaches
  `0x23000190`; with a failed read it stops at `0x00000060`.
- The reconstructed main executable unpacks from the first payload with a
  Sanyo LZSS profile and hashes to
  `ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9`.
  Its T-Kernel application task entry is `0x0000F980` and reset entry
  `0x00002000`. ND1 starts at container block `0x9800`-relative sector
  addressing; resource routines were located at `0x0002551C` and `0x00025C90`.

**Boundary:** this reproduces stock firmware paths under a simulated storage
service. The Boot ROM is not executed, no physical SD card is read, and no
claim about cold-start or modified-image loading follows. The upstream
`sd-boot-v1-stock-boots-in-emulator` pass names have no public trace or
configuration to re-run, so they are not treated as evidence here.

A real body at firmware 2.21 (lens 1.11) was observed to power on normally.
A byte comparison of 2.21 and 2.22 showed identical IPL, ND1, PTBL and A9262
sections and a different main payload. This is a `measured` observation about
that one body only.

## Physical capture notes (not performed here)

Ordinary USB PTP declares events `4002–4009`; no physical MENU/OK or
shooting-wait event was seen over that interface. Confirming the menu-open
command and the standby event order requires a capture method that exposes
those controls. Until then the rewritten key bytes at `0x0001DCC4` /
`0x0001DCC8` (CB49→CB4A, CB09→CB0A) remain `inferred`.
