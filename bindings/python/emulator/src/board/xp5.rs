//! XP5 ownership on the common native board, with its declared physical inputs.
use super::*;
use fujimod_catalog_configuration::RunEngine;

pub(super) struct Opened {
    pub session: fujimod_emulator_session::Session,
    pub inputs: fujimod_emulator_xp5_board::session::Inputs,
    /// Publishes the inputs of each board a power cycle rebuilds. The session
    /// is rebuilt in place, so the inputs held here reach a dead board once the
    /// supply has cycled; every method that drives the board adopts the newest
    /// ones first ([`Opened::adopt_latest`]).
    pub latest_inputs: Option<fujimod_emulator_xp5_board::power_cycle::LatestInputs>,
}
impl Opened {
    /// Drive the board the session holds now: take the inputs a power cycle
    /// published since the last call.
    pub fn adopt_latest(&mut self) {
        if let Some(latest) = self
            .latest_inputs
            .as_ref()
            .and_then(|latest| latest.borrow_mut().take())
        {
            self.inputs = latest;
        }
    }
}

impl Board {
    pub(super) fn xp5_graph(
        graph: factory::Graph,
        devices: &str,
        assets: &Bound<'_, PyDict>,
        read_limit: usize,
        mode: Mode,
        continue_refusals: bool,
        engine: RunEngine,
        definition: serde_json::Value,
    ) -> PyResult<Self> {
        if continue_refusals {
            return Err(PyValueError::new_err(
                "XP5 does not continue modeled refusals",
            ));
        }
        let mut loaded = BTreeMap::new();
        for (name, bytes) in assets.iter() {
            let bytes = bytes.cast::<PyBytes>()?;
            if bytes.as_bytes().len() > fujimod_emulator_storage::fat::MAX_PRELOAD_BYTES {
                return Err(PyValueError::new_err("XP5 asset exceeds 512 MiB"));
            }
            loaded.insert(name.extract::<String>()?, bytes.as_bytes().to_vec());
        }
        let spec: fujimod_emulator_xp5_board::definition::Definition = json(devices)?;
        let (session, inputs) = spec
            .open(graph, &loaded, engine, mode, definition)
            .map_err(error)?;
        Ok(Self {
            driver: None,
            memory_watch: None,
            function_watch: None,
            instruction_points: BTreeMap::new(),
            backend: Some(Backend::Xp5(Box::new(Opened {
                session,
                inputs,
                latest_inputs: None,
            }))),
            objects: BTreeMap::new(),
            failures: Failures::default(),
            read_limit,
            last_continuation_stop: None,
        })
    }
}

impl Board {
    fn xp5_opened_mut(&mut self, what: &str) -> PyResult<&mut Opened> {
        match self.backend.as_mut() {
            Some(Backend::Xp5(opened)) => {
                opened.adopt_latest();
                Ok(opened)
            }
            _ => Err(PyValueError::new_err(format!(
                "XP5 {what} requires an XP5 graph"
            ))),
        }
    }
}

