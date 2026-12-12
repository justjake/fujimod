# Resized gallery batches

`gallery::resized_batch::download_resized_batch` accepts an explicit XApp
`BatchSelection`, `ResizedBatchLimits`, a `ResizedDestination` and a progress
callback. It uses the existing single-image resized protocol. There is no
inferred camera automatic queue or legacy resize negotiation.

Original metadata is freshly read in original mode before consulting receipts
and after each transfer, before publishing output. Identity includes camera,
original filename/date/size, storage, parent, format, modification date and resize
rate. Resized ObjectInfo size is not treated as original identity or output size.
Output bytes end at the existing JPEG parser's EOI. Item and total output caps
include completed receipts. Original sizes do not consume the resized byte cap.

`ResizedDisk::new(directory)` uses a separate `resized-v1` directory with hashed
identity filenames. Temporary files disappear on ordinary drop, and every retry
starts at offset zero. Finish syncs output, publishes without replacement, then
syncs a separate receipt. An identical orphan output from an interrupted receipt
publication can be recovered by comparing its digest once; conflicts fail without
overwriting. Normal receipt checks compare identity and file size, without
rehashing unchanged outputs. Protect this application-owned directory from
external same-size modifications. Unix also syncs the containing directory;
Windows provides file sync and no-clobber publication without directory fsync.

Progress returning false cancels between transactions. Item deadlines bound
asynchronous I/O and ordinary cleanup; timeout cleanup gets a separate budget.
A failed in-flight transaction may poison the session; reconnect and rebuild the
selection before retrying. Dropping the future does not run asynchronous cleanup.
Synchronous storage and callbacks cannot be interrupted and must return promptly.
Previously published items remain valid if a later item fails or is canceled.

Public evidence:
- [fuji-bridge import sizes and rates](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/session.rs#L30-L46)
- [FujiKit setup and size limitations](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md#L718-L755).
  Its resized path is labeled CODE, not hardware-qualified. Rates remain explicit
  caller choices; this scheduler adds no new camera support claim.
