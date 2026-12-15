//! Caller-selected Cortex-A53 core/cache identity and EL1 control registers.
//!
//! This is a bounded model for Exact AArch64 EL1 execution, not a complete
//! Cortex-A53 implementation. Backends must enforce that execution scope and
//! apply the modeled SCTLR to their actual memory and instruction execution.
//! Other feature registers, DC ZVA, cache timing and exclusives remain
//! backend responsibilities. No camera or program selects this model implicitly.
//! Big-endian execution and SCTLR.A/SA alignment checks are refused because the
//! supported backends cannot consistently implement them. EL0-only controls,
//! including SA0, remain inert while the required EL1 execution scope is enforced.
//!
//! Identity and cache fields follow Arm DDI 0500J, sections 4.3.1–4.3.2 and
//! 4.3.22–4.3.30. MIDR identifies r0p4, matching the pinned Unicorn model:
//! <https://documentation-service.arm.com/static/6040c321ee937942ba301626>.
//! CSSELR uses the architectural S3_2_C0_C0_0 encoding (the CRm entry in that
//! manual's table 4-63 is inconsistent with the architecture).

use serde::{Deserialize, Serialize};

pub const SCTLR_EL1: u16 = 0xc080;
pub const MIDR_EL1: u16 = 0xc000;
pub const MPIDR_EL1: u16 = 0xc005;
pub const CCSIDR_EL1: u16 = 0xc800;
pub const CLIDR_EL1: u16 = 0xc801;
pub const CSSELR_EL1: u16 = 0xd000;
pub const CTR_EL0: u16 = 0xd801;

const SCTLR_RES1: u64 = 0x30d0_0800;
const SCTLR_RES0: u64 = 0xffff_ffff_c822_2440;
const SCTLR_ENDIAN: u64 = (1 << 25) | (1 << 24);
const SCTLR_ALIGNMENT: u64 = (1 << 1) | (1 << 3);
const MPIDR_RES1: u64 = 1 << 31;
// A53 supports caller-defined Aff2/Aff1 and cores 0..3 in Aff0.
// Aff3, U, MT and all other fields are zero for this bounded model.
const MPIDR_SUPPORTED: u64 = MPIDR_RES1 | 0x00ff_ff03;

/// One cache's declared geometry, in bytes, sets and ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheGeometry {
    pub line_bytes: u16,
    pub sets: u32,
    pub ways: u16,
}

impl CacheGeometry {
    fn validate(self, name: &str, ways: u16, min: u64, max: u64) -> Result<(), String> {
        let bytes = u64::from(self.line_bytes) * u64::from(self.sets) * u64::from(self.ways);
        if self.line_bytes != 64
            || self.ways != ways
            || !self.sets.is_power_of_two()
            || !(min..=max).contains(&bytes)
        {
            return Err(format!(
                "invalid Cortex-A53 {name} geometry: expected 64-byte lines, {ways} ways and a power-of-two size in {min}..={max} bytes"
            ));
        }
        Ok(())
    }

    fn ccsidr(self, instruction: bool) -> u64 {
        let policy = if instruction {
            0x2000_0000
        } else {
            0x7000_0000
        };
        policy | (u64::from(self.sets - 1) << 13) | (u64::from(self.ways - 1) << 3) | 2
    }
}

/// Explicit virtual geometry; this does not assert a physical camera's caches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub l1_data: CacheGeometry,
    pub l1_instruction: CacheGeometry,
    pub l2: CacheGeometry,
}

impl Config {
    /// A reference configuration also used by the Unicorn Cortex-A53 model:
    /// 32 KiB L1D, 32 KiB L1I and 1 MiB unified L2, with 64-byte lines.
    pub const fn reference() -> Self {
        Self {
            l1_data: CacheGeometry {
                line_bytes: 64,
                sets: 128,
                ways: 4,
            },
            l1_instruction: CacheGeometry {
                line_bytes: 64,
                sets: 256,
                ways: 2,
            },
            l2: CacheGeometry {
                line_bytes: 64,
                sets: 1024,
                ways: 16,
            },
        }
    }

    pub fn validate(self) -> Result<(), String> {
        self.l1_data.validate("L1 data", 4, 8 * 1024, 64 * 1024)?;
        self.l1_instruction
            .validate("L1 instruction", 2, 8 * 1024, 64 * 1024)?;
        self.l2.validate("L2", 16, 128 * 1024, 2 * 1024 * 1024)
    }
}

