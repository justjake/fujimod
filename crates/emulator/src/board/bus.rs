//! Common device dispatch, discovery ledger and causal wakeups.
use fujimod_emulator_devices::bus::{FastReadValue, FastReadWord, HostRequest};
use fujimod_emulator_devices::graph::{ClockGate, Mapping, Node, validate_mappings};
use fujimod_emulator_devices::{Cx, Device, Host};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
mod checkpoint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    Strict,
    Discovery,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Discovery => "discovery",
        }
    }
}
enum Publication {
    Generation(u64),
    State(Value),
}
/// A declared node's deadline as last asked, with the change stamp and the
/// tick it was asked at.
#[derive(Clone, Copy)]
struct Asked {
    stamp: u64,
    at: u64,
    deadline: Option<u64>,
}
/// Host-only: the deadlines of nodes whose board declares what alone can
/// change them (`DeviceGraph::deadline_inputs`). Each change to a node
/// stamps it; a node's last answer holds while none of its inputs (itself
/// included) changed after it was asked and the clock has not reached it.
///
/// When the bus's owner keeps the deadlines the refresh reports
/// (`owner_keeps_deadlines`), a declared node is steady while its last
/// answer holds, lies in the future and is the deadline its owner has. A wake
/// pass need not ask a steady node, and a refresh would report it unchanged.
struct KnownDeadlines {
    inputs: Vec<Option<Box<[usize]>>>,
    /// The declared nodes whose inputs include each node.
    observers: Vec<Vec<usize>>,
    changes: Vec<u64>,
    clock: u64,
    asked: Vec<Option<Asked>>,
    owner_keeps: bool,
    steady: Vec<bool>,
    /// Counts the calls that may have ended a node's steadiness.
    ended: u64,
    /// No steady answer is at or before this tick.
    steady_until: u64,
    /// No steady answer was asked after this tick.
    steady_since: u64,
}
impl Default for KnownDeadlines {
    fn default() -> Self {
        Self {
            inputs: vec![],
            observers: vec![],
            changes: vec![],
            clock: 0,
            asked: vec![],
            owner_keeps: false,
            steady: vec![],
            ended: 0,
            steady_until: u64::MAX,
            steady_since: 0,
        }
    }
}
impl KnownDeadlines {
    fn push(&mut self) {
        self.inputs.push(None);
        self.observers.push(vec![]);
        self.changes.push(0);
        self.asked.push(None);
        self.steady.push(false);
    }
    #[inline]
    fn changed(&mut self, id: usize) {
        self.clock += 1;
        self.changes[id] = self.clock;
        self.ended += 1;
        for &observer in &self.observers[id] {
            self.steady[observer] = false;
        }
    }
    fn forget(&mut self) {
        self.asked.fill(None);
        self.ended += 1;
        self.steady.fill(false);
        self.steady_until = u64::MAX;
        self.steady_since = 0;
    }
    /// Whether every steady node's answer holds at `now`. A node whose
    /// answer the clock has reached is steady no longer.
    fn steady_holds(&mut self, now: u64) -> bool {
        if !self.owner_keeps || self.steady_since > now {
            return false;
        }
        if self.steady_until <= now {
            self.ended += 1;
            self.steady_until = u64::MAX;
            for id in 0..self.steady.len() {
                if !self.steady[id] {
                    continue;
                }
                match self.asked[id].and_then(|asked| asked.deadline) {
                    Some(at) if at <= now => self.steady[id] = false,
                    Some(at) => self.steady_until = self.steady_until.min(at),
                    None => (),
                }
            }
        }
        true
    }
    /// The owner now has `deadline` for `id`, which the refresh asked or
    /// reused at `now`: the node is steady if that is its current answer.
    fn keep(&mut self, id: usize, now: u64, deadline: Option<u64>) {
        if !self.owner_keeps {
            return;
        }
        let (Some(inputs), Some(asked)) = (&self.inputs[id], self.asked[id]) else {
            return;
        };
        self.steady[id] = asked.deadline == deadline
            && asked.at <= now
            && deadline.is_none_or(|at| at > now)
            && inputs
                .iter()
                .all(|&input| self.changes[input] <= asked.stamp);
        if !self.steady[id] {
            return;
        }
        self.steady_until = self.steady_until.min(deadline.unwrap_or(u64::MAX));
        self.steady_since = self.steady_since.max(asked.at);
    }
    #[inline]
    fn next(&mut self, device: &dyn Device, id: usize, now: u64) -> Option<u64> {
        let Some(inputs) = &self.inputs[id] else {
            return device.next_deadline(now);
        };
        if let Some(asked) = self.asked[id]
            && asked.at <= now
            && asked.deadline.is_none_or(|at| at > now)
            && inputs
                .iter()
                .all(|&input| self.changes[input] <= asked.stamp)
        {
            return asked.deadline;
        }
        let deadline = device.next_deadline(now);
        // A new answer is steady only once the owner keeps it (`keep`).
        self.ended += 1;
        self.steady[id] = false;
        self.asked[id] = Some(Asked {
            stamp: self.clock,
            at: now,
            deadline,
        });
        deadline
    }
}
struct Window {
    mappings: Vec<Mapping>,
    #[cfg(target_os = "emscripten")]
    device: Box<dyn Device>,
    #[cfg(not(target_os = "emscripten"))]
    device: super::parallel_bus::DeviceSlot,
    access_cost: super::run_report::AccessCost,
    native_dependencies: Vec<usize>,
    clock_gates: Vec<ClockGate>,
}
impl Window {
    fn clock_gate(&self, address: u64) -> Option<&ClockGate> {
        self.clock_gates.iter().find(|gate| {
            (gate.mapping.base..gate.mapping.base + gate.mapping.size).contains(&address)
        })
    }
}

const UNCLOCKED_MMIO: &str = "unclocked-mmio";

/// One device's complete typed state and its bus wiring.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceState {
    pub kind: String,
    pub mappings: Vec<Mapping>,
    pub native_dependencies: Vec<usize>,
    pub clock_gates: Vec<ClockGate>,
    pub checkpoint: fujimod_emulator_devices::checkpoint::Checkpoint,
}

