//! Architectural GIC register windows, including the banked GICv2 CPU interface.
use fujimod_emulator_devices::gic::{InterruptController, SecurityStates};
#[cfg(not(target_os = "emscripten"))]
pub(super) mod shared;

#[derive(Clone, Copy)]
pub enum InterruptRegisters {
    GicV2 {
        distributor: u64,
        cpu_interface: u64,
    },
    GicV3 {
        distributor: u64,
        redistributor: u64,
        stride: u64,
    },
}

enum RegisterTarget {
    Distributor(usize, u64),
    CpuInterface(usize, u64),
    Redistributor(usize, usize, u64),
}

impl RegisterTarget {
    fn access(
        self,
        gic: &mut dyn InterruptController,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        match self {
            Self::Distributor(core, offset) => gic.distributor(core, offset, size, value),
            Self::CpuInterface(core, offset) => gic.cpu_interface(core, offset, size, value),
            Self::Redistributor(issuer, core, offset) => {
                gic.redistributor(issuer, core, offset, size, value)
            }
        }
    }
}

impl InterruptRegisters {
    fn select(self, cores: usize, core: usize, address: u64) -> Option<RegisterTarget> {
        let [(distributor, bytes), (private, private_bytes)] = self.ranges(cores);
        if (distributor..distributor + bytes).contains(&address) {
            return Some(RegisterTarget::Distributor(core, address - distributor));
        }
        if !(private..private + private_bytes).contains(&address) {
            return None;
        }
        let offset = address - private;
        Some(match self {
            Self::GicV2 { .. } => RegisterTarget::CpuInterface(core, offset),
            Self::GicV3 { stride, .. } => {
                RegisterTarget::Redistributor(core, (offset / stride) as usize, offset % stride)
            }
        })
    }

