//! Data-cache accounting for this processor's loads, stores and cache
//! maintenance instructions.
use super::*;
use crate::rprofile::data_cache::{self, Operation, Policy};
use fujimod_emulator_cpu::armv7r::Region;

fn system(crn: u32, crm: u32, opc2: u32) -> arm::Coprocessor {
    arm::Coprocessor {
        cp: 15,
        opc1: 0,
        crn,
        crm,
        opc2,
        secure: 0,
        wide: false,
    }
}

impl Execution {
    /// The cache operation of an ARM MCR word, when this processor models a
    /// cache. Thumb instructions are all observed.
    pub(super) fn data_cache_operation(&self, word: u32) -> Option<Operation> {
        if self.data_cache.borrow().is_none()
            || word & 0x0f10_0f10 != 0x0e00_0f10
            || word >> 28 == 15
        {
            return None;
        }
        data_cache::operation(
            (word >> 21) & 7,
            (word >> 16) & 15,
            word & 15,
            (word >> 5) & 7,
        )
    }

    /// Whether an ARM word reads CCSIDR, which this processor answers from its
    /// cache geometry. Set/way walks size themselves from it.
    pub(super) fn reads_cache_geometry(&self, word: u32) -> bool {
        self.data_cache.borrow().is_some() && word >> 28 != 15 && word & 0x0fff_0fff == 0x0e30_0f10
    }

    /// CCSIDR for the CSSELR selection: the level-1 data cache, or none.
    pub(super) fn cache_geometry_register(&self) -> Result<u32, String> {
        let selection = self.cpu.coprocessor(
            arm::Coprocessor {
                opc1: 2,
                ..system(0, 0, 0)
            },
            None,
        )?;
        Ok(match (selection, self.data_cache.borrow().as_ref()) {
            (0, Some(cache)) => cache.geometry().ccsidr(),
            _ => 0,
        })
    }

    /// Account for a cache maintenance or attribute write before it executes.
    pub(super) fn data_cache_instruction(
        &self,
        word: u32,
        opc1: u32,
        crn: u32,
        crm: u32,
        opc2: u32,
        cpsr: u32,
    ) -> Result<(), String> {
        let Some(geometry) = self.data_cache.borrow().as_ref().map(|c| c.geometry()) else {
            return Ok(());
        };
        let Some(operation) = data_cache::operation(opc1, crn, crm, opc2) else {
            return Ok(());
        };
        if !self.thumb.get() && !arm::condition_passes(word >> 28, cpsr) {
            return Ok(());
        }
        let target = ((word >> 12) & 15) as usize;
        let value = || -> Result<u32, String> {
            if target == 15 {
                return Err("R-profile cache maintenance from PC is unmodeled".into());
            }
            self.scalar(arm::CORE[target])
        };
        let cache =
            || std::cell::RefMut::map(self.data_cache.borrow_mut(), |c| c.as_mut().unwrap());
        match operation {
            Operation::Attributes => self.cache_spans_stale.set(true),
            Operation::Line { clean, invalidate } => {
                // Lines exist only at cacheable addresses; maintenance
                // through an uncached alias reaches no line.
                if let Some((physical, policy)) = self.cache_policy(value()? as u64)?
                    && policy != Policy::NonCacheable
                {
                    cache().maintain_line(physical, clean, invalidate);
                }
            }
            Operation::Way { clean, invalidate } => {
                let value = value()?;
                let set = (value >> geometry.line_bytes.trailing_zeros()) & (geometry.sets - 1);
                let way = value
                    .checked_shr(32 - geometry.ways.trailing_zeros())
                    .unwrap_or(0);
                cache().maintain_way(set as usize, way as usize, clean, invalidate);
            }
            Operation::InvalidateAll => cache().invalidate_all(),
        }
        self.charge_data_cache();
        Ok(())
    }

    /// Charge owed entries to the instruction count, as far as this run's
    /// limit allows. The count is settled: at a block boundary or an
    /// observed instruction.
    pub(super) fn charge_data_cache_to_count(&self) -> bool {
        let mut cache = self.data_cache.borrow_mut();
        let Some(cache) = cache.as_mut().filter(|cache| cache.pending() != 0) else {
            return false;
        };
        let room = if self.policy.get() == ExecutionPolicy::Interactive && !self.thumb.get() {
            // Coarse runs may overshoot; the board stops time at its deadline.
            u64::MAX
        } else {
            self.cap.get().saturating_sub(self.count.get())
        };
        let taken = cache.take_pending(room);
        self.count.set(self.count.get() + taken);
        cache.pending() != 0
    }

    /// Whether a wait for an event or interrupt at `word` must not execute
    /// yet: its processor still owes stall entries that this run's limit
    /// cannot take. The stall comes before the wait, so the next run charges
    /// it and then executes the wait.
    pub(super) fn data_cache_delays_wait(&self, word: u32, size: u32) -> bool {
        if self
            .data_cache
            .borrow()
            .as_ref()
            .is_none_or(|cache| cache.pending() == 0)
        {
            return false;
        }
        let wait = if self.thumb.get() && size == 2 {
            matches!(word & 0xffff, 0xbf20 | 0xbf30)
        } else if self.thumb.get() {
            matches!(word.rotate_left(16), 0xf3af8002 | 0xf3af8003)
        } else {
            word >> 28 != 15 && matches!(word & 0x0fff_ffff, 0x0320_f002 | 0x0320_f003)
        };
        wait && self.charge_data_cache_to_count()
    }