/// Architectural state shared by instruction execution and debugger access.
/// Deserialized state must pass [`State::validate`] before it is installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    config: Config,
    selector: u8,
    sctlr: u64,
    mpidr: u64,
}

impl State {
    /// Adopt caller-supplied initial control bits, canonicalizing reserved bits.
    /// The cache selector starts at L1 data for both execution backends.
    pub fn new(config: Config, sctlr: u64) -> Result<Self, String> {
        Self::with_affinity(config, sctlr, 0)
    }

    /// Preserve the caller-configured native core/cluster affinity, supplying
    /// A53's architectural RES1 bit. Unsupported topology flags are refused.
    pub fn with_affinity(config: Config, sctlr: u64, mpidr: u64) -> Result<Self, String> {
        config.validate()?;
        if mpidr & !MPIDR_SUPPORTED != 0 {
            return Err("Cortex-A53 model has unsupported MPIDR affinity or flags".into());
        }
        Ok(Self {
            config,
            selector: 0,
            sctlr: Self::canonical_sctlr(sctlr)?,
            mpidr: mpidr | MPIDR_RES1,
        })
    }

    pub fn config(&self) -> Config {
        self.config
    }

    pub fn sctlr(&self) -> u64 {
        self.sctlr
    }

    /// Immutable model input used to reject checkpoints from another core.
    pub fn mpidr(&self) -> u64 {
        self.mpidr
    }

    /// Validate an imported checkpoint without repairing its contents.
    pub fn validate(&self) -> Result<(), String> {
        self.config.validate()?;
        if self.mpidr & !MPIDR_SUPPORTED != 0 || self.mpidr & MPIDR_RES1 == 0 {
            return Err("Cortex-A53 checkpoint has noncanonical MPIDR affinity".into());
        }
        if self.selector > 2 {
            return Err("Cortex-A53 checkpoint selects an unsupported cache".into());
        }
        if Self::canonical_sctlr(self.sctlr)? != self.sctlr {
            return Err("Cortex-A53 checkpoint has noncanonical SCTLR reserved bits".into());
        }
        Ok(())
    }

    pub const fn register(encoding: u16) -> bool {
        matches!(
            encoding,
            MIDR_EL1 | MPIDR_EL1 | SCTLR_EL1 | CCSIDR_EL1 | CLIDR_EL1 | CSSELR_EL1 | CTR_EL0
        )
    }

    fn canonical_sctlr(value: u64) -> Result<u64, String> {
        if value & SCTLR_ENDIAN != 0 {
            return Err(
                "Cortex-A53 cache/control model does not support big-endian execution".into(),
            );
        }
        if value & SCTLR_ALIGNMENT != 0 {
            return Err(
                "Cortex-A53 cache/control model does not support SCTLR.A/SA alignment checks"
                    .into(),
            );
        }
        Ok((value & !SCTLR_RES0) | SCTLR_RES1)
    }

