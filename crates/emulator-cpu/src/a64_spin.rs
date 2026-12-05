//! Spin loops of an AArch64 processor, proven by walking them.
//!
//! A processor that waits for a peer by re-reading RAM executes the same
//! instructions in the same register state over and over. Walking its
//! instructions from its architectural state, one at a time, with a model
//! that only computes in registers, reads memory and branches, shows when it
//! is back in a state it was already in. Nothing it executed between can
//! store, trap, read a device or observe time, so with the same memory it
//! repeats that period forever: the walk is the proof.
//!
//! The execution owner supplies the instruction words and memory reads (RAM
//! only), and decides what to do with a proven spin. No firmware address,
//! function identity or software structure takes part.

use std::collections::HashMap;

/// The architectural state a walk models: X0-X30, SP, PC and NZCV.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct State {
    pub x: [u64; 31],
    pub sp: u64,
    pub pc: u64,
    /// PSTATE N, Z, C, V in bits 31..28.
    pub nzcv: u32,
}

/// A proven spin: the states before each entry of a prefix and then of one
/// period, which with unchanged memory repeats forever.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spin {
    trace: Vec<State>,
    start: usize,
}

impl Spin {
    /// Entries in one period.
    pub fn period(&self) -> u64 {
        (self.trace.len() - self.start) as u64
    }
    /// Entries before the first period.
    pub fn prefix(&self) -> u64 {
        self.start as u64
    }
    /// The state after `entries` entries from the walk's first state.
    pub fn state_after(&self, entries: u64) -> State {
        let index = if entries < self.start as u64 {
            entries as usize
        } else {
            self.start + ((entries - self.start as u64) % self.period()) as usize
        };
        self.trace[index]
    }
}

/// The outcome of a walk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Walk {
    /// The walk came back to a state it had been in.
    Spin(Spin),
    /// After `entries` entries the walk reached an instruction it does not
    /// model, a refused read or its limit; `state` is the state before it.
    Leaves { state: Box<State>, entries: u64 },
}

/// Walk at most `limit` entries from `start`. `fetch` returns the
/// instruction word at an address; `load` returns `bytes` (1, 2, 4 or 8)
/// little-endian bytes of RAM at a virtual address, or `None` to refuse the
/// read (a device, or memory the owner cannot answer for).
pub fn walk(
    start: State,
    fetch: &mut dyn FnMut(u64) -> Option<u32>,
    load: &mut dyn FnMut(u64, u8) -> Option<u64>,
    limit: usize,
) -> Walk {
    // A cycle cannot keep the PC rising, so it holds an entry that does not;
    // only the states such entries reach are compared.
    let mut seen: HashMap<State, usize> = HashMap::new();
    let mut trace = Vec::new();
    let mut state = start;
    while trace.len() < limit {
        let next = fetch(state.pc).and_then(|word| step(state, word, load));
        let Some(next) = next else {
            return Walk::Leaves {
                state: Box::new(state),
                entries: trace.len() as u64,
            };
        };
        trace.push(state);
        if next.pc <= state.pc {
            if let Some(&first) = seen.get(&next) {
                return Walk::Spin(Spin {
                    trace,
                    start: first,
                });
            }
            seen.insert(next, trace.len());
        }
        state = next;
    }
    Walk::Leaves {
        state: Box::new(state),
        entries: limit as u64,
    }
}

/// Whether a walk from `pc` can find a spin, judged from the instruction
/// words alone: a walk leaves at the first instruction it does not model,
/// and only a branch can bring it back, so straight-line code that reaches
/// such an instruction before any branch is no spin. At most `limit` words
/// are read; reaching the limit or an unreadable word is also no spin.
pub fn may_spin(pc: u64, fetch: &mut dyn FnMut(u64) -> Option<u32>, limit: usize) -> bool {
    let mut address = pc;
    for _ in 0..limit {
        let Some(word) = fetch(address) else {
            return false;
        };
        if is_branch(word) {
            return true;
        }
        if step(State::default(), word, &mut |_, _| Some(0)).is_none() {
            return false;
        }
        address = address.wrapping_add(4);
    }
    false
}

