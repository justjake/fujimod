//! Native X-Processor Pro graph construction; no host device adapters.
use super::*;
impl Board {
    pub(super) fn xpp_graph(
        graph: factory::Graph,
        devices: &str,
        assets: &Bound<'_, PyDict>,
        read_limit: usize,
        mode: Mode,
        engine: RunEngine,
        continue_refusals: bool,
        definition: serde_json::Value,
    ) -> PyResult<Self> {
        let mut loaded = BTreeMap::new();
        for (name, bytes) in assets.iter() {
            let bytes = bytes.cast::<PyBytes>()?;
            // A card's ffboot.bin is the whole RAM image up to the highest
            // delivered byte, and a body whose qualified mod regions sit far
            // above the stock image (the X-Pro2's start above 300 MiB) makes
            // that file larger than any earlier X-Processor Pro card. The
            // board itself accepts any asset its declared DRAM covers.
            if bytes.as_bytes().len() > 1 << 30 {
                return Err(PyValueError::new_err(
                    "X-Processor Pro asset exceeds 1 GiB",
                ));
            }
            loaded.insert(name.extract::<String>()?, bytes.as_bytes().to_vec());
        }
        if continue_refusals {
            return Err(PyValueError::new_err(
                "X-Processor Pro does not continue modeled refusals",
            ));
        }
        let session =
            fujimod_emulator_xpp::board::build(graph, json(devices)?, &loaded, mode, engine)
                .and_then(|board| board.into_session(definition))
                .map_err(error)?;
        Ok(Self {
            driver: None,
            memory_watch: None,
            function_watch: None,
            instruction_points: BTreeMap::new(),
            backend: Some(Backend::Graph(session)),
            objects: BTreeMap::new(),
            failures: Failures::default(),
            read_limit,
            last_continuation_stop: None,
        })
    }
}
