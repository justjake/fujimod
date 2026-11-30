//! CPU-independent construction of physical device graphs.
use crate::Device;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceWindow {
    pub base: u64,
    pub size: u64,
    pub kind: String,
    /// Device domain serving this window, when the catalog assigns one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default)]
    pub options: toml::Table,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub base: u64,
    pub size: u64,
}
/// A named MMIO window that needs a hardware clock before it will answer.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ClockGate {
    pub block: String,
    pub mapping: Mapping,
    pub stall: bool,
}
pub struct Node {
    pub mappings: Vec<Mapping>,
    pub device: Box<dyn Device>,
    pub native_dependencies: Vec<usize>,
    /// The other nodes whose changes alone, besides this node's own, can
    /// change its `next_deadline`, when the board declares them (see
    /// [`DeviceGraph::deadline_inputs`]).
    pub deadline_inputs: Option<Vec<usize>>,
    /// Device domain served by another bus, when the design assigns one.
    pub domain: Option<String>,
    pub clock_gates: Vec<ClockGate>,
}
#[derive(Default)]
pub struct DeviceGraph {
    pub nodes: Vec<Node>,
}
impl DeviceGraph {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn register(
        &mut self,
        base: u64,
        size: u64,
        device: Box<dyn Device>,
    ) -> Result<usize, String> {
        self.register_windows(vec![Mapping { base, size }], device)
    }
    pub fn register_windows(
        &mut self,
        mappings: Vec<Mapping>,
        device: Box<dyn Device>,
    ) -> Result<usize, String> {
        validate_mappings(&mappings, self.nodes.iter().flat_map(|n| &n.mappings))?;
        Ok(self.insert(mappings, device))
    }
    pub fn attach(&mut self, device: Box<dyn Device>) -> usize {
        self.insert(vec![], device)
    }
    fn insert(&mut self, mappings: Vec<Mapping>, device: Box<dyn Device>) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node {
            mappings,
            device,
            native_dependencies: vec![],
            deadline_inputs: None,
            domain: None,
            clock_gates: vec![],
        });
        id
    }
    /// Put every node whose mappings fall inside `base..base+size` in `domain`.
    ///
    /// A block may register several devices from one window, such as the DMA
    /// channel pairs of its bank range; they all follow the window's domain.
    pub fn assign_domain(&mut self, base: u64, size: u64, domain: &str) -> Result<(), String> {
        let end = base
            .checked_add(size)
            .filter(|_| size != 0)
            .ok_or("invalid device domain range")?;
        let mut assigned = 0;
        for node in &mut self.nodes {
            if node
                .mappings
                .iter()
                .any(|mapping| mapping.base >= base && mapping.base + mapping.size <= end)
            {
                node.domain = Some(domain.to_owned());
                assigned += 1;
            }
        }
        if assigned == 0 {
            return Err(format!("no device in domain range {base:#x}..{end:#x}"));
        }
        Ok(())
    }
    pub fn at(&self, address: u64) -> Result<usize, String> {
        self.nodes
            .iter()
            .position(|n| {
                n.mappings
                    .iter()
                    .any(|m| address >= m.base && address < m.base + m.size)
            })
            .ok_or_else(|| format!("no device at {address:#x}"))
    }
    pub fn gate_mmio(&mut self, device: usize, gate: ClockGate) -> Result<(), String> {
        let node = self.nodes.get_mut(device).ok_or("no clock-gated device")?;
        if !node.mappings.contains(&gate.mapping)
            || node
                .clock_gates
                .iter()
                .any(|other| other.mapping == gate.mapping)
        {
            return Err(format!("invalid clock-gated window for {}", gate.block));
        }
        node.clock_gates.push(gate);
        Ok(())
    }

    pub fn depend_on(&mut self, device: usize, sources: Vec<usize>) -> Result<(), String> {
        if device >= self.nodes.len()
            || sources
                .iter()
                .any(|&s| s >= self.nodes.len() || s == device)
            || sources.iter().copied().collect::<BTreeSet<_>>().len() != sources.len()
        {
            return Err("invalid native device dependencies".into());
        }
        self.nodes[device].native_dependencies = sources;
        Ok(())
    }
    /// Declare that `device`'s `next_deadline` reads only state that its own
    /// callbacks and those of `sources` change, and that an absent or future
    /// deadline stays the same as the clock advances toward it. A bus may
    /// then reuse the deadline it last asked for until one of them changes.
    /// State another model, the host or the CPU can change in other ways
    /// (shared memory, pins, inputs set outside the bus) rules this out.
    pub fn deadline_inputs(&mut self, device: usize, sources: Vec<usize>) -> Result<(), String> {
        if device >= self.nodes.len()
            || sources
                .iter()
                .any(|&s| s >= self.nodes.len() || s == device)
            || sources.iter().copied().collect::<BTreeSet<_>>().len() != sources.len()
        {
            return Err("invalid device deadline inputs".into());
        }
        self.nodes[device].deadline_inputs = Some(sources);
        Ok(())
    }
}

