//! Python client and transitional devices on the shared runtime.
use fujimod_catalog_configuration::RunEngine;
mod boot;
mod camera;
mod checkpoint;
mod context;
mod loops;
mod observation;
mod xp4;
mod xp5;
mod xpp;
pub use checkpoint::Checkpoint;
use fujimod_emulator_ip::usb::dwc3::Dwc3;
/// A scanout frame: (output, sequence, width, height, RGBA bytes).
type Frame<'py> = (usize, u64, u32, u32, Bound<'py, PyBytes>);
use fujimod_python_base::xp4_backend;
mod device;
use fujimod_emulator_preparation as preparation;
mod run;
mod storage;
use device::{Adapters, Failures, Object};
use fujimod_emulator::board::{
    Board as ExecutionBoard, InterruptMap,
    bus::{Bus, Mode},
    factory,
};
use fujimod_emulator_cpu::{Register, arm};
use fujimod_emulator_exr2_plan::Plan;
use pyo3::{
    exceptions::{PyRuntimeError, PyValueError},
    prelude::*,
    pyclass::{PyTraverseError, PyVisit},
    types::{PyBytes, PyDict},
};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

fn error(message: String) -> PyErr {
    fujimod_python_base::error(message)
}
fn json<T: serde::de::DeserializeOwned>(value: &str) -> PyResult<T> {
    serde_json::from_str(value).map_err(|e| PyValueError::new_err(e.to_string()))
}

// One value per board, so the variant size difference costs nothing.
#[allow(clippy::large_enum_variant)]
enum Backend {
    Graph(fujimod_emulator_session::Session),
    /// A camera one of the camera layers opened, with the request needed to
    /// power it on again.
    Camera(Box<camera::CameraBoard>),
    Xp5(Box<xp5::Opened>),
    Xp4(Box<xp4_backend::Opened>),
}