/// B, BL, B.cond, CBZ, CBNZ, TBZ, TBNZ, BR, BLR or RET.
fn is_branch(word: u32) -> bool {
    word & 0x7c00_0000 == 0x1400_0000
        || word & 0xff00_0010 == 0x5400_0000
        || word & 0x7c00_0000 == 0x3400_0000
        || word & 0xff9f_fc1f == 0xd61f_0000
        || word & 0xffff_fc1f == 0xd65f_0000
}

fn mask(bits: u32) -> u64 {
    if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}

fn sign_extend(value: u64, bits: u32) -> u64 {
    if bits >= 64 {
        value
    } else {
        (((value << (64 - bits)) as i64) >> (64 - bits)) as u64
    }
}

/// The value of register `n` as an operand, with 31 the zero register.
fn read(state: &State, n: u32) -> u64 {
    if n == 31 { 0 } else { state.x[n as usize] }
}

/// The value of register `n` as a base or source, with 31 the stack pointer.
fn read_sp(state: &State, n: u32) -> u64 {
    if n == 31 {
        state.sp
    } else {
        state.x[n as usize]
    }
}

/// Write register `n`, with 31 the zero register. A 32-bit result
/// zero-extends.
fn write(state: &mut State, n: u32, value: u64, sf: bool) {
    if n != 31 {
        state.x[n as usize] = if sf { value } else { value & mask(32) };
    }
}

fn condition(nzcv: u32, cond: u32) -> bool {
    let n = nzcv & (1 << 31) != 0;
    let z = nzcv & (1 << 30) != 0;
    let c = nzcv & (1 << 29) != 0;
    let v = nzcv & (1 << 28) != 0;
    let result = match cond >> 1 {
        0 => z,
        1 => c,
        2 => n,
        3 => v,
        4 => c && !z,
        5 => n == v,
        6 => n == v && !z,
        _ => true,
    };
    if cond & 1 != 0 && cond != 15 {
        !result
    } else {
        result
    }
}

/// `AddWithCarry` at `bits`, returning the result and the NZCV flags.
fn add_with_carry(a: u64, b: u64, carry: bool, bits: u32) -> (u64, u32) {
    let m = mask(bits);
    let (a, b) = (a & m, b & m);
    let unsigned = u128::from(a) + u128::from(b) + u128::from(carry);
    let result = (unsigned as u64) & m;
    let c = unsigned > u128::from(m);
    let sa = sign_extend(a, bits) as i64 as i128;
    let sb = sign_extend(b, bits) as i64 as i128;
    let signed = sa + sb + i128::from(carry);
    let v = signed != sign_extend(result, bits) as i64 as i128;
    (
        result,
        nz(result, bits) | (u32::from(c) << 29) | (u32::from(v) << 28),
    )
}

fn nz(result: u64, bits: u32) -> u32 {
    let n = result & (1u64 << (bits - 1)) != 0;
    let z = result & mask(bits) == 0;
    (u32::from(n) << 31) | (u32::from(z) << 30)
}

fn shift(value: u64, kind: u32, amount: u32, bits: u32) -> u64 {
    let value = value & mask(bits);
    if amount == 0 {
        return value;
    }
    (match kind {
        0 => value << amount,
        1 => value >> amount,
        2 => (sign_extend(value, bits) as i64 >> amount) as u64,
        _ => (value >> amount) | (value << (bits - amount)),
    }) & mask(bits)
}

fn extend(value: u64, option: u32, amount: u32, bits: u32) -> u64 {
    let width = 8 << (option & 3);
    let value = value & mask(width);
    let value = if option & 4 != 0 {
        sign_extend(value, width)
    } else {
        value
    };
    (value << amount) & mask(bits)
}

fn rotate_right(value: u64, amount: u32, bits: u32) -> u64 {
    let value = value & mask(bits);
    let amount = amount % bits;
    if amount == 0 {
        value
    } else {
        ((value >> amount) | (value << (bits - amount))) & mask(bits)
    }
}

