# X-H1 2.15 (xh1-215) X-Processor Pro flash reader

A staged runtime flash-reader artifact for the X-H1 2.15 update image
(`FWUP0015.DAT`, 54,407,600 bytes, SHA-256
`98187635e5b3e8356fbd9ad91d2d9b45863f2b451d8ce04f3a418d06e99646d0`), the first
X-Processor Pro body. It is built with the public `artifact-build` flow and
needs no workflow change.

| File                | Bytes | SHA-256                                                            |
| ------------------- | ----- | ------------------------------------------------------------------ |
| `flash-reader.bin`  | 128   | `3446f1ee5d25f14d4caccc7cd5eae7f969329b4be25fe285eb11e6ca94b33e4b` |
| `flash-reader.json` | 1,793 | `c5ea6e3faac9057cb508606652eee35863f86541485084dbdffb530c9e4b1a45` |

The pair belongs at `runtime/xh1-215/flash-reader.json` and
`runtime/xh1-215/flash-reader.bin` in the served runtime tree, advertised by an
`xh1-215` entry in `runtime/catalog.json` with
`"flash_reader": "runtime/xh1-215/flash-reader.json"`. `flash-reader.bin` is
build output, not committed here: `prepare.py` reproduces it byte-for-byte (as
`helper.bin`) and the artifact build stages it into the runtime tree.

## Facts the payload declares

| Fact                   | Value                                                                                     |
| ---------------------- | ----------------------------------------------------------------------------------------- |
| Executable reservation | `0x700000`, 64 KiB (`XN=0`, `AP3`, `TEX4 CB1` from the live L1 page table at `0x10c000`)  |
| Entry                  | `0x700000`                                                                                |
| Request object         | `0x700040`, 16 bytes `{1, source, size, destination}`                                     |
| Result object          | `0x700050`, 24 bytes `{ok, status, calls, source, size, destination}`                     |
| Stock reader           | `flash_read_wait` at `0xc7ef48`, size 52, called as `flash_read_wait(dest, src, size, 1)` |
| Callback slot          | `0x113c55c` (empty; the `CMD`-prefixed handler slot), dispatcher `0xc4e0c0`               |
| Uncached alias         | `0x40000000` (hardware-confirmed)                                                         |
| Bulk window            | `0x18000000`, 512 KiB per read, 32-byte alignment                                         |

`flash-reader.json` also carries the four stock code checks the workflow
validates before it writes anything (`0xc7ef48` read wait, `0xc7f178` read,
`0xc7e3bc` transfer helper, `0xc7fa48` read-mode selector), the control chunk
hash (`94538232…`), and the callback's `cache_churn` window.

## Why the helper is exactly 64 bytes

The camera executes only the first two 32-byte instruction-cache lines of the
reservation. A helper longer than 64 bytes wedges the camera at the first
`CMD PROBE` command: instruction fetches past the second line read stale zeros
and run a NOP sled. `require_published` compares only the D-side image through
the uncached alias, so it passes and no cache churn ever runs; an explicit
`ICIALLU` did not help. Two lines is therefore a hard build constraint, and
`prepare.py` refuses an image that does not fit 128 bytes (64 bytes of code
plus the two ABI objects and the literal pool).

The 64-byte helper (`helper.S`) is 16 instructions:

```
    push {r4, lr}
    add  r4, pc, #0x34           @ r4 = 0x700040, the request object
    ldm  r4, {r0, r1, r2, r3}    @ 1, source, size, destination
    mov  r0, r3                  @ flash_read_wait(dest, src, size, 1)
    mov  r3, #1
    ldr  r12, literal            @ 0xc7ef48, from the literal pool at 0x700068
    blx  r12
    str  r0, [r4, #20]           @ result+4: status
    ldm  r4, {r1, r2, r3, r12}   @ reload the request words
    strd r2, [r4, #28]           @ result+12..16: source, size
    str  r12, [r4, #36]          @ result+20: destination
    ldr  r0, [r4, #24]           @ result+8: call counter
    add  r0, r0, #1
    str  r0, [r4, #24]
    mov  r0, #0
    pop  {r4, pc}
```