/// Optional interrupt controller admission for a device-free board.
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum InterruptAdmission {
    GicV3 {
        distributor: u64,
        redistributor: u64,
        stride: u64,
        cores: usize,
        lines: usize,
        /// The implemented Security states; one unless declared as two.
        #[serde(default)]
        security_states: fujimod_emulator_devices::gic::SecurityStates,
    },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceFreeBoard {
    kind: String,
    #[serde(default)]
    interrupts: Option<InterruptAdmission>,
}

/// Lend the session of a Python `Board` to another binding crate.
pub(crate) fn borrow_session(
    board: &Bound<'_, PyAny>,
    call: &mut dyn FnMut(&mut fujimod_emulator_session::Session) -> PyResult<()>,
) -> PyResult<()> {
    let mut board = board.cast::<Board>()?.try_borrow_mut()?;
    call(board.session_mut()?)
}

#[pyclass(unsendable, module = "fujimod._native.emulator")]
pub struct Board {
    driver: Option<Box<fujimod_emulator::board::harness::Session>>,
    memory_watch: Option<Box<fujimod_emulator::board::observation::MemoryWatch>>,
    function_watch: Option<Box<fujimod_emulator::board::observation::FunctionWatch>>,
    instruction_points:
        BTreeMap<usize, Box<fujimod_emulator::board::observation::InstructionPoints>>,
    backend: Option<Backend>,
    objects: BTreeMap<String, Arc<Object>>,
    failures: Failures,
    read_limit: usize,
    last_continuation_stop: Option<fujimod_emulator::board::continuation::ContinuationStop>,
}
impl Board {
    /// The Python board that owns a session built elsewhere, such as the
    /// camera builder's open.
    pub(super) fn from_graph_session(
        session: fujimod_emulator_session::Session,
        read_limit: usize,
    ) -> Self {
        Self {
            driver: None,
            memory_watch: None,
            function_watch: None,
            instruction_points: BTreeMap::new(),
            backend: Some(Backend::Graph(session)),
            objects: BTreeMap::new(),
            failures: Failures::default(),
            read_limit,
            last_continuation_stop: None,
        }
    }
    /// The Python board that owns a camera the emulator layer opened.
    pub(super) fn from_emulator(opened: fujimod_emulator_camera::Opened) -> Self {
        let read_limit = opened.camera.read_limit;
        Self {
            driver: None,
            memory_watch: None,
            function_watch: None,
            instruction_points: BTreeMap::new(),
            backend: Some(Backend::Camera(Box::new(camera::CameraBoard::Emulator(
                Box::new(opened),
            )))),
            objects: BTreeMap::new(),
            failures: Failures::default(),
            read_limit,
            last_continuation_stop: None,
        }
    }

    /// The Python board that owns a camera the FujiMod layer opened.
    pub(super) fn from_fujimod(opened: fujimod_camera::Opened) -> Self {
        let read_limit = opened.camera.camera.read_limit;
        Self {
            driver: None,
            memory_watch: None,
            function_watch: None,
            instruction_points: BTreeMap::new(),
            backend: Some(Backend::Camera(Box::new(camera::CameraBoard::FujiMod(
                Box::new(opened),
            )))),
            objects: BTreeMap::new(),
            failures: Failures::default(),
            read_limit,
            last_continuation_stop: None,
        }
    }
    /// A watched contact queue ends a run at its next change.
    fn watch_contacts(&mut self, watched: bool) -> PyResult<()> {
        if self.driver.is_some() {
            return if watched {
                Err(error("Contact watches require a session run".into()))
            } else {
                Ok(())
            };
        }
        match self.session_mut()?.contact_driver.as_mut() {
            Some(driver) => driver.set_watched(watched),
            None if watched => {
                return Err(error("physical input automation is not configured".into()));
            }
            None => {}
        }
        Ok(())
    }
    fn begin_continuation(
        &mut self,
        stores: Option<Vec<(u64, u64)>>,
        devices: Option<Vec<String>>,
    ) -> PyResult<()> {
        if stores.is_none() && devices.is_none() {
            return Ok(());
        }
        let session = self.session()?;
        let devices = devices
            .unwrap_or_default()
            .iter()
            .map(|name| session.node(name))
            .collect::<Result<_, _>>()
            .map_err(error)?;
        let board = self.board_mut()?;
        let maps = board.mappings().to_vec();
        board
            .continuation_begin(stores.unwrap_or_default(), devices, maps)
            .map_err(error)
    }
    fn run_graph(
        &mut self,
        py: Python<'_>,
        count: u64,
        quantum: usize,
        pause_after: Option<u64>,
        pause_at_tick: Option<u64>,
    ) -> PyResult<()> {
        let policy = if let Some(driver) = self.driver.as_ref() {
            let pc = self
                .board()?
                .read_register(driver.core(), Register::Pc)
                .map_err(error)?;
            driver
                .resume_policy(pc)
                .map(|step| (driver.core(), driver.interrupt_input(), step))
        } else {
            None
        };
        if let Some((core, _, _)) = policy {
            self.board()?.harness_interrupt_delivery(core, false);
        }
        let count = if policy.is_some_and(|(_, _, step)| step) {
            count.min(1)
        } else {
            count
        };
        let result = if self.driver.is_some() {
            run::budget(
                py,
                self.board_mut()?,
                count,
                quantum,
                pause_after,
                pause_at_tick,
            )
        } else {
            run::session_budget(
                py,
                self.session_mut()?,
                count,
                quantum,
                pause_after,
                pause_at_tick,
            )
        };
        if let Some((core, allowed, _)) = policy {
            self.board()?.harness_interrupt_delivery(core, allowed);
        }
        self.outcome(result)
    }
    fn session(&self) -> PyResult<&fujimod_emulator_session::Session> {
        match self.backend.as_ref() {
            Some(Backend::Graph(session)) => Ok(session),
            Some(Backend::Camera(opened)) => Ok(opened.session()),
            Some(Backend::Xp5(opened)) => Ok(&opened.session),
            Some(Backend::Xp4(opened)) => Ok(&opened.session),
            None => Err(PyRuntimeError::new_err("runtime is closed")),
        }
    }
    pub fn session_mut(&mut self) -> PyResult<&mut fujimod_emulator_session::Session> {
        match self.backend.as_mut() {
            Some(Backend::Graph(session)) => Ok(session),
            Some(Backend::Camera(opened)) => Ok(opened.session_mut()),
            Some(Backend::Xp5(opened)) => Ok(&mut opened.session),
            Some(Backend::Xp4(opened)) => Ok(&mut opened.session),
            None => Err(PyRuntimeError::new_err("runtime is closed")),
        }
    }
    fn board(&self) -> PyResult<&ExecutionBoard> {
        Ok(&self.session()?.board)
    }
    fn board_mut(&mut self) -> PyResult<&mut ExecutionBoard> {
        Ok(&mut self.session_mut()?.board)
    }
    pub(crate) fn xp4_opened(&mut self) -> PyResult<&mut xp4_backend::Opened> {
        match self.backend.as_mut() {
            Some(Backend::Xp4(opened)) => Ok(opened),
            Some(Backend::Graph(_) | Backend::Camera(_) | Backend::Xp5(_)) => {
                Err(PyRuntimeError::new_err(
                    "Selected graph system does not support this XP4 operation",
                ))
            }
            None => Err(PyRuntimeError::new_err("runtime is closed")),
        }
    }
    fn outcome(&self, result: Result<(), String>) -> PyResult<()> {
        if let Some(error) = self.failures.take() {
            return Err(error);
        }
        result.map_err(error)
    }
    fn check_read(&self, size: usize) -> PyResult<()> {
        if size > self.read_limit {
            return Err(PyValueError::new_err(
                "host read exceeds declared physical/private RAM",
            ));
        }
        Ok(())
    }
}
impl Drop for Board {
    fn drop(&mut self) {
        self.clear_observation();
        if let Some(mut driver) = self.driver.take()
            && let Ok(session) = self.session()
        {
            let _ = session.board.harness_end(&mut driver);
        }
    }
}
#[pymethods]
impl Board {
    /// Show `picture` on the camera from its next frame, statistics sample or
    /// encode on: `bars`, `video:…` or `fifo:…`, `none` for the flat stand-in,
    /// or the path of an uncompressed 24- or 32-bit BMP (the `picture` forms
    /// of the camera description). `bmp` gives the BMP's bytes instead.
    #[pyo3(signature = (picture=None, bmp=None))]
    fn set_scene_picture(&mut self, picture: Option<&str>, bmp: Option<Vec<u8>>) -> PyResult<()> {
        use fujimod_emulator_session::ScenePicture;
        let picture = match (picture, bmp) {
            (Some(spec), None) => ScenePicture::parse(spec),
            (None, Some(bytes)) => ScenePicture::BmpBytes(bytes),
            _ => {
                return Err(PyValueError::new_err(
                    "give a picture or the bytes of a BMP, not both",
                ));
            }
        };
        self.session_mut()?
            .set_scene_picture(&picture)
            .map_err(PyValueError::new_err)
    }
    /// Make the picture `stops` brighter than the sensor model's reference (0:
    /// the reference) from the next frame on. Refused unless finite and within
    /// ±30 stops.
    fn set_scene_ev(&mut self, stops: f64) -> PyResult<()> {
        self.session_mut()?
            .set_scene_stops(stops)
            .map_err(PyValueError::new_err)
    }
    /// Put the picture in focus at `focus` from the next frame on: `N` lens
    /// units or `N%` of the lens travel; `None` or `none`, in focus at every
    /// lens position.
    #[pyo3(signature = (focus=None))]
    fn set_scene_focus(&mut self, focus: Option<&str>) -> PyResult<()> {
        let focus = match focus.map(str::trim) {
            None | Some("none") => None,
            Some(text) => Some(
                fujimod_emulator_session::SceneFocus::parse(text).map_err(PyValueError::new_err)?,
            ),
        };
        self.session_mut()?.set_scene_focus(focus);
        Ok(())
    }
    fn set_execution_policy(&mut self, policy: &str) -> PyResult<()> {
        let policy = fujimod_emulator_cpu::ExecutionPolicy::parse(policy).map_err(error)?;
        if self.driver.is_some() && policy != fujimod_emulator_cpu::ExecutionPolicy::Exact {
            return Err(PyValueError::new_err(
                "Isolated routines require exact execution",
            ));
        }
        self.board_mut()?
            .set_execution_policy(policy)
            .map_err(error)
    }

    fn execution_policy(&self) -> PyResult<&'static str> {
        Ok(self.board()?.execution_policy().name())
    }
    /// Explicit Exact-only A53 cache/control model. Omission selects the
    /// documented virtual reference geometry, not a physical camera measurement.
    #[pyo3(signature = (core, model=None))]
    fn configure_aarch64_model(&mut self, core: usize, model: Option<&str>) -> PyResult<String> {
        let config = match model {
            Some(model) => json::<fujimod_emulator_cpu::arm64::cortex_a53::Config>(model)?,
            None => fujimod_emulator_cpu::arm64::cortex_a53::Config::reference(),
        };
        let encoded = serde_json::to_string(&config).map_err(|e| error(e.to_string()))?;
        self.board_mut()?
            .configure_aarch64_model(core, config)
            .map_err(error)?;
        Ok(encoded)
    }
    #[staticmethod]
    #[pyo3(signature=(definition, storage_image=None, card_files=Vec::new(), card_media=Vec::new()))]
    fn from_xp4(
        definition: &str,
        storage_image: Option<Vec<u8>>,
        card_files: Vec<(String, Vec<u8>)>,
        card_media: Vec<(usize, PyRef<'_, CardMedium>)>,
    ) -> PyResult<Self> {
        let card_media = card_media
            .into_iter()
            .map(|(host, medium)| (host, medium.0.clone()))
            .collect();
        let opened = xp4_backend::open(definition, storage_image, card_files, card_media)?;
        Ok(Self {
            driver: None,
            memory_watch: None,
            function_watch: None,
            instruction_points: BTreeMap::new(),
            read_limit: opened.read_limit,
            backend: Some(Backend::Xp4(Box::new(opened))),
            objects: BTreeMap::new(),
            failures: Failures::default(),
            last_continuation_stop: None,
        })
    }
    #[getter]
    fn xp4(mut slf: PyRefMut<'_, Self>) -> PyResult<xp4::Xp4> {
        slf.xp4_opened()?;
        Ok(xp4::Xp4 { owner: slf.into() })
    }
    #[pyo3(signature=(entries, quota=4, edge_limit=1<<20, state_limit=1<<16,
                      return_sites=None, quota_per_edge=false, instruction_ranges=None))]
    #[allow(clippy::too_many_arguments)]
    fn function_watch_begin(
        &mut self,
        entries: Vec<u64>,
        quota: u64,
        edge_limit: usize,
        state_limit: usize,
        return_sites: Option<Vec<u64>>,
        quota_per_edge: bool,
        instruction_ranges: Option<Vec<(u64, u64)>>,
    ) -> PyResult<()> {
        if self.driver.is_some() {
            return Err(error("Function watch requires a whole-board run".into()));
        }
        let recorder = fujimod_emulator::board::observation::calls::Recorder::new(
            entries,
            return_sites.unwrap_or_default(),
            quota,
            quota_per_edge,
            edge_limit,
            state_limit,
        )
        .map_err(error)?;
        let maps = self.board()?.mappings().to_vec();
        self.function_watch_end()?;
        self.function_watch = Some(
            self.board()?
                .function_watch_begin(recorder, maps, instruction_ranges)
                .map_err(error)?,
        );
        Ok(())
    }
    fn function_watch_state<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        self.function_watch
            .as_ref()
            .map(|watch| {
                watch.check().map_err(error)?;
                let result = fujimod_python_base::observation::snapshot(
                    py,
                    &watch.recorder.borrow().snapshot(),
                )?;
                if let Some(counts) = &watch.range_counts {
                    result.set_item("instruction_ranges", counts.borrow().snapshot())?;
                }
                Ok(result)
            })
            .transpose()
    }
    fn function_watch_end(&mut self) -> PyResult<()> {
        if let Some(mut watch) = self.function_watch.take() {
            self.board()?
                .function_watch_end(&mut watch)
                .map_err(error)?;
        }
        Ok(())
    }
    fn transaction_watch_begin(&self, ranges: Vec<(u64, u64)>, limit: usize) -> PyResult<()> {
        if self.driver.is_some() {
            return Err(PyValueError::new_err("An isolated call is active"));
        }
        self.board()?
            .transaction_watch_begin(ranges, limit)
            .map_err(error)
    }

    fn transaction_watch_end(&self) -> PyResult<String> {
        let batch = self.board()?.transaction_watch_end().map_err(error)?;
        if batch.omitted != 0 {
            return Err(PyRuntimeError::new_err(format!(
                "Bus transaction watch omitted {} accesses",
                batch.omitted
            )));
        }
        serde_json::to_string(&batch).map_err(|e| error(e.to_string()))
    }

    #[pyo3(signature=(ranges,limit=1_000_000,sample_addresses=None,sample_offsets=None,sample_bounds=None,exclude_pcs=None))]
    fn memory_watch_begin(
        &mut self,
        ranges: Vec<(u64, u64)>,
        limit: usize,
        sample_addresses: Option<Vec<u64>>,
        sample_offsets: Option<Vec<u64>>,
        sample_bounds: Option<(u64, u64)>,
        exclude_pcs: Option<Vec<(u64, u64)>>,
    ) -> PyResult<()> {
        if self.memory_watch.is_some() {
            return Err(error("Another memory watch is active".into()));
        }
        let maps = self.board()?.mappings().to_vec();
        self.memory_watch = Some(
            self.board()?
                .memory_watch_begin_with_samples(
                    ranges,
                    limit,
                    maps,
                    sample_addresses.unwrap_or_default(),
                    sample_offsets.unwrap_or_default(),
                    sample_bounds,
                )
                .map_err(error)?,
        );
        if let Some(spans) = exclude_pcs {
            let excluded = self
                .memory_watch
                .as_ref()
                .unwrap()
                .records
                .borrow_mut()
                .exclude_pcs(spans);
            if let Err(message) = excluded {
                let mut watch = self.memory_watch.take().unwrap();
                self.board()?.memory_watch_end(&mut watch).map_err(error)?;
                return Err(error(message));
            }
        }
        Ok(())
    }
    /// Observe bounded CPU writes, without reads or instruction fetches,
    /// including on AArch64 cores. `exclude_pcs` drops stores made by code in
    /// those ranges, as in `memory_watch_begin`. `memory_watch_state` and
    /// `memory_watch_end` read and end it.
    #[pyo3(signature=(ranges,limit=1_000_000,exclude_pcs=None))]
    fn memory_write_watch_begin(
        &mut self,
        ranges: Vec<(u64, u64)>,
        limit: usize,
        exclude_pcs: Option<Vec<(u64, u64)>>,
    ) -> PyResult<()> {
        if self.memory_watch.is_some() {
            return Err(error("Another memory watch is active".into()));
        }
        let maps = self.board()?.mappings().to_vec();
        self.memory_watch = Some(
            self.board()?
                .memory_write_watch_begin(ranges, limit, maps)
                .map_err(error)?,
        );
        if let Some(spans) = exclude_pcs {
            let excluded = self
                .memory_watch
                .as_ref()
                .unwrap()
                .records
                .borrow_mut()
                .exclude_pcs(spans);
            if let Err(message) = excluded {
                let mut watch = self.memory_watch.take().unwrap();
                self.board()?.memory_watch_end(&mut watch).map_err(error)?;
                return Err(error(message));
            }
        }
        Ok(())
    }
    fn memory_watch_enabled(&self) -> bool {
        self.memory_watch.is_some()
    }
    #[pyo3(signature = () -> "dict[str, object]")]
    fn memory_watch_state<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let value = self
            .memory_watch
            .as_ref()
            .map(|w| {
                w.records.borrow().state_json(
                    (!w.is_live()).then_some("boot restarted while the memory watch was active"),
                )
            })
            .unwrap_or_else(|| {
                r#"{"enabled":false,"ranges":[],"records":[],"violation":null}"#.to_owned()
            });
        py.import("json")?.call_method1("loads", (value,))
    }
    fn memory_watch_end(&mut self) -> PyResult<()> {
        if let Some(mut watch) = self.memory_watch.take()
            && watch.is_live()
        {
            self.board()?.memory_watch_end(&mut watch).map_err(error)?;
        }
        Ok(())
    }
    fn instruction_points(&mut self, core: usize, addresses: Vec<u64>) -> PyResult<()> {
        if self.driver.is_some() {
            return Err(error(
                "Use DriverHarness.observe during an isolated call".into(),
            ));
        }
        if addresses.is_empty() {
            if let Some(mut points) = self.instruction_points.remove(&core) {
                self.board()?
                    .instruction_points_end(core, &mut points)
                    .map_err(error)?;
            }
        } else if let Some(mut points) = self.instruction_points.remove(&core) {
            let board = self.board()?;
            if let Err(failure) = board.instruction_points_update(core, &mut points, addresses) {
                board
                    .instruction_points_end(core, &mut points)
                    .map_err(error)?;
                return Err(error(failure));
            }
            self.instruction_points.insert(core, points);
        } else {
            let points = self
                .board()?
                .instruction_points_begin(core, addresses)
                .map_err(error)?;
            self.instruction_points.insert(core, points);
        }
        Ok(())
    }
    fn instruction_event(&self) -> Option<(usize, u64)> {
        self.instruction_points
            .iter()
            .find_map(|(&core, p)| p.event().map(|pc| (core, pc)))
    }
    fn instruction_resume(&self, core: usize, observed_pc: u64) -> PyResult<()> {
        if let Some(points) = self.instruction_points.get(&core) {
            let pc = self
                .board()?
                .read_register(core, Register::Pc)
                .map_err(error)?;
            points.resume(pc, observed_pc);
        }
        Ok(())
    }

    #[pyo3(signature=(previous=None))]
    fn checkpoint(&self, previous: Option<PyRef<'_, Checkpoint>>) -> PyResult<Checkpoint> {
        if self.driver.is_some()
            || self.memory_watch.is_some()
            || self.function_watch.is_some()
            || !self.instruction_points.is_empty()
            || self.board()?.transaction_watch_active().map_err(error)?
        {
            return Err(PyRuntimeError::new_err(
                "keyframe requires no active host instrumentation or isolated call",
            ));
        }
        let saved = self
            .session()?
            .checkpoint(previous.as_ref().and_then(|p| p.saved.as_ref()))
            .map_err(error)?;
        let ticks = saved.now();
        let instruction_counts = saved.instruction_counts().to_vec();
        Ok(Checkpoint {
            saved: Some(saved),
            bytes: None,
            ticks,
            instruction_counts,
        })
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> PyResult<()> {
        if self.driver.is_some()
            || self.memory_watch.is_some()
            || self.function_watch.is_some()
            || !self.instruction_points.is_empty()
            || self.board()?.transaction_watch_active().map_err(error)?
        {
            return Err(PyRuntimeError::new_err(
                "keyframe requires no active host instrumentation or isolated call",
            ));
        }
        if let Some(snapshot) = &saved.saved {
            return self.session_mut()?.restore(snapshot).map_err(error);
        }
        let bytes = saved
            .bytes
            .as_deref()
            .ok_or_else(|| PyValueError::new_err("checkpoint has no saved state"))?;
        let imported = self.session()?.import_snapshot(bytes).map_err(error)?;
        self.session_mut()?.restore(&imported).map_err(error)
    }

    #[new]
    #[pyo3(signature = (execution, devices, scene, assets, models, *, execution_mode="strict", continue_refusals=false, engine="unicorn", translation_cache_size_bytes=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        execution: &str,
        devices: &str,
        scene: &str,
        assets: &Bound<'_, PyDict>,
        models: &Bound<'_, PyDict>,
        execution_mode: &str,
        continue_refusals: bool,
        engine: &str,
        translation_cache_size_bytes: Option<u32>,
    ) -> PyResult<Self> {
        let engine: RunEngine = engine
            .parse()
            .map_err(|e| PyValueError::new_err(format!("invalid engine: {e}")))?;
        if let Some(bytes) = translation_cache_size_bytes
            && bytes < (1 << 20)
        {
            return Err(PyValueError::new_err(
                "translation_cache_size_bytes must be at least 1 MiB",
            ));
        }
        let mode = match execution_mode {
            "strict" => Mode::Strict,
            "discovery" => Mode::Discovery,
            _ => {
                return Err(PyValueError::new_err(
                    "execution_mode must be strict or discovery",
                ));
            }
        };
        if continue_refusals && mode != Mode::Discovery {
            return Err(PyValueError::new_err(
                "continuing modeled refusals requires discovery",
            ));
        }
        let graph: factory::Graph = json(execution)?;
        graph.validate().map_err(error)?;
        let read_limit = graph
            .ram
            .iter()
            .map(|r| r.size)
            .chain(
                graph
                    .processors
                    .iter()
                    .filter_map(|p| p.rprofile.clone())
                    .flat_map(|p| [p.tcm.atcm.bytes, p.tcm.btcm.bytes]),
            )
            .try_fold(0usize, |sum, bytes| {
                sum.checked_add(bytes)
                    .ok_or_else(|| PyValueError::new_err("declared RAM extent overflows host size"))
            })?;
        if json::<serde_json::Value>(devices)?
            .get("kind")
            .and_then(serde_json::Value::as_str)
            == Some("xp5")
        {
            if translation_cache_size_bytes.is_some() {
                return Err(PyValueError::new_err(
                    "translation_cache_size_bytes is not supported for XP5 boards",
                ));
            }
            if !models.is_empty() || json::<serde_json::Value>(scene)? != serde_json::json!({}) {
                return Err(PyValueError::new_err(
                    "XP5 requires its native devices and explicit assets",
                ));
            }
            return Self::xp5_graph(
                graph,
                devices,
                assets,
                read_limit,
                mode,
                continue_refusals,
                engine,
                serde_json::json!({"execution":json::<serde_json::Value>(execution)?,"devices":json::<serde_json::Value>(devices)?}),
            );
        }
        if json::<serde_json::Value>(devices)?
            .get("kind")
            .and_then(serde_json::Value::as_str)
            == Some("xpp")
        {
            if translation_cache_size_bytes.is_some() {
                return Err(PyValueError::new_err(
                    "translation_cache_size_bytes is not supported for X-Processor Pro boards",
                ));
            }
            if !models.is_empty() || json::<serde_json::Value>(scene)? != serde_json::json!({}) {
                return Err(PyValueError::new_err(
                    "X-Processor Pro requires its native devices and explicit assets",
                ));
            }
            return Self::xpp_graph(
                graph,
                devices,
                assets,
                read_limit,
                mode,
                engine,
                continue_refusals,
                serde_json::json!({"execution":json::<serde_json::Value>(execution)?,"devices":json::<serde_json::Value>(devices)?}),
            );
        }
        let mut factory_options = factory::Options::new(engine);
        if let Some(bytes) = translation_cache_size_bytes {
            factory_options = factory_options.with_translation_cache_size_bytes(bytes);
        }
        if json::<serde_json::Value>(devices)?
            .get("kind")
            .and_then(serde_json::Value::as_str)
            == Some("none")
        {
            let device_free: DeviceFreeBoard = serde_json::from_str(devices)
                .map_err(|e| PyValueError::new_err(format!("device-free board schema: {e}")))?;
            if device_free.kind != "none"
                || !models.is_empty()
                || json::<serde_json::Value>(scene)? != serde_json::json!({})
                || !graph.peripherals.is_empty()
                || !graph.decoders.is_empty()
                || mode != Mode::Strict
                || continue_refusals
            {
                return Err(PyValueError::new_err(
                    "Device-free boards require strict RAM-only execution",
                ));
            }
            let interrupts = match device_free.interrupts {
                None => None,
                Some(InterruptAdmission::GicV3 {
                    distributor,
                    redistributor,
                    stride,
                    cores,
                    lines,
                    security_states,
                }) => Some(
                    InterruptMap::gic_v3(
                        distributor,
                        redistributor,
                        stride,
                        cores,
                        lines,
                        security_states,
                    )
                    .map_err(error)?,
                ),
            };
            let board = graph
                .build(factory_options, Bus::new(Mode::Strict), interrupts)
                .map_err(error)?;
            return Ok(Self {
                driver: None,
                memory_watch: None,
                function_watch: None,
                instruction_points: BTreeMap::new(),
                backend: Some(Backend::Graph(fujimod_emulator_session::Session {
                    definition: serde_json::json!({"execution":json::<serde_json::Value>(execution)?,"devices":json::<serde_json::Value>(devices)?}),
                    board,
                    controls: None,
                    contact_driver: None,
                    initial_positions: Default::default(),
                    nodes: BTreeMap::new(),
                    contacts: BTreeMap::new(),
                    power_cycle: None,
                    window_action: None,
                    recording_frames: Default::default(),
                    resources: Default::default(),
                })),
                objects: BTreeMap::new(),
                failures: Failures::default(),
                read_limit,
                last_continuation_stop: None,
            });
        }
        let plan = Plan::parse(devices.as_bytes()).map_err(error)?;
        plan.validate_reset_outputs(
            &graph
                .processors
                .iter()
                .map(|p| p.released)
                .collect::<Vec<_>>(),
        )
        .map_err(error)?;
        plan.validate_memory_outputs(
            &graph
                .decoders
                .iter()
                .map(|d| fujimod_emulator_exr2_plan::MemoryChoices {
                    initial: d.initial,
                    choices: d.choices.len(),
                })
                .collect::<Vec<_>>(),
        )
        .map_err(error)?;
        let mut bytes = BTreeMap::new();
        for (key, value) in assets.iter() {
            let value = value.cast::<PyBytes>()?;
            if value.as_bytes().len() > 128 << 20 {
                return Err(PyValueError::new_err("scene asset exceeds 128 MiB"));
            }
            bytes.insert(key.extract::<String>()?, value.as_bytes().to_vec());
        }
        let mut pending = BTreeMap::new();
        for (key, value) in models.iter() {
            pending.insert(key.extract::<String>()?, value.unbind());
        }
        let mut adapters = Adapters {
            pending,
            objects: BTreeMap::new(),
            failures: Failures::default(),
            start_tick: 0,
        };
        let resources = json::<preparation::Spec>(scene)?
            .build(&bytes)
            .map_err(error)?;
        let built = plan
            .build(resources, 0, &mut adapters)
            .map_err(|reason| adapters.failures.take().unwrap_or_else(|| error(reason)))?;
        if !adapters.pending.is_empty() {
            return Err(PyValueError::new_err(
                "Python devices supplied for nodes that do not select an adapter",
            ));
        }
        let bus = Bus::from_graph(mode, built.graph).map_err(error)?;
        let mut bus = bus.shared;
        bus.continue_refusals(continue_refusals).map_err(error)?;
        let mut board = graph.build(factory_options, bus, None).map_err(error)?;
        for controller in built.core_interrupts {
            board
                .configure_core_interrupts(
                    controller.core,
                    controller.device,
                    Box::new(controller.inputs),
                )
                .map_err(error)?;
        }
        Ok(Self {
            driver: None,
            memory_watch: None,
            function_watch: None,
            instruction_points: BTreeMap::new(),
            backend: Some(Backend::Graph(fujimod_emulator_session::Session {
                definition: serde_json::json!({"execution":json::<serde_json::Value>(execution)?,"devices":json::<serde_json::Value>(devices)?,"scene":json::<serde_json::Value>(scene)?}),
                board,
                controls: None,
                contact_driver: None,
                initial_positions: Default::default(),
                nodes: built.node_ids,
                contacts: built.contacts,
                power_cycle: None,
                window_action: None,
                recording_frames: Default::default(),
                resources: built.resources,
            })),
            objects: adapters.objects,
            failures: adapters.failures,
            read_limit,
            last_continuation_stop: None,
        })
    }
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        // The board's adapter and this table share one Arc, hence exactly one
        // owning Python reference to each model/context is visited here.
        for object in self.objects.values() {
            visit.call(&object.model)?;
            visit.call(&object.context)?;
        }
        Ok(())
    }
    fn __clear__(&mut self) {
        self.clear_observation();
        if let Some(mut driver) = self.driver.take()
            && let Ok(session) = self.session()
        {
            let _ = session.board.harness_end(&mut driver);
        }
        self.backend.take();
        self.objects.clear();
    }
    fn close(&mut self) {
        self.__clear__();
    }
    fn usb_reset(&mut self, name: &str) -> PyResult<()> {
        self.session_mut()?.usb_reset(name).map_err(error)
    }
    fn usb_setup(&mut self, name: &str, packet: &[u8]) -> PyResult<()> {
        self.session_mut()?.usb_setup(name, packet).map_err(error)
    }
    fn usb_out(&mut self, name: &str, endpoint: u8, packet: &[u8]) -> PyResult<()> {
        self.session_mut()?
            .usb_out(name, endpoint, packet)
            .map_err(error)
    }
    fn usb_in<'py>(
        &mut self,
        py: Python<'py>,
        name: &str,
        endpoint: u8,
        size: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let packet = self
            .session_mut()?
            .usb_in(name, endpoint, size)
            .map_err(error)?;
        Ok(PyBytes::new(py, &packet))
    }
    fn usb_in_token(&mut self, name: &str, endpoint: u8) -> PyResult<()> {
        self.session_mut()?
            .usb_in_token(name, endpoint)
            .map_err(error)
    }
    fn usb_status(&self, name: &str) -> PyResult<String> {
        serde_json::to_string(&self.session()?.usb_status(name).map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }

    #[pyo3(signature=(options, callback=None))]
    fn call_aarch64(
        &mut self,
        py: Python<'_>,
        options: &str,
        callback: Option<Py<PyAny>>,
    ) -> PyResult<String> {
        if self.driver.is_some()
            || self.function_watch.is_some()
            || self.memory_watch.is_some()
            || !self.instruction_points.is_empty()
        {
            return Err(PyValueError::new_err("isolated call is already active"));
        }
        // The checked caller admits device access only inside the windows
        // the options declare; a board with devices and none declared refuses.
        let result=fujimod_emulator::board::harness::arm64::checked::checked_call_with(self.board_mut()?,json(options)?,|hit,snapshots| {
            let callback=callback.as_ref().ok_or("Missing dynamic stub callback")?;
            let snapshots=snapshots.iter().map(|(address,bytes)|(*address,PyBytes::new(py,bytes))).collect::<Vec<_>>();
            callback.call1(py,(hit.address,hit.arguments.clone(),snapshots))
                .and_then(|value|value.extract::<fujimod_emulator::board::harness::arm64::checked::StubResponse>(py))
                .map_err(|error|format!("Stub callback failed: {error}"))
        }).map_err(error)?;
        serde_json::to_string(&result).map_err(|e| error(e.to_string()))
    }

    fn driver_begin(&mut self, options: &str, transaction_limit: usize) -> PyResult<()> {
        if self.driver.is_some()
            || self.function_watch.is_some()
            || !self.instruction_points.is_empty()
            || self.board()?.transaction_watch_active().map_err(error)?
        {
            return Err(PyValueError::new_err("isolated call is already active"));
        }
        self.driver = Some(self.board()?.harness_begin(json(options)?).map_err(error)?);
        self.board()?.observe_transactions(Some(transaction_limit));
        Ok(())
    }
    fn driver_resume(&self, skip_once: Option<u64>) -> PyResult<()> {
        self.driver
            .as_ref()
            .ok_or_else(|| PyValueError::new_err("no active isolated call"))?
            .resume(skip_once);
        Ok(())
    }
    fn driver_state(&self) -> PyResult<String> {
        let mut state = self
            .driver
            .as_ref()
            .ok_or_else(|| PyValueError::new_err("no active isolated call"))?
            .state();
        state["bus"] = self.board()?.transactions();
        serde_json::to_string(&state).map_err(|e| error(e.to_string()))
    }
    fn driver_end(&mut self) -> PyResult<()> {
        if let Some(mut driver) = self.driver.take() {
            self.board()?.harness_end(&mut driver).map_err(error)?;
            self.board()?.observe_transactions(None);
        }
        Ok(())
    }
    fn driver_select_core(&self, core: usize) -> PyResult<()> {
        self.board()?.harness_select_core(core).map_err(error)
    }
    fn driver_advance(&mut self, tick: u64, quantum: usize) -> PyResult<()> {
        self.board_mut()?
            .harness_advance(tick, quantum)
            .map_err(error)
    }
    fn raise_irq(&mut self, core: usize, line: u32) -> PyResult<()> {
        self.board_mut()?.raise_irq(core, line).map_err(error)
    }
    /// Apply an explicit external reset input to a processor core; releasing
    /// it starts the core from its declared reset state.
    fn reset_core(&mut self, core: usize, asserted: bool) -> PyResult<()> {
        self.board_mut()?.reset_core(core, asserted).map_err(error)
    }
    fn rprofile_identity(&self, core: usize, value: Option<u32>) -> PyResult<u32> {
        self.board()?
            .cpu(core)
            .map_err(error)?
            .rprofile_identity(value)
            .map_err(error)
    }
    fn adc_samples(&self, node: &str) -> PyResult<Vec<u16>> {
        self.session()?.adc_samples(node).map_err(error)
    }
    fn set_adc_samples(&mut self, node: &str, samples: Vec<u16>) -> PyResult<()> {
        self.session_mut()?
            .set_adc_samples(node, &samples)
            .map_err(error)
    }
    fn gravity_g(&self, node: &str) -> PyResult<Vec<f64>> {
        Ok(self.session()?.gravity_g(node).map_err(error)?.to_vec())
    }
    fn set_gravity_g(&mut self, node: &str, gravity: Vec<f64>) -> PyResult<()> {
        let gravity: [f64; 3] = gravity
            .try_into()
            .map_err(|_| error("accelerometer gravity requires three components".into()))?;
        self.session_mut()?
            .set_gravity_g(node, gravity)
            .map_err(error)
    }
    fn configure_controls(&mut self, spec: &str) -> PyResult<()> {
        self.session_mut()?
            .configure_controls(json(spec)?)
            .map_err(error)
    }
    /// Set named controls' positions, applying them now and keeping them for
    /// the panel a loader start's firmware loads at REC.
    fn set_initial_control_positions(&mut self, spec: &str) -> PyResult<()> {
        self.session_mut()?
            .set_initial_control_positions(json(spec)?)
            .map_err(error)
    }
    fn detach_lens(&mut self) -> PyResult<()> {
        self.session_mut()?.detach_lens().map_err(error)
    }
    fn attach_lens(&mut self, part: &str) -> PyResult<()> {
        self.session_mut()?.attach_lens(&json(part)?).map_err(error)
    }
    fn controls_connected(&self) -> PyResult<bool> {
        Ok(self.session()?.controls.is_some())
    }
    fn input_graph(&self) -> PyResult<String> {
        let definition = &self.session()?.definition;
        let nodes = definition["devices"]["nodes"]
            .as_array()
            .ok_or_else(|| error("runtime has no device definition".into()))?
            .iter()
            .filter(|n| {
                matches!(
                    n["model"]["kind"].as_str(),
                    Some("gpio" | "adc" | "encoder" | "i2c" | "spi-controller")
                )
            })
            .cloned()
            .collect::<Vec<_>>();
        serde_json::to_string(
            &serde_json::json!({"execution":{"ram":definition["execution"]["ram"],
            "mappings":definition["execution"]["mappings"]},"devices":{"nodes":nodes}}),
        )
        .map_err(|e| error(e.to_string()))
    }
    fn set_position(&mut self, id: &str, position: &str) -> PyResult<()> {
        self.session_mut()?
            .set_position(id, position)
            .map_err(error)
    }
    #[pyo3(signature = (id, stage, release))]
    fn contact_input(&mut self, id: &str, stage: Option<&str>, release: bool) -> PyResult<()> {
        self.session_mut()?
            .contact_input(id, stage, release)
            .map_err(error)
    }
    fn control_state(&self) -> PyResult<String> {
        self.board()?.track_contacts();
        serde_json::to_string(&self.session()?.control_state().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn contact_driver_spec(&self) -> PyResult<String> {
        serde_json::to_string(self.session()?.contact_driver_spec().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn control_wiring(&self) -> PyResult<String> {
        serde_json::to_string(self.session()?.control_wiring().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn configure_contact_driver(&mut self, spec: &str) -> PyResult<()> {
        self.session_mut()?
            .configure_contact_driver(json(spec)?)
            .map_err(error)
    }
    fn rotate_control(&mut self, id: &str, steps: i32) -> PyResult<()> {
        let (node, edges) = self.session()?.rotation(id, steps).map_err(error)?;
        self.session_mut()?
            .rotate_edges(&node, edges)
            .map_err(error)
    }
    fn touch_script(&mut self, node: &str, script: &str) -> PyResult<()> {
        self.session_mut()?
            .touch(
                node,
                &json::<Vec<fujimod_emulator_devices::parts::touch_input::ContactInput>>(script)?,
            )
            .map_err(error)
    }
    fn touch_control(&mut self, id: &str, phase: &str, x: u16, y: u16) -> PyResult<()> {
        let (node, script) = self
            .session()?
            .touch_input(id, phase, x, y)
            .map_err(error)?;
        self.session_mut()?.touch(&node, &script).map_err(error)
    }
    fn configure_frames(&mut self, node: &str, period_ticks: u64, cadence: &str) -> PyResult<()> {
        self.session_mut()?
            .configure_frames(node, period_ticks, json(cadence)?)
            .map_err(error)
    }
    fn scanout_state(&self, node: &str) -> PyResult<String> {
        serde_json::to_string(&self.session()?.scanout_state(node).map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn scanout<'py>(
        &self,
        py: Python<'py>,
        node: &str,
        instance: usize,
        pixels: bool,
        diagnostic_hashes: bool,
    ) -> PyResult<
        Option<(
            Bound<'py, pyo3::types::PyBytes>,
            Option<Bound<'py, pyo3::types::PyBytes>>,
            String,
            usize,
            usize,
        )>,
    > {
        self.session()?
            .scanout(node, instance, pixels, diagnostic_hashes)
            .map_err(error)?
            .map(|f| {
                Ok((
                    pyo3::types::PyBytes::new(py, &f.raw),
                    f.rgb.as_deref().map(|v| pyo3::types::PyBytes::new(py, v)),
                    serde_json::to_string(&f.state.json()).map_err(|e| error(e.to_string()))?,
                    f.width,
                    f.height,
                ))
            })
            .transpose()
    }
    fn recording_frame<'py>(
        &self,
        py: Python<'py>,
        node: &str,
        instance: usize,
        diagnostic_hashes: bool,
    ) -> PyResult<Option<(Bound<'py, pyo3::types::PyBytes>, String, usize, usize)>> {
        self.session()?
            .recording_frame(node, instance, diagnostic_hashes)
            .map_err(error)?
            .map(|frame| {
                Ok((
                    pyo3::types::PyBytes::new(
                        py,
                        frame
                            .rgb
                            .as_deref()
                            .ok_or_else(|| error("Capture omitted RGB".into()))?,
                    ),
                    serde_json::to_string(&frame.state.json()).map_err(|e| error(e.to_string()))?,
                    frame.width,
                    frame.height,
                ))
            })
            .transpose()
    }
    fn scanout_main<'py>(
        &self,
        py: Python<'py>,
        node: &str,
        instance: usize,
        pixels: bool,
        diagnostic_hashes: bool,
    ) -> PyResult<
        Option<(
            Bound<'py, pyo3::types::PyBytes>,
            Option<Bound<'py, pyo3::types::PyBytes>>,
            String,
            usize,
            usize,
        )>,
    > {
        self.session()?
            .scanout_main(node, instance, pixels, diagnostic_hashes)
            .map_err(error)?
            .map(|f| {
                Ok((
                    pyo3::types::PyBytes::new(py, &f.raw),
                    f.rgb.as_deref().map(|v| pyo3::types::PyBytes::new(py, v)),
                    serde_json::to_string(&f.state.json()).map_err(|e| error(e.to_string()))?,
                    f.width,
                    f.height,
                ))
            })
            .transpose()
    }
    fn frame_exposure(&self, node: &str) -> PyResult<Option<(u64, f64, f64)>> {
        self.session()?.frame_exposure(node).map_err(error)
    }
    fn frame_state(&self, node: &str) -> PyResult<String> {
        serde_json::to_string(&self.session()?.frame_state(node).map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn serial_state(&self, node: &str) -> PyResult<String> {
        serde_json::to_string(&self.session()?.serial_state(node).map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn serial_status_input(
        &mut self,
        node: &str,
        route: usize,
        register: u8,
        value: u16,
    ) -> PyResult<()> {
        self.session_mut()?
            .serial_status_input(node, route, register, value)
            .map_err(error)
    }
    /// Remove backup power from an EXR II MCU before either CPU executes.
    fn exr2_backup_power_lost(&mut self, node: &str, route: usize) -> PyResult<()> {
        self.session_mut()?
            .serial_backup_power_lost(node, route)
            .map_err(error)
    }
    fn watch_pcs(&mut self, addresses: Vec<u64>) -> PyResult<()> {
        self.board_mut()?.watch_pcs(&addresses).map_err(error)
    }
    fn pc_entries(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.pc_entries()).map_err(|e| error(e.to_string()))
    }
    #[getter]
    fn now(&self) -> PyResult<u64> {
        Ok(self.board()?.now())
    }
    /// Opt in to ending a run when a device deadline passes and every released
    /// core is still waiting; `idle_stopped` reports that outcome.
    fn set_idle_stop(&self, enabled: bool) -> PyResult<()> {
        self.board()?.set_idle_stop(enabled);
        Ok(())
    }
    #[getter]
    fn idle_stopped(&self) -> PyResult<bool> {
        Ok(self.board()?.idle_stopped())
    }
    /// The earliest tick a device has scheduled work for.
    #[getter]
    fn next_device_deadline(&self) -> PyResult<Option<u64>> {
        Ok(self.board()?.next_device_deadline())
    }
    #[getter]
    fn quiescent(&self) -> PyResult<bool> {
        Ok(self.board()?.quiescent())
    }
    #[getter]
    fn instructions(&self) -> PyResult<Vec<u64>> {
        Ok(self.board()?.instruction_counts())
    }
    fn run_until(&mut self, py: Python<'_>, tick: u64, quantum: usize) -> PyResult<()> {
        let result = if self.driver.is_some() {
            run::board_until(py, self.board_mut()?, tick, quantum)
        } else {
            run::session_until(py, self.session_mut()?, tick, quantum)
        };
        self.outcome(result)
    }
    fn run_for_instructions(
        slf: &Bound<'_, Self>,
        py: Python<'_>,
        count: u64,
        quantum: usize,
    ) -> PyResult<()> {
        let mut owner = slf.try_borrow_mut()?;
        owner.run_graph(py, count, quantum, None, None)
    }
    fn read_set_begin(&self) -> PyResult<()> {
        self.board()?.read_set_begin().map_err(error)
    }
    fn read_set_end(&self) -> PyResult<String> {
        let reads = self.board()?.read_set_end().map_err(error)?;
        let session = self.session()?;
        let names = reads
            .devices
            .iter()
            .map(|id| {
                session
                    .nodes
                    .iter()
                    .find(|(_, node)| *node == id)
                    .map(|(name, _)| name.clone())
                    .ok_or_else(|| error("Read set names an absent device".into()))
            })
            .collect::<PyResult<Vec<_>>>()?;
        serde_json::to_string(
            &serde_json::json!({"stores":reads.stores,"devices":names,"contacts":reads.contacts}),
        )
        .map_err(|e| error(e.to_string()))
    }
    /// Return the first stop event from the most recent watched run.
    fn continuation_stop<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let Some(stop) = &self.last_continuation_stop else {
            return Ok(None);
        };
        let result = PyDict::new(py);
        match stop {
            fujimod_emulator::board::continuation::ContinuationStop::Store {
                range_index,
                range,
                address,
                core,
                change_confirmed,
            } => {
                result.set_item("kind", "store")?;
                result.set_item("range_index", range_index)?;
                result.set_item("range", vec![range.0, range.1])?;
                result.set_item("address", address)?;
                result.set_item("core", core)?;
                result.set_item("change_confirmed", change_confirmed)?;
            }
            fujimod_emulator::board::continuation::ContinuationStop::Device { id } => {
                result.set_item("kind", "device")?;
                result.set_item("id", id)?;
                let name = self
                    .session()?
                    .nodes
                    .iter()
                    .find(|(_, node)| *node == id)
                    .map(|(name, _)| name)
                    .ok_or_else(|| error("Continuation stop names an absent device".into()))?;
                result.set_item("device", name)?;
            }
        }
        Ok(Some(result))
    }
    #[pyo3(signature = (count, quantum, pause_after=None, pause_at_tick=None, store_watches=None, device_watches=None, contact_watch=false))]
    fn run(
        slf: &Bound<'_, Self>,
        py: Python<'_>,
        count: u64,
        quantum: usize,
        pause_after: Option<u64>,
        pause_at_tick: Option<u64>,
        store_watches: Option<Vec<(u64, u64)>>,
        device_watches: Option<Vec<String>>,
        contact_watch: bool,
    ) -> PyResult<bool> {
        let mut owner = slf.try_borrow_mut()?;
        owner.last_continuation_stop = None;
        owner.begin_continuation(store_watches, device_watches)?;
        owner.watch_contacts(contact_watch)?;
        let result = owner.run_graph(py, count, quantum, pause_after, pause_at_tick);
        let unwatched = owner.watch_contacts(false);
        owner.last_continuation_stop = owner.board()?.continuation_stop();
        let cleanup = owner.board_mut()?.continuation_end().map_err(error);
        result.and(unwatched).and(cleanup)
    }
    #[pyo3(signature = (end, quantum, pause_after=None, pause_at_tick=None, store_watches=None, device_watches=None, contact_watch=false))]
    fn run_window(
        &mut self,
        py: Python<'_>,
        end: u64,
        quantum: usize,
        pause_after: Option<u64>,
        pause_at_tick: Option<u64>,
        store_watches: Option<Vec<(u64, u64)>>,
        device_watches: Option<Vec<String>>,
        contact_watch: bool,
    ) -> PyResult<bool> {
        if self.driver.is_some() {
            return Err(error(
                "Instruction windows require a whole-board run".into(),
            ));
        }
        self.last_continuation_stop = None;
        self.begin_continuation(store_watches, device_watches)?;
        self.watch_contacts(contact_watch)?;
        let result = run::window(
            py,
            self.session_mut()?,
            end,
            quantum,
            pause_after,
            pause_at_tick,
        );
        let unwatched = self.watch_contacts(false);
        self.last_continuation_stop = self.board()?.continuation_stop();
        let cleanup = self.board_mut()?.continuation_end().map_err(error);
        self.outcome(result).and(unwatched).and(cleanup)
    }
    /// Run at most `count` instructions on `core` alone; the other cores hold.
    fn run_core(&mut self, core: usize, count: u64, quantum: usize) -> PyResult<()> {
        let result = self.board_mut()?.run_core(core, count, quantum);
        self.outcome(result)
    }
    fn reg_read(&self, core: usize, register: &str) -> PyResult<u64> {
        self.board()?
            .read_register(core, json::<Register>(register)?)
            .map_err(error)
    }
    /// Passive register bytes in the backend's architectural byte order,
    /// retaining the complete width of SIMD/vector registers.
    fn reg_read_bytes<'py>(
        &self,
        py: Python<'py>,
        core: usize,
        register: &str,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let mut bytes = [0; 16];
        let count = self
            .board()?
            .cpu(core)
            .map_err(error)?
            .read_register(json::<Register>(register)?, &mut bytes)
            .map_err(error)?;
        let bytes = bytes
            .get(..count)
            .ok_or_else(|| error("CPU register exceeds supplied output buffer".into()))?;
        Ok(PyBytes::new(py, bytes))
    }
    fn reg_write(&self, core: usize, register: &str, value: u64) -> PyResult<()> {
        self.board()?
            .write_register(core, json::<Register>(register)?, value)
            .map_err(error)
    }
    fn coprocessor(&self, core: usize, selector: &str, value: Option<u64>) -> PyResult<u64> {
        self.board()?
            .coprocessor(core, json::<arm::Coprocessor>(selector)?, value)
            .map_err(error)
    }
    /// Resolve a virtual address using the selected processor's current mappings.
    fn translate(&self, core: usize, address: u64, access: &str) -> PyResult<u64> {
        use fujimod_emulator_cpu::Access;
        let access = match access {
            "read" => Access::Read,
            "write" => Access::Write,
            "fetch" => Access::Fetch,
            _ => return Err(PyValueError::new_err("invalid translation access")),
        };
        self.board()?
            .cpu(core)
            .map_err(error)?
            .translate(address, access)
            .map_err(error)
    }
    fn read_virtual<'py>(
        &self,
        py: Python<'py>,
        core: usize,
        address: u64,
        size: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        self.check_read(size)?;
        let cpu = self.board()?.cpu(core).map_err(error)?;
        let result = PyBytes::new_with(py, size, |bytes| {
            cpu.read_virtual(address, fujimod_emulator_cpu::Access::Read, bytes)
                .map_err(error)
        })?;
        fujimod_perf::add_bytes(fujimod_perf::ByteCounter::GuestToPythonBytes, size as u64);
        Ok(result)
    }
    fn take_console(&mut self) -> PyResult<Vec<String>> {
        Ok(self.board_mut()?.take_console())
    }

    fn mem_read<'py>(
        &self,
        py: Python<'py>,
        core: usize,
        address: u64,
        size: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        self.check_read(size)?;
        let result = PyBytes::new_with(py, size, |out| {
            self.board()?.read_memory(core, address, out).map_err(error)
        })?;
        fujimod_perf::add_bytes(fujimod_perf::ByteCounter::GuestToPythonBytes, size as u64);
        Ok(result)
    }
    fn mem_write(&self, core: usize, address: u64, bytes: &[u8]) -> PyResult<()> {
        self.board()?
            .write_memory(core, address, bytes)
            .map_err(error)?;
        fujimod_perf::add_bytes(
            fujimod_perf::ByteCounter::PythonToGuestBytes,
            bytes.len() as u64,
        );
        Ok(())
    }
    fn physical_read<'py>(
        &self,
        py: Python<'py>,
        address: u64,
        size: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        self.check_read(size)?;
        let result = PyBytes::new_with(py, size, |out| {
            self.board()?.read_physical(address, out).map_err(error)
        })?;
        fujimod_perf::add_bytes(fujimod_perf::ByteCounter::GuestToPythonBytes, size as u64);
        Ok(result)
    }
    /// Read physical memory that an active wait observes but does not depend on.
    fn physical_inspect<'py>(
        &self,
        py: Python<'py>,
        address: u64,
        size: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        self.check_read(size)?;
        PyBytes::new_with(py, size, |out| {
            self.board()?.inspect_physical(address, out).map_err(error)
        })
    }
    /// Batch passive physical reads at one stopped execution boundary.
    fn physical_read_many<'py>(
        &self,
        py: Python<'py>,
        ranges: Vec<(u64, usize)>,
    ) -> PyResult<Vec<Bound<'py, PyBytes>>> {
        if ranges.len() > 4096 {
            return Err(PyValueError::new_err("Too many memory observation ranges"));
        }
        let total = ranges
            .iter()
            .try_fold(0usize, |sum, (_, size)| sum.checked_add(*size))
            .ok_or_else(|| PyValueError::new_err("Memory observation extent overflow"))?;
        self.check_read(total)?;
        ranges
            .into_iter()
            .map(|(address, size)| self.physical_read(py, address, size))
            .collect()
    }
    fn physical_write(&self, address: u64, bytes: &[u8]) -> PyResult<()> {
        self.board()?
            .write_physical(address, bytes)
            .map_err(error)?;
        fujimod_perf::add_bytes(
            fujimod_perf::ByteCounter::PythonToGuestBytes,
            bytes.len() as u64,
        );
        Ok(())
    }
    fn input_level(&mut self, name: &str, high: bool) -> PyResult<()> {
        self.session_mut()?.logic_input(name, high).map_err(error)
    }
    fn gpio_input(&mut self, name: &str, port: u8, pin: u8, high: bool) -> PyResult<()> {
        self.session_mut()?
            .gpio(name, port, pin, high)
            .map_err(error)
    }
    fn hdmi_connection(&mut self, sink: &str, transmitter: &str, connected: bool) -> PyResult<()> {
        self.session_mut()?
            .hdmi_connection(sink, transmitter, connected)
            .map_err(error)
    }
    fn gpio_input_levels(&self, name: &str) -> PyResult<Vec<u32>> {
        Ok(self
            .session()?
            .gpio_input_levels(name)
            .map_err(error)?
            .to_vec())
    }
    fn gpio_level(&self, name: &str, port: u8, pin: u8) -> PyResult<bool> {
        self.session()?.gpio_level(name, port, pin).map_err(error)
    }
    fn gpio_pad_state(&self, name: &str, port: u8, pin: u8) -> PyResult<String> {
        serde_json::to_string(
            &self
                .session()?
                .gpio_pad_state(name, port, pin)
                .map_err(error)?,
        )
        .map_err(|e| error(e.to_string()))
    }
    #[pyo3(signature = (watch=None))]
    fn start_guest_profile(&self, watch: Option<Vec<u64>>) -> PyResult<()> {
        self.board()?
            .start_guest_profile_watching(&watch.unwrap_or_default())
            .map_err(error)
    }
    fn guest_profile(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.guest_profile()).map_err(|e| error(e.to_string()))
    }
    fn exit_counters(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.exit_counters()).map_err(|e| error(e.to_string()))
    }
    fn encoder_cycles(&mut self, name: &str, cycles: i32) -> PyResult<()> {
        self.session_mut()?.rotate(name, cycles).map_err(error)
    }
    fn image_rgb(&mut self, name: &str, width: usize, height: usize, rgb: &[u8]) -> PyResult<()> {
        self.session_mut()?
            .rgb(name, width, height, rgb)
            .map_err(error)
    }
    fn image_analytic(&mut self, name: &str) -> PyResult<()> {
        self.session_mut()?.analytic(name).map_err(error)
    }
    fn image_sensor(&mut self, name: &str) -> PyResult<()> {
        self.session_mut()?.sensor_image(name).map_err(error)
    }
    fn sensor_rgb(
        &self,
        name: &str,
        width: usize,
        height: usize,
        rgb: &[u8],
        white_luminance: f64,
    ) -> PyResult<()> {
        self.session()?
            .sensor_rgb(name, width, height, rgb, white_luminance)
            .map_err(error)
    }
    fn sensor_rgb_noise(
        &self,
        name: &str,
        width: usize,
        height: usize,
        rgb: &[u8],
        white_luminance: f64,
        seed: u64,
        realization: u64,
        full_well_electrons: f64,
        read_noise_electrons: f64,
    ) -> PyResult<()> {
        self.session()?
            .sensor_rgb_noise(
                name, width, height, rgb, white_luminance,
                serde_json::json!({"seed":seed,"realization":realization,
                    "full_well_electrons":full_well_electrons,"read_noise_electrons":read_noise_electrons}),
            )
            .map_err(error)
    }
    fn sensor_sample_rgb<'py>(
        &self,
        py: Python<'py>,
        name: &str,
        width: usize,
        height: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let samples = self
            .session()?
            .sensor_sample_rgb(name, width, height)
            .map_err(error)?;
        Ok(PyBytes::new(py, &samples))
    }
    fn sensor_raw16(&self, name: &str, width: usize, height: usize, raw16: &[u8]) -> PyResult<()> {
        self.session()?
            .sensor_raw16(name, width, height, raw16)
            .map_err(error)
    }
    fn sensor_raf(&self, name: &str, raf: &[u8]) -> PyResult<()> {
        self.session()?.sensor_raf(name, raf).map_err(error)
    }
    fn card_initialize_revision(&mut self, name: &str, revision: u64) -> PyResult<()> {
        self.session_mut()?
            .initialize_card_revision(name, revision)
            .map_err(error)
    }
    fn card_contacts(&mut self, name: &str, present: bool, protected: bool) -> PyResult<()> {
        self.session_mut()?
            .card_contacts(name, present, protected)
            .map_err(error)
    }
    /// `fault` is a JSON data CRC fault: direction, sector, after_sectors, occurrences.
    fn card_data_fault(&mut self, name: &str, fault: &str) -> PyResult<()> {
        self.session_mut()?
            .card_data_fault(name, json(fault)?)
            .map_err(error)
    }
    fn card_clear_data_faults(&mut self, name: &str) -> PyResult<()> {
        self.session_mut()?
            .card_clear_data_faults(name)
            .map_err(error)
    }
    fn card_state(&self, name: &str) -> PyResult<String> {
        serde_json::to_string(&self.session()?.card_state(name).map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    #[pyo3(signature = (name, revision=None))]
    fn card_tree(&self, name: &str, revision: Option<u64>) -> PyResult<String> {
        serde_json::to_string(&self.session()?.card_tree(name, revision).map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    #[pyo3(signature = (name, path, revision=None, max_bytes=67108864))]
    fn card_read<'py>(
        &self,
        py: Python<'py>,
        name: &str,
        path: &str,
        revision: Option<u64>,
        max_bytes: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = self
            .session()?
            .card_read(name, path, revision, max_bytes)
            .map_err(error)?;
        Ok(PyBytes::new(py, &bytes))
    }
    fn card_format(
        &mut self,
        name: &str,
        options: &str,
        files: &Bound<'_, PyDict>,
    ) -> PyResult<()> {
        let files = files
            .iter()
            .map(|(k, v)| {
                Ok((
                    k.extract::<String>()?,
                    v.cast::<PyBytes>()?.as_bytes().to_vec(),
                ))
            })
            .collect::<PyResult<Vec<_>>>()?;
        self.session_mut()?
            .card_format(name, &json(options)?, &files)
            .map_err(error)
    }
    fn card_medium(&self, name: &str) -> PyResult<CardMedium> {
        Ok(CardMedium(
            self.session()?.card_medium(name).map_err(error)?,
        ))
    }
    fn nand_state(&self, name: &str) -> PyResult<String> {
        serde_json::to_string(&self.session()?.nand_state(name).map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn nand_medium(&self, name: &str) -> PyResult<NandMedium> {
        Ok(NandMedium(
            self.session()?.nand_medium(name).map_err(error)?,
        ))
    }
    fn nand_retain(&mut self, name: &str, medium: &NandMedium) -> PyResult<()> {
        self.session_mut()?
            .retain_nand(name, medium.0.clone())
            .map_err(error)
    }
    fn card_insert(
        &mut self,
        name: &str,
        medium: &CardMedium,
        present: bool,
        protected: bool,
    ) -> PyResult<()> {
        self.session_mut()?
            .insert_card(name, medium.0.clone(), present, protected)
            .map_err(error)?;
        Ok(())
    }
    fn card_retain(
        &mut self,
        name: &str,
        medium: &CardMedium,
        present: bool,
        protected: bool,
    ) -> PyResult<()> {
        self.session_mut()?
            .retain_card(name, medium.0.clone(), present, protected)
            .map_err(error)
    }
    fn inputs_changed(&mut self, py: Python<'_>, name: &str) -> PyResult<()> {
        let now = self.board()?.now();
        if let Some(object) = self.objects.get(name) {
            object.refresh_deadline(py, now)?;
        }
        let id = self.session()?.node(name).map_err(error)?;
        self.board_mut()?.inputs_changed(id).map_err(error)
    }
    fn observation(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.observation().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn inspection_observation(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.inspection_observation().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    /// The interrupt controller's saved state alone, or null without one.
    fn gic_state(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.gic_state().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    /// The interrupt each of `cores` cores' GIC CPU interface would signal now;
    /// empty without a GIC.
    fn gic_eligible(&self, cores: usize) -> PyResult<Vec<Option<usize>>> {
        self.board()?.gic_eligible(cores).map_err(error)
    }
    fn failure(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.failure().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    /// ARMv7-A exception entries on `core`: (irq, undefined, data abort,
    /// prefetch abort).
    fn armv7a_exception_entries(&self, core: usize) -> PyResult<(u64, u64, u64, u64)> {
        let n = self
            .board()?
            .armv7a_exception_entries(core)
            .map_err(error)?;
        Ok((n.irq, n.undefined, n.data_abort, n.prefetch_abort))
    }
    fn display_frame_count(&self, output: usize) -> PyResult<u64> {
        self.board()?.display_frame_count(output).map_err(error)
    }
    /// Guest accesses to unclocked peripheral windows, encoded as JSON.
    fn clock_faults(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.clock_faults().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn device_states(&self, kind: &str) -> PyResult<String> {
        serde_json::to_string(&self.board()?.device_states(kind).map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    /// Device-published records as a JSON list of objects: `name` and fields.
    fn device_records(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.device_records().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn device_state_values(&self, kind: &str) -> PyResult<String> {
        serde_json::to_string(&self.board()?.device_state_values(kind).map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn device_buffer<'py>(
        &self,
        py: Python<'py>,
        kind: &str,
        name: &str,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = self.board()?.device_buffer(kind, name).map_err(error)?;
        Ok(PyBytes::new(py, &bytes))
    }
    /// Set one X-Processor Pro ADC channel's result (a key on a resistor
    /// ladder) on the stopped board.
    fn xpp_adc_input(&mut self, node: &str, channel: usize, sample: u16) -> PyResult<()> {
        let id = *self
            .session()?
            .nodes
            .get(node)
            .ok_or_else(|| error("unknown X-Processor Pro ADC node".into()))?;
        self.board_mut()?
            .with_device_inputs::<fujimod_emulator_xpp::adc::Converter, _>(id, |adc, _| {
                adc.set_input(channel, sample)
            })
            .map_err(error)
    }
    fn xpp_node(&self, node: &str) -> PyResult<usize> {
        self.session()?
            .nodes
            .get(node)
            .copied()
            .ok_or_else(|| error(format!("unknown X-Processor Pro node {node}")))
    }
    /// An external level on a Socionext GPIO input (VBUS, contacts).
    fn xpp_gpio_input(&mut self, node: &str, port: usize, pin: usize, high: bool) -> PyResult<()> {
        let id = self.xpp_node(node)?;
        self.board_mut()?
            .with_device_inputs::<fujimod_emulator_ip::socionext::gpio::Gpio, _>(id, |gpio, _| {
                gpio.set_input(port, pin, high)
            })
            .map_err(error)
    }
    /// Change a declared register supplied by an X-Processor Pro I2C part.
    /// Firmware sees the new value only through its normal I2C transactions.
    fn xpp_i2c_part_input(
        &mut self,
        node: &str,
        address: u16,
        register: u8,
        value: u16,
    ) -> PyResult<()> {
        let id = self.xpp_node(node)?;
        let model_kind = self
            .session()?
            .definition
            .get("devices")
            .and_then(|devices| devices.get("nodes"))
            .and_then(serde_json::Value::as_array)
            .and_then(|nodes| {
                nodes.iter().find(|candidate| {
                    candidate.get("name").and_then(serde_json::Value::as_str) == Some(node)
                })
            })
            .and_then(|candidate| candidate.get("model"))
            .and_then(|model| model.get("kind"))
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| error(format!("XPP I2C model for node {node} is not declared")))?
            .to_owned();
        let result = match model_kind.as_str() {
            "i2c" => self
                .board_mut()?
                .with_device_inputs::<
                    fujimod_emulator_ip::dw_i2c::Controller<
                        fujimod_emulator_xpp::i2c::Parts,
                    >,
                    _,
                >(id, |controller, _| {
                    controller.set_register_input(address, register, value)
                }),
            "xt20-touch-i2c" => self
                .board_mut()?
                .with_device_inputs::<fujimod_emulator_xpp::touch_xt20::Xt20TouchI2c, _>(
                    id,
                    |controller, _| controller.set_register_input(address, register, value),
                ),
            _ => {
                return Err(error(format!(
                    "XPP I2C input is unsupported for node {node} model {model_kind}"
                )));
            }
        };
        result.map_err(error)
    }
    /// Scale the scene light a device declares (1.0 = the declared scene) on
    /// the stopped board.
    fn xpp_scene_light(&mut self, node: &str, factor: f64) -> PyResult<()> {
        let id = self.xpp_node(node)?;
        self.board_mut()?
            .with_device_inputs::<fujimod_emulator_xpp::statistics::Engine, _>(id, |engine, _| {
                engine.set_scene_light(factor)
            })
            .map_err(error)
    }
    /// The DWC3 physical link (cable data lines) at the current device time.
    fn xpp_usb_link(&mut self, node: &str, connected: bool) -> PyResult<()> {
        let id = self.xpp_node(node)?;
        self.board_mut()?
            .with_device_inputs::<Dwc3, _>(id, |usb, now| usb.link(now, connected))
            .map_err(error)
    }
    fn xpp_usb_bus_reset(&mut self, node: &str) -> PyResult<()> {
        let id = self.xpp_node(node)?;
        self.board_mut()?
            .with_device_inputs::<Dwc3, _>(id, |usb, now| usb.bus_reset(now))
            .map_err(error)
    }
    /// Queue one host transaction on a physical endpoint; returns its id.
    #[pyo3(signature=(node, endpoint, setup, out=None))]
    fn xpp_usb_transaction(
        &mut self,
        node: &str,
        endpoint: usize,
        setup: bool,
        out: Option<Vec<u8>>,
    ) -> PyResult<u64> {
        let id = self.xpp_node(node)?;
        self.board_mut()?
            .with_device_inputs::<Dwc3, _>(id, |usb, now| {
                usb.transaction(now, endpoint, setup, out)
            })
            .map_err(error)
    }
    /// A completed transaction's reply as JSON ("Ack", "Nak", "Stall" or
    /// {"Data": [...]}), or None while it is pending.
    fn xpp_usb_reply(&self, node: &str, transaction: u64) -> PyResult<Option<String>> {
        let id = self.xpp_node(node)?;
        self.board()?
            .with_device::<Dwc3, _>(id, |usb| {
                usb.reply(transaction)
                    .map(|r| serde_json::to_string(r).unwrap())
            })
            .map_err(error)
    }
    fn xpp_usb_consume(&mut self, node: &str, transaction: u64) -> PyResult<()> {
        let id = self.xpp_node(node)?;
        self.board_mut()?
            .with_device_inputs::<Dwc3, _>(id, |usb, _| usb.consume_reply(transaction))
            .map_err(error)
    }
    /// The DWC3 saved state (registers, endpoints, running) as JSON.
    fn xpp_usb_state(&self, node: &str) -> PyResult<String> {
        use fujimod_emulator_devices::Device;
        let id = self.xpp_node(node)?;
        self.board()?
            .with_device::<Dwc3, _>(id, |usb| usb.save().to_string())
            .map_err(error)
    }
    /// Each scanning output's status as JSON: the `outputs` member of `state`,
    /// without saving the rest of the board.
    fn outputs_state(&self) -> PyResult<String> {
        serde_json::to_string(&self.board()?.outputs_state()).map_err(|e| error(e.to_string()))
    }
    /// The frame each scanning output shows now, as
    /// (output, sequence, width, height, RGBA bytes).
    fn display_frames<'py>(&self, py: Python<'py>) -> PyResult<Vec<Frame<'py>>> {
        Ok(self
            .board()?
            .display_frames()
            .into_iter()
            .map(|f| {
                (
                    f.output,
                    f.sequence,
                    f.width,
                    f.height,
                    PyBytes::new(py, &f.rgba),
                )
            })
            .collect())
    }
    /// Latest scanout frame per output since the previous call, as
    /// (output, sequence, width, height, RGBA bytes).
    fn take_frames<'py>(&mut self, py: Python<'py>) -> PyResult<Vec<Frame<'py>>> {
        Ok(self
            .board_mut()?
            .take_frames()
            .into_iter()
            .map(|f| {
                (
                    f.output,
                    f.sequence,
                    f.width,
                    f.height,
                    PyBytes::new(py, &f.rgba),
                )
            })
            .collect())
    }
    /// Digest a physical RAM range without routing a guest access.
    fn range_digest(&self, address: u64, length: u64) -> PyResult<String> {
        Ok(self.board()?.range_digest(address, length).to_string())
    }
    fn state(&self, py: Python<'_>) -> PyResult<String> {
        let mut state = self.board()?.state();
        let serializer = py.import("json")?;
        for (name, object) in &self.objects {
            let snapshot = object.model.bind(py).call_method0("state")?;
            let text: String = serializer.call_method1("dumps", (snapshot,))?.extract()?;
            state["bus"]["devices"][self.session()?.nodes[name]]["state"] =
                json::<serde_json::Value>(&text)?;
        }
        serde_json::to_string(&state).map_err(|e| error(e.to_string()))
    }
    /// Complete stopped-session state for direct comparison.
    fn complete_state(&self) -> PyResult<BoardState> {
        Ok(BoardState {
            state: self.session()?.complete_state().map_err(error)?,
        })
    }
}

#[pyclass(module = "fujimod._native.emulator")]
pub struct BoardState {
    state: fujimod_emulator_session::SessionState,
}
#[pymethods]
impl BoardState {
    /// Content fingerprints of the captured typed state, without backend
    /// normalization. The snapshot's existing coverage limits still apply.
    fn content_manifest(&self) -> PyResult<String> {
        let manifest = self
            .state
            .to_checkpoint()
            .map_err(error)?
            .content_manifest();
        serde_json::to_string(&manifest).map_err(|error| PyValueError::new_err(error.to_string()))
    }
    fn __eq__(&self, other: PyRef<'_, BoardState>) -> bool {
        self.state == other.state
    }
    fn __ne__(&self, other: PyRef<'_, BoardState>) -> bool {
        self.state != other.state
    }
    /// First structural difference, or None when the states are equal.
    fn diff(&self, other: PyRef<'_, BoardState>) -> Option<String> {
        self.state.diff(&other.state)
    }
    /// Readable direct-state JSON; binary content stays in the typed checkpoint.
    fn json(&self) -> PyResult<String> {
        serde_json::to_string(&self.state.to_json().map_err(error)?)
            .map_err(|e| error(e.to_string()))
    }
    fn __repr__(&self) -> &'static str {
        "BoardState(complete stopped session state)"
    }
}

#[pyclass(module = "fujimod._native.emulator")]
pub struct CardMedium(fujimod_emulator_devices::parts::sd_card::Card);
#[pyclass(module = "fujimod._native.emulator")]
pub struct NandMedium(fujimod_emulator_devices::parts::nand::Nand);

pub(super) use context::DeviceContext;
pub(super) use storage::{normalize_card_files, persistent_packet};
pub(super) use xp4::Xp4;
