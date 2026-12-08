# Update-file lifecycle (located evidence, offline)

- An 11-byte short name is the on-card lookup key. `FWUP0011DAT` matches the
  scanner at `0x001741E0`; `scripts/verify_xa3_shortname_search.py` exercises
  exact matching, case sensitivity, extension mismatch and directory skipping.
- Open path: `0x00175DF4 → 0x00174498 → 0x00176278 → 0x001E78D4`.
- Close path: `0x00192F0C → 0x00176164 → 0x00174508 → 0x001E7624 →
  0x002E8D3C → 0x002EF4C0`.
- The open, read-wrapper and close-wrapper sites each resolve the same global
  handle identifier at `0xC1209514` (from `0x173F10`, `0x1759AC` and
  `0x18CE74` respectively).
- The file-record allocator keeps 11 records of `0x448` bytes. The verifier
  observes initialization IDs 1..11, a 12th allocation failing once, and a
  released record being reused with its original ID.
- `verify_xa3_update_file_lifecycle.py` drives open, size, read and close with
  synthetic device services for read returns of 16, 5, 0 and -3 bytes; the
  handle propagates through all four stages and the record is reclaimed each
  time.
- `verify_xa3_update_short_parse.py` observes that incomplete text-format
  update data (0, 5 or 15 bytes received) is rejected with out-of-range
  accesses; with 15 bytes a `LENGTH=32`-style check node appears at offset 0.

**Boundary:** these are isolated firmware routines with modeled lower
services. They do not demonstrate that an arbitrary file is loaded from an SD
card at boot, nor that a modified updater is accepted. The storage-card
loading path and the post-`0x00175DF4` full read/close trace remain open
questions.
