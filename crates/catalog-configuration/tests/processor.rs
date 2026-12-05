use fujimod_catalog_configuration::{ProcessorEmulation, RunInstructionRate};

fn emulation(id: &str) -> ProcessorEmulation {
    ProcessorEmulation::bundled(id).unwrap_or_else(|error| panic!("{id}: {error}"))
}

#[test]
fn every_processor_declares_its_emulation_choices() {
    assert_eq!(
        ProcessorEmulation::bundled_ids().collect::<Vec<_>>(),
        ["c5931", "exr2", "xp4", "xp5", "xpp"]
    );
    for id in ["exr2", "xp4", "xp5", "xpp"] {
        let choices = emulation(id);
        assert_eq!(choices.id, id);
        assert!(choices.cpu_model.starts_with("Cortex-"));
    }

    let c5931 = emulation("c5931");
    assert_eq!(c5931.id, "c5931");
    assert_eq!(c5931.cpu_model, "arm946e-s");
    assert_eq!(c5931.runtime_abi, "c5931-arm32-v1");
    assert_eq!(
        c5931.limits,
        [
            "ARM946-compatible execution is an unmeasured stand-in for the statically identified ARM926EJ-S core, not a silicon identity claim.",
            "Device windows and execution RAM remain owned by the shared C5931 assembly; physical installed DRAM capacity and reset release are not established.",
        ]
    );
    let tcm = c5931.tcm_capacities.unwrap();
    assert_eq!((tcm.instruction_bytes, tcm.data_bytes), (4096, 4096));
    assert!(tcm.basis.contains("Unmeasured"));
}

#[test]
fn processors_keep_the_choices_their_soc_profiles_held() {
    let exr2 = emulation("exr2");
    assert_eq!(exr2.cpu_model, "Cortex-R5F proxy for R4");
    assert_eq!(exr2.runtime_abi, "exr2-r5f-fixed-map-v1");
    assert_eq!(exr2.limits.len(), 1);
    assert!(exr2.limits[0].contains("EXR II register subset"));
    assert_eq!(exr2.discovery_mmio.len(), 2);
    assert_eq!(exr2.private_mmio.len(), 4);

    let xp4 = emulation("xp4");
    assert_eq!(xp4.cpu_model, "Cortex-A7");
    assert_eq!(xp4.runtime_abi, "armv7a-unicorn-v1");
    assert!(
        xp4.mmu
            .as_deref()
            .is_some_and(|mmu| mmu.contains("ARMv7-A"))
    );
    assert_eq!(xp4.engines, ["rust-unicorn-armv7a"]);
    assert_eq!(
        xp4.instructions_per_tick,
        Some(RunInstructionRate {
            numerator: 1,
            denominator: 1,
        })
    );
    assert_eq!(xp4.pmu_cycles_per_tick, Some(24));

    let xp5 = emulation("xp5");
    assert_eq!(xp5.cpu_model, "Cortex-A53");
    assert_eq!(xp5.runtime_abi, "armv8a-shared-v1");
    assert_eq!(xp5.engines, ["unicorn", "hypervisor"]);
    assert_eq!(
        xp5.instructions_per_tick,
        Some(RunInstructionRate {
            numerator: 1,
            denominator: 1,
        })
    );
    assert_eq!(xp5.board_ticks_per_second, Some(1_000_000_000));
    assert_eq!(xp5.limits.len(), 3);

    let xpp = emulation("xpp");
    assert_eq!(xpp.cpu_model, "Cortex-A7");
    assert_eq!(xpp.runtime_abi, "armv7a-unicorn-v1");
    assert!(xpp.limits.iter().any(|limit| limit.contains("Cortex-A7")));
}

#[test]
fn a_processor_without_a_document_is_refused() {
    let error = ProcessorEmulation::bundled("xp3").expect_err("unknown processor");
    assert!(error.contains("unsupported processor emulation"));
}

#[test]
fn tcm_hypothesis_requires_a_basis_and_zero_or_power_of_two_capacities() {
    for (instruction, data, basis, valid) in [
        (4096, 4096, "unmeasured compatibility input", true),
        (0, 0, "absent banks control", true),
        (8192, 4096, "capacity control", true),
        (3, 4096, "invalid size control", false),
        (4096, 3, "invalid size control", false),
        (4096, 4096, " ", false),
    ] {
        let mut choices = emulation("c5931");
        let tcm = choices.tcm_capacities.as_mut().unwrap();
        tcm.instruction_bytes = instruction;
        tcm.data_bytes = data;
        tcm.basis = basis.into();
        assert_eq!(choices.validate("c5931").is_ok(), valid);
    }
}
