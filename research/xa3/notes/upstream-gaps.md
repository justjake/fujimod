# Mapping local findings to upstream X-A3 gaps

Source: `catalog/progress/xa3/2.22/progress.generated.json` at upstream base
`b317664a01be7f307a66a9e67b2663f1952ae60d`. Counts: 197 steps across five
tracks — 9 `pass`, 22 `stale`, 165 `not-run`, 1 `fail`; `boot_rom` is null.

| Local finding (this handoff) | Upstream gap | Suggested disposition |
| --- | --- | --- |
| IPL entry `0x23000190`, modeled storage read at `0x418`, status bit `0x30000920` | `static.sd-facts` is `pass` but `nand-boot-facts` is `stale`; the whole `sd` track is `not-run` | Add as `located` evidence to boot facts; keep SD/Boot-ROM steps `not-run` until physical data exists |
| Reset vector `0x3fff0000`, branch `0x00011800` | Already registered in `firmware.json` `reset_release` | Independent corroboration only; no catalog change needed |
| Mailbox type `0x0104`, interrupt `0x001C6EEC`, callback `0x00147178`, suspend bit `0x20000` | `control-ids.generated.json` has only six debug keys and null `native_key_names`, `event_translation`, `input_readers` | Publish as annotation data; maintainers decide whether to extend generator inputs. Never hand-edit the generated file |
| Open/close file chains, short name `FWUP0011DAT`, 11 x `0x448` record pool | `card-files` is `stale`; the `fujimod` mod track is entirely `not-run` | Located evidence for card-file and mod-target facts; reproducible script included |
| Graphics base `0x301D0000`, wait mask `0x800`, mask 46080 bytes, segment types 0/2/4/10, title width rules | `controls` and `settings-layout` are `stale`; no X-A3 IP evidence | Located/inferred evidence; propose an EXR2 IP record only if the pattern is shown to generalize beyond X-A3 |
| Read-only PTP count of 371 objects | `camera` track is 14 steps, all `not-run` | One `measured` datum (object counts only); does not advance boot, menu or mod steps |

The firmware-update stock replay is marked `fail` in the progress file; this
handoff does not claim to fix or contradict it. The scripts here exercise
isolated routines with synthetic services, not a full update installation.

Upstream [PR #960](https://github.com/justjake/fujimod/pull/960) proposes an
ARM946E-S model for X-A3 emulation. Its description marks core identity, TCM
and refresh timing as assumptions. The located reset/IPL facts here can be
cited there, but remain located, not measured.
