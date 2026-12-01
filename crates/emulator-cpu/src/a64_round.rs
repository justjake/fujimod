//! Pure poll rounds of an AArch64 processor, shared by execution backends.
//!
//! Firmware waits for a device by reading a status register in a loop. A
//! round from the read back to it that only computes in registers and
//! branches has no input but the registers and the value read, so while
//! both stay the same every round is the round before it. The execution
//! owner supplies the round length and the instruction words; no firmware
//! addresses take part.

/// The longest round, in instruction entries, that is examined.
pub const LONGEST_ROUND: u64 = 24;

fn branch_target(address: u64, field: u32, bits: u32) -> u64 {
    let offset = (((field << (32 - bits)) as i32) >> (32 - bits)) as i64 * 4;
    address.wrapping_add(offset as u64)
}

/// Whether a round may hold `word` after its load: it only computes in
/// registers or branches (see `round_is_pure`).
pub fn computes_in_registers(word: u32) -> bool {
    successors(0, word, Some(0)).is_some()
}

/// The addresses execution may continue at after `word` at `address`, each
/// with the return address X30 holds then if a path still knows it, or None
/// for an instruction a pure round cannot hold.
fn successors(
    address: u64,
    word: u32,
    link: Option<u64>,
) -> Option<[Option<(u64, Option<u64>)>; 2]> {
    let next = address.wrapping_add(4);
    let one = |to| Some([Some(to), None]);
    if word == 0xd503_201f {
        one((next, link))
    } else if word & 0xfc00_0000 == 0x1400_0000 {
        one((branch_target(address, word & 0x03ff_ffff, 26), link))
    } else if word & 0xfc00_0000 == 0x9400_0000 {
        one((branch_target(address, word & 0x03ff_ffff, 26), Some(next)))
    } else if word & 0xff00_0010 == 0x5400_0000 || word & 0x7e00_0000 == 0x3400_0000 {
        let taken = branch_target(address, (word >> 5) & 0x7ffff, 19);
        Some([Some((next, link)), Some((taken, link))])
    } else if word & 0x7e00_0000 == 0x3600_0000 {
        let taken = branch_target(address, (word >> 5) & 0x3fff, 14);
        Some([Some((next, link)), Some((taken, link))])
    } else if word & 0xffff_fc1f == 0xd65f_0000 {
        match link {
            Some(target) if (word >> 5) & 31 == 30 => one((target, link)),
            _ => None,
        }
    } else if word & 0x1c00_0000 == 0x1000_0000 || word & 0x0e00_0000 == 0x0a00_0000 {
        one((next, if word & 31 == 30 { None } else { link }))
    } else {
        None
    }
}

/// Whether a processor that enters the load at `pc` and comes back to it
/// exactly `steps` instruction entries later, with link register `lr` at the
/// load, can only have executed register computation and branches in
/// between. `read` returns the instruction at an address.
///
/// Every path of `steps` instructions from the load is followed, both ways
/// at each conditional branch. Accepted: at the load, LDR, LDRH or LDRB with
/// an unsigned offset; after it, data processing with an immediate or with
/// registers, NOP, B, BL, B.cond, CBZ, CBNZ, TBZ, TBNZ, and RET through X30
/// while the path has not written X30 except by BL. Any other instruction
/// on any path, an unreadable address, or no path that ends at the load
/// refuses the round. A path that reaches the load early is not a round
/// (the load would have been another access) and is dropped.
pub fn round_is_pure(
    read: &mut dyn FnMut(u64) -> Option<u32>,
    pc: u64,
    steps: u64,
    lr: u64,
) -> bool {
    if !(2..=LONGEST_ROUND).contains(&steps) {
        return false;
    }
    let Some(load) = read(pc) else {
        return false;
    };
    if load & 0x3fc0_0000 != 0x3940_0000 {
        return false;
    }
    let link = (load & 31 != 30).then_some(lr);
    let mut paths = vec![(pc.wrapping_add(4), 1, link)];
    let (mut visited, mut returns) = (0, false);
    while let Some((address, step, link)) = paths.pop() {
        if step == steps {
            returns |= address == pc;
            continue;
        }
        if address == pc {
            continue;
        }
        visited += 1;
        if visited > 512 {
            return false;
        }
        let Some(word) = read(address) else {
            return false;
        };
        let Some(next) = successors(address, word, link) else {
            return false;
        };
        paths.extend(
            next.into_iter()
                .flatten()
                .map(|(to, link)| (to, step + 1, link)),
        );
    }
    returns
}

