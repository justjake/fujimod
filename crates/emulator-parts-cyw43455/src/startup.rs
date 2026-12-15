//! SDPCM startup data for a virtual firmware implementation.
//!
//! The caller owns the firmware lifecycle and reserves the scratch region.
//! Publishing memory does not start a CPU, enable a function or post a mailbox.
//!
//! * Broadcom DHD 100.10.315.x [writes the token](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#4589)
//!   and [accepts shared version 3](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#3514)
//!   even when compiled with its [version 1 header](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/bcmsdpcm.h#278).
//! * [Linux](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L365-L387)
//!   and [Nexmon](https://github.com/seemoo-lab/nexmon/blob/fe7c7481dc15dac1e4fee69576e961982cb0064b/patches/driver/brcmfmac_4.9.y-nexmon/sdio.c#L362-L384)
//!   define the 64-byte little-endian structure. Only the version and optional
//!   console pointer are populated. No debug flags, IDs or strings are supplied.
//! * [Console layout](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/hnd_cons.h#35)
//!   uses the ordinary 128-byte input buffer. The [host dump reader](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L2981-L3019)
//!   limits the log to 2024 bytes.

use std::ops::Range;

/// SDPCM wire protocol version, independent of the shared structure version.
/// [Mailbox fields](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/bcmsdpcm.h#88).
pub const PROTOCOL_VERSION: u32 = 4;
/// To-host mailbox data for device readiness after enable.
pub const DEV_READY: u32 = (PROTOCOL_VERSION << 16) | 0x02;
/// To-host mailbox data for firmware readiness for protocol traffic.
pub const FW_READY: u32 = (PROTOCOL_VERSION << 16) | 0x08;

/// Size of the version 3 shared structure in bytes.
pub const SHARED_BYTES: u32 = 64;
/// Size of the console including its input buffer, excluding the output ring.
pub const CONSOLE_BYTES: u32 = 28 + 128;
const SHARED_VERSION: u32 = 3;
const MAX_LOG_BYTES: u32 = 2024;

fn is_token(word: u32) -> bool {
    (word >> 16) == (!word & 0xffff)
}

/// Validate the final TCM word and return the absolute, padded NVRAM byte
/// range, excluding the token. DHD also encodes an empty range when no
/// variables are supplied. This validates geometry, not the variable text.
pub fn nvram_range(tcm_base: u32, tcm: &[u8]) -> Result<Range<u32>, String> {
    if !tcm_base.is_multiple_of(4) || !tcm.len().is_multiple_of(4) {
        return Err("unaligned SDPCM TCM region".into());
    }
    let (data, last) = tcm
        .split_last_chunk::<4>()
        .ok_or("missing SDPCM length token")?;
    let offset = u32::try_from(data.len()).map_err(|_| "TCM exceeds address space")?;
    let end = tcm_base.checked_add(offset).ok_or("TCM address overflow")?;
    let token = u32::from_le_bytes(*last);
    if !is_token(token) {
        return Err("invalid SDPCM length token complement".into());
    }
    let bytes = (token & 0xffff) * 4;
    if bytes > offset {
        return Err("SDPCM variables exceed TCM".into());
    }
    Ok(end - bytes..end)
}

/// Publish a virtual shared block at the word-aligned start of an absolute
/// scratch range. The caller must reserve this range outside its image and
/// other live data. The whole range must precede NVRAM. An optional empty
/// console and its output ring follow the shared block immediately.
///
/// Validation precedes all writes. Only the used prefix and the final TCM
/// word change. The latter replaces the length token with the shared pointer.
pub fn publish(
    tcm_base: u32,
    tcm: &mut [u8],
    scratch: Range<u32>,
    console_log_bytes: Option<u32>,
) -> Result<(), String> {
    let nvram = nvram_range(tcm_base, tcm)?;
    let addr = scratch.start;
    // Linux and DHD reject a null pointer or any word resembling a token.
    if addr == 0 || is_token(addr) || !addr.is_multiple_of(4) {
        return Err("invalid SDPCM shared pointer".into());
    }
    let required = SHARED_BYTES
        + match console_log_bytes {
            None => 0,
            Some(n @ 1..=MAX_LOG_BYTES) => CONSOLE_BYTES + n,
            Some(_) => return Err("invalid SDPCM console log size".into()),
        };
    if addr < tcm_base || scratch.end > nvram.start || scratch.end.saturating_sub(addr) < required {
        return Err("SDPCM scratch range outside free TCM or too small".into());
    }

    let start = (addr - tcm_base) as usize;
    let block = &mut tcm[start..start + required as usize];
    block.fill(0);
    block[..4].copy_from_slice(&SHARED_VERSION.to_le_bytes());
    if let Some(size) = console_log_bytes {
        let console = addr + SHARED_BYTES;
        block[20..24].copy_from_slice(&console.to_le_bytes());
        let header = &mut block[SHARED_BYTES as usize..];
        header[8..12].copy_from_slice(&(console + CONSOLE_BYTES).to_le_bytes());
        header[12..16].copy_from_slice(&size.to_le_bytes());
    }
    let token = (nvram.end - tcm_base) as usize;
    tcm[token..].copy_from_slice(&addr.to_le_bytes());
    Ok(())
}
