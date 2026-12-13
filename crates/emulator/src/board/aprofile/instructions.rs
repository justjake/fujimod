//! Architectural boundaries for instruction-observed AArch64 backends.
use crate::board::{State, scalar, set};
use fujimod_emulator_cpu::{Access, Cpu, Register, arm, arm64};
use fujimod_emulator_devices::gic::ProcessorSecurity;

#[cfg(test)]
fn system(encoding: u16) -> Register {
    Register::Arm64System(arm::SystemRegister::from_encoding(encoding))
}

// Armv8-A CNTKCTL_EL1. EL0PCTEN and EL0VCTEN independently grant
// physical and virtual counter reads. Either grants the frequency read.
// Timer controls and PMU permissions are separate from counter access.
fn el0_counter_read(encoding: u16, control: u32) -> bool {
    match encoding {
        0xdf00 => control & 3 != 0,
        0xdf01 => control & 1 != 0,
        0xdf02 => control & 2 != 0,
        _ => false,
    }
}

impl State {
    /// Deliver this processor's Security state (PSTATE.EL and SCR_EL3.NS) to
    /// an interrupt controller whose CPU interfaces depend on it.
    pub(in crate::board) fn deliver_processor_security(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
    ) -> Result<(), String> {
        let Some(interrupts) = self.interrupts.as_mut() else {
            return Ok(());
        };
        if core >= interrupts.cores || !interrupts.gic.tracks_processor_security() {
            return Ok(());
        }
        interrupts
            .gic
            .set_processor_security(core, Self::processor_security(cpu)?)
    }
    pub(in crate::board) fn processor_security(cpu: &dyn Cpu) -> Result<ProcessorSecurity, String> {
        let pstate = scalar(cpu, Register::Pstate)?;
        if pstate & 0x10 != 0 {
            return Err("AArch32 Security state delivery to the GIC is not implemented".into());
        }
        Ok(ProcessorSecurity {
            el3: (pstate >> 2) & 3 == 3,
            non_secure: cpu.aarch64_scr_ns()?,
        })
    }
    pub(in crate::board) fn aarch64_before(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
        pc: u64,
    ) -> Result<bool, String> {
        if self.aprofile[core].is_none() || cpu.features().architectural_exits {
            return Ok(false);
        }
        if fujimod_emulator_cpu::arm64::enter_interrupt(cpu, self.pins[core].0, self.pins[core].1)?
        {
            cpu.stop()?;
            return Ok(true);
        }
        let mut bytes = [0; 4];
        cpu.read_virtual(pc, Access::Fetch, &mut bytes)?;
        let word = u32::from_le_bytes(bytes);
        self.aarch64_instruction(cpu, core, pc, word)
    }
    pub(in crate::board) fn aarch64_instruction(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
        pc: u64,
        word: u32,
    ) -> Result<bool, String> {
        let pstate = scalar(cpu, Register::Pstate)?;
        if word & 0xffd00000 == 0xd5100000 {
            let encoding = ((word >> 5) & 0xffff) as u16;
            let r = arm::SystemRegister::from_encoding(encoding);
            let framework = fujimod_emulator_cpu::arm64::framework_instruction(word);
            if framework {
                let read = word & (1 << 21) != 0;
                let allowed_counter = pstate & 12 == 0
                    && read
                    && self.aprofile[core]
                        .as_ref()
                        .is_some_and(|p| el0_counter_read(encoding, p.kernel_control));
                if !allowed_counter {
                    arm64::validate_framework_register_access(encoding, pstate)
                        .map_err(|e| format!("{e} (register {encoding:#06x}, PC {pc:#x})"))?;
                }
                let rt = (word & 31) as u64;
                let syndrome = (0x18 << 26)
                    | (u64::from(r.op0) << 20)
                    | (u64::from(r.op1) << 14)
                    | (u64::from(r.crn) << 10)
                    | (u64::from(r.crm) << 1)
                    | (u64::from(r.op2) << 17)
                    | (rt << 5)
                    | u64::from(read);
                self.system_register(cpu, core, syndrome)?;
                if self.window_tick(core)?.is_none() {
                    cpu.stop()?;
                }
            }
            return Ok(false);
        }
        let Some(hint) = arm64::instruction_hint(word) else {
            return Ok(false);
        };
        set(cpu, Register::Pc, pc.wrapping_add(4))?;
        self.hint(core, hint);
        if self.window_tick(core)?.is_none() {
            cpu.stop()?;
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{
        Board, InterruptMap, InterruptRegisters, aprofile,
        bus::{Bus, Mode},
        factory,
    };
    use fujimod_catalog_configuration::RunEngine;
    use fujimod_emulator_cpu::Model;
    use fujimod_emulator_devices::gic::SecurityStates;
    use fujimod_emulator_ip_arm::gicv3::Gic;

    fn board() -> Board {
        board_with(SecurityStates::One)
    }

    fn board_with(security_states: SecurityStates) -> Board {
        let graph = factory::Graph {
            processors: vec![factory::Processor {
                cpu_backend: Default::default(),
                model: Model::ArmV8A,
                registers: vec![(Register::Pc, 0x1000), (Register::Pstate, 0x3cd)],
                released: true,
                parked_until_sgi: false,
                mprofile: None,
                rprofile: None,
            }],
            ram: vec![factory::Ram {
                base: 0,
                size: 0x4000,
            }],
            dma_mappings: vec![crate::board::memory::BusMapping::ram(0, 0x4000)],
            decoders: vec![],
            mappings: vec![factory::MemoryMap {
                core: 0,
                address: 0,
                physical: 0,
                size: 0x4000,
                permissions: 7,
            }],
            peripherals: vec![],
            instructions_per_tick: fujimod_emulator_cpu::timeline::Ratio::new(1, 1).unwrap(),
        };
        let interrupts = InterruptMap {
            gic: Box::new(Gic::new(vec![0], 128, security_states).unwrap()),
            registers: InterruptRegisters::GicV3 {
                distributor: 0xfa000000,
                redistributor: 0xfa080000,
                stride: 0x20000,
            },
            cores: 1,
        };
        let mut board = graph
            .build(
                factory::Options::new(RunEngine::Unicorn),
                Bus::new(Mode::Strict),
                Some(interrupts),
            )
            .unwrap();
        board
            .configure_aprofile(
                0,
                aprofile::Config {
                    clock: aprofile::generic_timer::Clock {
                        counter_hz: 100,
                        ticks_per_second: 100,
                    },
                    physical_irq: 30,
                    virtual_irq: 27,
                    pmu_hz: 100,
                    implementation: None,
                },
            )
            .unwrap();
        board
    }

    #[test]
    fn unicorn_routes_gic_system_interface_setup() {
        let mut board = board();
        let msr = |register: u32, source: u32| 0xd500_0000 | register << 5 | source;
        let mrs = |register: u32, target: u32| 0xd520_0000 | register << 5 | target;
        let code = [
            msr(0xe64d, 0),
            mrs(0xe64d, 1),
            msr(0xf667, 4),
            mrs(0xf667, 5),
            0xd503_201f,
        ];
        board
            .write_memory(
                0,
                0x1000,
                &code
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        board.write_register(0, Register::X(0), 9).unwrap();
        board.write_register(0, Register::X(4), 3).unwrap();
        board.run_for_instructions(5, 1000).unwrap();
        assert_eq!(board.read_register(0, Register::X(1)).unwrap(), 15);
        assert_eq!(board.read_register(0, Register::X(5)).unwrap(), 3);
        assert_eq!(board.read_register(0, Register::Pc).unwrap(), 0x1014);
        assert_eq!(board.instruction_counts(), [5]);
    }

    /// A two-Security-state board with a pending Secure Group 1 SPI 40. Code
    /// at 0x1000 sets ELR_EL3 and SPSR_EL3 from x1/x2 and returns; NOPs
    /// follow, and both EL1 IRQ and FIQ vectors read ICC_IAR1_EL1 into x0.
    fn secure_group1_board(scr: u64) -> Board {
        let board = board_with(SecurityStates::Two);
        let msr = |register: u32, source: u32| 0xd500_0000u32 | register << 5 | source;
        let mrs_iar1 = 0xd520_0000u32 | 0xc660 << 5;
        let mut memory = vec![0; 0x2400];
        for at in (0x1000..0x2400).step_by(4) {
            memory[at..at + 4].copy_from_slice(&0xd503_201fu32.to_le_bytes());
        }
        for (at, word) in [
            (0x1000, msr(0xf201, 1)),
            (0x1004, msr(0xf200, 2)),
            (0x1008, 0xd69f_03e0),
            (0x2280, mrs_iar1),
            (0x2300, mrs_iar1),
        ] {
            memory[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        board.write_memory(0, 0, &memory).unwrap();
        board.write_register(0, system(0xf088), scr).unwrap();
        board.write_register(0, system(0xc600), 0x2000).unwrap();
        board.write_register(0, Register::X(0), 0).unwrap();
        board.write_register(0, Register::X(1), 0x1800).unwrap();
        board.write_register(0, Register::X(2), 5).unwrap();
        {
            let mut state = board.state.borrow_mut();
            let gic = &mut state.interrupts.as_mut().unwrap().gic;
            gic.distributor(0, 0, 4, Some(0x37)).unwrap();
            gic.redistributor(0, 0, 0x14, 4, Some(0)).unwrap();
            gic.distributor(0, 0xd04, 4, Some(1 << 8)).unwrap();
            gic.distributor(0, 0x428, 1, Some(0x80)).unwrap();
            gic.distributor(0, 0x104, 4, Some(1 << 8)).unwrap();
            gic.set_processor_security(0, ProcessorSecurity::RESET)
                .unwrap();
            gic.system_from(0, 0xc230, Some(0xff), ProcessorSecurity::RESET)
                .unwrap();
            gic.system_from(0, 0xf667, Some(3), ProcessorSecurity::RESET)
                .unwrap();
            gic.set_spi(40, true).unwrap();
        }
        board
    }

    #[test]
    fn two_security_states_signal_secure_group1_by_the_processor_security_state() {
        // SCR_EL3.NS selects whether EL1 is Secure. Secure Group 1 is IRQ to
        // Secure EL1, acknowledged by ICC_IAR1_EL1, and FIQ to Non-secure EL1.
        for (scr, vector, acknowledged) in [(0x400, 0x2280, 40), (0x401, 0x2300, 1023)] {
            let mut board = secure_group1_board(scr);
            board.write_register(0, Register::Pc, 0x1800).unwrap();
            board.write_register(0, Register::Pstate, 5).unwrap();
            board.run_for_instructions(2, 1000).unwrap();
            assert_eq!(board.read_register(0, system(0xc201)).unwrap(), 0x1800);
            assert_eq!(board.read_register(0, Register::Pc).unwrap(), vector + 8);
            assert_eq!(
                board.read_register(0, Register::X(0)).unwrap(),
                acknowledged
            );
        }
    }

    #[test]
    fn return_from_el3_redelivers_the_security_state_before_interrupt_entry() {
        // Masked at EL3, the SPI signals FIQ. The ERET to Secure EL1 unmasks
        // it, where it must be taken as IRQ rather than the stale FIQ.
        let mut board = secure_group1_board(0x400);
        board.write_register(0, Register::Pc, 0x1000).unwrap();
        board.write_register(0, Register::Pstate, 0x3cd).unwrap();
        board.run_for_instructions(5, 1000).unwrap();
        assert_eq!(board.read_register(0, system(0xc201)).unwrap(), 0x1800);
        assert_eq!(board.read_register(0, Register::Pc).unwrap(), 0x2288);
        assert_eq!(board.read_register(0, Register::X(0)).unwrap(), 40);
    }

    #[test]
    fn kernel_grants_el0_counter_reads_independently() {
        for (control, encoding, expected) in [
            (1, 0xdf01, 1),
            (2, 0xdf02, 1),
            (1, 0xdf00, 100),
            (2, 0xdf00, 100),
        ] {
            let mut board = board();
            let code = [
                0xd5000000u32 | (0xc708 << 5), // MSR CNTKCTL_EL1, X0
                0xd5200001 | (encoding << 5),  // MRS X1, counter
            ];
            let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
            board.write_memory(0, 0x1000, &bytes).unwrap();
            board.write_register(0, Register::Pstate, 5).unwrap();
            board.write_register(0, Register::X(0), control).unwrap();
            board.run_for_instructions(1, 1000).unwrap();
            board.write_register(0, Register::Pstate, 0).unwrap();
            board.run_for_instructions(1, 1000).unwrap();
            assert_eq!(board.read_register(0, Register::X(1)).unwrap(), expected);
            assert_eq!(board.read_register(0, Register::Pc).unwrap(), 0x1008);
        }
    }

    #[test]
    fn el0_counter_grants_exclude_writes_and_other_registers() {
        for (control, access, encoding) in [
            (0, 0xd5200000u32, 0xdf00),
            (1, 0xd5200000, 0xdf02),
            (2, 0xd5200000, 0xdf01),
            (3, 0xd5000000, 0xdf00),
            (3, 0xd5200000, 0xc708),
            (3, 0xd5200000, 0xdf19),
            (3, 0xd5200000, 0xdce8),
        ] {
            let mut board = board();
            let word = access | (encoding << 5) | 1;
            board.write_memory(0, 0x1000, &word.to_le_bytes()).unwrap();
            board.state.borrow_mut().aprofile[0]
                .as_mut()
                .unwrap()
                .kernel_control = control;
            board.write_register(0, Register::Pstate, 0).unwrap();
            board.write_register(0, Register::X(1), 7).unwrap();
            let error = board.run_for_instructions(1, 1000).unwrap_err();
            assert!(
                error.contains(&format!("register {encoding:#06x}")),
                "{error}"
            );
            assert_eq!(board.read_register(0, Register::X(1)).unwrap(), 7);
        }
    }

    #[test]
    fn counter_edges_before_wfe_coalesce_and_keep_the_original_phase() {
        let mut board = board();
        let mut code = [0xd503201fu32; 19]; // NOP
        code[0] = 0xd5000000 | (0xc708 << 5); // MSR CNTKCTL_EL1, X0
        // Bit 2 rose at ticks 4 and 12. Only the first WFE can fall through.
        code[14..].copy_from_slice(&[
            0xd503205f, // WFE
            0xd53be041, // MRS X1, CNTVCT_EL0
            0xd503205f, // WFE
            0xd53be042, // MRS X2, CNTVCT_EL0
            0xd503207f, // WFI
        ]);
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        board.write_memory(0, 0x1000, &bytes).unwrap();
        board.write_register(0, Register::X(0), 0x24).unwrap();
        board.run_for_instructions(19, 1000).unwrap();
        assert_eq!(board.read_register(0, Register::X(1)).unwrap(), 15);
        assert_eq!(board.read_register(0, Register::X(2)).unwrap(), 20);
    }

    #[test]
    fn counter_event_stream_wakes_wfe_twice_but_does_not_wake_wfi() {
        let mut board = board();
        let code = [
            0xd5000000 | (0xc708 << 5), // MSR CNTKCTL_EL1, X0
            0xd503205f,                 // WFE
            0xd53be041,                 // MRS X1, CNTVCT_EL0
            0xd503205f,                 // WFE
            0xd53be042,                 // MRS X2, CNTVCT_EL0
            0xd503207f,                 // WFI
            0x91000463,                 // ADD X3, X3, #1
        ];
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        board.write_memory(0, 0x1000, &bytes).unwrap();
        board.write_register(0, Register::X(0), 0x34).unwrap();
        board.run_for_instructions(7, 1000).unwrap();
        assert_eq!(board.read_register(0, Register::X(1)).unwrap(), 8);
        assert_eq!(board.read_register(0, Register::X(2)).unwrap(), 24);
        assert_eq!(board.read_register(0, Register::X(3)).unwrap(), 0);
        assert_eq!(board.instruction_counts(), [6]);
    }

    #[test]
    fn unicorn_counters_consume_guest_ticks_and_wfi_advances_pc_once() {
        let mut board = board();
        let msr = |r: u32, rt: u32| 0xd5000000 | r << 5 | rt;
        let mrs = |r: u32, rt: u32| 0xd5200000 | r << 5 | rt;
        let code = [
            msr(0xdce0, 0),
            msr(0xdce1, 1),
            mrs(0xdce8, 2),
            0xd503201f,
            0xd503201f,
            0xd503201f,
            0xd503201f,
            mrs(0xdce8, 3),
            mrs(0xdf01, 4),
            0xd503207f,
        ];
        board
            .write_memory(
                0,
                0x1000,
                &code
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        board.write_register(0, Register::X(0), 1).unwrap();
        board.write_register(0, Register::X(1), 1 << 31).unwrap();
        board.run_for_instructions(10, 1000).unwrap();
        assert_eq!(
            board.read_register(0, Register::X(3)).unwrap()
                - board.read_register(0, Register::X(2)).unwrap(),
            5
        );
        assert_eq!(board.read_register(0, Register::X(4)).unwrap(), 8);
        assert_eq!(board.read_register(0, Register::Pc).unwrap(), 0x1028);
        assert_eq!(board.instruction_counts(), [10]);
    }

    #[test]
    fn mixed_cluster_sram_branch_rewrite_reaches_the_new_entry() {
        for companion in [false, true] {
            let base = 0xff800000u64;
            let mut graph = factory::Graph {
                processors: (0..4)
                    .map(|core| factory::Processor {
                        cpu_backend: Default::default(),
                        model: Model::ArmV8A,
                        released: true,
                        parked_until_sgi: false,
                        registers: vec![
                            (
                                Register::Pc,
                                base + if core == 0 { 0x31000 } else { 0x30000 },
                            ),
                            (Register::Pstate, 0x3cd),
                        ],
                        mprofile: None,
                        rprofile: None,
                    })
                    .collect(),
                ram: vec![factory::Ram {
                    base,
                    size: 0x40000,
                }],
                dma_mappings: vec![crate::board::memory::BusMapping::ram(base, 0x40000)],
                mappings: (0..4)
                    .map(|core| factory::MemoryMap {
                        core,
                        address: base,
                        physical: base,
                        size: 0x40000,
                        permissions: 7,
                    })
                    .collect(),
                peripherals: vec![],
                decoders: vec![],
                instructions_per_tick: fujimod_emulator_cpu::timeline::Ratio::new(1, 1).unwrap(),
            };
            if companion {
                graph.processors.push(factory::Processor {
                    cpu_backend: Default::default(),
                    model: Model::CortexM4,
                    released: false,
                    parked_until_sgi: false,
                    registers: vec![],
                    mprofile: Some(crate::board::mprofile::Config {
                        clock_hz: 600_000_000,
                        board_ticks_per_second: 1_000_000_000,
                        vector_base: 0,
                    }),
                    rprofile: None,
                });
                graph.ram.push(factory::Ram {
                    base: 0xfa200000,
                    size: 0x100000,
                });
                graph
                    .dma_mappings
                    .push(crate::board::memory::BusMapping::ram(0xfa200000, 0x100000));
                graph.mappings.push(factory::MemoryMap {
                    core: 4,
                    address: 0,
                    physical: 0xfa200000,
                    size: 0x100000,
                    permissions: 7,
                });
            }
            let mut board = graph
                .build(
                    factory::Options::new(RunEngine::Unicorn),
                    Bus::new(Mode::Strict),
                    Some(InterruptMap {
                        gic: Box::new(
                            Gic::new(vec![0, 1, 2, 3], 128, SecurityStates::One).unwrap(),
                        ),
                        registers: InterruptRegisters::GicV3 {
                            distributor: 0xfa000000,
                            redistributor: 0xfa080000,
                            stride: 0x20000,
                        },
                        cores: 4,
                    }),
                )
                .unwrap();
            for core in 0..4 {
                board
                    .configure_aprofile(
                        core,
                        aprofile::Config {
                            clock: aprofile::generic_timer::Clock {
                                counter_hz: 1_000_000_000,
                                ticks_per_second: 1_000_000_000,
                            },
                            physical_irq: 30,
                            virtual_irq: 27,
                            pmu_hz: 1_000_000_000,
                            implementation: None,
                        },
                    )
                    .unwrap();
            }
            board
                .write_memory(0, base + 0x30000, &0xd503207fu32.to_le_bytes())
                .unwrap();
            board
                .write_memory(
                    0,
                    base + 0x31000,
                    &[0xd503201fu32, 0x17ffffff]
                        .into_iter()
                        .flat_map(u32::to_le_bytes)
                        .collect::<Vec<_>>(),
                )
                .unwrap();
            board.run_for_instructions(5000, 1000).unwrap();
            board.write_register(0, Register::Pc, base).unwrap();
            board.write_register(0, Register::X(0), base).unwrap();
            board.write_register(0, Register::X(1), 0x14000014).unwrap();
            board
                .write_memory(0, base, &0x14006000u32.to_le_bytes())
                .unwrap();
            board
                .write_memory(0, base + 0x50, &0xd2800042u32.to_le_bytes())
                .unwrap();
            board
                .write_memory(0, base + 0x54, &0xd503207fu32.to_le_bytes())
                .unwrap();
            let code = [
                0x91000463u32,
                0xb9000001,
                0xd5033f9f,
                0xd508751f,
                0xd5033f9f,
                0xd5033fdf,
                0xd61f0000,
            ];
            board
                .write_memory(
                    0,
                    base + 0x18000,
                    &code
                        .into_iter()
                        .flat_map(u32::to_le_bytes)
                        .collect::<Vec<_>>(),
                )
                .unwrap();
            board.run_for_instructions(64, 1000).unwrap();
            assert_eq!(
                board.read_register(0, Register::X(2)).unwrap(),
                2,
                "companion={companion}, pc={:#x}, x3={}",
                board.read_register(0, Register::Pc).unwrap(),
                board.read_register(0, Register::X(3)).unwrap()
            );
            assert_eq!(board.read_register(0, Register::X(3)).unwrap(), 1);
        }
    }
    #[test]
    fn el1_irq_saves_interrupted_state_without_counting_the_interrupted_instruction() {
        let board = board();
        let cpu = &*board.cpus[0];
        set(cpu, Register::Pstate, 5).unwrap();
        set(cpu, system(0xf088), 0x404).unwrap();
        set(cpu, system(0xe088), 0).unwrap();
        set(cpu, system(0xc600), 0x2000).unwrap();
        let mut state = board.state.borrow_mut();
        state.pins[0] = (true, false);
        assert!(fujimod_emulator_cpu::arm64::enter_interrupt(cpu, true, false).unwrap());
        assert_eq!(scalar(cpu, Register::Pc).unwrap(), 0x2280);
        assert_eq!(scalar(cpu, system(0xc201)).unwrap(), 0x1000);
        assert_eq!(scalar(cpu, system(0xc200)).unwrap(), 5);
        assert_eq!(scalar(cpu, Register::Pstate).unwrap(), 0x3c5);
        assert_eq!(state.instructions, [0]);
    }
}
