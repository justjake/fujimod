# Input path and menu chain (located evidence, offline)

- Mailbox messages of type `0x0104` are the input transport.
- The interrupt handler at `0x001C6EEC` reads a byte from `0x3008C114` and
  writes it to `0xC1221DB4`.
- Battery-diagnostic key `CB49` takes the branch at `0x00140C5C`.
- The shooting-menu title is resource `0x013B` ("SHOOTING MENU" / localized
  equivalents). The active menu descriptor is `0xC0D932A0`, callback
  `0x00147178`; bit 17 (`0x20000`) suspends the event and timer slot 3
  refreshes at 90000 counts.
- First OSD commit path: `0x003ECC44 → 0x003ECD30 → 0x00453460`
  (`eglSwapBuffers`).

The scripts in this handoff do not execute the input interrupt with a real
device. They document the located call chain so a future physical capture or
an upstream model can target exact addresses.

## Menu label catalog

`scripts/preview_xa3_menu.py` reads the ND1 language directory and a 64-entry
menu record table at `0x00B9FF0C` in the reconstructed `.rodata`. It cross-checks
35 languages and produces an offline HTML/JSON preview. Edits exported from
the preview page can be replayed via `--overrides`. The preview is a research
artifact, not a firmware modification or an installable menu.