/// Validate a whole node before adding any of its windows to a graph or bus.
pub fn validate_mappings<'a>(
    mappings: &[Mapping],
    existing: impl Iterator<Item = &'a Mapping> + Clone,
) -> Result<(), String> {
    for (index, m) in mappings.iter().enumerate() {
        let end = m
            .base
            .checked_add(m.size)
            .filter(|_| m.size != 0)
            .ok_or("invalid physical device range")?;
        let overlaps = |p: &Mapping| m.base < p.base + p.size && p.base < end;
        if existing.clone().any(overlaps) || mappings[..index].iter().any(overlaps) {
            return Err(format!(
                "overlapping physical device range {:#x}..{end:#x}",
                m.base
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn registers(base: u64) -> Box<dyn Device> {
        Box::new(crate::keyed_io::KeyedIoGroup::new(base))
    }
    #[test]
    fn physical_graph_rejects_ambiguous_ranges_and_invalid_dependency_edges() {
        let mut graph = DeviceGraph::new();
        let source = graph.attach(registers(0));
        let first = graph.register(0x1000, 0x100, registers(0x1000)).unwrap();
        let second = graph.register(0x1100, 0x100, registers(0x1100)).unwrap();
        assert!(graph.register(0x10ff, 2, registers(0x10ff)).is_err());
        assert!(graph.register(0, u64::MAX, registers(0)).is_err());
        assert!(graph.register(u64::MAX, 1, registers(0)).is_err());
        assert!(graph.register(0, 0, registers(0)).is_err());
        assert_eq!(graph.at(0x10ff).unwrap(), first);
        assert_eq!(graph.at(0x1100).unwrap(), second);
        assert!(graph.at(0).is_err());
        assert!(graph.depend_on(first, vec![first]).is_err());
        assert!(graph.depend_on(first, vec![source, source]).is_err());
        assert!(graph.depend_on(first, vec![3]).is_err());
        graph.depend_on(first, vec![source, second]).unwrap();
        assert!(graph.nodes[source].mappings.is_empty());
        assert_eq!(graph.nodes[first].native_dependencies, vec![source, second]);
        assert!(graph.deadline_inputs(first, vec![first]).is_err());
        assert!(graph.deadline_inputs(first, vec![second, second]).is_err());
        assert!(graph.deadline_inputs(first, vec![3]).is_err());
        assert_eq!(graph.nodes[first].deadline_inputs, None);
        graph.deadline_inputs(first, vec![second]).unwrap();
        assert_eq!(graph.nodes[first].deadline_inputs, Some(vec![second]));
        graph.assign_domain(0x1100, 0x100, "m4").unwrap();
        assert_eq!(graph.nodes[first].domain, None);
        assert_eq!(graph.nodes[second].domain.as_deref(), Some("m4"));
        assert!(graph.assign_domain(0x2000, 0x100, "m4").is_err());
    }
    #[test]
    fn multiple_windows_keep_one_owner_and_validate_atomically() {
        let mut graph = DeviceGraph::new();
        let id = graph
            .register_windows(
                vec![
                    Mapping {
                        base: 0x1000,
                        size: 4,
                    },
                    Mapping {
                        base: 0x1010,
                        size: 4,
                    },
                    Mapping {
                        base: 0x5000,
                        size: 4,
                    },
                ],
                registers(0),
            )
            .unwrap();
        for address in [0x1000, 0x1013, 0x5000] {
            assert_eq!(graph.at(address).unwrap(), id);
        }
        assert!(graph.at(0x1004).is_err());
        assert!(
            graph
                .register_windows(
                    vec![
                        Mapping {
                            base: 0x9000,
                            size: 4
                        },
                        Mapping {
                            base: 0x1000,
                            size: 4
                        },
                    ],
                    registers(0)
                )
                .is_err()
        );
        assert_eq!(graph.nodes.len(), 1);
        assert!(graph.at(0x9000).is_err());
        assert!(
            graph
                .register_windows(
                    vec![
                        Mapping {
                            base: 0x9000,
                            size: 8
                        },
                        Mapping {
                            base: 0x9004,
                            size: 4
                        },
                    ],
                    registers(0)
                )
                .is_err()
        );
        assert_eq!(graph.nodes.len(), 1);
    }
}
