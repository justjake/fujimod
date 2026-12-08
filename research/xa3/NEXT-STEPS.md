# Next steps

The X-A3 work is a research handoff, not a modification. The open questions
are ordered below by evidence value. Do not skip identification and physical
qualification steps.

## 1. Close the boot-handoff question on the upstream side

The upstream progress file marks `sd-boot-v1-stock-boots-in-emulator` as
`pass`, but at public commit `215884b` the only published evidence is a test
name and the word `pass`; `boot_rom` is `null`. The local IPL handoff
reproduction starts with the stock IPL already installed and models storage
responses, so it does not close this gap.

Ask for (or supply, if available):

- the run configuration associated with that `pass`, including the first PC
  and first instruction;
- the origin and identity of the initial ROM / loader / SD image;
- a replayable trace from the emulator entry point.

Until then, describe the result as "stock IPL stage handoff reproduced
offline", not "X-A3 boots from SD".

## 2. Qualify physical boot before any write experiment

One body has been observed at firmware 2.21 (lens 1.11) booting normally into
shooting mode. Firmware 2.21 and 2.22 share identical IPL, ND1, PTBL and A9262
payloads; only the main payload differs. The 2.21 IPL passes the same offline
handoff check.

- Obtain same-model Boot ROM evidence from SD, or a reproducible physical
  result, before attempting any card boot.
- The FujiMod recovery page currently lists X-A3 2.22 under official firmware
  downloads but reports no recovery recipe, SD cold-start key combination or
  green-LED diagnostic image for this model. No such card was generated here.
- PR [#960](https://github.com/justjake/fujimod/pull/960) is a draft emulation
  proposal using an ARM946E-S stand-in; its model assumptions are explicitly
  unmeasured. A boot chain that works in that stand-in is not physical proof.

## 3. Capture the real MENU/OK event sequence

The shooting-menu command chain is well mapped offline (`CB49 → CB4A`,
`CB09 → CB0A`, callback `0x00147178`, descriptor `0xC0D932A0`, mailbox type
`0x0104`, suspend bit `0x20000`, timer slot 3 refresh at 90,000 counts). The
physical event order is still unknown.

A useful capture should record, for one press and release:

- bytes received at `0x001C6F1C` from `0x3008C114`;
- command values before rewriting at `0x0001DCC4` and after at `0x0001DCC8`;
- active descriptor `0xC120EE44`, application state `0xC12048C4`, bit-17
  event and the menu descriptor submitted at `0x0004ECF4`;
- if `0x003ECC44` is seen, its layer parameters and the frame where the title
  becomes visible.

The camera's USB PTP interface declares only events `4002`–`4009` and does not
expose physical keys. Do not assume a normal USB cable can supply this
capture.

## 4. Close the file-lifecycle and mod-target gaps

The update-file chains are reproduced offline, but no path from an arbitrary
file on the card to executable memory is proven. Required pieces: directory
lookup, file read, executable memory, calling convention and safe return.
Correlate with upstream `card-files` (stale) and `mod-target` (not-run) tracks.
Any memory-handle observations must be labeled `located`, not `measured`.

## 5. Validate graphics on hardware or explicitly mark it as a model

The graphics traces reach software-reconstructed contour and mask data, but
device consumption and LCD pixels are unverified. The candidate X-A3 register
base `0x301D0000` differs from the upstream EXR II GPU model's `0xFFF78000`;
no register correspondence has been established. Do not present the generated
SVG as an X-A3 screenshot.

## 6. Contribute in small, tested increments

The first PR should be this source-only research package. After review:

- promote catalog facts only through their generators and inputs, never by
  editing `.generated.json` files;
- attach evidence with the catalog's `Evidence` vocabulary and firmware IDs;
- keep emulator models program-independent — register accesses, modeled peers,
  external inputs, virtual time and DMA only;
- open follow-up PRs separately for any current-runtime API port.

## 7. Do not conflate research with a recovery path

A stock DAT, a rebuilt ELF, a reference ROM or an experimental SD image is not
a verified recovery path. Do not ship or recommend one for an X-A3 body until
the steps above are closed with physical evidence.
