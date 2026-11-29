//! One engine call for several scalar registers reads what single reads do.
use crate::test_support;
use fujimod_emulator_cpu::{Cpu, Model, Register, arm};

fn single(cpu: &dyn Cpu, register: Register) -> u64 {
    let mut bytes = [0; 8];
    assert_eq!(cpu.read_register(register, &mut bytes).unwrap(), 4);
    u64::from_le_bytes(bytes)
}

#[test]
fn batched_scalar_reads_match_single_register_reads() {
    for model in [Model::CortexA7, Model::CortexR5F] {
        let cpu = test_support::library().open(model, 1 << 20).unwrap();
        cpu.write_register(Register::Pc, &0x1234u32.to_le_bytes())
            .unwrap();
        cpu.write_register(arm::CORE[3], &0xdead_beefu32.to_le_bytes())
            .unwrap();
        let registers = [Register::Pc, Register::Pstate, arm::CORE[3]];
        let mut values = [0; 3];
        cpu.read_scalars(&registers, &mut values).unwrap();
        assert_eq!(values, registers.map(|register| single(&cpu, register)));
        assert_eq!(values[0], 0x1234);
        assert_eq!(values[2], 0xdead_beef);
        assert!(cpu.read_scalars(&registers, &mut [0; 2]).is_err());
    }
}
