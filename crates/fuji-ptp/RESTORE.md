# Verify a native USB settings restore

Camera acceptance of a file only confirms transfer. Keep the original, the
requested replacement and the next download separate. A body can accept a
transfer while leaving some settings unchanged.

## Choose a replacement

Use **USB RAW CONV./BACKUP RESTORE**. The application supplies a
`BackupCapability` with the exact PTP identity, a size limit and an explicit
qualification for the target model and firmware. Check the
[transport and file restrictions](SETTINGS.md#native-usb-backup-and-restore)
before enabling uploads. A published file layout alone cannot establish
compatibility with a specific firmware release.

| `RestoreRequest`            | Replacement                                                                                                                                |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| `Original(saved, &receipt)` | A saved native download with its trusted receipt from the same body and firmware. Supports X100F, X-T3, X-T5, X-S20, X-E5 and X100VI 1.31. |
| `X100viFields(&edits)`      | Checked field encodings on X100VI 1.31.                                                                                                    |
| `X100viRecipe(&edit)`       | [Supported portable recipe settings](X100VI_RECIPE.md) on X100VI 1.31.                                                                     |
| `LegacyBanks(&edit)`        | [X100F or X-T3 custom bank changes](LEGACY_BACKUP.md).                                                                                     |
| `Xe5Dial(&edit)`            | [X-E5 FS1–FS3](XE5_DIAL.md). These are separate from the C banks.                                                                          |

A reviewed edit plan must match the current download byte for byte, including
unknown fields. An edited file by itself cannot be substituted for an edit
plan or submitted with the original receipt. Planning rejects a replacement
with no changed settings. An app should serialize access and discard the
plan if anything else could have changed the camera since the download.

## Use three sessions

1. Download the current settings with `backup::download` and close the
   session. Save the complete binary and its receipt for recovery in
   protected storage before proceeding. The file can contain network keys.
2. Review the changes and obtain explicit approval for this camera and file.
   Open a fresh session after power-on. Call `plan.upload` before any other
   operation. Close the session. If the response was lost, keep the plan
   and check the camera before considering another upload.
3. Power cycle, reconnect and call `plan.readback` in a new session. This
   downloads object zero once and returns both the observed backup and its
   comparison. The host controls power and reconnection. The SDK checks
   session use, identity and mode on the wire.

For example, with `current` downloaded and saved in step 1, an X-T3 app can
prepare a C1 change and retain the plan through both reconnects.

```rust
let edit = backup::legacy::Inspector::new(current.file())?.plan_recipe(1, &recipe)?;
let plan = current.plan_restore(backup::RestoreRequest::LegacyBanks(&edit))?;
// Present edit.changes(), edit.consequences() and edit.checksum_change().
// Only after the user approves this replacement:
let permit = plan.approve();
plan.upload(&mut upload_session, &caps, &permit).await?;
// After closing, power cycling and opening a new session:
let (observed, report) = plan.readback(&mut verify_session, &caps).await?;
```

Use `plan.compare(&observed)` when an app already obtained an independent
download. This local check cannot establish when the download occurred.

## Interpret the comparison

All counts refer to bytes. Inspect `matched_changes`, `unchanged` (still at the
old value) and `unexpected` (a third value) for the requested changes.
`requested_changes_match()` covers those bytes. `unrelated` counts changes
elsewhere, including any camera-maintained counters. `checksum` counts
differences in known two-byte checksum positions. Each difference category
includes the first offset. No presumed volatile ranges are hidden.

`exact_match()` requires the complete candidate to match. Open the returned
file with the appropriate inspector to check individual fields. A stored
setting can still be inactive in the current mode. X-T3 checksum failure
rejects the file. X100VI and X-E5 checksum adjustments are relative to the
original, so this comparison cannot independently authenticate either file.

The [published transfer workflow](https://github.com/p5k369/grawji/blob/7cd98fe46b48ee0112b784b12019fbfd78a77838/src/grawji/camera/camera_backup.py#L309-L495)
separates download, upload and verification for bank and dial edits. See
also the [X-E5 checksum observations](https://github.com/p5k369/grawji/blob/7cd98fe46b48ee0112b784b12019fbfd78a77838/src/grawji/camera/fs_recipe.py#L23-L26).
SDK tests use synthetic files and scripted USB sessions.
