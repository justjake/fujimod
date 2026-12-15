# CYW43455 Wi-Fi transport

`fujimod-emulator-parts-cyw43455` models a bounded SDIO Wi-Fi transport for an explicitly preassociated station on a declared open virtual network. It consumes SDIO command arguments, packet bytes, and elapsed milliseconds. Bluetooth uses a separate HCI UART transport.

## Implemented boundary

- `wire` encodes and decodes ordinary unaggregated SDPCM and BDC Ethernet frames. Decoding borrows payloads. Encoding validates before modifying output. Unsupported channels, aggregation flags, and firmware signal extensions are rejected.
- `control` answers interface-zero BCDC `GET_MAGIC`, `GET_VERSION`, and `GET_VAR cur_etheraddr` requests. ABI version 2 is a declared protocol value. Request IDs are echoed. Unsupported commands and configuration writes fail.
- `backplane::Backplane` provides explicitly declared, bounded RAM behind function 1's three window registers. Transfers stay within the selected 32 KiB window. No chip registers or executable firmware are synthesized.
- `station::Station::associated` connects a declared station MAC to an open `AccessPoint` from `emulator-parts-wifi-network`. It provides a bounded function 2 FIFO, sequence and credit handling, partial reads, and virtual-network traffic. WPA2 configuration is rejected.
- `sdio::Sdio` accepts raw CMD52 and CMD53 argument words at the selected-device boundary. Function 1 provides incrementing backplane transfers. Function 2 provides fixed-address FIFO transfers. The caller supplies the FIFO address and read-only function 0 configuration bytes, including CIS tuples. Functions start disabled and block sizes start unset. Modeled CCCR state includes function enable/readiness, interrupt enable/pending, and bus width. Function enable is immediate in this running-device model.

The host owns SDIO selection, response framing, DMA, and transfer deadlines. Call `extended` at the transfer deadline. Use `next_poll_ms` and `poll` to advance virtual peers when no host traffic arrives. For in-band delivery enable both functions, then enable the master and function 1 interrupts. A nonempty function 2 FIFO raises the function 1 pending bit, matching the [Linux WLAN interrupt handler](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L76-L160). Route `irq()` through the host. Out-of-band GPIO routing belongs to the board.

## Scope limits

This crate does not boot a CYW43455, execute downloaded firmware, perform radio scanning or association, implement WPA authentication, or identify a board. RAM contents do not establish firmware readiness. Firmware version strings, capabilities, calibration, and unsupported register behavior are not fabricated. The open preassociated station is explicit test configuration.

The current model omits aggregated SDPCM, firmware flow-control signals, checksum offload execution, and general firmware ioctls. Transport resource ceilings are emulator policy. The supplied CIS and FIFO address must come from the integration's own evidence.

## Tests

Run from the repository root.

```sh
cargo test --locked -p fujimod-emulator-parts-cyw43455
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