/// Complete future-affecting bus state, excluding host-only visit stamps.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub mode: Mode,
    pub unmodeled: Value,
    pub discovery_shadow: Value,
    pub continue_refusals: bool,
    pub frontier: Value,
    pub skipped_deadlines: BTreeMap<usize, u64>,
    pub touched: Vec<usize>,
    pub dirty: Vec<bool>,
    pub wake_queue: Vec<usize>,
    pub devices: Vec<DeviceState>,
}
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Site {
    pub address: Option<u64>,
    pub pc: u64,
    pub kind: Cow<'static, str>,
    pub device: Option<usize>,
    pub phase: Cow<'static, str>,
    pub cpu: Option<usize>,
    pub size: Option<u8>,
    pub write: Option<bool>,
    pub value: Option<u64>,
    pub message: String,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Unknown {
    first: usize,
    count: u64,
    tick: u64,
    pcs: Vec<u64>,
    model: Option<Cow<'static, str>>,
    reads: u64,
    writes: u64,
    sizes: BTreeSet<u8>,
    cpus: BTreeSet<usize>,
    values: BTreeSet<u64>,
    values_omitted: u64,
    reasons: BTreeSet<String>,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transaction {
    pub cpu: usize,
    pub pc: u64,
    pub address: u64,
    pub size: u8,
    pub operation: Cow<'static, str>,
    pub value: u64,
    pub accepted: bool,
    pub tick: u64,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TransactionRange {
    begin: u64,
    end: u64,
}

#[derive(serde::Serialize)]
pub struct TransactionBatch {
    pub transactions: Vec<Transaction>,
    pub omitted: u64,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Transactions {
    limit: usize,
    rows: Vec<Transaction>,
    omitted: u64,
    ranges: Option<Vec<TransactionRange>>,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct ProjectedRead {
    pub value: u64,
    pub device: usize,
    pub valid_before: u64,
    pub model_validity: Option<fujimod_emulator_devices::bus::ReadValidity>,
}

pub struct Bus {
    transactions: Option<Transactions>,
    /// The owner's passive watch over the devices on this bus. Shared rather
    /// than thread-affine so a domain bus can move with its devices to the
    /// processor thread that services them.
    continuation: Option<std::sync::Arc<std::sync::Mutex<super::continuation::Stops>>>,
    windows: Vec<Window>,
    measure_accesses: bool,
    /// Offset into the profiler's device names for this graph bus.
    perf_offset: usize,
    // Sparse 1 MiB groups of 4 KiB pages. Several independent register blocks
    // can occupy one page; only that page's candidates participate in dispatch.
    pages: BTreeMap<u64, Box<[Vec<usize>; 256]>>,
    dependents: Vec<Vec<usize>>,
    mode: Mode,
    // CPU discovery is a construction policy. A later MMIO-only transition
    // must never relax architectural register handling or allow callee stubs.
    pub(super) cpu_discovery: bool,
    continue_refusals: bool,
    // One ledger for unsupported accesses and deliberately skipped refusals.
    unknown: BTreeMap<Site, Unknown>,
    pending_pcs: Vec<Site>,
    skipped_deadlines: BTreeMap<usize, u64>,
    // Discovery state belongs to the framework, never to a device or RAM.
    shadow: BTreeMap<u64, u8>,
    touched: Vec<usize>,
    dirty: Vec<bool>,
    wake_queue: Vec<usize>,
    visited: Vec<u64>,
    wake_generation: u64,
    // Host-only: the deadline each dependent had when the latest wake pass
    // checked it, stamped with that pass's generation, and the pass and tick
    // whose checks still hold. A pass holds while it advanced no device and
    // no device changed after it, so the refresh that follows reuses these
    // values instead of asking every touched model again.
    pass_deadlines: Vec<(u64, Option<u64>)>,
    pass: Option<(u64, u64)>,
    known: KnownDeadlines,
    // Host-only: a quiet wake pass (its source, and `KnownDeadlines::ended`
    // when it finished) whose marks are not in `touched` and `dirty` yet. It
    // marked every dependent it visited, in their order; `marks` and
    // `mark_deferred` add them. Of those, it asked only `deferred_asked`.
    deferred: Option<(usize, u64)>,
    deferred_asked: Vec<usize>,
    /// Devices whose change also wakes a dependent on another bus.
    external_sources: BTreeSet<usize>,
    external_wakes: BTreeSet<usize>,
    /// Devices told about guest accesses to the interrupt controller.
    interrupt_observers: Vec<usize>,
}

/// The shared bus and the buses of the device domains the graph selects.
///
/// A domain bus owns only its own devices and keeps the local ids its devices
/// use for native dependencies. Links to devices in another bus become
/// cross-domain links at the domain service boundary.
pub struct GraphBuses {
    pub shared: Bus,
    pub domains: BTreeMap<String, Bus>,
    /// Global device id to the bus and local id that owns it.
    pub slots: Vec<DeviceSlot>,
    /// Native dependencies whose source and dependent live on different buses.
    pub links: Vec<BusLink>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceSlot {
    /// `None` selects the shared bus; a name selects that domain bus.
    pub domain: Option<String>,
    pub device: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusLink {
    pub source: DeviceSlot,
    pub dependent: DeviceSlot,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Checkpoint {
    #[serde(skip)]
    devices: Vec<fujimod_emulator_devices::checkpoint::Checkpoint>,
    windows: Vec<(Vec<Mapping>, Vec<usize>)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    clock_gates: BTreeMap<usize, Vec<ClockGate>>,
    mode: Mode,
    continue_refusals: bool,
    transactions: Option<Transactions>,
    unknown: BTreeMap<Site, Unknown>,
    shadow: BTreeMap<u64, u8>,
    skipped_deadlines: BTreeMap<usize, u64>,
    touched: Vec<usize>,
    dirty: Vec<bool>,
    wake_queue: Vec<usize>,
    visited: Vec<u64>,
    wake_generation: u64,
}
impl Checkpoint {
    pub(super) fn encoded_bytes(&self) -> usize {
        self.devices
            .iter()
            .map(fujimod_emulator_devices::checkpoint::Checkpoint::bytes)
            .sum()
    }
}
impl Bus {
    pub(super) fn checkpoint(&self, previous: Option<&Checkpoint>) -> Result<Checkpoint, String> {
        if !self.pending_pcs.is_empty() {
            return Err("keyframe requires completed discovery PC recording".into());
        }
        let mut devices = Vec::with_capacity(self.windows.len());
        let (touched, dirty) = self.marks();
        let mut errors = Vec::new();
        for (id, node) in self.windows.iter().enumerate() {
            match node.device.checkpoint() {
                Ok(mut state) => {
                    if let Some(old) = previous.and_then(|saved| saved.devices.get(id)) {
                        state.share_unchanged(old);
                    }
                    devices.push(state);
                }
                Err(error) => errors.push(format!("device {id} ({}): {error}", node.device.name())),
            }
        }
        if !errors.is_empty() {
            return Err(errors.join("; "));
        }
        Ok(Checkpoint {
            devices,
            windows: self
                .windows
                .iter()
                .map(|w| (w.mappings.clone(), w.native_dependencies.clone()))
                .collect(),
            clock_gates: self
                .windows
                .iter()
                .enumerate()
                .filter(|(_, w)| !w.clock_gates.is_empty())
                .map(|(id, w)| (id, w.clock_gates.clone()))
                .collect(),
            mode: self.mode,
            continue_refusals: self.continue_refusals,
            transactions: self.transactions.clone(),
            unknown: self.unknown.clone(),
            shadow: self.shadow.clone(),
            skipped_deadlines: self.skipped_deadlines.clone(),
            touched,
            dirty,
            wake_queue: self.wake_queue.clone(),
            visited: self.visited.clone(),
            wake_generation: self.wake_generation,
        })
    }
    pub(super) fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        if self.mode != saved.mode {
            return Err("keyframe execution mode differs".into());
        }
        if self.windows.len() != saved.devices.len()
            || self.windows.iter().zip(&saved.windows).enumerate().any(
                |(id, (node, (maps, deps)))| {
                    &node.mappings != maps
                        || &node.native_dependencies != deps
                        || node.clock_gates.as_slice()
                            != saved
                                .clock_gates
                                .get(&id)
                                .map(Vec::as_slice)
                                .unwrap_or_default()
                },
            )
            || saved.clock_gates.keys().any(|&id| id >= self.windows.len())
        {
            return Err("keyframe device graph differs".into());
        }
        for (id, (node, state)) in self.windows.iter().zip(&saved.devices).enumerate() {
            node.device
                .validate_checkpoint(state)
                .map_err(|e| format!("device {id} ({}): {e}", node.device.name()))?;
        }
        Ok(())
    }
    pub(super) fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        for (node, state) in self.windows.iter_mut().zip(&saved.devices) {
            node.device.restore_checkpoint(state)?;
        }
        self.mode = saved.mode;
        self.continue_refusals = saved.continue_refusals;
        self.transactions.clone_from(&saved.transactions);
        self.unknown.clone_from(&saved.unknown);
        self.shadow.clone_from(&saved.shadow);
        self.skipped_deadlines.clone_from(&saved.skipped_deadlines);
        self.pending_pcs.clear();
        self.pass = None;
        self.known.forget();
        self.deferred = None;
        self.touched.clone_from(&saved.touched);
        self.dirty.clone_from(&saved.dirty);
        self.wake_queue.clone_from(&saved.wake_queue);
        self.visited.clone_from(&saved.visited);
        self.wake_generation = saved.wake_generation;
        Ok(())
    }
    /// Complete typed state for direct comparison. The same fields the
    /// previous fingerprint covered, with device state retained as typed
    /// checkpoints instead of digest leaves.
    pub(super) fn state_capture(&self) -> Result<State, String> {
        if !self.pending_pcs.is_empty() {
            return Err("state requires completed discovery PC recording".into());
        }
        let devices = self
            .windows
            .iter()
            .enumerate()
            .map(|(index, node)| {
                Ok(DeviceState {
                    kind: node.device.name().to_owned(),
                    mappings: node.mappings.clone(),
                    native_dependencies: node.native_dependencies.clone(),
                    clock_gates: node.clock_gates.clone(),
                    checkpoint: node
                        .device
                        .checkpoint()
                        .map_err(|e| format!("device {index} ({}): {e}", node.device.name()))?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let (touched, dirty) = self.marks();
        Ok(State {
            mode: self.mode,
            unmodeled: self
                .unknown
                .iter()
                .filter(|(site, _)| site.kind == "unmodeled-mmio")
                .map(|(site, r)| {
                    json!({"address":site.address,"pc":site.pc,"reads":r.reads,"writes":r.writes,
                        "sizes":r.sizes,"cpus":r.cpus,"values":r.values,
                        "values_omitted":r.values_omitted,"reasons":r.reasons})
                })
                .collect(),
            discovery_shadow: json!(self.shadow.iter().collect::<Vec<_>>()),
            continue_refusals: self.continue_refusals,
            frontier: Value::Array(self.frontier(None)),
            skipped_deadlines: self.skipped_deadlines.clone(),
            touched,
            dirty,
            wake_queue: self.wake_queue.clone(),
            devices,
        })
    }

    /// Read only the selected native device kind; no access or tick is issued.
    pub(super) fn device_ids(&self, kind: &str) -> Vec<usize> {
        self.windows
            .iter()
            .enumerate()
            .filter(|(_, w)| w.device.name() == kind)
            .map(|(id, _)| id)
            .collect()
    }
    pub(super) fn continuation(
        &mut self,
        stops: Option<std::sync::Arc<std::sync::Mutex<super::continuation::Stops>>>,
    ) {
        self.continuation = stops;
    }
    fn publication_before(&self, id: usize) -> Option<Publication> {
        self.continuation
            .as_ref()
            .filter(|s| super::continuation::lock(s).devices.contains(&id))
            .map(|_| {
                let device = &self.windows[id].device;
                match device.publication_generation() {
                    Some(generation) => Publication::Generation(generation),
                    None => Publication::State(device.save()),
                }
            })
    }
    fn publication_after(&self, id: usize, before: Option<Publication>) {
        if let Some(before) = before {
            let device = &self.windows[id].device;
            let changed = match before {
                Publication::Generation(generation) => {
                    device.publication_generation() != Some(generation)
                }
                Publication::State(state) => device.save() != state,
            };
            if changed && let Some(stops) = &self.continuation {
                super::continuation::lock(stops).device(id);
            }
        }
    }
    pub fn device_states(&self, kind: &str) -> Vec<Value> {
        self.windows
            .iter()
            .filter(|node| node.device.name() == kind)
            .map(|node| node.device.diagnostic_state())
            .collect()
    }

    /// Each device's first mapping base and model name, in bus order.
    pub fn device_inventory(&self) -> Vec<(Option<u64>, &'static str)> {
        self.windows
            .iter()
            .map(|node| {
                (
                    node.mappings.first().map(|mapping| mapping.base),
                    node.device.name(),
                )
            })
            .collect()
    }

    pub(super) fn device_costs(&self, domain: Option<&str>) -> Vec<super::run_report::DeviceCost> {
        self.windows
            .iter()
            .enumerate()
            .filter_map(|(id, window)| {
                let costs = window.access_cost;
                #[cfg(not(target_os = "emscripten"))]
                let costs = {
                    let mut costs = costs;
                    costs.merge(window.device.worker_access_cost());
                    costs
                };
                costs.report(
                    id,
                    domain,
                    window.device.name(),
                    window.mappings.first().map(|mapping| mapping.base),
                )
            })
            .collect()
    }

    /// Complete device state values without diagnostic summary fallbacks.
    pub fn device_state_values(&self, kind: &str) -> Result<Vec<Value>, String> {
        self.windows
            .iter()
            .filter(|node| node.device.name() == kind)
            .map(|node| node.device.fingerprint())
            .collect()
    }

    pub fn device_buffer(&self, kind: &str, name: &str) -> Result<Vec<u8>, String> {
        let mut devices = self
            .windows
            .iter()
            .filter(|node| node.device.name() == kind);
        let device = devices.next().ok_or("no matching device")?;
        if devices.next().is_some() {
            return Err("buffer observation requires one matching device".into());
        }
        Ok(device.device.diagnostic_buffer(name)?.to_vec())
    }

    /// Typed stopped-board access. This is never used by register dispatch.
    pub fn device<T: Device>(&self, id: usize) -> Result<&T, String> {
        let node = self.windows.get(id).ok_or("no such device")?;
        let any: &dyn std::any::Any = &*node.device;
        any.downcast_ref()
            .ok_or_else(|| "device has a different type".into())
    }
    pub fn device_dyn(&self, id: usize) -> Result<&dyn Device, String> {
        Ok(&*self.windows.get(id).ok_or("no such device")?.device)
    }
    pub fn device_dyn_mut(&mut self, id: usize) -> Result<&mut dyn Device, String> {
        self.pass = None;
        self.known.forget();
        Ok(&mut *self.windows.get_mut(id).ok_or("no such device")?.device)
    }
    pub fn device_mut<T: Device>(&mut self, id: usize) -> Result<&mut T, String> {
        self.pass = None;
        self.known.forget();
        let node = self.windows.get_mut(id).ok_or("no such device")?;
        let any: &mut dyn std::any::Any = &mut *node.device;
        any.downcast_mut()
            .ok_or_else(|| "device has a different type".into())
    }
    pub fn from_graph(
        mode: Mode,
        graph: fujimod_emulator_devices::graph::DeviceGraph,
    ) -> Result<GraphBuses, String> {
        Self::partition_graph(mode, graph, true)
    }
    /// Build one bus from every node, ignoring the graph's domain declarations.
    ///
    /// Boards that keep their declared domains call from_graph and hand the
    /// split buses to a domain service.
    pub fn from_graph_one_bus(
        mode: Mode,
        graph: fujimod_emulator_devices::graph::DeviceGraph,
    ) -> Result<Self, String> {
        Ok(Self::partition_graph(mode, graph, false)?.shared)
    }
    fn partition_graph(
        mode: Mode,
        graph: fujimod_emulator_devices::graph::DeviceGraph,
        split: bool,
    ) -> Result<GraphBuses, String> {
        let native_dependencies = graph
            .nodes
            .iter()
            .map(|node| node.native_dependencies.clone())
            .collect::<Vec<_>>();
        let mut nodes = graph.nodes.into_iter().map(Some).collect::<Vec<_>>();
        let mut groups = BTreeMap::<Option<String>, Vec<usize>>::new();
        let mut slots = vec![None; nodes.len()];
        for (index, node) in nodes.iter().enumerate() {
            let domain = node.as_ref().expect("graph node").domain.clone();
            groups
                .entry(domain.filter(|_| split))
                .or_default()
                .push(index);
        }
        let node_domains = nodes
            .iter()
            .map(|node| {
                node.as_ref()
                    .expect("graph node")
                    .domain
                    .clone()
                    .filter(|_| split)
            })
            .collect::<Vec<_>>();
        let mut names = Vec::new();
        let shared = Self::from_nodes(
            mode,
            &mut nodes,
            groups.remove(&None).unwrap_or_default(),
            &mut names,
            None,
            &mut slots,
        )?;
        let mut domains = BTreeMap::new();
        for (domain, indices) in groups {
            let domain = domain.ok_or("graph node without a domain")?;
            let bus = Self::from_nodes(
                mode,
                &mut nodes,
                indices,
                &mut names,
                Some(domain.clone()),
                &mut slots,
            )?;
            // The board reports interrupt-controller accesses to the shared bus only.
            if !bus.interrupt_observers.is_empty() {
                return Err("a device domain cannot observe the interrupt controller".into());
            }
            domains.insert(domain, bus);
        }
        let slots = slots
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or("graph node belongs to no bus")?;
        let mut links = Vec::new();
        for (index, dependencies) in native_dependencies.into_iter().enumerate() {
            for source in dependencies {
                if node_domains[source] != node_domains[index] {
                    links.push(BusLink {
                        source: slots[source].clone(),
                        dependent: slots[index].clone(),
                    });
                }
            }
        }
        fujimod_perf::register_devices(&names);
        Ok(GraphBuses {
            shared,
            domains,
            slots,
            links,
        })
    }
    fn from_nodes(
        mode: Mode,
        nodes: &mut [Option<Node>],
        indices: Vec<usize>,
        names: &mut Vec<&'static str>,
        domain: Option<String>,
        slots: &mut [Option<DeviceSlot>],
    ) -> Result<Self, String> {
        let mut dependencies = vec![Vec::new(); nodes.len()];
        let mut bus = Self::new(mode);
        bus.perf_offset = names.len();
        let mut local = vec![None; nodes.len()];
        let mut deadline_inputs = vec![None; nodes.len()];
        for &index in &indices {
            let node = nodes[index].take().expect("graph node belongs to one bus");
            names.push(node.device.name());
            dependencies[index] = node.native_dependencies;
            deadline_inputs[index] = node.deadline_inputs;
            let device = bus.register_windows(node.mappings, node.device)?;
            bus.windows[device].clock_gates = node.clock_gates;
            local[index] = Some(device);
            slots[index] = Some(DeviceSlot {
                domain: domain.clone(),
                device,
            });
        }
        for &index in &indices {
            let sources = dependencies[index]
                .iter()
                .filter_map(|&source| local.get(source).copied().flatten())
                .collect::<Vec<_>>();
            bus.native_dependencies(local[index].expect("registered graph node"), sources)?;
            // Inputs on another bus change there: keep asking such a node.
            if let Some(inputs) = deadline_inputs[index].take()
                && let Some(sources) = inputs
                    .iter()
                    .map(|&source| local.get(source).copied().flatten())
                    .collect::<Option<Vec<_>>>()
            {
                bus.deadline_inputs(local[index].expect("registered graph node"), sources)?;
            }
        }
        Ok(bus)
    }
    pub fn new(mode: Mode) -> Self {
        Self {
            transactions: None,
            continuation: None,
            windows: vec![],
            measure_accesses: std::env::var("FUJIMOD_DEVICE_COSTS").ok().as_deref() != Some("0"),
            perf_offset: 0,
            pages: BTreeMap::new(),
            dependents: vec![],
            mode,
            cpu_discovery: mode == Mode::Discovery,
            continue_refusals: false,
            pending_pcs: vec![],
            skipped_deadlines: BTreeMap::new(),
            unknown: BTreeMap::new(),
            shadow: BTreeMap::new(),
            touched: vec![],
            dirty: vec![],
            wake_queue: vec![],
            visited: vec![],
            wake_generation: 0,
            pass_deadlines: vec![],
            pass: None,
            known: KnownDeadlines::default(),
            deferred: None,
            deferred_asked: vec![],
            external_sources: BTreeSet::new(),
            external_wakes: BTreeSet::new(),
            interrupt_observers: vec![],
        }
    }
    fn perf_device_id(&self, local: usize) -> u16 {
        u16::try_from(self.perf_offset + local).unwrap_or(u16::MAX)
    }
    pub fn inputs_changed(&mut self, device: usize) -> Result<(), String> {
        if device >= self.len() {
            return Err("input targets absent device".into());
        }
        self.touch(device);
        Ok(())
    }
    /// Mark devices whose changes must wake an explicit dependent in another bus.
    pub fn external_sources(&mut self, sources: impl IntoIterator<Item = usize>) {
        self.external_sources.extend(sources);
    }
    /// Tell the observing devices that a guest access to the interrupt
    /// controller completed at `now`; returns whether a deadline may have
    /// changed. Only the observers are touched: nothing else saw a change.
    pub(super) fn interrupt_controller_accessed(
        &mut self,
        now: u64,
        quiet: &dyn Fn(u32) -> bool,
    ) -> bool {
        let mut changed = false;
        for index in 0..self.interrupt_observers.len() {
            let id = self.interrupt_observers[index];
            if self.windows[id]
                .device
                .interrupt_controller_accessed(now, quiet)
            {
                self.touch(id);
                changed = true;
            }
        }
        changed
    }
    pub(super) fn has_external_wakes(&self) -> bool {
        !self.external_wakes.is_empty()
    }
    /// Sources changed since the last drain, for cross-domain relaying.
    pub fn take_external_wakes(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.external_wakes)
            .into_iter()
            .collect()
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    /// Whether device `id` owns the whole access.
    pub fn window_contains(&self, id: usize, address: u64, size: u8) -> bool {
        self.window_contains_range(id, address, u64::from(size))
    }
    fn window_contains_range(&self, id: usize, address: u64, bytes: u64) -> bool {
        self.windows.get(id).is_some_and(|window| {
            window.mappings.iter().any(|mapping| {
                address >= mapping.base
                    && address
                        .checked_add(bytes)
                        .is_some_and(|end| end <= mapping.base + mapping.size)
            })
        })
    }
    /// Whether any device owns this whole access.
    pub fn contains(&self, address: u64, size: u8) -> bool {
        self.contains_range(address, usize::from(size))
    }
    /// Whether any device owns the whole byte range.
    pub fn contains_range(&self, address: u64, bytes: usize) -> bool {
        let Ok(bytes) = u64::try_from(bytes) else {
            return false;
        };
        self.pages.get(&(address >> 20)).is_some_and(|pages| {
            pages[((address >> 12) & 255) as usize]
                .iter()
                .copied()
                .any(|id| self.window_contains_range(id, address, bytes))
        })
    }
    /// Every device mapping's half-open physical extent, sorted.
    pub(super) fn declared_ranges(&self) -> Vec<(u64, u64)> {
        let mut ranges = self
            .windows
            .iter()
            .flat_map(|window| window.mappings.iter())
            .filter_map(|mapping| {
                mapping
                    .base
                    .checked_add(mapping.size)
                    .map(|end| (mapping.base, end))
            })
            .collect::<Vec<_>>();
        ranges.sort_unstable();
        ranges
    }
    pub(super) fn enable_mmio_discovery(&mut self) -> Result<(), String> {
        if self.mode != Mode::Strict {
            return Err("MMIO discovery requires a strict starting point".into());
        }
        self.mode = Mode::Discovery;
        self.continue_refusals(true)
    }
    pub fn continue_refusals(&mut self, enabled: bool) -> Result<(), String> {
        if enabled && self.mode != Mode::Discovery {
            return Err("continuing modeled refusals requires discovery".into());
        }
        self.continue_refusals = enabled;
        Ok(())
    }
    fn record_frontier(&mut self, tick: u64, site: Site, model: Option<&'static str>) {
        let first = self.unknown.len();
        let row = self.unknown.entry(site.clone()).or_insert_with(|| Unknown {
            first,
            tick,
            model: model.map(Into::into),
            ..Unknown::default()
        });
        // A clock fault already has the issuing PC, including when a
        // processor domain cannot observe peer PCs.
        if row.count == 0 && site.kind != UNCLOCKED_MMIO {
            self.pending_pcs.push(site.clone());
        }
        row.count += 1;
        row.reasons.insert(site.message.clone());
        if let Some(size) = site.size {
            row.sizes.insert(size);
        }
        if let Some(cpu) = site.cpu {
            row.cpus.insert(cpu);
        }
        match site.write {
            Some(true) => {
                row.writes += 1;
                if let Some(value) = site.value {
                    if row.values.len() < 64 {
                        row.values.insert(value);
                    } else if !row.values.contains(&value) {
                        row.values_omitted = row.values_omitted.saturating_add(1);
                    }
                }
            }
            Some(false) => row.reads += 1,
            None => (),
        }
    }
    pub(super) fn needs_frontier_pcs(&self) -> bool {
        !self.pending_pcs.is_empty()
    }
    pub(super) fn capture_frontier_pcs(&mut self, pcs: &[u64]) {
        for key in self.pending_pcs.drain(..) {
            self.unknown.get_mut(&key).unwrap().pcs = pcs.to_vec();
        }
    }
    fn skip_refusal(&mut self, now: u64, mut site: Site, reason: String) -> Result<(), String> {
        if !self.continue_refusals {
            return Err(reason);
        }
        site.kind = "model-refusal".into();
        site.message = reason;
        let id = site.device.expect("a modeled refusal has an owning device");
        let device = &self.windows[id].device;
        let name = device.name();
        self.record_frontier(now, site, Some(name));
        let device = &self.windows[id].device;
        if let Some(at) = device.next_deadline(now).filter(|&at| at <= now) {
            self.skipped_deadlines.insert(id, at);
        }
        Ok(())
    }
    fn deadline(&mut self, id: usize, now: u64) -> Option<u64> {
        self.known
            .next(&*self.windows[id].device, id, now)
            .filter(|at| *at > now || self.skipped_deadlines.get(&id) != Some(at))
    }
    pub fn len(&self) -> usize {
        self.windows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }
    pub(super) fn loop_window(&self) -> bool {
        self.mode == Mode::Strict
            && self.transactions.is_none()
            && self
                .continuation
                .as_ref()
                .is_none_or(|stops| super::continuation::lock(stops).devices.is_empty())
    }
    #[cfg(not(target_os = "emscripten"))]
    pub(super) fn worker_routes(&self, base: u64, bytes: usize) -> Vec<super::parallel_bus::Route> {
        let end = base.saturating_add(bytes as u64);
        self.windows
            .iter()
            .enumerate()
            .flat_map(|(id, node)| {
                node.mappings
                    .iter()
                    .filter(move |mapping| mapping.base < end && base < mapping.base + mapping.size)
                    .map(move |mapping| super::parallel_bus::Route {
                        mapping: *mapping,
                        id,
                        target: node.device.worker.clone(),
                    })
            })
            .collect()
    }

    /// Keep the whole bus on the board when a clock gate is registered.
    /// Clock writes and gated accesses then share ordinary dispatch and its
    /// fault ledger. Worker ports can only serve devices they have borrowed.
    #[cfg(not(target_os = "emscripten"))]
    #[must_use]
    pub(super) fn try_lend_worker_devices(&mut self) -> bool {
        if self.windows.iter().any(|node| !node.clock_gates.is_empty()) {
            return false;
        }
        self.known.forget();
        for node in self
            .windows
            .iter_mut()
            .filter(|node| !node.mappings.is_empty())
        {
            node.device.lend();
        }
        true
    }

    #[cfg(not(target_os = "emscripten"))]
    pub(super) fn recover_worker_devices(&mut self) -> Vec<usize> {
        let mut sources = Vec::new();
        for id in 0..self.windows.len() {
            let node = &mut self.windows[id];
            if !node.mappings.is_empty() && node.device.recover() {
                self.touch(id);
                if !self.dependents[id].is_empty() {
                    sources.push(id);
                }
                for index in 0..self.dependents[id].len() {
                    self.touch(self.dependents[id][index]);
                }
            }
        }
        self.known.forget();
        sources
    }

    /// Published reads that fall inside this CPU's physical MMIO mapping.
    /// Device declarations are relative to their registered windows; return
    /// offsets relative to the requested mapping for the CPU backend.
    pub(super) fn fast_reads(&self, physical_base: u64, bytes: usize) -> Vec<(u64, FastReadValue)> {
        self.fast_reads_for(physical_base, bytes, false)
    }
    pub(super) fn fast_reads_for(
        &self,
        physical_base: u64,
        bytes: usize,
        windowed: bool,
    ) -> Vec<(u64, FastReadValue)> {
        let Some(physical_end) = physical_base.checked_add(bytes as u64) else {
            return Vec::new();
        };
        let mut reads = Vec::new();
        for node in &self.windows {
            for mapping in &node.mappings {
                // Published reads bypass ordinary dispatch and its fault ledger.
                if node.clock_gate(mapping.base).is_some() {
                    continue;
                }
                let Some(mapping_end) = mapping.base.checked_add(mapping.size) else {
                    continue;
                };
                let published = if windowed {
                    node.device.windowed_fast_reads(mapping.base, mapping.size)
                } else {
                    node.device.fast_reads(mapping.base, mapping.size)
                };
                for FastReadWord { offset, value } in published {
                    let Some(address) = mapping.base.checked_add(offset) else {
                        continue;
                    };
                    let width = value.width();
                    let Some(end) = address.checked_add(width) else {
                        continue;
                    };
                    if !offset.is_multiple_of(width)
                        || end > mapping_end
                        || address < physical_base
                        || end > physical_end
                    {
                        continue;
                    }
                    reads.push((address - physical_base, value));
                }
            }
        }
        reads.sort_by_key(|(offset, _)| *offset);
        reads
    }
    /// Every published read on this bus, with its absolute physical address.
    pub(super) fn declared_fast_reads(&self) -> Vec<(u64, FastReadValue)> {
        let mut reads = Vec::new();
        for node in &self.windows {
            for mapping in &node.mappings {
                if node.clock_gate(mapping.base).is_some() {
                    continue;
                }
                let Some(mapping_end) = mapping.base.checked_add(mapping.size) else {
                    continue;
                };
                for FastReadWord { offset, value } in
                    node.device.fast_reads(mapping.base, mapping.size)
                {
                    let width = value.width();
                    let (Some(address), Some(end)) = (
                        mapping.base.checked_add(offset),
                        mapping
                            .base
                            .checked_add(offset)
                            .and_then(|a| a.checked_add(width)),
                    ) else {
                        continue;
                    };
                    if offset.is_multiple_of(width) && end <= mapping_end {
                        reads.push((address, value));
                    }
                }
            }
        }
        reads.sort_by_key(|(address, _)| *address);
        reads
    }
    pub fn register(
        &mut self,
        base: u64,
        bytes: u64,
        device: Box<dyn Device>,
    ) -> Result<usize, String> {
        self.register_windows(vec![Mapping { base, size: bytes }], device)
    }
    pub fn register_windows(
        &mut self,
        mappings: Vec<Mapping>,
        device: Box<dyn Device>,
    ) -> Result<usize, String> {
        validate_mappings(&mappings, self.windows.iter().flat_map(|w| &w.mappings))?;
        Ok(self.insert(mappings, device))
    }
    /// Non-MMIO hardware participates in the same deadline graph without
    /// allocating a fictitious register window.
    pub fn attach(&mut self, device: Box<dyn Device>) -> usize {
        self.insert(vec![], device)
    }
    fn insert(&mut self, mappings: Vec<Mapping>, device: Box<dyn Device>) -> usize {
        let id = self.windows.len();
        if device.observes_interrupt_controller() {
            self.interrupt_observers.push(id);
        }
        for m in &mappings {
            for page in m.base >> 12..=(m.base + m.size - 1) >> 12 {
                let candidates = &mut self
                    .pages
                    .entry(page >> 8)
                    .or_insert_with(|| Box::new(std::array::from_fn(|_| Vec::new())))
                    [(page & 255) as usize];
                if candidates.last() != Some(&id) {
                    candidates.push(id);
                }
            }
        }
        self.windows.push(Window {
            mappings,
            #[cfg(target_os = "emscripten")]
            device,
            #[cfg(not(target_os = "emscripten"))]
            device: super::parallel_bus::DeviceSlot::new(device, self.measure_accesses),
            access_cost: Default::default(),
            native_dependencies: vec![],
            clock_gates: vec![],
        });
        self.dependents.push(vec![]);
        self.dirty.push(false);
        self.visited.push(0);
        self.pass_deadlines.push((0, None));
        self.known.push();
        // Each node enters these buffers at most once per refresh/wakeup.
        // Reserve during construction, never in guest-driven device dispatch.
        self.touched
            .reserve(self.windows.len() - self.touched.len());
        self.wake_queue
            .reserve(self.windows.len() - self.wake_queue.len());
        self.deferred_asked
            .reserve(self.windows.len() - self.deferred_asked.len());
        self.touch(id);
        id
    }
    /// Mark a node whose model may have changed for the next refresh.
    fn touch(&mut self, id: usize) {
        self.touch_local(id);
        self.mark_external(id);
    }
    /// `touch` without owing models on other buses a wake.
    fn touch_local(&mut self, id: usize) {
        self.mark_deferred();
        self.pass = None;
        self.known.changed(id);
        self.mark_local(id);
    }
    /// Refresh this node's deadline without waking models on other buses.
    fn mark_local(&mut self, id: usize) {
        if !self.dirty[id] {
            self.dirty[id] = true;
            self.touched.push(id);
        }
    }
    #[inline]
    fn mark_external(&mut self, id: usize) {
        if !self.external_sources.is_empty() && self.external_sources.contains(&id) {
            self.external_wakes.insert(id);
        }
    }
    /// Add the marks of a deferred wake pass, as the pass would have.
    fn mark_deferred(&mut self) {
        self.deferred_asked.clear();
        if let Some((source, _)) = self.deferred.take() {
            for index in 0..self.dependents[source].len() {
                let id = self.dependents[source][index];
                if id != source {
                    self.mark_local(id);
                }
            }
        }
    }
    /// `touched` and `dirty` with the marks of a deferred wake pass.
    fn marks(&self) -> (Vec<usize>, Vec<bool>) {
        let (mut touched, mut dirty) = (self.touched.clone(), self.dirty.clone());
        if let Some((source, _)) = self.deferred {
            for &id in &self.dependents[source] {
                if id != source && !dirty[id] {
                    dirty[id] = true;
                    touched.push(id);
                }
            }
        }
        (touched, dirty)
    }
    /// A native model consumes state changed by these causing models. A
    /// guest access or due effect on a source checks the dependent's deadline.
    pub fn native_dependencies(
        &mut self,
        device: usize,
        sources: Vec<usize>,
    ) -> Result<(), String> {
        if device >= self.len()
            || sources.iter().any(|&s| s >= self.len() || s == device)
            || sources.iter().copied().collect::<BTreeSet<_>>().len() != sources.len()
        {
            return Err("invalid native device dependencies".into());
        }
        for &source in &self.windows[device].native_dependencies {
            self.dependents[source].retain(|&id| id != device);
        }
        for &source in &sources {
            self.dependents[source].push(device);
            self.dependents[source].sort_unstable();
        }
        self.windows[device].native_dependencies = sources;
        Ok(())
    }
    /// Only `device`'s own changes and those of `sources` change its
    /// deadline (see `DeviceGraph::deadline_inputs`), so a wake pass or
    /// refresh may reuse the deadline it last asked for until one changes.
    pub fn deadline_inputs(&mut self, device: usize, sources: Vec<usize>) -> Result<(), String> {
        if device >= self.len()
            || sources.iter().any(|&s| s >= self.len() || s == device)
            || sources.iter().copied().collect::<BTreeSet<_>>().len() != sources.len()
        {
            return Err("invalid device deadline inputs".into());
        }
        for &input in std::iter::once(&device).chain(&sources) {
            self.known.observers[input].push(device);
        }
        self.known.inputs[device] = Some(std::iter::once(device).chain(sources).collect());
        self.known.asked[device] = None;
        self.known.ended += 1;
        self.known.steady[device] = false;
        Ok(())
    }
    /// The owner of this bus keeps the deadlines `changed_deadlines` reports
    /// and changes one otherwise only when it fires (`event` touches that
    /// node) or through `owner_cleared_deadlines`. A refresh then leaves out
    /// a node whose deadline it would report unchanged.
    pub(super) fn owner_keeps_deadlines(&mut self) {
        self.known.owner_keeps = true;
    }
    /// The owner dropped the deadlines it kept.
    pub(super) fn owner_cleared_deadlines(&mut self) {
        self.known.ended += 1;
        self.known.steady.fill(false);
    }
    fn outcome(cx: &mut Cx<'_>) -> Result<bool, String> {
        if cx.is_unmodeled() {
            return Ok(false);
        }
        if let Some(reason) = cx.take_refusal() {
            Err(reason)
        } else {
            Ok(true)
        }
    }
    /// A bounded passive observer. Truncation never changes dispatch or results.
    pub fn observe_transactions(&mut self, limit: Option<usize>) {
        self.transactions = limit.map(|limit| Transactions {
            limit,
            ..Default::default()
        });
    }
    pub fn transactions(&self) -> (&[Transaction], u64) {
        self.transactions
            .as_ref()
            .map(|t| (t.rows.as_slice(), t.omitted))
            .unwrap_or((&[], 0))
    }
    pub fn transactions_active(&self) -> bool {
        self.transactions.is_some()
    }

    pub fn transaction_watch_begin(
        &mut self,
        ranges: Vec<(u64, u64)>,
        limit: usize,
    ) -> Result<(), String> {
        if self.transactions.is_some() {
            return Err("Another bus transaction observer is active".into());
        }
        if ranges.is_empty() || limit == 0 || ranges.iter().any(|&(begin, end)| begin >= end) {
            return Err(
                "Bus transaction watch requires bounded address windows and records".into(),
            );
        }
        self.transactions = Some(Transactions {
            limit,
            ranges: Some(
                ranges
                    .into_iter()
                    .map(|(begin, end)| TransactionRange { begin, end })
                    .collect(),
            ),
            ..Default::default()
        });
        Ok(())
    }

    pub fn transaction_watch_end(&mut self) -> Result<TransactionBatch, String> {
        if !self
            .transactions
            .as_ref()
            .is_some_and(|log| log.ranges.is_some())
        {
            return Err("No scoped bus transaction observer is active".into());
        }
        let log = self.transactions.take().unwrap();
        Ok(TransactionBatch {
            transactions: log.rows,
            omitted: log.omitted,
        })
    }

    pub fn access(
        &mut self,
        host: &mut dyn Host,
        cpu: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        let result = self.dispatch(host, cpu, pc, address, size, value);
        if let Some(log) = &mut self.transactions {
            if log.ranges.as_ref().is_some_and(|ranges| {
                !ranges.iter().any(|range| {
                    address < range.end && range.begin < address.saturating_add(u64::from(size))
                })
            }) {
                return result;
            }
            if log.rows.len() < log.limit {
                log.rows.push(Transaction {
                    cpu,
                    pc,
                    address,
                    size,
                    operation: if value.is_some() { "write" } else { "read" }.into(),
                    value: value.unwrap_or_else(|| result.as_ref().copied().unwrap_or(0)),
                    accepted: result.is_ok(),
                    tick: host.now(),
                });
            } else {
                log.omitted = log.omitted.saturating_add(1);
            }
        }
        result
    }
    /// The register supplied the value at the settled bus tick. Its ordinary
    /// access would still wake dependent devices and refresh their deadlines.
    pub(super) fn finish_published_read(
        &mut self,
        host: &mut dyn Host,
        address: u64,
        size: u8,
    ) -> Result<(), String> {
        let source = self
            .window_at(address, size)
            .ok_or("published MMIO mapping disappeared")?;
        let sample = self.windows[source]
            .access_cost
            .begin(self.measure_accesses);
        self.touch(source);
        self.windows[source].access_cost.end(sample);
        self.wake_dependents(host, source)
    }
    pub(super) fn project_read(
        &mut self,
        address: u64,
        size: u8,
        at: u64,
        deadlines: &[Option<u64>],
    ) -> Option<ProjectedRead> {
        self.mark_deferred();
        if !matches!(size, 1 | 2 | 4 | 8) || !self.loop_window() || !self.touched.is_empty() {
            return None;
        }
        let device = self.window_at(address, size)?;
        let node = &self.windows[device];
        if node.clock_gate(address).is_some() {
            return None;
        }
        let value = node.device.read_without_advance(address, size, at)?;
        // The ordinary read would wake each direct dependent. The proposed
        // read can do that cheaply only when none is due and its published
        // deadline would not change at this precise tick.
        let device_limit = self.windows[device]
            .device
            .projected_value_until(address, size);
        let mut valid_before = device_limit.map_or(at, |validity| {
            validity
                .before
                .min(validity.countdown_expiry.unwrap_or(u64::MAX))
        });
        for index in 0..self.dependents[device].len() {
            let dependent = self.dependents[device][index];
            let deadline = self.deadline(dependent, at);
            if deadline != deadlines[dependent] || deadline.is_some_and(|due| due <= at) {
                return None;
            }
            if !self.windows[dependent].device.future_deadline_is_stable() {
                valid_before = at;
            } else if let Some(deadline) = deadline {
                valid_before = valid_before.min(deadline);
            }
        }
        self.remember_quiet_reads(device, 1);
        let mask = u64::MAX >> (64 - u32::from(size) * 8);
        Some(ProjectedRead {
            value: value & mask,
            device,
            valid_before,
            model_validity: device_limit,
        })
    }
    /// Whether repeated reads of this register in a poll loop may be left
    /// out (`Device::poll_stable`). Never while accesses are logged or outside
    /// strict mode.
    pub fn poll_stable(&self, address: u64, size: u8) -> bool {
        self.transactions.is_none()
            && self.mode == Mode::Strict
            && self.window_at(address, size).is_some_and(|id| {
                let node = &self.windows[id];
                node.clock_gate(address).is_none() && node.device.poll_stable(address, size)
            })
    }
    /// The model that answers an access, as `dispatch` finds it.
    /// The device whose window answers every read of the 4 KiB page at
    /// `page` and offers it for execution (`ExecuteInPlace`), with its epoch.
    pub fn execute_in_place(&self, page: u64) -> Option<(usize, u64)> {
        let id = self.window_at(page, 4)?;
        if self.windows[id].clock_gate(page).is_some() {
            return None;
        }
        self.windows[id]
            .mappings
            .iter()
            .any(|m| page >= m.base && page + 0x1000 <= m.base + m.size)
            .then_some(())?;
        Some((id, self.execute_in_place_epoch(id)?))
    }
    /// The current epoch of an execute-in-place device.
    pub fn execute_in_place_epoch(&self, id: usize) -> Option<u64> {
        Some(self.windows.get(id)?.device.execute_in_place()?.epoch())
    }
    fn window_at(&self, address: u64, size: u8) -> Option<usize> {
        let end = address.checked_add(size as u64)?;
        self.pages.get(&(address >> 20)).and_then(|pages| {
            pages[((address >> 12) & 255) as usize]
                .iter()
                .copied()
                .find(|&id| {
                    self.windows[id]
                        .mappings
                        .iter()
                        .any(|m| address >= m.base && end <= m.base + m.size)
                })
        })
    }
    /// A poll loop fast-forward left `count` reads of a `poll_stable`
    /// register out. Each would have run a wake pass that finds no dependent
    /// due and marks the model and its dependents with a new generation.
    /// Keep those marks as the reads would have left them, so a checkpoint
    /// taken afterwards holds the same bytes.
    pub fn left_out_reads(&mut self, address: u64, size: u8, count: u64) {
        let Some(source) = self.window_at(address, size) else {
            return;
        };
        self.remember_quiet_reads(source, count);
    }
    pub(super) fn remember_quiet_reads(&mut self, source: usize, count: u64) {
        if count == 0 || self.dependents[source].is_empty() {
            return;
        }
        self.mark_deferred();
        self.wake_queue.clear();
        let (generation, wrapped) = self.wake_generation.overflowing_add(count);
        self.wake_generation = generation;
        if wrapped || generation == 0 {
            // The pass that wraps clears every mark and starts again at one.
            self.visited.fill(0);
            self.pass_deadlines.fill((0, None));
            self.wake_generation = generation.wrapping_add(1);
        }
        self.visited[source] = self.wake_generation;
        for index in 0..self.dependents[source].len() {
            let id = self.dependents[source][index];
            self.visited[id] = self.wake_generation;
        }
    }
    fn dispatch(
        &mut self,
        host: &mut dyn Host,
        cpu: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        if !matches!(size, 1 | 2 | 4 | 8) {
            return Err("invalid MMIO access width".into());
        }
        address
            .checked_add(size as u64)
            .ok_or("unmodeled MMIO address overflow")?;
        let mask = u64::MAX >> (64 - size as u32 * 8);
        let mut result = 0;
        let index = self.pages.get(&(address >> 20)).and_then(|pages| {
            pages[((address >> 12) & 255) as usize]
                .iter()
                .copied()
                .find(|&id| {
                    self.windows[id].mappings.iter().any(|m| {
                        address >= m.base
                            && address
                                .checked_add(size as u64)
                                .is_some_and(|e| e <= m.base + m.size)
                    })
                })
        });
        let sample = index.and_then(|id| self.windows[id].access_cost.begin(self.measure_accesses));
        if let Some(id) = index
            && let Some(gate) = self.windows[id].clock_gate(address)
            && !self.windows[id]
                .device
                .mmio_clock_ready(gate.mapping.base, host.now())
        {
            let stall = gate.stall;
            let model = self.windows[id].device.name();
            let message = format!("{} is unclocked", gate.block);
            self.windows[id].access_cost.end(sample);
            self.record_frontier(
                host.now(),
                Site {
                    kind: UNCLOCKED_MMIO.into(),
                    device: Some(id),
                    phase: if value.is_some() { "write" } else { "read" }.into(),
                    cpu: Some(cpu),
                    pc,
                    address: Some(address),
                    size: Some(size),
                    write: Some(value.is_some()),
                    value: value.map(|value| value & mask),
                    message: message.clone(),
                },
                Some(model),
            );
            return if stall {
                Err(format!(
                    "{message}: CPU{cpu} stalled at PC={pc:#x} accessing {address:#x}"
                ))
            } else {
                Ok(0)
            };
        }
        let mut supported = false;
        let mut reason = None;
        let mut continuation = None;
        let mut posted = Vec::new();
        if let Some(id) = index {
            if self.mode == Mode::Strict
                && value.is_none()
                && let Some(result) =
                    self.windows[id]
                        .device
                        .read_without_advance(address, size, host.now())
            {
                let started = fujimod_perf::device(
                    self.perf_device_id(id),
                    self.windows[id].device.name(),
                    fujimod_perf::DevicePhase::AdvanceRead,
                );
                drop(started);
                self.windows[id].access_cost.end(sample);
                self.wake_dependents(host, id)?;
                return Ok(result & mask);
            }
            let publication = self.publication_before(id);
            let started = fujimod_perf::device(
                self.perf_device_id(id),
                self.windows[id].device.name(),
                if value.is_some() {
                    fujimod_perf::DevicePhase::AdvanceWrite
                } else {
                    fujimod_perf::DevicePhase::AdvanceRead
                },
            );
            self.touch(id);
            let device = &mut self.windows[id].device;
            let mut phase = "advance";
            let outcome = (|| {
                let mut cx = Cx::new(host, cpu, pc, id);
                device.advance(&mut cx);
                let mut supported = false;
                if Self::outcome(&mut cx)? {
                    phase = if value.is_some() { "write" } else { "read" };
                    let rejected = if self.mode == Mode::Discovery {
                        device.access_contract(address, size, value.map(|v| v & mask))
                    } else {
                        None
                    };
                    if let Some(reason) = rejected {
                        cx.unsupported(reason);
                    } else if let Some(value) = value {
                        device.write(&mut cx, address, size, value & mask);
                    } else {
                        result = device.read(&mut cx, address, size) & mask;
                    }
                    supported = Self::outcome(&mut cx)?;
                }
                if !supported {
                    reason = cx.refusal().map(String::from);
                }
                posted = cx.take_posted_writes();
                drop(cx);
                if !supported && self.mode == Mode::Discovery {
                    phase = "continuation";
                    let mut cx = Cx::new(host, cpu, pc, id);
                    continuation =
                        device.discovery_access(&mut cx, address, size, value.map(|v| v & mask));
                    if !cx.take_posted_writes().is_empty() {
                        cx.fail("a discovery continuation cannot issue bus-master MMIO writes");
                    }
                    if !Self::outcome(&mut cx)? {
                        reason = Some(format!(
                            "{}; continuation refused: {}",
                            reason.as_deref().unwrap_or("unsupported access"),
                            cx.refusal().unwrap_or("unmodeled transport")
                        ));
                        continuation = None;
                    }
                }
                Ok(supported)
            })();
            drop(started);
            self.windows[id].access_cost.end(sample);
            self.known.changed(id);
            self.publication_after(id, publication);
            supported = match outcome {
                Ok(supported) => supported,
                Err(message) => {
                    self.skip_refusal(
                        host.now(),
                        Site {
                            kind: "".into(),
                            device: Some(id),
                            phase: phase.into(),
                            cpu: Some(cpu),
                            pc,
                            address: Some(address),
                            size: Some(size),
                            write: Some(value.is_some()),
                            value: Some(value.unwrap_or(0) & mask),
                            message: String::new(),
                        },
                        message,
                    )?;
                    return Ok(0);
                }
            };
            if supported || continuation.is_some() {
                self.wake_dependents(host, id)?;
            }
            if supported {
                self.perform_posted(host, pc, posted)?;
            }
        }
        if !supported {
            result = 0;
            if self.mode == Mode::Discovery {
                for byte in 0..size {
                    let address = address
                        .checked_add(byte as u64)
                        .ok_or("unmodeled MMIO address overflow")?;
                    if let Some(value) = value {
                        self.shadow
                            .insert(address, (value >> (byte as u32 * 8)) as u8);
                    } else {
                        result |= u64::from(*self.shadow.get(&address).unwrap_or(&0))
                            << (byte as u32 * 8);
                    }
                }
            }
            let message = reason.unwrap_or_else(|| "unowned MMIO".into());
            self.record_frontier(
                host.now(),
                Site {
                    kind: "unmodeled-mmio".into(),
                    device: index,
                    phase: if value.is_some() { "write" } else { "read" }.into(),
                    cpu: Some(cpu),
                    pc,
                    address: Some(address),
                    size: Some(size),
                    write: Some(value.is_some()),
                    value: Some(value.unwrap_or(result) & mask),
                    message: message.clone(),
                },
                index.map(|id| self.windows[id].device.name()),
            );
            if self.mode == Mode::Strict {
                let written_value = value
                    .map(|value| format!(" value={:#x}", value & mask))
                    .unwrap_or_default();
                return Err(format!(
                    "unmodeled MMIO {}{size} at {address:#x}, CPU{cpu} PC={pc:#x}{written_value}: {message}",
                    if value.is_some() { "write" } else { "read" }
                ));
            }
        }
        Ok(continuation.unwrap_or(result) & mask)
    }
    pub fn event(
        &mut self,
        host: &mut dyn Host,
        device: usize,
        token: Option<u64>,
    ) -> Result<(), String> {
        if device >= self.len() {
            return Err("event targets absent device".into());
        }
        let publication = self.publication_before(device);
        self.touch(device);
        let due = self
            .deadline(device, host.now())
            .is_some_and(|t| t <= host.now());
        let started = fujimod_perf::device(
            self.perf_device_id(device),
            self.windows[device].device.name(),
            if token.is_some() {
                fujimod_perf::DevicePhase::Event
            } else {
                fujimod_perf::DevicePhase::Deadline
            },
        );
        let w = &mut self.windows[device];
        let mut cx = Cx::new(host, usize::MAX, 0, device);
        if let Some(token) = token {
            w.device.event(&mut cx, token);
        } else if due {
            w.device.advance(&mut cx);
        }
        let posted = cx.take_posted_writes();
        // Keep the device's stated reason for an unmodeled event or deadline.
        let detail = cx.take_refusal();
        let outcome = if cx.is_unmodeled() {
            Ok(false)
        } else {
            detail.clone().map_or(Ok(true), Err)
        };
        drop(cx);
        drop(started);
        self.known.changed(device);
        self.publication_after(device, publication);
        if outcome != Ok(true) {
            self.skip_refusal(
                host.now(),
                Site {
                    kind: "".into(),
                    device: Some(device),
                    phase: if token.is_some() { "event" } else { "deadline" }.into(),
                    cpu: None,
                    pc: 0,
                    address: None,
                    size: None,
                    write: None,
                    value: token,
                    message: String::new(),
                },
                outcome.err().unwrap_or_else(|| {
                    format!(
                        "device event is unmodeled in {} (token {token:?}): {}",
                        self.windows[device].device.name(),
                        detail.as_deref().unwrap_or("no reason given")
                    )
                }),
            )?;
            return Ok(());
        }
        self.wake_dependents(host, device)?;
        self.perform_posted(host, 0, posted)
    }
    /// Bus-master MMIO writes a device queued with `Cx::post_mmio_write`, performed in
    /// order as host-side accesses (CPU `usize::MAX`, the causing PC when known).
    fn perform_posted(
        &mut self,
        host: &mut dyn Host,
        pc: u64,
        posted: Vec<fujimod_emulator_devices::PostedWrite>,
    ) -> Result<(), String> {
        for write in posted {
            self.access(
                host,
                usize::MAX,
                pc,
                write.address,
                write.size,
                Some(write.value),
            )?;
        }
        Ok(())
    }
    pub fn take_host_requests(&mut self) -> Vec<(usize, HostRequest)> {
        self.pass = None;
        self.known.forget();
        self.windows
            .iter_mut()
            .enumerate()
            .filter_map(|(device, window)| {
                window
                    .device
                    .take_host_request()
                    .map(|request| (device, request))
            })
            .collect()
    }
    pub fn has_host_requests(&self) -> bool {
        self.windows
            .iter()
            .any(|window| window.device.has_host_request())
    }
    pub fn complete_host_request(
        &mut self,
        host: &mut dyn Host,
        device: usize,
        id: u64,
        result: &[u8],
    ) -> Result<(), String> {
        if device >= self.len() {
            return Err("host request targets absent device".into());
        }
        let publication = self.publication_before(device);
        self.touch(device);
        let mut cx = Cx::new(host, usize::MAX, 0, device);
        let result = self.windows[device]
            .device
            .complete_host_request(&mut cx, id, result);
        if !cx.take_posted_writes().is_empty() {
            cx.fail("a host request completion cannot issue bus-master MMIO writes");
        }
        let outcome = Self::outcome(&mut cx);
        drop(cx);
        self.known.changed(device);
        self.publication_after(device, publication);
        result?;
        match outcome {
            Ok(true) => {}
            Ok(false) => return Err("host request completion is unmodeled".into()),
            Err(error) => return Err(error),
        }
        self.wake_dependents(host, device)
    }
    /// A dependent on this bus was woken by a device on another bus.
    pub(super) fn wake_external_dependent(
        &mut self,
        host: &mut dyn Host,
        device: usize,
    ) -> Result<(), String> {
        if device >= self.len() {
            return Err("external dependency targets absent device".into());
        }
        // The wake itself changes nothing here: refresh the dependent's
        // deadline, but owe the other bus a wake only for an effect it ran.
        self.touch_local(device);
        if self
            .deadline(device, host.now())
            .is_some_and(|at| at <= host.now())
            && self.advance_dependency(host, device)?
        {
            self.mark_external(device);
        }
        self.wake_dependents(host, device)
    }
    fn advance_dependency(&mut self, host: &mut dyn Host, id: usize) -> Result<bool, String> {
        let mut cx = Cx::new(host, usize::MAX, 0, id);
        let started = fujimod_perf::device(
            self.perf_device_id(id),
            self.windows[id].device.name(),
            fujimod_perf::DevicePhase::Dependency,
        );
        self.windows[id].device.advance(&mut cx);
        if !cx.take_posted_writes().is_empty() {
            cx.fail("a dependency wakeup cannot issue bus-master MMIO writes");
        }
        let outcome = Self::outcome(&mut cx);
        drop(cx);
        drop(started);
        self.known.changed(id);
        if outcome != Ok(true) {
            self.skip_refusal(
                host.now(),
                Site {
                    kind: "".into(),
                    device: Some(id),
                    phase: "dependency".into(),
                    cpu: None,
                    pc: 0,
                    address: None,
                    size: None,
                    write: None,
                    value: None,
                    message: String::new(),
                },
                outcome
                    .err()
                    .unwrap_or_else(|| "dependent device effect is unmodeled".into()),
            )?;
            return Ok(false);
        }
        Ok(true)
    }
    pub(super) fn wake_dependents(
        &mut self,
        host: &mut dyn Host,
        source: usize,
    ) -> Result<(), String> {
        if self.dependents[source].is_empty() {
            return Ok(());
        }
        self.mark_deferred();
        self.pass = None;
        self.wake_queue.clear();
        self.wake_generation = self.wake_generation.wrapping_add(1);
        if self.wake_generation == 0 {
            self.visited.fill(0);
            self.pass_deadlines.fill((0, None));
            self.wake_generation = 1;
        }
        let generation = self.wake_generation;
        self.wake_queue.push(source);
        self.visited[source] = generation;
        let start = host.now();
        // Only advancing a dependent can move the host clock: ask it again
        // after each advance instead of for every dependent.
        let mut now = start;
        let mut quiet = true;
        // A steady dependent is not due and keeps its deadline. While no
        // dependent is due, the pass skips steady ones and defers its marks.
        let first = source;
        let mut deferred = self.known.steady_holds(start);
        while let Some(source) = self.wake_queue.pop() {
            for index in 0..self.dependents[source].len() {
                let id = self.dependents[source][index];
                if self.visited[id] == generation {
                    continue;
                }
                self.visited[id] = generation;
                if !deferred {
                    self.mark_local(id);
                } else if self.known.steady[id] {
                    continue;
                } else {
                    self.deferred_asked.push(id);
                }
                let deadline = self.deadline(id, now);
                if !deadline.is_some_and(|t| t <= now) {
                    self.pass_deadlines[id] = (generation, deadline);
                } else {
                    if deferred {
                        // Mark the dependents visited so far, in order.
                        deferred = false;
                        for visited in 0..=index {
                            let id = self.dependents[source][visited];
                            if id != first {
                                self.mark_local(id);
                            }
                        }
                    }
                    quiet = false;
                    let advanced = self.advance_dependency(host, id)?;
                    now = host.now();
                    if !advanced {
                        continue;
                    }
                    self.mark_external(id);
                    self.wake_queue.push(id);
                }
            }
        }
        if deferred {
            self.deferred = Some((first, self.known.ended));
        } else {
            self.deferred_asked.clear();
        }
        if quiet && now == start {
            self.pass = Some((generation, start));
        }
        Ok(())
    }
    pub fn changed_deadlines(
        &mut self,
        now: u64,
    ) -> impl Iterator<Item = (usize, Option<u64>)> + '_ {
        // Stable node order retains deadline insertion order for simultaneous
        // changes, independent of which access first marked a node dirty.
        if let Some((_, ended)) = self.deferred
            && !(self.known.steady_holds(now) && self.known.ended == ended)
        {
            self.mark_deferred();
        }
        if self.deferred.take().is_some() {
            // A deferred pass marked every dependent it visited. The steady
            // ones are still steady and would report the deadline their
            // owner has: refresh the marked nodes and the ones it asked.
            for &id in &self.deferred_asked {
                if !self.dirty[id] {
                    self.touched.push(id);
                }
            }
            self.deferred_asked.clear();
            self.touched.sort_unstable();
        } else if self.touched.len() * 4 >= self.dirty.len() {
            // A wake of many dependents (XP4 boards make every model depend on
            // every other) marks most nodes: collect the marks in node order
            // with one pass over the flags instead of sorting them. Each node
            // is written and kept only when marked, without a branch per flag.
            let (touched, dirty) = (&mut self.touched, &self.dirty);
            touched.clear();
            touched.resize(dirty.len(), 0);
            let mut marked = 0;
            for (id, &flag) in dirty.iter().enumerate() {
                touched[marked] = id;
                marked += usize::from(flag);
            }
            touched.truncate(marked);
        } else {
            if self.touched.len() > 1 {
                self.touched.sort_unstable();
            }
        }
        let pass = self
            .pass
            .take()
            .filter(|&(generation, at)| generation == self.wake_generation && at == now)
            .map(|(generation, _)| generation);
        let Self {
            touched,
            dirty,
            windows,
            skipped_deadlines,
            pass_deadlines,
            known,
            external_sources,
            ..
        } = self;
        touched.drain(..).map(move |id| {
            dirty[id] = false;
            let mut current = || {
                known
                    .next(&*windows[id].device, id, now)
                    .filter(|at| *at > now || skipped_deadlines.get(&id) != Some(at))
            };
            let deadline = match pass {
                Some(generation) if pass_deadlines[id].0 == generation => {
                    let checked = pass_deadlines[id].1;
                    debug_assert_eq!(
                        checked,
                        current(),
                        "wake pass deadline of node {id} went stale"
                    );
                    checked
                }
                _ => current(),
            };
            // A mark of an external source must reach its other bus.
            if !external_sources.contains(&id) {
                known.keep(id, now, deadline);
            }
            (id, deadline)
        })
    }
    pub fn set_scene(&mut self, input: &Value) -> Result<(), String> {
        let mut consumed = false;
        self.mark_deferred();
        self.pass = None;
        self.known.forget();
        for (id, w) in self.windows.iter_mut().enumerate() {
            if w.device.set_scene(input)? {
                consumed = true;
                if !self.dirty[id] {
                    self.dirty[id] = true;
                    self.touched.push(id);
                }
            }
        }
        if !consumed {
            return Err("no device consumes scene input".into());
        }
        Ok(())
    }
    pub fn state(&self) -> Value {
        let devices = self.windows.iter().map(|w| {
            let mut value = json!({"windows":w.mappings,"kind":w.device.name(),"native_dependencies":w.native_dependencies});
            value["state"] = w.device.save();
            value
        }).collect();
        let mut state = self.observation();
        state["devices"] = Value::Array(devices);
        state
    }
    pub(super) fn export_state(
        &self,
        sink: &mut dyn fujimod_emulator_devices::state::export::Sink,
    ) -> Result<Value, String> {
        let devices = self
            .windows
            .iter()
            .map(|w| {
                Ok(json!({
                    "windows": w.mappings, "kind": w.device.name(),
                    "native_dependencies": w.native_dependencies,
                    "state": w.device.export_state(sink)?,
                }))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut state = self.observation();
        state["devices"] = Value::Array(devices);
        Ok(state)
    }
    pub(super) fn clock_faults(&self) -> Vec<Value> {
        self.frontier(Some(UNCLOCKED_MMIO))
    }

    fn frontier(&self, kind: Option<&str>) -> Vec<Value> {
        let mut frontier = self
            .unknown
            .iter()
            .filter(|(site, _)| kind.is_none_or(|kind| site.kind == kind))
            .map(|(site, r)| {
                json!({
                    "first":r.first,"count":r.count,"tick":r.tick,"pcs":r.pcs,"model":r.model,
                    "kind":site.kind,"device":site.device,"phase":site.phase,"cpu":site.cpu,
                    "pc":site.pc,"address":site.address,"size":site.size,"write":site.write,
                    "value":site.value,"message":site.message,
                })
            })
            .collect::<Vec<_>>();
        frontier.sort_by_key(|r| r["first"].as_u64().unwrap());
        frontier
    }

    pub(super) fn observation(&self) -> Value {
        json!({"mode":self.mode.name(),
            "unmodeled":self.unknown.iter().filter(|(site,_)|site.kind=="unmodeled-mmio").map(|(site,r)|json!({"address":site.address,"pc":site.pc,"reads":r.reads,"writes":r.writes,"sizes":r.sizes,"cpus":r.cpus,"values":r.values,"values_omitted":r.values_omitted,"reasons":r.reasons})).collect::<Vec<_>>(),"discovery_shadow":self.shadow.iter().collect::<Vec<_>>(),
            "continue_refusals":self.continue_refusals,"frontier":self.frontier(None)})
    }
    pub fn finish(&mut self) -> Result<(), String> {
        self.pass = None;
        self.known.forget();
        for w in &mut self.windows {
            w.device.finish()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn restored_bus_can_enter_mmio_discovery_only_one_way() {
        let strict = Bus::new(Mode::Strict).checkpoint(None).unwrap();
        let mut bus = Bus::new(Mode::Strict);
        bus.restore_checkpoint(&strict).unwrap();
        assert!(bus.continue_refusals(true).is_err());
        bus.enable_mmio_discovery().unwrap();
        assert_eq!(bus.mode(), Mode::Discovery);
        assert!(!bus.cpu_discovery);
        assert!(Bus::new(Mode::Discovery).cpu_discovery);
        assert!(bus.enable_mmio_discovery().is_err());
        bus.access(&mut Services, 0, 0x44, 0x1000, 4, None).unwrap();
        let report = bus.observation();
        assert_eq!(report["continue_refusals"], true);
        assert_eq!(report["frontier"][0]["address"], 0x1000);
        bus.capture_frontier_pcs(&[0x44]);
        let exploratory = bus.checkpoint(None).unwrap();
        assert!(bus.restore_checkpoint(&strict).is_err());
        assert!(
            Bus::new(Mode::Strict)
                .restore_checkpoint(&exploratory)
                .is_err()
        );
    }
    #[test]
    fn artifact_export_uses_direct_device_buffers_instead_of_legacy_json() {
        use super::*;
        use fujimod_emulator_devices::state::export;
        struct LargeBuffer;
        impl Device for LargeBuffer {
            fn name(&self) -> &'static str {
                "large-buffer"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                panic!("observational export")
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {
                panic!("observational export")
            }
            fn save(&self) -> Value {
                panic!("must not allocate the legacy JSON buffer")
            }
            fn export_state(&self, sink: &mut dyn export::Sink) -> Result<Value, String> {
                Ok(json!({"bytes":export::bytes(sink, &[0xab; 1024])?}))
            }
        }
        let mut bus = Bus::new(Mode::Strict);
        bus.register(0x1000, 4, Box::new(LargeBuffer)).unwrap();
        let before = bus.observation();
        let mut sink = fujimod_emulator_devices::test_host::state_export::Memory::default();
        let exported = bus.export_state(&mut sink).unwrap();
        assert_eq!(sink.0, vec![0xab; 1024]);
        assert_eq!(
            sink.expand(exported)["devices"][0]["state"]["bytes"],
            json!(vec![0xab; 1024])
        );
        assert_eq!(bus.observation(), before);
    }
    #[test]
    fn checkpoints_cannot_reclassify_strict_and_discovery_execution() {
        for (mode, saved_mode) in [
            (super::Mode::Strict, super::Mode::Discovery),
            (super::Mode::Discovery, super::Mode::Strict),
        ] {
            let saved = super::Bus::new(saved_mode).checkpoint(None).unwrap();
            let mut target = super::Bus::new(mode);
            let before = target.state();
            assert_eq!(
                target.restore_checkpoint(&saved).unwrap_err(),
                "keyframe execution mode differs"
            );
            assert_eq!(target.state(), before);
        }
    }
    use super::*;
    use fujimod_emulator_devices::Record;
    use std::sync::{Arc, Mutex};

    pub(super) struct Services;
    impl Host for Services {
        fn now(&self) -> u64 {
            7
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {
            panic!("unexpected schedule")
        }
        fn set_irq(&mut self, _: u32, _: bool) {
            panic!("unexpected IRQ")
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            panic!("unexpected IRQ")
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            panic!("unexpected DMA")
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            panic!("unexpected DMA")
        }
        fn record(&mut self, _: Record) {
            panic!("unexpected record")
        }
    }
    #[test]
    fn refresh_after_a_wake_pass_reports_current_deadlines_in_node_order() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        // Dependents read their deadline from a port they share with the
        // source, as XP4 models do; the source's writes move it.
        struct Shared(Arc<AtomicU64>, u64);
        impl Device for Shared {
            fn name(&self) -> &'static str {
                "shared-port"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                0
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, value: u64) {
                self.0.store(value, Relaxed);
            }
            fn next_deadline(&self, _: u64) -> Option<u64> {
                (self.1 != 0).then(|| self.0.load(Relaxed) + self.1)
            }
        }
        let port = Arc::new(AtomicU64::new(100));
        let mut bus = Bus::new(Mode::Strict);
        let ids: Vec<usize> = (0..6u64)
            .map(|n| {
                bus.register(0x1000 * (n + 1), 4, Box::new(Shared(port.clone(), n)))
                    .unwrap()
            })
            .collect();
        for &device in &ids {
            let sources = ids.iter().copied().filter(|&s| s != device).collect();
            bus.native_dependencies(device, sources).unwrap();
        }
        let expect = |port: u64| -> Vec<(usize, Option<u64>)> {
            ids.iter()
                .map(|&id| (id, (id != 0).then_some(port + id as u64)))
                .collect()
        };
        let _ = bus.changed_deadlines(7).count();
        let mut host = Services;
        // A read wakes every other model; the refresh reports what the pass
        // found, in node order.
        bus.access(&mut host, 0, 0, 0x3000, 4, None).unwrap();
        assert_eq!(bus.changed_deadlines(7).collect::<Vec<_>>(), expect(100));
        // A write through the source moves every dependent's deadline.
        bus.access(&mut host, 0, 0, 0x1000, 4, Some(200)).unwrap();
        assert_eq!(bus.changed_deadlines(7).collect::<Vec<_>>(), expect(200));
        // A change after the pass (here an input to one model) makes the
        // refresh ask every touched model again.
        bus.access(&mut host, 0, 0, 0x2000, 4, None).unwrap();
        port.store(300, Relaxed);
        bus.inputs_changed(ids[1]).unwrap();
        assert_eq!(bus.changed_deadlines(7).collect::<Vec<_>>(), expect(300));
        // So does a pass at another tick.
        bus.access(&mut host, 0, 0, 0x2000, 4, None).unwrap();
        port.store(400, Relaxed);
        assert_eq!(bus.changed_deadlines(8).collect::<Vec<_>>(), expect(400));
    }
    #[test]
    fn declared_deadline_inputs_reuse_an_answer_until_an_input_changes() {
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
        // A model's deadline is its own word plus a port that another model
        // writes; each answer it gives is counted.
        struct Model {
            own: u64,
            port: Option<Arc<AtomicU64>>,
            writes_port: bool,
            asked: Arc<AtomicUsize>,
        }
        impl Device for Model {
            fn name(&self) -> &'static str {
                "model"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                0
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, value: u64) {
                match &self.port {
                    Some(port) if self.writes_port => port.store(value, Relaxed),
                    _ => self.own = value,
                }
            }
            fn next_deadline(&self, _: u64) -> Option<u64> {
                self.asked.fetch_add(1, Relaxed);
                let port = self.port.as_ref().map_or(0, |port| port.load(Relaxed));
                (self.own != 0).then_some(self.own + port)
            }
        }
        let port = Arc::new(AtomicU64::new(0));
        let asked: Vec<_> = (0..4).map(|_| Arc::new(AtomicUsize::new(0))).collect();
        let model = |n: usize, own, port: Option<&Arc<AtomicU64>>, writes_port| Model {
            own,
            port: port.cloned(),
            writes_port,
            asked: asked[n].clone(),
        };
        let mut bus = Bus::new(Mode::Strict);
        // 0: own deadline only. 1: own word plus the port 2 writes.
        // 2: writes the port. 3: undeclared, reads the port.
        let ids = [
            bus.register(0x1000, 4, Box::new(model(0, 20, None, false))),
            bus.register(0x2000, 4, Box::new(model(1, 30, Some(&port), false))),
            bus.register(0x3000, 4, Box::new(model(2, 0, Some(&port), true))),
            bus.register(0x4000, 4, Box::new(model(3, 40, Some(&port), false))),
        ]
        .map(Result::unwrap);
        for device in ids {
            let sources = ids.iter().copied().filter(|&s| s != device).collect();
            bus.native_dependencies(device, sources).unwrap();
        }
        bus.deadline_inputs(ids[0], vec![]).unwrap();
        bus.deadline_inputs(ids[1], vec![ids[2]]).unwrap();
        assert!(bus.deadline_inputs(ids[1], vec![ids[1]]).is_err());
        assert!(bus.deadline_inputs(ids[1], vec![9]).is_err());
        let _ = bus.changed_deadlines(7).count();
        // How often the declared models 0 and 1 were asked. Undeclared
        // models are asked on every pass (and by debug checks).
        let counts = || [asked[0].load(Relaxed), asked[1].load(Relaxed)];
        let start = counts();
        let added = |delta: [usize; 2]| [start[0] + delta[0], start[1] + delta[1]];
        let access = |bus: &mut Bus, now: u64, address: u64, value: Option<u64>| {
            bus.access(&mut At(now), 0, 0, address, 4, value).unwrap();
            bus.changed_deadlines(now).collect::<Vec<_>>()
        };
        let deadlines = |own: u64, port: u64| {
            vec![
                (0, Some(own)),
                (1, Some(30 + port)),
                (2, None),
                (3, Some(40 + port)),
            ]
        };
        // A read of the undeclared model asks the declared ones nothing.
        assert_eq!(access(&mut bus, 7, 0x4000, None), deadlines(20, 0));
        assert_eq!(counts(), added([0, 0]));
        // Model 2 writes the port: model 1 lists it as an input.
        assert_eq!(access(&mut bus, 7, 0x3000, Some(5)), deadlines(20, 5));
        assert_eq!(counts(), added([0, 1]));
        // A write to model 0 asks it again, and no other declared model.
        assert_eq!(access(&mut bus, 7, 0x1000, Some(25)), deadlines(25, 5));
        assert_eq!(counts(), added([1, 1]));
        // Once the clock reaches an answer (model 0's 25, not model 1's 35),
        // that model is asked again.
        assert_eq!(access(&mut bus, 30, 0x4000, None), deadlines(25, 5));
        let reached = counts();
        assert!(reached[0] > start[0] + 1);
        assert_eq!(reached[1], start[1] + 1);
        // Typed access to a model forgets every answer.
        bus.device_dyn_mut(ids[3]).unwrap();
        assert_eq!(access(&mut bus, 30, 0x4000, None), deadlines(25, 5));
        assert_eq!(counts()[1], reached[1] + 1);
    }
    #[test]
    fn steady_deadlines_leave_marks_and_owner_deadlines_as_asking_every_model_does() {
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
        // The models of `declared_deadline_inputs_reuse_an_answer_until_an_input_changes`.
        struct Model {
            own: u64,
            port: Option<Arc<AtomicU64>>,
            writes_port: bool,
            asked: Arc<AtomicUsize>,
        }
        impl Device for Model {
            fn name(&self) -> &'static str {
                "model"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                0
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, value: u64) {
                match &self.port {
                    Some(port) if self.writes_port => port.store(value, Relaxed),
                    _ => self.own = value,
                }
            }
            fn next_deadline(&self, _: u64) -> Option<u64> {
                self.asked.fetch_add(1, Relaxed);
                let port = self.port.as_ref().map_or(0, |port| port.load(Relaxed));
                (self.own != 0).then_some(self.own + port)
            }
        }
        // One bus whose owner keeps the reported deadlines, and one that asks
        // every model on every pass; the same accesses reach both.
        // One bus whose owner keeps the reported deadlines, and one that asks
        // every model on every pass; the same steps reach both.
        let mut sides = [true, false].map(|keeps| {
            let port = Arc::new(AtomicU64::new(0));
            let asked = Arc::new(AtomicUsize::new(0));
            let model = |own, port: Option<&Arc<AtomicU64>>, writes_port| Model {
                own,
                port: port.cloned(),
                writes_port,
                asked: asked.clone(),
            };
            let mut bus = Bus::new(Mode::Strict);
            let ids = [
                bus.register(0x1000, 4, Box::new(model(20, None, false))),
                bus.register(0x2000, 4, Box::new(model(30, Some(&port), false))),
                bus.register(0x3000, 4, Box::new(model(0, Some(&port), true))),
                bus.register(0x4000, 4, Box::new(model(40, Some(&port), false))),
            ]
            .map(Result::unwrap);
            for device in ids {
                let sources = ids.iter().copied().filter(|&s| s != device).collect();
                bus.native_dependencies(device, sources).unwrap();
            }
            bus.deadline_inputs(ids[0], vec![]).unwrap();
            bus.deadline_inputs(ids[1], vec![ids[2]]).unwrap();
            bus.deadline_inputs(ids[2], vec![]).unwrap();
            if keeps {
                bus.owner_keeps_deadlines();
            }
            (bus, vec![None; 4])
        });
        type Step<'a> = &'a dyn Fn(&mut Bus, &mut Vec<Option<u64>>, u64);
        // Their marks, visits and the changes their owners make must agree.
        let step = |sides: &mut [(Bus, Vec<Option<u64>>); 2], now: u64, f: Step<'_>| {
            let mut seen = vec![];
            for (bus, kept) in sides.iter_mut() {
                f(bus, kept, now);
                let marks = (bus.marks(), bus.visited.clone(), bus.wake_generation);
                let mut changed = vec![];
                for (id, at) in bus.changed_deadlines(now) {
                    if kept[id] != at {
                        kept[id] = at;
                        changed.push((id, at));
                    }
                }
                seen.push((marks, changed, kept.clone()));
            }
            assert_eq!(seen[0], seen[1], "at {now}");
            seen.remove(0).1
        };
        let access = |address: u64, value: Option<u64>| {
            move |bus: &mut Bus, _: &mut Vec<Option<u64>>, now: u64| {
                bus.access(&mut At(now), 0, 0, address, 4, value).unwrap();
            }
        };
        assert_eq!(
            step(&mut sides, 7, &|_, _, _| ()),
            [(0, Some(20)), (1, Some(30)), (3, Some(40))]
        );
        assert_eq!(sides[0].0.known.steady, [true, true, true, false]);
        assert_eq!(sides[1].0.known.steady, [false; 4]);
        // A read of the undeclared model: its pass skips every declared one.
        assert_eq!(step(&mut sides, 7, &access(0x4000, None)), []);
        // A checkpoint between a pass and its refresh holds the same marks
        // (`marks`), and a later pass adds its own after them.
        for (bus, _) in &mut sides {
            bus.access(&mut At(7), 0, 0, 0x4000, 4, None).unwrap();
        }
        assert!(sides[0].0.deferred.is_some());
        assert_eq!(sides[0].0.marks(), sides[1].0.marks());
        assert_eq!(step(&mut sides, 7, &|_, _, _| ()), []);
        // The port changes model 1 and the undeclared model 3.
        assert_eq!(
            step(&mut sides, 8, &access(0x3000, Some(5))),
            [(1, Some(35)), (3, Some(45))]
        );
        assert_eq!(
            step(&mut sides, 9, &access(0x1000, Some(25))),
            [(0, Some(25))]
        );
        // The clock reaches model 0's deadline, which the owner then fires.
        step(&mut sides, 26, &access(0x4000, None));
        step(&mut sides, 27, &|bus, kept, now| {
            kept[0] = None;
            bus.event(&mut At(now), 0, None).unwrap();
        });
        step(&mut sides, 28, &|bus, _, _| {
            bus.device_dyn_mut(3).unwrap();
        });
        step(&mut sides, 29, &access(0x2000, None));
        assert_eq!(
            step(&mut sides, 29, &access(0x1000, Some(100))),
            [(0, Some(100))]
        );
        // The owner drops what it kept; the next refresh reports it again.
        step(&mut sides, 29, &|bus, kept, _| {
            kept.fill(None);
            bus.owner_cleared_deadlines();
        });
        assert_eq!(
            step(&mut sides, 30, &access(0x4000, None)),
            [(0, Some(100)), (1, Some(35)), (3, Some(45))]
        );
    }
    /// A host at a chosen tick.
    struct At(u64);
    impl Host for At {
        fn now(&self) -> u64 {
            self.0
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {
            panic!("unexpected schedule")
        }
        fn set_irq(&mut self, _: u32, _: bool) {
            panic!("unexpected IRQ")
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            panic!("unexpected IRQ")
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            panic!("unexpected DMA")
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            panic!("unexpected DMA")
        }
        fn record(&mut self, _: Record) {
            panic!("unexpected record")
        }
    }
    #[test]
    fn projected_read_declines_when_it_would_change_a_dependency_deadline() {
        struct Probe(bool);
        impl Device for Probe {
            fn name(&self) -> &'static str {
                "projected-deadline-probe"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                7
            }
            fn read_without_advance(&self, _: u64, _: u8, _: u64) -> Option<u64> {
                (!self.0).then_some(7)
            }
            fn projected_value_until(
                &self,
                _: u64,
                _: u8,
            ) -> Option<fujimod_emulator_devices::bus::ReadValidity> {
                (!self.0).then_some(fujimod_emulator_devices::bus::ReadValidity {
                    before: 200,
                    countdown_expiry: None,
                })
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
            fn next_deadline(&self, now: u64) -> Option<u64> {
                self.0.then_some(100 + now)
            }
        }

        let mut bus = Bus::new(Mode::Strict);
        let source = bus.register(0x1000, 4, Box::new(Probe(false))).unwrap();
        let dependent = bus.register(0x2000, 4, Box::new(Probe(true))).unwrap();
        bus.native_dependencies(dependent, vec![source]).unwrap();
        let _ = bus.changed_deadlines(0).count();
        let before = bus.wake_generation;
        let read = bus.project_read(0x1000, 4, 0, &[None, Some(100)]).unwrap();
        assert_eq!((read.value, read.valid_before), (7, 0));
        assert_eq!(bus.wake_generation, before + 1);
        assert_eq!(bus.visited, [before + 1; 2]);
        assert!(bus.touched.is_empty());
        assert!(bus.project_read(0x1000, 4, 1, &[None, Some(100)]).is_none());
        assert_eq!(bus.wake_generation, before + 1);
        assert!(bus.touched.is_empty());
    }
    #[test]
    fn state_capture_uses_complete_device_state_without_building_diagnostic_summaries() {
        struct Complete;
        impl Device for Complete {
            fn name(&self) -> &'static str {
                "complete"
            }
            fn save(&self) -> Value {
                panic!("discarded diagnostic allocation")
            }
            fn checkpoint(
                &self,
            ) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
                fujimod_emulator_devices::checkpoint::Checkpoint::encode(
                    "complete",
                    &json!({"payload":[1,2,3],"pending":7}),
                )
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                unreachable!()
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {
                unreachable!()
            }
        }
        let mut bus = Bus::new(Mode::Strict);
        bus.register(0x1000, 4, Box::new(Complete)).unwrap();
        let state = bus.state_capture().unwrap();
        assert_eq!(state.devices.len(), 1);
        assert_eq!(state.devices[0].kind, "complete");
        assert_eq!(
            state.devices[0].checkpoint,
            fujimod_emulator_devices::checkpoint::Checkpoint::encode(
                "complete",
                &json!({"payload":[1,2,3],"pending":7})
            )
            .unwrap()
        );
        assert!(state.skipped_deadlines.is_empty());
        assert_eq!(state.touched, bus.touched);
        assert_eq!(state.dirty, bus.dirty);
        assert_eq!(state.wake_queue, bus.wake_queue);

        struct Incomplete;
        impl Device for Incomplete {
            fn name(&self) -> &'static str {
                "incomplete"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                unreachable!()
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {
                unreachable!()
            }
        }
        bus.register(0x2000, 4, Box::new(Incomplete)).unwrap();
        assert!(bus.state_capture().unwrap_err().contains("incomplete"));
    }

    #[test]
    fn graph_domains_partition_devices_and_keep_cross_domain_dependencies() {
        struct Sink;
        impl Device for Sink {
            fn name(&self) -> &'static str {
                "sink"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                0
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
        }
        let mut graph = fujimod_emulator_devices::graph::DeviceGraph::new();
        let encoder = graph.attach(Box::new(Sink));
        let gpio = graph.register(0x1000, 0x10, Box::new(Sink)).unwrap();
        graph.register(0x2000, 0x10, Box::new(Register(7))).unwrap();
        graph.assign_domain(0x1000, 0x10, "m4").unwrap();
        graph.depend_on(gpio, vec![encoder]).unwrap();
        let buses = Bus::from_graph(Mode::Strict, graph).unwrap();
        assert_eq!(buses.shared.len(), 2);
        assert_eq!(buses.domains["m4"].len(), 1);
        assert_eq!(buses.shared.perf_device_id(0), 0);
        assert_eq!(buses.shared.perf_device_id(1), 1);
        assert_eq!(buses.domains["m4"].perf_device_id(0), 2);
        assert_eq!(
            buses.slots,
            [
                DeviceSlot {
                    domain: None,
                    device: 0,
                },
                DeviceSlot {
                    domain: Some("m4".into()),
                    device: 0,
                },
                DeviceSlot {
                    domain: None,
                    device: 1,
                },
            ]
        );
        // The encoder's wake of the domain GPIO is a link, not a dropped
        // dependency, and the shared bus records that it owes the relay.
        assert_eq!(
            buses.links,
            [BusLink {
                source: DeviceSlot {
                    domain: None,
                    device: 0,
                },
                dependent: DeviceSlot {
                    domain: Some("m4".into()),
                    device: 0,
                },
            }]
        );
        let (mut shared, seed, slots) = crate::board::domain::seed("m4", buses).unwrap();
        assert_eq!(slots.len(), 3);
        let seed = seed.expect("the graph selects the m4 domain");
        assert_eq!(seed.device_count(), 1);
        shared.inputs_changed(0).unwrap();
        assert_eq!(shared.take_external_wakes(), [0]);
        assert!(shared.contains(0x2000, 4));
        assert!(!shared.contains(0x1000, 4));
    }

    #[test]
    fn a_quiet_cross_domain_wake_does_not_echo_back_across_the_link() {
        // Two models that consume each other's state across a domain
        // boundary (an SPI controller and the peer on its lines) wake each
        // other through the relay. A wake that changes nothing on this bus
        // must not owe the other bus a wake, or the relay passes the same
        // wake back and forth until its pass bound on every board turn.
        struct Peer(bool);
        impl Device for Peer {
            fn name(&self) -> &'static str {
                "peer"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                0
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
            fn next_deadline(&self, now: u64) -> Option<u64> {
                self.0.then_some(now)
            }
            fn advance(&mut self, _: &mut Cx<'_>) {
                self.0 = false;
            }
        }
        let mut graph = fujimod_emulator_devices::graph::DeviceGraph::new();
        let domain = graph.register(0x1000, 0x10, Box::new(Peer(false))).unwrap();
        let shared = graph.register(0x2000, 0x10, Box::new(Peer(false))).unwrap();
        graph.assign_domain(0x1000, 0x10, "m4").unwrap();
        graph.depend_on(domain, vec![shared]).unwrap();
        graph.depend_on(shared, vec![domain]).unwrap();
        let buses = Bus::from_graph(Mode::Strict, graph).unwrap();
        let (mut bus, _seed, _slots) = crate::board::domain::seed("m4", buses).unwrap();
        bus.take_external_wakes();
        bus.wake_external_dependent(&mut Services, 0).unwrap();
        assert!(bus.take_external_wakes().is_empty());
        // A wake that runs the model's due effect still reaches the other bus.
        bus.device_mut::<Peer>(0).unwrap().0 = true;
        bus.wake_external_dependent(&mut Services, 0).unwrap();
        assert_eq!(bus.take_external_wakes(), [0]);
    }

    struct Register(u64);
    impl Device for Register {
        fn name(&self) -> &'static str {
            "register"
        }
        fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
            self.0
        }
        fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, value: u64) {
            self.0 = value;
        }
    }

    #[cfg(not(target_os = "emscripten"))]
    #[test]
    fn worker_device_loan_keeps_clock_gated_buses_on_the_board() {
        use fujimod_emulator_devices::graph::DeviceGraph;

        let mut graph = DeviceGraph::new();
        let gated = graph.register(0x1000, 4, Box::new(Register(7))).unwrap();
        graph.register(0x2000, 4, Box::new(Register(0))).unwrap();
        graph
            .gate_mmio(
                gated,
                ClockGate {
                    block: "test register".into(),
                    mapping: Mapping {
                        base: 0x1000,
                        size: 4,
                    },
                    stall: true,
                },
            )
            .unwrap();
        let mut bus = Bus::from_graph_one_bus(Mode::Strict, graph).unwrap();

        assert!(!bus.try_lend_worker_devices());
        assert!(
            bus.windows
                .iter()
                .all(|window| window.device.board.is_some())
        );
    }

    /// A bus master that, on any write, queues two writes to another window.
    struct Master;
    impl Device for Master {
        fn name(&self) -> &'static str {
            "master"
        }
        fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
            0
        }
        fn write(&mut self, cx: &mut Cx<'_>, _: u64, _: u8, value: u64) {
            cx.post_mmio_write(0x2000, 4, value);
            cx.post_mmio_write(0x2000, 4, value + 1);
        }
    }

    #[test]
    fn posted_mmio_writes_reach_their_target_in_order_after_the_access() {
        let mut bus = Bus::new(Mode::Strict);
        bus.register(0x1000, 4, Box::new(Master)).unwrap();
        let target = bus.register(0x2000, 4, Box::new(Register(0))).unwrap();
        bus.observe_transactions(Some(8));
        bus.access(&mut Services, 0, 0x40, 0x1000, 4, Some(5))
            .unwrap();
        assert_eq!(bus.device::<Register>(target).unwrap().0, 6);
        let (rows, _) = bus.transactions();
        let order: Vec<_> = rows.iter().map(|t| (t.cpu, t.address, t.value)).collect();
        // The nested writes complete before the causing access is logged.
        assert_eq!(
            order,
            [
                (usize::MAX, 0x2000, 5),
                (usize::MAX, 0x2000, 6),
                (0, 0x1000, 5)
            ]
        );
    }

    #[test]
    fn a_posted_write_to_an_unowned_address_stops_strict_execution() {
        let mut bus = Bus::new(Mode::Strict);
        bus.register(0x1000, 4, Box::new(Master)).unwrap();
        let error = bus
            .access(&mut Services, 0, 0x40, 0x1000, 4, Some(5))
            .unwrap_err();
        assert!(error.contains("0x2000"), "{error}");
    }

    struct Transport {
        writes: u32,
        continuations: u32,
    }
    impl Device for Transport {
        fn name(&self) -> &'static str {
            "transport"
        }
        fn read(&mut self, cx: &mut Cx<'_>, _: u64, _: u8) -> u64 {
            cx.unsupported("unbound part");
            0
        }
        fn write(&mut self, cx: &mut Cx<'_>, _: u64, _: u8, _: u64) {
            self.writes += 1;
            cx.unsupported("unbound part");
        }
        fn access_contract(&self, _: u64, _: u8, _: Option<u64>) -> Option<String> {
            Some("unbound part".into())
        }
        fn discovery_access(
            &mut self,
            _: &mut Cx<'_>,
            _: u64,
            _: u8,
            _: Option<u64>,
        ) -> Option<u64> {
            self.continuations += 1;
            Some(7)
        }
        fn save(&self) -> Value {
            json!({"writes":self.writes,"continuations":self.continuations})
        }
    }
    #[test]
    fn transport_continuations_are_explicit_discovery_and_keep_the_unsupported_ledger() {
        let mut strict = Bus::new(Mode::Strict);
        let mut discovery = Bus::new(Mode::Discovery);
        for bus in [&mut strict, &mut discovery] {
            bus.register(
                0x1000,
                4,
                Box::new(Transport {
                    writes: 0,
                    continuations: 0,
                }),
            )
            .unwrap();
        }
        assert!(
            strict
                .access(&mut Services, 0, 0x80, 0x1000, 4, Some(19))
                .is_err()
        );
        assert_eq!(
            strict.state()["devices"][0]["state"],
            json!({"writes":1,"continuations":0})
        );
        assert_eq!(
            discovery
                .access(&mut Services, 1, 0x88, 0x1000, 4, Some(19))
                .unwrap(),
            7
        );
        assert_eq!(
            discovery
                .access(&mut Services, 1, 0x8c, 0x1000, 4, None)
                .unwrap(),
            7
        );
        let state = discovery.state();
        assert_eq!(
            state["devices"][0]["state"],
            json!({"writes":0,"continuations":2})
        );
        assert_eq!(state["unmodeled"][0]["writes"], 1);
        assert_eq!(state["unmodeled"][1]["reads"], 1);
        assert_eq!(state["unmodeled"][0]["reasons"], json!(["unbound part"]));
    }

    #[test]
    fn bounded_transaction_observation_preserves_dispatch_and_records_refusals() {
        let mut plain = Bus::new(Mode::Strict);
        let mut observed = Bus::new(Mode::Strict);
        for bus in [&mut plain, &mut observed] {
            bus.register(0x1000, 4, Box::new(Register(5))).unwrap();
        }
        observed.observe_transactions(Some(3));
        for (pc, address, value) in [
            (0x20, 0x1000, None),
            (0x24, 0x1000, Some(19)),
            (0x28, 0x2000, None),
            (0x2c, 0x1000, None),
        ] {
            let a = plain.access(&mut Services, 1, pc, address, 4, value);
            let b = observed.access(&mut Services, 1, pc, address, 4, value);
            assert_eq!(a, b);
            assert_eq!(plain.state(), observed.state());
        }
        let (rows, omitted) = observed.transactions();
        assert_eq!(rows.len(), 3);
        assert_eq!(omitted, 1);
        assert_eq!(
            (rows[0].cpu, rows[0].pc, rows[0].address, rows[0].value),
            (1, 0x20, 0x1000, 5)
        );
        assert_eq!((rows[1].operation.as_ref(), rows[1].value), ("write", 19));
        assert!(!rows[2].accepted);
        assert_eq!(observed.transactions().0.len(), 3);
        observed.observe_transactions(None);
        assert!(observed.transactions().0.is_empty());
        assert_eq!(plain.state(), observed.state());
    }

    #[test]
    fn device_dispatch_observations_never_enter_guest_or_device_state() {
        let mut plain = Bus::new(Mode::Strict);
        let mut observed = Bus::new(Mode::Strict);
        plain.measure_accesses = false;
        observed.measure_accesses = true;
        for bus in [&mut plain, &mut observed] {
            bus.register(0x1000, 4, Box::new(Register(5))).unwrap();
        }
        for value in [None, Some(19), None] {
            assert_eq!(
                plain.access(&mut Services, 0, 0, 0x1000, 4, value),
                observed.access(&mut Services, 0, 0, 0x1000, 4, value)
            );
            assert_eq!(plain.state(), observed.state());
        }
        observed
            .finish_published_read(&mut Services, 0x1000, 4)
            .unwrap();
        plain
            .finish_published_read(&mut Services, 0x1000, 4)
            .unwrap();
        assert_eq!(plain.state(), observed.state());
        assert!(plain.device_costs(None).is_empty());
        let report = observed.device_costs(None);
        assert_eq!(report.len(), 1);
        assert_eq!(report[0].base, Some(0x1000));
        assert_eq!(report[0].accesses, 4);
        assert_eq!(report[0].samples, 1);
    }

    #[test]
    fn page_dispatch_preserves_subpage_ranges_cross_page_accesses_and_high_addresses() {
        let mut bus = Bus::new(Mode::Strict);
        bus.register(0x1ffc, 8, Box::new(Register(11))).unwrap();
        bus.register(0x2004, 4, Box::new(Register(22))).unwrap();
        bus.register(0x1_0000_2004, 4, Box::new(Register(33)))
            .unwrap();
        let mut host = Services;
        for (address, size, expected) in [
            (0x1ffc, 8, 11),
            (0x2000, 4, 11),
            (0x2004, 4, 22),
            (0x1_0000_2004, 4, 33),
        ] {
            assert_eq!(
                bus.access(&mut host, 0, 0, address, size, None).unwrap(),
                expected
            );
        }
        for address in [0x1ff8, 0x2008, 0x1_0000_2000, u64::MAX - 3] {
            assert!(
                bus.access(&mut host, 0, 0, address, 8, None)
                    .unwrap_err()
                    .contains("unmodeled MMIO")
            );
        }
        assert!(bus.access(&mut host, 0, 0, 0x2000, 8, None).is_err());
        assert!(bus.register(0x2003, 1, Box::new(Register(0))).is_err());
    }

    #[test]
    fn halfword_publications_fit_narrow_windows_and_rebase_at_two_byte_offsets() {
        use std::sync::{Arc, atomic::AtomicU16};
        struct Halfword;
        impl Device for Halfword {
            fn name(&self) -> &'static str {
                "halfword-snapshot"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                7
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
            fn fast_reads(&self, _: u64, _: u64) -> Vec<FastReadWord> {
                vec![FastReadWord::atomic_u16(0, Arc::new(AtomicU16::new(7)))]
            }
        }
        let mut bus = Bus::new(Mode::Strict);
        bus.register(0x1002, 2, Box::new(Halfword)).unwrap();
        let words = bus.fast_reads(0x1000, 4);
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].0, 2);
        assert_eq!(words[0].1.width(), 2);
        assert_eq!(bus.fast_reads(0x1002, 2).len(), 1);
        assert!(bus.fast_reads(0x1000, 3).is_empty());
        assert!(bus.fast_reads(0x1003, 2).is_empty());
    }

    #[test]
    fn pure_read_snapshots_rebase_from_their_device_windows() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicU32;

        struct Snapshot(Arc<AtomicU32>);
        impl Device for Snapshot {
            fn name(&self) -> &'static str {
                "snapshot"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                0
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
            fn fast_reads(&self, base: u64, size: u64) -> Vec<FastReadWord> {
                let offset = match base {
                    0x1000 => 0x10,
                    0x9000 => 4,
                    _ => return Vec::new(),
                };
                if offset + 4 > size {
                    return Vec::new();
                }
                vec![FastReadWord::atomic_u32(offset, self.0.clone())]
            }
        }

        let value = Arc::new(AtomicU32::new(7));
        let mut bus = Bus::new(Mode::Strict);
        bus.register_windows(
            vec![
                Mapping {
                    base: 0x1000,
                    size: 0x20,
                },
                Mapping {
                    base: 0x9000,
                    size: 0x20,
                },
            ],
            Box::new(Snapshot(value.clone())),
        )
        .unwrap();

        let whole = bus.fast_reads(0x1000, 0x20);
        assert_eq!(whole.len(), 1);
        assert_eq!(whole[0].0, 0x10);
        assert!(matches!(
            &whole[0].1,
            FastReadValue::AtomicU32(snapshot) if Arc::ptr_eq(snapshot, &value)
        ));

        let subrange = bus.fast_reads(0x1008, 0x10);
        assert_eq!(subrange.len(), 1);
        assert_eq!(subrange[0].0, 8);
        assert!(matches!(
            &subrange[0].1,
            FastReadValue::AtomicU32(snapshot) if Arc::ptr_eq(snapshot, &value)
        ));

        let second = bus.fast_reads(0x9000, 0x20);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].0, 4);
        assert!(matches!(
            &second[0].1,
            FastReadValue::AtomicU32(snapshot) if Arc::ptr_eq(snapshot, &value)
        ));
        let register_slice = bus.fast_reads(0x9004, 4);
        assert_eq!(register_slice.len(), 1);
        assert_eq!(register_slice[0].0, 0);
        assert!(bus.fast_reads(0x9008, 4).is_empty());
    }

    #[test]
    fn disjoint_windows_share_state_and_one_deadline_slot_without_claiming_gaps() {
        let mut graph = fujimod_emulator_devices::graph::DeviceGraph::new();
        graph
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
                        base: 0x9000,
                        size: 4,
                    },
                ],
                Box::new(Register(11)),
            )
            .unwrap();
        let mut bus = Bus::from_graph(Mode::Strict, graph).unwrap().shared;
        assert_eq!(bus.len(), 1);
        assert_eq!(bus.pages[&0][1], vec![0]);
        bus.access(&mut Services, 0, 0, 0x1010, 4, Some(22))
            .unwrap();
        for address in [0x1000, 0x1010, 0x9000] {
            assert_eq!(
                bus.access(&mut Services, 0, 0, address, 4, None).unwrap(),
                22
            );
        }
        assert!(bus.access(&mut Services, 0, 0, 0x1000, 8, None).is_err());
        assert!(bus.access(&mut Services, 0, 0, 0x1004, 4, None).is_err());
        assert_eq!(
            bus.changed_deadlines(7).collect::<Vec<_>>(),
            vec![(0, None)]
        );
    }

    #[test]
    fn dependent_cycles_wake_once_and_access_buffers_retain_capacity() {
        struct Due {
            due: bool,
            calls: Arc<Mutex<Vec<usize>>>,
        }
        impl Device for Due {
            fn name(&self) -> &'static str {
                "due"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                0
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
            fn next_deadline(&self, now: u64) -> Option<u64> {
                self.due.then_some(now)
            }
            fn advance(&mut self, cx: &mut Cx<'_>) {
                if self.due {
                    self.due = false;
                    self.calls.lock().unwrap().push(cx.device);
                }
            }
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut bus = Bus::new(Mode::Strict);
        for i in 0..3 {
            bus.register(
                0x1000 + i * 4,
                4,
                Box::new(Due {
                    due: true,
                    calls: calls.clone(),
                }),
            )
            .unwrap();
        }
        bus.native_dependencies(1, vec![0]).unwrap();
        bus.native_dependencies(2, vec![1]).unwrap();
        bus.native_dependencies(0, vec![2]).unwrap();
        assert_eq!(
            bus.changed_deadlines(7).collect::<Vec<_>>(),
            vec![(0, Some(7)), (1, Some(7)), (2, Some(7))]
        );
        let capacity = (bus.touched.capacity(), bus.wake_queue.capacity());
        bus.access(&mut Services, 0, 0, 0x1000, 4, None).unwrap();
        assert_eq!(*calls.lock().unwrap(), vec![0, 1, 2]);
        assert_eq!(
            bus.changed_deadlines(7).collect::<Vec<_>>(),
            vec![(0, None), (1, None), (2, None)]
        );
        for _ in 0..100 {
            bus.access(&mut Services, 0, 0, 0x1000, 4, None).unwrap();
        }
        assert_eq!(
            bus.changed_deadlines(7).collect::<Vec<_>>(),
            vec![(0, None), (1, None)]
        );
        assert_eq!(
            capacity,
            (bus.touched.capacity(), bus.wake_queue.capacity())
        );
        // Replacing a wiring edge removes its former reverse connection.
        bus.native_dependencies(1, vec![2]).unwrap();
        bus.access(&mut Services, 0, 0, 0x1000, 4, None).unwrap();
        assert_eq!(
            bus.changed_deadlines(7).collect::<Vec<_>>(),
            vec![(0, None)]
        );
    }
}