fn replicate(element: u64, esize: u32, bits: u32) -> u64 {
    let mut result = 0;
    let mut at = 0;
    while at < bits {
        result |= element << at;
        at += esize;
    }
    result & mask(bits)
}

/// `DecodeBitMasks`: the (wmask, tmask) pair, or `None` when reserved.
fn bit_masks(n: u32, imms: u32, immr: u32, immediate: bool, bits: u32) -> Option<(u64, u64)> {
    let combined = (n << 6) | (!imms & 0x3f);
    if combined == 0 {
        return None;
    }
    let len = 31 - combined.leading_zeros();
    if len < 1 {
        return None;
    }
    let levels = (1u32 << len) - 1;
    if immediate && imms & levels == levels {
        return None;
    }
    let s = imms & levels;
    let r = immr & levels;
    let esize = 1u32 << len;
    if esize > bits {
        return None;
    }
    let d = s.wrapping_sub(r) & levels;
    let welem = mask(s + 1);
    let telem = mask(d + 1);
    let wmask = replicate(rotate_right(welem, r, esize), esize, bits);
    let tmask = replicate(telem, esize, bits);
    Some((wmask, tmask))
}

fn branch(address: u64, field: u32, bits: u32) -> u64 {
    address.wrapping_add(sign_extend(u64::from(field), bits).wrapping_mul(4))
}

