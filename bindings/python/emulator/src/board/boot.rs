//! File-based construction and synchronous execution on the Python owner thread.
use super::*;
use fujimod_python_base::boot::{Inputs, Opened, boot};
use std::{
    marker::PhantomData,
    ptr::NonNull,
    thread::{self, ThreadId},
};

struct Owner<'a> {
    session: NonNull<fujimod_emulator_session::Session>,
    thread: ThreadId,
    _loan: PhantomData<&'a mut fujimod_emulator_session::Session>,
}
// This is a synchronous, lifetime-bound detach capability, not a Send Session.
// Dereferencing is guarded by the original thread ID and Drop never uses it.
unsafe impl Send for Owner<'_> {}
impl<'a> Owner<'a> {
    fn new(session: &'a mut fujimod_emulator_session::Session) -> Self {
        Self {
            session: NonNull::from(session),
            thread: thread::current().id(),
            _loan: PhantomData,
        }
    }
    fn run(mut self, limit: u64) -> PyResult<String> {
        if self.thread != thread::current().id() {
            return Err(error(
                "session execution moved from its owner thread".into(),
            ));
        }
        boot()?
            .to_rec(unsafe { self.session.as_mut() }, limit)
            .map_err(error)
    }
}

/// The most bytes a host may read from a graph session's RAM.
fn graph_read_limit(session: &fujimod_emulator_session::Session) -> PyResult<usize> {
    let graph: factory::Graph = serde_json::from_value(session.definition["execution"].clone())
        .map_err(|e| error(e.to_string()))?;
    graph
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
        .try_fold(0usize, |sum, n| {
            sum.checked_add(n)
                .ok_or_else(|| error("declared RAM extent overflows".into()))
        })
}

/// The measured power-on RAM byte: a body's own measurement, else its
/// processor's DRAM region.
fn declared_power_on_ram_fill(definition: &serde_json::Value) -> Option<u8> {
    let reference = &definition["resolved"]["reference"];
    let body = reference["body"]["power_on_ram_fill"]["byte"].as_u64();
    let soc = reference["soc"]["memory_regions"]
        .as_array()
        .and_then(|regions| {
            regions
                .iter()
                .filter(|region| region["kind"] == "dram")
                .find_map(|region| region["power_on_ram_fill"]["byte"].as_u64())
        });
    body.or(soc).and_then(|value| u8::try_from(value).ok())
}

