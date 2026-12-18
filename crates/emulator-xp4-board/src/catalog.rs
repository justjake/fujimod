//! The XP4 board definition built from the catalog: the processor's blocks
//! with the selected body profile's overrides, and the body's inputs.
//!
//! Every value comes from a record. A block keeps its window, interrupt
//! outputs and device model; the body profile replaces a block's device only
//! through `block_overrides`.
use fujimod_catalog::reference::ResolvedSelection;
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator_xp4_io::lens_link;
use serde_json::{Map, Value, json};

/// One processor block with the device the selected body leaves in place.
#[derive(Clone, Copy)]
pub struct Block<'a> {
    pub raw: &'a Value,
    pub device: &'a Value,
}
impl<'a> Block<'a> {
    pub fn id(&self) -> &'a str {
        self.raw["id"].as_str().unwrap_or_default()
    }
    pub fn base(&self) -> u64 {
        self.raw["base"].as_u64().unwrap_or_default()
    }
    pub fn size(&self) -> u64 {
        self.raw["size"].as_u64().unwrap_or_default()
    }
    pub fn interrupts(&self) -> &'a [Value] {
        self.raw["interrupts"].as_array().map_or(&[], Vec::as_slice)
    }
    /// The line of the named output, or of the first output.
    pub fn interrupt(&self, output: Option<&str>) -> Option<u64> {
        self.interrupts()
            .iter()
            .find(|row| output.is_none_or(|name| row["output"] == name))
            .and_then(|row| row["line"].as_u64())
    }
    pub fn lines(&self) -> Vec<u64> {
        self.interrupts()
            .iter()
            .filter_map(|row| row["line"].as_u64())
            .collect()
    }
    pub fn field(&self, name: &str) -> Result<&'a Value, String> {
        self.device
            .get(name)
            .ok_or_else(|| format!("block {} declares no {name}", self.id()))
    }
    pub fn number(&self, name: &str) -> Result<u64, String> {
        self.field(name)?
            .as_u64()
            .ok_or_else(|| format!("block {} {name} is not a number", self.id()))
    }
}

