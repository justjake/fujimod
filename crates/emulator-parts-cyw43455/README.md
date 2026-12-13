# CYW43455 Wi-Fi transport

`fujimod-emulator-parts-cyw43455` models an SDIO Wi-Fi transport. The [FullMAC model](../emulator-parts-cyw43455-fullmac/src/lib.rs) owns control requests, radio state and station queues. The [wire library](../emulator-parts-cyw43455-wire/src/lib.rs) handles SDPCM, BDC and 802.11 frames. The host can configure an initially unassociated radio as a [virtual access point](#virtual-access-point). A separate preassociated station profile connects to a declared open virtual network. It consumes SDIO command arguments, packet bytes, and elapsed milliseconds. Bluetooth uses a separate HCI UART transport.

## X-E5 Linux host

Fujifilm links the [X-E5 source archive](https://dl.fujifilm-x.com/support/oss/x-e5/ff230002.tar.gz)
from the [camera manual](https://fujifilm-dsc.com/en/manual/x-e5/technical_notes/oss/).
The archive inspected here has SHA-256
`ff14aff3ad55db285c52e0afe387a7121d75eee87d404329a3f244eae2699dd2`.
The [X-T50](https://fujifilm-dsc.com/en/manual/x-t50/technical_notes/oss/)
and [X100VI](https://fujifilm-dsc.com/en/manual/x100vi/technical_notes/oss/)
manuals also link `ff230002.tar.gz`. All three URLs reported 3,063,251,862
bytes and ETag `dd845f964ba7b471e6e57444c26758b7-179`. Only the X-E5
archive was hashed. Paths below are relative to `ff230002/marble/meta-marble/`.

- `recipes-kernel/linux/linux-marble_4.9.bb` selects Linux 4.9.92.
  `recipes-core/images/marble-image-initramfs.bbappend` includes
  `bcmdhd` and `dhd-util` and identifies package version 100.10.65.0.
  The archive lists the integration recipes and kernel patches. Its
  file list has no source tree for the separate DHD module.
- Under `recipes-kernel/linux/linux-marble/`, patch
  `0001-USI-mmc-add-wifi_card_detect-and-add-wifi-host-and-b.patch`
  connects the `wifi-host` property to the platform SDHCI host. With a
  registered host, the driver's enable callback schedules an MMC rescan
  after 200 ms. The delay belongs to Linux. The emulated chip must answer
  the resulting SDIO commands independently of guest software.
- Patch `0004-Add-topaz-patches-to-marble-with-changes.patch` changes
  `drivers/mmc/host/sdhci_f_sdh30.c`. The host probe reads the SD ID,
  selects the controller initialization path and configures AHB transfers.
  `0042-eMMC-WiFi.patch` changes how Linux masks speed capabilities.
  The `0003-USI-wireless-support-dhd-WPA3.patch` changes nl80211.

### X-E5 host probe

In the [X-E5 1.12 setup run](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup),
core 2 made a 16-bit read of `0xff9b8100` at 10,513 guest ms after
3,164,389,102 instructions from restore. The guest reported
`ESR_EL1=0x56000000` from a supervisor call. The kernel PC for the
unowned read was `0xffff00000838be64` in `sdhci_f_sdh30_init.isra.0`.
Saved return addresses included `sdhci_f_sdh30_probe` at
`0xffff00000838c08c` and `sdhci_f_sdh30_driver_init` at
`0xffff00000869b9bc`.

The address matches the device tree's SD ID 2 base plus the
[SDH30 AHB configuration offset](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/host/sdhci_f_sdh30.c#L20-L28).
The code at `0xffff00000838be70` through `0xffff00000838be88` sets
bits 0–3, clears bits 4 and 6 and writes a halfword, matching patch 0004.
This first stop identified the processor's host controller, before commands
reach the Wi-Fi chip.

### Host model

The [X-E5 setup](../../catalog/firmware/xe5/1.12/xp5-boot/setup-handoff.toml)
wires the [SDH30 host](../emulator-ip/src/sdhci/sdh30.rs) to an initially
unassociated device. The controller at `0xff9b8000` drives INTID 276.
The WLAN wake line at INTID 159 is separate. The model provides SDHCI 3.00,
3.3 V, high speed, SDMA and 32-bit ADMA2. The base frequency,
command latency, clock settling time, vendor reset values, voltage and
relative address are simulation inputs. The driver's 200 ms rescan delay runs in the guest.

The RAM region starts at `0x198000`, as in
[Linux brcmfmac](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L663-L668).
A [CYW43455 DHD trace](https://community.infineon.com/t5/Wi-Fi-Bluetooth-for-Linux/CYW43455-DHD-driver-load-fail/td-p/262748)
reports 819,200 bytes at that address and a chip common base of `0x18000000`.
The [function 2 address calculation](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L546-L556)
yields `0x8000`. The radio starts without a station.

[FullSpeed](src/sdio/cis.rs) builds the read-only identification registers
and three Card Information Structure (CIS) chains. The setup uses the
[Linux BCM43455 identifiers](https://github.com/torvalds/linux/blob/v6.18/include/linux/mmc/sdio_ids.h)
`02d0:a9bf` with a virtual SDIO 2.00 profile. Its tuple locations, currents
and function timeouts are simulation inputs. The host can read each chain
through its own function 0 pointer. The operating voltage is shared by
CMD5 and the function tuples. A checkpoint made without this profile needs
a fresh startup run. Unmodeled configuration reads still stop execution.

The [board tests](../emulator-xp5-board/src/board/wifi.rs) use the setup
window with synthetic MMIO. They exercise AHB setup, clock settling,
interrupt masking and acknowledgment, cold CMD52 and CMD8 timeouts,
CMD0 without a reply, two-function selection and a RAM round trip through
CMD52 and CMD53. SDMA requests crossing the configured boundary are
refused. The host checkpoint retains a pending command and its deadline
together with the attached device.

### X-E5 scheduler wait

With only SDMA advertised, the same startup procedure reached 17,293 guest ms
and exhausted the 10,000,000,000-instruction restore budget. The GIC had
INTID 276 enabled, routed to core 2 and inactive. INTID 159 was disabled.
The phone received no network credentials.

All 69 periodic samples from 10,545 through 17,291 guest ms placed core 2 at
`0xffff0000084f53fc` with LR `0xffff0000080c1450`. The latter follows the
lock call in `scheduler_tick` at `0xffff0000080c144c`. The former is
`ldaxrh w3, [x0]` immediately after `wfe` in the
[Linux ticket lock](https://github.com/gregkh/linux/blob/v4.9.92/arch/arm64/include/asm/spinlock.h).
The loop compares the owner halfword with the queued ticket in the upper
half of W1. The saved stack included `update_process_times`,
`tick_sched_timer`, `arch_timer_handler_virt` and `el1_irq`. Virtual
timer INTID 27 was active. ELR_EL1 was `0xffff0000084f5760`, just after
`msr daifclr, #2` in `_raw_spin_unlock_irq`. The retained syndrome and fault
address alone do not identify the interrupted code or the lock owner.

Repeating the restore with a 3,350,000,000-instruction limit ended at
10,805 guest ms. At the same wait, X0 was `0xffff800016d97180`,
W1 was `0x4aca4ac9`, W3 was `0x4ac9` and SPSR_EL1 was `0x60000145`.
The ticket was one ahead of the observed owner. Both runs retained
ESR_EL1 `0x96000004` and FAR_EL1 `0x28`. The [kernel log](#first-linux-request-and-adma2)
identifies the preceding exceptions.

At the shorter stop the host reported AHB `0x0f`, eSD `2`, clock `0x7d07`,
power `0x0f`, host control `1`, status and signal enables `0x00ff0003`,
zero interrupt status and no pending command. The command register was
zero, which is also the encoding for CMD0. These samples establish programmed
host state but cannot establish a radio response.

### First Linux request and ADMA2

The scheduler wait above followed two kernel faults. To identify the
first one, the restored X-E5 1.12 run stopped at 3,350,000,000 instructions.
The [phone example](../emulator-camera/examples/bluetooth.rs) read these
ranges after execution stopped. The kernel symbol table identifies the
log variables. The allocation and lock addresses are specific to this run.

| Core 2 virtual address |  Bytes | Observation                                                          |
| ---------------------- | -----: | -------------------------------------------------------------------- |
| `0xffff000009b38d48`   |     16 | `log_buf_len` and the pointer `log_buf` at offset 8                  |
| `0xffff000009b6b2f8`   |      8 | `log_next_idx` and `log_first_idx`                                   |
| `0xffff800014400000`   | 98,304 | Prefix of the relocated kernel log, starting at the observed pointer |
| `0xffff800016d97180`   |      4 | Scheduler lock at physical `0x56d97180`                              |

The kernel moved the log out of `__log_buf` into an 8 MiB allocation.
Check the pointer and indices for each run. The
[Linux 4.9.92 log](https://github.com/gregkh/linux/blob/v4.9.92/kernel/printk/printk.c#L335-L380)
held 369 records from byte 0 to 27,700 exclusive. Each header contains
the little-endian record and message lengths at offsets 8 and 10.
Text starts at offset 16. The following observations describe the run
with only SDMA advertised.

- Linux registered `ff9b8000.mmc` as its Wi-Fi host and chose DMA.
  During `mmc_rescan`, `sdio_reset` attempted the first CMD52. In
  `sdhci_send_command`, `0xffff000008389a64` loaded X1 from host offset
  `0x168`. The subsequent read through X1 at `0xffff000008389a68`
  faulted at zero. The command register write at `0xffff000008389a8c`
  had yet to execute.
- The kernel then faulted in `kthread_data` while the worker exited.
  The later timer interrupt was waiting on a lock with value `0x4acb4ac9`.
  This order explains why the stopped stack alone missed the initial fault.
- In `sdhci_setup_host`, the instruction at `0xffff000008388afc` tests
  capability bit 19. The ADMA allocation path stores the descriptor table
  and alignment buffer at host offsets `0x168` and `0x170` at
  `0xffff000008388ba8`. Compare the
  [Linux allocation](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/host/sdhci.c#L3153-L3194).
  The [upstream command path](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/host/sdhci.c#L1147-L1156)
  lacks the extra table read observed in this kernel.

The [ADMA2 engine](../emulator-ip/src/sdhci/sdh30/adma.rs) advertises
32-bit addressing. It fetches descriptors at the transfer deadline, checks
the complete chain and gathers or scatters the CMD53 data. A transfer
descriptor with length zero moves 65,536 bytes. The model accepts links,
NOPs and either Linux termination convention. It refuses cycles, invalid
alignment, length mismatches, descriptor interrupts and chains longer
than 1,024 descriptors. The limit is an emulator resource bound.

### Linux command reset

With ADMA2 available, X-E5 1.12 selected ADMA on `ff9b8000.mmc`.
At 10,514 guest ms (3,165,899,839 instructions from restore), the command
register contained `0x341a` (CMD52) and the host had no outstanding
command. The unselected device leaves the initial reset probe unanswered.
Core 2 reached the reset path through `sdhci_tasklet_finish` and
`sdhci_do_reset`. It stopped at `0xffff00000838c208` in
`sdhci_f_sdh30_reset` on a halfword read at `0xff9b8116`.

This access matches lines 3291–3295 of Fujifilm's linux-marble patch 0004.
The instructions through `0xffff00000838c224` set bit 2 of that halfword,
bit 18 of the [IO_CONTROL2 register](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/host/sdhci_f_sdh30.c#L33-L35).
The host models the voltage select output at both access widths. Its
initial low state is a simulation choice. The output survives command
and data resets and clears on a full host reset. Writing this pin does
not negotiate 1.8 V signaling with the SDIO device.

The stopped host report includes `commands_since_restore` keyed by opcode.
It counts replies, timeouts and commands requiring no response, even after
acknowledgment or software reset. A checkpoint restore clears the counts.
They exclude command arguments, response data and DMA contents.

### Linux device selection

After the reset, the X-E5 1.12 run reached 10,515 guest ms and
3,167,109,256 instructions from restore. IO_CONTROL2 held `0x40000`.
Linux issued CMD7 with argument `0x00010000`, the relative address
assigned by CMD3. The initial command port refused `0x071a0000` because
it required a busy response.

[Linux 4.9.92](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/core/mmc_ops.c#L91-L109)
requests R1 when selecting a device and no response when deselecting.
The [SDHCI command flags](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/host/sdhci.c#L1136-L1156)
distinguish that request from R1b. The board test checks Command Complete
alone for R1 and an additional Transfer Complete for R1b. Silent
deselection preserves the previous response register.

In the next run, the SDH30 report at 10,633 guest ms (3,193,413,697
instructions after restore) recorded one silent CMD0, two CMD5 replies,
one CMD3 reply, one CMD7 reply and 144 CMD52 replies with two CMD52
timeouts. The host reported clock control `0x0207` and host control
`0x02` (four-bit bus). No CMD53 data transfer had completed.

A second run stopped at 10,533 guest ms after 3,203,402,593 instructions
with identical SDIO counts. Post-run physical inspection at `0x41b38d48`,
`0x41b6b2f8` and `0x54400000` confirmed the same log mapping as above.
Among 151 records in the first 11,128 bytes, Linux reported a new SDIO
device on mmc0 at relative address `0001` (kernel timestamp 95.526932 s).
This verifies enumeration by the stock kernel with the virtual CIS.
It does not establish a DHD firmware download or protected network join.

The second run stopped on a user-mode system register access. With the
processor in EL0, the example cannot read kernel virtual addresses through
the current permissions. Use the physical ranges above after confirming
the mapping. The [instruction observer](../emulator/src/board/aprofile/instructions.rs)
checks [CNTKCTL_EL1](https://df.lth.se/~getz/ARM/SysReg/AArch64-cntkctl_el1.html)
for EL0 reads of the physical or virtual counter. Either permission also
enables [frequency reads](https://df.lth.se/~getz/ARM/SysReg/AArch64-cntfrq_el0.html).
The tests cover both grants, disabled counters, writes and unrelated registers.

With counter reads enabled, a subsequent run reached 10,549 guest ms
(3,236,630,835 instructions from restore). Core 2 reported a data abort
at `0xffff9b06cc40` while executing `0xd50b7423` (`DC ZVA, X3`).
X3 was `0xfffff2501000`. The [abort decoder](../emulator-cpu/src/arm64.rs)
checks the translation as a write. The [EL0 test](../emulator-cpu-unicorn/src/aprofile/tests.rs)
verifies the fault address, restart PC, destination vector and syndrome
with the [cache maintenance bit](https://df.lth.se/~getz/ARM/SysReg/AArch64-esr_el1.html)
clear. It also checks refusal when the operand translates.

### Interprocessor notification

After delivering the page fault, the next run reached 10,585 guest ms
(3,307,701,956 instructions from restore). The kernel log still showed
SDIO enumeration and added creation of `rpmsg-socket-api-channel` at
kernel timestamp 101.230027 s. The host reported the same command counts.
Core 2 stopped on unsupported GICv3 register `0xc65e` (`ICC_ASGI1R_EL1`).
Saved return addresses included `marble_rpmsg_virtio_notify` at
`0xffff00000839c5e4`, `virtqueue_kick` at `0xffff0000082f3e40` and
`rpmsg_send_offchannel_raw` at `0xffff00000839c220`.

In the X-E5 source archive, linux-marble patch
`0037-added-changes-for-ICC_ASGI1R_EL1.patch` adds the register encoding
and interrupt sender. Patch `0040-modify-to-use-ICC_ASGI1R_EL1.patch`
selects that sender in `gic_raise_softirq_unicore`.

The [GICv3 model](../emulator-ip-arm/src/gicv3.rs) checks the sender's
security state and each selected target's group for all three SGI registers.
See [Arm DAI0492, section 7.1](https://developer.arm.com/-/media/Arm%20Developer%20Community/PDF/Learn%20the%20Architecture/GICv3_v4_overview.pdf?revision=65f91645-cd52-4795-952b-f01095ff5ef8#page=35)
and [ICC_ASGI1R_EL1](https://df.lth.se/~getz/ARM/SysReg/AArch64-icc_asgi1r_el1.html).
An EL3 sender is Secure even with SCR_EL3.NS set. With two security
states, [GICR_NSACR](https://df.lth.se/~getz/ARM/SysReg/ext-gicr_nsacr.html)
defaults to zero in the model. Secure writes grant access per interrupt
and target. A grant of 1 permits Group 0. Values 2 and 3 also permit
Secure Group 1 through ICC_SGI1R_EL1 or ICC_ASGI1R_EL1 (Arm IHI 0069C,
Table 8-14). Grants do not authorize changes to
Secure interrupt configuration. With one security state, a
Non-secure write to the alias can target Group 0. The [shared controller
test](../emulator/src/board/interrupts/shared.rs) sends SGI 15 from core 2
to core 0, checks the interrupt pin, acknowledges the interrupt, ends it
and verifies that a second acknowledgment is spurious.

### Stock RPMsg traffic

With the alias implemented, the [X-E5 1.12 setup run](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
continued through the socket endpoint at local address 10000 and remote
address 20000. At kernel timestamp 101.253530 s Linux logged creation of
`rpmsg-socket-api-channel` at address 1. This second event is an incoming
[name service announcement](https://github.com/gregkh/linux/blob/v4.9.92/drivers/rpmsg/virtio_rpmsg_bus.c#L740-L778).
Fujifilm's `0001-marble-initial-rpmg-drivers-config.patch` adds the
character device service registration in `rpmsg_ns_cb`. Linux subsequently
reported creation of the `isgc1` and `isgc0` endpoints.

The phone wrote the Wi-Fi request at 8,612 guest ms and timed out
waiting for the readiness indication at 18,700 guest ms (3,442,000,000
instructions from restore). The host still reported 144 CMD52 replies
and no CMD53. The kernel log contained no evidence of DHD binding.

A second run stopped at 18,659 guest ms. To check the traffic independently,
use `--inspect-ram physical 0x66d00000 0x100000 rings.bin` on restore.
Keep that file local. Check the kernel log for both physical ring addresses,
the descriptor count (256) and alignment (4) before decoding. The
[split ring layout](https://github.com/gregkh/linux/blob/v4.9.92/include/uapi/linux/virtio_ring.h#L100-L148)
puts the available index at offset `0x1002` and the used index at
`0x120a` in each ring. Read the descriptor IDs in the used entries
and follow each descriptor's physical address to the
[RPMsg header](https://github.com/gregkh/linux/blob/v4.9.92/drivers/rpmsg/virtio_rpmsg_bus.c#L76-L113).

| Linux queue | Physical base | Available | Used | Announced addresses                    |
| ----------- | ------------- | --------: | ---: | -------------------------------------- |
| Receive     | `0x66d00000`  |       257 |    1 | Socket channel 1                       |
| Transmit    | `0x66d02000`  |         3 |    3 | Socket 10000, isgc1 30200, isgc0 30000 |

All four used descriptors held 40-byte name service messages to address 53.
The peer consumed all three outgoing announcements. Neither ring showed
an application request to start Wi-Fi.

In the [X-E5 update archive](#checking-the-driver-in-a-camera-update),
`etc/inittab` starts `usr/bin/rpmsg-daemon` before `etc/init.d/ffsys-init.sh`.
The latter launches `isgc_rpmsg_create` and `isgc_futil_daemon`. The
daemon `usr/bin/rpmsg-daemon` (SHA-256
`a5baae5973194c250c8c29be9c3660e4c756bafdd76d11d2a9c32e243d900930`)
contains the socket channel name at file offset `0x1c300`, the DHD
module path at `0x1ebb0` and an insmod command template at `0x20268`.
These strings identify a candidate loader. They do not establish execution.

### XP5 timer frequency

The runs above used the former 1 GHz architectural counter. Linux reported
a 9.66 MHz virtual timer, so its clock advanced about 103.52 times as
fast as board time. Fujifilm's linux-marble patch 0015 changes the Arm
timer frequency from 32 MHz to 9.66 MHz. The `arm,armv8-timer` node has
`clock-frequency = <9660000>` in each of these inverted device trees.

| Firmware    | DAT offset  |
| ----------- | ----------- |
| X-E5 1.12   | `0x44802bc` |
| X-T5 4.31   | `0x3c40274` |
| X-T50 1.32  | `0x44402bc` |
| X100VI 1.31 | `0x43002bc` |

The [XP5 catalog](../../catalog/soc/xp5/soc.json) now supplies this rate
to the architectural counter. The [board test](../emulator-xp5-board/src/boot.rs)
checks that the four application cores advance 9,660 counts per board
millisecond while the PMU retains its original rate. Recreate startup
checkpoints before comparing timing.

### Wi-Fi wake with the corrected timer

On a fresh X-E5 1.12 setup checkpoint, Linux reported SDIO address
0001 at kernel time 1.205687 s. With only the board's deadlines, the
idle guest reached the 21,000 ms run limit before the phone noticed
its timeout. The [phone example](../emulator-camera/examples/bluetooth.rs)
now also schedules the central's next connection event.

Repeating the restore with that change and a 4,100,000,000-instruction
budget gave the following observations. Guest milliseconds start at
restore. Linux timestamps start at kernel startup.

- The phone wrote handle `0x6003` at 8,375 guest ms. It timed out waiting
  for `INDICATION_1` at 18,425 guest ms (3,558,468,319 instructions).
- Linux reported the SDIO device at 1.205732 s and the incoming socket
  channel at 1.257046 s. The last kernel record was creation of the
  `isgc0` endpoint at 1.301341 s.
- Both [queues](#stock-rpmsg-traffic) had the same indices and four
  announcements as before. The host completed 144 CMD52 reads or writes
  and no CMD53. The phone received no credentials.

The next check is what triggers the first application request after the
socket announcement. No DHD initialization has been observed in this run.

### Wi-Fi wake with writable storage

Repeat the [X-E5 1.12 setup run](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
with `--sd-card` on startup and restore. In the second case, also set
`--require-jpeg --until-ms 25000` on restore. Times in the first two
columns after storage are guest milliseconds from restore.

| Storage at wake | Write to `0x6003` | Timeout |  Instructions | Linux SDIO detection |
| --------------- | ----------------: | ------: | ------------: | -------------------: |
| Blank SD card   |             8,372 |  18,422 | 3,584,281,355 |           1.205835 s |
| New JPEG        |            11,222 |  21,272 | 4,033,517,874 |           1.205810 s |

The second run verified one new 1,873,816-byte JPEG at 11,162 guest ms.
It also enabled the virtual [chip identification](#backplane-discovery).
Both runs reached WAITING FOR CONNECTED and timed out on `INDICATION_1`.
Each had 144 CMD52 replies, two CMD52 timeouts, no CMD53 and the same
four [service announcements](#stock-rpmsg-traffic). Neither run exercised
the chip identification registers or returned network credentials.

The camera-side code provides an independent check on service discovery.
In the X-E5 1.12 update, the decoded stream at DAT offset `0x011a02bc`
has SHA-256 `367659ef25e14edd8d8abd2cdd96ad458093765d030953be5bece8dbbf5f913f`
and base `0x02d80000`. The function at `0x032b2bc0` registers
`rpmsg-socket-api-channel` from `0x0386edd0` followed by `isgc` names.
The call at `0x032b2870` passes the callback at `0x032b2654`, which
stores its first argument at `0x0463be18` if that field is zero.
The loop at `0x032b28b0` waits for a nonzero value there.

After the JPEG run, `--inspect-ram physical 0x0463be00 0x280 status.bin`
showed `0x67f078d0` at `0x0463be18`, 1 at `0x0463be20` and
`0x67f00010` at `0x0463bf28`. The wait condition was satisfied at
the stop. This is a post-run observation only.

### Driver probe request

Static analysis of the same stream and the [Linux daemon](#stock-rpmsg-traffic)
identifies a candidate exchange to look for on the queues.

- At `0x032b9218` the camera prepares a 20-byte request with first word 100. It stores two arguments at offsets 12 and 16. The path through
  `0x032b9264` passes the buffer, length 20 and destination 10000 to
  `0x032afb80` using the object at `0x0463be18`.
- In `usr/bin/rpmsg-daemon`, the dispatch at `0x40b9a8` subtracts 100.
  Entry zero of the halfword table at `0x41cf0c` selects `0x40cc64`
  (`WLD_DrvProbe`). The handler reads offsets 12 and 16 and calls
  `0x4135b8` at `0x40cca0`. It prepares a 16-byte reply with the
  result at offset 12.
- The second argument selects the image in `0x415f50`. Zero selects
  `fw_bm25.bin` and one selects `fw_bm25_mfgtest.bin`. The code formats
  an `/sbin/insmod` command for `bcmdhd.ko` at `0x416014` with the
  selected image, `bm25.txt`, `fw_bm25_ff.clm_blob` and `wlan0`.
  The call at `0x415fa8` reaches the `system` call at `0x415e88`.

The earlier single-state runs contained neither a probe request nor a
reply. The [two-state run](#stock-dhd-attachment) reached this request.

### Camera-side service initialization

In the [same update](#wi-fi-wake-with-writable-storage), the code at
`0x032c1d60` checks `0x0463d5dc`. If clear, it waits for the socket
pointer at `0x0463be18`, calling `0x032aed78` with argument 10 between
reads. It then initializes a table at `0x0463d5e8` with buffers starting
at `0x66e00000` and sets the flag to 1 at `0x032c1e3c`.

To observe the path, add the following to the Wi-Fi restore command
with a blank SD card. The profile records execution without changing
the decisions made by the emulated peripherals.

```sh
--guest-profile profile.json \
  --watch-entry 0x032b2778 --watch-entry 0x032c3904 \
  --watch-entry 0x032c1d60 --watch-entry 0x032b2654 \
  --watch-entry 0x032afb80 --watch-entry 0x032b91e0 \
  --inspect-ram physical 0x0463be00 0x280 status.bin \
  --inspect-ram physical 0x0463d000 0x1000 table.bin
```

With one GIC security state, core 0 entered each of the first three
functions once, then the callback at `0x032b2654` three times. Neither
of the last two entries was observed. At timeout the socket pointer
was `0x67f078d0` and the flag and start of the table were zero.
The Bluetooth UART interrupt (INTID 298) was disabled and routed to
core 2 at priority `0xa0`.

### Interrupt ownership

The [X-E5 setup handoff](../../catalog/firmware/xe5/1.12/xp5-boot/setup-handoff.toml)
selects two GIC security states based on the camera code. At `0x032b26c8`
the routine changes GICR_IGROUPR0 and GICR_IGRPMODR0 at `0xfa090080`
and `0xfa090d00` plus `0x20000` per selected core. The call at
`0x032b27ac` selects SGI 15 on core 2 as Non-secure Group 1. The call
at `0x032b27d0` selects SGI 14 on core 0 as Secure Group 1.

The decoded loader at DAT offset `0x000c02bc`, base `0x81000`, has
SHA-256 `f6fd863952976e96a6ffa4cb90663164e41a79bbe00806a5fbf9fee32c9e0ef5`.
For SGIs, the function at `0x9ec48` updates the two-bit field of each
GICR_NSACR at `0xfa090e00` plus `0x20000` per core (`0x9ecc4..0x9ece4`).
Two streams in the same update have identical 18-entry tables of
32-bit interrupt number, group selector and permission level, followed
by interrupt number `0x400`. The calls pass level 2 for SGIs 8, 9, 14 and
15, which would give `0xa00a0000` from a zero reset.

| Decoded stream (DAT offset) | Base         | Table        | Call         | SHA-256                                                            |
| --------------------------- | ------------ | ------------ | ------------ | ------------------------------------------------------------------ |
| `0x001402bc`                | `0x00881000` | `0x00a0c348` | `0x0091eb78` | `04537ca068bde0e863c8828e4b3272e3b6eeee9385c2dc02088632914d9cdfa9` |
| `0x009c02bc`                | `0x011c1000` | `0x01a63e88` | `0x014bde7c` | `2bedbbc183a15b65a5b0f0ab7c44282c998cbc5f83c80d791c4265cd2a90d340` |

All four saved interfaces in the fresh startup checkpoint contained
`nsacr = 0xa00a0000`. The [GIC model](../emulator-ip-arm/src/gicv3.rs)
starts with no grants. The guest programs them.

With this handoff, the camera reached controller startup at 5,933 guest
ms with INTID 298 enabled in Secure Group 1 on core 0 at priority `0xd0`.
The distributor and redistributor use the issuing core's security state
for register access, even when the address selects another core.

### Stock DHD attachment

A fresh X-E5 1.12 setup with a blank SD card, timed advertisements and
Numeric Comparison reached the driver. The [restore command](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
used `--sd-card --expect wifi`, a 6,300,000,000 instruction limit and
`--until-ms 25000`. Inspect the [two rings](#stock-rpmsg-traffic) and
[initialization table](#camera-side-service-initialization) after the run.

- Before implementing GICR_NSACR, the same two-state setup reached
  13,296 guest ms at the instruction limit. Linux had posted three
  announcements and the camera had consumed none. The camera's saved
  return addresses included `0x032b2808`, the loop that checks
  `0x0463be20`. That word was zero. INTID 298 was still enabled on core 0.
- With the guest's grants, the phone wrote `0x6003` at 8,352 guest ms.
  At 10,868 guest ms (3,661,359,946 instructions), the camera had set
  both `0x0463be20` and `0x0463d5dc` to 1 and stored `0x66e00000`
  at `0x0463d5f0`. Both interrupt groups matched the setup code.
  INTID 298 remained enabled on core 0 and Linux used INTID 276 on core 2.

Linux's receive ring had available/used indices 263/7. Its transmit
ring had 8/8. After the four service announcements, the camera sent
five 16-byte requests from 20000 to 30000 with first words 25, 27, 27,
26 and 26. Linux sent five 8-byte responses from 30000 to 30100 whose
first words matched the corresponding second request words.

The next receive buffer (`0x66d40c00`) contained a 20-byte message from
20000 to 10000. Its five little-endian words were `100, 0x16400, 0, 0, 0`,
matching the [driver probe request](#driver-probe-request) for the normal
image. No reply to that request had been posted. The kernel log showed
`bcmdhd` loading at 1.421211 s, `wifi_card_detect` at 1.430700 s,
two entries to `bcmsdh_sdmmc_probe` and a 25 MHz SD clock at 1.447605 s.

The host had completed 168 CMD52 replies and two timeouts. It stopped
on command `0x341a0000` with argument `0x0001e000`, a read of function
0 address `0xf0`. In the [X-E5 module](#checking-the-driver-in-a-camera-update),
the relocation at `.text+0xe55e8` in `dhdsdio_probe_attach` calls
`bcmsdh_cfg_read` with those function and address arguments. The branches
at `0xe55f0` and `0xe55f4` check bits 7 and 6. The corresponding log
strings at `.rodata.str1.8+0x320e0` and `+0x32108` identify optional
security features and a chip ID in the SDIO core.

The [SDIO model](src/sdio.rs) leaves both optional features clear.
[The Broadcom header](https://android.googlesource.com/kernel/tegra.git/+/5028b8088fd5743c23f4566678e2eac867fa50f3/drivers/net/wireless/bcmdhd/include/sdio.h)
defines CARDCAP bits 1–3 for CMD14, extended CMD14 and no-decode.
The [test](tests/sdio.rs) exercises the captured read, mode writes,
reset and restore. Zero is a virtual reset value. CMD14 execution and
sleep transitions remain unmodeled.

### First DHD data transfer

With CARDCAP modeled, X-E5 reached 10,869 guest ms (3,661,763,041
instructions from restore). The SDH30 had completed 172 CMD52 replies.
The first CMD53 stopped in host validation, with command `0x353a`,
transfer mode `0x33`, host control `0x13`, block size 4 and block count 1.
The command argument selected byte mode. The receive and transmit rings
still had 7 and 8 used descriptors, respectively.

The [Linux SDIO core](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/core/sdio_ops.c#L142-L151)
programs one host block even for byte mode. The [DMA decoder](../emulator-ip/src/sdhci/sdio.rs)
accepts both transfer mode bits set or both clear with that count.
The argument still determines the exact size. The [XP5 host test](../emulator-xp5-board/src/board/wifi.rs)
uses both encodings to read the virtual chip ID through ADMA2.

In the next run the host completed 196 CMD52 and two CMD53 replies.
At 1.449431 s the guest kernel reported a function 1 read from
`0x18000000` returning `0x15264345`, the configured revision 6 chip ID.
At 1.450371 s it logged the common CIS pointer `0x1000`. At 10,872 guest
ms (3,662,043,978 instructions), command `0x341a0033` with argument
`0x00202200` stopped on function 0 address `0x1011`, one byte past
the common tuple chain's end marker.

In the same X-E5 module, `dhdsdio_probe_attach` supplies length 512 at
`.text+0xe5994` to `bcmsdh_cis_read` at `+0xe59a4`.
The byte loop at `+0xd2dd8..+0xd2e08` in `sdioh_cis_read` reads the
whole range regardless of tuple boundaries. SDIO 3.00 Table 6-5 defines
one shared read-only CIS space at `0x1000..=0x17fff`. The X-E5 setup
uses an explicit virtual fill of `0xff` between tuples. This value has
not been measured on hardware. The [board test](../emulator-xp5-board/src/board/wifi.rs)
reads all 512 bytes from each pointer, including the next function's
tuples where the ranges overlap. Create a fresh setup checkpoint when
the ROM fill changes.

### ChipCommon status and capabilities

After a fresh setup with CIS padding, X-E5 1.12 Linux logged function
pointers `0x1000`, `0x1100` and `0x1200`. Two restores reached 11,037
guest ms. The SDH30 completed 1,735 CMD52 replies and two timeouts
in each. Both stopped on four-byte CMD53 reads with word `0x353a0033`
and backplane window `0x18000000`.

| Profile           | Instructions from restore | CMD53 replies | Next argument | Unmapped address |
| ----------------- | ------------------------: | ------------: | ------------- | ---------------- |
| Before ChipStatus |             3,684,413,540 |            30 | `0x15005804`  | `0x1800002c`     |
| SDIO ChipStatus   |             3,684,151,671 |            31 | `0x15000804`  | `0x18000004`     |

The [ChipCommon layout](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/include/chipcommon.h#L13-L31)
identifies offset `0x2c` as ChipStatus and `0x04` as capabilities.
The virtual 4345 exposes the [SDIO mode bit](https://android.googlesource.com/kernel/common/+/bcmdhd-3.10/drivers/net/wireless/bcmdhd/include/sbchipc.h#2904)
with no external SPROM or serial flash selected. This is a profile
choice. The [tests](tests/sdio.rs) reject writes and reads while the
core is in reset. Both runs still had 7 and 8 used ring descriptors and
no reply to request 100.

The [DHD 100.10.315.x driver](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/siutils.c#376)
reads capabilities, extended capabilities and PMU identification in order.
The virtual profile advertises only an integrated PMU (bit 28 at `0x04`).
With no separate always-on bus, extended capabilities at `0xac` are zero.
These two words describe the model. A [public BCM4345/6 trace](https://bugs.kali.org/view.php?id=9357)
reports the same chip signature and ChipCommon revision, with PMU
capabilities `0x39d05f1b` (revision 27). The model exposes that word at
`0x604`. The [indirect ChipControl probe](#x-e5-fullmac-control-exchange) uses this revision's register count.

The [SDIOD core control register](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/sbsdpcmdev.h#168)
at `0x18004000` exposes CIS and function 2 readiness (bits 0 and 2) to
match this running-device profile. [DHD sets bit 1](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#8319)
to route CCCR RES to the backplane. With that route enabled, a selected
SDIO reset also resets wrapper controls, bank selection and the route.
This virtual warm reset preserves TCM contents and the function 1 window.
The [reset tests](tests/sdio.rs) cover both routes and checkpoint restore.

### X-E5 firmware download

With the integrated PMU, X-E5 1.12 completed 34 CMD53 reads and attempted
CMD52 `0x12003e00` after 3,684,463,764 instructions from startup restore.
The [sleep control register](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/sbsdio.h#72)
at `0x1001f` holds the keep-SDIO-on request. Device-on stays asserted in
this powered profile. Clearing the request permits sleep.

A [passive replay](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
from 10,812 guest ms reproduced the same stop in 47,521,813 instructions
using the earlier control profile. With sleep control it reached
CMD52 `0x92001060`. Linux identified 819,200 bytes of RAM at `0x198000`.
[DHD programs FIFO thresholds](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#795)
using the watermark at `0x10008`, function 2 watermark enable at `0x10009`
and busy threshold at `0x1001d`. The model retains those settings. Atomic
CMD53 transfers do not expose inter-block timing.

After FIFO setup, Linux opened `fw_bm25.bin` (621,662 bytes) and
`bm25.txt` (2,432 bytes) and reported successful NVRAM download and
readback. The [CR4 download sequence](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#4758)
clears interrupt status, writes and verifies a reset instruction at zero
and releases CR4. The virtual target maps only one word there. In a
transport-only phone run, Linux repeatedly reported `0xfe4501ba` at the
shared pointer. That word still held the [NVRAM length token](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#4601)
for 442 words, with its complement in the upper half. The phone timed out
at 18,402 guest ms after 4,228 CMD52 and 493 CMD53 replies. A console
diagnostic alone cannot establish which condition delayed initialization.

### Virtual FullMAC startup

The [X-E5 setup profile](../../catalog/firmware/xe5/1.12/xp5-boot/setup-handoff.toml)
declares a locally administered MAC and reserves 4 KiB at `0x248000`
inside TCM. Recreate setup checkpoints when changing this profile.
The model implements the host interface. It never executes the downloaded
instructions. After a transfer at the TCM base, a reset-vector write and
CR4 release, [startup](src/startup.rs) checks the variable extent, writes
a version 3 shared block and empty console and publishes its pointer
in the last TCM word. Function 2 then becomes ready. This checks download
ordering and memory bounds without authenticating or decoding the image.

[SDIOD](src/backplane/discovery.rs) latches status at offset `0x20`.
The host mask at `0x24` controls delivery through the function 1 interrupt.
Write ones to clear individual status bits. The host reads protocol version
4 and firmware-ready at `0x4c` and [acknowledges with bit 1](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#6627)
at `0x40`. Frame arrival is independent of the mailbox and of FIFO reads.
The [tests](tests/sdio.rs) cover masked interrupts, another arrival before
the FIFO drains, invalid startup inputs and restore during startup.

### X-E5 FullMAC control exchange

A fresh X-E5 1.12 setup with an SD card reached controller startup at
5,933 guest ms. After restore, the [phone example](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
saved a board checkpoint at 11,003 guest ms. Linux initialized the console
at 1.893582 s on its own clock and reported both SDIO functions enabled
and ready (`0x06`) at 1.911244 s. The phone run stopped at 11,331 guest ms
on `0x950ca004` after 3,642 CMD52 and 395 CMD53 replies.

Replaying the board without the phone reproduced the write at
`0x18000650`. Subsequent replays exercised these host interfaces.

- [ChipControl selection](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#966)
  uses the PMU count at `0x604`. The virtual profile reports no
  save/restore engine at index 3, offset `0x654`. Other indirect
  data words remain unsupported.
- [Function 1 GPIO latches](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.h#L63-L68)
  at `0x10005`–`0x10007` have no external wiring. The driver wrote
  `0x80` to the output latch before its first function 2 transfer.
- The first function 2 write used `0xa5000120` (288 bytes, incrementing).
  [DHD starts at sequence 255](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#7977)
  with one credit. At processor release the model resets the queues
  and grants that credit. The reply opens a new window after wraparound.

In a 750 guest ms replay Linux logged the emulator version string at
1.950834 s, opened the 830-byte `fw_bm25_ff.clm_blob` at 1.951620 s and
reported a failed country query at 1.952389 s. DHD aborted preinitialization
and disabled both functions. The replay completed 2,245 CMD52 and 422
CMD53 replies. This demonstrates control traffic before association.

### Driver registration and access point request

The [regulatory downloader](../emulator-parts-cyw43455-fullmac/src/control/regulatory.rs) now checks the CLM
container, both segment CRCs and target chip across one or more writes.
An incomplete transfer preserves the old country. The virtual country
changes from `#n` to `X2` on success. This choice makes the download visible
to DHD without applying physical channel permissions.

In X-E5 1.12 the file name above resolves to `43455_fujifilm_dsc.clm_blob`
(SHA-256 `ac3ac0018b4f2bae4d256db30385fb585ef6a648053deeda4f7f7ea7a6abd022`).
The driver reported CLM absent at 1.952389 s, present at 1.953930 s and
firmware up at 1.954708 s. Two successive runs then exposed different
[subscription widths](../emulator-parts-cyw43455-fullmac/src/control/events.rs). In the [X-E5 module](#checking-the-driver-in-a-camera-update)
the legacy read uses a 16-byte mask and a 28-byte shared buffer
(`.text+0x27c84` through `0x27ca8`). The extended request uses a 25-byte
mask and a four-byte header (`.text+0x28608` through `0x28668`).
The public [DHD initialization](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_linux.c#12307)
uses the same two interfaces with different widths.

With both supported, a board replay logged registration of `wlan0` at
2.007556 s and transmit queue startup at 2.307667 s. The host sent Ethernet
before association. In that state the FIFO now validates each frame, counts
a drop and returns credit without forwarding traffic. A later replay of
8,500 guest ms finished with both SDIO functions enabled, nine drops and
no queued frames.

In the phone run the [probe](#driver-probe-request) received a 16-byte
reply at `0x66d61000` from 10000 to 20000. Its four words were
`0x16400, 100, 0, 0`. Seven requests numbered 116 or 117 followed,
then a 144-byte request 110 at `0x66d41c00`. The reply at `0x66d62000`
again had result zero. In the same Linux daemon, dispatch entry 10
at `0x41cf0c + 20` leads to `0x40c9ec` (`WLD_ApCtrl`). The handler calls
`0x413770` at `0x40cad4` with callback `0x40ad30`. That callback prepares
message 119. No such message was visible in the captured queues.
An immediate return value alone cannot establish that a network is on air.
The request carried selector 3 at offset 56 and length zero at offset 124.
The [camera-side image](#driver-probe-request) constructs that request
at `0x032ba5d0`. At `0x032ba640..0x032ba65c` it copies the selector
from the second argument at offset 40, copies the key bytes from offset
44 using the length at offset 108, then stores that length in the request.
The call at `0x032ba6a0` sends 144 bytes to destination 10000.
The empty length is already present on the camera side of the exchange.
The daemon copies those fields at `0x40cac8` and `0x40cab8`. In the
configuration helper, selector 3 follows `0x41ad70..0x41ad88` to
`0x41afb8`. Its format strings at `0x41fee8`, `0x41fea0` and `0x41fef8`
select RSN, WPA-PSK and CCMP. At `0x41b058..0x41b064`, lengths outside
8–64 bytes branch to the error exit at `0x41aec4`. The similar check at
`0x41ae80` belongs to selector 2. This is static control flow. The
observed reply alone does not prove that the daemon reached the check.

The phone run completed 4,119 CMD52 and 1,329 CMD53 replies after startup
restore. It reached the SDK's two credential reads at handles `0x4503` and
`0x4506` at 14,592 and 14,622 guest ms. The password characteristic was
present but its decoded value was empty. At 14,652 guest ms the SDK refused
the handoff. No network was joined.

### Where the X-E5 gets the AP key

In the [connected-phone run](../emulator-parts-bluetooth/README.md#saving-the-connected-phone),
a watch on `0x032ba5d0` recorded core 0 entering with arguments 0 and
`0x06021b10`. The selector was 3 at `0x032ba648`. A separate passive
replay from 11,003 guest ms captured the same arguments. At `0x032ba604`
and `0x032ba6a0` the request pointer was `0x02619140`. After another
1,500 guest ms the saved return address at `0x02619108` was `0x06b196dc`.
The instruction immediately before it calls the request builder.

The following core 0 code pages were read after the credential failure.
Each hash covers 4,096 bytes at the indicated address in X-E5 1.12.

| Address      | SHA-256                                                            |
| ------------ | ------------------------------------------------------------------ |
| `0x06aec000` | `610cc17cf43d20499e227b8b824d31bcc90a9dee77f750a15bea225d4ffe6f85` |
| `0x06b19000` | `837c78a9f2b0836dc8675c300726866e95b808a502f69ef3e9b13870137e3c33` |

- At `0x06aecd3c..0x06aecd68` the camera clears a 64-byte buffer at
  `0x05fc1d28`, calls `0x015be298` with it, and measures the result.
  It stores the pointer and length in the configuration at offsets 24 and 32.
- Calls at `0x06aecdf0`, `0x06aecb34`, `0x06aec9e8` and `0x06b199f4`
  lead to `0x06b19974`. At `0x06b199b0..0x06b199c4` this routine copies
  the bytes and length to offsets 44 and 108 of `0x06021b10`.
  The call at `0x06b196d8` passes that structure to the request builder.
- In the [stream at DAT offset 0x009c02bc](#interrupt-ownership),
  `0x015be298` copies 20 bytes from `0x0285c0dc`. All 20 bytes were zero
  one guest millisecond after restoring Bluetooth startup and again one
  millisecond after restoring the connected phone at 14,172 ms. At the
  second stop the 64-byte destination was also all zero. No key value is
  needed in diagnostic output.
- The routine at `0x015fe194` prepares a value and passes it to the setter
  `0x015be20c` at `0x015fe248`. The write at `0x015be244` targets the
  same 20-byte field. Calls to the wrapper `0x014238ec` occur at
  `0x013f237c` and `0x02fb5828` in the two decoded streams above.

The default Bluetooth example preset requests `setup=done` and `language=en`. The
[X-E5 settings profile](../../catalog/firmware/xe5/1.12/settings.generated.json)
places UI version 7 at byte 1,412 of the settings record. The
[profile builder](../settings/src/lib.rs) applies this field after copying
defaults from the update.

A fresh `--setup-start --sd-card --press bluetooth_button 3300 1650
--press menu_ok_button 5450 150 --expect startup` run with
`--guest-profile` and `--watch-entry` reached controller startup at
5,933 guest ms (5,730,000,175 instructions). Core 0 reached `0x011f3730`
and the migration routine at `0x013f1fdc`. At `0x013f2008` the getter
for setting 1 had returned 7 in W0. The comparison at `0x013f200c`
branches to `0x013f220c` for versions 0 through 6. This run continued
to the version write at `0x013f2020`. Neither call site above, the
wrapper, nor the setter ran through this stop. The 20-byte field was zero.

With [`--as-installed`](../emulator-parts-bluetooth/README.md#starting-without-a-user-profile)
and no buttons, the defaults builder `0x015bbbfc` ran twice. Setting 1
returned 0. The migration path compared that version with the low byte
of setting `0x105a` (6) at `0x013f2374`. Core 0 reached `0x013f237c`,
`0x014238ec`, `0x015fe194`, `0x015be20c` and `0x015be244` in order before
the version write. At 8,100 guest ms (5,471,481,169 instructions), the
field held 20 printable bytes. The other caller at `0x02fb5828` was not
observed. The stock path produced the value without a supplied key.

### Replaying control traffic

Use the [board checkpoint workflow](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
to save a checkpoint before driver initialization. The SDH30 report includes
`protocol_since_restore` for the unassociated endpoint. It counts successful
and failed BCDC replies and groups failures by command, direction, public
variable name and status. It records first and last guest milliseconds and
the latest request and buffer lengths. Unknown names share a label. The
[collector](../emulator-parts-cyw43455-fullmac/src/control/diagnostics.rs) retains at most 64 groups and counts
overflow. The last 48 exchanges include successful commands so that
role changes and failures can be read in order. These diagnostics omit
argument values and reset on restore. They never
select a response.

The [scan test](tests/sdio/scan.rs) models a channel sweep in an empty
environment. The [virtual profile](../emulator-parts-cyw43455-fullmac/src/control/bands.rs) has one receive
chain, channels 1–11 at 20 MHz and no HT or VHT. An escan v1 request
schedules completion from dwell time and channel count. If subscribed,
the host receives an empty result with the request's sync ID through
the [event channel](../emulator-parts-cyw43455-wire/src/event.rs) and an SDIO interrupt. Software
radio disable cancels the sweep independently of interface state.

For a fast independent check, run
`cargo run --offline --locked -p fujimod-emulator-parts-cyw43455 --example ap_probe`.
The [probe](examples/ap_probe.rs) sends synthetic DHD and Linux open and
WPA2 access point requests through the station FIFO. It keeps testing after a negative
reply, so missing operations are visible even if a real host would stop.
Its reports are hypotheses about driver requirements. Compare them with
the stock driver's observed operations before prioritizing changes.

For register discovery, add `--discover-mmio` to a bounded passive
`--restore-board FILE --until-ms MS` run. This records unmodeled accesses
and continues after modeled refusals on the primary bus. A refused read
can return zero. The output marks `counts_as_boot: false`. This option
cannot supply missing asynchronous events or change a negative BCDC
reply. Repeat the batch in strict mode before using it as firmware evidence.

### Virtual access point

The [primary AP](../emulator-parts-cyw43455-fullmac/src/control/ap.rs) requires explicit authentication,
WPA and encryption settings before starting with a nonempty SSID. It accepts
open and WPA2-Personal CCMP configurations and locks the policy until stop. The [radio clock](../emulator-parts-cyw43455-fullmac/src/control/radio.rs) completes
a transition after one virtual millisecond, a model choice. The event mask
controls delivery of WLC_E_LINK independently of the transition. The
[SDIO tests](tests/sdio/access_point.rs) check interrupt delivery, restore
during startup and a partial FIFO read, cancellation and shutdown.

The two synthetic profiles exercise 19 DHD and 15 Linux controls. Each
receives one link-up event. A listener can advance the station clock and use
`Station::next_beacon_ms`, `beacon` and `probe_response` to observe
[management frames](../emulator-parts-cyw43455-wire/src/management.rs) without an FCS. With the
100 TU interval in the probe, the first three deadlines fall at 1, 104 and
206 ms. A late listener receives only the latest due beacon. The probe
restores the station before sending a directed request.

A single [peer](../emulator-parts-cyw43455-wire/src/management/association.rs) may perform open-system
authentication and associate. In WPA2 mode, beacons and probe responses
advertise privacy and RSN. Association requires compatible suites. Beacons, management responses and outbound
data share the AP sequence counter. The [data codec](../emulator-parts-cyw43455-wire/src/data.rs)
bridges unfragmented three-address legacy frames with RFC 1042 LLC/SNAP
headers and Ethernet II. The [CCMP codec](../emulator-parts-cyw43455-wire/src/ccmp.rs) protects these frames. A bounded queue
holds up to 32 outbound frames. The [receive filter](../emulator-parts-cyw43455-fullmac/src/control/filter.rs)
selects local, broadcast, subscribed multicast, all-multicast or
promiscuous delivery. A repeated retry of the last delivered sequence
does not create another FIFO entry. Stopping the AP discards its radio
queue. Host reads already in progress retain their remaining bytes.

A subscribed host receives `ASSOC_IND` with the peer address and request
information elements. Directed unprotected disassociation keeps authentication,
while deauthentication removes it. Both clear stale queued peer traffic and
retry state. The corresponding indications carry the two-byte reason.
The [RSN codec](../emulator-parts-cyw43455-wire/src/rsn.rs) checks WPA2-Personal CCMP information
elements separately. Suite agreement alone does not authorize data.

Both [SDIO functions](src/sdio.rs) must be enabled with FullMAC ready.
An external peer can call `WifiHost::endpoint_input` through the board's
device input path to advance the port to the host tick, exchange frames
and update DAT1 interrupt signaling. The [SDIO tests](tests/sdio/access_point.rs)
check interrupt masks, checkpoint restore and data delivery. These
synthetic tests cover both policies. On a protected BSS, only unicast
EAPOL passes in either direction before key installation. Tests cover
restore with a queued EAPOL frame and refusal of ordinary Ethernet.
The synthetic test `four_way_exchange_key_install_and_encrypted_traffic_through_function_two`
uses the shared [authenticator](../emulator-parts-wifi-network/src/wpa2.rs)
and [supplicant](../emulator-parts-wifi-network/src/wpa2/supplicant.rs).
It exchanges all four EAPOL-Key messages through SDIO and installs one
pairwise key and one group key through interface zero's [wsec_key](../emulator-parts-cyw43455-fullmac/src/control/keys.rs).
It checks encrypted unicast in both directions, group downlink, rejection of
plaintext, bad authentication tags and replay, and preservation of packet
counters on key reinstall and restore with queued traffic.

The [simulated phone](src/phone.rs) scans channels 1–11 with directed
probes, checks the advertised SSID and RSN policy, authenticates and
associates. It answers EAPOL-Key frames and runs the shared DHCP client
over encrypted Ethernet. The SDIO test
`simulated_phone_joins_and_exchanges_protected_ethernet_through_command_port`
uses a synthetic host to complete the handshake, exchange unicast and
broadcast frames and grant a lease.

### Stock X-E5 protected join

Add `--join-wifi` to the [Bluetooth handoff](../emulator-parts-bluetooth/README.md#receiving-wi-fi-credentials-after-initial-setup)
with `--expect wifi`. The simulated phone uses the SDK's credentials only
inside the emulator. Success requires an assigned address, association
and both keys installed at the access point. Use `--download-jpeg` instead
for the [original transfer](../emulator-parts-bluetooth/README.md#downloading-a-captured-original).
With neither flag the run ends at credential delivery. Check `protocol_since_restore.access_point`
for AP milestones. Credentials and keys stay out of the report.

The X-E5 1.12 driver issued four 20-byte `bss` writes before support for
[DHD primary role changes](../emulator-parts-cyw43455-fullmac/src/control/ap.rs). With these accepted, a
strict replay showed DOWN, an `apsta` write, SET_AP and SET_SSID in order,
without an intervening UP. SET_SSID returned NOT_UP at 29,270 board ms.
The APSTA model now starts the interface on a valid AP activation.
Standalone AP mode still requires UP. The model retains the driver's
`scb_probe` policy but does not simulate missed MAC acknowledgments.

The [driver sets the vendor elements](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#11648)
after starting the BSS. An earlier replay refused SET_MACMODE and six
`vndr_ie` writes and ended with the AP offline. The model now accepts
disabled MAC filtering and applies [vendor elements](../emulator-parts-cyw43455-fullmac/src/control/vendor.rs)
to the selected beacon, probe, authentication and association frames.
On the next replay the phone joined and both sides installed keys.

The first 300-byte IPv4 Ethernet frame after key installation had a
different source from the radio transmitter. From-DS frames preserve the
original sender in address three. The [station](../emulator-parts-cyw43455-fullmac/src/station.rs) now
accepts bridged unicast sources for associated data and still requires
local EAPOL. The phone obtained a DHCP lease at 4,887 guest ms after
restore. The SDK subsequently downloaded the original over port 55740
and verified all 1,873,816 bytes. The simulated phone schedules TCP polls
at most one guest millisecond apart and advertises a 1,460-byte receive MSS.

### Unassociated scans

[Scan dwell controls](../emulator-parts-cyw43455-fullmac/src/control/scan.rs) affect subsequent unassociated
scans. [Roaming settings](../emulator-parts-cyw43455-fullmac/src/control/roam.rs) persist across restore.
The 2.4 GHz profile does not switch networks or accept other bands.
An X-E5 replay from the same pre-driver checkpoint produced 99 successful
and 76 failed replies across 30 groups, including bad-band responses to
commands 55, 57 and 59. This run exercised configuration only.

### Checking the driver in a camera update

For each [cataloged update](../../catalog/firmware-versions.generated.json),
invert the bytes starting at the listed file offset, decompress the first
gzip stream and inspect the newc archive. The SHA-256 column covers
`lib/modules/4.9.92/extra/bcmdhd.ko` in that archive.

| Firmware    | Offset      | DHD module SHA-256                                                 |
| ----------- | ----------- | ------------------------------------------------------------------ |
| X-E5 1.12   | `0x4b1fe14` | `b97ac09374193cb6a7050d0e595a0636a250e6164874150bc5bf9254babc656f` |
| X-T5 4.31   | `0x42dfdcc` | `149c8c70634a4eef4554f8623bcdee0853cd275ef55259283b5a81f88c9b6af9` |
| X-T50 1.32  | `0x4adfe14` | `a86dc03cc63278db28f64ad260fcad97e41a3297bffa1818284d7628650a8dd6` |
| X100VI 1.31 | `0x499fe14` | `c3550d887707245c001de6575c865c2fd706c7465f97e2d5acbceedd18b0d5ec` |

All four AArch64 modules contain the version string 100.10.65 (`78c2de1`).
The undefined ELF symbols include `wifi_card_detect`, `sdio_register_driver`,
`sdio_set_block_size`, `sdio_claim_irq`, `sdio_f0_readb`, `sdio_readsb` and
`sdio_memcpy_fromio`. This connects the DHD module to the platform callback
and the Linux SDIO core. These are static observations. They establish
neither the order of commands nor which interrupt path runs on a camera.

The separate Wi-Fi image `etc/bm25/fw_bm25.bin` also varies. On X-E5 it
matches `etc/bm25/cyw43455_prod_7_45_286_apcs.bin` (621,662 bytes, SHA-256
`3a7bed57cc8c376f3b8655d042c41eeb3bdc8292b21c3eb643f79930f6ff2807`).
The other three updates share a 620,518-byte image (SHA-256
`b82e6f6f508c65b10710c25119074c5cf85d312cdf7713ad669cf0ace085ec00`).
The upstream `brcmfmac` references below describe shared chip interfaces.

### Linux SDIO commands

The [Linux 4.9.92 core](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/core/sdio_ops.c#L66-L152)
encodes CMD52 direction in the argument. Its [SDHCI driver](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/host/sdhci.c#L895-L939)
can leave the DMA, direction, block count enable and multiple-block bits
from a previous transfer in place for a command without data. The
[command port tests](tests/sdio.rs) exercise this case, including a direct
write following an SDMA read. Auto CMD and unexpected data phases fail.

The SDH30 driver sets `SDHCI_QUIRK2_SUPPORT_SINGLE`. A one-block CMD53
can use a single host transfer, with count 1 and both multiple-block
selection and block count enable clear. The Linux core also programs
host count 1 for byte mode. The [decoder](../emulator-ip/src/sdhci/sdio.rs)
checks direction, size and count in either mode. The decoder tests supply
the host register values directly. The board tests write them through MMIO.

## Implemented boundary

- `wire` encodes and decodes ordinary unaggregated SDPCM and BDC Ethernet frames. Decoding borrows payloads. Encoding validates before modifying output. Unsupported channels, aggregation flags, and firmware signal extensions are rejected.
- `control` answers interface-zero BCDC `GET_MAGIC`, `GET_VERSION`, and `GET_VAR cur_etheraddr` requests. ABI version 2 is a declared protocol value. Request IDs are echoed. The [unassociated endpoint](../emulator-parts-cyw43455-fullmac/src/control/unassociated.rs) also handles device revision, version and capabilities. It reports an emulator version, an empty optional capability list and protocol errors for unsupported operations. See [driver registration](#driver-registration-and-access-point-request) and [control replay](#replaying-control-traffic).
- `backplane::Backplane` provides explicitly declared, bounded RAM behind function 1's three window registers. Transfers stay within the selected 32 KiB window. The [discovery profile](#backplane-discovery) is optional.
- `station::Station::unassociated` starts without a peer. After AP startup, a peer exchanges management frames and data through the [radio interface](#virtual-access-point).
- `station::Station::associated` connects a declared station MAC to an open `AccessPoint` from `emulator-parts-wifi-network`. It provides a bounded function 2 FIFO, sequence and credit handling, partial reads, and virtual-network traffic. WPA2 configuration is rejected.
- `sdio::Sdio` accepts raw CMD52 and CMD53 argument words at the selected-device boundary. Function 1 provides incrementing backplane transfers. Function 2 accepts [incrementing or fixed writes and fixed-address reads](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L296-L327). The caller supplies the FIFO address and read-only function 0 configuration bytes, including CIS tuples. Functions start disabled and block sizes start unset. Modeled CCCR state includes function enable/readiness, interrupt enable/pending, and bus width. Only the virtual FullMAC profile delays function 2 readiness until processor release.

The [command port](src/sdio.rs) wraps a device in `sdio::CommandPort` with
an explicit supply voltage bit and relative address. It shares the [selection
and transfer checks](../emulator-ip/src/sdhci/sdio.rs) with the MT5931 host.
Call `complete` at the host deadline with the combined SDHCI command word,
argument, effective block registers and exact data extent. The port distinguishes command silence from a zero response.
A selected CMD52 I/O reset clears SDIO configuration and returns to idle.
CMD5, CMD3 and CMD7 select the device for CMD52 and DMA CMD53. The [integration
test](tests/sdio.rs) exercises RAM, the FIFO and interrupt state across deselection.
The board still owns MMIO, DMA, response framing and scheduling.

For callers supplying their own selection logic, call `Sdio::extended` at the transfer deadline. Use `next_poll_ms` and `poll` to advance virtual peers when no host traffic arrives. For in-band delivery enable both functions, then enable the master and function 1 interrupts. Without the discovery profile, a nonempty function 2 FIFO raises the function 1 pending bit, matching the [Linux WLAN interrupt handler](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L76-L160). Route `irq()` through the host. Out-of-band GPIO routing belongs to the board.

## Backplane discovery

`Backplane::new(base, size)?.with_4345_rev6_discovery(erom_base)?` adds
read-only identification for a virtual BCM4345 revision 6. A
[public driver trace](https://community.infineon.com/t5/AIROC-Wi-Fi-and-Wi-Fi-Bluetooth/LBEE5HY1MW-230-brcmf-chip-cr4-set-passive-is-hanging-while-boot-up/td-p/269104)
reports signature `0x15264345` at `0x18000000` and the following five
cores with nonzero register bases. This trace describes a separate module.
The camera's exact enumeration ROM has not been verified.

| Core ID | Revision | Register base | Wrapper base |
| ------- | -------- | ------------- | ------------ |
| 0x800   | 51       | 0x18000000    | 0x18100000   |
| 0x812   | 54       | 0x18001000    | 0x18101000   |
| 0x83e   | 9        | 0x18002000    | 0x18102000   |
| 0x83c   | 14       | 0x18003000    | 0x18103000   |
| 0x829   | 21       | 0x18004000    | 0x18104000   |

The caller selects a separate 4 KiB enumeration page. ChipCommon offset
`0xfc` points to it. The [model](src/backplane/discovery.rs) generates a
minimal table for the [Linux AI scanner](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L833-L961).
Each component uses the [Broadcom manufacturer and generic class codes](https://github.com/torvalds/linux/blob/v6.18/include/linux/bcma/bcma.h#L61-L73),
one 4 KiB slave port and one slave wrapper. These are virtual descriptor
choices. The trace's two entries without a register base are omitted.
The [test](tests/sdio.rs) programs the window with CMD52 and walks the table
using [flagged, aligned 32-bit CMD53 reads](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L222-L262).
The identification registers and enumeration ROM reject writes.

The [X-E5 setup](../../catalog/firmware/xe5/1.12/xp5-boot/setup-handoff.toml)
selects this profile with an enumeration page at `0x18108000`. The chip
revision and page address are simulation choices. The [board test](../emulator-xp5-board/src/board/wifi.rs)
reads the signature and pointer through SDH30 ADMA2, changes the window
using CMD52, restores a checkpoint and reads the component IDs and
register bases over CMD53. Recreate setup checkpoints when switching
between RAM-only and discovery profiles.

## AI wrapper controls

The [five wrapper pages](src/backplane/discovery/wrapper.rs) use the same
[flagged 32-bit window transfers](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L244-L282).
Each has independent [BCMA control and reset registers](https://github.com/torvalds/linux/blob/v6.18/include/linux/bcma/bcma_regs.h#L29-L43).

| Offset  | Register    | Modeled signals                                                      |
| ------- | ----------- | -------------------------------------------------------------------- |
| `0x408` | `IOCTL`     | Clock enable (bit 0), force gated clocks (bit 1), core-specific bits |
| `0x800` | `RESET_CTL` | Reset line (bit 0)                                                   |
| `0x804` | `RESET_ST`  | Read-only, zero outstanding operations                               |

The [core-specific bits](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L77-L82)
are CPU halt (bit 5) on CR4, and PHY clock enable (bit 2) and PHY reset
(bit 3) on D11. The virtual profile starts each core with clock enable
set and reset clear. It refuses ChipCommon register reads unless that
core meets the [driver's enabled test](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L264-L277).
Wrapper access remains available throughout reset. Reset takes effect at
transfer completion. There is no modeled transaction queue to drain
during the [reset status wait](https://github.com/torvalds/linux/blob/v6.18/drivers/bcma/core.c#L42-L76).

The [SDIO tests](tests/sdio.rs) exercise the Linux
[disable](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L350-L382)
and [reset](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L434-L492)
sequences. They restore a checkpoint with
[CR4 halted](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L1067-L1077)
and [D11 held in reset](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L1308-L1336).
These signals preserve the declared RAM. Only the
[virtual FullMAC profile](#virtual-fullmac-startup) publishes readiness. PHY behavior and
physical reset timing remain unmodeled.

## CR4 memory sizing

When the rev6 discovery profile has [800 KiB at `0x198000`](#x-e5-host-probe),
the [CR4 register model](src/backplane/discovery.rs) supports the
[Linux memory sizing loop](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L634-L668).
With CR4 clocked and out of reset, read CAP at `0x18002004`, sum the
low two nibbles, write each zero-based index to `0x18002040` and read
BANKINFO at `0x18002044`. CPU halt leaves these registers available.

The virtual layout uses four A banks and three B banks. The first six
banks each contain 16 units of 8 KiB and the last contains four units.
The total and base come from the driver trace. Bank boundaries and
resetting the index to zero are simulation choices. The [SDIO test](tests/sdio.rs)
sums all banks, writes the last RAM word, restores the selected bank
and checks refusal of invalid writes and reads during reset.

## Function 1 clock requests

CMD52 exposes CHIPCLKCSR at `0x1000e`. Its six control bits retain host writes,
including the Linux ALP request/poll/force sequence. Bits 6 and 7 report ALP and
HT availability and ignore writes. `clock_control()` lets an external clock
model observe requests. `set_clock_available(alp, ht)` supplies actual modeled
availability, rejects HT without ALP, and leaves requests unchanged. Both
availability bits start clear and survive checkpoints with the control bits.

This follows the [Linux register definitions](https://github.com/torvalds/linux/blob/adc218676eef25575469234709c2d87185ca223a/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L175-L196)
and [ALP preparation sequence](https://github.com/torvalds/linux/blob/adc218676eef25575469234709c2d87185ca223a/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L3843-L3887).
A board can instead configure [timed availability](src/sdio/clock.rs) with
`CommandPort::with_clock_latency`. On X-E5, the crystal and then the PLL
each take one simulated guest millisecond. These are unmeasured profile
inputs. Repeated requests preserve pending deadlines. Releasing the request
clears availability immediately. The [board test](../emulator-xp5-board/src/board/wifi.rs)
restores a pending request and checks both transitions through CMD52.
Recreate startup checkpoints when switching clock sources. The virtual
SDIOD latches chip-active on a rising HT signal. The [clock-only filter](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#1421)
at `0x10009` bit 2 keeps other latched sources pending until unmasked.
Autonomous demand, power gating and CMD53 miscellaneous-register transfers
remain unmodeled.

The [CMD52 tests](tests/sdio.rs) check polling, forcing ALP and disabling the
pull-ups at `0x1000f`. The [Broadcom bit definitions](https://android.googlesource.com/kernel/msm/+/b25668b0a8d7683319d5d8210b417dbb205d1c7f/drivers/net/wireless/bcmdhd/include/sbsdio.h#145)
cover the four low bits. Reading before the first write fails because
the reset value is unknown. The model records the setting without
simulating electrical effects.

## Scope limits

The virtual AP accepts one legacy peer. This crate does not execute CYW43455 firmware, detect nearby physical networks, join an AP as a scanning client, run the host's WPA authenticator or identify the camera's physical module. The [revision response](../emulator-parts-cyw43455-fullmac/src/control/revision.rs) describes the virtual chip and leaves board identity unset. The open preassociated station is explicit test configuration.

The current model omits aggregated SDPCM, firmware flow-control signals, checksum offload execution, and general firmware ioctls. Transport resource ceilings are emulator policy. The supplied CIS and FIFO address must come from the integration's own evidence.

## Checkpoints

`Sdio::checkpoint` stores the backplane RAM, partial function setup, station
clock, credits, unread FIFO bytes and interrupt state. Validation checks the
constructor inputs, including the access point, before replacing live state.
A rejected restore leaves the running device intact. The [SDIO tests](tests/sdio.rs)
resume a partial reply without executing the request twice.
Checkpoints can contain installed keys. Keep them local and regenerate
snapshots made before the key state was added.

`CommandPort::checkpoint` also preserves selection, checks the supply and
relative address, and stores one device checkpoint. The [port test](tests/sdio.rs)
resumes in standby with an unread reply, reselects the device and reads the
reply once. The host must save any scheduled command separately.

A station with TCP or virtual PC activity cannot be saved or replaced by a
restore. This prevents losing host sockets and queued traffic. Recreate the
network session after restoring a checkpoint taken before those exchanges.

## Tests

Run from the repository root.

```sh
cargo test --locked -p fujimod-emulator-parts-cyw43455
cargo test --locked -p fujimod-emulator-parts-cyw43455 --example ap_probe
```

Unit tests cover wire validation, atomic encoding, BCDC query handling, and bounded backplane access. `tests/sdio.rs` exercises raw CMD52/CMD53 function enablement, RAM round trips, block sizes, control replies, response credits, partial FIFO reads, interrupt gating, and rejected operations.

`tests/station.rs` exercises virtual-PC discovery and registration through raw CMD52 function and interrupt configuration, followed by CMD53 SDPCM/BDC Ethernet transfers. It checks response credits, partial reads, IRQ state, TCP checksums, and the registration response. Additional station tests cover sequence wrap and refused frames. These tests do not demonstrate a camera firmware boot or radio connection.

## Public protocol references

- [Infineon CYW43455 datasheet, section 9.1](https://www.infineon.com/assets/row/public/documents/30/49/infineon-cyw43455-datasheet-en.pdf#page=43) describes function 0 configuration, function 1 backplane access, and function 2 WLAN transfers.
- [Linux v6.18 SDIO IDs](https://github.com/torvalds/linux/blob/v6.18/include/linux/mmc/sdio_ids.h#L56-L83) define Broadcom vendor `0x02d0` and CYW43455 device `0xa9bf`. Enumeration data remains caller supplied.
- [Linux v6.18 MMC SDIO definitions](https://github.com/torvalds/linux/blob/v6.18/include/linux/mmc/sdio.h) and [SDIO command handling](https://github.com/torvalds/linux/blob/v6.18/drivers/mmc/core/sdio_ops.c) define CMD52/CMD53 arguments and CCCR/FBR fields.
- [Linux v6.18 brcmfmac SDPCM](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L1329-L1512) defines frame lengths, channels, offsets, sequence numbers, and transmit windows.
- [Linux v6.18 BCDC and BDC](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcdc.c#L25-L76) defines control and Ethernet headers. [BDC decoding](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcdc.c#L280-L330) establishes firmware-signal offset units.
- [Linux v6.18 backplane registers](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.h#L74-L128) and [RAM transfers](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L670-L739) establish window addressing and byte-count transfers.

These references supply protocol facts for the original implementation. Source comments record additional pinned evidence for the supported control queries.