#[pymethods]
impl Board {
    /// Install a built emulator mod (its `manifest.json` or the directory holding it) between
    /// run slices, with every core stopped. The manifest must be an emulator build of the
    /// firmware the caller names: the board opened from a graph does not know its firmware, so
    /// the identity is the caller's, and the stock word every hook site must hold in guest RAM
    /// is the check against the booted image. The load-ready word must already hold the
    /// declared value; before it does, nothing is written. The payload goes into reservations
    /// that must read as zero, then the hook words are attached all or none; a refused attach
    /// leaves the payload in those reservations. Returns the loader's report (placement,
    /// attachment, translation state and the manifest's symbols as the guest holds them) as
    /// JSON.
    fn xp5_install_mod(
        &mut self,
        build: &str,
        firmware_id: &str,
        firmware_sha256: &str,
    ) -> PyResult<String> {
        use fujimod_emulator_boot::mod_loader;
        let opened = self.xp5_opened_mut("mod install")?;
        let target = mod_loader::Target {
            id: firmware_id,
            sha256: firmware_sha256,
            model: fujimod_emulator_cpu::Model::ArmV8A,
        };
        // The stock words are compared against guest RAM below, before anything is written.
        let mut loaded =
            mod_loader::prepare(target, &[build.to_owned()], |_, _| Ok(())).map_err(error)?;
        let board = &opened.session.board;
        let machine = mod_loader::BoardMachine(board);
        loaded.advance(&machine, board.now(), &[]).map_err(error)?;
        let report = loaded.report(&machine);
        if report["attached"] != true {
            return Err(error(
                "the mod's load-ready word does not hold its value yet; nothing was written".into(),
            ));
        }
        Ok(report.to_string())
    }
    fn xp5_gpio_input(&mut self, port: usize, pin: usize, high: bool) -> PyResult<()> {
        let Some(Backend::Xp5(opened)) = self.backend.as_mut() else {
            return Err(PyValueError::new_err(
                "Physical XP5 GPIO input requires an XP5 graph",
            ));
        };
        opened.adopt_latest();
        opened
            .inputs
            .gpio(&mut opened.session, port, pin, high)
            .map_err(error)
    }
    fn xp5_gpio_level(&mut self, port: usize, pin: usize) -> PyResult<bool> {
        let Some(Backend::Xp5(opened)) = self.backend.as_mut() else {
            return Err(PyValueError::new_err(
                "Physical XP5 GPIO input requires an XP5 graph",
            ));
        };
        opened.adopt_latest();
        opened.inputs.gpio_level(port, pin).map_err(error)
    }
    /// The power controller's registers by index, as last written. Readable
    /// while the supply is off; a board that does not power cycle refuses.
    fn xp5_power_controller_registers(&self) -> PyResult<BTreeMap<usize, u16>> {
        let Some(Backend::Xp5(opened)) = self.backend.as_ref() else {
            return Err(PyValueError::new_err(
                "XP5 power controller registers require an XP5 board",
            ));
        };
        let registers =
            fujimod_emulator_xp5_board::power_cycle::controller_registers(&opened.session)
                .map_err(error)?;
        Ok(registers.into_iter().enumerate().collect())
    }
    /// "on", "off" (powered down, waiting for the wake alarm) or "wake".
    fn xp5_power_supply(&self) -> PyResult<&'static str> {
        use fujimod_emulator_devices::power_supply::Supply;
        let Some(Backend::Xp5(opened)) = self.backend.as_ref() else {
            return Err(PyValueError::new_err(
                "XP5 power supply requires an XP5 board",
            ));
        };
        Ok(
            match fujimod_emulator_xp5_board::power_cycle::supply(&opened.session).map_err(error)? {
                Supply::On => "on",
                Supply::Off => "off",
                Supply::Wake => "wake",
            },
        )
    }
    fn xp5_key(&mut self, at_ns: u64, key: &str, pressed: bool) -> PyResult<()> {
        let Some(Backend::Xp5(opened)) = self.backend.as_mut() else {
            return Err(PyValueError::new_err(
                "Physical XP5 key input requires an XP5 graph",
            ));
        };
        opened.adopt_latest();
        let key = fujimod_emulator_xp5_board::session::Key::parse(key).map_err(error)?;
        opened
            .inputs
            .key(&mut opened.session, at_ns, key, pressed)
            .map_err(error)
    }
    /// Plug (True) or unplug a USB cable from a data host: the connection
    /// status word, the power controller's supply bits and the DWC3 link.
    fn xp5_usb_cable(&mut self, connected: bool) -> PyResult<()> {
        let opened = self.xp5_opened_mut("USB cable input")?;
        opened
            .inputs
            .usb_cable(&mut opened.session, connected)
            .map_err(error)
    }
    /// Only the DWC3 data lines (no supply or status change).
    fn xp5_usb_link(&mut self, connected: bool) -> PyResult<()> {
        let opened = self.xp5_opened_mut("USB link input")?;
        opened
            .inputs
            .usb_link(&mut opened.session, connected)
            .map_err(error)
    }
    fn xp5_usb_bus_reset(&mut self) -> PyResult<()> {
        let opened = self.xp5_opened_mut("USB bus reset")?;
        opened
            .inputs
            .usb_bus_reset(&mut opened.session)
            .map_err(error)
    }
    /// Queue one host transaction on a DWC3 physical endpoint; returns its id.
    #[pyo3(signature=(endpoint, setup, out=None))]
    fn xp5_usb_transaction(
        &mut self,
        endpoint: usize,
        setup: bool,
        out: Option<Vec<u8>>,
    ) -> PyResult<u64> {
        let opened = self.xp5_opened_mut("USB transaction")?;
        opened
            .inputs
            .usb_transaction(&mut opened.session, endpoint, setup, out)
            .map_err(error)
    }
    /// A completed transaction's reply as JSON ("Ack", "Nak", "Stall" or
    /// {"Data": [...]}), or None while it is pending.
    fn xp5_usb_reply(&mut self, transaction: u64) -> PyResult<Option<String>> {
        let Some(Backend::Xp5(opened)) = self.backend.as_mut() else {
            return Err(PyValueError::new_err("XP5 USB reply requires an XP5 graph"));
        };
        opened.adopt_latest();
        Ok(opened
            .inputs
            .usb_reply(&opened.session, transaction)
            .map_err(error)?
            .map(|reply| serde_json::to_string(&reply).unwrap()))
    }
    fn xp5_usb_consume(&mut self, transaction: u64) -> PyResult<()> {
        let opened = self.xp5_opened_mut("USB reply release")?;
        opened
            .inputs
            .usb_consume(&mut opened.session, transaction)
            .map_err(error)
    }
    /// The DWC3 saved state (registers, endpoints, running) as JSON.
    fn xp5_usb_state(&mut self) -> PyResult<String> {
        let Some(Backend::Xp5(opened)) = self.backend.as_mut() else {
            return Err(PyValueError::new_err("XP5 USB state requires an XP5 graph"));
        };
        opened.adopt_latest();
        Ok(opened
            .inputs
            .usb_state(&opened.session)
            .map_err(error)?
            .to_string())
    }
    /// Queue a latched dial or switch position (`iso`, `ss`, `ev`, `drive`,
    /// `focus`, `mode`, `power` on the X-T5) at an absolute guest nanosecond.
    fn xp5_set_position(&mut self, at_ns: u64, dial: &str, position: &str) -> PyResult<()> {
        let Some(Backend::Xp5(opened)) = self.backend.as_mut() else {
            return Err(PyValueError::new_err(
                "Physical XP5 position input requires an XP5 graph",
            ));
        };
        opened
            .inputs
            .set_position(&mut opened.session, at_ns, dial, position)
            .map_err(error)
    }
}