/// The processor's blocks, the body profile and the processor record.
pub struct Catalog {
    soc: Value,
    rows: Vec<(Value, Value)>,
    ips: Map<String, Value>,
    body: Value,
    firmware: Value,
    /// The read and standby gates of each image-sensor part the body installs, as
    /// `[register, mask]` pairs or null.
    image_sensors: Vec<Value>,
    xp4_lens_link: Option<lens_link::Config>,
    pub board: Value,
}
impl Catalog {
    pub fn new(resolved: &ResolvedConfiguration) -> Result<Self, String> {
        let mut soc = serde_json::to_value(&resolved.reference.soc).map_err(|e| e.to_string())?;
        // The instruction rate is an emulation choice of the processor, kept beside
        // its hardware record; the body's execution clock overrides it.
        if let (Some(soc), Some(rate)) = (
            soc.as_object_mut(),
            resolved.processor_emulation()?.instructions_per_tick,
        ) {
            soc.insert(
                "instructions_per_tick".into(),
                serde_json::to_value(rate).map_err(|e| e.to_string())?,
            );
        }
        let mut board = match resolved.board() {
            Some(board) => serde_json::to_value(board).map_err(|e| e.to_string())?,
            None => json!({}),
        };
        // The body's reset inputs join its board, as the Python builder merges them.
        if let Some(inputs) = resolved.hardware_inputs() {
            let inputs = serde_json::to_value(inputs).map_err(|e| e.to_string())?;
            if let (Some(board), Some(reset)) = (board.as_object_mut(), inputs.as_object()) {
                board.extend(reset.clone());
            }
        }
        let mut replacements = Map::new();
        for row in board["block_overrides"].as_array().into_iter().flatten() {
            let id = row["block_id"]
                .as_str()
                .ok_or("a block override names no block")?;
            replacements.insert(id.into(), row["device"].clone());
        }
        let blocks = soc["blocks"]
            .as_array()
            .ok_or("the processor record has no blocks")?;
        for id in replacements.keys() {
            if !blocks.iter().any(|row| row["id"] == id.as_str()) {
                return Err(format!(
                    "body override names an absent processor block: {id}"
                ));
            }
        }
        let rows: Vec<(Value, Value)> = blocks
            .iter()
            .map(|row| {
                let id = row["id"].as_str().unwrap_or_default();
                let device = replacements
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| row["device"].clone());
                (row.clone(), device)
            })
            .collect();
        let reference = fujimod_catalog::reference::ReferenceCatalog::bundled()?;
        let mut ips = Map::new();
        for (row, _) in &rows {
            if let Some(id) = row["ip"].as_str()
                && let Some(ip) = reference.ip(id)
            {
                ips.insert(
                    id.into(),
                    serde_json::to_value(ip).map_err(|e| e.to_string())?,
                );
            }
        }
        let body = serde_json::to_value(&resolved.reference.body).map_err(|e| e.to_string())?;
        let firmware =
            serde_json::to_value(&resolved.reference.firmware).map_err(|e| e.to_string())?;
        let image_sensors = resolved
            .reference
            .parts
            .iter()
            .filter_map(|part| match &part.model {
                fujimod_catalog::reference::PartModel::Peripheral {
                    interface:
                        fujimod_catalog::assembly::PeripheralPart::ImageSensor {
                            read_gate,
                            standby_gate,
                            ..
                        },
                } => {
                    let pair = |gate: &Option<fujimod_catalog::assembly::SensorRegisterBits>| {
                        gate.map_or(Value::Null, |gate| json!([gate.register, gate.mask]))
                    };
                    Some(json!([pair(read_gate), pair(standby_gate)]))
                }
                _ => None,
            })
            .collect();
        Ok(Self {
            soc,
            rows,
            ips,
            body,
            firmware,
            image_sensors,
            xp4_lens_link: xp4_lens_link(&resolved.reference)?,
            board,
        })
    }
    pub fn blocks(&self) -> impl Iterator<Item = Block<'_>> {
        self.rows.iter().map(|(raw, device)| Block { raw, device })
    }
    /// Blocks whose selected device has `model`, in record order.
    pub fn with_device(&self, model: &str) -> Vec<Block<'_>> {
        self.blocks()
            .filter(|b| b.device["model"] == model)
            .collect()
    }
    /// The first block carrying `model`.
    pub fn device(&self, model: &str) -> Option<Block<'_>> {
        self.with_device(model).into_iter().next()
    }
    pub fn block(&self, id: &str) -> Result<Block<'_>, String> {
        let mut matches = self.blocks().filter(|b| b.id() == id);
        match (matches.next(), matches.next()) {
            (Some(block), None) => Ok(block),
            _ => Err(format!(
                "the processor must declare block {id} exactly once"
            )),
        }
    }
    pub fn soc(&self) -> &Value {
        &self.soc
    }

    /// The definition fields the processor record decides.
    pub fn processor_fields(&self) -> Result<Map<String, Value>, String> {
        let mut out = Map::new();
        let processors = self.soc["processors"].as_array().ok_or("no processors")?;
        out.insert("cores".into(), json!(processors.len()));
        let aprofile = &processors.first().ok_or("no processors")?["aprofile"];
        out.insert("cbar".into(), aprofile["configuration_base"].clone());
        let caches = &aprofile["caches"];
        if caches.is_object() {
            out.insert(
                "cache_sizes".into(),
                json!([
                    caches["l1_data_bytes"],
                    caches["l1_instruction_bytes"],
                    caches["l2_bytes"]
                ]),
            );
        }
        if let Some(timer) = self.device("interval_timer") {
            out.insert("timer_base".into(), json!(timer.base()));
            out.insert("timer_layout".into(), timer.field("layout")?.clone());
            let routes = timer
                .interrupts()
                .iter()
                .map(|row| {
                    let channel = row["output"]
                        .as_str()
                        .and_then(|name| name.strip_prefix("channel"))
                        .and_then(|n| n.parse::<u64>().ok())
                        .ok_or("an interval-timer output is not a channel")?;
                    Ok(json!([channel, row["line"]]))
                })
                .collect::<Result<Vec<_>, String>>()?;
            out.insert("timer_routes".into(), json!(routes));
        }
        if let Some(flash) = self.device("serial_flash") {
            out.insert("storage_irq".into(), json!(flash.interrupt(None)));
            if let Some(dma) = self.device("dma") {
                out.insert("storage_dma_routes".into(), json!(dma.lines()));
            }
        }
        if let Some(block) = self.device("decompressor") {
            out.insert(
                "decompressor".into(),
                json!([block.base(), block.interrupt(None)]),
            );
        }
        if let Some(block) = self.device("dmp") {
            out.insert("dmp".into(), json!([block.base(), block.interrupt(None)]));
        }
        if let Some(block) = self.device("io_groups") {
            out.insert("io_group_base".into(), json!(block.base()));
        }
        let requests = self
            .blocks()
            .filter(|b| {
                matches!(
                    b.device["model"].as_str(),
                    Some("control_request" | "control_group")
                )
            })
            .map(|b| {
                Ok(json!([
                    b.base() + b.number("request_offset")?,
                    b.number("ack_ticks")?
                ]))
            })
            .collect::<Result<Vec<_>, String>>()?;
        out.insert("control_requests".into(), json!(requests));
        self.output_fields(&mut out)?;
        self.register_storage_fields(&mut out)?;
        out.insert("xpp_register_blocks".into(), json!(self.register_blocks()?));
        if let Some(sram) = self.soc["memory_regions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["id"] == "boot-sram")
        {
            out.insert(
                "boot_sram".into(),
                json!([sram["base"], sram["size"]["bytes"]]),
            );
        }
        if self.soc["id"] == "xp4" {
            self.xp4_fields(&mut out)?;
        }
        Ok(out)
    }

    /// The definition fields the body's inputs decide.
    pub fn body_fields(&self) -> Result<Map<String, Value>, String> {
        let board = &self.board;
        let mut out = Map::new();
        let ram = self.firmware["dram_address_space"]["limit_bytes"]
            .as_u64()
            .or_else(|| self.body["dram_bytes"].as_u64())
            .ok_or("neither the body nor the firmware declares a DRAM size")?;
        out.insert("ram_size".into(), json!(ram));
        if let Some(bus) = self.firmware["dram_address_space"]["bus_limit_bytes"].as_u64() {
            out.insert("bus_dram_limit".into(), json!(bus));
        }
        let mut labels = self.firmware["installation"]["entry_labels"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(address, _)| {
                u64::from_str_radix(address.trim_start_matches("0x"), 16)
                    .map_err(|_| format!("entry label address {address} is not hexadecimal"))
            })
            .collect::<Result<Vec<u64>, String>>()?;
        labels.sort_unstable();
        out.insert("labels".into(), json!(labels));
        let declared = &self.soc["instructions_per_tick"];
        let rate = match &board["execution_clock"]["instructions_per_tick"] {
            Value::Array(rate) => rate.clone(),
            _ if declared.is_object() => vec![
                declared["numerator"].clone(),
                declared["denominator"].clone(),
            ],
            _ => {
                return Err(
                    "neither the processor emulation nor the body declares an instruction rate"
                        .into(),
                );
            }
        };
        let (n, d) = (
            rate.first().and_then(Value::as_u64),
            rate.get(1).and_then(Value::as_u64),
        );
        if rate.len() != 2
            || !matches!((n, d), (Some(n), Some(d)) if d >= 1 && n >= d && n <= 1 << 32)
        {
            return Err(
                "A7 instruction throughput requires a positive ratio of at least one".into(),
            );
        }
        out.insert("instructions_per_tick".into(), json!(rate));
        let chip = &board["serial_flash"];
        if chip.is_object() {
            let g = &chip["geometry"];
            out.insert(
                "storage_geometry".into(),
                json!([
                    g["erase_bytes"],
                    g["page_bytes"],
                    g["erase_ticks"],
                    g["page_ticks"]
                ]),
            );
            out.insert("storage_jedec".into(), chip["jedec_id"].clone());
        }
        if let Some(adc) = self.device("adc").filter(|b| b.id() != "temperature") {
            let input = &board["adc_input"];
            if !input.is_object() {
                return Err("XP4 ADC controller requires its explicit external inputs".into());
            }
            out.insert(
                "adc".into(),
                json!([input["samples"], adc.number("sample_ticks")?]),
            );
        }
        if let Some(temperature) = self
            .with_device("adc")
            .into_iter()
            .find(|b| b.id() == "temperature")
        {
            out.insert(
                "temperature".into(),
                json!([
                    board["temperature_input"]["millicelsius"],
                    temperature.number("sample_ticks")?
                ]),
            );
        }
        if self.device("gpio").is_some() {
            out.insert("gpio".into(), board["gpio_input"]["levels"].clone());
            let pad_readback = &board["gpio_input"]["pad_readback"];
            if !pad_readback.is_null() {
                out.insert("gpio_pad_readback".into(), pad_readback.clone());
            }
        }
        if let Some(shutter) = board["shutter"].as_object() {
            let mut wiring = shutter.clone();
            wiring.remove("basis");
            out.insert("xpp_shutter".into(), Value::Object(wiring));
        }
        if let Some(buses) = board["byte_i2c_inputs"].as_object() {
            let controllers = buses
                .iter()
                .map(|(bus, input)| {
                    let block = self.block(&format!("byte-i2c-{bus}"))?;
                    if block.device["model"] != "byte_i2c" {
                        return Err(format!("{} is not a byte I2C controller", block.id()));
                    }
                    let irq = block
                        .interrupt(None)
                        .ok_or_else(|| format!("{} has no interrupt line", block.id()))?;
                    let peer = match (input["touch_chip"].as_object(), input["register_chip"].as_object()) {
                        (Some(_), Some(_)) => {
                            return Err(format!(
                                "byte I2C bus {bus} declares both a touch chip and a register chip"
                            ));
                        }
                        (Some(touch), None) => {
                            let mut profile = touch.clone();
                            profile.remove("basis");
                            json!({"Touch": profile})
                        }
                        (None, Some(chip)) => {
                            let mut registers = serde_json::Map::new();
                            for pair in chip["registers"].as_array().into_iter().flatten() {
                                let register = pair[0].as_u64().ok_or_else(|| {
                                    format!("byte I2C bus {bus} register chip has a bad register")
                                })?;
                                if registers
                                    .insert(register.to_string(), pair[1].clone())
                                    .is_some()
                                {
                                    return Err(format!(
                                        "byte I2C bus {bus} register chip declares register {register:#x} twice"
                                    ));
                                }
                            }
                            json!({"Register": {"address": chip["address"], "registers": registers}})
                        }
                        (None, None) => json!("Empty"),
                    };
                    Ok(json!({
                        "base": block.base(),
                        "irq": irq,
                        "profile": {
                            "reset": {"ccr": 0, "adr": 0, "csr": 0, "fsr": 0},
                            "byte_ticks": block.number("byte_ticks")?,
                        },
                        "peer": peer,
                    }))
                })
                .collect::<Result<Vec<_>, String>>()?;
            out.insert("byte_i2c".into(), json!(controllers));
        }
        if let Some(lens) = &self.xp4_lens_link {
            out.insert("xp4_lens_link".into(), json!(lens));
        }
        let routes = board["gpio_interrupts"]["routes"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        out.insert("gpio_interrupts".into(), json!(routes.iter().map(|r| json!({
            "port": r["port"], "pin": r["pin"], "line": r["line"], "active_high": r["active_high"]})).collect::<Vec<_>>()));
        let spi: Vec<(String, Block<'_>)> = self
            .with_device("spi")
            .into_iter()
            .map(|b| (b.id().trim_start_matches("spi").to_string(), b))
            .collect();
        let inputs = board["spi_inputs"].as_object().cloned().unwrap_or_default();
        let mut ports: Vec<&String> = spi.iter().map(|(p, _)| p).collect();
        ports.sort();
        let mut declared: Vec<&String> = inputs.keys().collect();
        declared.sort();
        if ports != declared {
            return Err(
                "XP4 SPI controller and explicit MISO input must be selected together".into(),
            );
        }
        let mut plain = Vec::new();
        let mut unknown = Vec::new();
        for (port, block) in &spi {
            let pin = &inputs[port.as_str()];
            if crate::spi_selection::unknown_spi_input(pin)? {
                unknown.push(block.base());
                continue;
            }
            let high = crate::spi_selection::fixed_spi_level(pin)?;
            if let Some(link) = pin.get("stabilizer_link") {
                if pin.get("power_registers").is_some()
                    || pin.get("power_checksum_registers").is_some()
                {
                    return Err("XP4 SPI port selects both power and stabilizer peers".into());
                }
                let mut peer = link
                    .as_object()
                    .ok_or("invalid XP4 stabilizer link")?
                    .clone();
                peer.remove("basis");
                if let Some(loader) = peer.get_mut("loader").and_then(Value::as_object_mut) {
                    loader.remove("basis");
                }
                peer.insert("base".into(), json!(block.base()));
                peer.insert("idle".into(), json!(high));
                if out
                    .insert("stabilizer_link".into(), Value::Object(peer))
                    .is_some()
                {
                    return Err("XP4 board selects more than one stabilizer link".into());
                }
            } else if let Some(power) = pin.get("power_registers") {
                let cs = &power["chip_select"];
                out.insert(
                    "power_spi".into(),
                    json!([
                        block.base(),
                        high,
                        cs["port"],
                        cs["pin"],
                        cs["active_high"],
                        power["inputs"],
                        power["rtc_ticks_per_second"]
                    ]),
                );
            } else if let Some(power) = pin.get("power_checksum_registers") {
                let cs = &power["chip_select"];
                let writes: Vec<Value> = power["disable_writes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| json!([r["register"], r["value"]]))
                    .collect();
                out.insert(
                    "checksum_power_spi".into(),
                    json!([
                        block.base(),
                        high,
                        cs["port"],
                        cs["pin"],
                        cs["active_high"],
                        power["inputs"],
                        writes,
                        power.get("rtc").cloned().unwrap_or(Value::Null),
                        power["retained_registers"]
                    ]),
                );
                if let Some(masks) = power.get("input_masks") {
                    out.insert("checksum_power_inputs".into(), masks.clone());
                }
                if let Some(alarm) = power.get("alarm") {
                    out.insert(
                        "checksum_power_alarm".into(),
                        json!({"enable": alarm["enable"], "seconds": alarm["seconds"]}),
                    );
                }
                if let Some(rules) = power.get("rules") {
                    let mut rules = rules.clone();
                    if let Some(rules) = rules.as_object_mut() {
                        rules.remove("basis");
                    }
                    out.insert("checksum_power_rules".into(), rules);
                }
            } else {
                plain.push(json!([block.base(), high]));
            }
        }
        out.insert("spi_inputs".into(), json!(plain));
        if !unknown.is_empty() {
            out.insert("unknown_spi_inputs".into(), json!(unknown));
        }
        let mut hosts = Vec::new();
        for card in board["sd_cards"].as_array().into_iter().flatten() {
            let base = card["host_base"]
                .as_u64()
                .ok_or("an SD card names no host")?;
            let host = self
                .with_device("sd_host")
                .into_iter()
                .find(|h| h.base() == base)
                .ok_or_else(|| format!("SD card host {base:#x} is not a declared SD host"))?;
            let c = &card["card"];
            let d = host.device;
            hosts.push(json!({
                "options": {"base": base, "transfer_ticks": d["transfer_ticks"], "clock_ticks": d["clock_ticks"],
                    "rca": c["rca"], "ram_bytes": ram, "high_speed": c["high_speed"],
                    "capabilities": d["capabilities"], "capabilities_2": d["capabilities_2"],
                    "slot_and_version": d["slot_and_version"],
                    "vendor_offsets": d.get("vendor_offsets").cloned().unwrap_or(json!([]))},
                "card": {"sectors": c["sectors"], "max_dirty_sectors": 1u64 << 21,
                    "partition_start": c["format"]["partition_start"],
                    "sectors_per_cluster": c["format"]["sectors_per_cluster"], "label": c["format"]["label"]},
                "irq": host.interrupt(None),
                // A slot the catalog declares empty boots with open contacts.
                "card_absent": card["present"] == false}));
        }
        out.insert("sd_hosts".into(), json!(hosts));
        if let Some(command) = self.device("sensor_command") {
            let receiver = self
                .device("imaging_receiver")
                .ok_or("the sensor command block needs a receiver")?;
            let sensor = &board["sensor_input"];
            // The sensor chip's gates are the body's one image-sensor part.
            let [gates] = self.image_sensors.as_slice() else {
                return Err(format!(
                    "the sensor command block needs exactly one image-sensor part; the body \
                     installs {}",
                    self.image_sensors.len()
                ));
            };
            let lines = |block: Block<'_>, prefix: &str| -> Vec<Value> {
                block
                    .interrupts()
                    .iter()
                    .filter(|row| {
                        row["output"]
                            .as_str()
                            .is_some_and(|o| o.starts_with(prefix))
                    })
                    .map(|row| row["line"].clone())
                    .collect()
            };
            let buffer = match self.device("imaging_input_buffer") {
                None => Value::Null,
                Some(buffer) => {
                    let region = buffer.field("sram_region_id")?;
                    let sram = self.soc["memory_regions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|row| &row["id"] == region)
                        .ok_or("the input buffer names an absent memory region")?;
                    json!([
                        buffer.base(),
                        buffer.interrupt(None),
                        buffer.number("reset_ticks")?,
                        sram["base"],
                        buffer.number("bank_bytes")?,
                        sensor["statistics_scene"]
                    ])
                }
            };
            out.insert(
                "imaging".into(),
                json!([
                    [
                        command.base(),
                        receiver.base(),
                        lines(receiver, "normal"),
                        lines(receiver, "error"),
                        lines(command, "timing"),
                        lines(receiver, "raw-dma")
                    ],
                    [
                        sensor["frame_period_ticks"],
                        sensor["frame_active_ticks"],
                        command.number("command_ticks")?,
                        command.number("reset_ticks")?
                    ],
                    gates,
                    buffer
                ]),
            );
            if sensor["single_read_descriptor"] == true {
                out.insert("sensor_single_read_descriptor".into(), json!(true));
            }
            // The sensor pulses its frame start line at every frame start,
            // with no enable or status word.
            match lines(command, "frame-start").as_slice() {
                [] => {}
                [line] => {
                    out.insert("imaging_frame_start_pulse".into(), line.clone());
                }
                more => {
                    return Err(format!(
                        "the sensor command block declares {} frame start lines",
                        more.len()
                    ));
                }
            }
            if let Some(line) = command.interrupt(Some("unit-complete")) {
                out.insert("imaging_unit_irq".into(), json!(line));
            }
        }
        let usb_input = &board["usb_input"];
        if let Some(usb) = self.device("usb").filter(|_| usb_input.is_object()) {
            let speed = match usb_input["speed"].as_str() {
                Some("high") => 0,
                Some("super") => 4,
                other => return Err(format!("unknown USB speed {other:?}")),
            };
            out.insert(
                "usb".into(),
                json!([
                    usb.base(),
                    usb.interrupt(None),
                    usb.number("command_ticks")?,
                    usb.number("transaction_ticks")?,
                    speed
                ]),
            );
        }
        if let Some(channels) = board["xp4_storage_dma_linked"]["channels"].as_array() {
            out.insert("storage_dma_linked".into(), json!(channels));
        }
        if let Some(panel) = board["xp4_dotlcd"].as_object() {
            let mut config = panel.clone();
            config.remove("basis");
            out.insert("xp4_dotlcd".into(), Value::Object(config));
        }
        let cpu_tick = || {
            self.soc["clocks"]
                .as_array()
                .and_then(|clocks| clocks.iter().find(|c| c["id"] == "cpu-tick"))
                .and_then(|c| c["frequency_hz"].as_u64())
        };
        let audio = &board["xp4_storage_dma_audio"];
        if audio.is_object() {
            let hz = cpu_tick()
                .ok_or("XP4 storage DMA audio needs the processor's cpu-tick frequency")?;
            out.insert(
                "storage_dma_audio".into(),
                json!({"channels": audio["channels"], "bytes_per_second": audio["bytes_per_second"],
                "ticks_per_second": hz, "irq_at_end": audio["irq_at_end"]}),
            );
        }
        let timing = &board["xp4_sensor_frame_timing"];
        if timing.is_object() {
            let hz = cpu_tick()
                .ok_or("XP4 sensor frame timing needs the processor's cpu-tick frequency")?;
            out.insert(
                "imaging_frame_timing".into(),
                json!({"readout": timing["readout"], "shutter_register": timing["shutter_register"],
                "clock_hz": timing["clock_hz"], "ticks_per_second": hz}),
            );
        }
        let video = &board["xp4_video"];
        if video.is_object() {
            let mut unit = json!({"base": video["base"], "irq": video["irq"],
                "ticks": video["ticks"], "queues": video["queues"],
                "go_state_change": true, "stop_state_change": true});
            // Stand-in pictures: a 3840 x 2160 level 5.1 H.264 stream, or fixed H.265 NAL units.
            match video["encoder"].as_str() {
                Some("h264") => unit["h264"] = json!({"width": 3840, "height": 2160, "level": 51}),
                Some("h265") => unit["h265"] = json!(true),
                _ => return Err("XP4 video unit needs an encoder".into()),
            }
            out.insert("mali_v61".into(), unit);
        }
        if let Some(dials) = board["countdown_dials"]["dials"].as_array() {
            out.insert("countdown_dials".into(), json!(dials.iter().map(|d| json!({"name": d["control"],
                "channel": d["channel"], "phase_ticks": d["phase_ticks"], "rest_phase": d["rest_phase"]}))
                .collect::<Vec<_>>()));
        }
        if let Some(dials) = board["adc_dials"]["dials"].as_array() {
            out.insert(
                "adc_dials".into(),
                json!(
                    dials
                        .iter()
                        .map(|d| json!({"name": d["control"], "channels": d["channels"],
                            "low": d["low"], "high": d["high"],
                            "phase_ticks": d["phase_ticks"], "rest_phase": d["rest_phase"]}))
                        .collect::<Vec<_>>()
                ),
            );
        }
        Ok(out)
    }

    /// Register blocks with their declared behaviors, those with an `order`
    /// first in that order, the rest in record order.
    fn register_blocks(&self) -> Result<Vec<Value>, String> {
        let mut blocks = self.with_device("register_block");
        blocks.sort_by_key(|b| {
            (
                b.device["order"].is_null(),
                b.device["order"].as_u64().unwrap_or(0),
            )
        });
        let bits = |b: &Value| json!([b["offset"], b["mask"]]);
        let optional = |b: &Value| if b.is_null() { Value::Null } else { bits(b) };
        let period = |declared: &Value| match &self.board["imaging_frames"]["period_ticks"] {
            Value::Null => declared.clone(),
            period => period.clone(),
        };
        blocks
            .into_iter()
            .map(|b| {
                let d = b.device;
                let rows = |key: &str| d[key].as_array().cloned().unwrap_or_default();
                let frames = &d["frames"];
                let job = &d["job"];
                Ok(json!({
                    "base": b.base(), "size": b.size(),
                    "idle": rows("idle_bits").iter().map(bits).collect::<Vec<_>>(),
                    "frames": if frames.is_null() { Value::Null } else { json!({
                        "start": bits(&frames["start"]), "stopped": bits(&frames["stopped"]),
                        "irq": b.interrupt(Some("frame")).or(b.interrupt(None)),
                        "period_ticks": period(&frames["period_ticks"])}) },
                    "job": if job.is_null() { Value::Null } else { json!({
                        "start": bits(&job["start"]), "status": optional(&job["status"]),
                        "stop": optional(&job["stop"]),
                        "irq": b.interrupt(Some("interrupt")).or(b.interrupt(None)), "ticks": job["ticks"]}) },
                    "fixed": rows("fixed_words").iter().map(|w| json!([w["offset"], w["value"]])).collect::<Vec<_>>(),
                    "commands": rows("commands"),
                }))
            })
            .collect()
    }

    /// Whether the board builds a device for `block`. A block with no device,
    /// a device this board does not model, or an SD host with no declared SD
    /// card leaves its window to register storage.
    pub fn builds(&self, block: Block<'_>) -> bool {
        match block.device["model"].as_str() {
            None | Some("register_storage") => false,
            Some("byte_i2c") => block
                .id()
                .strip_prefix("byte-i2c-")
                .is_some_and(|bus| self.board["byte_i2c_inputs"].get(bus).is_some()),
            Some("sd_host") => self.sd_card_hosts().contains(&block.base()),
            Some(_) => true,
        }
    }

    /// Whether `block`'s window is register storage: a register-storage block,
    /// or a byte I2C channel that keeps storage when the body declares no bus.
    fn keeps_storage(&self, block: Block<'_>) -> bool {
        match block.device["model"].as_str() {
            Some("register_storage") => true,
            Some("byte_i2c") => block.device["storage_without_bus"] == true && !self.builds(block),
            _ => false,
        }
    }

    /// The SD host windows the body declares an SD card in.
    fn sd_card_hosts(&self) -> Vec<u64> {
        self.board["sd_cards"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|card| card["host_base"].as_u64())
            .collect()
    }

    /// Install specialized command words alongside the remaining storage ranges.
    fn register_storage_fields(&self, out: &mut Map<String, Value>) -> Result<(), String> {
        let mut commands = Vec::new();
        for block in self.with_device("bank_command") {
            if block.size() != 4 || !block.base().is_multiple_of(4) {
                return Err(format!(
                    "bank command {} requires one aligned word",
                    block.id()
                ));
            }
            commands.push(block.base());
        }
        if !commands.is_empty() {
            out.insert("bank_command_registers".into(), json!(commands));
        }
        out.insert("register_banks".into(), json!(self.register_storage()?));
        Ok(())
    }

    /// Register-storage windows less every address another selected block owns,
    /// as `[low, high)` ranges in record order.
    pub fn register_storage(&self) -> Result<Vec<(u64, u64)>, String> {
        let mut owned: Vec<(u64, u64)> = Vec::new();
        for block in self.blocks().filter(|&b| self.builds(b)) {
            owned.push((block.base(), block.base() + block.size()));
            // Windows the device names as its own (`*_block_id`, `*_block_ids`).
            for (key, value) in block.device.as_object().into_iter().flatten() {
                let ids: Vec<&Value> = match value {
                    Value::String(_) if key.ends_with("_block_id") => vec![value],
                    Value::Array(rows) if key.ends_with("_block_ids") => rows.iter().collect(),
                    _ => continue,
                };
                for id in ids {
                    let named = self.block(id.as_str().unwrap_or_default())?;
                    owned.push((named.base(), named.base() + named.size()));
                }
            }
        }
        // Each SD clock model owns its halfword.
        for clock in self.sd_clock_words()? {
            owned.push((clock.0, clock.0 + 2));
        }
        let mut out = Vec::new();
        for block in self.blocks().filter(|&b| self.keeps_storage(b)) {
            let mut segments = vec![(block.base(), block.base() + block.size())];
            for &(lo, hi) in &owned {
                segments = segments
                    .into_iter()
                    .flat_map(|(a, b)| {
                        if hi <= a || b <= lo {
                            vec![(a, b)]
                        } else {
                            [(a, lo.max(a)), (hi.min(b), b)]
                                .into_iter()
                                .filter(|(x, y)| x < y)
                                .collect()
                        }
                    })
                    .collect();
            }
            out.extend(segments);
        }
        Ok(out)
    }

    /// The offset of `register` in the design `block` instantiates.
    fn register_offset(&self, block: Block<'_>, register: &str) -> Result<u64, String> {
        let ip = block.raw["ip"]
            .as_str()
            .ok_or_else(|| format!("block {} names no design", block.id()))?;
        self.ips
            .get(ip)
            .and_then(|design| design["registers"].as_array())
            .and_then(|rows| rows.iter().find(|row| row["name"] == register))
            .and_then(|row| row["offset"].as_u64())
            .ok_or_else(|| format!("design {ip} declares no {register} register"))
    }

    /// Displays, video outputs, USB, input pins and SD card clocks.
    fn output_fields(&self, out: &mut Map<String, Value>) -> Result<(), String> {
        let lcdc = self
            .with_device("display")
            .into_iter()
            .filter(|b| b.device.get("pixel_clock_ticks").is_some())
            .map(|b| {
                let mut row = vec![json!(b.base()), b.device["pixel_clock_ticks"].clone()];
                row.extend(b.lines().into_iter().map(Value::from));
                row.push(
                    b.device
                        .get("picture_layout")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                for layout in ["video_layout", "overlay_layout"] {
                    row.push(b.device.get(layout).cloned().unwrap_or(Value::Null));
                }
                Ok(Value::Array(row))
            })
            .collect::<Result<Vec<_>, String>>()?;
        out.insert("lcdc".into(), json!(lcdc));
        let movdc = self.with_device("movdc");
        let frames = &self.board["processed_frame_input"];
        if !movdc.is_empty() && !frames.is_object() {
            return Err("video outputs require the body's processed frame input".into());
        }
        let movdc = movdc
            .into_iter()
            .map(|b| {
                Ok(json!([
                    b.base(),
                    b.interrupt(None),
                    b.number("reset_ticks")?,
                    frames["frame_period_ticks"],
                    frames["luma"]
                ]))
            })
            .collect::<Result<Vec<_>, String>>()?;
        out.insert("movdc".into(), json!(movdc));
        // The PHY's reset registers are read from a body, so a body that
        // declares none (the X-T4 2.12) runs without the PHY, as before.
        let input = &self.board["usb_phy_input"];
        if let Some(phy) = self.device("usb_phy").filter(|_| input.is_object()) {
            out.insert(
                "usb_phy".into(),
                json!([phy.base(), input["registers"], input["parallel"]]),
            );
        }
        let cable = &self.board["usb_cable"];
        if let Some(usb) = self.device("xpp_usb").filter(|_| cable.is_object()) {
            let speed = match cable["speed"].as_str() {
                Some("high") => 0,
                Some("super") => 4,
                other => return Err(format!("unknown USB cable speed {other:?}")),
            };
            out.insert(
                "xpp_usb".into(),
                json!([
                    usb.base(),
                    usb.interrupt(None),
                    usb.number("command_ticks")?,
                    usb.number("transaction_ticks")?,
                    speed
                ]),
            );
        }
        if let Some(gpio) = self.device("gpio") {
            out.insert("gpio_base".into(), json!(gpio.base()));
        }
        let owned = self.sd_card_hosts();
        let clocks: Vec<Value> = self
            .sd_clock_words()?
            .into_iter()
            .filter(|(address, _)| !owned.contains(&(address & !0xfff)))
            .map(|(a, t)| json!([a, t]))
            .collect();
        out.insert("sd_clocks".into(), json!(clocks));
        Ok(())
    }

    /// Every SD interface clock halfword with its settle time: each host's
    /// clock-control word and the free-standing clock blocks, sorted.
    fn sd_clock_words(&self) -> Result<Vec<(u64, u64)>, String> {
        let mut clocks = self
            .with_device("sd_host_clock")
            .into_iter()
            .map(|b| Ok((b.base(), b.number("settle_ticks")?)))
            .collect::<Result<Vec<_>, String>>()?;
        let hosts = self.with_device("sd_host");
        if let Some(&first) = hosts.first() {
            let mut settles = hosts
                .iter()
                .map(|h| h.number("clock_ticks"))
                .collect::<Result<Vec<_>, _>>()?;
            settles.dedup();
            if settles.len() != 1 {
                return Err("XP4 SD hosts declare different clock settle times".into());
            }
            let offset = self.register_offset(first, "clock_control")?;
            clocks.extend(hosts.iter().map(|h| (h.base() + offset, settles[0])));
        }
        clocks.sort_unstable();
        Ok(clocks)
    }

    /// The XP4 imaging and still devices, each from the block that owns it.
    fn xp4_fields(&self, out: &mut Map<String, Value>) -> Result<(), String> {
        let required = |model: &str| {
            self.device(model)
                .ok_or_else(|| format!("XP4 requires a declared {model} block"))
        };
        let jpeg = self
            .with_device("jpeg_codec")
            .into_iter()
            .find(|b| !b.id().contains("decoder"))
            .ok_or("XP4 requires a declared JPEG encoder block")?;
        let memory_type = self.block(
            jpeg.field("memory_type_block_id")?
                .as_str()
                .unwrap_or_default(),
        )?;
        out.insert(
            "jpeg_encoder".into(),
            json!({"base": jpeg.base(), "irq": jpeg.interrupt(None),
            "run_ticks": jpeg.number("run_ticks")?, "memory_type": memory_type.base()}),
        );
        // Playback decodes card JPEGs on the decoder beside the encoder.
        if let Some(decoder) = self
            .with_device("jpeg_codec")
            .into_iter()
            .find(|b| b.id().contains("decoder"))
        {
            out.insert(
                "jpeg_decoder".into(),
                json!({"base": decoder.base(), "irq": decoder.interrupt(None),
                "run_ticks": decoder.number("run_ticks")?}),
            );
        }
        // A declared still develop, on the modelled still data path only: the
        // full-height sensor frame is the scene, RECC develops it through the
        // firmware's colour pages and RESZ scales the result.
        let declared = &self.board["xp4_still_develop"];
        let develop = declared.is_object() && fujimod_emulator_imaging::frame::still_path_real();
        if develop {
            let mut scene = json!({"optical_black": declared["optical_black"],
                "min_lines": declared["min_lines"]});
            for key in [
                "sensor_daylight",
                "statistics_cell_samples",
                "still_statistics_cell_samples",
                "sensor_exposure",
                "optical_black_level",
            ] {
                if !declared[key].is_null() {
                    scene[key] = declared[key].clone();
                }
            }
            out.insert("imaging_still_scene".into(), scene);
        }
        let engines = self
            .with_device("still_engine")
            .into_iter()
            .map(|b| {
                let engine = b.field("engine")?;
                let mut row = json!({"engine": engine, "base": b.base(), "irq": b.interrupt(None),
                "run_ticks": b.number("run_ticks")?});
                if develop && engine.as_str() == Some("recc") {
                    if declared["file_site"].is_array() {
                        row["file_raw_site"] = declared["file_site"].clone();
                    }
                    for flag in [
                        "raw_from_sensor",
                        "firmware_color",
                        "firmware_chroma_matrix",
                        "firmware_luma_bands",
                        "firmware_lut",
                        "firmware_tone_gain",
                        "firmware_shared_stage",
                        "firmware_absolute_gains",
                        "firmware_lens_shading",
                        "firmware_hue_window",
                    ] {
                        row[flag] = json!(true);
                    }
                }
                if develop && engine.as_str() == Some("resz") {
                    row["compute"] = json!(true);
                    row["lens_distortion"] = json!(true);
                }
                Ok(row)
            })
            .collect::<Result<Vec<_>, String>>()?;
        // A developing RECC owns the shared stage's page (RECC + 0x8000) and
        // the 3D lookup table's pages (RECC + 0xe000..+0x17000), which are
        // otherwise plain register storage.
        if let Some(recc) = engines
            .iter()
            .find(|e| develop && e["engine"] == "recc")
            .and_then(|e| e["base"].as_u64())
            && let Some(banks) = out.get_mut("register_banks").and_then(Value::as_array_mut)
        {
            // The shared stage's page (RECC + 0x8000) and the table pages.
            for (lo, hi) in [
                (recc + 0x8000, recc + 0x9000),
                (recc + 0xe000, recc + 0x17000),
            ] {
                let mut kept = Vec::new();
                for bank in banks.drain(..) {
                    let (a, b) = (bank[0].as_u64().unwrap_or(0), bank[1].as_u64().unwrap_or(0));
                    if hi <= a || b <= lo {
                        kept.push(bank);
                        continue;
                    }
                    if a < lo {
                        kept.push(json!([a, lo]));
                    }
                    if hi < b {
                        kept.push(json!([hi, b]));
                    }
                }
                *banks = kept;
            }
        }
        out.insert("still_engines".into(), json!(engines));
        let dsp = required("dsp")?;
        out.insert(
            "dsp".into(),
            json!({"irq": dsp.interrupt(None), "run_ticks": dsp.number("run_ticks")?}),
        );
        let face = required("face_detection")?;
        out.insert(
            "face_detector".into(),
            json!({"base": face.base(), "irq": face.interrupt(None),
            "run_ticks": face.number("run_ticks")?}),
        );
        let filter = required("filter_engine")?;
        let types = self.block(
            filter
                .field("memory_types_block_id")?
                .as_str()
                .unwrap_or_default(),
        )?;
        out.insert(
            "filter_engine".into(),
            json!({"base": filter.base(), "memory_types": types.base(),
            "irq": filter.interrupt(None), "run_ticks": filter.number("run_ticks")?}),
        );
        let countdown = required("countdown_timer")?;
        let routes = countdown
            .interrupts()
            .iter()
            .map(|row| {
                let channel = row["output"]
                    .as_str()
                    .and_then(|n| n.strip_prefix("channel"))
                    .and_then(|n| n.parse::<u64>().ok())
                    .ok_or("a countdown output is not a channel")?;
                Ok((channel, row["line"].clone()))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut channels: Vec<u64> = routes.iter().map(|r| r.0).collect();
        channels.sort_unstable();
        if channels != (0..countdown.number("channels")?).collect::<Vec<_>>() {
            return Err("the countdown timer block must route every channel once".into());
        }
        out.insert(
            "countdown_timers".into(),
            json!([
                countdown.base(),
                routes
                    .iter()
                    .map(|(c, l)| json!([c, l]))
                    .collect::<Vec<_>>()
            ]),
        );
        let usb = required("usb_condition")?;
        out.insert("usb_condition".into(), json!([usb.base(), false]));
        Ok(())
    }
}

/// Resolve the connector's physical signals, SoC clock and mounted lens.
fn xp4_lens_link(selection: &ResolvedSelection) -> Result<Option<lens_link::Config>, String> {
    use fujimod_catalog::{
        assembly::PeripheralPart,
        reference::{ConnectionSignal, PartModel},
        soc::BlockDevice,
    };
    let body = &selection.body;
    let Some(mount) = body
        .hardware
        .as_ref()
        .and_then(|hw| hw.xp4_lens_mount.as_ref())
    else {
        return Ok(None);
    };
    let block = selection
        .soc
        .blocks
        .iter()
        .find(|block| block.id == mount.controller_id)
        .ok_or("XP4 lens mount needs a declared SPI controller")?;
    let clock = selection
        .soc
        .clocks
        .iter()
        .find(|clock| Some(&clock.id) == block.clock_id.as_ref())
        .ok_or("XP4 lens SPI controller needs a declared clock")?;
    let hz = clock
        .frequency_hz
        .ok_or("XP4 lens clock needs a declared frequency")?;
    if hz == 0 || !hz.is_multiple_of(1_000_000) {
        return Err("XP4 lens SPI clock needs whole ticks per microsecond".into());
    }
    let part = selection
        .parts
        .iter()
        .find(|part| part.id == mount.lens_part_id)
        .ok_or("XP4 lens mount needs an installed part")?;
    let PartModel::Peripheral {
        interface: PeripheralPart::XMountLens { lens },
    } = &part.model
    else {
        return Err(format!("Part {} is not an X-mount lens", part.id));
    };
    let mut lens = serde_json::to_value(lens).map_err(|error| error.to_string())?;
    lens["schema"] = json!(part.schema);
    lens["id"] = json!(part.id);
    let lens: lens_link::Description =
        serde_json::from_value(lens).map_err(|error| format!("Part {}: {error}", part.id))?;
    let signals = |id: &str| {
        body.connections
            .iter()
            .find(|connection| connection.id == id)
            .map(|connection| connection.signals.as_slice())
            .ok_or_else(|| format!("XP4 lens mount refers to missing connection {id}"))
    };
    let pad = |id: &str| {
        let mut pads = signals(id)?.iter().filter_map(|signal| match signal {
            ConnectionSignal::Gpio {
                port,
                pin,
                active_level,
            } => Some(lens_link::Signal {
                port: usize::from(*port),
                pin: usize::from(*pin),
                active_high: *active_level,
            }),
            _ => None,
        });
        match (pads.next(), pads.next()) {
            (Some(pad), None) => Ok(pad),
            _ => Err(format!("XP4 lens connection {id} needs one GPIO pad")),
        }
    };
    let ready = pad(&mount.ready_connection_id)?;
    let mut interrupts = signals(&mount.ready_connection_id)?
        .iter()
        .filter_map(|signal| match signal {
            ConnectionSignal::Interrupt {
                controller_id,
                line,
            } => Some((controller_id, *line)),
            _ => None,
        });
    let (Some((controller_id, line)), None) = (interrupts.next(), interrupts.next()) else {
        return Err("XP4 lens ready needs one interrupt route".into());
    };
    if !selection.soc.blocks.iter().any(|block| {
        block.id == *controller_id
            && matches!(block.device, Some(BlockDevice::GicV2 { lines, .. }) if line < lines)
    }) {
        return Err("XP4 lens ready interrupt needs a declared GIC input".into());
    }
    let [first, second] = &mount.supply_connection_ids;
    let sense = mount
        .sense_connection_ids
        .iter()
        .map(|id| {
            pad(id).map(|pad| lens_link::Pad {
                port: pad.port,
                pin: pad.pin,
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(Some(lens_link::Config {
        base: block.base,
        detect: pad(&mount.detect_connection_id)?,
        ready: fujimod_emulator_devices::parts::gpio::InputIrq {
            port: ready.port,
            pin: ready.pin,
            line,
            active_high: ready.active_high,
        },
        supplies: [pad(first)?, pad(second)?],
        sense,
        sense_unpowered: lens.electrical.sense_unpowered.clone(),
        timing: lens_link::Timing::from_description(
            lens_link::DescriptionTiming {
                startup_us: lens.timing.startup_us,
                busy_us: lens.timing.busy_us,
                operation_us: lens.timing.operation_us,
            },
            hz,
        )?,
        ticks_per_second: hz,
        lens,
        mounted: mount.mounted,
        miso_high: mount.miso_high,
        supply_data_only: mount.supply_data_only,
    }))
}

/// The XP4 board definition of a resolved run, checked against `Definition`: every catalog field, the
/// boot SRAM as memory, and the caller's firmware-side inputs: each core's
/// reset registers and the entry labels the firmware image adds.
pub fn definition(
    resolved: &ResolvedConfiguration,
    registers: Vec<Vec<(fujimod_emulator_cpu::Register, u64)>>,
    image_labels: &[u64],
) -> Result<Value, String> {
    let catalog = Catalog::new(resolved)?;
    let mut fields = catalog.processor_fields()?;
    fields.extend(catalog.body_fields()?);
    let mut labels: Vec<u64> =
        serde_json::from_value(fields["labels"].take()).map_err(|e| e.to_string())?;
    labels.extend(image_labels);
    labels.sort_unstable();
    labels.dedup();
    fields.insert("labels".into(), json!(labels));
    let regions: Vec<Value> = fields
        .remove("boot_sram")
        .into_iter()
        .map(|sram| json!({"base": sram[0], "size": sram[1], "permissions": 7}))
        .collect();
    fields.insert("memory_regions".into(), json!(regions));
    if registers.len() != fields["cores"].as_u64().unwrap_or(0) as usize {
        return Err("XP4 reset registers must name every processor".into());
    }
    fields.insert(
        "initial_registers".into(),
        serde_json::to_value(registers).map_err(|e| e.to_string())?,
    );
    fields.insert("discovery".into(), json!(false));
    // The definition carries the statistics scene as its JSON text.
    if let Some(scene) = fields
        .get_mut("imaging")
        .and_then(|imaging| imaging.pointer_mut("/3/5"))
        && !scene.is_string()
        && !scene.is_null()
    {
        *scene = json!(scene.to_string());
    }
    let definition = Value::Object(fields);
    serde_json::from_value::<crate::Definition>(definition.clone())
        .map_err(|error| format!("XP4 board definition: {error}"))?;
    Ok(definition)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Full-boot XP4 configurations that cannot build a board yet, and why.
    /// Each must still fail, so a fix also removes its entry here.
    // The X-Pro3 2.00 discovery run lacks external ADC inputs.
    const INCOMPLETE: [(&str, &str); 1] = [(
        "xpro3-200",
        "XP4 ADC controller requires its explicit external inputs",
    )];

    /// Every bundled full-boot run configuration of an XP4 body, except
    /// the incomplete ones, which are checked to fail as recorded.
    fn xp4_configurations() -> Vec<(&'static str, ResolvedConfiguration)> {
        use fujimod_catalog_configuration::{RunConfiguration, RunPurpose};
        let mut configurations = Vec::new();
        for id in RunConfiguration::bundled_ids() {
            let resolved =
                ResolvedConfiguration::bundled(id).unwrap_or_else(|e| panic!("{id}: {e}"));
            if resolved.reference.soc.id != "xp4"
                || resolved.configuration.purpose != RunPurpose::RomBoot
            {
                continue;
            }
            match INCOMPLETE.iter().find(|(incomplete, _)| *incomplete == id) {
                Some((_, reason)) => {
                    let built = Catalog::new(&resolved).and_then(|c| c.body_fields());
                    assert_eq!(built.err().as_deref(), Some(*reason), "{id}");
                }
                None => configurations.push((id, resolved)),
            }
        }
        assert!(configurations.iter().any(|(id, _)| *id == "xt4-212"));
        configurations
    }

    #[test]
    fn x100v_handoff_requires_both_fixed_spi_inputs() {
        let resolved = ResolvedConfiguration::bundled("x100v-301-handoff").unwrap();
        let catalog = Catalog::new(&resolved).unwrap();
        let fields = catalog.body_fields().unwrap();
        let pins = fields["spi_inputs"].as_array().unwrap();
        for (port, base) in [("2", 0xfff3_4000u64), ("3", 0xfff3_5000u64)] {
            assert!(pins.contains(&json!([base, false])), "SPI{port}");
            let mut missing = Catalog::new(&resolved).unwrap();
            missing.board["spi_inputs"]
                .as_object_mut()
                .unwrap()
                .remove(port);
            assert_eq!(
                missing.body_fields().unwrap_err(),
                "XP4 SPI controller and explicit MISO input must be selected together"
            );
        }
    }

    #[test]
    fn xt4_spi2_drives_the_stabilizer_instead_of_a_fixed_input() {
        // In the X-T4 2.12 shooting display a fixed low SPI2 input produces
        // the power-cycle warning and blocks MENU/OK.
        let resolved = ResolvedConfiguration::bundled("xt4-212").unwrap();
        let mut catalog = Catalog::new(&resolved).unwrap();
        let fields = catalog.body_fields().unwrap();
        let link: fujimod_emulator_xp4_io::stabilizer_link::Config =
            serde_json::from_value(fields["stabilizer_link"].clone()).unwrap();
        assert_eq!(link.base, 0xfff3_4000);
        assert!(!link.idle);
        assert_eq!(link.boot_ticks, 540_000);
        assert_eq!((link.ready.port, link.ready.pin), (0, 4));
        assert!(
            fields["spi_inputs"]
                .as_array()
                .unwrap()
                .iter()
                .all(|pin| pin[0] != link.base)
        );
        assert!(!xt3().body_fields().unwrap().contains_key("stabilizer_link"));

        let ports = &mut catalog.board["spi_inputs"];
        ports["3"]["stabilizer_link"] = ports["2"]["stabilizer_link"].clone();
        let error = catalog.body_fields().unwrap_err();
        assert!(error.contains("more than one stabilizer"));

        let ports = &mut catalog.board["spi_inputs"];
        ports["3"]
            .as_object_mut()
            .unwrap()
            .remove("stabilizer_link");
        ports["2"]["power_registers"] = json!({});
        let error = catalog.body_fields().unwrap_err();
        assert!(error.contains("both power and stabilizer"));
    }

    #[test]
    fn selected_unknown_spi_keeps_other_bundled_xt3_inputs() {
        let mut resolved = ResolvedConfiguration::bundled("xt3-511").unwrap();
        let before = Catalog::new(&resolved).unwrap().body_fields().unwrap();
        let mut inputs = resolved.hardware_inputs().unwrap().clone();
        let ports = inputs.spi_inputs.as_mut().unwrap();
        assert!(ports.contains_key("3"));
        ports.insert(
            "3".into(),
            serde_json::from_value(json!({
                "basis": "Synthetic unknown input for a catalog projection test",
                "unknown_peer": true
            }))
            .unwrap(),
        );
        if let Some(preset) = resolved.configuration.preset.as_mut()
            && preset.power_on_inputs.is_some()
        {
            preset.power_on_inputs = Some(inputs);
        } else {
            resolved
                .reference
                .body
                .hardware
                .as_mut()
                .unwrap()
                .reset_inputs = Some(inputs);
        }
        let after = Catalog::new(&resolved).unwrap().body_fields().unwrap();
        let address = 0xfff3_5000u64;
        assert_eq!(after["unknown_spi_inputs"], json!([address]));
        let mut expected = before["spi_inputs"].as_array().unwrap().clone();
        assert!(expected.iter().any(|entry| entry[0] == address));
        expected.retain(|entry| entry[0] != address);
        assert_eq!(after["spi_inputs"], json!(expected));
        assert_eq!(after["power_spi"], before["power_spi"]);
        assert!(before.get("unknown_spi_inputs").is_none());
    }

    #[test]
    fn gfx_bank_commands_replace_only_their_own_words() {
        let resolved = ResolvedConfiguration::bundled("gfx100s-213-cpu-entry").unwrap();
        let catalog = Catalog::new(&resolved).unwrap();
        let words = [0xfff4_9c10u64, 0xfff4_9c20, 0xfff4_9c30];
        let mut fields = Map::new();
        catalog.register_storage_fields(&mut fields).unwrap();
        assert_eq!(fields["bank_command_registers"], json!(words));
        let ranges = catalog.register_storage().unwrap();
        for word in words {
            for byte in word - 1..=word + 4 {
                let stored = ranges.iter().any(|&(lo, hi)| lo <= byte && byte < hi);
                assert_eq!(stored, !(word..word + 4).contains(&byte));
            }
        }
        let other = xt3();
        let mut other_fields = Map::new();
        other.register_storage_fields(&mut other_fields).unwrap();
        assert!(!other_fields.contains_key("bank_command_registers"));
        assert!(
            other
                .register_storage()
                .unwrap()
                .iter()
                .any(|&(lo, hi)| lo <= words[0] && hi >= words[2] + 4)
        );
    }

    #[test]
    fn native_board_uses_declared_shutter_battery_and_touch_buses() {
        let mut catalog = xt3();
        let xt2 = ResolvedConfiguration::bundled("xt2-441").unwrap();
        catalog.board["shutter"] =
            serde_json::to_value(xt2.hardware_inputs().unwrap().shutter.as_ref().unwrap()).unwrap();
        let fields = catalog.body_fields().unwrap();
        assert_eq!(fields["xpp_shutter"]["sensors"], json!([[0, 3], [10, 2]]));
        let buses = fields["byte_i2c"].as_array().unwrap();
        assert_eq!(buses.len(), 2);
        let gauge = &buses[0];
        assert_eq!(gauge["base"], json!(0xfff3_e000u64));
        assert_eq!(gauge["irq"], json!(66));
        assert_eq!(gauge["peer"]["Register"]["address"], json!(0x36));
        assert_eq!(gauge["peer"]["Register"]["registers"]["4"], json!(0x60));
        assert_eq!(gauge["peer"]["Register"]["registers"]["5"], json!(0));
        assert_eq!(buses[1]["base"], json!(0xfff3_f000u64));
        assert_eq!(buses[1]["peer"]["Touch"]["address"], json!(85));
        assert!(catalog.builds(catalog.block("byte-i2c-1").unwrap()));
        assert!(catalog.builds(catalog.block("byte-i2c-2").unwrap()));
    }

    #[test]
    fn byte_i2c_channel_one_without_a_bus_keeps_register_storage() {
        // X-E4 2.01 boot writes 0xfff3e018 without declaring a bus 1.
        let held = |catalog: &Catalog| {
            catalog
                .register_storage()
                .unwrap()
                .iter()
                .any(|&(lo, hi)| lo <= 0xfff3_e018 && hi >= 0xfff3_e01c)
        };
        let xe4 = ResolvedConfiguration::from_records("xe4-201").unwrap();
        assert!(held(&Catalog::new(&xe4).unwrap()));
        assert!(!held(&xt3()));
        let xs10 = ResolvedConfiguration::bundled("xs10-311").unwrap();
        assert!(!held(&Catalog::new(&xs10).unwrap()));
    }

    #[test]
    fn declared_register_chip_becomes_a_register_peer() {
        let catalog = Catalog::new(&ResolvedConfiguration::bundled("xs10-311").unwrap()).unwrap();
        let fields = catalog.body_fields().unwrap();
        let bus = &fields["byte_i2c"][0];
        assert_eq!(bus["base"], json!(0xfff3_e000u64));
        assert_eq!(bus["peer"]["Register"]["address"], json!(0x36));
        assert_eq!(bus["peer"]["Register"]["registers"]["4"], json!(0x47));
        assert_eq!(bus["peer"]["Register"]["registers"]["5"], json!(0x33));
        assert!(catalog.builds(catalog.block("byte-i2c-1").unwrap()));

        let mut both = Catalog::new(&ResolvedConfiguration::bundled("xs10-311").unwrap()).unwrap();
        both.board["byte_i2c_inputs"]["1"]["touch_chip"] =
            xt3().board["byte_i2c_inputs"]["2"]["touch_chip"].clone();
        assert!(both.body_fields().unwrap_err().contains("both"));

        let mut twice = Catalog::new(&ResolvedConfiguration::bundled("xs10-311").unwrap()).unwrap();
        twice.board["byte_i2c_inputs"]["1"]["register_chip"]["registers"]
            .as_array_mut()
            .unwrap()
            .push(json!([4, 0]));
        assert!(twice.body_fields().unwrap_err().contains("twice"));
    }

    fn xt3() -> Catalog {
        Catalog::new(&ResolvedConfiguration::bundled("xt3-511").unwrap()).unwrap()
    }

    /// Writes each configuration's fields to `FUJIMOD_XP4_CATALOG_DIR/<id>.json`
    /// when set, for comparison with another builder.
    #[test]
    fn every_xp4_configuration_builds() {
        let mut failures = Vec::new();
        for (id, resolved) in xp4_configurations() {
            let fields = Catalog::new(&resolved).and_then(|catalog| {
                let mut fields = catalog.processor_fields()?;
                fields.extend(catalog.body_fields()?);
                Ok(fields)
            });
            match fields {
                Ok(fields) => {
                    if let Ok(dir) = std::env::var("FUJIMOD_XP4_CATALOG_DIR") {
                        std::fs::write(
                            format!("{dir}/{id}.json"),
                            serde_json::to_string_pretty(&fields).unwrap(),
                        )
                        .unwrap();
                    }
                }
                Err(error) => failures.push(format!("{id}: {error}")),
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn every_xp4_configuration_is_a_definition() {
        let failures: Vec<_> = xp4_configurations()
            .into_iter()
            .filter_map(|(id, resolved)| {
                let cores = resolved.reference.soc.processors.len();
                let registers = vec![vec![(fujimod_emulator_cpu::Register::Pc, 0x40000)]; cores];
                definition(&resolved, registers, &[0x1000])
                    .err()
                    .map(|error| format!("{id}: {error}"))
            })
            .collect();
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn gfx_selected_mask_word_uses_only_selected_profile() {
        let resolved = ResolvedConfiguration::bundled("gfx100s-213-cpu-entry").unwrap();
        let catalog = Catalog::new(&resolved).unwrap();
        let blocks = catalog.register_blocks().unwrap();
        let expected = [0xfff3_00a0u64, 0xfff3_10a0];
        let mut words: Vec<_> = blocks
            .iter()
            .filter(|b| expected.contains(&b["base"].as_u64().unwrap()))
            .collect();
        words.sort_by_key(|word| word["base"].as_u64().unwrap());
        assert_eq!(
            words
                .iter()
                .map(|word| word["base"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
        for word in &words {
            assert_eq!(word["size"], 4);
            assert_eq!(word["idle"], json!([]));
            assert_eq!(word["fixed"], json!([]));
            assert_eq!(word["commands"], json!([]));
            assert!(word["job"].is_null() && word["frames"].is_null());
        }
        let other = xt3().register_blocks().unwrap();
        assert!(
            !other
                .iter()
                .any(|b| expected.contains(&b["base"].as_u64().unwrap()))
        );
        let fallback = catalog.register_storage().unwrap();
        for address in expected {
            assert!(
                !fallback
                    .iter()
                    .any(|&(a, b)| a < address + 4 && b > address)
            );
        }
    }

    #[test]
    fn xp4_bodies_run_at_the_processor_rate_unless_they_declare_their_own() {
        for (id, resolved) in xp4_configurations() {
            let catalog = Catalog::new(&resolved).unwrap();
            let expected = match &catalog.board["execution_clock"]["instructions_per_tick"] {
                Value::Array(rate) => json!(rate),
                _ => json!([6, 1]),
            };
            assert_eq!(
                catalog.body_fields().unwrap()["instructions_per_tick"],
                expected,
                "{id}"
            );
        }
    }

    #[test]
    fn xt3_processor_fields_come_from_its_blocks() {
        let mut fields = xt3().processor_fields().unwrap();
        fields.extend(xt3().body_fields().unwrap());
        if let Ok(path) = std::env::var("FUJIMOD_XP4_CATALOG_DUMP") {
            std::fs::write(path, serde_json::to_string_pretty(&fields).unwrap()).unwrap();
            if let Ok(board) = std::env::var("FUJIMOD_XP4_BOARD_DUMP") {
                std::fs::write(board, serde_json::to_string_pretty(&xt3().board).unwrap()).unwrap();
            }
        }
        assert_eq!(fields["cores"], 4);
        assert_eq!(fields["cbar"], 0xffff0000u64);
        assert_eq!(fields["timer_base"], 0xfff3c300u64);
        assert_eq!(fields["timer_routes"][0], json!([0, 57]));
        assert_eq!(fields["storage_irq"], 37);
        assert_eq!(fields["decompressor"], json!([0xfff79000u64, 128]));
    }

    /// The X-T4 reads each command dial as two ADC channels; the X-T3 counts
    /// its dials on countdown timer channels.
    #[test]
    fn xt4_command_dials_are_adc_channel_pairs_at_the_declared_rest_samples() {
        let resolved = ResolvedConfiguration::bundled("xt4-212").unwrap();
        let fields = Catalog::new(&resolved).unwrap().body_fields().unwrap();
        assert!(!fields.contains_key("countdown_dials"));
        assert_eq!(
            fields["adc_dials"],
            json!([
                {"name": "rear_command_dial", "channels": [8, 9], "low": 330, "high": 3620,
                    "phase_ticks": 1080000, "rest_phase": 0},
                {"name": "front_command_dial", "channels": [1, 2], "low": 330, "high": 3620,
                    "phase_ticks": 1080000, "rest_phase": 3},
            ])
        );
        // The declared rest samples sit on the rest phase's side of the two levels,
        // so the ADC accepts the wiring.
        let dials: Vec<crate::definition::AdcDial> =
            serde_json::from_value(fields["adc_dials"].clone()).unwrap();
        let samples: [u16; 12] = serde_json::from_value(fields["adc"][0].clone()).unwrap();
        let wiring: Vec<_> = dials
            .iter()
            .map(|d| fujimod_emulator_xp4_io::adc::DialWiring {
                channels: d.channels,
                low: d.low,
                high: d.high,
                phase_ticks: d.phase_ticks,
                rest_phase: d.rest_phase,
            })
            .collect();
        let adc = fujimod_emulator_xp4_io::adc::Adc::new(samples, 16)
            .unwrap()
            .with_dials(&wiring)
            .unwrap();
        assert!(adc.dial_input(1).is_some() && adc.dial_input(2).is_none());
        let xt3 = ResolvedConfiguration::bundled("xt3-511").unwrap();
        let fields = Catalog::new(&xt3).unwrap().body_fields().unwrap();
        assert!(fields.contains_key("countdown_dials") && !fields.contains_key("adc_dials"));
    }

    /// The X-T4 2.12 memory plan's FINE+RAW buffers lie above its 0xf0000000
    /// processor DRAM space, so its bus masters reach DRAM to 4 GiB; the X-T3
    /// declares no such buffers.
    #[test]
    fn xt4_bus_masters_reach_dram_above_the_processor_space() {
        let xt4 = ResolvedConfiguration::bundled("xt4-212").unwrap();
        let fields = Catalog::new(&xt4).unwrap().body_fields().unwrap();
        assert_eq!(fields["ram_size"], json!(0xf000_0000u64));
        assert_eq!(fields["bus_dram_limit"], json!(0x1_0000_0000u64));
        let xt3 = ResolvedConfiguration::bundled("xt3-511").unwrap();
        let fields = Catalog::new(&xt3).unwrap().body_fields().unwrap();
        assert!(!fields.contains_key("bus_dram_limit"));
    }

    #[test]
    fn xp4_bodies_take_the_jpeg_decoder_beside_the_encoder() {
        for id in ["xt3-511", "xt4-212"] {
            let resolved = ResolvedConfiguration::bundled(id).unwrap();
            let fields = Catalog::new(&resolved).unwrap().processor_fields().unwrap();
            assert_eq!(
                fields["jpeg_decoder"],
                json!({"base": 0xfffa1000u64, "irq": 136, "run_ticks": 54000}),
                "{id}"
            );
        }
    }

    #[test]
    fn xp4_storage_dma_lists_and_audio_reach_the_board() {
        let xt4 = ResolvedConfiguration::bundled("xt4-212").unwrap();
        let fields = Catalog::new(&xt4).unwrap().body_fields().unwrap();
        assert_eq!(
            fields["storage_dma_audio"],
            json!({"channels": [4, 7, 8], "bytes_per_second": 384000,
                "ticks_per_second": 54000000, "irq_at_end": true})
        );
        let xt3 = ResolvedConfiguration::bundled("xt3-511").unwrap();
        let fields = Catalog::new(&xt3).unwrap().body_fields().unwrap();
        assert_eq!(fields["storage_dma_linked"], json!([1]));
    }

    /// The X-T4 declares the frame timing of its movie recording readout
    /// (sensor register 0x01 = 0): the timing generator's lines, in clocks of
    /// 72 MHz, outside the still read-out (shutter line in 0x18 / 0x19).
    #[test]
    fn xp4_sensor_frame_timing_reaches_the_board() {
        let xt4 = ResolvedConfiguration::bundled("xt4-212").unwrap();
        let fields = Catalog::new(&xt4).unwrap().body_fields().unwrap();
        assert_eq!(
            fields["imaging_frame_timing"],
            json!({"readout": 0, "shutter_register": 0x18, "clock_hz": 72000000,
                "ticks_per_second": 54000000})
        );
        let xt3 = ResolvedConfiguration::bundled("xt3-511").unwrap();
        let fields = Catalog::new(&xt3).unwrap().body_fields().unwrap();
        assert!(fields.get("imaging_frame_timing").is_none());
    }

    /// The X-T4 declares its video unit (page 0xffe00000, line 138, queues at
    /// VPU address 0x10079000, H.264 stand-in pictures); no other XP4 body does.
    #[test]
    fn xt4_declares_its_video_unit_and_no_other_body_does() {
        let xt4 = ResolvedConfiguration::bundled("xt4-212").unwrap();
        let fields = Catalog::new(&xt4).unwrap().body_fields().unwrap();
        assert_eq!(
            fields["mali_v61"],
            json!({"base": 0xffe0_0000u64, "irq": 138, "ticks": 54000, "queues": 0x1007_9000u64,
                "h264": {"width": 3840, "height": 2160, "level": 51},
                "go_state_change": true, "stop_state_change": true})
        );
        for (id, resolved) in xp4_configurations() {
            if id != "xt4-212" {
                let fields = Catalog::new(&resolved).unwrap().body_fields().unwrap();
                assert!(fields.get("mali_v61").is_none(), "{id}");
            }
        }
    }

    /// Both X-T3 SD hosts are built, each with its own status interrupt; the
    /// second slot is empty at power-on until a run puts its slot 2 card in.
    #[test]
    fn xt3_builds_both_sd_hosts_with_the_second_slot_empty() {
        let catalog = xt3();
        let fields = catalog.body_fields().unwrap();
        let hosts: Vec<(u64, u64, bool)> = fields["sd_hosts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|host| {
                (
                    host["options"]["base"].as_u64().unwrap(),
                    host["irq"].as_u64().unwrap(),
                    host["card_absent"].as_bool().unwrap(),
                )
            })
            .collect();
        assert_eq!(hosts, [(0xfffc_4000, 230, false), (0xfffc_8000, 237, true)]);
        let storage = catalog.register_storage().unwrap();
        for (base, ..) in hosts {
            assert!(
                !storage
                    .iter()
                    .any(|&(lo, hi)| lo < base + 0x1000 && hi > base),
                "{base:#x} is plain register storage"
            );
        }
    }

    /// The X-T3 sensor pulses GIC 101 at every frame start; a definition
    /// without a sensor command block has no pulse.
    #[test]
    fn xt3_sensor_pulses_its_frame_start_line() {
        let mut fields = xt3().processor_fields().unwrap();
        fields.extend(xt3().body_fields().unwrap());
        assert_eq!(fields["imaging_frame_start_pulse"], 101);
        assert_eq!(fields["imaging"][0][4], json!([102, 100]));
        for (id, resolved) in xp4_configurations() {
            let catalog = Catalog::new(&resolved).unwrap();
            let mut fields = catalog.processor_fields().unwrap();
            fields.extend(catalog.body_fields().unwrap());
            assert_eq!(
                fields.contains_key("imaging_frame_start_pulse"),
                fields.contains_key("imaging"),
                "{id}"
            );
        }
    }

    /// X-T3 5.11 movie recording expects one 1001/30000 s frame, 1801800
    /// ticks at 54 MHz, and the MOVDC outputs keep the sensor's period.
    #[test]
    fn xt3_sensor_and_movdc_frames_share_the_movie_frame_period() {
        let mut fields = xt3().processor_fields().unwrap();
        fields.extend(xt3().body_fields().unwrap());
        assert_eq!(fields["imaging"][1][0], 1_801_800);
        assert_eq!(fields["imaging"][1][1], 450_450);
        let movdc = fields["movdc"].as_array().unwrap();
        assert_eq!(movdc.len(), 2);
        assert!(movdc.iter().all(|output| output[3] == 1_801_800));
    }

    #[test]
    fn xe4_checksum_power_peer_carries_its_declared_wake_alarm() {
        let resolved = ResolvedConfiguration::bundled("xe4-201-handoff").unwrap();
        let fields = Catalog::new(&resolved).unwrap().body_fields().unwrap();
        let peer = &fields["checksum_power_spi"];
        assert_eq!(peer.as_array().unwrap().len(), 9);
        assert_eq!(peer[6], json!([]));
        assert!(peer[8].as_array().unwrap().contains(&json!(37)));
        // The stock power-off writes its flags to register 17 before the cut.
        assert!(peer[8].as_array().unwrap().contains(&json!(17)));
        assert_eq!(
            fields["checksum_power_alarm"],
            json!({"enable": 25, "seconds": 37})
        );
    }

    /// The physical X-S10 3.11 SD startup with USB attached (2026-12-01): the
    /// stock writes back register 14 after reading it and stores 0x0097 in
    /// register 18 before power-off. Without these rules the peer refuses both
    /// writes and the emulated startup stops there.
    #[test]
    fn xs10_checksum_power_peer_carries_its_observed_write_backs() {
        let resolved = ResolvedConfiguration::bundled("xs10-311").unwrap();
        let fields = Catalog::new(&resolved).unwrap().body_fields().unwrap();
        assert_eq!(
            fields["checksum_power_rules"],
            json!({"echo_input_writes": [14], "echo_write_masks": {"14": 0xc1}, "stored_registers": [18]})
        );
        let peer = &fields["checksum_power_spi"];
        let inputs = peer
            .as_array()
            .unwrap()
            .iter()
            .find_map(|field| field.as_object().filter(|map| map.contains_key("25")))
            .expect("X-S10 power peer inputs");
        for (register, value) in [("3", 0x01be), ("4", 0x02c6), ("14", 0x0011), ("25", 0x0018)] {
            assert_eq!(inputs[register], json!(value), "register {register}");
        }
    }

    /// A body without a declared alarm or write-back rules keeps the device
    /// graph it had before those existed, so its saved snapshots still match.
    #[test]
    fn checksum_power_peers_without_an_alarm_keep_their_definition() {
        let mut peers = 0;
        for (id, resolved) in xp4_configurations() {
            let fields = Catalog::new(&resolved).unwrap().body_fields().unwrap();
            if let Some(peer) = fields.get("checksum_power_spi") {
                peers += 1;
                assert_eq!(peer.as_array().unwrap().len(), 9, "{id}");
                if id != "xe4-201-handoff" {
                    assert!(!fields.contains_key("checksum_power_alarm"), "{id}");
                }
                if !id.starts_with("xs10-") {
                    assert!(!fields.contains_key("checksum_power_rules"), "{id}");
                }
            }
        }
        assert!(peers > 0);
    }

    #[test]
    fn dotlcd_sensor_single_read_and_pad_readback_are_opt_in_in_catalog() {
        for (id, resolved) in xp4_configurations() {
            let fields = Catalog::new(&resolved).unwrap().body_fields().unwrap();
            assert!(!fields.contains_key("xp4_dotlcd"), "{id}");
            assert!(!fields.contains_key("gpio_pad_readback"), "{id}");
            assert!(
                !fields.contains_key("sensor_single_read_descriptor"),
                "{id}"
            );
        }

        let mut catalog = xt3();
        let mut masks = vec![0u64; 16];
        masks[10] = 272;
        catalog.board["gpio_input"]["pad_readback"] = json!(masks);
        catalog.board["sensor_input"]["single_read_descriptor"] = json!(true);
        catalog.board["xp4_dotlcd"] = json!({
            "basis": "Declared catalog input.",
            "transfer_bytes": 19488,
            "delay_ticks": 64
        });
        let mut definition = catalog.processor_fields().unwrap();
        definition.extend(catalog.body_fields().unwrap());
        assert_eq!(definition["gpio_pad_readback"][10], json!(272));
        assert_eq!(definition["sensor_single_read_descriptor"], json!(true));
        assert_eq!(
            definition["xp4_dotlcd"],
            json!({"transfer_bytes": 19488, "delay_ticks": 64})
        );
        definition.remove("boot_sram");
        definition.insert("discovery".into(), json!(false));
        if let Some(scene) = definition
            .get_mut("imaging")
            .and_then(|imaging| imaging.pointer_mut("/3/5"))
            && !scene.is_string()
            && !scene.is_null()
        {
            *scene = json!(scene.to_string());
        }
        let parsed: crate::Definition =
            serde_json::from_value(Value::Object(definition)).expect("definition parses");
        assert!(parsed.sensor_single_read_descriptor);
        assert_eq!(parsed.gpio_pad_readback.unwrap()[10], 272);
        assert_eq!(parsed.xp4_dotlcd.unwrap().transfer_bytes, 19488);
    }

    #[test]
    fn rtc_group_survives_body_fields_and_constructor_checks_membership() {
        use fujimod_emulator_ip::socionext::gpio::Pins;
        use fujimod_emulator_xp4_io::{
            checksum_power_serial::ChecksumPowerSerial, rtc::StagedConfig,
        };
        use std::collections::BTreeMap;
        let resolved = ResolvedConfiguration::bundled("xt4-212").unwrap();
        let mut catalog = Catalog::new(&resolved).unwrap();
        let pin = catalog.board["spi_inputs"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .find_map(|pin| pin.get_mut("power_checksum_registers"))
            .unwrap();
        let rtc = json!({"control":100,"read_low":101,"read_high":102,
            "stage_low":103,"stage_high":104,"commit_value":514,
            "valid_mask":2,"retained_valid_mask":1,
            "strobe":{"mask":512,"set_through_ticks":2,"clear_from_ticks":5},
            "initial_control":0,"initial_seconds":0,"ticks_per_second":10,
            "retained_commit_group":[31,32,33,34],"stage_readback":true,
            "idempotent_retained_commit":true});
        let catalog_rtc: fujimod_catalog_configuration::hardware_inputs::Rtc =
            serde_json::from_value(rtc.clone()).unwrap();
        let catalog_rtc = serde_json::to_value(catalog_rtc).unwrap();
        assert_eq!(catalog_rtc, rtc);
        pin["rtc"] = catalog_rtc;
        let fields = catalog.body_fields().unwrap();
        assert_eq!(fields["checksum_power_spi"][7], rtc);
        let config: StagedConfig =
            serde_json::from_value(fields["checksum_power_spi"][7].clone()).unwrap();
        let retained = vec![2, 17, 18, 31, 32, 33, 34];
        let pins = Pins::new([0; 16]);
        let make = |cfg| {
            ChecksumPowerSerial::new(
                pins.clone(),
                12,
                5,
                true,
                false,
                BTreeMap::new(),
                vec![],
                Some(cfg),
                retained.clone(),
                None,
            )
        };
        assert!(make(config.clone()).is_ok());
        let mut invalid = config;
        invalid.retained_commit_group = Some(vec![31, 32, 33, 99]);
        assert!(make(invalid).is_err());
    }

    #[test]
    fn gfx100s_reset_inputs_compile_into_valid_xp4_definition() {
        let resolved = ResolvedConfiguration::bundled("gfx100s-213-cpu-entry").unwrap();
        let cores = resolved.reference.soc.processors.len();
        let registers = vec![vec![(fujimod_emulator_cpu::Register::Pc, 0x40000)]; cores];
        // The production compiler owns the definition-only fields (`boot_sram`
        // -> `memory_regions`, `discovery`, the imaging scene text) and the
        // caller-side registers. Parse its unmodified output.
        let compiled = definition(&resolved, registers, &[]).expect("definition compiles");
        let parsed: crate::Definition =
            serde_json::from_value(compiled).expect("definition parses");
        assert_eq!(parsed.ram_size, 2_147_483_648);
        assert!(parsed.sensor_single_read_descriptor);
        assert_eq!(parsed.gpio_pad_readback.unwrap()[10], 272);
        assert_eq!(parsed.xp4_dotlcd.unwrap().transfer_bytes, 19488);
        assert_eq!(parsed.unknown_spi_inputs, vec![0xfff3_5000]);
        let (_, _, _, _, _, _, _, rtc, _) = parsed.checksum_power_spi.unwrap();
        assert_eq!(
            rtc.unwrap().retained_commit_group.unwrap(),
            vec![31, 32, 33, 34]
        );
    }
}
