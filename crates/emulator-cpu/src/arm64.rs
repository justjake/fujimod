//! AArch64 architectural mechanisms, independent of a host execution backend.
use super::{Access, Register};

pub mod checkpoint;
pub mod cortex_a53;

/// Resolve a register name used by AArch64 sessions or their ARM32 companions.
pub fn register(name: &str) -> Result<Register, String> {
    match name {
        "pc" => Ok(Register::Pc),
        "sp" => Ok(Register::Sp),
        _ if name.eq_ignore_ascii_case("SP_EL3") => Ok(Register::SpEl3),
        "pstate" => Ok(Register::Pstate),
        "fpcr" => Ok(Register::Fpcr),
        "fpsr" => Ok(Register::Fpsr),
        _ => {
            if let Some(r) = name
                .strip_prefix('x')
                .and_then(|n| n.parse::<u8>().ok())
                .filter(|n| *n <= 30)
            {
                return Ok(Register::X(r));
            }
            if let Some(r) = name
                .strip_prefix('r')
                .and_then(|n| n.parse::<u8>().ok())
                .filter(|n| *n <= 15)
            {
                return Ok(Register::Arm32(super::arm::Register::R(r)));
            }
            if let Some(r) = name
                .strip_prefix("sys:")
                .and_then(|n| u16::from_str_radix(n.trim_start_matches("0x"), 16).ok())
            {
                return Ok(Register::Arm64System(
                    super::arm::SystemRegister::from_encoding(r),
                ));
            }
            Ok(Register::Arm64System(system_register(name)?))
        }
    }
}

