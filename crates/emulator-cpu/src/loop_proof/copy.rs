//! Exact register state and memory spans for a counted A32 doubleword copy.
use super::{Op, Operand, Proof, State, a32};

/// A post-indexed doubleword load and store, decrement, and backward BNE.
pub struct DoublewordCopyLoop {
    source: usize,
    destination: usize,
    loaded: usize,
    count: usize,
    decrement: Op,
}

pub struct DoublewordCopyAdvance {
    pub bytes: usize,
    pub state: State,
    pub entries: u64,
}

impl DoublewordCopyLoop {
    pub const WIDTH: usize = 8;

    /// Decode the three instructions before the conditional back edge.
    pub fn decode([load, store, decrement]: [u32; 3]) -> Option<Self> {
        // LDRD/STRD Rt, Rt+1, [Rn], #8 with unconditional predicates.
        const OPERANDS: u32 = 0xfff0_0fff;
        if load & OPERANDS != 0xe0c0_00d8 || store & OPERANDS != 0xe0c0_00f8 {
            return None;
        }
        let source = ((load >> 16) & 15) as usize;
        let destination = ((store >> 16) & 15) as usize;
        let loaded = ((load >> 12) & 15) as usize;
        let decrement = a32::decode(decrement)?;
        let Op::Data {
            opcode: 2,
            flags: true,
            dst: count,
            lhs,
            rhs: Operand::Immediate(1, _),
        } = decrement
        else {
            return None;
        };
        if source == 15
            || destination == 15
            || loaded >= 14
            || !loaded.is_multiple_of(2)
            || ((store >> 12) & 15) as usize != loaded
            || count != lhs
        {
            return None;
        }
        let registers = [source, destination, loaded, loaded + 1, count];
        let used = registers
            .into_iter()
            .fold(0u32, |used, register| used | (1 << register));
        if used.count_ones() as usize != registers.len() {
            return None;
        }
        Some(Self {
            source,
            destination,
            loaded,
            count,
            decrement,
        })
    }

    pub fn addresses(&self, state: &State) -> (u32, u32) {
        (
            state.registers[self.source],
            state.registers[self.destination],
        )
    }

    /// Advance complete rounds from the branch inside two checked RAM spans.
    pub fn advance(
        &self,
        mut state: State,
        budget: u64,
        limit: usize,
        load_last: impl FnOnce(usize) -> Option<u64>,
    ) -> Option<DoublewordCopyAdvance> {
        const COST: u64 = 4;
        if !crate::arm::condition_passes(1, state.cpsr) {
            return None;
        }
        let count = state.registers[self.count];
        let iterations = u64::from(count)
            .min((limit / Self::WIDTH) as u64)
            .min(budget / COST) as u32;
        if iterations == 0 {
            return None;
        }
        let bytes = iterations as usize * Self::WIDTH;
        let value = load_last(bytes - Self::WIDTH)?;
        state.registers[self.loaded] = value as u32;
        state.registers[self.loaded + 1] = (value >> 32) as u32;
        state.registers[self.source] = state.registers[self.source].wrapping_add(bytes as u32);
        state.registers[self.destination] =
            state.registers[self.destination].wrapping_add(bytes as u32);
        state.registers[self.count] = count - iterations + 1;
        let state = Proof::apply_ops(state, &[self.decrement], |_, _| None).ok()?;
        Some(DoublewordCopyAdvance {
            bytes,
            state,
            entries: u64::from(iterations) * COST,
        })
    }
}