/// Prove a round from a committed block boundary through one read of the
/// published register. No other load or external operation is allowed.
pub fn round_is_pure_at(
    read: &mut dyn FnMut(u64) -> Option<u32>,
    start: u64,
    load: u64,
    steps: u64,
    lr: u64,
) -> bool {
    if !(2..=LONGEST_ROUND).contains(&steps) {
        return false;
    }
    let mut paths = vec![(start, 0, Some(lr), false)];
    let (mut visited, mut returns) = (0, false);
    while let Some((address, step, link, loaded)) = paths.pop() {
        if step == steps {
            returns |= loaded && address == start;
            continue;
        }
        visited += 1;
        if visited > 512 {
            return false;
        }
        let Some(word) = read(address) else {
            return false;
        };
        if address == load {
            if loaded || word & 0x3fc0_0000 != 0x3940_0000 {
                return false;
            }
            let link = if word & 31 == 30 { None } else { link };
            paths.push((address.wrapping_add(4), step + 1, link, true));
        } else {
            let Some(next) = successors(address, word, link) else {
                return false;
            };
            paths.extend(
                next.into_iter()
                    .flatten()
                    .map(|(to, link)| (to, step + 1, link, loaded)),
            );
        }
    }
    returns
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pure(code: &[(u64, u32)], pc: u64, steps: u64, lr: u64) -> bool {
        let mut read = |address: u64| code.iter().find(|(a, _)| *a == address).map(|(_, w)| *w);
        round_is_pure(&mut read, pc, steps, lr)
    }
    const LDR_W0_X0: u32 = 0xb940_0000;
    const RET: u32 = 0xd65f_03c0;
    #[test]
    fn a_round_through_a_read_helper_is_pure() {
        // 0x100: mov x0,x19; bl 0x200; tst w0,#1; b.eq 0x100; mov w0,#0; nop.
        // 0x200: ldr w0,[x0]; ret
        let code = [
            (0x100, 0xaa13_03e0),
            (0x104, 0x9400_003f),
            (0x108, 0x7200_001f),
            (0x10c, 0x54ff_ffa0),
            (0x110, 0x5280_0000),
            (0x114, 0xd503_201f),
            (0x200, LDR_W0_X0),
            (0x204, RET),
        ];
        // ldr, ret, tst, b.eq, mov, bl: six entries, back at the load.
        assert!(pure(&code, 0x200, 6, 0x108));
        // Another length does not end at the load.
        assert!(!pure(&code, 0x200, 5, 0x108));
        assert!(!pure(&code, 0x200, 7, 0x108));
        // The link register points elsewhere: unreadable.
        assert!(!pure(&code, 0x200, 6, 0x300));
        // The way out of the loop is followed for the rest of the round too:
        // a store there (str w0,[x1]) refuses it.
        let mut stores = code;
        stores[5].1 = 0xb900_0020;
        assert!(!pure(&stores, 0x200, 6, 0x108));
        assert!(!pure(&code, 0x200, 1, 0x108));
        assert!(!pure(&code, 0x200, LONGEST_ROUND + 1, 0x108));
    }
    #[test]
    fn anything_but_register_computation_on_any_path_refuses_the_round() {
        let round = |body: u32| {
            // 0x100: ldr w0,[x1]; <body>; cbz w0,0x100
            pure(
                &[(0x100, 0xb940_0020), (0x104, body), (0x108, 0x34ff_ffc0)],
                0x100,
                3,
                0,
            )
        };
        // and w0,w0,#1; add x2,x2,#1; cmp w0,w3; csel; nop; adr.
        for body in [
            0x1200_0000u32,
            0x9100_0442,
            0x6b03_001f,
            0x9a82_1020,
            0xd503_201f,
            0x1000_0002,
        ] {
            assert!(round(body), "{body:#x}");
        }
        // str w0,[x1]; ldr w2,[x1]; stp; mrs; msr daifset; svc; br x2; blr x2;
        // ldxr; fmov; dmb; wfi; ret x2; udf.
        for body in [
            0xb900_0020u32,
            0xb940_0022,
            0xa900_0be1,
            0xd53b_4200,
            0xd503_42df,
            0xd400_0001,
            0xd61f_0040,
            0xd63f_0040,
            0xc85f_7c20,
            0x1e27_0000,
            0xd503_3fbf,
            0xd503_207f,
            0xd65f_0040,
            0x0000_0000,
        ] {
            assert!(!round(body), "{body:#x}");
        }
        // The first instruction must be a plain load: ldr w0,[x1,x2]; ldp; str.
        for load in [0xb862_6820u32, 0xa940_0820, 0xb900_0020] {
            assert!(
                !pure(&[(0x100, load), (0x104, 0x34ff_ffe0)], 0x100, 2, 0),
                "{load:#x}"
            );
        }
        // The other way of a branch inside the round meets a store.
        // 0x100: ldr w0,[x1]; tbnz w0,#0,0x10c; str w0,[x1]; cbz w0,0x100
        let code = [
            (0x100, 0xb940_0020),
            (0x104, 0x3700_0040),
            (0x108, 0xb900_0020),
            (0x10c, 0x34ff_ffa0),
        ];
        assert!(!pure(&code, 0x100, 3, 0));
        // RET after the path wrote X30 by other means: mov x30,x2; ret.
        let code = [(0x100, 0xb940_0020), (0x104, 0xaa02_03fe), (0x108, RET)];
        assert!(!pure(&code, 0x100, 3, 0x100));
        // The load writes X30 itself.
        assert!(!pure(
            &[(0x100, 0xb940_003e), (0x104, RET)],
            0x100,
            2,
            0x100
        ));
        assert!(pure(&[(0x100, 0xb940_0020), (0x104, RET)], 0x100, 2, 0x100));
    }
}