/// Named architectural registers used by checked handoffs and inspection.
pub fn system_register(name: &str) -> Result<super::arm::SystemRegister, String> {
    let n = name.to_ascii_uppercase();
    let v = match n.as_str() {
        "MIDR_EL1" => 0xc000,
        "CURRENTEL" => 0xc212,
        "CNTFRQ_EL0" => 0xdf00,
        "MPIDR_EL1" => 0xc005,
        "SCTLR_EL1" => 0xc080,
        "CCSIDR_EL1" => 0xc800,
        "CLIDR_EL1" => 0xc801,
        "CSSELR_EL1" => 0xd000,
        "CTR_EL0" => 0xd801,
        "CPACR_EL1" => 0xc082,
        "TTBR0_EL1" => 0xc100,
        "TTBR1_EL1" => 0xc101,
        "TCR_EL1" => 0xc102,
        "SPSR_EL1" => 0xc200,
        "ELR_EL1" => 0xc201,
        "SP_EL0" => 0xc208,
        "ESR_EL1" => 0xc290,
        "FAR_EL1" => 0xc300,
        "MAIR_EL1" => 0xc510,
        "VBAR_EL1" => 0xc600,
        "TPIDR_EL1" => 0xc684,
        "TPIDR_EL0" => 0xde82,
        "TPIDRRO_EL0" => 0xde83,
        "CNTKCTL_EL1" => 0xc708,
        "CNTV_CTL_EL0" => 0xdf19,
        "CNTV_CVAL_EL0" => 0xdf1a,
        "SP_EL1" => 0xe208,
        "SP_EL2" => 0xf208,
        "SPSR_EL3" => 0xf200,
        "ELR_EL3" => 0xf201,
        "SCR_EL3" => 0xf088,
        "SCTLR_EL3" => 0xf080,
        "VBAR_EL3" => 0xf600,
        "ICC_PMR_EL1" => 0xc230,
        "ICC_IGRPEN0_EL1" => 0xc666,
        "ICC_IGRPEN1_EL1" => 0xc667,
        "ICC_SRE_EL1" => 0xc665,
        "ICC_SRE_EL2" => 0xe64d,
        "ICC_IGRPEN1_EL3" => 0xf667,
        _ => u16::from_str_radix(name.trim_start_matches("0x"), 16)
            .map_err(|_| format!("unknown sysreg {name}"))?,
    };
    Ok(super::arm::SystemRegister::from_encoding(v))
}
/// EL1 stage-1 translation inputs. Table reads must be observational RAM reads.
/// This walker implements little-endian, pre-LPA2 4/16/64 KiB translation with
/// up to 48-bit VA/PA, AP/AF, hierarchical permissions, WXN and PAN.
/// Features that would change these semantics are refused explicitly.
#[derive(Clone, Copy, Debug)]
pub struct TranslationState {
    pub sctlr: u64,
    pub tcr: u64,
    pub ttbr0: u64,
    pub ttbr1: u64,
    pub pstate: u64,
}
impl TranslationState {
    pub fn translate(
        self,
        va: u64,
        access: Access,
        read: impl FnMut(u64) -> Result<u64, String>,
    ) -> Result<u64, String> {
        self.walk(va, access, read).map(|(pa, _)| pa)
    }
    /// Physical address and optional MAIR attribute index. None denotes the
    /// MMU-disabled Device-memory regime, not an assumed Normal mapping.
    pub fn walk(
        self,
        va: u64,
        access: Access,
        read: impl FnMut(u64) -> Result<u64, String>,
    ) -> Result<(u64, Option<u8>), String> {
        self.walk_faulting(va, access, read).map_err(|e| match e {
            WalkError::Fault(_, why) | WalkError::Other(why) => why,
        })
    }
    /// The architectural fault an access raises, or None if it translates.
    /// Errors are inputs this walker refuses, not guest faults.
    pub fn fault(
        self,
        va: u64,
        access: Access,
        read: impl FnMut(u64) -> Result<u64, String>,
    ) -> Result<Option<Fault>, String> {
        match self.walk_faulting(va, access, read) {
            Ok(_) => Ok(None),
            Err(WalkError::Fault(fault, _)) => Ok(Some(fault)),
            Err(WalkError::Other(why)) => Err(why),
        }
    }
    fn walk_faulting(
        self,
        mut va: u64,
        access: Access,
        mut read: impl FnMut(u64) -> Result<u64, String>,
    ) -> Result<(u64, Option<u8>), WalkError> {
        let err = |why: &str| format!("AArch64 {access:?} at {va:#x}: {why}");
        if self.pstate & 0x1c != 0 && self.pstate & 0x1c != 4 {
            return Err(err("only AArch64 EL0/EL1 translation is supported").into());
        }
        if self.sctlr & 1 == 0 {
            return Ok((va, None));
        }
        if self.sctlr & (1 << 25) != 0 {
            return Err(err("big-endian translation tables unsupported").into());
        }
        // DS (LPA2), HA/HD (hardware descriptor mutation), TBI instruction
        // modifiers, E0PD and SVE MTE permission extensions are not modeled.
        if self.tcr & ((1 << 59) | (3 << 39) | (3 << 51) | (3 << 55)) != 0 {
            return Err(err("unsupported TCR translation extension").into());
        }
        let upper = va & (1 << 55) != 0;
        let (sz, tg, disabled, tbi, hpd, ttbr) = if upper {
            (
                ((self.tcr >> 16) & 63) as u32,
                (self.tcr >> 30) & 3,
                self.tcr & (1 << 23) != 0,
                self.tcr & (1 << 38) != 0,
                self.tcr & (1 << 42) != 0,
                self.ttbr1,
            )
        } else {
            (
                (self.tcr & 63) as u32,
                (self.tcr >> 14) & 3,
                self.tcr & (1 << 7) != 0,
                self.tcr & (1 << 37) != 0,
                self.tcr & (1 << 41) != 0,
                self.ttbr0,
            )
        };
        if disabled {
            return Err(WalkError::Fault(
                Fault::Translation(0),
                err("translation table walks disabled"),
            ));
        }
        if tbi {
            va = if upper {
                va | (0xff << 56)
            } else {
                va & !(0xff << 56)
            };
        }
        let (page, index): (u32, u32) = match (upper, tg) {
            (false, 0) | (true, 2) => (12, 9),
            (false, 2) | (true, 1) => (14, 11),
            (false, 1) | (true, 3) => (16, 13),
            _ => return Err("reserved AArch64 translation granule".to_string().into()),
        };
        let bits = 64 - sz;
        if bits < page + 1 || bits > 48 {
            return Err(format!("unsupported AArch64 VA width {bits}").into());
        }
        let mask = (1u64 << bits) - 1;
        if (!upper && va & !mask != 0) || (upper && va & !mask != !mask) {
            return Err(WalkError::Fault(
                Fault::Translation(0),
                format!("AArch64 VA {va:#x} outside configured range"),
            ));
        }
        let pa_bits = match (self.tcr >> 32) & 7 {
            0 => 32,
            1 => 36,
            2 => 40,
            3 => 42,
            4 => 44,
            5 => 48,
            _ => {
                return Err("AArch64 PA widths above 48 bits unsupported"
                    .to_string()
                    .into());
            }
        };
        let pa_mask = (1u64 << pa_bits) - 1;
        let levels = (bits - page).div_ceil(index);
        let first = 4 - levels;
        let first_bits = bits - page - index * (levels - 1);
        let mut table = ttbr & 0x0000_ffff_ffff_ffff & !((1u64 << (first_bits + 3)) - 1);
        let fault = |f: Fault, why: &str| WalkError::Fault(f, why.into());
        let (mut no_user, mut read_only, mut pxn, mut uxn) = (false, false, false, false);
        for level in first..4 {
            if table & !pa_mask != 0 {
                return Err(fault(
                    Fault::AddressSize(level as u8),
                    "AArch64 table address exceeds IPS",
                ));
            }
            let shift = page + index * (3 - level);
            let nbits = if level == first { first_bits } else { index };
            let descriptor = read(table + ((va >> shift) & ((1u64 << nbits) - 1)) * 8)?;
            let kind = descriptor & 3;
            if kind & 1 != 0 && descriptor & (3 << 48) != 0 {
                return Err("AArch64 descriptor uses unsupported PA extension bits"
                    .to_string()
                    .into());
            }
            if kind == 3 && level < 3 {
                if descriptor & (((1u64 << page) - 1) & !0xfff) != 0 {
                    return Err("misaligned AArch64 table descriptor".to_string().into());
                }
                if !hpd {
                    no_user |= descriptor & (1 << 61) != 0;
                    read_only |= descriptor & (1 << 62) != 0;
                    pxn |= descriptor & (1 << 59) != 0;
                    uxn |= descriptor & (1 << 60) != 0;
                }
                table = descriptor & 0x0000_ffff_ffff_ffff & !((1 << page) - 1);
                continue;
            }
            if !((kind == 3 && level == 3)
                || (kind == 1 && level > 0 && level < 3 && !(page != 12 && level == 1)))
            {
                return Err(WalkError::Fault(
                    Fault::Translation(level as u8),
                    format!("invalid AArch64 L{level} descriptor {descriptor:#x} at {va:#x}"),
                ));
            }
            if descriptor & (1 << 10) == 0 {
                return Err(fault(
                    Fault::AccessFlag(level as u8),
                    "AArch64 access flag fault",
                ));
            }
            if descriptor & (((1u64 << shift) - 1) & !0xfff) != 0 {
                return Err("misaligned AArch64 block/page descriptor"
                    .to_string()
                    .into());
            }
            let user = !no_user && descriptor & (1 << 6) != 0;
            let writable = !read_only && descriptor & (1 << 7) == 0;
            let el0 = self.pstate & 0xc == 0;
            if el0 && !user {
                return Err(fault(
                    Fault::Permission(level as u8),
                    "AArch64 EL0 access denied",
                ));
            }
            if access == Access::Write && !writable {
                return Err(fault(
                    Fault::Permission(level as u8),
                    "AArch64 write permission fault",
                ));
            }
            if !el0 && user && self.pstate & (1 << 22) != 0 && access != Access::Fetch {
                return Err(fault(
                    Fault::Permission(level as u8),
                    "AArch64 PAN permission fault",
                ));
            }
            if access == Access::Fetch
                && (if el0 {
                    uxn || descriptor & (1 << 54) != 0
                } else {
                    pxn || descriptor & (1 << 53) != 0 || (user && writable)
                } || (self.sctlr & (1 << 19) != 0 && writable))
            {
                return Err(fault(
                    Fault::Permission(level as u8),
                    "AArch64 execute permission fault",
                ));
            }
            let base = descriptor & 0x0000_ffff_ffff_ffff & !((1 << shift) - 1);
            if base & !pa_mask != 0 {
                return Err(fault(
                    Fault::AddressSize(level as u8),
                    "AArch64 output address exceeds IPS",
                ));
            }
            return Ok((
                base | (va & ((1 << shift) - 1)),
                Some(((descriptor >> 2) & 7) as u8),
            ));
        }
        unreachable!()
    }
}