#[cfg(test)]
mod discovery_tests {
    use super::tests::Services;
    use super::*;
    struct Missing;
    impl Device for Missing {
        fn name(&self) -> &'static str {
            "missing"
        }
        fn read(&mut self, cx: &mut Cx<'_>, _: u64, _: u8) -> u64 {
            cx.unsupported("unimplemented electrical response");
            99
        }
        fn write(&mut self, cx: &mut Cx<'_>, _: u64, _: u8, _: u64) {
            cx.unsupported("unimplemented electrical response");
        }
    }
    struct Failed;
    impl Device for Failed {
        fn name(&self) -> &'static str {
            "failed"
        }
        fn read(&mut self, cx: &mut Cx<'_>, _: u64, _: u8) -> u64 {
            cx.fail("DMA buffer is not mapped");
            0
        }
        fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
    }
    #[test]
    fn discovery_retains_unsupported_evidence_and_byte_addressed_shadows_but_not_operational_failures()
     {
        for modeled in [false, true] {
            let mut bus = Bus::new(Mode::Discovery);
            if modeled {
                bus.register(0x1000, 16, Box::new(Missing)).unwrap();
            }
            assert_eq!(
                bus.access(&mut Services, 0, 0x44, 0x1000, 4, None).unwrap(),
                0
            );
            bus.access(&mut Services, 1, 0x48, 0x1000, 4, Some(0xaabbccdd))
                .unwrap();
            bus.access(&mut Services, 1, 0x4c, 0x1001, 1, Some(0x77))
                .unwrap();
            assert_eq!(
                bus.access(&mut Services, 0, 0x50, 0x1000, 4, None).unwrap(),
                0xaabb77dd
            );
            assert_eq!(
                bus.access(&mut Services, 0, 0x54, 0x1002, 2, None).unwrap(),
                0xaabb
            );
            let state = bus.state();
            assert_eq!(state, bus.state());
            assert_eq!(state["unmodeled"].as_array().unwrap().len(), 5);
            assert_eq!(state["unmodeled"][1]["cpus"], json!([1]));
            assert_eq!(
                state["unmodeled"][0]["reasons"],
                json!([if modeled {
                    "unimplemented electrical response"
                } else {
                    "unowned MMIO"
                }])
            );
            bus.register(0x2000, 4, Box::new(Failed)).unwrap();
            assert_eq!(
                bus.access(&mut Services, 0, 0x58, 0x2000, 4, None)
                    .unwrap_err(),
                "DMA buffer is not mapped"
            );
            assert!(
                bus.access(&mut Services, 0, 0, u64::MAX, 2, Some(0))
                    .is_err()
            );
        }
    }
}