The `ok` word (`result[0] = 1`) and the initial counter are baked into the
image, and the helper increments the counter and echoes source, size and
destination on every call. It therefore satisfies the _unmodified_
`crates/workflows/src/flash/xpp.rs::read_chunk` contract, which requires
`result[0] == 1` and `result[8] == calls + 1`, without the host seeding the
result object first. A shorter 52-byte variant, which only wrote the status
word, was what hardware testing used; it needed a host-side seeding patch and
is not proposed here.

## Verification

- The public builder stages the pair and validates it against the published
  flash contract:
  `cargo run -p fujimod-workflows --features artifact-build --example flash_reader_build -- stage.json`.
- `prepare.py` regenerates every build input from the stock update image and
  reproduces the 128-byte helper byte-for-byte (`helper.bin` =
  `flash-reader.bin`, hash above). The served `flash-reader.json` is staged by
  the public builder from `manifest.json`/`callback.json`.
- The committed `flash-reader.json` names its image `flash-reader.bin`, which
  is build output and not committed. `flash_reader_plan` and `flash_backup`
  validate the image bytes, so they take the staged runtime pair, not the
  research copy:

  ```sh
  python3 research/xh1-215-flash-reader/prepare.py --dat FWUP0015.DAT --catalog catalog --out build/xh1-215
  cargo run -p fujimod-workflows --features artifact-build --example flash_reader_build -- build/xh1-215/stage.json
  cargo run -q -p fujimod-workflows --features artifact-build --example flash_reader_plan -- build/xh1-215/runtime/xh1-215/flash-reader.json
  # xh1-215: 128 payload bytes, 67108864 flash bytes, 524288-byte buffer
  cargo run -q -p fujimod-workflows --features artifact-build --example flash_backup -- build/xh1-215/runtime/xh1-215/flash-reader.json OUT
  # xh1-215: validated 128 reader bytes; 67108864 flash bytes
  ```
- An emulation harness (Unicorn, ARM mode) ran the staged helper three times
  against a fake `flash_read_wait` that clobbers `r1`–`r3` and `r12`, and
  checked each call's 24-byte result (`ok`, status, counter, source, size,
  destination), the reader arguments `(destination, source, size, 1)`, and that
  `r4` survives the call. All three calls passed.
- Hardware: a 64 MiB internal-flash backup completed in service mode (128 ×
  512 KiB chunks, 7,126 `0x200001` commands, 17.256 s; saved dump SHA-256
  `5b420b6d555e1904309170e910b78d9891efc2ce3684aa2ced0d90b8b6fcf371`, first
  32 KiB matching the published control hash). That run used the 52-byte
  predecessor; this helper changes only the result stores after the stock call
  and the baked `ok` word, so a hardware re-run is the remaining check.

## Regenerating

```sh
python3 prepare.py --dat FWUP0015.DAT --catalog /path/to/fujimod/catalog --out build/xh1-215
cargo run -p fujimod-workflows --features artifact-build \
    --example flash_reader_build -- build/xh1-215/stage.json
```

`prepare.py` inverts the update image, decodes the resident section at DAT
offset `0x230274` (method4, 5,879,716 decoded bytes at `0xb51000`), assembles
`helper.S` with clang for ARMv7-A (A32), and writes `callback.json`,
`load-map.json`, `linked-symbols.json`, `manifest.json`, `runtime/catalog.json`
and `stage.json`.

## Publication

Generated runtimes stay outside Git, so the pair has to enter the served
runtime tree during a maintainer deploy
(`apps/web` `pnpm run deploy -- --runtime DIR`). The deployed catalog currently
advertises `flash_reader` for 27 firmwares while
`https://fujimod.com/site-assets.json` lists no `flash-reader` file at all, so
every Dev Tools flash backup stops at "Could not load the flash reader
metadata" (issue #1170). Publishing xh1-215 needs both the artifact and the
staging step that copies `flash-reader.json`/`.bin` into the runtime
directory.