/// An EL1 stage-1 fault and the lookup level that raised it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    AddressSize(u8),
    Translation(u8),
    AccessFlag(u8),
    Permission(u8),
}
impl Fault {
    /// The ESR_ELx.{I,D}FSC fault status code.
    pub fn status(self) -> u32 {
        match self {
            Fault::AddressSize(l) => l as u32,
            Fault::Translation(l) => 4 + l as u32,
            Fault::AccessFlag(l) => 8 + l as u32,
            Fault::Permission(l) => 12 + l as u32,
        }
    }
}
enum WalkError {
    Fault(Fault, String),
    Other(String),
}
impl From<String> for WalkError {
    fn from(why: String) -> Self {
        WalkError::Other(why)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exclusive {
    pub load: bool,
    pub acquire_release: bool,
    pub bytes: u8,
    pub pair: bool,
    pub base: u8,
    pub first: u8,
    pub second: u8,
    pub status: u8,
}
/// Base A64 exclusive accesses, including byte/halfword and register pairs.
/// Ordered non-exclusive and LSE encodings are deliberately excluded.
pub fn decode_exclusive(word: u32) -> Result<Option<Exclusive>, String> {
    if word & 0x3f80_0000 != 0x0800_0000 {
        return Ok(None);
    }
    let load = word & (1 << 22) != 0;
    let pair = word & (1 << 21) != 0;
    let size = (word >> 30) & 3;
    let status = ((word >> 16) & 31) as u8;
    let second = ((word >> 10) & 31) as u8;
    if (load && status != 31) || (!pair && second != 31) || (pair && size < 2) {
        return Err("reserved/LSE A64 exclusive encoding".into());
    }
    let base = ((word >> 5) & 31) as u8;
    let first = (word & 31) as u8;
    if (load && pair && first == second)
        || (!load
            && status != 31
            && (status == first || (pair && status == second) || (base != 31 && status == base)))
    {
        return Err("constrained-unpredictable A64 exclusive register overlap".into());
    }
    Ok(Some(Exclusive {
        load,
        acquire_release: word & (1 << 15) != 0,
        bytes: if pair {
            4 << size.saturating_sub(2)
        } else {
            1 << size
        },
        pair,
        base,
        first,
        second,
        status,
    }))
}

#[derive(Debug)]
pub struct Transfer {
    pub address: u64,
    pub register: u8,
    pub size: u8,
    pub signed: bool,
    pub wide: bool,
}
#[derive(Debug)]
pub struct LoadStore {
    pub load: bool,
    pub simd: bool,
    pub transfers: arrayvec::ArrayVec<Transfer, 2>,
    pub writeback: Option<(u8, u64)>,
}
fn sx(v: u64, b: u32) -> i64 {
    ((v << (64 - b)) as i64) >> (64 - b)
}
fn zr(register: &impl Fn(u8) -> Result<u64, String>, r: u8) -> Result<u64, String> {
    if r == 31 { Ok(0) } else { register(r) }
}

/// Scalar/pair/literal, register offsets, and integer LDAR/STLR.
/// SIMD transfers are for protected RAM; atomics/exclusives fail explicitly.
pub fn decode_load_store(
    word: u32,
    pc: u64,
    register: impl Fn(u8) -> Result<u64, String>,
) -> Result<LoadStore, String> {
    let w = word as u64;
    let rt = (w & 31) as u8;
    let rn = ((w >> 5) & 31) as u8;
    let size = 1u8 << ((w >> 30) & 3);
    let mut out = LoadStore {
        load: false,
        simd: w & (1 << 26) != 0,
        transfers: arrayvec::ArrayVec::new(),
        writeback: None,
    };
    let (address, signed, wide, bytes);
    if w & 0x3b00_0000 == 0x1800_0000 {
        let opc = w >> 30;
        if opc == 3 {
            return Err("PRFM abort".into());
        }
        address = pc.wrapping_add_signed(sx((w >> 5) & 0x7ffff, 19) * 4);
        signed = !out.simd && opc == 2;
        wide = opc != 0;
        bytes = if out.simd {
            1 << (opc + 2)
        } else if opc == 1 {
            8
        } else {
            4
        };
        out.load = true;
    } else if w & 0x3a00_0000 == 0x2800_0000 {
        let opc = w >> 30;
        out.load = w & (1 << 22) != 0;
        if opc == 3 || (!out.simd && opc == 1 && !out.load) {
            return Err("reserved integer pair".into());
        }
        bytes = if out.simd {
            1 << (opc + 2)
        } else if opc == 2 {
            8
        } else {
            4
        };
        signed = !out.simd && opc == 1;
        wide = opc != 0;
        let base = register(rn)?;
        let delta = sx((w >> 15) & 127, 7) * bytes as i64;
        let mode = (w >> 23) & 3;
        address = if mode == 1 {
            base
        } else {
            base.wrapping_add_signed(delta)
        };
        if mode == 1 || mode == 3 {
            out.writeback = Some((rn, base.wrapping_add_signed(delta)));
        }
        out.transfers.push(Transfer {
            address: address.wrapping_add(bytes as u64),
            register: ((w >> 10) & 31) as u8,
            size: bytes,
            signed,
            wide,
        });
    } else if w & 0x3f9f_fc00 == 0x089f_fc00 {
        // LDAR/STLR, non-exclusive.
        out.load = w & (1 << 22) != 0;
        address = register(rn)?;
        bytes = size;
        signed = false;
        wide = size == 8;
    } else if w & 0x3a00_0000 == 0x3800_0000 {
        let opc = (w >> 22) & 3;
        out.load = if out.simd { opc & 1 != 0 } else { opc != 0 };
        signed = !out.simd && opc >= 2;
        wide = size == 8 || opc == 2;
        bytes = if out.simd && opc >= 2 { 16 } else { size };
        if (out.simd && opc >= 2 && size != 1)
            || (!out.simd && ((size == 8 && opc >= 2) || (size == 4 && opc == 3)))
        {
            return Err("reserved scalar load/store or PRFM".into());
        }
        let base = register(rn)?;
        if w & (1 << 24) != 0 {
            address = base.wrapping_add(((w >> 10) & 0xfff) * bytes as u64);
        } else if w & (1 << 21) != 0 {
            if (w >> 10) & 3 != 2 {
                return Err("atomic/reserved load/store".into());
            }
            let rm = ((w >> 16) & 31) as u8;
            let option = (w >> 13) & 7;
            let raw = zr(&register, rm)?;
            let offset = match option {
                2 => raw as u32 as u64,
                3 => raw,
                6 => raw as u32 as i32 as i64 as u64,
                7 => raw as i64 as u64,
                _ => return Err("reserved register offset extension".into()),
            };
            let shift = if w & (1 << 12) != 0 {
                bytes.trailing_zeros() as u64
            } else {
                0
            };
            address = base.wrapping_add(offset << shift);
        } else {
            let delta = sx((w >> 12) & 0x1ff, 9);
            let mode = (w >> 10) & 3;
            address = if mode == 1 {
                base
            } else {
                base.wrapping_add_signed(delta)
            };
            if mode == 1 || mode == 3 {
                out.writeback = Some((rn, base.wrapping_add_signed(delta)));
            }
        }
    } else {
        return Err(format!(
            "unsupported MMIO instruction {word:#010x} at {pc:#x}"
        ));
    }
    out.transfers.insert(
        0,
        Transfer {
            address,
            register: rt,
            size: bytes,
            signed,
            wide,
        },
    );
    Ok(out)
}

/// Data cache clean, or clean and invalidate, by virtual address: `DC CVAC`, `CVAU`, `CVAP`,
/// `CVADP` and `CIVAC`. Each writes a cached line back, so on a device it has no effect when
/// every access already reached the device as it executed. `DC IVAC`, which discards a line,
/// and `DC ZVA`, which stores, are not cleans.
pub fn is_data_cache_clean_by_va(word: u32) -> bool {
    word & 0xffff_f0e0 == 0xd50b_7020 && matches!((word >> 8) & 0xf, 10..=14)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn data_cache_cleans_by_address_and_nothing_else() {
        for word in [
            0xd50b7a21, // dc cvac, x1
            0xd50b7b21, // dc cvau, x1
            0xd50b7c21, // dc cvap, x1
            0xd50b7d21, // dc cvadp, x1
            0xd50b7e21, // dc civac, x1
            0xd50b7e24, // dc civac, x4
        ] {
            assert!(is_data_cache_clean_by_va(word), "{word:#010x}");
        }
        for word in [
            0xd5087621, // dc ivac, x1
            0xd50b7421, // dc zva, x1
            0xd50b7e61, // dc cigvac, x1
            0xd50b7521, // ic ivau, x1
            0xd5033f9f, // dsb sy
            0xf9400020, // ldr x0, [x1]
        ] {
            assert!(!is_data_cache_clean_by_va(word), "{word:#010x}");
        }
    }
    #[test]
    fn exclusive_encodings_and_refusals() {
        for (load, store, bytes, pair) in [
            (0x085f7c20, 0x08027c20, 1, false),
            (0x485ffc20, 0x4802fc20, 2, false),
            (0x885f7c20, 0x88027c20, 4, false),
            (0xc85ffc20, 0xc802fc20, 8, false),
            (0x887f0c20, 0x88220c20, 4, true),
            (0xc87f8c20, 0xc8228c20, 8, true),
        ] {
            let l = decode_exclusive(load).unwrap().unwrap();
            let s = decode_exclusive(store).unwrap().unwrap();
            assert_eq!(
                (l.load, s.load, l.bytes, s.bytes, l.pair, s.pair),
                (true, false, bytes, bytes, pair, pair)
            );
            assert_eq!((l.base, l.first, s.status), (1, 0, 2));
        }
        assert!(decode_exclusive(0x889ffc20).unwrap().is_none()); // STLR
        assert!(decode_exclusive(0x88007c20).is_err()); // STXR w0,w0,[x1]
        assert!(decode_exclusive(0x087f0c20).is_err()); // reserved pair size
        assert!(decode_exclusive(0x887f0020).is_err()); // LDXP w0,w0,[x1]
    }
    fn registers(r: u8) -> Result<u64, String> {
        Ok(if r == 31 {
            0x8000
        } else {
            0x1000 + r as u64 * 16
        })
    }
    #[test]
    fn higher_level_register_names_resolve_to_distinct_banks() {
        assert_eq!(register("SP_EL3").unwrap(), Register::SpEl3);
        assert!(system_register("SP_EL3").is_err());
        for (name, encoding) in [
            ("SP_EL2", 0xf208),
            ("SPSR_EL3", 0xf200),
            ("ELR_EL3", 0xf201),
            ("SCR_EL3", 0xf088),
            ("SCTLR_EL3", 0xf080),
            ("VBAR_EL3", 0xf600),
        ] {
            assert_eq!(system_register(name).unwrap().encoding().unwrap(), encoding);
            assert_eq!(
                system_register(&name.to_ascii_lowercase())
                    .unwrap()
                    .encoding()
                    .unwrap(),
                encoding
            );
        }
    }
    #[test]
    fn contiguous_vector_list_fault_extents() {
        for (word, base, bytes, access) in [
            (0x4cdfa041, 2, 32, Access::Read),
            (0x4c9fa041, 2, 32, Access::Write),
            (0x0c4063ff, 31, 24, Access::Read),
            (0x4cc32041, 2, 64, Access::Read),
            (0x0c407000, 0, 8, Access::Read),
        ] {
            assert_eq!(vector_list_access(word), Some((base, bytes, access)));
        }
        // LD2, single-lane, nonzero Rm without post-index, reserved bit.
        for word in [0x4c408041, 0x0d400041, 0x4c41a041, 0x4cffa041] {
            assert_eq!(vector_list_access(word), None);
        }
    }

    #[test]
    fn indexed_and_pair() {
        let d = decode_load_store(0xf8408420, 0, registers).unwrap(); // ldr x0,[x1],#8
        assert_eq!(d.transfers[0].address, 0x1010);
        assert_eq!(d.writeback, Some((1, 0x1018)));
        let d = decode_load_store(0xa9bf7bfd, 0, registers).unwrap(); // stp x29,x30,[sp,#-16]!
        assert!(!d.load);
        assert_eq!(d.transfers[0].address, 0x7ff0);
        assert_eq!(d.transfers[1].address, 0x7ff8);
        assert_eq!(d.writeback, Some((31, 0x7ff0)));
        assert!(decode_load_store(0xc85f7c20, 0, registers).is_err()); // ldxr cannot be treated as ldr
    }
    #[test]
    fn signed_register_offset_and_ordered_access() {
        let d = decode_load_store(0xf8627820, 0, registers).unwrap(); // ldr x0,[x1,x2,lsl #3]
        assert_eq!(d.transfers[0].address, 0x1010 + 0x1020 * 8);
        let d = decode_load_store(0x39c00020, 0, registers).unwrap(); // ldrsb w0,[x1]
        assert!(d.transfers[0].signed);
        assert!(!d.transfers[0].wide);
        assert!(decode_load_store(0xc8dffc20, 0, registers).unwrap().load); // ldar x0,[x1]
        assert!(!decode_load_store(0xc89ffc20, 0, registers).unwrap().load); // stlr x0,[x1]
    }
    #[test]
    fn simd_ram_widths_and_writeback() {
        let d = decode_load_store(0x3d800420, 0, registers).unwrap(); // str q0,[x1,#16]
        assert!(d.simd && !d.load);
        assert_eq!((d.transfers[0].address, d.transfers[0].size), (0x1020, 16));
        let d = decode_load_store(0xad810420, 0, registers).unwrap(); // stp q0,q1,[x1,#32]!
        assert!(d.simd && !d.load);
        assert_eq!(
            (d.transfers[0].address, d.transfers[1].address),
            (0x1030, 0x1040)
        );
        assert_eq!(d.writeback, Some((1, 0x1030)));
        let d = decode_load_store(0x3cc1043f, 0, registers).unwrap(); // ldr q31,[x1],#16
        assert!(d.simd && d.load);
        assert_eq!(d.transfers[0].register, 31);
        assert_eq!(d.writeback, Some((1, 0x1020)));
    }
}

#[cfg(test)]
mod translation_tests {
    use super::*;
    use std::collections::BTreeMap;
    fn state() -> TranslationState {
        TranslationState {
            sctlr: 1,
            tcr: 32,
            ttbr0: 0x4000,
            ttbr1: 0,
            pstate: 5,
        }
    }
    fn walk(
        s: TranslationState,
        va: u64,
        access: Access,
        table: &BTreeMap<u64, u64>,
    ) -> Result<u64, String> {
        s.translate(va, access, |a| {
            table
                .get(&a)
                .copied()
                .ok_or_else(|| format!("not RAM: {a:#x}"))
        })
    }
    #[test]
    fn granules_upper_half_and_descriptor_refusals() {
        let mut s = state();
        let t = BTreeMap::from([(0x4000, 0x8003), (0x8000, 0xc003), (0xc008, 0xabc403)]);
        assert_eq!(walk(s, 0x1234, Access::Read, &t).unwrap(), 0xabc234);
        s.tcr = 32 | (2 << 14);
        let t = BTreeMap::from([(0x4000, 0x8003), (0x8000, 0xabc403)]);
        assert_eq!(walk(s, 0x1234, Access::Read, &t).unwrap(), 0xabd234);
        s.tcr = 32 | (1 << 14);
        s.ttbr0 = 0x10000;
        let t = BTreeMap::from([(0x10000, 0x20003), (0x20000, 0xab0403)]);
        assert_eq!(walk(s, 0x1234, Access::Read, &t).unwrap(), 0xab1234);
        s.tcr = 32 | (32 << 16) | (2 << 30) | (1 << 38);
        s.ttbr1 = 0x4000;
        let t = BTreeMap::from([(0x4018, 0x40000401)]);
        assert_eq!(
            walk(s, 0xabffffffc0001234, Access::Read, &t).unwrap(),
            0x40001234
        );
        s.tcr |= 1 << 23;
        assert!(walk(s, 0xffff_ffff_c000_1234, Access::Read, &t).is_err());
        s = state();
        s.tcr |= 1 << 59;
        assert!(walk(s, 0, Access::Read, &t).is_err());
        s = state();
        assert!(walk(s, 1 << 32, Access::Read, &t).is_err());
        let t = BTreeMap::from([(0x4000, 0)]);
        assert!(walk(s, 0, Access::Read, &t).is_err());
        let t = BTreeMap::from([(0x4000, 0x1_0000_0003)]);
        assert!(walk(s, 0, Access::Read, &t).is_err());
    }
    #[test]
    fn access_flags_page_and_hierarchical_permissions() {
        let mut s = state();
        let mut t = BTreeMap::from([(0x4000, 0x8003), (0x8000, 0xc003), (0xc008, 0xabc403)]);
        assert!(walk(s, 0x1234, Access::Fetch, &t).is_ok());
        assert!(walk(s, 0x1234, Access::Write, &t).is_ok());
        *t.get_mut(&0xc008).unwrap() |= 1 << 7;
        assert!(walk(s, 0x1234, Access::Write, &t).is_err());
        assert!(walk(s, 0x1234, Access::Read, &t).is_ok());
        *t.get_mut(&0xc008).unwrap() |= 1 << 53;
        assert!(walk(s, 0x1234, Access::Fetch, &t).is_err());
        t.insert(0xc008, 0xabc003);
        assert!(walk(s, 0x1234, Access::Read, &t).is_err());
        t.insert(0xc008, 0xabc443);
        s.pstate = 0;
        assert!(walk(s, 0x1234, Access::Read, &t).is_ok());
        t.insert(0x4000, 0x8003 | (1 << 61));
        assert!(walk(s, 0x1234, Access::Read, &t).is_err());
        s.tcr |= 1 << 41;
        assert!(walk(s, 0x1234, Access::Read, &t).is_ok());
        s = state();
        t.insert(0x4000, 0x8003 | (1 << 62));
        assert!(walk(s, 0x1234, Access::Write, &t).is_err());
        t.insert(0x4000, 0x8003 | (1 << 59));
        t.insert(0xc008, 0xabc403);
        assert!(walk(s, 0x1234, Access::Fetch, &t).is_err());
        t.insert(0x4000, 0x8003);
        s.sctlr |= 1 << 19;
        assert!(walk(s, 0x1234, Access::Fetch, &t).is_err());
        s = state();
        s.pstate |= 1 << 22;
        t.insert(0xc008, 0xabc443);
        assert!(walk(s, 0x1234, Access::Read, &t).is_err());
    }
}

#[cfg(test)]
mod framework_tests {
    use super::framework_instruction;
    #[test]
    fn higher_exception_level_gic_registers_are_framework_instructions() {
        // MSR/MRS ICC_SRE_EL2 and ICC_IGRPEN1_EL3 with x0, and ICC_SRE_EL3 as the control.
        for word in [
            0xd51cc9a0u32,
            0xd53cc9a0,
            0xd51ecce0,
            0xd53ecce0,
            0xd51ecca0,
        ] {
            assert!(framework_instruction(word), "{word:#010x}");
        }
        // TTBR0_EL1 is not one.
        assert!(!framework_instruction(0xd5182000));
    }
}

/// A-profile framework boundaries, independent of firmware or device maps.
pub fn framework_instruction(word: u32) -> bool {
    if word & 0xffd00000 == 0xd5100000 {
        let encoding = ((word >> 5) & 0xffff) as u16;
        let r = super::arm::SystemRegister::from_encoding(encoding);
        r.crn == 9 || r.crn == 14 || r.crn == 15 || interrupt_controller_register(encoding)
    } else {
        instruction_hint(word).is_some()
    }
}

pub fn interrupt_controller_register(encoding: u16) -> bool {
    let r = super::arm::SystemRegister::from_encoding(encoding);
    matches!(encoding, 0xc230 | 0xe64d | 0xf665 | 0xf667)
        || (r.op0 == 3 && r.op1 == 0 && r.crn == 12 && (8..=15).contains(&r.crm))
}

pub fn validate_framework_register_access(encoding: u16, pstate: u64) -> Result<(), String> {
    if matches!(encoding, 0xf665 | 0xf667) && pstate & 12 != 12 {
        return Err("ICC_SRE_EL3 and ICC_IGRPEN1_EL3 require EL3".into());
    }
    if encoding == 0xe64d && pstate & 12 < 8 {
        return Err("ICC_SRE_EL2 requires EL2 or EL3".into());
    }
    if pstate & 12 == 0 {
        return Err("AArch64 EL0 framework register access is unsupported".into());
    }
    Ok(())
}

pub fn instruction_hint(word: u32) -> Option<super::Hint> {
    use super::Hint;
    Some(match word {
        0xd503205f => Hint::WaitForEvent,
        0xd503207f => Hint::WaitForInterrupt,
        0xd503209f => Hint::SendEvent,
        0xd50320bf => Hint::SendEventLocal,
        _ => return None,
    })
}

/// Route an asserted EL1 IRQ/FIQ at an instruction boundary. Entry consumes no
/// instruction or virtual tick. Unsupported routing above EL1 refuses.
pub fn enter_interrupt(cpu: &dyn super::Cpu, irq: bool, fiq: bool) -> Result<bool, String> {
    use super::{Register, arm::SystemRegister};
    let read = |r| {
        let mut b = [0; 8];
        cpu.read_register(r, &mut b)?;
        Ok::<u64, String>(u64::from_le_bytes(b))
    };
    let sys = |r| Register::Arm64System(SystemRegister::from_encoding(r));
    let pstate = read(Register::Pstate)?;
    if !(irq && pstate & 0x80 == 0 || fiq && pstate & 0x40 == 0) {
        return Ok(false);
    }
    let fiq = fiq && pstate & 0x40 == 0;
    if (pstate >> 2) & 3 > 1
        || read(sys(0xf088))? & if fiq { 4 } else { 2 } != 0
        || read(sys(0xe088))? & if fiq { 8 } else { 0x10 } != 0
    {
        return Err("AArch64 interrupt routing above EL1 is unsupported".into());
    }
    let offset = match pstate & 15 {
        0 => 0x400,
        4 => 0,
        5 => 0x200,
        _ => return Err("AArch64 interrupt entry mode is unsupported".into()),
    } + if fiq { 0x100 } else { 0x80 };
    let vector = read(sys(0xc600))? + offset;
    let pc = read(Register::Pc)?;
    cpu.write_register(sys(0xc201), &pc.to_le_bytes())?;
    cpu.write_register(sys(0xc200), &pstate.to_le_bytes())?;
    cpu.write_register(
        Register::Pstate,
        &((pstate & 0xf0000000) | 0x3c5).to_le_bytes(),
    )?;
    cpu.write_register(Register::Pc, &vector.to_le_bytes())?;
    Ok(true)
}
/// Enter the AArch64 EL3 monitor for an SMC accepted by a lower AArch64
/// exception level. The backend supplies the return address after the SMC.
/// The guest monitor owns the service and its result, including ERET.
pub fn enter_smc(cpu: &dyn super::Cpu, return_pc: u64, immediate: u16) -> Result<(), String> {
    use super::{Register, arm::SystemRegister};
    let read = |r| {
        let mut b = [0; 8];
        cpu.read_register(r, &mut b)?;
        Ok::<u64, String>(u64::from_le_bytes(b))
    };
    let sys = |r| Register::Arm64System(SystemRegister::from_encoding(r));
    let pstate = read(Register::Pstate)?;
    if !matches!(pstate & 31, 4 | 5 | 8 | 9) || return_pc & 3 != 0 {
        return Err("SMC needs an aligned AArch64 return to EL1 or EL2".into());
    }
    let scr = read(sys(0xf088))?;
    // HCR_EL2.TSC traps nonsecure EL1 SMCs before SCR_EL3.SMD applies.
    if pstate & 12 == 4 && scr & 1 != 0 && read(sys(0xe088))? & (1 << 19) != 0 {
        return Err("SMC trapped to EL2".into());
    }
    if scr & (1 << 7) != 0 {
        return Err("SMC disabled by SCR_EL3".into());
    }
    let vector = (read(sys(0xf600))? & !0x7ff) + 0x400;
    // ESR_EL3.EC = 0x17, IL = 1, ISS = imm16.
    let syndrome = 0x5e00_0000 | u64::from(immediate);
    cpu.write_register(sys(0xf201), &return_pc.to_le_bytes())?;
    cpu.write_register(sys(0xf200), &pstate.to_le_bytes())?;
    cpu.write_register(sys(0xf290), &syndrome.to_le_bytes())?;
    cpu.write_register(
        Register::Pstate,
        &((pstate & 0xf0000000) | 0x3cd).to_le_bytes(),
    )?;
    cpu.write_register(Register::Pc, &vector.to_le_bytes())
}

/// Deliver A64 SVC to the guest kernel. The instruction has retired and
/// the kernel owns the entire service, including the return via ERET.
/// <https://www.scs.stanford.edu/~zyedidia/arm64/svc.html>
pub fn enter_svc(cpu: &dyn super::Cpu, return_pc: u64, immediate: u16) -> Result<(), String> {
    let read = |r| {
        let mut b = [0; 8];
        cpu.read_register(r, &mut b)?;
        Ok::<u64, String>(u64::from_le_bytes(b))
    };
    let sys = |r| Register::Arm64System(super::arm::SystemRegister::from_encoding(r));
    let pstate = read(Register::Pstate)?;
    if !matches!(pstate & 31, 0 | 4 | 5) || return_pc & 3 != 0 {
        return Err("SVC needs an aligned AArch64 return to EL0 or EL1".into());
    }
    // Nonsecure EL0 general exceptions can be redirected to EL2 by HCR.TGE.
    if pstate & 31 == 0 && read(sys(0xf088))? & 1 != 0 && read(sys(0xe088))? & (1 << 27) != 0 {
        return Err("AArch64 SVC routing to EL2 is unsupported".into());
    }
    // ESR_EL1.EC = 0x15, IL = 1, ISS = imm16. FAR_EL1 is unaffected.
    enter_el1_sync(
        cpu,
        pstate,
        read(sys(0xc080))?,
        return_pc,
        0x5600_0000 | u64::from(immediate),
        None,
    )
}

/// HCR_EL2 bits that can route an undefined or trapped instruction at EL0 or
/// EL1 to EL2: TWI..TDZ (15..=28, which includes TGE) and TRVM.
const HCR_UNDEFINED_ROUTING: u64 = 0x5fff_8000;

/// Deliver an unallocated or permanently undefined encoding (UDF) to the guest
/// kernel: EC 0x00, and the preferred return address is the instruction itself.
pub fn enter_undefined(cpu: &dyn super::Cpu, pc: u64) -> Result<(), String> {
    use super::{Register, arm::SystemRegister};
    let read = |r| {
        let mut b = [0; 8];
        cpu.read_register(r, &mut b)?;
        Ok::<u64, String>(u64::from_le_bytes(b))
    };
    let sys = |r| Register::Arm64System(SystemRegister::from_encoding(r));
    let pstate = read(Register::Pstate)?;
    if !matches!(pstate & 31, 0 | 4 | 5) || pc & 3 != 0 {
        return Err("an undefined instruction needs an aligned AArch64 EL0 or EL1 context".into());
    }
    let hcr = read(sys(0xe088))?;
    if hcr & HCR_UNDEFINED_ROUTING != 0 {
        return Err(format!(
            "AArch64 undefined instruction routing to EL2 is unsupported (HCR_EL2 {hcr:#x})"
        ));
    }
    // ESR_EL1.EC = 0x00, IL = 1. FAR_EL1 is unaffected.
    enter_el1_sync(cpu, pstate, read(sys(0xc080))?, pc, 1 << 25, None)
}

/// Contiguous A64 LD1/ST1 multiple-structure accesses, for fault recovery
/// only. Post-indexing changes the base after the transfer succeeds. Other
/// structure opcodes and single-lane transfers are outside this decoder.
/// <https://www.scs.stanford.edu/~zyedidia/arm64/ld1_advsimd_mult.html>
fn vector_list_access(word: u32) -> Option<(u8, u64, Access)> {
    if word & 0xbf20_0000 != 0x0c00_0000 || (word & (1 << 23) == 0 && word & 0x1f_0000 != 0) {
        return None;
    }
    let registers = match (word >> 12) & 15 {
        7 => 1,
        10 => 2,
        6 => 3,
        2 => 4,
        _ => return None,
    };
    let bytes = if word & (1 << 30) == 0 { 8 } else { 16 };
    let access = if word & (1 << 22) != 0 {
        Access::Read
    } else {
        Access::Write
    };
    Some((((word >> 5) & 31) as u8, registers * bytes, access))
}

/// Enter an EL1 synchronous abort that the engine raised for the current
/// instruction, from EL0 or EL1. The fault status comes from this module's
/// stage-1 walker; an abort the walker cannot explain is refused, since its
/// syndrome would be invented.
pub fn enter_abort(cpu: &dyn super::Cpu, fetch: bool) -> Result<(), String> {
    use super::{Register, arm::SystemRegister};
    let read = |r| {
        let mut b = [0; 8];
        cpu.read_register(r, &mut b)?;
        Ok::<u64, String>(u64::from_le_bytes(b))
    };
    let sys = |r| Register::Arm64System(SystemRegister::from_encoding(r));
    let pstate = read(Register::Pstate)?;
    if pstate & 0x10 != 0 || (pstate >> 2) & 3 > 1 {
        return Err("AArch64 abort entry above EL1 is unsupported".into());
    }
    // HCR_EL2.TGE would route EL0 aborts to EL2.
    if read(sys(0xe088))? & (1 << 27) != 0 {
        return Err("AArch64 abort routing to EL2 is unsupported".into());
    }
    let pc = read(Register::Pc)?;
    let state = TranslationState {
        sctlr: read(sys(0xc080))?,
        tcr: read(sys(0xc102))?,
        ttbr0: read(sys(0xc100))?,
        ttbr1: read(sys(0xc101))?,
        pstate,
    };
    let table = |address: u64| {
        let mut b = [0; 8];
        cpu.read_memory(address, &mut b)?;
        Ok(u64::from_le_bytes(b))
    };
    let (address, write, fault) = if fetch {
        let fault = state
            .fault(pc, Access::Fetch, table)?
            .ok_or_else(|| format!("prefetch abort at {pc:#x} that translates"))?;
        (pc, false, fault)
    } else {
        let mut word = [0; 4];
        cpu.read_virtual(pc, Access::Fetch, &mut word)?;
        let word = u32::from_le_bytes(word);
        let base = |r| {
            read(if r == 31 {
                Register::Sp
            } else {
                Register::X(r)
            })
        };
        // A transfer is at most 64 bytes, and the smallest translation
        // granule is 4 KiB. Report the first byte in the faulting page.
        let transfer_fault =
            |start: u64, bytes: u64, access| -> Result<Option<(u64, Fault)>, String> {
                if let Some(fault) = state.fault(start, access, table)? {
                    return Ok(Some((start, fault)));
                }
                let remaining = 4096 - (start & 4095);
                if bytes <= remaining {
                    return Ok(None);
                }
                let next = start.wrapping_add(remaining);
                Ok(state.fault(next, access, table)?.map(|fault| (next, fault)))
            };
        // An exclusive can fault before it touches memory. Recover the
        // address for the guest handler without emulating an MMIO access
        // or changing a reservation. Aligned pairs stay on one page.
        if let Some(op) = decode_exclusive(word)? {
            let at = base(op.base)?;
            let size = u64::from(op.bytes) * if op.pair { 2 } else { 1 };
            if !at.is_multiple_of(size) {
                return Err(format!("unaligned exclusive abort at {pc:#x} ({at:#x})"));
            }
            let access = if op.load { Access::Read } else { Access::Write };
            let fault = state.fault(at, access, table)?.ok_or_else(|| {
                format!("exclusive abort at {pc:#x} ({word:#010x}) that translates")
            })?;
            (at, !op.load, fault)
        } else if word & !31 == 0xd50b_7420 {
            // DC ZVA reports a write with ESR_EL1.CM clear.
            // Its naturally aligned block fits in a translation granule.
            // The operand names Xt or XZR, never SP. Recover only a fault
            // confirmed by the page tables, leaving the store for retry.
            let rt = (word & 31) as u8;
            let at = if rt == 31 { 0 } else { read(Register::X(rt))? };
            let fault = state
                .fault(at, Access::Write, table)?
                .ok_or_else(|| format!("DC ZVA abort at {pc:#x} ({at:#x}) that translates"))?;
            (at, true, fault)
        } else if let Some((rn, bytes, access)) = vector_list_access(word) {
            let (at, fault) = transfer_fault(base(rn)?, bytes, access)?.ok_or_else(|| {
                format!("vector list abort at {pc:#x} ({word:#010x}) that translates")
            })?;
            (at, access == Access::Write, fault)
        } else {
            let decoded = decode_load_store(word, pc, base)
                .map_err(|e| format!("data abort at {pc:#x} ({word:#010x}): {e}"))?;
            let access = if decoded.load {
                Access::Read
            } else {
                Access::Write
            };
            let mut found = None;
            for t in &decoded.transfers {
                found = transfer_fault(t.address, u64::from(t.size), access)?;
                if found.is_some() {
                    break;
                }
            }
            let (at, fault) = found
                .ok_or_else(|| format!("data abort at {pc:#x} ({word:#010x}) that translates"))?;
            (at, !decoded.load, fault)
        }
    };
    let same_el = (pstate >> 2) & 3 == 1;
    let class: u64 = match (fetch, same_el) {
        (true, false) => 0x20,
        (true, true) => 0x21,
        (false, false) => 0x24,
        (false, true) => 0x25,
    };
    let syndrome = class << 26 | 1 << 25 | (write as u64) << 6 | fault.status() as u64;
    enter_el1_sync(
        cpu,
        pstate,
        state.sctlr,
        pc,
        syndrome,
        Some((address, fetch)),
    )
}

/// Shared AArch64 synchronous entry. Only aborts provide a fault address.
fn enter_el1_sync(
    cpu: &dyn super::Cpu,
    pstate: u64,
    sctlr: u64,
    pc: u64,
    syndrome: u64,
    fault: Option<(u64, bool)>,
) -> Result<(), String> {
    let sys = |r| Register::Arm64System(super::arm::SystemRegister::from_encoding(r));
    let offset = match pstate & 31 {
        0 => 0x400,
        4 => 0,
        5 => 0x200,
        _ => return Err("AArch64 synchronous entry mode is unsupported".into()),
    };
    let mut vbar = [0; 8];
    cpu.read_register(sys(0xc600), &mut vbar)?;
    let vector = (u64::from_le_bytes(vbar) & !0x7ff) + offset;
    if matches!(fault, Some((_, true))) && pc == vector {
        // Entering would fault again at once without retiring anything: the
        // guest has no vector there.
        return Err(format!(
            "AArch64 prefetch abort at its own vector {vector:#x} (ESR {syndrome:#x})"
        ));
    }
    cpu.write_register(sys(0xc290), &syndrome.to_le_bytes())?;
    if let Some((address, _)) = fault {
        cpu.write_register(sys(0xc300), &address.to_le_bytes())?;
    }
    cpu.write_register(sys(0xc201), &pc.to_le_bytes())?;
    cpu.write_register(sys(0xc200), &pstate.to_le_bytes())?;
    // PAN is set on entry unless SCTLR_EL1.SPAN keeps it.
    let pan = if sctlr & (1 << 23) == 0 {
        1 << 22
    } else {
        pstate & (1 << 22)
    };
    cpu.write_register(
        Register::Pstate,
        &((pstate & 0xf0000000) | pan | 0x3c5).to_le_bytes(),
    )?;
    cpu.write_register(Register::Pc, &vector.to_le_bytes())?;
    Ok(())
}

#[cfg(test)]
mod fault_tests {
    use super::*;
    use std::collections::BTreeMap;
    /// 4 KiB granule, 32-bit VA: lookups start at level 1.
    fn state() -> TranslationState {
        TranslationState {
            sctlr: 1,
            tcr: 32,
            ttbr0: 0x4000,
            ttbr1: 0,
            pstate: 5,
        }
    }
    fn fault(
        s: TranslationState,
        va: u64,
        access: Access,
        table: &BTreeMap<u64, u64>,
    ) -> Result<Option<Fault>, String> {
        s.fault(va, access, |a| {
            table
                .get(&a)
                .copied()
                .ok_or_else(|| format!("not RAM: {a:#x}"))
        })
    }
    #[test]
    fn faults_carry_their_kind_and_lookup_level() {
        let s = state();
        let mut t = BTreeMap::from([(0x4000, 0x8003), (0x8000, 0xc003), (0xc008, 0xabc403)]);
        assert_eq!(fault(s, 0x1234, Access::Read, &t), Ok(None));
        // An invalid descriptor at each level.
        assert_eq!(
            fault(s, 0x4000_1234, Access::Read, &t),
            Err("not RAM: 0x4008".into()),
            "a missing table read is refused, not reported as a fault"
        );
        t.insert(0x4008, 0);
        assert_eq!(
            fault(s, 0x4000_1234, Access::Read, &t),
            Ok(Some(Fault::Translation(1)))
        );
        t.insert(0x8008, 0);
        assert_eq!(
            fault(s, 0x20_1234, Access::Read, &t),
            Ok(Some(Fault::Translation(2)))
        );
        t.insert(0xc010, 0);
        assert_eq!(
            fault(s, 0x2234, Access::Read, &t),
            Ok(Some(Fault::Translation(3)))
        );
        // Access flag and permission faults at the leaf's level.
        t.insert(0xc008, 0xabc003);
        assert_eq!(
            fault(s, 0x1234, Access::Read, &t),
            Ok(Some(Fault::AccessFlag(3)))
        );
        t.insert(0xc008, 0xabc483);
        assert_eq!(
            fault(s, 0x1234, Access::Write, &t),
            Ok(Some(Fault::Permission(3)))
        );
        t.insert(0x8000, 0x4000_0481);
        assert_eq!(
            fault(s, 0x1234, Access::Write, &t),
            Ok(Some(Fault::Permission(2)))
        );
        // Outside the configured VA range: a level-0 translation fault.
        assert_eq!(
            fault(s, 1 << 32, Access::Read, &t),
            Ok(Some(Fault::Translation(0)))
        );
        // Inputs the walker does not model stay refusals.
        let mut s = state();
        s.tcr |= 1 << 59;
        assert!(fault(s, 0x1234, Access::Read, &t).is_err());
    }
    #[test]
    fn fault_status_codes_match_the_architecture() {
        assert_eq!(Fault::AddressSize(0).status(), 0x00);
        assert_eq!(Fault::Translation(1).status(), 0x05);
        assert_eq!(Fault::Translation(2).status(), 0x06);
        assert_eq!(Fault::AccessFlag(3).status(), 0x0b);
        assert_eq!(Fault::Permission(3).status(), 0x0f);
    }
}