    /// Charge owed fill and write-back entries to this run, as far as its
    /// instruction limit allows; the rest waits for a later access, block or
    /// run.
    /// ARM blocks are debited from the accounting budget, which already
    /// holds the current block's instructions; Thumb counts each instruction.
    fn charge_data_cache(&self) {
        let mut cache = self.data_cache.borrow_mut();
        let Some(cache) = cache.as_mut().filter(|cache| cache.pending() != 0) else {
            return;
        };
        if self.accounting_mode() == 0 {
            let taken = cache.take_pending(self.cap.get().saturating_sub(self.count.get()));
            self.count.set(self.count.get() + taken);
        } else {
            let mut accounting = self.accounting();
            let taken = accounting.charge(cache.pending());
            cache.take_pending(taken);
        }
    }

    pub(super) fn data_cache_profile(&self) -> Option<fujimod_emulator_cpu::DataCacheProfile> {
        self.data_cache
            .borrow()
            .as_ref()
            .filter(|cache| cache.timed())
            .map(|cache| cache.profile())
    }

    pub(super) fn reset_data_cache_profile(&self) {
        if let Some(cache) = self.data_cache.borrow_mut().as_mut() {
            cache.reset_profile();
        }
    }

    /// The physical address and cache policy of a processor address, or
    /// `None` outside external RAM.
    fn cache_policy(&self, address: u64) -> Result<Option<(u64, Policy)>, String> {
        if self.cache_spans_stale.get() {
            self.refresh_cache_spans()?;
        }
        Ok(self
            .cache_spans
            .borrow()
            .iter()
            .find(|span| span.begin <= address && address < span.end)
            .map(|span| (span.physical + (address - span.begin), span.policy)))
    }

    fn refresh_cache_spans(&self) -> Result<(), String> {
        let cp = |crn, crm, opc2, value| self.cpu.coprocessor(system(crn, crm, opc2), value);
        let sctlr = cp(1, 0, 0, None)? as u32;
        let mut regions = Vec::new();
        if sctlr & 1 != 0 {
            // The region number register selects the region the other MPU
            // registers show; restore the guest's selection afterward.
            let count = (cp(0, 0, 4, None)? >> 8) & 0xff;
            let selected = cp(6, 2, 0, None)?;
            for region in 0..count {
                cp(6, 2, 0, Some(region))?;
                regions.push(Region {
                    base: cp(6, 1, 0, None)? as u32,
                    size: cp(6, 1, 2, None)? as u32,
                    attributes: cp(6, 1, 4, None)? as u32,
                });
            }
            cp(6, 2, 0, Some(selected))?;
        }
        let maps: Vec<(u64, u64, u64)> = self
            .maps
            .borrow()
            .iter()
            .filter_map(|map| Some((map.address, map.end(), map.physical?)))
            .collect();
        *self.cache_spans.borrow_mut() = data_cache::spans(sctlr, &regions, &maps);
        self.cache_spans_stale.set(false);
        Ok(())
    }

    pub(super) fn data_access(
        &self,
        access: Access,
        address: u64,
        size: i32,
    ) -> Result<(), String> {
        if self.data_cache.borrow().is_none() || access == Access::Fetch {
            return Ok(());
        }
        let bytes = usize::try_from(size).map_err(|_| "invalid R-profile access width")?;
        if bytes == 0 || self.overlaps_tcm(address, bytes) {
            return Ok(());
        }
        let Some((physical, policy)) = self.cache_policy(address)? else {
            return Ok(());
        };
        if !self.data_cache.borrow().as_ref().unwrap().follows(physical) {
            return Ok(());
        }
        let write = access == Access::Write;
        let hazard = self.data_cache.borrow_mut().as_mut().unwrap().access(
            write,
            policy,
            physical,
            bytes,
            || self.scalar(arm::PC),
        )?;
        self.charge_data_cache();
        let Some(hazard) = hazard else {
            return Ok(());
        };
        let cache = self.data_cache.borrow();
        let cache = cache.as_ref().unwrap();
        let access = format!(
            "data-cache coherence hazard: processor {} {} {bytes} byte(s) at {address:#x} \
             ({policy:?}, pc {:#x})",
            self.id.get(),
            if write { "writes" } else { "reads" },
            self.scalar(arm::PC)?,
        );
        let range = |line: u64| {
            let begin = cache.line_address(line);
            format!(
                "{begin:#x}..{:#x}",
                begin + cache.geometry().line_bytes as u64
            )
        };
        Err(match hazard {
            data_cache::Hazard::Stale { line } => format!(
                "{access} hits physical line {} in its data cache after another agent changed \
                 that memory; invalidate the line before using it, or use an uncached alias",
                range(line),
            ),
            data_cache::Hazard::Dirty { line, holder, pc } => format!(
                "{access} reaches memory of physical line {}, which {} holds dirty since its \
                 store at pc {pc:#x}; that cache must clean the line first, or the data must \
                 use an uncached alias",
                range(line),
                if holder == self.id.get() {
                    "its own data cache".to_string()
                } else {
                    format!("processor {holder}'s data cache")
                },
            ),
        })
    }
}
