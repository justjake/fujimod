//! Pure poll rounds of an ARMv7-A (A32) processor, shared by execution backends.
//!
//! Mirror of [`crate::a64_round`] for 32-bit ARM-state polling loops: a round
//! from a device read back to itself that only computes in registers and
//! branches has no input other than the registers and the value read, so while
//! both stay the same every round is identical to the previous one.

/// The longest A32 poll round, in instruction entries, that is examined.
pub const LONGEST_ROUND: u64 = 24;

fn arm_branch_target(address: u64, word: u32) -> u64 {
    let imm24 = word & 0x00ff_ffff;
    let offset = (((imm24 << 8) as i32) >> 6) as i64 + 8;
    address.wrapping_add(offset as u64) & 0xffff_ffff
}

fn is_pure_entry_load(word: u32) -> bool {
    let cond = word >> 28;
    if cond > 14 {
        return false;
    }
    let rd = (word >> 12) & 15;
    let rn = (word >> 16) & 15;
    if rd == 15 || rn == 15 {
        return false;
    }
    // Single data transfer: LDR/LDRB with immediate offset, pre-indexed, no writeback.
    if (word >> 25) & 7 == 2 {
        let pre = word & (1 << 24) != 0;
        let writeback = word & (1 << 21) != 0;
        let load = word & (1 << 20) != 0;
        return pre && !writeback && load;
    }
    // Halfword transfer: LDRH with immediate offset, pre-indexed, no writeback.
    if word & 0x0e50_0ff0 == 0x0050_00b0 {
        let pre = word & (1 << 24) != 0;
        let writeback = word & (1 << 21) != 0;
        return pre && !writeback;
    }
    false
}

/// Whether an A32 instruction only computes in general registers or branches.
pub fn computes_in_registers(word: u32) -> bool {
    successors(0, word, Some(0)).is_some()
}

/// Addresses execution may continue at after `word` at `address`, paired with
/// the return address `R14` holds if known, or `None` if an instruction has
/// memory/coprocessor/system side effects.
fn successors(
    address: u64,
    word: u32,
    link: Option<u64>,
) -> Option<[Option<(u64, Option<u64>)>; 2]> {
    let cond = word >> 28;
    if cond == 15 {
        return None;
    }
    let next = address.wrapping_add(4) & 0xffff_ffff;
    let one = |to| Some([Some(to), None]);
    let body = word & 0x0fff_ffff;

    // NOP / YIELD / hints (excluding WFI/WFE/SEV).
    if body == 0x0320_f000 || body == 0x0320_f001 {
        return one((next, link));
    }

    // BX lr
    if body == 0x012f_ff1e {
        return match link {
            Some(target) if cond == 14 => one((target, link)),
            Some(target) => Some([Some((next, link)), Some((target, link))]),
            None => None,
        };
    }

    // B / BL
    if (body >> 25) & 7 == 5 {
        let taken = arm_branch_target(address, word);
        let is_bl = body & (1 << 24) != 0;
        let taken_link = if is_bl { Some(next) } else { link };
        return if cond == 14 {
            one((taken, taken_link))
        } else {
            Some([Some((next, link)), Some((taken, taken_link))])
        };
    }

    // MOVW / MOVT
    if body & 0x0fb0_0000 == 0x0300_0000 {
        let rd = (body >> 12) & 15;
        if rd == 15 {
            return None;
        }
        return one((next, if rd == 14 { None } else { link }));
    }

    // Standard data processing (immediate or register/imm-shift, no misc/multiply).
    if (body >> 26) & 3 == 0 {
        let imm = body & (1 << 25) != 0;
        if !imm && body & 0x90 == 0x90 {
            return None;
        }
        if !imm && body & 0x10 != 0 && body & 0x80 != 0 {
            return None;
        }
        let op = (body >> 21) & 15;
        let s = body & (1 << 20) != 0;
        // TST/TEQ/CMP/CMN with S=0 are MRS/MSR/BX/CLZ/etc. misc instructions.
        if (8..=11).contains(&op) && !s {
            return None;
        }
        let rn = (body >> 16) & 15;
        let rd = (body >> 12) & 15;
        let rm = body & 15;
        let rs = (body >> 8) & 15;
        if rd == 15 || rn == 15 || (!imm && (rm == 15 || (body & 0x10 != 0 && rs == 15))) {
            return None;
        }
        let writes_rd = !(8..=11).contains(&op);
        let next_link = if writes_rd && rd == 14 { None } else { link };
        return one((next, next_link));
    }

    None
}

/// Whether an A32 processor entering the load at `pc` and returning to `pc`
/// after `steps` instruction entries (with `R14 == lr`) can only have
/// executed pure register computation and branches in between.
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
    if !is_pure_entry_load(load) {
        return false;
    }
    let rd = (load >> 12) & 15;
    let link = (rd != 14).then_some(lr);
    let mut paths = vec![(pc.wrapping_add(4) & 0xffff_ffff, 1u64, link)];
    let (mut visited, mut returns) = (0usize, false);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn pure(code: &[(u64, u32)], pc: u64, steps: u64, lr: u64) -> bool {
        let mut read = |address: u64| code.iter().find(|(a, _)| *a == address).map(|(_, w)| *w);
        round_is_pure(&mut read, pc, steps, lr)
    }

    #[test]
    fn a32_poll_loop_with_read_helper_is_pure() {
        // 0x100: mov r0, r4; bl 0x200; tst r3, #7; bne 0x100
        // 0x200: ldr r0, [r0]; bx lr
        let code = [
            (0x100, 0xe1a0_0004),
            (0x104, 0xeb00_003d),
            (0x108, 0xe310_0007),
            (0x10c, 0x1aff_fffb),
            (0x110, 0xeaff_fffe), // b . fallthrough after loop exit
            (0x200, 0xe590_0000),
            (0x204, 0xe12f_ff1e),
        ];
        // Direct entry at load 0x200: ldr r0,[r0] (1) -> bx lr -> 0x108 (2) -> tst (3) -> bne -> 0x100 (4) -> mov (5) -> bl -> 0x200 (6).
        assert!(pure(&code, 0x200, 6, 0x108));
    }

    #[test]
    fn a32_direct_poll_loop_is_pure() {
        // 0x100: ldr r3, [r4]; cmp r3, #0; beq 0x100
        let code = [
            (0x100, 0xe594_3000),
            (0x104, 0xe353_0000),
            (0x108, 0x0aff_fffc),
        ];
        assert!(pure(&code, 0x100, 3, 0));
    }

    #[test]
    fn a32_loop_with_store_is_rejected() {
        let code = [
            (0x100, 0xe594_3000),
            (0x104, 0xe584_3004), // str r3, [r4, #4]
            (0x108, 0x0aff_fffc),
        ];
        assert!(!pure(&code, 0x100, 3, 0));
    }
}