/// Execute one instruction, or `None` for anything the model refuses.
fn step(state: State, word: u32, load: &mut dyn FnMut(u64, u8) -> Option<u64>) -> Option<State> {
    let mut s = state;
    let next = state.pc.wrapping_add(4);
    s.pc = next;
    let sf = word & (1 << 31) != 0;
    let bits = if sf { 64 } else { 32 };
    let rd = word & 31;
    let rn = (word >> 5) & 31;
    let rm = (word >> 16) & 31;

    // NOP and YIELD change no architectural state.
    if word == 0xd503_201f || word == 0xd503_203f {
        return Some(s);
    }
    // B and BL.
    if word & 0x7c00_0000 == 0x1400_0000 {
        if word & 0x8000_0000 != 0 {
            s.x[30] = next;
        }
        s.pc = branch(state.pc, word & 0x03ff_ffff, 26);
        return Some(s);
    }
    // BR, BLR and RET without pointer authentication.
    if word & 0xff9f_fc1f == 0xd61f_0000 || word & 0xffff_fc1f == 0xd65f_0000 {
        let target = read(&state, rn);
        if word & 0x0020_0000 != 0 {
            s.x[30] = next;
        }
        s.pc = target;
        return Some(s);
    }
    // B.cond.
    if word & 0xff00_0010 == 0x5400_0000 {
        if condition(state.nzcv, word & 15) {
            s.pc = branch(state.pc, (word >> 5) & 0x7ffff, 19);
        }
        return Some(s);
    }
    // CBZ and CBNZ.
    if word & 0x7e00_0000 == 0x3400_0000 {
        let zero = read(&state, rd) & mask(bits) == 0;
        if zero != (word & (1 << 24) != 0) {
            s.pc = branch(state.pc, (word >> 5) & 0x7ffff, 19);
        }
        return Some(s);
    }
    // TBZ and TBNZ.
    if word & 0x7e00_0000 == 0x3600_0000 {
        let bit = ((word >> 26) & 0x20) | ((word >> 19) & 0x1f);
        let set = read(&state, rd) & (1u64 << bit) != 0;
        if set == (word & (1 << 24) != 0) {
            s.pc = branch(state.pc, (word >> 5) & 0x3fff, 14);
        }
        return Some(s);
    }
    // ADD/SUB immediate.
    if word & 0x1f80_0000 == 0x1100_0000 {
        let subtract = word & (1 << 30) != 0;
        let flags = word & (1 << 29) != 0;
        if rd == 31 && !flags {
            // Writing SP lies outside the model.
            return None;
        }
        let mut imm = u64::from((word >> 10) & 0xfff);
        if word & (1 << 22) != 0 {
            imm <<= 12;
        }
        let a = read_sp(&state, rn);
        let (result, nzcv) = if subtract {
            add_with_carry(a, !imm, true, bits)
        } else {
            add_with_carry(a, imm, false, bits)
        };
        write(&mut s, rd, result, sf);
        if flags {
            s.nzcv = nzcv;
        }
        return Some(s);
    }
    // ADD/SUB shifted register.
    if word & 0x1f20_0000 == 0x0b00_0000 {
        let kind = (word >> 22) & 3;
        let amount = (word >> 10) & 0x3f;
        if kind == 3 || amount >= bits {
            return None;
        }
        let subtract = word & (1 << 30) != 0;
        let flags = word & (1 << 29) != 0;
        let b = shift(read(&state, rm), kind, amount, bits);
        let a = read(&state, rn);
        let (result, nzcv) = if subtract {
            add_with_carry(a, !b, true, bits)
        } else {
            add_with_carry(a, b, false, bits)
        };
        write(&mut s, rd, result, sf);
        if flags {
            s.nzcv = nzcv;
        }
        return Some(s);
    }
    // ADD/SUB extended register.
    if word & 0x1fe0_0000 == 0x0b20_0000 {
        let amount = (word >> 10) & 7;
        if amount > 4 {
            return None;
        }
        let subtract = word & (1 << 30) != 0;
        let flags = word & (1 << 29) != 0;
        if rd == 31 && !flags {
            return None;
        }
        let b = extend(read(&state, rm), (word >> 13) & 7, amount, bits);
        let a = read_sp(&state, rn);
        let (result, nzcv) = if subtract {
            add_with_carry(a, !b, true, bits)
        } else {
            add_with_carry(a, b, false, bits)
        };
        write(&mut s, rd, result, sf);
        if flags {
            s.nzcv = nzcv;
        }
        return Some(s);
    }
    // Logical immediate.
    if word & 0x1f80_0000 == 0x1200_0000 {
        let n = (word >> 22) & 1;
        if !sf && n != 0 {
            return None;
        }
        let opc = (word >> 29) & 3;
        if rd == 31 && opc != 3 {
            return None;
        }
        let (imm, _) = bit_masks(n, (word >> 10) & 0x3f, (word >> 16) & 0x3f, true, bits)?;
        let a = read(&state, rn) & mask(bits);
        let result = match opc {
            0 | 3 => a & imm,
            1 => a | imm,
            _ => a ^ imm,
        };
        write(&mut s, rd, result, sf);
        if opc == 3 {
            s.nzcv = nz(result, bits);
        }
        return Some(s);
    }
    // Logical shifted register.
    if word & 0x1f00_0000 == 0x0a00_0000 {
        let amount = (word >> 10) & 0x3f;
        if amount >= bits {
            return None;
        }
        let mut b = shift(read(&state, rm), (word >> 22) & 3, amount, bits);
        if word & (1 << 21) != 0 {
            b = !b & mask(bits);
        }
        let a = read(&state, rn) & mask(bits);
        let opc = (word >> 29) & 3;
        let result = match opc {
            0 | 3 => a & b,
            1 => a | b,
            _ => a ^ b,
        };
        write(&mut s, rd, result, sf);
        if opc == 3 {
            s.nzcv = nz(result, bits);
        }
        return Some(s);
    }
    // MOVN, MOVZ and MOVK.
    if word & 0x1f80_0000 == 0x1280_0000 {
        let opc = (word >> 29) & 3;
        let hw = (word >> 21) & 3;
        if opc == 1 || (!sf && hw > 1) {
            return None;
        }
        let at = 16 * hw;
        let imm = u64::from((word >> 5) & 0xffff) << at;
        let result = match opc {
            0 => !imm,
            2 => imm,
            _ => (read(&state, rd) & !(0xffffu64 << at)) | imm,
        };
        write(&mut s, rd, result & mask(bits), sf);
        return Some(s);
    }
    // SBFM, BFM and UBFM.
    if word & 0x1f80_0000 == 0x1300_0000 {
        let opc = (word >> 29) & 3;
        let n = (word >> 22) & 1;
        let immr = (word >> 16) & 0x3f;
        let imms = (word >> 10) & 0x3f;
        if opc == 3 || n != u32::from(sf) || (!sf && (immr > 31 || imms > 31)) {
            return None;
        }
        let (wmask, tmask) = bit_masks(n, imms, immr, false, bits)?;
        let src = read(&state, rn) & mask(bits);
        let dst = if opc == 1 {
            read(&state, rd) & mask(bits)
        } else {
            0
        };
        let bot = (dst & !wmask) | (rotate_right(src, immr, bits) & wmask);
        let top = if opc == 0 {
            if src & (1u64 << imms) != 0 {
                mask(bits)
            } else {
                0
            }
        } else {
            dst
        };
        write(
            &mut s,
            rd,
            ((top & !tmask) | (bot & tmask)) & mask(bits),
            sf,
        );
        return Some(s);
    }
    // CSEL, CSINC, CSINV and CSNEG.
    if word & 0x1fe0_0000 == 0x1a80_0000 {
        let op2 = (word >> 10) & 3;
        if word & (1 << 29) != 0 || op2 > 1 {
            return None;
        }
        let result = if condition(state.nzcv, (word >> 12) & 15) {
            read(&state, rn)
        } else {
            let b = read(&state, rm);
            match ((word >> 30) & 1, op2) {
                (0, 0) => b,
                (0, _) => b.wrapping_add(1),
                (_, 0) => !b,
                _ => b.wrapping_neg(),
            }
        };
        write(&mut s, rd, result & mask(bits), sf);
        return Some(s);
    }
    // CCMN and CCMP, register or immediate.
    if word & 0x3fe0_0410 == 0x3a40_0000 {
        s.nzcv = if condition(state.nzcv, (word >> 12) & 15) {
            let a = read(&state, rn);
            let b = if word & (1 << 11) != 0 {
                u64::from(rm)
            } else {
                read(&state, rm)
            };
            if word & (1 << 30) != 0 {
                add_with_carry(a, !b, true, bits).1
            } else {
                add_with_carry(a, b, false, bits).1
            }
        } else {
            (word & 15) << 28
        };
        return Some(s);
    }
    // MADD and MSUB.
    if word & 0x7fe0_0000 == 0x1b00_0000 {
        let ra = (word >> 10) & 31;
        let product = read(&state, rn).wrapping_mul(read(&state, rm));
        let result = if word & (1 << 15) != 0 {
            read(&state, ra).wrapping_sub(product)
        } else {
            read(&state, ra).wrapping_add(product)
        };
        write(&mut s, rd, result & mask(bits), sf);
        return Some(s);
    }
    // LDAR and LDAPR of a byte, halfword, word or doubleword.
    if word & 0x3fff_fc00 == 0x08df_fc00 || word & 0x3fff_fc00 == 0x38bf_c000 {
        let size = word >> 30;
        let value = load(read_sp(&state, rn), 1 << size)?;
        write(&mut s, rd, value, true);
        return Some(s);
    }
    // LDR (integer) with an unsigned, unscaled or register offset.
    let unsigned = word & 0x3f00_0000 == 0x3900_0000;
    let unscaled = word & 0x3f20_0c00 == 0x3800_0000;
    let register = word & 0x3f20_0c00 == 0x3820_0800;
    if unsigned || unscaled || register {
        let size = word >> 30;
        let opc = (word >> 22) & 3;
        if opc == 0 {
            // A store.
            return None;
        }
        if size == 3 && opc == 2 {
            // PRFM and PRFUM have no architectural effect.
            return Some(s);
        }
        if (size == 3 && opc == 3) || (size == 2 && opc == 3) {
            return None;
        }
        let base = read_sp(&state, rn);
        let offset = if unsigned {
            u64::from((word >> 10) & 0xfff) << size
        } else if unscaled {
            sign_extend(u64::from((word >> 12) & 0x1ff), 9)
        } else {
            let option = (word >> 13) & 7;
            if option & 2 == 0 {
                return None;
            }
            let amount = if word & (1 << 12) != 0 { size } else { 0 };
            extend(read(&state, rm), option, amount, 64)
        };
        let bytes = 1u8 << size;
        let value = load(base.wrapping_add(offset), bytes)?;
        let width = 8 * u32::from(bytes);
        let value = match opc {
            1 => value & mask(width),
            2 => sign_extend(value & mask(width), width),
            _ => sign_extend(value & mask(width), width) & mask(32),
        };
        write(&mut s, rd, value, true);
        return Some(s);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A program at `base` and a little-endian memory of 32-bit words.
    struct Machine {
        base: u64,
        code: Vec<u32>,
        memory: BTreeMap<u64, u32>,
    }

    impl Machine {
        fn walk(&self, state: State, limit: usize) -> Walk {
            let mut fetch = |pc: u64| {
                pc.checked_sub(self.base)
                    .filter(|offset| offset % 4 == 0)
                    .and_then(|offset| self.code.get((offset / 4) as usize).copied())
            };
            let mut load = |address: u64, bytes: u8| {
                (bytes == 4).then(|| self.memory.get(&address).copied().map(u64::from))?
            };
            walk(state, &mut fetch, &mut load, limit)
        }
    }

    /// The four-flag barrier wait: `mov w0,#0; sxtw x1,w0;
    /// ldr w1,[x19,x1,lsl #2]; cbz w1,head; add w0,w0,#1; cmp w0,#4;
    /// b.ne next; brk` (the `brk` stands for code the model does not run).
    fn barrier(flags: [u32; 4]) -> (Machine, State) {
        let machine = Machine {
            base: 0x1000,
            code: vec![
                0x5280_0000, // mov w0, #0
                0x9340_7c01, // sxtw x1, w0
                0xb861_7a61, // ldr w1, [x19, x1, lsl #2]
                0x34ff_ffa1, // cbz w1, 0x1000
                0x1100_0400, // add w0, w0, #1
                0x7100_101f, // cmp w0, #4
                0x54ff_ff61, // b.ne 0x1004
                0xd420_0000, // brk #0
            ],
            memory: flags
                .iter()
                .enumerate()
                .map(|(i, &flag)| (0x8000 + 4 * i as u64, flag))
                .collect(),
        };
        let mut state = State {
            pc: 0x1000,
            ..State::default()
        };
        state.x[19] = 0x8000;
        (machine, state)
    }

    #[test]
    fn a_barrier_missing_a_flag_spins() {
        let (machine, state) = barrier([1, 1, 0, 0]);
        let Walk::Spin(spin) = machine.walk(state, 256) else {
            panic!("the barrier with a clear flag spins");
        };
        // The first lap starts with other flags and counter; from the branch
        // back after its first round it is the state of every later lap. A
        // lap is the `mov`, two rounds of six entries for the set flags and
        // three for the clear one.
        assert_eq!(spin.prefix(), 7);
        assert_eq!(spin.period(), 16);
        let lap = spin.state_after(16);
        assert_eq!((lap.pc, lap.x[0]), (0x1000, 2));
        assert_eq!(spin.state_after(32), lap);
        assert_eq!(spin.state_after(16 + 3).pc, 0x100c);
    }

    #[test]
    fn a_complete_barrier_leaves_at_the_code_after_it() {
        let (machine, state) = barrier([1, 1, 1, 1]);
        let Walk::Leaves {
            state: after,
            entries,
        } = machine.walk(state, 256)
        else {
            panic!("a complete barrier leaves");
        };
        assert_eq!(after.pc, 0x101c);
        assert_eq!(after.x[0], 4);
        // mov, then four rounds of sxtw, ldr, cbz, add, cmp and b.ne.
        assert_eq!(entries, 1 + 4 * 6);
    }

    #[test]
    fn a_device_read_is_refused() {
        let (mut machine, state) = barrier([1, 0, 0, 0]);
        machine.memory.clear();
        assert_eq!(
            machine.walk(state, 256),
            Walk::Leaves {
                state: Box::new(State {
                    pc: 0x1008,
                    ..state
                }),
                entries: 2
            }
        );
    }

    #[test]
    fn a_store_is_never_executed() {
        let machine = Machine {
            base: 0x1000,
            // str w1, [x19]; b 0x1000
            code: vec![0xb900_0261, 0x17ff_ffff],
            memory: BTreeMap::new(),
        };
        let state = State {
            pc: 0x1000,
            ..State::default()
        };
        assert_eq!(
            machine.walk(state, 16),
            Walk::Leaves {
                state: Box::new(state),
                entries: 0
            }
        );
    }

    #[test]
    fn straight_code_that_stores_before_any_branch_may_not_spin() {
        let (machine, _) = barrier([0; 4]);
        let mut fetch = |pc: u64| {
            pc.checked_sub(machine.base)
                .and_then(|offset| machine.code.get((offset / 4) as usize).copied())
        };
        // From the head, the loads reach the `cbz`.
        assert!(may_spin(0x1000, &mut fetch, 16));
        // The `brk` after the loop is reached before any branch.
        assert!(!may_spin(0x101c, &mut fetch, 16));
        let mut stores = |_: u64| Some(0xb900_0261u32);
        assert!(!may_spin(0x1000, &mut stores, 16));
    }

    #[test]
    fn a_counted_loop_is_not_a_spin() {
        let machine = Machine {
            base: 0x1000,
            // subs x0, x0, #1; b.ne 0x1000; brk
            code: vec![0xf100_0400, 0x54ff_ffe1, 0xd420_0000],
            memory: BTreeMap::new(),
        };
        let mut state = State {
            pc: 0x1000,
            ..State::default()
        };
        state.x[0] = 3;
        let Walk::Leaves {
            state: after,
            entries,
        } = machine.walk(state, 64)
        else {
            panic!("a countdown leaves");
        };
        assert_eq!((after.pc, after.x[0], entries), (0x1008, 0, 6));
    }

    #[test]
    fn bitfield_and_logical_aliases_match_their_definitions() {
        let run = |word: u32, x1: u64| {
            let mut state = State::default();
            state.x[1] = x1;
            step(state, word, &mut |_, _| None).map(|s| s.x[0])
        };
        // sxtw x0, w1
        assert_eq!(run(0x9340_7c20, 0x8000_0000), Some(0xffff_ffff_8000_0000));
        // ubfx w0, w1, #4, #12
        assert_eq!(run(0x5304_3c20, 0x0000_d0a5), Some(0xd0a));
        // lsl w0, w1, #2
        assert_eq!(run(0x531e_7420, 0x4000_0001), Some(4));
        // lsr x0, x1, #8
        assert_eq!(run(0xd348_fc20, 0x1234), Some(0x12));
        // and w0, w1, #0xff
        assert_eq!(run(0x1200_1c20, 0x1234), Some(0x34));
        // orr x0, xzr, x1 (mov x0, x1)
        assert_eq!(run(0xaa01_03e0, 0xdead_beef), Some(0xdead_beef));
        // tst w1, #1 sets Z for an even value
        let mut state = State::default();
        state.x[1] = 2;
        let after = step(state, 0x7200_003f, &mut |_, _| None).unwrap();
        assert_eq!(after.nzcv, 1 << 30);
    }

    #[test]
    fn loads_extend_as_their_encodings_say() {
        let mut memory = |address: u64, bytes: u8| match (address, bytes) {
            (0x100, 1) => Some(0x80),
            (0x100, 4) => Some(0x8000_0000),
            _ => None,
        };
        let mut state = State::default();
        state.x[1] = 0x100;
        // ldrb w0, [x1]
        assert_eq!(step(state, 0x3940_0020, &mut memory).unwrap().x[0], 0x80);
        // ldrsb x0, [x1]
        assert_eq!(
            step(state, 0x3980_0020, &mut memory).unwrap().x[0],
            0xffff_ffff_ffff_ff80
        );
        // ldrsw x0, [x1]
        assert_eq!(
            step(state, 0xb980_0020, &mut memory).unwrap().x[0],
            0xffff_ffff_8000_0000
        );
        // ldar w0, [x1]
        assert_eq!(
            step(state, 0x88df_fc20, &mut memory).unwrap().x[0],
            0x8000_0000
        );
        // ldxr w0, [x1] opens a reservation and is refused
        assert_eq!(step(state, 0x885f_7c20, &mut memory), None);
    }
}
