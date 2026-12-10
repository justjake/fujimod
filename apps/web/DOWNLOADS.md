# Firmware downloads

The homepage loads the current GitHub release through the same-origin release
proxy. Each firmware's `downloads.sd_boot_v1` and `downloads.sd_boot_v1_installable` switches
control access to firmware files in the emulator's card browser.
Both switches default to false. An installable v1 archive requires a verified
`fpupdate` output and uses the entry's `update_filename`. The homepage SD card
download builds an SD boot v2 archive from the selected cameras' OTA manifests
and the release's `sd_card_files` entries.

Choosing a DAT adds it to the browser firmware library. **Launch Fujimod** resumes the latest Fujimod camera for the X70 1.10 DAT or
creates one after adding the DAT to the browser firmware library.

SD boot ZIPs contain `ffboot.bin` and `ffsys.bin`. Installable ZIPs also include
the update DAT under the body's `update_filename` (`FPUPDATE.DAT`,
`FWUP0009.DAT`, …). Archives follow the naming format in
[RELEASE-DOWNLOADS.md](RELEASE-DOWNLOADS.md#download-filenames). Files inside each
archive keep the names the camera requires.

The FJMODP01 interpreter verifies the source, patch program and every output
before download. Command targets 0, 1 and 2 identify `ffboot`, `ffsys` and
`fpupdate`; a rescue patch's targets 0 and 1 identify `ffinit` and `block0`. The original DAT is never substituted for a modified update.