    /// Read (`None`) or write (`Some`) a modeled system register.
    ///
    /// Unhandled encodings return `None`. Reads have no side effects, and a
    /// refused write leaves state intact. Backends check execution privilege
    /// before guest accesses; debugger accesses use the same register state.
    pub fn access(&mut self, encoding: u16, value: Option<u64>) -> Result<Option<u64>, String> {
        if !Self::register(encoding) {
            return Ok(None);
        }
        if let Some(value) = value {
            match encoding {
                SCTLR_EL1 => self.sctlr = Self::canonical_sctlr(value)?,
                CSSELR_EL1 => {
                    let selector = (value & 0xf) as u8;
                    if selector > 2 {
                        return Err(format!(
                            "Cortex-A53 cache selector {selector} is unsupported"
                        ));
                    }
                    self.selector = selector;
                }
                _ => {
                    return Err(format!(
                        "Cortex-A53 system register {encoding:#06x} is read-only"
                    ));
                }
            }
        }
        Ok(Some(match encoding {
            MIDR_EL1 => 0x410f_d034,
            MPIDR_EL1 => self.mpidr,
            SCTLR_EL1 => self.sctlr,
            CSSELR_EL1 => u64::from(self.selector),
            CLIDR_EL1 => 0x0a20_0023,
            CTR_EL0 => 0x8444_8004,
            CCSIDR_EL1 => match self.selector {
                0 => self.config.l1_data.ccsidr(false),
                1 => self.config.l1_instruction.ccsidr(true),
                2 => self.config.l2.ccsidr(false),
                _ => return Err("Cortex-A53 state selects an unsupported cache".into()),
            },
            _ => unreachable!("register checked above"),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_preserves_cluster_affinity_and_refuses_unsupported_topologies() {
        for affinity in [0, 3, 0x00ab_cd02, 0x80ab_cd02] {
            let mut state = State::with_affinity(Config::reference(), 0, affinity).unwrap();
            assert_eq!(state.access(MIDR_EL1, None).unwrap(), Some(0x410f_d034));
            assert_eq!(
                state.access(MPIDR_EL1, None).unwrap(),
                Some(affinity | MPIDR_RES1)
            );
            let before = state.clone();
            for register in [MIDR_EL1, MPIDR_EL1] {
                assert!(state.access(register, Some(0)).is_err());
                assert_eq!(state, before);
            }
            let encoded = serde_json::to_vec(&state).unwrap();
            let restored: State = serde_json::from_slice(&encoded).unwrap();
            restored.validate().unwrap();
            assert_eq!(restored, state);
        }
        for bad in [4, 1 << 24, 1 << 25, 1 << 30, 1 << 32, 1 << 40] {
            assert!(State::with_affinity(Config::reference(), 0, bad).is_err());
            let mut encoded =
                serde_json::to_value(State::new(Config::reference(), 0).unwrap()).unwrap();
            encoded["mpidr"] = (bad | MPIDR_RES1).into();
            assert!(
                serde_json::from_value::<State>(encoded)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
        let mut encoded =
            serde_json::to_value(State::new(Config::reference(), 0).unwrap()).unwrap();
        encoded["mpidr"] = 0.into();
        assert!(
            serde_json::from_value::<State>(encoded)
                .unwrap()
                .validate()
                .is_err()
        );
    }

    #[test]
    fn reference_cache_registers_match_arm_geometry() {
        let mut state = State::new(Config::reference(), 0).unwrap();
        assert_eq!(state.access(CLIDR_EL1, None).unwrap(), Some(0x0a20_0023));
        assert_eq!(state.access(CTR_EL0, None).unwrap(), Some(0x8444_8004));
        for (selector, expected) in [(0, 0x700f_e01a), (1, 0x201f_e00a), (2, 0x707f_e07a)] {
            state.access(CSSELR_EL1, Some(selector)).unwrap();
            let before = state.clone();
            assert_eq!(state.access(CCSIDR_EL1, None).unwrap(), Some(expected));
            assert_eq!(state, before, "inspection must not mutate model state");
        }
    }

    #[test]
    fn caller_geometry_and_per_cpu_selectors_are_independent() {
        let mut config = Config::reference();
        config.l1_data.sets = 32;
        config.l1_instruction.sets = 512;
        config.l2.sets = 2048;
        let mut first = State::new(config, 0).unwrap();
        let mut second = State::new(Config::reference(), 0).unwrap();
        for (selector, expected) in [(0, 0x7003_e01a), (1, 0x203f_e00a), (2, 0x70ff_e07a)] {
            first.access(CSSELR_EL1, Some(selector)).unwrap();
            assert_eq!(first.access(CCSIDR_EL1, None).unwrap(), Some(expected));
            assert_eq!(second.access(CSSELR_EL1, None).unwrap(), Some(0));
        }
    }

    #[test]
    fn invalid_geometry_is_refused() {
        for geometry in [
            CacheGeometry {
                line_bytes: 32,
                sets: 128,
                ways: 4,
            },
            CacheGeometry {
                line_bytes: 64,
                sets: 0,
                ways: 4,
            },
            CacheGeometry {
                line_bytes: 64,
                sets: 127,
                ways: 4,
            },
            CacheGeometry {
                line_bytes: 64,
                sets: 128,
                ways: 8,
            },
            CacheGeometry {
                line_bytes: 64,
                sets: u32::MAX,
                ways: 4,
            },
        ] {
            let config = Config {
                l1_data: geometry,
                ..Config::reference()
            };
            assert!(State::new(config, 0).is_err());
        }
    }

    #[test]
    fn refused_writes_are_atomic_and_selector_res0_bits_are_ignored() {
        let mut state = State::new(Config::reference(), 0).unwrap();
        state
            .access(CSSELR_EL1, Some(0xffff_ffff_ffff_fff2))
            .unwrap();
        assert_eq!(state.access(CSSELR_EL1, None).unwrap(), Some(2));
        for (register, value) in [
            (CSSELR_EL1, 3),
            (CSSELR_EL1, 4),
            (CLIDR_EL1, 0),
            (CTR_EL0, 0),
            (CCSIDR_EL1, 0),
            (SCTLR_EL1, 1 << 25),
            (SCTLR_EL1, 1 << 24),
        ] {
            let before = state.clone();
            assert!(state.access(register, Some(value)).is_err());
            assert_eq!(state, before);
        }
    }

    #[test]
    fn sctlr_retains_controls_and_normalizes_reserved_bits() {
        let mut state = State::new(Config::reference(), 0).unwrap();
        assert_eq!(state.sctlr(), SCTLR_RES1);
        let controls = (1 << 0) | (1 << 2) | (1 << 4) | (1 << 7) | (1 << 8) | (1 << 12) | (1 << 19);
        state
            .access(SCTLR_EL1, Some(controls | SCTLR_RES0))
            .unwrap();
        assert_eq!(
            state.access(SCTLR_EL1, None).unwrap(),
            Some(controls | SCTLR_RES1)
        );
        state.access(SCTLR_EL1, Some(0)).unwrap();
        assert_eq!(state.sctlr(), SCTLR_RES1);
        assert!(State::new(Config::reference(), SCTLR_ENDIAN).is_err());
    }

    #[test]
    fn unsupported_alignment_controls_are_refused_at_every_state_entry() {
        let mut state = State::new(Config::reference(), 0).unwrap();
        for controls in [1 << 1, 1 << 3, SCTLR_ALIGNMENT] {
            assert!(State::new(Config::reference(), controls).is_err());
            let before = state.clone();
            assert!(state.access(SCTLR_EL1, Some(controls)).is_err());
            assert_eq!(state, before, "refused writes must leave controls intact");
            let mut malformed = serde_json::to_value(&state).unwrap();
            malformed["sctlr"] = (SCTLR_RES1 | controls).into();
            let restored: State = serde_json::from_value(malformed).unwrap();
            assert!(restored.validate().is_err());
        }
    }

    #[test]
    fn checkpoints_preserve_model_and_reject_noncanonical_state() {
        let mut state = State::new(Config::reference(), 0x180).unwrap();
        state.access(CSSELR_EL1, Some(2)).unwrap();
        let bytes = serde_json::to_vec(&state).unwrap();
        let restored: State = serde_json::from_slice(&bytes).unwrap();
        restored.validate().unwrap();
        assert_eq!(state, restored);
        for (field, value) in [
            ("selector", 3),
            ("sctlr", 0),
            ("sctlr", SCTLR_RES1 | SCTLR_RES0),
        ] {
            let mut malformed = serde_json::to_value(&state).unwrap();
            malformed[field] = value.into();
            let restored: State = serde_json::from_value(malformed).unwrap();
            assert!(restored.validate().is_err());
        }
        let mut malformed = serde_json::to_value(&state).unwrap();
        malformed["config"]["l2"]["sets"] = 0.into();
        let restored: State = serde_json::from_value(malformed).unwrap();
        assert!(restored.validate().is_err());
    }

    #[test]
    fn only_explicitly_modeled_registers_are_claimed() {
        let mut state = State::new(Config::reference(), 0).unwrap();
        for register in [
            MIDR_EL1, MPIDR_EL1, SCTLR_EL1, CCSIDR_EL1, CLIDR_EL1, CSSELR_EL1, CTR_EL0,
        ] {
            assert!(State::register(register));
        }
        // Feature IDs, DCZID and the incorrect CSSELR CRm=1 are not modeled.
        for register in [0xc020, 0xd807, 0xd008] {
            assert!(!State::register(register));
            assert_eq!(state.access(register, None).unwrap(), None);
            assert_eq!(state.access(register, Some(0)).unwrap(), None);
        }
        assert_eq!(
            crate::arm64::system_register("CSSELR_EL1")
                .unwrap()
                .encoding()
                .unwrap(),
            CSSELR_EL1
        );
    }
}