#[pymethods]
impl Board {
    #[staticmethod]
    #[pyo3(signature=(*, configuration_id, update, boot_rom=None, card_image=None, card_files=Vec::new(), second_card_image=None, second_card_files=Vec::new(), scene=None, overlays=Vec::new(), nand=None, settings=None, clock_seconds_2000=None, preferred_languages=Vec::new(), camera=None, access_point=None, phone=None, capability_reply=None, camera_settings=std::collections::BTreeMap::new(), flash_seeds=Vec::new(), engine=None, cpu_backend=None, execution_policy=None, unicorn_workers=None, poll_loops=None, handover=false, handover_cache=None, handover_cache_max=None, handover_process_settings=None, manifest=None, application_plan=None, discovery=false, quantum=None, instruction_rate=None))]
    fn from_inputs(
        py: Python<'_>,
        configuration_id: String,
        update: PathBuf,
        boot_rom: Option<PathBuf>,
        card_image: Option<PathBuf>,
        card_files: Vec<(String, PathBuf)>,
        second_card_image: Option<PathBuf>,
        second_card_files: Vec<(String, PathBuf)>,
        scene: Option<PathBuf>,
        overlays: Vec<String>,
        nand: Option<PathBuf>,
        settings: Option<PathBuf>,
        clock_seconds_2000: Option<u32>,
        preferred_languages: Vec<String>,
        camera: Option<PathBuf>,
        access_point: Option<String>,
        phone: Option<String>,
        capability_reply: Option<Vec<u8>>,
        camera_settings: std::collections::BTreeMap<String, String>,
        flash_seeds: Vec<(u64, PathBuf)>,
        engine: Option<String>,
        cpu_backend: Option<String>,
        execution_policy: Option<&str>,
        unicorn_workers: Option<bool>,
        poll_loops: Option<bool>,
        handover: bool,
        handover_cache: Option<PathBuf>,
        handover_cache_max: Option<u64>,
        handover_process_settings: Option<std::collections::BTreeMap<String, Option<String>>>,
        manifest: Option<PathBuf>,
        application_plan: Option<PathBuf>,
        discovery: bool,
        quantum: Option<usize>,
        instruction_rate: Option<(u64, u64)>,
    ) -> PyResult<Self> {
        let execution_policy = execution_policy
            .map(fujimod_emulator_cpu::ExecutionPolicy::parse)
            .transpose()
            .map_err(error)?;
        if handover_cache_max.is_some() && handover_cache.is_none() {
            return Err(error("handover_cache_max requires handover_cache".into()));
        }
        if handover_process_settings.is_some() && handover_cache.is_none() {
            return Err(error(
                "handover_process_settings requires handover_cache".into(),
            ));
        }
        let handover_cache = match handover_cache {
            Some(directory) => {
                if !handover {
                    return Err(error("handover_cache requires handover=True".into()));
                }
                let max_bytes = handover_cache_max.unwrap_or(4 << 30);
                if max_bytes == 0 || directory.as_os_str().is_empty() {
                    return Err(error(
                        "handover cache requires a directory and positive size bound".into(),
                    ));
                }
                // The extension, not the interpreter executable, identifies this build.
                let native_module = py
                    .import("fujimod._native")?
                    .getattr("__file__")?
                    .extract()?;
                Some(fujimod_python_base::boot::HandoverCache {
                    directory,
                    max_bytes,
                    native_module,
                    process_settings: handover_process_settings,
                })
            }
            None => None,
        };
        let opened = boot()?
            .open(Inputs {
                configuration_id,
                overlays,
                update,
                boot_rom,
                card_image,
                card_files,
                second_card_image,
                second_card_files,
                scene,
                nand,
                settings,
                clock_seconds_2000,
                preferred_languages,
                camera,
                access_point,
                phone,
                capability_reply,
                camera_settings,
                flash_seeds,
                engine,
                cpu_backend,
                execution_policy,
                unicorn_workers,
                poll_loops,
                handover,
                handover_cache,
                manifest,
                application_plan,
                discovery,
                quantum,
                instruction_rate,
            })
            .map_err(error)?;
        let (backend, read_limit) = match opened {
            Opened::Graph(session) => {
                let read_limit = graph_read_limit(&session)?;
                return Ok(Self::from_graph_session(*session, read_limit));
            }
            Opened::Xp5 {
                session,
                inputs,
                latest_inputs,
                read_limit,
            } => (
                Backend::Xp5(Box::new(super::xp5::Opened {
                    session: *session,
                    inputs: *inputs,
                    latest_inputs,
                })),
                read_limit,
            ),
        };
        Ok(Self {
            driver: None,
            memory_watch: None,
            function_watch: None,
            instruction_points: BTreeMap::new(),
            backend: Some(backend),
            objects: BTreeMap::new(),
            failures: Failures::default(),
            read_limit,
            last_continuation_stop: None,
        })
    }
    #[getter]
    fn boot_quantum(&self) -> PyResult<usize> {
        self.session()?.definition["quantum"]
            .as_u64()
            .and_then(|v| v.try_into().ok())
            .ok_or_else(|| error("board was not constructed from boot inputs".into()))
    }
    /// Applied seed offsets and lengths, without file names or content.
    #[getter]
    fn flash_seed_ranges(&self) -> PyResult<Vec<(u64, usize)>> {
        let Some(seeds) = self.session()?.definition.get("flash_seeds") else {
            return Ok(Vec::new());
        };
        let seeds: Vec<(u64, usize, String)> =
            serde_json::from_value(seeds.clone()).map_err(|failure| error(failure.to_string()))?;
        Ok(seeds
            .into_iter()
            .map(|(offset, size, _)| (offset, size))
            .collect())
    }
    /// The byte this board's DRAM holds at power-on, or None when no camera
    /// measured one (RAM then starts zeroed).
    #[getter]
    fn power_on_ram_fill(&self) -> PyResult<Option<u8>> {
        Ok(declared_power_on_ram_fill(&self.session()?.definition))
    }
    /// The catalog run configuration this board was prepared from.
    #[getter]
    fn configuration_id(&self) -> PyResult<Option<String>> {
        Ok(self
            .session()?
            .definition
            .get("configuration_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned))
    }
    /// The catalog overlays this board was prepared with.
    #[getter]
    fn overlays(&self) -> PyResult<Option<Vec<String>>> {
        let Some(overlays) = self.session()?.definition.get("overlays") else {
            return Ok(None);
        };
        let Some(overlays) = overlays.as_array() else {
            return Err(error("board overlays are not a list".into()));
        };
        overlays
            .iter()
            .map(|overlay| {
                overlay
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| error("board overlay is not a string".into()))
            })
            .collect::<PyResult<Vec<_>>>()
            .map(Some)
    }
    #[pyo3(signature=(instruction_limit=2_000_000_000))]
    fn boot_to_rec(&mut self, py: Python<'_>, instruction_limit: u64) -> PyResult<String> {
        if self.driver.is_some() || !self.instruction_points.is_empty() {
            return Err(error(
                "boot requires no instruction points or isolated call".into(),
            ));
        }
        let owner = Owner::new(self.session_mut()?);
        let result = py.detach(move || owner.run(instruction_limit));
        // Cold reconstruction replaces the CPUs and their hooks. Memory
        // watch records remain available with an incomplete-observation error.
        if self
            .function_watch
            .as_ref()
            .is_some_and(|watch| !watch.is_live())
        {
            self.function_watch.take();
            return Err(error(
                "boot restarted while a function watch was active".into(),
            ));
        }
        result
    }
    fn screenshot<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        Ok(PyBytes::new(
            py,
            &boot()?.screenshot(self.session()?).map_err(error)?,
        ))
    }
}
