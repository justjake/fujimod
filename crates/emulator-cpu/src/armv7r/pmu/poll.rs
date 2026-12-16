//! A32 PMCCNTR, CMP, BLO over an explicitly supplied guest clock.
//! The execution owner checks fetch permissions, observers and window stability.
use super::Counter;
use crate::Clock;

pub struct ClockPoll {
    dst: usize,
    limit: u32,
}

pub struct Advance {
    pub dst: usize,
    pub value: u32,
    pub cpsr: u32,
    pub counter: Counter,
    pub instructions: u64,
    pub exits: bool,
}

impl ClockPoll {
    pub fn is_read(word: u32) -> bool {
        word & 0xffff_0fff == 0xee19_0f1d && (word >> 12) & 15 != 15
    }

    pub fn decode(
        word: u32,
        bytes: [u8; 8],
        read: impl FnOnce(usize) -> Result<u32, String>,
    ) -> Result<Option<Self>, String> {
        if !Self::is_read(word) {
            return Ok(None);
        }
        let dst = ((word >> 12) & 15) as usize;
        let compare = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let branch = u32::from_le_bytes(bytes[4..].try_into().unwrap());
        // AL CMP of the counter register, then unsigned-lower back to MRC.
        if branch != 0x3aff_fffc || (compare >> 16) & 15 != dst as u32 {
            return Ok(None);
        }
        let limit = if compare & 0xfff0_f000 == 0xe350_0000 {
            (compare & 255).rotate_right(((compare >> 8) & 15) * 2)
        } else if compare & 0xfff0_fff0 == 0xe150_0000 {
            let rhs = (compare & 15) as usize;
            if rhs == 15 || rhs == dst {
                return Ok(None);
            }
            read(rhs)?
        } else {
            return Ok(None);
        };
        Ok(Some(Self { dst, limit }))
    }

    /// Sample at the first MRC's architectural clock offset, then every
    /// three entries. Leave any partial final iteration to ordinary execution.
    pub fn advance(
        self,
        counter: Counter,
        clock: Clock,
        first_entry: u64,
        room: u64,
        cpsr: u32,
    ) -> Result<Option<Advance>, String> {
        let maximum = room / 3;
        if maximum < 2 {
            return Ok(None);
        }
        let limit = self.limit;
        let at = |iteration: u64| -> Result<(u64, u64), String> {
            let now = clock
                .after(
                    first_entry
                        .checked_add(iteration * 3)
                        .ok_or("clock poll span overflow")?,
                )?
                .now;
            Ok((now, counter.count(now)))
        };
        let (_, first) = at(0)?;
        // The loop may exit well before this speculative sample. An
        // unrepresentable horizon must not fault an earlier, valid read.
        let Ok((_, last)) = at(maximum - 1) else {
            return Ok(None);
        };
        // A wrap can make the predicate true again. Leave such windows to
        // ordinary execution; all accepted reads are monotonic in one epoch.
        if last < first || first >> 32 != last >> 32 || first as u32 >= limit {
            return Ok(None);
        }
        let mut iterations = maximum;
        let exits = last as u32 >= limit;
        if exits {
            let (mut low, mut high) = (0, maximum - 1);
            while low < high {
                let middle = low + (high - low) / 2;
                if at(middle)?.1 as u32 >= limit {
                    high = middle;
                } else {
                    low = middle + 1;
                }
            }
            iterations = low + 1;
        }
        let (now, _) = at(iterations - 1)?;
        let mut counter = counter;
        let value = counter.access(13, 0, None, now)?;
        let result = value.wrapping_sub(limit);
        let flags = (cpsr & 0x0fff_ffff)
            | (result & 0x8000_0000)
            | (u32::from(result == 0) << 30)
            | (u32::from(value >= limit) << 29)
            | (((value ^ limit) & (value ^ result)) & 0x8000_0000) >> 3;
        Ok(Some(Advance {
            dst: self.dst,
            value,
            cpsr: flags,
            counter,
            instructions: iterations * 3,
            exits,
        }))
    }
}