    fn ranges(self, cores: usize) -> [(u64, u64); 2] {
        match self {
            Self::GicV2 {
                distributor,
                cpu_interface,
            } => [(distributor, 0x1000), (cpu_interface, 0x1000)],
            Self::GicV3 {
                distributor,
                redistributor,
                stride,
            } => [
                (distributor, 0x10000),
                (redistributor, stride * cores as u64),
            ],
        }
    }
}
pub struct InterruptMap {
    pub gic: Box<dyn InterruptController>,
    pub registers: InterruptRegisters,
    pub cores: usize,
}
impl InterruptMap {
    pub(super) fn validate(&self, processors: usize) -> Result<(), String> {
        if self.cores == 0 || self.cores > processors {
            return Err("invalid GIC processor map".into());
        }
        let (first, first_size, second, second_size) = match self.registers {
            InterruptRegisters::GicV2 {
                distributor,
                cpu_interface,
            } => (distributor, 0x1000, cpu_interface, 0x1000),
            InterruptRegisters::GicV3 {
                distributor,
                redistributor,
                stride,
            } => {
                if stride < 0x20000 || !stride.is_multiple_of(0x10000) {
                    return Err("invalid GIC redistributor stride".into());
                }
                (
                    distributor,
                    0x10000,
                    redistributor,
                    stride
                        .checked_mul(self.cores as u64)
                        .ok_or("GIC geometry overflow")?,
                )
            }
        };
        let end = first
            .checked_add(first_size)
            .ok_or("GIC geometry overflow")?;
        let second_end = second
            .checked_add(second_size)
            .ok_or("GIC geometry overflow")?;
        if first & 0xfff != 0 || second & 0xfff != 0 || first < second_end && second < end {
            return Err("invalid GIC address geometry".into());
        }
        for core in 0..self.cores {
            self.gic.pins(core)?;
        }
        Ok(())
    }
    pub(super) fn access(
        &mut self,
        core: usize,
        address: u64,
        size: u8,
        value: Option<u64>,
    ) -> Option<Result<u64, String>> {
        let target = self.registers.select(self.cores, core, address)?;
        Some(target.access(&mut *self.gic, size, value))
    }
    /// Construct a relocated GIC-v3 distributor and redistributor block.
    ///
    /// The bounds mirror `fujimod_emulator_ip_arm::gicv3::Gic::new`, so they
    /// are validated here first and reported as errors. Address geometry is
    /// validated against a one-core board; the board constructor revalidates
    /// the core count against its processors.
    pub fn gic_v3(
        distributor: u64,
        redistributor: u64,
        stride: u64,
        cores: usize,
        lines: usize,
        security_states: SecurityStates,
    ) -> Result<Self, String> {
        if cores == 0 || cores > 256 {
            return Err(format!("GICv3 core count {cores} outside 1..=256"));
        }
        if !(32..=1020).contains(&lines) {
            return Err(format!("GICv3 line count {lines} outside 32..=1020"));
        }
        let map = InterruptMap {
            gic: Box::new(fujimod_emulator_ip_arm::gicv3::Gic::new(
                (0..cores as u32).collect(),
                lines,
                security_states,
            )?),
            registers: InterruptRegisters::GicV3 {
                distributor,
                redistributor,
                stride,
            },
            cores,
        };
        map.validate(cores)?;
        Ok(map)
    }
    /// Identity-mapped MMIO windows this map serves, as (address, size).
    pub fn windows(&self) -> Vec<(u64, u64)> {
        self.ranges().to_vec()
    }
    pub(super) fn owns_address(&self, address: u64) -> bool {
        self.ranges().into_iter().any(|(base, size)| {
            address
                .checked_sub(base)
                .is_some_and(|offset| offset < size)
        })
    }
    fn ranges(&self) -> [(u64, u64); 2] {
        self.registers.ranges(self.cores)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_ip_arm::gicv2::Gic;
    #[test]
    fn relocated_v2_windows_preserve_banked_cpu_state_and_sgi_source() {
        let mut map = InterruptMap {
            gic: Box::new(Gic::new(2, 64)),
            cores: 2,
            registers: InterruptRegisters::GicV2 {
                distributor: 0x10000,
                cpu_interface: 0x18000,
            },
        };
        map.validate(2).unwrap();
        let write = |map: &mut InterruptMap, core, address, value| {
            map.access(core, address, 4, Some(value)).unwrap().unwrap();
        };
        write(&mut map, 0, 0x10000, 1);
        write(&mut map, 1, 0x18000, 1);
        write(&mut map, 1, 0x18004, 255);
        assert_eq!(map.access(0, 0x18000, 4, None).unwrap().unwrap(), 0);
        write(&mut map, 0, 0x10f00, 0x00020003);
        assert_eq!(map.gic.pins(0).unwrap(), (false, false));
        assert_eq!(map.gic.pins(1).unwrap(), (true, false));
        assert_eq!(map.access(1, 0x1800c, 4, None).unwrap().unwrap(), 3);
        assert_eq!(map.gic.pins(1).unwrap(), (false, false));
        write(&mut map, 1, 0x18010, 3);
        assert_eq!(map.access(1, 0x1800c, 4, None).unwrap().unwrap(), 1023);
        assert!(map.access(0, 0x11000, 4, None).is_none());
        assert!(map.access(0, 0x19000, 4, None).is_none());
        assert!(map.access(2, 0x18000, 4, None).unwrap().is_err());
        map.registers = InterruptRegisters::GicV2 {
            distributor: 0x10000,
            cpu_interface: 0x10000,
        };
        assert!(map.validate(2).is_err());
    }
    #[test]
    fn gic_v3_constructor_reports_bounds_and_geometry() {
        let map = InterruptMap::gic_v3(
            0xfa00_0000,
            0xfa08_0000,
            0x20000,
            4,
            512,
            SecurityStates::One,
        )
        .unwrap();
        assert_eq!(map.cores, 4);
        assert_eq!(
            map.windows(),
            vec![(0xfa00_0000, 0x10000), (0xfa08_0000, 0x80000)]
        );
        assert!(InterruptMap::gic_v3(0, 0x10000, 0x20000, 0, 512, SecurityStates::One).is_err());
        assert!(InterruptMap::gic_v3(0, 0x10000, 0x20000, 257, 512, SecurityStates::One).is_err());
        assert!(InterruptMap::gic_v3(0, 0x10000, 0x20000, 4, 31, SecurityStates::One).is_err());
        assert!(InterruptMap::gic_v3(0, 0x10000, 0x20000, 4, 1021, SecurityStates::One).is_err());
        assert!(
            InterruptMap::gic_v3(0x10000, 0x20000, 0x10000, 4, 512, SecurityStates::One).is_err()
        );
        assert!(InterruptMap::gic_v3(1, 0x20000, 0x20000, 4, 512, SecurityStates::One).is_err());
    }
}
