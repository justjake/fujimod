use crate::{Architecture, FunctionHeader, Lookup};
use capstone::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Debug)]
pub(super) struct Instruction {
    pub(super) mnemonic: String,
    pub(super) operands: String,
}
pub(super) struct Routine {
    pub(super) header: FunctionHeader,
    pub(super) code: Vec<Instruction>,
}
impl Routine {
    pub(super) fn has(&self, mnemonic: &str, operands: &str) -> bool {
        self.code
            .iter()
            .any(|i| i.mnemonic == mnemonic && i.operands == operands)
    }
    pub(super) fn span(&self, name: &str) -> Value {
        let start = self.header.key.address;
        let end = self
            .header
            .ranges
            .iter()
            .map(|(_, end)| *end)
            .max()
            .unwrap();
        json!({"name": name, "address": start, "size": end-start})
    }
}
pub(super) struct Locator<'a, L> {
    pub(super) index: &'a L,
    pub(super) firmware: &'a str,
    pub(super) unit: String,
}
impl<L: Lookup> Locator<'_, L> {
    pub(super) fn routine(&self, address: u64) -> Result<Routine> {
        let entries = self
            .index
            .select(Some(self.firmware), Some(&self.unit), Some(address))
            .map_err(|e| e.to_string())?;
        if entries.len() != 1 {
            return Err(format!("{address:#x}: expected one indexed routine"));
        }
        let header = entries[0].function.as_ref().clone();
        let start = header.key.address;
        let end = header
            .ranges
            .iter()
            .map(|(_, end)| *end)
            .max()
            .ok_or("empty flash routine")?;
        if header.ranges.iter().any(|&(lo, hi)| lo < start || hi <= lo)
            || start != address
            || end - start > 0x8000
        {
            return Err("invalid flash routine extent".into());
        }
        let decoder = match header.architecture {
            Architecture::Aarch64 => Capstone::new()
                .arm64()
                .mode(arch::arm64::ArchMode::Arm)
                .build(),
            Architecture::Arm32 => Capstone::new().arm().mode(arch::arm::ArchMode::Arm).build(),
        }
        .map_err(|e| e.to_string())?;
        let mut code = vec![];
        for &(lo, hi) in &header.ranges {
            let bytes = self
                .index
                .read(self.firmware, &self.unit, lo, (hi - lo) as usize)
                .map_err(|e| e.to_string())?
                .ok_or("unmapped flash routine")?;
            let ins = decoder.disasm_all(&bytes, lo).map_err(|e| e.to_string())?;
            if ins.len() * 4 != bytes.len() {
                return Err("incomplete flash instruction decoding".into());
            }
            code.extend(ins.iter().map(|i| Instruction {
                mnemonic: i.mnemonic().unwrap_or("").into(),
                operands: i.op_str().unwrap_or("").into(),
            }));
        }
        Ok(Routine { header, code })
    }
    fn calls(&self, routine: &Routine) -> Result<Vec<Routine>> {
        let mut addresses = BTreeSet::new();
        for i in &routine.code {
            if i.mnemonic == "bl" {
                addresses.insert(number(i.operands.trim_start_matches('#'))?);
            }
        }
        addresses.into_iter().map(|a| self.routine(a)).collect()
    }
    pub(super) fn named(&self, name: &str, verify: impl Fn(&Routine) -> bool) -> Result<Routine> {
        let candidates = self
            .index
            .find(Some(name), None, Some(self.firmware), Some(&self.unit))
            .map_err(|e| e.to_string())?;
        let routines = candidates
            .iter()
            .filter_map(|f| self.routine(f.key.address).ok())
            .filter(verify)
            .collect();
        one(routines, name)
    }
}
impl<L: Lookup> Locator<'_, L> {
    /// Single-range routines of at most `limit` bytes accepted by `verify`, for
    /// firmwares whose symbols are not recovered.
    fn small_routines(&self, limit: u64, verify: impl Fn(&Routine) -> bool) -> Vec<Routine> {
        let Ok(functions) = self
            .index
            .select(Some(self.firmware), Some(&self.unit), None)
        else {
            return vec![];
        };
        functions
            .iter()
            .filter(|entry| {
                let ranges = &entry.function.ranges;
                ranges.len() == 1 && ranges[0].1 - ranges[0].0 <= limit
            })
            .filter_map(|entry| self.routine(entry.function.key.address).ok())
            .filter(|routine| verify(routine))
            .collect()
    }
    fn small_routine(
        &self,
        limit: u64,
        verify: impl Fn(&Routine) -> bool,
        name: &str,
        reader: &Routine,
    ) -> Result<Routine> {
        one(
            self.beside(reader, self.small_routines(limit, verify))?,
            name,
        )
    }
    /// Of several routines found by shape, the one in the located reader's mapped region.
    ///
    /// An update can hold the same driver in more than one program. GFX100RF 1.12 and 1.14
    /// carry it in the stream mapped at 0x881000, which also holds the string
    /// `recovery_update`, and again in the stream mapped at 0x11c1000: in 1.14 the device
    /// selector's shape matches at 0x90a99c and at 0x14752cc. Each stream is one mapped region
    /// of the unit and regions do not overlap, so the candidate in the region that holds the
    /// verified reader belongs to the reader's driver.
    ///
    /// Only that case selects. No candidate or more than one in the reader's region, or a
    /// reader that no region holds, returns the candidates unchanged, and the caller refuses
    /// them as ambiguous. Position in memory decides nothing.
    fn beside(&self, reader: &Routine, routines: Vec<Routine>) -> Result<Vec<Routine>> {
        if routines.len() < 2 {
            return Ok(routines);
        }
        let regions: Vec<(u64, u64)> = self
            .index
            .units(self.firmware, Some(&self.unit))
            .map_err(|e| e.to_string())?
            .iter()
            .flat_map(|unit| unit.regions.iter())
            .map(|region| (region.address, region.address + region.bytes.len() as u64))
            .collect();
        let region_of = |routine: &Routine| {
            regions
                .iter()
                .position(|region| (region.0..region.1).contains(&routine.header.key.address))
        };
        let Some(region) = region_of(reader) else {
            return Ok(routines);
        };
        let beside = |routine: &Routine| region_of(routine) == Some(region);
        if routines.iter().filter(|routine| beside(routine)).count() != 1 {
            return Ok(routines);
        }
        Ok(routines.into_iter().filter(beside).collect())
    }
    /// The routine nominated by `name`, or, when no function in this unit
    /// carries that name, the unique small routine accepted by `verify`. A
    /// nominated routine that fails `verify` is an error, not a reason to
    /// search by shape. Several routines of that shape are told apart only by
    /// the mapped region of `reader`, the flash reader already located.
    fn named_or_small(
        &self,
        name: &str,
        limit: u64,
        verify: impl Fn(&Routine) -> bool,
        reader: &Routine,
    ) -> Result<Routine> {
        let nominated = self
            .index
            .find(Some(name), None, Some(self.firmware), Some(&self.unit))
            .map_err(|e| e.to_string())?;
        if nominated.is_empty() {
            self.small_routine(limit, verify, name, reader)
        } else {
            self.named(name, verify)
        }
    }
}
pub(super) fn number(text: &str) -> Result<u64> {
    if let Some(hex) = text.strip_prefix("0x") {
        u64::from_str_radix(hex, 16)
    } else {
        text.parse()
    }
    .map_err(|e| format!("invalid immediate {text}: {e}"))
}
pub(super) fn one<T>(mut values: Vec<T>, name: &str) -> Result<T> {
    if values.len() != 1 {
        return Err(format!("{name}: {} verified candidates", values.len()));
    }
    Ok(values.remove(0))
}
/// Track straight-line ADRP/MOV/ADD values and absolute word loads. Values are
/// invalidated at branches and ABI calls; no runtime pointer is dereferenced.
fn canonical_register(register: &str) -> String {
    register
        .strip_prefix('w')
        .map_or_else(|| register.into(), |suffix| format!("x{suffix}"))
}
fn loads(routine: &Routine) -> Vec<(usize, u64)> {
    let mut regs = BTreeMap::<String, u64>::new();
    let mut found = vec![];
    for (p, i) in routine.code.iter().enumerate() {
        let ops: Vec<_> = i.operands.split(", ").collect();
        if matches!(i.mnemonic.as_str(), "b" | "ret" | "br") || i.mnemonic.starts_with("b.") {
            regs.clear();
        }
        if i.mnemonic == "bl" {
            regs.retain(|k, _| {
                k.trim_start_matches(['w', 'x'])
                    .parse::<u8>()
                    .is_ok_and(|n| n >= 19)
            });
            continue;
        }
        if i.mnemonic == "ldr" && ops.len() >= 2 && ops[0].starts_with('w') {
            let base = ops[1].trim_start_matches('[').trim_end_matches(']');
            let offset = ops
                .get(2)
                .and_then(|s| number(s.trim_start_matches('#').trim_end_matches(']')).ok())
                .unwrap_or(0);
            if let Some(value) = regs.get(&canonical_register(base)) {
                found.push((p, value + offset));
            }
        }
        let value = match i.mnemonic.as_str() {
            "adrp" | "mov" if ops.len() == 2 => number(ops[1].trim_start_matches('#')).ok(),
            "add" if ops.len() == 3 => regs
                .get(&canonical_register(ops[1]))
                .and_then(|v| number(ops[2].trim_start_matches('#')).ok().map(|n| v + n)),
            _ => None,
        };
        if let Some(reg) = ops.first() {
            if let Some(value) = value {
                regs.insert(canonical_register(reg), value);
            } else if !matches!(
                i.mnemonic.as_str(),
                "cmp" | "ccmp" | "str" | "strb" | "stp" | "tst" | "cbz" | "cbnz"
            ) {
                regs.remove(&canonical_register(reg));
            }
        }
    }
    found
}

/// The installed serial flash as its catalog part record declares it: the
/// JEDEC identity and the technology (`serial-nor-flash` or
/// `serial-nand-flash`, the part's interface kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct InstalledFlash {
    pub jedec_id: u32,
    pub technology: FlashTechnology,
}

/// Serial flash technology, named as the part records' interface kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FlashTechnology {
    SerialNorFlash,
    SerialNandFlash,
}

/// Locate a stock flash reader for one processor family. `installed` is the
/// installed hardware from its part record; its identity is verified against
/// the driver's supported-device table. It is not selected arbitrarily from the
/// list of supported NOR chips.
/// `image_origin` and `control_offset` come from the decoded update packaging.
pub fn flash<L: Lookup>(
    index: &L,
    firmware: &str,
    processor: &str,
    installed: Option<InstalledFlash>,
    image_origin: u64,
    control_offset: u64,
) -> Result<Value> {
    flash_with_route(
        index,
        firmware,
        processor,
        installed,
        image_origin,
        control_offset,
        false,
    )
}

pub(super) fn mapped_xp5_flash<L: Lookup>(
    index: &L,
    firmware: &str,
    image_origin: u64,
    control_offset: u64,
) -> Result<Value> {
    flash_with_route(
        index,
        firmware,
        "xp5",
        None,
        image_origin,
        control_offset,
        true,
    )
}

fn flash_with_route<L: Lookup>(
    index: &L,
    firmware: &str,
    processor: &str,
    installed: Option<InstalledFlash>,
    image_origin: u64,
    control_offset: u64,
    mapped_only: bool,
) -> Result<Value> {
    let jedec_id = installed.map(|flash| flash.jedec_id);
    if processor == "xp4" {
        return xp4_flash(index, firmware, image_origin);
    }
    if processor == "xpp" {
        return xpp_flash(index, firmware, image_origin);
    }
    if processor != "xp5" {
        return Err(format!(
            "{processor}: flash reader contract is not implemented"
        ));
    }
    let locator = Locator {
        index,
        firmware,
        unit: "main".into(),
    };
    let is_reader = |r: &Routine| {
        [
            ("str", "x0, [sp, #0x10]"),
            ("str", "x1, [sp, #0x18]"),
            ("str", "w2, [sp, #0x20]"),
            ("str", "w3, [sp, #0x24]"),
            ("ret", ""),
        ]
        .into_iter()
        .all(|(m, o)| r.has(m, o))
    };
    let reader = if firmware_names_flash_read(index, firmware)? {
        locator.named("flash_read", is_reader)?
    } else {
        unnamed_reader(&locator, is_reader)?
    };
    let request = one(locator.calls(&reader)?, "read request")?;
    flash_window_address(&locator, &reader)?;
    if !request.has("mov", "x0, #0xf8000000")
        || !request.has("mov", "w0, #0x7ffffff")
        || !request.has("movk", "w0, #0x7766, lsl #16")
        || !request.has("mov", "w0, #0x6555")
    {
        return Err("read request lacks bounded flash window or initialized marker".into());
    }
    let marker = one(
        loads(&request)
            .into_iter()
            .filter(|(p, _)| {
                request
                    .code
                    .get(p + 1)
                    .is_some_and(|i| i.mnemonic == "mov" && i.operands == "w0, #0x6555")
            })
            .map(|(_, a)| a)
            .collect(),
        "initialized marker",
    )?;
    let dispatcher = one(
        locator
            .calls(&request)?
            .into_iter()
            .filter(|r| r.code.iter().any(|i| i.operands.ends_with(", #0x3f")))
            .collect(),
        "read dispatcher",
    )?;
    let (dma, dma_shape) = one(
        locator
            .calls(&dispatcher)?
            .into_iter()
            .filter_map(|r| DmaShape::of(&r.code).map(|shape| (r, shape)))
            .collect(),
        "DMA reader",
    )?;
    let cache = one(
        locator
            .calls(&dma)?
            .into_iter()
            .filter(|r| r.code.len() == 16 && r.has("orr", "x0, x0, x1") && r.has("mov", "w0, #0"))
            .collect(),
        "destination cache maintenance",
    )?;
    let mixed = dispatcher.has("tst", "x0, #0x3f");
    // The mapped E1 window is memory-mapped serial NOR; it names no installed part.
    let nand = !mapped_only && selected_nand(mixed, installed)?;
    let mut ranges = vec![
        reader.span("flash_read"),
        request.span("flash read request"),
        dispatcher.span("flash read dispatcher"),
        dma.span(if mixed {
            "mixed NOR/NAND DMA reader"
        } else {
            dma_shape.range_name()
        }),
    ];
    if mapped_only {
        ranges.push(cache.span("destination cache maintenance"));
        return Ok(json!({
            "device":{"kind":"serial-nor"},
            "window":{"address":0xf0000000u64,"size":0x8000000},
            "e1_window":{"address":0xf0000000u64,"size":0x8000000},
            "update_image":{"dat_offset":image_origin,"xor":255},
            "reader":null,
            "transport":null,
            "code_ranges":ranges,
            "state_checks":[],
            "control":{"offset":control_offset,"size":32768}
        }));
    }
    let mut checks = vec![];
    if mixed {
        let mode = one(
            loads(&dispatcher)
                .into_iter()
                .filter(|(p, _)| {
                    dispatcher
                        .code
                        .get(p + 1)
                        .is_some_and(|i| i.mnemonic == "cbnz")
                })
                .map(|(_, a)| a)
                .collect(),
            "NAND mode",
        )?;
        checks.push(json!({"name":"serial flash driver mode","address":mode,"size":4,"value":u32::from(nand)}));
        let poll = one(
            locator
                .calls(&dma)?
                .into_iter()
                .filter(|r| {
                    r.code
                        .get(2)
                        .is_some_and(|i| i.mnemonic == "cbz" && i.operands.starts_with("w0,"))
                        && r.has("mov", "w0, #0x400")
                })
                .collect(),
            "DMA completion poll",
        )?;
        ranges.push(poll.span("flash DMA completion poll"));
    }
    let device = if nand {
        ranges.push(cache.span("destination cache maintenance"));
        // The NAND initializer requires all three ID bytes before publishing
        // this exact ID to its descriptor. Verify the complete constructor.
        let units = index
            .units(firmware, Some("main"))
            .map_err(|e| e.to_string())?;
        let sequence = [0x5280_0001u32 | (0xdc21 << 5), 0x72a0_0001 | (0xef << 5)];
        let pattern: Vec<u8> = sequence.iter().flat_map(|w| w.to_le_bytes()).collect();
        let decoder = Capstone::new()
            .arm64()
            .mode(arch::arm64::ArchMode::Arm)
            .build()
            .map_err(|e| e.to_string())?;
        if !units.iter().any(|u| {
            u.regions.iter().any(|region| {
                region
                    .bytes
                    .windows(pattern.len())
                    .enumerate()
                    .any(|(p, bytes)| {
                        if bytes != pattern || p < 48 || p % 4 != 0 {
                            return false;
                        }
                        let Some(bytes) = region.bytes.get(p - 48..p + 16) else {
                            return false;
                        };
                        let Ok(code) = decoder.disasm_all(bytes, region.address + p as u64 - 48)
                        else {
                            return false;
                        };
                        ["w0, #0xef", "w0, #0xdc", "w0, #0x21"]
                            .iter()
                            .all(|operand| {
                                code.iter().any(|i| {
                                    i.mnemonic() == Some("cmp") && i.op_str() == Some(operand)
                                })
                            })
                            && code.iter().any(|i| {
                                i.mnemonic() == Some("str") && i.op_str() == Some("w1, [x20]")
                            })
                    })
            })
        }) {
            return Err("NAND JEDEC validation and descriptor publication absent".into());
        }
        if jedec_id.is_some_and(|id| id != 0xefdc21) {
            return Err("installed NAND differs from driver".into());
        }
        json!({"kind":"serial-nand","jedec_id":"efdc21","part":"Winbond W35N01JW"})
    } else {
        let id = jedec_id.ok_or("NOR installed JEDEC identity is not established")?;
        let is_selector = |r: &Routine| r.has("add", "x3, x3, #0x20") && r.has("cmp", "w2, #5");
        // A firmware can carry a borrowed `flash_read` name without one for
        // the selector, so the selector's own name decides the search.
        let selector = locator.named_or_small(
            "flash_select_supported_jedec_id",
            0x60,
            is_selector,
            &reader,
        )?;
        let hits = index
            .select(
                Some(firmware),
                Some("main"),
                Some(selector.header.key.address),
            )
            .map_err(|e| e.to_string())?;
        let table = one(
            index
                .data_references(hits[0].id)
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|r| r.kind == "adrp-add")
                .map(|r| r.target)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            "JEDEC table",
        )?;
        let bytes = index
            .read(firmware, "main", table, 5 * 32)
            .map_err(|e| e.to_string())?
            .ok_or("unmapped JEDEC table")?;
        let row = bytes
            .as_chunks::<32>()
            .0
            .iter()
            .find(|b| u32::from_le_bytes(b[..4].try_into().unwrap()) == id)
            .ok_or("installed NOR absent from driver JEDEC table")?;
        let part =
            nor_part_name(id).ok_or_else(|| format!("{id:06x}: part name is not established"))?;
        if id == 0x20bb20 {
            // The row's geometry record must agree with the datasheet that
            // names this identity before the name is accepted.
            let record = u64::from_le_bytes(row[8..16].try_into().unwrap());
            let geometry = index
                .read(firmware, "main", record, 0x2c)
                .map_err(|e| e.to_string())?
                .ok_or("unmapped JEDEC geometry record")?;
            if !nor_geometry_matches(&geometry, 0x10000, 0x1000, 0x100) {
                return Err(format!(
                    "{id:06x}: driver geometry differs from the datasheet"
                ));
            }
        }
        ranges.push(cache.span("destination cache maintenance"));
        if mixed {
            let identity = locator.named("flash_read_jedec_signature", |r| {
                r.code.len() == 7
                    && r.code[0].mnemonic == "adrp"
                    && r.code[1].mnemonic == "add"
                    && r.code[2].mnemonic == "ldrh"
                    && r.has("strb", "w3, [x0]")
                    && r.has("strb", "w0, [x1]")
                    && r.code[4].mnemonic == "ldr"
                    && r.code[4].operands.starts_with("w0,")
                    && r.code[6].mnemonic == "ret"
            })?;
            let address = one(
                loads(&identity).into_iter().map(|(_, a)| a).collect(),
                "installed flash identity",
            )?;
            checks.push(json!({"name":"installed NOR JEDEC identity","address":address,"size":4,"value":id}));
            ranges.push(identity.span("installed flash identity reader"));
            let aligned = one(
                locator
                    .calls(&dispatcher)?
                    .into_iter()
                    .filter(|r| {
                        r.code
                            .iter()
                            .any(|i| i.mnemonic == "ands" && i.operands.ends_with(", #0x3f"))
                            && locator.calls(r).is_ok_and(|calls| {
                                calls
                                    .iter()
                                    .any(|c| c.header.key.address == dma.header.key.address)
                            })
                    })
                    .collect(),
                "aligned NOR dispatcher",
            )?;
            ranges.push(aligned.span("aligned NOR dispatcher"));
        }
        let calls = locator.calls(if mixed { &dispatcher } else { &request })?;
        let bank = one(
            calls
                .iter()
                .filter(|r| {
                    r.header.ranges[0].1 - r.header.ranges[0].0 == 60 && r.has("cmp", "w1, #1")
                })
                .collect::<Vec<_>>(),
            "flash bank selection",
        )?;
        let tail = one(
            calls
                .iter()
                .filter(|r| r.has("and", "x24, x23, #0xfffffffc"))
                .collect::<Vec<_>>(),
            "CPU tail copy",
        )?;
        ranges.push(bank.span("flash bank selection"));
        ranges.push(tail.span("flash CPU tail copy"));
        json!({"kind":"serial-nor","jedec_id":format!("{id:06x}"),"part":part})
    };
    // NAND compares the controller parameter page; NOR compares the mapped
    // loader. These are control-read selection policies, not device extents.
    let control_offset = if nand { 0x80000 } else { control_offset };
    checks.push(
        json!({"name":"flash driver initialized","address":marker,"size":4,"value":0x77666555u32}),
    );
    // No `e1_window`: a direct E1 read of the window hung the X-S20, as it did
    // the X-T3, although the loader maps it. The stock reader is the proven path.
    Ok(
        json!({"device":device,"window":{"address":0xf0000000u64,"size":0x8000000},"update_image":{"dat_offset":image_origin,"xor":255},"reader":{"symbol":"flash_read","alignment":64},"transport":"xp5-cmd-callback","code_ranges":ranges,"state_checks":checks,"control":{"offset":control_offset,"size":32768}}),
    )
}

/// How the stock aligned-middle reader submits its transfer. The shapes differ
/// in instructions; the contract they feed (window, bounds, marker, bank
/// selection, cache maintenance) is the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DmaShape {
    /// Direct DMA with a completion poll: the controller id (`0x11`) is stored
    /// to the request frame at `sp+0x78`.
    DirectPoll,
    /// Queued command: a `{1, source, destination, length}` frame is built at
    /// `sp+0x70..0x88`, submitted through the controller handle for id `0x11`,
    /// then the task waits on event mask `0x400`. Matched from instructions
    /// only; no live read has confirmed a transfer through this shape.
    QueuedCommand,
}

impl DmaShape {
    fn of(code: &[Instruction]) -> Option<Self> {
        let has = |m: &str, o: &str| code.iter().any(|i| i.mnemonic == m && i.operands == o);
        if !has("mov", "w0, #0x11") {
            return None;
        }
        if has("str", "w0, [sp, #0x78]") {
            return Some(Self::DirectPoll);
        }
        [
            ("str", "x19, [sp, #0x78]"),
            ("str", "x20, [sp, #0x80]"),
            ("str", "w23, [sp, #0x88]"),
            ("str", "w0, [sp, #0x70]"),
            ("mov", "w0, #0x400"),
        ]
        .into_iter()
        .all(|(m, o)| has(m, o))
        .then_some(Self::QueuedCommand)
    }
    /// Code-range role. The queued shape says so, so a consumer can tell that
    /// its transfer has not been confirmed by a live read.
    fn range_name(self) -> &'static str {
        match self {
            Self::DirectPoll => "flash DMA read",
            Self::QueuedCommand => "flash queued DMA read (not live-verified)",
        }
    }
}

/// A driver may contain both technologies; reachable NAND instructions do not
/// identify the installed chip. The installed part record's technology selects
/// the path, and a NAND part needs a driver with a NAND path.
fn selected_nand(has_nand_path: bool, installed: Option<InstalledFlash>) -> Result<bool> {
    match installed.map(|flash| flash.technology) {
        Some(FlashTechnology::SerialNandFlash) if has_nand_path => Ok(true),
        Some(FlashTechnology::SerialNandFlash) => {
            Err("installed serial NAND but the driver has no NAND path".into())
        }
        Some(FlashTechnology::SerialNorFlash) => Ok(false),
        None => Err("installed flash identity is not established".into()),
    }
}

/// Part named by the supported-device table row for `id`, from the part's
/// datasheet: Micron MT35XU01GBBA, and Micron MT25QU512ABB (datasheet Rev. F,
/// Table 19 "Device ID Data": manufacturer 20h, type BBh = 1.8 V, capacity
/// 20h = 512 Mb). Other table rows are not named.
fn nor_part_name(id: u32) -> Option<&'static str> {
    match id {
        0x2c5b1b => Some("Micron MT35XU01GBBA"),
        0x20bb20 => Some("Micron MT25QU512ABB"),
        _ => None,
    }
}

/// The geometry record of a supported-device row holds the sector, subsector
/// and page sizes as words at +0x20, +0x24 and +0x28.
fn nor_geometry_matches(record: &[u8], sector: u32, subsector: u32, page: u32) -> bool {
    let word = |at: usize| {
        record
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    word(0x20) == Some(sector) && word(0x24) == Some(subsector) && word(0x28) == Some(page)
}

/// Locate the X-Processor Pro stock reader and its large-transfer helper from
/// instruction behavior. The installed chip is a 64 MiB serial NOR; this
/// reader does not establish its manufacturer or JEDEC identity.
fn xpp_flash<L: Lookup>(index: &L, firmware: &str, image_origin: u64) -> Result<Value> {
    let locator = Locator {
        index,
        firmware,
        unit: "main".into(),
    };

    // XPP readers share this request-struct prologue, while clock setup and
    // aperture bounds vary. Match instruction behavior instead of carrying
    // camera addresses or hashes, then locate dependencies from call edges.
    const PREFIX: [u32; 8] = [
        0xe92d_4ff0,
        0xe28d_b020,
        0xe24d_d014,
        0xe590_5000,
        0xe590_4004,
        0xe590_6008,
        0xe5d0_700c,
        0xe5d0_a00d,
    ];
    let mut candidates = Vec::new();
    for unit in index
        .units(firmware, Some("main"))
        .map_err(|e| e.to_string())?
    {
        if unit.layout.architecture != Architecture::Arm32 {
            continue;
        }
        for region in &unit.regions {
            for (offset, bytes) in region
                .bytes
                .windows(PREFIX.len() * 4)
                .enumerate()
                .step_by(4)
            {
                if bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .ne(PREFIX)
                {
                    continue;
                }
                let address = region.address + offset as u64;
                let Ok(reader) = locator.routine(address) else {
                    continue;
                };
                let window_size = if reader.has("cmp", "r8, #0xf4000000") {
                    0x4000000
                } else if reader.has("cmn", "r8, #0x8000001") {
                    0x8000000
                } else {
                    continue;
                };
                if reader.header.architecture == Architecture::Arm32
                    && reader.code.len() >= 200
                    && (1..=2).contains(&reader.header.ranges.len())
                    && reader.has("add", "r3, r4, #0x10000000")
                    && reader.has("cmn", "r3, #0xf8000001")
                    && xpp_clock_vote(&reader)
                    && reader.has("movw", "r2, #0x6555")
                    && reader.has("movt", "r2, #0x7766")
                {
                    candidates.push((reader, window_size));
                }
            }
        }
    }
    let (reader, window_size) = one(candidates, "X-Processor Pro stock flash reader")?;
    let marker = xpp_initialized_marker(&reader)?;

    const WAIT_PREFIX: [u32; 10] = [
        0xe92d_4800,
        0xe28d_b004,
        0xe24d_d010,
        0xe50b_0014,
        0xe50b_1010,
        0xe50b_200c,
        0xe54b_3008,
        0xe3a0_3001,
        0xe54b_3007,
        0xe24b_0014,
    ];
    const WAIT_SUFFIX: [u32; 2] = [0xe24b_d004, 0xe8bd_8800];
    let mut wrapper_candidates = Vec::new();
    for unit in index
        .units(firmware, Some("main"))
        .map_err(|e| e.to_string())?
    {
        if unit.layout.architecture != Architecture::Arm32 {
            continue;
        }
        for region in &unit.regions {
            for (offset, bytes) in region
                .bytes
                .windows((WAIT_PREFIX.len() + 1 + WAIT_SUFFIX.len()) * 4)
                .enumerate()
                .step_by(4)
            {
                let words: Vec<_> = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect();
                if words[..WAIT_PREFIX.len()] != WAIT_PREFIX
                    || words[WAIT_PREFIX.len()] & 0x0f00_0000 != 0x0b00_0000
                    || words[WAIT_PREFIX.len() + 1..] != WAIT_SUFFIX
                {
                    continue;
                }
                let address = region.address + offset as u64;
                let Ok(target) = arm_branch_target(
                    address + (WAIT_PREFIX.len() * 4) as u64,
                    words[WAIT_PREFIX.len()],
                ) else {
                    continue;
                };
                if target != reader.header.key.address {
                    continue;
                }
                let Ok(wrapper) = locator.routine(address) else {
                    continue;
                };
                if wrapper.code.len() == WAIT_PREFIX.len() + 1 + WAIT_SUFFIX.len()
                    && wrapper.header.ranges == [(address, address + 52)]
                {
                    wrapper_candidates.push(wrapper);
                }
            }
        }
    }
    if wrapper_candidates.is_empty() {
        for (id, reference) in index
            .referrers(firmware, Some("main"), reader.header.key.address)
            .map_err(|e| e.to_string())?
        {
            if !reference.kind.ends_with("CALL") {
                continue;
            }
            let Some(entry) = index.entry(id).map_err(|e| e.to_string())? else {
                continue;
            };
            let address = entry.function.key.address;
            let Ok(wrapper) = locator.routine(address) else {
                continue;
            };
            let calls_reader = wrapper.code.iter().any(|instruction| {
                instruction.mnemonic == "bl"
                    && number(instruction.operands.trim_start_matches('#')).ok()
                        == Some(reader.header.key.address)
            });
            if wrapper.header.architecture == Architecture::Arm32
                && wrapper.header.ranges == [(address, address + 52)]
                && wrapper.code.len() == 13
                && wrapper.code.first().is_some_and(|instruction| {
                    instruction.mnemonic == "stmdb" && instruction.operands.contains("lr")
                })
                && wrapper.code.iter().any(|instruction| {
                    instruction.mnemonic == "strb" && instruction.operands.starts_with("r3,")
                })
                && wrapper.code.iter().any(|instruction| {
                    instruction.mnemonic == "mov" && instruction.operands == "r3, #0x1"
                })
                && calls_reader
            {
                wrapper_candidates.push(wrapper);
            }
        }
    }
    let wait = one(
        wrapper_candidates,
        "X-Processor Pro flash-read wait wrapper",
    )?;

    let callees = locator.calls(&reader)?;
    let mode = one(
        callees.into_iter().filter(xpp_read_mode).collect(),
        "X-Processor Pro flash read-mode selector",
    )?;
    let mode_address = mode.header.key.address;
    let transfer = one(
        locator
            .calls(&reader)?
            .into_iter()
            .filter(|routine| {
                routine.code.len() > 50
                    && routine.code.iter().any(|instruction| {
                        arm_instruction_value(instruction, "ands", "r5", 0x3f)
                            && instruction.operands.contains("r7")
                    })
                    && routine.code.iter().any(|instruction| {
                        instruction.mnemonic == "bl"
                            && number(instruction.operands.trim_start_matches('#')).ok()
                                == Some(mode_address)
                    })
            })
            .collect(),
        "X-Processor Pro flash transfer helper",
    )?;
    let transfer_name = if locator.calls(&transfer)?.iter().any(|routine| {
        routine
            .header
            .names
            .iter()
            .any(|name| name == "sflash_dma_read")
    }) {
        "flash PL330 transfer"
    } else {
        "flash transfer helper"
    };
    let ranges = [
        reader.span("flash_read"),
        wait.span("flash_read_wait"),
        transfer.span(transfer_name),
        mode.span("flash read-mode selector"),
    ];
    let code_ranges: Vec<Value> = ranges.into_iter().collect();
    let checks = vec![json!({
        "name": "flash driver initialized",
        "address": marker,
        "size": 4,
        "value": 0x77666555u32
    })];
    Ok(json!({
        "device": {"kind":"serial-nor"},
        "window": {"address":0xf0000000u64,"size":window_size},
        "update_image": {"dat_offset":image_origin,"xor":255},
        "reader": {"symbol":"flash_read_wait","alignment":4},
        "transport": "xpp-cmd-callback",
        "code_ranges":code_ranges,
        "state_checks":checks,
        "control": {"offset":0,"size":32768}
    }))
}

fn xpp_clock_vote(routine: &Routine) -> bool {
    routine.has("mov", "r0, #0x15")
        || routine.code.windows(4).any(|instructions| {
            instructions[0].mnemonic == "mov"
                && instructions[0].operands == "r0, #0x0"
                && instructions[1].mnemonic == "mov"
                && instructions[1].operands == "r1, #0x3"
                && instructions[2].mnemonic == "movt"
                && instructions[2].operands == "r1, #0x15"
                && instructions[3].mnemonic == "bl"
        })
}

fn xpp_read_mode(routine: &Routine) -> bool {
    let code = &routine.code;
    (code.len() > 100
        && code
            .get(4)
            .is_some_and(|i| arm_instruction_value(i, "cmp", "r0", 1))
        && code
            .get(7)
            .is_some_and(|i| arm_instruction_value(i, "cmp", "r3", 5))
        && code.get(8).is_some_and(|i| i.mnemonic == "ldrls")
        && code
            .iter()
            .any(|i| i.mnemonic == "bic" && i.operands.contains("0x80000000")))
        || xpp_register_table_read_mode(routine)
}

fn xpp_register_table_read_mode(routine: &Routine) -> bool {
    let address_pair = |address: u64| {
        routine.code.windows(2).any(|instructions| {
            let immediate = |instruction: &Instruction| {
                let (register, value) = instruction.operands.split_once(", ")?;
                Some((
                    register.to_string(),
                    number(value.trim_start_matches('#')).ok()?,
                ))
            };
            let Some((low_register, low_value)) = immediate(&instructions[0]) else {
                return false;
            };
            let Some((high_register, high_value)) = immediate(&instructions[1]) else {
                return false;
            };
            matches!(instructions[0].mnemonic.as_str(), "mov" | "movw")
                && instructions[1].mnemonic == "movt"
                && low_register == high_register
                && low_value == address
                && high_value == 0xfff1
        })
    };
    routine.code.len() > 100
        && routine
            .code
            .iter()
            .any(|instruction| arm_instruction_value(instruction, "cmp", "r0", 1))
        && routine
            .code
            .iter()
            .any(|instruction| arm_instruction_value(instruction, "cmp", "r1", 2))
        && routine
            .code
            .iter()
            .any(|instruction| arm_instruction_value(instruction, "cmp", "r1", 3))
        && [0x4000, 0x4010, 0x4020].into_iter().all(address_pair)
}

fn arm_instruction_value(
    instruction: &Instruction,
    mnemonic: &str,
    register: &str,
    value: u64,
) -> bool {
    if instruction.mnemonic != mnemonic {
        return false;
    }
    let operands: Vec<_> = instruction.operands.split(", ").collect();
    operands.first() == Some(&register)
        && operands
            .last()
            .and_then(|operand| number(operand.trim_start_matches('#')).ok())
            == Some(value)
}

fn xpp_initialized_marker(reader: &Routine) -> Result<u64> {
    let pair = |at: usize| -> Option<(String, u32)> {
        let first = reader.code.get(at)?;
        let second = reader.code.get(at + 1)?;
        if first.mnemonic != "movw" || second.mnemonic != "movt" {
            return None;
        }
        let low: Vec<_> = first.operands.split(", ").collect();
        let high: Vec<_> = second.operands.split(", ").collect();
        if low.len() != 2 || high.len() != 2 || low[0] != high[0] {
            return None;
        }
        let low_value = u32::try_from(number(low[1].trim_start_matches('#')).ok()?).ok()?;
        let high_value = u32::try_from(number(high[1].trim_start_matches('#')).ok()?).ok()?;
        Some((low[0].to_string(), low_value | (high_value << 16)))
    };
    let mut markers = BTreeSet::new();
    for magic_at in 0..reader.code.len().saturating_sub(1) {
        let Some((magic_register, magic)) = pair(magic_at) else {
            continue;
        };
        if magic != 0x7766_6555 {
            continue;
        }
        for compare_at in magic_at + 2..reader.code.len().min(magic_at + 8) {
            let compare = &reader.code[compare_at];
            if compare.mnemonic != "cmp" {
                continue;
            }
            let operands: Vec<_> = compare.operands.split(", ").collect();
            if operands.len() != 2 || operands[1] != magic_register {
                continue;
            }
            for load_at in (magic_at.saturating_sub(8)..compare_at).rev() {
                let load = &reader.code[load_at];
                if load.mnemonic != "ldr" {
                    continue;
                }
                let Some((destination, memory)) = load.operands.split_once(", ") else {
                    continue;
                };
                let Some(memory) = memory
                    .strip_prefix('[')
                    .and_then(|memory| memory.strip_suffix(']'))
                else {
                    continue;
                };
                let fields: Vec<_> = memory.split(", ").collect();
                if fields.first() != Some(&destination)
                    || fields
                        .get(1)
                        .is_some_and(|offset| !matches!(*offset, "#0" | "#0x0"))
                    || fields.len() > 2
                {
                    continue;
                }
                for address_at in load_at.saturating_sub(8)..load_at {
                    if let Some((register, address)) = pair(address_at)
                        && register == destination
                    {
                        markers.insert(u64::from(address));
                    }
                }
            }
        }
    }
    one(
        markers.into_iter().collect(),
        "X-Processor Pro initialized marker",
    )
}

/// Locate the XP4 mapped-flash branch used by firmware readers and direct E1
/// capture. The first checked firmware establishes the instruction grammar;
/// each address and state input is recovered from its indexed routines.
fn xp4_flash<L: Lookup>(index: &L, firmware: &str, image_origin: u64) -> Result<Value> {
    if firmware == "gfx100s-213" {
        return gfx100s_flash(index, firmware, image_origin);
    }
    if matches!(firmware, "xt3-511" | "xt30-201" | "xe4-201" | "xt4-212") {
        return xp4_packet_flash(index, firmware, image_origin);
    }
    if firmware != "xs10-311" {
        return Err(format!(
            "{firmware}: XP4 mapped flash has not been located for this firmware"
        ));
    }
    const PREFIX: [u32; 4] = [0xe92d_4ff0, 0xe28d_b020, 0xe24d_d01c, 0xe1a0_7003];
    const CHECKED: [(usize, u32); 36] = [
        (6, 0xe5d3_3000),
        (7, 0xe353_0001),
        (9, 0xe1a0_4000),
        (10, 0xe1a0_8001),
        (11, 0xe1a0_5002),
        (12, 0xe300_317e),
        (13, 0xe150_0003),
        (16, 0xe1a0_0884),
        (18, 0xe1a0_6000),
        (19, 0xe1a0_8888),
        (20, 0xe358_0802),
        (22, 0xe3a0_4802),
        (23, 0xe1a0_a004),
        (24, 0xe3a0_9000),
        (25, 0xe50b_5034),
        (26, 0xe50b_6030),
        (27, 0xe50b_a02c),
        (28, 0xe3a0_3001),
        (29, 0xe54b_3028),
        (30, 0xe54b_9027),
        (31, 0xe24b_0034),
        (33, 0xe250_3000),
        (34, 0xe50b_3038),
        (36, 0xe285_5802),
        (37, 0xe286_6802),
        (38, 0xe357_0000),
        (40, 0xe1a0_0004),
        (41, 0xe12f_ff37),
        (42, 0xe284_4802),
        (43, 0xe158_0004),
        (45, 0xe51b_0038),
        (46, 0xe24b_d020),
        (47, 0xe8bd_8ff0),
        // These compare the requested block count with the checked boundary,
        // select the byte-offset translator, and invoke the stock reader.
        (15, 0xeb00_0000),
        (17, 0xeb00_0000),
        (32, 0xeb00_0000),
    ];
    let units = index
        .units(firmware, Some("main"))
        .map_err(|e| e.to_string())?;
    let mut matches = Vec::new();
    for unit in &units {
        if unit.layout.architecture != Architecture::Arm32 {
            continue;
        }
        for region in &unit.regions {
            for (offset, bytes) in region
                .bytes
                .windows(PREFIX.len() * 4)
                .enumerate()
                .step_by(4)
            {
                if bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .ne(PREFIX)
                {
                    continue;
                }
                let address = region.address + offset as u64;
                let Ok(routine) = (Locator {
                    index,
                    firmware,
                    unit: "main".into(),
                })
                .routine(address) else {
                    continue;
                };
                if routine.header.ranges.len() != 1
                    || routine.header.ranges[0] != (address, address + 0xe4)
                    || routine.code.len() != 57
                {
                    continue;
                }
                let Some(code) = index
                    .read(firmware, "main", address, 0xe4)
                    .map_err(|e| e.to_string())?
                else {
                    continue;
                };
                let words: Vec<_> = code
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect();
                if !CHECKED.iter().all(|&(i, expected)| {
                    let actual = words[i];
                    if expected & 0x0fff_ffff == 0x0b00_0000 {
                        actual & 0x0f00_0000 == 0x0b00_0000
                    } else {
                        actual == expected
                    }
                }) {
                    continue;
                }
                let Ok(enabled) = arm_mov_pair(words[4], words[5]) else {
                    continue;
                };
                let (Ok(translator), Ok(stock_reader), Ok(cache)) = (
                    arm_branch_target(address + 68, words[17]),
                    arm_branch_target(address + 128, words[32]),
                    arm_branch_target(address + 60, words[15]),
                ) else {
                    continue;
                };
                let translator_routine = (Locator {
                    index,
                    firmware,
                    unit: "main".into(),
                })
                .routine(translator)?;
                let translated = index
                    .read(firmware, "main", translator, 24)
                    .map_err(|e| e.to_string())?
                    .ok_or("unmapped XP4 flash address translator")?;
                let translated: Vec<u32> = translated
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect();
                if translated
                    != [
                        0xe52d_b004,
                        0xe28d_b000,
                        0xe280_020f,
                        0xe28b_d000,
                        0xe49d_b004,
                        0xe12f_ff1e,
                    ]
                    || translator_routine.header.ranges != [(translator, translator + 24)]
                {
                    continue;
                }
                let reader_routine = (Locator {
                    index,
                    firmware,
                    unit: "main".into(),
                })
                .routine(stock_reader)?;
                let reader_bytes = index
                    .read(
                        firmware,
                        "main",
                        stock_reader,
                        (reader_routine.header.ranges[0].1 - stock_reader) as usize,
                    )
                    .map_err(|e| e.to_string())?
                    .ok_or("unmapped XP4 stock flash reader")?;
                let reader_words: Vec<u32> = reader_bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect();
                let initialized = reader_words
                    .windows(4)
                    .any(|w| w == [0xe309_3940, 0xe340_3181, 0xe306_2555, 0xe347_2766]);
                let aperture_bound = reader_routine
                    .code
                    .iter()
                    .any(|i| i.mnemonic == "cmp" && i.operands == "r2, #0xf4000000");
                if !initialized || !aperture_bound {
                    continue;
                }
                let cache_routine = (Locator {
                    index,
                    firmware,
                    unit: "main".into(),
                })
                .routine(cache)?;
                let byte_reader = locate_xp4_byte_reader(index, firmware, translator)?;
                matches.push((
                    enabled,
                    routine,
                    translator_routine,
                    reader_routine,
                    cache_routine,
                    byte_reader,
                ));
            }
        }
    }
    if matches.len() != 1 {
        return Err(format!(
            "{firmware}: {} XP4 flash reader candidates",
            matches.len()
        ));
    }
    let (enabled, indexed_routine, translator_routine, reader_routine, cache_routine, byte_reader) =
        matches.pop().unwrap();
    let origin = image_origin;
    if origin != 0x274 {
        return Err("XP4 update origin differs from its registered DAT bias".into());
    }
    let ranges = vec![
        indexed_routine.span("indexed firmware reader"),
        reader_routine.span("stock flash reader"),
        translator_routine.span("flash aperture translation"),
        cache_routine.span("flash destination cache maintenance"),
        byte_reader.span("byte-offset firmware reader"),
    ];
    Ok(json!({
        "device":{"kind":"serial-nor"},
        "window":{"address":0xf0000000u64,"size":0x4000000u64},
        "e1_window":{"address":0xf0000000u64,"size":0x4000000u64},
        "update_image":{"dat_offset":origin,"xor":255},
        "transport":null,
        "code_ranges":ranges,
        "state_checks":[
            {"name":"flash firmware reader enabled","address":enabled,"size":1,"value":1},
            {"name":"flash driver initialized","address":0x01819940u64,"size":4,"value":0x77666555u32}
        ],
        "control":{"offset":0,"size":32768}
    }))
}

const GFX100S_ENABLED: u64 = 0x0181_b200;
const GFX100S_STATE: u64 = 0x0187_0cd0;
const GFX100S_INDEXED: u64 = 0x0129_de30;
const GFX100S_TRANSLATOR: u64 = 0x011d_eb58;
const GFX100S_READER: u64 = 0x011d_e708;
const GFX100S_TRANSFER: u64 = 0x011d_e194;
const GFX100S_CACHE_DISPATCH: u64 = 0x011d_f544;
const GFX100S_COPY: u64 = 0x011d_d828;
const GFX100S_DESTINATION_CACHE: u64 = 0x011d_f864;
const GFX100S_INITIALIZER: u64 = 0x011d_eba4;
const GFX100S_BYTE_READER: u64 = 0x0129_db90;
const GFX100S_BYTE_READ: u64 = 0x011d_ea0c;
/// The packet reader's prologue and the first five fields it loads from the
/// caller's request. A fingerprint, not the routine.
const GFX100S_READER_PREFIX: [u32; 8] = [
    0xe92d_4ff0,
    0xe28d_b020,
    0xe24d_d01c,
    0xe590_5000,
    0xe590_4004,
    0xe590_6008,
    0xe5d0_700c,
    0xe5d0_a00d,
];
/// The indexed block reader's prologue, the only fingerprint of its bytes.
const GFX100S_INDEXED_PREFIX: [u32; 4] = [0xe92d_4ff0, 0xe28d_b020, 0xe24d_d01c, 0xe1a0_7003];

fn mapped_words<L: Lookup>(
    locator: &Locator<'_, L>,
    address: u64,
    count: usize,
) -> Result<Vec<u32>> {
    Ok(locator
        .index
        .read(locator.firmware, &locator.unit, address, count * 4)
        .map_err(|error| error.to_string())?
        .ok_or("unmapped GFX100S flash routine")?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| u32::from_le_bytes(*bytes))
        .collect())
}

/// The GFX100S indexed block reader admits block indices through `0x17e`,
/// bounds each request at `0x20000` bytes, translates the flash offset through
/// `GFX100S_TRANSLATOR` and calls the packet reader. Only its prologue is a
/// fingerprint; the enabled flag, both bounds and both call targets are decoded
/// from the words at their sites.
fn verify_gfx100s_indexed_reader(words: &[u32], address: u64) -> Result<()> {
    if words.len() != 55
        || words[..4] != GFX100S_INDEXED_PREFIX
        || arm_mov_pair_for(words[4], words[5], 3)? != GFX100S_ENABLED
        || words[6] != 0xe5d3_3000
        || words[7] != 0xe353_0001
        || words[11] != 0xe300_317e
        || words[12] != 0xe150_0003
        || words[18] != 0xe358_0802
        || words[20] != 0xe3a0_4802
        || arm_branch_target(address + 15 * 4, words[15])? != GFX100S_TRANSLATOR
        || arm_branch_target(address + 30 * 4, words[30])? != GFX100S_READER
        || words[43..46] != [0xe51b_0038, 0xe24b_d020, 0xe8bd_8ff0]
    {
        return Err("GFX100S indexed flash reader changed".into());
    }
    Ok(())
}

/// The GFX100S packet reader keeps the donor's request, state and transfer
/// roles but bounds its aperture at `0xf8000000` and uses its own driver
/// state, scratch copy, cache-dispatch and destination-cache routines.
fn verify_gfx100s_packet_reader(words: &[u32], reader_address: u64) -> Result<()> {
    if words.len() != 193
        || words[..8] != GFX100S_READER_PREFIX
        || words[56] != 0xe352_033e
        || arm_mov_pair_for(words[26], words[27], 3)? != GFX100S_STATE
        || arm_mov_pair_for(words[28], words[29], 2)? != 0x7766_6555
        || arm_branch_target(reader_address + 0x170, words[92])? != GFX100S_TRANSFER
        || arm_branch_target(reader_address + 61 * 4, words[61])? != GFX100S_CACHE_DISPATCH
        || arm_branch_target(reader_address + 67 * 4, words[67])? != GFX100S_COPY
        || arm_branch_target(reader_address + 68 * 4, words[68])? != GFX100S_DESTINATION_CACHE
    {
        return Err("GFX100S flash packet reader shape changed".into());
    }
    Ok(())
}

/// The store sites that select the active NOR part descriptor at driver state
/// `+0x58`, each with the mapped descriptor it stores. The store is decoded
/// where it is read: `movw/movt r3` to `GFX100S_STATE + 0x58`, `movw/movt r2`
/// to the descriptor, then `str r2, [r3]`.
const GFX100S_PART_STORES: [(u64, u64); 7] = [
    (0x011d_fdbc, 0x0181_1fe4),
    (0x011d_fe3c, 0x0181_1e40),
    (0x011d_ff94, 0x0181_2188),
    (0x011e_001c, 0x0181_1fe4),
    (0x011e_03c4, 0x0181_1e40),
    (0x011e_03f0, 0x0181_2188),
    (0x011e_041c, 0x0181_1fe4),
];
/// The mode setter at `0x011e0504`.
const GFX100S_MODE_SETTER: u64 = 0x011e_0504;

/// Decode a part identification store: `pair_is` builds driver state `+0x58`
/// into `r3`, `str r2, [r3]` stores the descriptor that `r2` was built with.
fn gfx100s_part_store(words: &[u32]) -> Result<u64> {
    if words.len() != 5 || !pair_is(&words[..2], 3, GFX100S_STATE + 0x58) || words[4] != 0xe583_2000
    {
        return Err("GFX100S flash part identification store changed".into());
    }
    arm_mov_pair_for(words[2], words[3], 2)
}

/// Decode the read-mode setter: `movw/movt r3` to `+0x5c`, then `strb r0, [r3]`.
fn gfx100s_mode_store(words: &[u32]) -> Result<()> {
    if words.len() != 5
        || !pair_is(&words[2..4], 3, GFX100S_STATE + 0x5c)
        || words[4] != 0xe5c3_0000
    {
        return Err("GFX100S flash read-mode setter changed".into());
    }
    Ok(())
}

/// Locate GFX100S 2.13's mapped XP4 flash readers. The top level is the
/// indexed block reader, and the packet reader raises the aperture bound to
/// `0xf8000000`; the donor packet branch's high-level routine and stock-query
/// part descriptor are not this firmware's. Every address and span is pinned,
/// and every role is decoded from the mapped update bytes.
fn gfx100s_flash<L: Lookup>(index: &L, firmware: &str, image_origin: u64) -> Result<Value> {
    const INDEXED_BYTES: u64 = 0xdc;
    const TRANSLATOR_BYTES: u64 = 24;
    const READER_BYTES: u64 = 0x304;
    const TRANSFER_BYTES: u64 = 0x144;
    const COPY_BYTES: u64 = 0x90;
    const INITIALIZER_BYTES: u64 = 0x138;
    const CACHE_DISPATCH_BYTES: u64 = 0x58;
    const DESTINATION_CACHE_BYTES: u64 = 0x28;
    const BYTE_READER_BYTES: u64 = 0x44;
    const BYTE_READ_BYTES: u64 = 0x34;

    if image_origin != 0x274 {
        return Err("GFX100S 2.13 update origin differs from its registered DAT bias".into());
    }
    let locator = Locator {
        index,
        firmware,
        unit: "main".into(),
    };
    let indexed = locator.routine(GFX100S_INDEXED)?;
    let translator = locator.routine(GFX100S_TRANSLATOR)?;
    let reader = locator.routine(GFX100S_READER)?;
    let transfer = locator.routine(GFX100S_TRANSFER)?;
    let copy = locator.routine(GFX100S_COPY)?;
    let initializer = locator.routine(GFX100S_INITIALIZER)?;
    let cache_dispatch = locator.routine(GFX100S_CACHE_DISPATCH)?;
    let destination_cache = locator.routine(GFX100S_DESTINATION_CACHE)?;
    let byte_reader = locator.routine(GFX100S_BYTE_READER)?;
    let byte_read = locator.routine(GFX100S_BYTE_READ)?;
    let exact_span =
        |routine: &Routine, start: u64, size: u64| routine.header.ranges == [(start, start + size)];
    if !exact_span(&indexed, GFX100S_INDEXED, INDEXED_BYTES)
        || !exact_span(&translator, GFX100S_TRANSLATOR, TRANSLATOR_BYTES)
        || !exact_span(&reader, GFX100S_READER, READER_BYTES)
        || !exact_span(&transfer, GFX100S_TRANSFER, TRANSFER_BYTES)
        || !exact_span(&copy, GFX100S_COPY, COPY_BYTES)
        || !exact_span(&initializer, GFX100S_INITIALIZER, INITIALIZER_BYTES)
        || !exact_span(
            &cache_dispatch,
            GFX100S_CACHE_DISPATCH,
            CACHE_DISPATCH_BYTES,
        )
        || !exact_span(
            &destination_cache,
            GFX100S_DESTINATION_CACHE,
            DESTINATION_CACHE_BYTES,
        )
        || !exact_span(&byte_reader, GFX100S_BYTE_READER, BYTE_READER_BYTES)
        || !exact_span(&byte_read, GFX100S_BYTE_READ, BYTE_READ_BYTES)
        || !reader.has("cmp", "r2, #0xf8000000")
    {
        return Err("GFX100S flash routine boundaries changed".into());
    }
    verify_gfx100s_indexed_reader(
        &mapped_words(&locator, GFX100S_INDEXED, 55)?,
        GFX100S_INDEXED,
    )?;
    // The aperture translation only raises the offset into the flash window and
    // returns: it builds the address and nothing else.
    if translator.code.len() != 6 || !translator.has("add", "r0, r0, #0xf0000000") {
        return Err("GFX100S flash aperture translation changed".into());
    }
    verify_gfx100s_packet_reader(
        &mapped_words(&locator, GFX100S_READER, 193)?,
        GFX100S_READER,
    )?;
    let byte_reader_words = mapped_words(&locator, GFX100S_BYTE_READER, 17)?;
    if byte_reader_words[..4] != [0xe30f_3fff, 0xe340_32fd, 0xe150_0003, 0x8a00_000a]
        || arm_branch_target(GFX100S_BYTE_READER + 0x20, byte_reader_words[8])?
            != GFX100S_TRANSLATOR
        || arm_branch_target(GFX100S_BYTE_READER + 0x34, byte_reader_words[13])?
            != GFX100S_BYTE_READ
    {
        return Err("GFX100S byte-offset flash reader changed".into());
    }
    let byte_read_words = mapped_words(&locator, GFX100S_BYTE_READ, 13)?;
    if arm_branch_target(GFX100S_BYTE_READ + 0x28, byte_read_words[10])? != GFX100S_READER {
        return Err("GFX100S byte-offset flash read changed".into());
    }

    let copy_words = mapped_words(&locator, GFX100S_COPY, 18)?;
    if !pair_is(&copy_words[5..7], 3, GFX100S_STATE)
        || copy_words[7] != 0xe593_9014
        || copy_words[8] != 0xe1a0_7003
        || copy_words[17] != 0xe597_0038
    {
        return Err("GFX100S flash scratch copy changed".into());
    }
    let initializer_words = mapped_words(&locator, GFX100S_INITIALIZER, 78)?;
    if !pair_is(&initializer_words[26..28], 4, GFX100S_STATE)
        || initializer_words[39] != 0xe584_0014
        || initializer_words[44] != 0xe584_3038
        || !pair_is(&initializer_words[53..55], 3, GFX100S_STATE)
        || initializer_words[55] != 0xe306_2555
        || initializer_words[56] != 0xe347_2766
        || initializer_words[57] != 0xe583_2000
    {
        return Err("GFX100S flash initializer changed".into());
    }
    let mut reader_checks_state = false;
    let mut initializer_sets_state = false;
    for (function_id, reference) in index
        .referrers(firmware, Some("main"), GFX100S_STATE)
        .map_err(|error| error.to_string())?
    {
        let function = index
            .entry(function_id)
            .map_err(|error| error.to_string())?
            .ok_or("missing GFX100S flash state reference")?;
        match (function.function.key.address, reference.kind.as_str()) {
            (GFX100S_READER, "READ") => reader_checks_state = true,
            (GFX100S_INITIALIZER, "WRITE") => initializer_sets_state = true,
            _ => {}
        }
    }
    if !reader_checks_state || !initializer_sets_state {
        return Err(
            "GFX100S flash initialized marker is not tied to its reader and initializer".into(),
        );
    }

    // The `xp4-stock-query` transport needs the driver's staging scratch, the
    // active part descriptor and the read-mode byte. The reader already copies
    // through state `+0x38`/`+0x14`; identification routines store one of three
    // mapped descriptor records at `+0x58`, and one setter stores the mode at
    // `+0x5c`. Each pinned site is decoded: its state address, descriptor and
    // store shape must still be the roles the transport publishes.
    let facts = xp4_stock_query_facts(
        &locator,
        &mapped_words(&locator, GFX100S_READER, 193)?,
        GFX100S_READER,
        GFX100S_INITIALIZER,
        GFX100S_STATE,
    )?;
    for &(site, descriptor) in &GFX100S_PART_STORES {
        if gfx100s_part_store(&mapped_words(&locator, site, 5)?)? != descriptor {
            return Err("GFX100S flash part identification changed".into());
        }
    }
    gfx100s_mode_store(&mapped_words(&locator, GFX100S_MODE_SETTER, 5)?)?;
    if facts.part
        != json!({
            "address":GFX100S_STATE+0x58,
            "descriptors":[0x0181_1e40u64,0x0181_1fe4u64,0x0181_2188u64]
        })
        || facts.mode_check
            != json!({"name":"flash read mode","address":GFX100S_STATE+0x5c,"size":1,"value":0})
    {
        return Err("GFX100S flash part identification disagrees with its pinned stores".into());
    }

    let code_ranges = vec![
        indexed.span("indexed firmware reader"),
        reader.span("stock flash reader"),
        translator.span("flash aperture translation"),
        cache_dispatch.span("flash cache maintenance dispatch"),
        transfer.span("flash DMA transfer"),
        copy.span("flash scratch copy"),
        initializer.span("flash controller initialization"),
        destination_cache.span("flash destination cache maintenance"),
        byte_reader.span("byte-offset firmware reader"),
        byte_read.span("byte-offset flash read"),
    ];
    let state_checks = vec![
        json!({"name":"flash firmware reader enabled","address":GFX100S_ENABLED,"size":1,"value":1}),
        json!({"name":"flash driver initialized","address":GFX100S_STATE,"size":4,"value":0x77666555u32}),
        facts.mode_check,
    ];
    Ok(json!({
        "device":{"kind":"serial-nor"},
        "window":{"address":0xf0000000u64,"size":0x8000000u64},
        "e1_window":{"address":0xf0000000u64,"size":0x8000000u64},
        "update_image":{"dat_offset":image_origin,"xor":255},
        "reader":{
            "symbol":"stock flash reader",
            "alignment":128,
            "scratch":facts.scratch,
            "part":facts.part
        },
        "transport":"xp4-stock-query",
        "code_ranges":code_ranges,
        "state_checks":state_checks,
        "control":{"offset":0,"size":32768}
    }))
}

/// Locate X-T3 5.11's mapped XP4 flash reader and its initialized-state guard.
fn xp4_packet_flash<L: Lookup>(index: &L, firmware: &str, image_origin: u64) -> Result<Value> {
    let (
        command,
        reader_address,
        transfer_address,
        initializer_address,
        prepare_address,
        prepare_word,
        state_address,
        initializer_bytes,
    ) = match firmware {
        "xt3-511" => (
            0x01074fb8, 0x0107536c, 0x01074df8, 0x01075808, 0x010763cc, 68, 0x0155a69c, 0x128,
        ),
        "xt30-201" => (
            0x0106f1ec, 0x0106f5a0, 0x0106f02c, 0x0106fa3c, 0x010706fc, 68, 0x01503894, 0x138,
        ),
        "xe4-201" => (
            0x011c79d0, 0x011c7d84, 0x011c7810, 0x011c8220, 0x011c8bc0, 61, 0x01711a1c, 0x138,
        ),
        "xt4-212" => (
            0x011a65c4, 0x011a6978, 0x011a6404, 0x011a6e14, 0x011a77b4, 61, 0x01788d50, 0x138,
        ),
        _ => return Err("unsupported XP4 packet flash layout".into()),
    };
    const HIGH_LEVEL_BYTES: u64 = 0x3b4;
    const DMA_READER_BYTES: u64 = 0x304;
    const DMA_TRANSFER_BYTES: u64 = 0x144;

    let locator = Locator {
        index,
        firmware,
        unit: "main".into(),
    };
    let high_level = locator.routine(command)?;
    let reader = locator.routine(reader_address)?;
    let transfer = locator.routine(transfer_address)?;
    let initializer = locator.routine(initializer_address)?;
    let preparation = locator.routine(prepare_address)?;
    let exact_span =
        |routine: &Routine, start: u64, size: u64| routine.header.ranges == [(start, start + size)];
    if !exact_span(&high_level, command, HIGH_LEVEL_BYTES)
        || !exact_span(&reader, reader_address, DMA_READER_BYTES)
        || !exact_span(&transfer, transfer_address, DMA_TRANSFER_BYTES)
        || !exact_span(&initializer, initializer_address, initializer_bytes)
        || !reader.has("cmp", "r2, #0xf4000000")
    {
        return Err("XP4 packet flash boundaries or aperture check changed".into());
    }

    let reader_bytes = index
        .read(firmware, "main", reader_address, DMA_READER_BYTES as usize)
        .map_err(|error| error.to_string())?
        .ok_or("unmapped XP4 packet flash reader")?;
    let words: Vec<u32> = reader_bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| u32::from_le_bytes(*bytes))
        .collect();
    verify_xp4_packet_reader(
        &words,
        reader_address,
        state_address,
        transfer_address,
        prepare_address,
        prepare_word,
    )?;
    let references = index
        .referrers(firmware, Some("main"), state_address)
        .map_err(|error| error.to_string())?;
    let mut reader_checks_state = false;
    let mut initializer_sets_state = false;
    for (function_id, reference) in references {
        let function = index
            .entry(function_id)
            .map_err(|error| error.to_string())?
            .ok_or("missing XP4 flash state reference")?;
        match (function.function.key.address, reference.kind.as_str()) {
            (address, "READ") if address == reader_address => reader_checks_state = true,
            (address, "WRITE") if address == initializer_address => initializer_sets_state = true,
            _ => {}
        }
    }
    if !reader_checks_state || !initializer_sets_state {
        return Err(
            "XP4 flash initialized marker is not tied to its reader and initializer".into(),
        );
    }

    if image_origin != 0x274 {
        return Err("XP4 packet flash update origin differs from its registered DAT bias".into());
    }
    let mut code_ranges = vec![
        high_level.span("flash command routine"),
        reader.span("stock flash reader"),
        transfer.span("flash DMA transfer"),
        initializer.span("flash controller initialization"),
        preparation.span("flash read preparation"),
    ];
    let mut state_checks = vec![
        json!({"name":"flash driver initialized","address":state_address,"size":4,"value":0x77666555u32}),
    ];
    // The stock reader serves the diagnostic query callback once its scratch,
    // part descriptor and read mode are located. It takes 128-byte aligned
    // requests.
    let facts = xp4_stock_query_facts(
        &locator,
        &words,
        reader_address,
        initializer_address,
        state_address,
    )?;
    code_ranges.push(facts.copy.span("flash scratch copy"));
    state_checks.push(facts.mode_check);
    Ok(json!({
        "device":{"kind":"serial-nor"},
        "window":{"address":0xf0000000u64,"size":0x4000000u64},
        "e1_window":{"address":0xf0000000u64,"size":0x4000000u64},
        "update_image":{"dat_offset":image_origin,"xor":255},
        "reader":{
            "symbol":"stock flash reader",
            "alignment":128,
            "scratch":facts.scratch,
            "part":facts.part
        },
        "transport":"xp4-stock-query",
        "code_ranges":code_ranges,
        "state_checks":state_checks,
        "control":{"offset":0,"size":32768}
    }))
}

struct Xp4StockQueryFacts {
    copy: Routine,
    scratch: Value,
    part: Value,
    mode_check: Value,
}

/// The driver RAM and state the XP4 stock reader path relies on, located from
/// the reader and the driver state.
///
/// The reader calls a staging copy that takes its buffer from driver state
/// `+0x38` and its piece size from `+0x14`, and the initializer stores both.
/// The part identification stores the active NOR part descriptor at `+0x58`,
/// one per manufacturer it recognizes, and the mode setter stores the read
/// mode byte at `+0x5c`. Every routine that writes either word is verified,
/// so the published descriptors are all the driver can select. Mode 0 is the
/// polled path the reader was analyzed for.
fn xp4_stock_query_facts<L: Lookup>(
    locator: &Locator<'_, L>,
    reader_words: &[u32],
    reader_address: u64,
    initializer_address: u64,
    state_address: u64,
) -> Result<Xp4StockQueryFacts> {
    const POINTER: u64 = 0x38;
    const SIZE: u64 = 0x14;
    const PART: u64 = 0x58;
    const MODE: u64 = 0x5c;
    const STATE_BYTES: u64 = 0x60;
    let words_at = |address: u64, count: usize| -> Result<Vec<u32>> {
        Ok(locator
            .index
            .read(locator.firmware, &locator.unit, address, count * 4)
            .map_err(|error| error.to_string())?
            .ok_or("unmapped XP4 stock reader code")?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| u32::from_le_bytes(*bytes))
            .collect())
    };

    // ldr sb, [r3, #0x14], then ldr r0, [r7, #0x38] after mov r7, r3, with
    // r3 the driver state.
    let copies_through_state = |words: &[u32]| {
        pair_is(&words[5..7], 3, state_address)
            && words[7] == 0xe5939014
            && words[8] == 0xe1a07003
            && words[17] == 0xe5970038
    };
    let mut targets = BTreeSet::new();
    for (index, &word) in reader_words.iter().enumerate() {
        if word >> 28 == 0xe && word & 0x0f00_0000 == 0x0b00_0000 {
            targets.insert(arm_branch_target(
                reader_address + (index * 4) as u64,
                word,
            )?);
        }
    }
    let mut copies = vec![];
    for target in targets {
        if words_at(target, 18).is_ok_and(|words| copies_through_state(&words)) {
            copies.push(locator.routine(target)?);
        }
    }
    let copy = one(copies, "XP4 stock reader scratch copy")?;
    // movw/movt r4 to the driver state, then str r0, [r4, #0x14] and
    // str r3, [r4, #0x38].
    let initializer = words_at(initializer_address, 0x40)?;
    let sets_scratch = initializer.windows(2).enumerate().any(|(at, pair)| {
        pair_is(pair, 4, state_address)
            && initializer[at..].contains(&0xe5840014)
            && initializer[at..].contains(&0xe5843038)
    });
    if copy.header.ranges.len() != 1 || !sets_scratch {
        return Err("XP4 stock reader scratch is not set by the flash initializer".into());
    }

    // Store sites of every routine that writes `target`, by routine.
    let writers = |target: u64| -> Result<BTreeMap<u64, BTreeSet<u64>>> {
        let mut writers = BTreeMap::<u64, BTreeSet<u64>>::new();
        for (function_id, reference) in locator
            .index
            .referrers(locator.firmware, Some(&locator.unit), target)
            .map_err(|error| error.to_string())?
        {
            if reference.kind == "WRITE" {
                let function = locator
                    .index
                    .entry(function_id)
                    .map_err(|error| error.to_string())?
                    .ok_or("missing XP4 flash driver state reference")?;
                writers
                    .entry(function.function.key.address)
                    .or_default()
                    .insert(reference.site);
            }
        }
        Ok(writers)
    };

    // Each store of the part word is movw/movt r3 to the word and movw/movt
    // r2 to a mapped descriptor, then str r2, [r3].
    let mut descriptors = BTreeSet::new();
    for site in writers(state_address + PART)?.into_values().flatten() {
        let words = words_at(site.saturating_sub(16), 5)?;
        let descriptor = arm_mov_pair_for(words[2], words[3], 2).unwrap_or(0);
        let mapped = locator
            .index
            .read(locator.firmware, &locator.unit, descriptor, 4)
            .map_err(|error| error.to_string())?
            .is_some();
        if !pair_is(&words[..2], 3, state_address + PART)
            || words[4] != 0xe5832000
            || descriptor == 0
            || !mapped
        {
            return Err("XP4 flash part identification stores an unrecognized value".into());
        }
        descriptors.insert(descriptor);
    }
    if descriptors.is_empty() {
        return Err("XP4 flash part identification is not found".into());
    }

    // The mode setter is movw/movt r3 to the byte, then strb r0, [r3].
    let modes = writers(state_address + MODE)?;
    let [(mode_setter, sites)] = &modes.into_iter().collect::<Vec<_>>()[..] else {
        return Err("XP4 flash read mode is not set by one routine".into());
    };
    let mode = words_at(*mode_setter, 5)?;
    if !pair_is(&mode[2..4], 3, state_address + MODE)
        || mode[4] != 0xe5c30000
        || *sites != BTreeSet::from([mode_setter + 16])
    {
        return Err("XP4 flash read mode setter changed".into());
    }

    Ok(Xp4StockQueryFacts {
        copy,
        scratch: json!({
            "state":{"address":state_address,"size":STATE_BYTES},
            "pointer":state_address + POINTER,
            "size":state_address + SIZE
        }),
        part: json!({"address":state_address + PART,"descriptors":descriptors}),
        mode_check: json!({"name":"flash read mode","address":state_address + MODE,"size":1,"value":0}),
    })
}

fn verify_xp4_packet_reader(
    words: &[u32],
    reader_address: u64,
    state_address: u64,
    transfer_address: u64,
    prepare_address: u64,
    prepare_word: usize,
) -> Result<()> {
    if words.len() != 193
        || words[..8]
            != [
                0xe92d4ff0, 0xe28db020, 0xe24dd01c, 0xe5905000, 0xe5904004, 0xe5906008, 0xe5d0700c,
                0xe5d0a00d,
            ]
        || words[56] != 0xe352033d
        || arm_mov_pair_for(words[26], words[27], 3)? != state_address
        || arm_mov_pair_for(words[28], words[29], 2)? != 0x7766_6555
        || arm_branch_target(reader_address + 0x170, words[92])? != transfer_address
        || arm_branch_target(
            reader_address + (prepare_word * 4) as u64,
            words[prepare_word],
        )? != prepare_address
    {
        return Err("XP4 flash packet, state or transfer path changed".into());
    }

    Ok(())
}

/// Whether `words` is a MOVW/MOVT pair that builds `value` in `register`.
fn pair_is(words: &[u32], register: u32, value: u64) -> bool {
    arm_mov_pair_for(words[0], words[1], register).is_ok_and(|built| built == value)
}

fn arm_mov_pair(low: u32, high: u32) -> Result<u64> {
    arm_mov_pair_for(low, high, 3)
}

fn arm_mov_pair_for(low: u32, high: u32, register: u32) -> Result<u64> {
    let immediate = |word: u32, opcode: u32| -> Result<u16> {
        if word & 0x0ff0_0000 != opcode {
            return Err("XP4 flash address is not built by MOVW/MOVT".into());
        }
        let rd = (word >> 12) & 0xf;
        let imm = (((word >> 16) & 0xf) << 12) | (word & 0xfff);
        if rd != register {
            return Err("XP4 flash address uses another register".into());
        }
        Ok(imm as u16)
    };
    let low = immediate(low, 0x0300_0000)?;
    let high = immediate(high, 0x0340_0000)?;
    Ok(u64::from(low) | (u64::from(high) << 16))
}

fn arm_branch_target(site: u64, word: u32) -> Result<u64> {
    if word & 0x0f00_0000 != 0x0b00_0000 {
        return Err("ARM flash reader call is not BL".into());
    }
    let raw = (word & 0x00ff_ffff) << 2;
    let displacement = ((raw << 6) as i32) >> 6;
    site.checked_add(8)
        .and_then(|pc| pc.checked_add_signed(i64::from(displacement)))
        .ok_or_else(|| "ARM flash call target overflow".into())
}

fn locate_xp4_byte_reader<L: Lookup>(
    index: &L,
    firmware: &str,
    translator: u64,
) -> Result<Routine> {
    let prefix = [0xe92d_4830u32, 0xe28d_b00c, 0xe1a0_5002, 0xe1a0_4001];
    let units = index
        .units(firmware, Some("main"))
        .map_err(|e| e.to_string())?;
    let mut matches = Vec::new();
    for unit in units {
        for region in &unit.regions {
            for (offset, bytes) in region.bytes.windows(16).enumerate().step_by(4) {
                if offset < 16 {
                    continue;
                }
                if bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .ne(prefix)
                {
                    continue;
                }
                let address = region.address + offset as u64 - 16;
                let Ok(routine) = (Locator {
                    index,
                    firmware,
                    unit: "main".into(),
                })
                .routine(address) else {
                    continue;
                };
                if routine.header.ranges.len() != 1
                    || routine.header.ranges[0] != (address, address + 68)
                    || routine.code.len() != 17
                {
                    continue;
                }
                let Some(code) = index
                    .read(firmware, "main", address, 68)
                    .map_err(|e| e.to_string())?
                else {
                    continue;
                };
                let words: Vec<_> = code
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect();
                if words[2] != 0xe150_0003
                    || words[9..13] != [0xe3a0_3001, 0xe1a0_2005, 0xe1a0_1000, 0xe1a0_0004]
                    || words[14..] != [0xe8bd_8830, 0xe3e0_001d, 0xe12f_ff1e]
                    || arm_branch_target(address + 32, words[8]).ok() != Some(translator)
                {
                    continue;
                }
                let Ok(byte_reader) = arm_mov_pair(words[0], words[1]) else {
                    continue;
                };
                if byte_reader.checked_add(1) != Some(0x02fe_0000) {
                    continue;
                }
                let Ok(byte_stock_reader) = arm_branch_target(address + 52, words[13]) else {
                    continue;
                };
                let low_reader = (Locator {
                    index,
                    firmware,
                    unit: "main".into(),
                })
                .routine(byte_stock_reader)?;
                if low_reader.header.ranges.len() != 1
                    || low_reader.header.ranges[0].1 - low_reader.header.ranges[0].0 != 52
                {
                    continue;
                }
                matches.push(routine);
            }
        }
    }
    one(matches, "XP4 byte-offset flash reader")
}

fn firmware_names_flash_read<L: Lookup>(index: &L, firmware: &str) -> Result<bool> {
    Ok(!index
        .find(Some("flash_read"), None, Some(firmware), Some("main"))
        .map_err(|e| e.to_string())?
        .is_empty())
}

/// The helper that maps a flash offset into the 128 MiB read window. A symbol
/// ledger that names `flash_read` need not also name this helper, so an
/// absent name falls back to the unique routine with this shape, or to the one
/// of several that shares the mapped region of `reader`.
fn flash_window_address<L: Lookup>(locator: &Locator<'_, L>, reader: &Routine) -> Result<Routine> {
    locator.named_or_small(
        "flash_window_address",
        0xc,
        |r| {
            r.code.len() == 3
                && r.has("mov", "x1, #0xf0000000")
                && r.has("add", "x0, x0, x1")
                && r.has("ret", "")
        },
        reader,
    )
}

/// Find the reader in a firmware whose symbols are not recovered: a small
/// routine that stores the four request arguments and returns, whose callee
/// is the read request (bounded flash window and the initialized marker
/// `mov w0, #0x6555; movk w0, #0x7766, lsl #16`).
fn unnamed_reader<L: Lookup>(
    locator: &Locator<'_, L>,
    is_reader: impl Fn(&Routine) -> bool,
) -> Result<Routine> {
    let readers = locator.small_routines(0x40, |routine| {
        is_reader(routine)
            && locator
                .calls(routine)
                .unwrap_or_default()
                .iter()
                .any(|request| {
                    request.has("mov", "w0, #0x6555") && request.has("movk", "w0, #0x7766, lsl #16")
                })
    });
    one(readers, "flash_read")
}

/// The loader is the lowest mapped range of the main unit: every later range
/// is a decompressed stream placed above it.
fn loader_address<L: Lookup>(index: &L, firmware: &str) -> Result<u64> {
    index
        .units(firmware, Some("main"))
        .map_err(|e| e.to_string())?
        .iter()
        .flat_map(|unit| unit.layout.address_ranges.iter().map(|range| range.0))
        .min()
        .ok_or_else(|| "mapped loader missing".to_string())
}

/// Match the mapped loader against the decoded linear update image. The origin
/// is supplied by the update container decoder, rather than inferred from a
/// coincidental occurrence of setup bytes in another image.
pub fn image_offsets<L: Lookup>(
    index: &L,
    firmware: &str,
    inverted: &[u8],
    origin: u64,
) -> Result<(u64, u64)> {
    let loader_address = loader_address(index, firmware)?;
    let loader = index
        .read(firmware, "main", loader_address, 128)
        .map_err(|e| e.to_string())?
        .ok_or("mapped loader missing")?;
    let start = usize::try_from(origin).map_err(|_| "update origin overflow")?;
    let image = inverted.get(start..).ok_or("update origin outside file")?;
    if image.get(..16)
        != Some(&[
            255, 255, 255, 255, 0, 0, 0, 0, 170, 170, 170, 170, 85, 85, 85, 85,
        ])
    {
        return Err("signed setup envelope is not present at update origin".into());
    }
    let controls = image
        .windows(loader.len())
        .enumerate()
        .filter_map(|(p, b)| (b == loader && p.is_multiple_of(0x10000)).then_some(p))
        .collect();
    let control = one(controls, "mapped loader comparison control")?;
    if control + 32768 > image.len() {
        return Err("update comparison control is truncated".into());
    }
    Ok((origin, control as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Boundary, Index, Reference, Region, UnitInput, UnitLayout};

    #[test]
    fn mixed_driver_technology_follows_checked_identity() {
        let nor = |jedec_id| {
            Some(InstalledFlash {
                jedec_id,
                technology: FlashTechnology::SerialNorFlash,
            })
        };
        let nand = |jedec_id| {
            Some(InstalledFlash {
                jedec_id,
                technology: FlashTechnology::SerialNandFlash,
            })
        };
        assert!(!selected_nand(true, nor(0x2c5b1b)).unwrap());
        assert!(selected_nand(true, nand(0xefdc21)).unwrap());
        assert!(!selected_nand(false, nor(0x20bb20)).unwrap());
        // The part record, not the identity value, decides the technology.
        assert!(selected_nand(true, nand(0x123456)).unwrap());
        assert!(selected_nand(false, nand(0xefdc21)).is_err());
        assert!(selected_nand(true, None).is_err());
    }

    #[test]
    fn packet_reader_rejects_changed_roles_state_and_calls() {
        // Self-authored instruction fields at a synthetic address. Unchecked
        // words are zero; this tests the verifier, not routine discovery.
        let mut words = vec![0; 193];
        words[..8].copy_from_slice(&[
            0xe92d4ff0, 0xe28db020, 0xe24dd01c, 0xe5905000, 0xe5904004, 0xe5906008, 0xe5d0700c,
            0xe5d0a00d,
        ]);
        words[26] = 0xe3003000; // MOVW r3, #0
        words[27] = 0xe3403002; // MOVT r3, #2
        words[28] = 0xe3062555;
        words[29] = 0xe3472766;
        words[56] = 0xe352033d;
        let branch = |site: u64, target: u64| {
            0xeb000000 | (((target as i64 - site as i64 - 8) / 4) as u32 & 0xffffff)
        };
        words[68] = branch(0x1110, 0x3000);
        words[92] = branch(0x1170, 0x4000);
        let verify =
            |words: &[u32]| verify_xp4_packet_reader(words, 0x1000, 0x20000, 0x4000, 0x3000, 68);
        assert!(verify(&words).is_ok());
        for (offset, value) in [
            (3, 0xe5905004),
            (4, 0xe5904000),
            (7, 0xe5d0a00c),
            (26, 0xe3002000),
            (27, 0xe3403003),
            (28, 0xe3062554),
            (56, 0xe352033c),
            (68, 0xea000000),
            (92, branch(0x1170, 0x4004)),
        ] {
            let mut changed = words.clone();
            changed[offset] = value;
            assert!(verify(&changed).is_err(), "accepted changed word {offset}");
        }
        assert!(verify(&words[..192]).is_err());
        assert!(verify_xp4_packet_reader(&words, 0x1004, 0x20000, 0x4000, 0x3000, 68).is_err());
    }

    #[test]
    fn gfx100s_indexed_reader_rejects_changed_bounds_and_calls() {
        // Self-authored instruction fields at a synthetic address; only the
        // checked words are populated. This tests the decoder, not discovery.
        let branch = |site: u64, target: u64| {
            0xeb000000 | (((target as i64 - site as i64 - 8) / 4) as u32 & 0xffffff)
        };
        let mut words = vec![0; 55];
        words[..4].copy_from_slice(&GFX100S_INDEXED_PREFIX);
        words[4] = 0xe30b_3200; // movw r3, #0xb200
        words[5] = 0xe340_3181; // movt r3, #0x181
        words[6] = 0xe5d3_3000; // ldrb r3, [r3]
        words[7] = 0xe353_0001; // cmp r3, #1
        words[11] = 0xe300_317e; // movw r3, #0x17e
        words[12] = 0xe150_0003; // cmp r0, r3
        words[18] = 0xe358_0802; // cmp r8, #0x20000
        words[20] = 0xe3a0_4802; // mov r4, #0x20000
        words[15] = branch(0x1000 + 15 * 4, GFX100S_TRANSLATOR);
        words[30] = branch(0x1000 + 30 * 4, GFX100S_READER);
        words[43..46].copy_from_slice(&[0xe51b_0038, 0xe24b_d020, 0xe8bd_8ff0]);
        let verify = |words: &[u32], address: u64| verify_gfx100s_indexed_reader(words, address);
        assert!(verify(&words, 0x1000).is_ok());
        for (offset, value) in [
            (0, 0xe92d_4ff1),
            (4, 0xe30b_3201),
            (5, 0xe340_3182),
            (6, 0xe5d3_3001),
            (7, 0xe353_0002),
            (11, 0xe300_317f),
            (12, 0xe150_0004),
            (18, 0xe358_0804),
            (20, 0xe3a0_4804),
            (15, branch(0x1000 + 15 * 4, GFX100S_COPY)),
            (30, branch(0x1000 + 30 * 4, GFX100S_TRANSFER)),
            (43, 0xe51b_0039),
            (45, 0xe8bd_8ff1),
        ] {
            let mut changed = words.clone();
            changed[offset] = value;
            assert!(
                verify(&changed, 0x1000).is_err(),
                "accepted changed indexed word {offset}"
            );
        }
        assert!(verify(&words[..54], 0x1000).is_err());
        assert!(verify(&words, 0x1004).is_err());
    }

    #[test]
    fn gfx100s_packet_reader_rejects_changed_roles_state_and_calls() {
        // Self-authored instruction fields at a synthetic address. Unchecked
        // words are zero; this tests the verifier, not routine discovery.
        let mut words = vec![0; 193];
        words[..8].copy_from_slice(&GFX100S_READER_PREFIX);
        words[26] = 0xe3003cd0; // MOVW r3, #0xcd0
        words[27] = 0xe3403187; // MOVT r3, #0x187
        words[28] = 0xe3062555;
        words[29] = 0xe3472766;
        words[56] = 0xe352033e;
        let branch = |site: u64, target: u64| {
            0xeb000000 | (((target as i64 - site as i64 - 8) / 4) as u32 & 0xffffff)
        };
        words[61] = branch(0x1000 + 61 * 4, GFX100S_CACHE_DISPATCH);
        words[67] = branch(0x1000 + 67 * 4, GFX100S_COPY);
        words[68] = branch(0x1000 + 68 * 4, GFX100S_DESTINATION_CACHE);
        words[92] = branch(0x1000 + 92 * 4, GFX100S_TRANSFER);
        let verify = |words: &[u32], reader: u64| verify_gfx100s_packet_reader(words, reader);
        assert!(verify(&words, 0x1000).is_ok());
        for (offset, value) in [
            (3, 0xe5905004),
            (4, 0xe5904000),
            (7, 0xe5d0a00c),
            (26, 0xe3002000),
            (27, 0xe3403003),
            (28, 0xe3062554),
            (29, 0xe3472765),
            (56, 0xe352033d),
            (61, 0xea000000),
            (67, branch(0x1000 + 67 * 4, GFX100S_DESTINATION_CACHE)),
            (68, branch(0x1000 + 68 * 4, GFX100S_COPY)),
            (92, branch(0x1000 + 92 * 4, GFX100S_COPY)),
        ] {
            let mut changed = words.clone();
            changed[offset] = value;
            assert!(
                verify(&changed, 0x1000).is_err(),
                "accepted changed word {offset}"
            );
        }
        assert!(verify(&words[..192], 0x1000).is_err());
        assert!(verify(&words, 0x1004).is_err());
    }

    #[test]
    fn gfx100s_part_and_mode_stores_are_decoded() {
        // Self-authored movw/movt words. This tests the decoders, not discovery.
        let pair = |register: u32, value: u64| {
            [
                0xe300_0000
                    | (((value as u32 >> 12) & 0xf) << 16)
                    | (register << 12)
                    | (value as u32 & 0xfff),
                0xe340_0000
                    | (((value as u32 >> 28) & 0xf) << 16)
                    | (register << 12)
                    | ((value as u32 >> 16) & 0xfff),
            ]
        };
        let mut store = [0u32; 5];
        store[..2].copy_from_slice(&pair(3, GFX100S_STATE + 0x58));
        store[2..4].copy_from_slice(&pair(2, 0x0181_1e40));
        store[4] = 0xe583_2000; // str r2, [r3]
        assert_eq!(gfx100s_part_store(&store).unwrap(), 0x0181_1e40);
        let mut other_word = store;
        other_word[..2].copy_from_slice(&pair(3, GFX100S_STATE + 0x5c));
        assert!(gfx100s_part_store(&other_word).is_err());
        let mut other_register = store;
        other_register[2..4].copy_from_slice(&pair(4, 0x0181_1e40));
        assert!(gfx100s_part_store(&other_register).is_err());
        let mut byte_store = store;
        byte_store[4] = 0xe5c3_2000; // strb r2, [r3]
        assert!(gfx100s_part_store(&byte_store).is_err());
        assert!(gfx100s_part_store(&store[..4]).is_err());

        let mut mode = [0u32; 5];
        mode[..2].copy_from_slice(&[0xe52d_b004, 0xe28d_b000]);
        mode[2..4].copy_from_slice(&pair(3, GFX100S_STATE + 0x5c));
        mode[4] = 0xe5c3_0000; // strb r0, [r3]
        assert!(gfx100s_mode_store(&mode).is_ok());
        let mut part_word = mode;
        part_word[2..4].copy_from_slice(&pair(3, GFX100S_STATE + 0x58));
        assert!(gfx100s_mode_store(&part_word).is_err());
        let mut word_store = mode;
        word_store[4] = 0xe583_0000; // str r0, [r3]
        assert!(gfx100s_mode_store(&word_store).is_err());
        assert!(gfx100s_mode_store(&mode[..4]).is_err());

        // The pinned sites can publish exactly the three mapped descriptor
        // records, and every site is word-aligned.
        let descriptors: BTreeSet<u64> = GFX100S_PART_STORES
            .iter()
            .map(|&(_, descriptor)| descriptor)
            .collect();
        assert_eq!(
            descriptors,
            BTreeSet::from([0x0181_1e40, 0x0181_1fe4, 0x0181_2188])
        );
        assert!(GFX100S_PART_STORES.iter().all(|&(site, _)| site % 4 == 0));
        assert_eq!(GFX100S_MODE_SETTER % 4, 0);
    }

    #[test]
    fn gfx100s_route_uses_its_own_origin_before_reading() {
        let index = Index::new();
        let error = xp4_flash(&index, "gfx100s-213", 0x275).unwrap_err();
        assert!(error.contains("GFX100S 2.13"), "{error}");
        let error = xp4_flash(&index, "gfx100s-213", 0x274).unwrap_err();
        assert!(error.contains("expected one indexed routine"), "{error}");
    }

    fn candidates(second: u32) -> Index {
        routines(second, &["candidate"])
    }
    fn routines(second: u32, names: &[&str]) -> Index {
        let mut index = Index::new();
        // Two self-authored MOV-immediate/RET routines with the same nominated
        // name. Only decoded semantics, not the name count, selects a result.
        let words = [
            0xd2800000u32 | (1 << 5),
            0xd65f03c0,
            0xd2800000 | (second << 5),
            0xd65f03c0,
        ];
        index
            .add_unit(
                UnitInput {
                    layout: UnitLayout {
                        firmware: "test".into(),
                        unit: "main".into(),
                        architecture: Architecture::Aarch64,
                        address_ranges: vec![(0x1000, 0x2000)],
                        address_aliases: vec![],
                    },
                    functions: [0x1000, 0x1008]
                        .into_iter()
                        .map(|address| Boundary {
                            address,
                            ranges: vec![(address, address + 8)],
                            names: names.iter().map(|name| (*name).into()).collect(),
                            annotations: vec![],
                            references: vec![],
                        })
                        .collect(),
                },
                vec![Region {
                    address: 0x1000,
                    bytes: words.iter().flat_map(|word| word.to_le_bytes()).collect(),
                }],
            )
            .unwrap();
        index
    }
    fn code(lines: &[(&str, &str)]) -> Vec<Instruction> {
        lines
            .iter()
            .map(|(m, o)| Instruction {
                mnemonic: (*m).into(),
                operands: (*o).into(),
            })
            .collect()
    }

    #[test]
    fn dma_shapes_are_distinguished_by_frame_stores() {
        let direct = code(&[
            ("mov", "w0, #0x11"),
            ("str", "w0, [sp, #0x78]"),
            ("ret", ""),
        ]);
        assert_eq!(DmaShape::of(&direct), Some(DmaShape::DirectPoll));
        let queued = [
            ("mov", "w0, #0x11"),
            ("str", "x19, [sp, #0x78]"),
            ("str", "x20, [sp, #0x80]"),
            ("str", "w23, [sp, #0x88]"),
            ("mov", "w0, #1"),
            ("str", "w0, [sp, #0x70]"),
            ("mov", "w0, #0x400"),
        ];
        assert_eq!(DmaShape::of(&code(&queued)), Some(DmaShape::QueuedCommand));
        assert_eq!(DmaShape::DirectPoll.range_name(), "flash DMA read");
        assert!(
            DmaShape::QueuedCommand
                .range_name()
                .contains("not live-verified")
        );
        // Every queued-frame instruction is required, and the controller id.
        for skip in 0..queued.len() {
            let mut partial = queued.to_vec();
            partial.remove(skip);
            let expected = matches!(skip, 4).then_some(DmaShape::QueuedCommand);
            assert_eq!(DmaShape::of(&code(&partial)), expected, "without {skip}");
        }
        assert_eq!(DmaShape::of(&code(&[("str", "x19, [sp, #0x78]")])), None);
    }

    #[test]
    fn nor_names_and_geometry_come_from_the_table_row() {
        assert_eq!(nor_part_name(0x2c5b1b), Some("Micron MT35XU01GBBA"));
        assert_eq!(nor_part_name(0x20bb20), Some("Micron MT25QU512ABB"));
        assert_eq!(nor_part_name(0x2c5b1a), None);
        assert_eq!(nor_part_name(0xc2352a), None);
        let mut record = vec![0u8; 0x2c];
        record[0x20..0x24].copy_from_slice(&0x10000u32.to_le_bytes());
        record[0x24..0x28].copy_from_slice(&0x1000u32.to_le_bytes());
        record[0x28..0x2c].copy_from_slice(&0x100u32.to_le_bytes());
        assert!(nor_geometry_matches(&record, 0x10000, 0x1000, 0x100));
        assert!(!nor_geometry_matches(&record, 0x20000, 0x1000, 0x100));
        assert!(!nor_geometry_matches(&record, 0x10000, 0x2000, 0x100));
        assert!(!nor_geometry_matches(&record, 0x10000, 0x1000, 0x200));
        assert!(!nor_geometry_matches(
            &record[..0x28],
            0x10000,
            0x1000,
            0x100
        ));
    }

    #[test]
    fn an_absent_name_falls_back_to_the_shape_but_a_wrong_nomination_does_not() {
        // No function carries the name: the unique accepted shape is used.
        let index = routines(2, &[]);
        let locator = Locator {
            index: &index,
            firmware: "test",
            unit: "main".into(),
        };
        let reader = locator.routine(0x1000).unwrap();
        let routine = locator
            .named_or_small("selector", 8, |r| r.has("mov", "x0, #2"), &reader)
            .unwrap();
        assert_eq!(routine.header.key.address, 0x1008);
        // Two accepted shapes stay ambiguous.
        let index = routines(1, &[]);
        let locator = Locator {
            index: &index,
            firmware: "test",
            unit: "main".into(),
        };
        let reader = locator.routine(0x1000).unwrap();
        assert!(
            locator
                .named_or_small("selector", 8, |r| r.has("mov", "x0, #1"), &reader)
                .is_err()
        );
        // A nomination that fails verification is not replaced by a shape search.
        let index = routines(2, &["selector"]);
        let locator = Locator {
            index: &index,
            firmware: "test",
            unit: "main".into(),
        };
        let reader = locator.routine(0x1000).unwrap();
        assert!(
            locator
                .named_or_small("selector", 8, |r| r.has("mov", "x0, #3"), &reader)
                .is_err()
        );
    }

    /// One unit with a mapped region per entry of `programs`, 0x2000 apart from 0x1000, each
    /// holding the given self-authored words. `functions` are (offset, size) in every region and
    /// `ranges` the unit's pointer windows.
    fn programs(programs: &[&[u32]], functions: &[(u64, u64)], ranges: Vec<(u64, u64)>) -> Index {
        let mut index = Index::new();
        let bases = (0..programs.len() as u64).map(|n| 0x1000 + n * 0x2000);
        index
            .add_unit(
                UnitInput {
                    layout: UnitLayout {
                        firmware: "test".into(),
                        unit: "main".into(),
                        architecture: Architecture::Aarch64,
                        address_ranges: ranges,
                        address_aliases: vec![],
                    },
                    functions: bases
                        .clone()
                        .flat_map(|base| functions.iter().map(move |(at, size)| (base + at, *size)))
                        .map(|(address, size)| Boundary {
                            address,
                            ranges: vec![(address, address + size)],
                            names: vec![],
                            annotations: vec![],
                            references: vec![],
                        })
                        .collect(),
                },
                bases
                    .zip(programs)
                    .map(|(address, words)| Region {
                        address,
                        bytes: words.iter().flat_map(|word| word.to_le_bytes()).collect(),
                    })
                    .collect(),
            )
            .unwrap();
        index
    }
    /// MOVZ x0, #first; RET and MOVZ x0, #second; RET: two routines of 8 bytes.
    fn pair(first: u32, second: u32) -> [u32; 4] {
        [
            0xd2800000 | (first << 5),
            0xd65f03c0,
            0xd2800000 | (second << 5),
            0xd65f03c0,
        ]
    }
    const PAIR: &[(u64, u64)] = &[(0, 8), (8, 8)];
    fn locator(index: &Index) -> Locator<'_, Index> {
        Locator {
            index,
            firmware: "test",
            unit: "main".into(),
        }
    }

    #[test]
    fn of_two_copies_of_a_driver_the_one_in_the_readers_region_is_used() {
        // The same two routines in two mapped regions, as an update that holds one driver in
        // two programs. The reader is the first routine of a region, the wanted routine the
        // second. Pointer windows do not enter into it: the mapped regions decide.
        for ranges in [
            vec![(0x1000, 0x4000)],
            vec![(0x1000, 0x2000), (0x3000, 0x4000)],
            vec![],
        ] {
            let index = programs(&[&pair(1, 2), &pair(1, 2)], PAIR, ranges);
            let locator = locator(&index);
            // The reader's region decides, whichever of the two lies higher.
            for (reader, selected) in [(0x3000, 0x3008), (0x1000, 0x1008)] {
                let reader = locator.routine(reader).unwrap();
                let routine = locator
                    .named_or_small("selector", 8, |r| r.has("mov", "x0, #2"), &reader)
                    .unwrap();
                assert_eq!(routine.header.key.address, selected);
            }
        }
        // The window helper search takes the same reader: MOVZ x1, #0xf000, lsl #16;
        // ADD x0, x0, x1; RET after a RET that stands for the reader.
        let helper = [0xd65f03c0u32, 0xd2be0001, 0x8b010000, 0xd65f03c0];
        let index = programs(&[&helper, &helper], &[(0, 4), (4, 12)], vec![]);
        let locator = locator(&index);
        for reader in [0x1000, 0x3000] {
            let window = flash_window_address(&locator, &locator.routine(reader).unwrap()).unwrap();
            assert_eq!(window.header.key.address, reader + 4);
        }
    }

    #[test]
    fn several_shapes_refuse_unless_exactly_one_shares_the_readers_region() {
        let wanted = |r: &Routine| r.has("mov", "x0, #2");
        let refused = |result: Result<Routine>, count: usize| {
            assert_eq!(
                result.err().unwrap(),
                format!("selector: {count} verified candidates")
            );
        };
        // Two candidates in the reader's own region, whatever the other region holds.
        let index = programs(&[&pair(2, 2), &pair(1, 2)], PAIR, vec![]);
        let reader = locator(&index).routine(0x1000).unwrap();
        refused(
            locator(&index).named_or_small("selector", 8, wanted, &reader),
            3,
        );
        // No candidate in the reader's region: two regions hold one each and the reader lies
        // in a third, the lowest. The highest candidate is not taken.
        let index = programs(&[&pair(1, 3), &pair(1, 2), &pair(1, 2)], PAIR, vec![]);
        let reader = locator(&index).routine(0x1000).unwrap();
        refused(
            locator(&index).named_or_small("selector", 8, wanted, &reader),
            2,
        );
        // A reader that no mapped region holds selects nothing.
        let index = programs(&[&pair(1, 2), &pair(1, 2)], PAIR, vec![(0x1000, 0xa000)]);
        let mut reader = locator(&index).routine(0x3000).unwrap();
        reader.header.key.address = 0x9000;
        refused(
            locator(&index).named_or_small("selector", 8, wanted, &reader),
            2,
        );
    }

    #[test]
    fn a_reader_found_by_shape_in_two_programs_refuses() {
        // BL to the next routine; RET, then a read request that only loads the initialized
        // marker: MOVZ w0, #0x6555; MOVK w0, #0x7766, lsl #16; RET.
        let driver = [
            0x94000002u32,
            0xd65f03c0,
            0x528caaa0,
            0x72aeecc0,
            0xd65f03c0,
        ];
        let functions = [(0, 8), (8, 12)];
        let is_reader = |r: &Routine| r.code.len() == 2 && r.has("ret", "");
        let index = programs(&[&driver], &functions, vec![]);
        let reader = unnamed_reader(&locator(&index), is_reader).unwrap();
        assert_eq!(reader.header.key.address, 0x1000);
        // Nothing located yet tells two copies apart, so neither is taken.
        let index = programs(&[&driver, &driver], &functions, vec![]);
        assert_eq!(
            unnamed_reader(&locator(&index), is_reader).err().unwrap(),
            "flash_read: 2 verified candidates"
        );
    }

    #[test]
    fn a_named_reader_does_not_require_a_named_window_helper() {
        // Self-authored words: a RET named flash_read at 0x1000 and an
        // unnamed MOVZ x1, #0xf000, lsl #16; ADD x0, x0, x1; RET at 0x1010.
        let words = [0xd65f03c0u32, 0, 0, 0, 0xd2be0001, 0x8b010000, 0xd65f03c0];
        let function = |address: u64, size: u64, names: &[&str]| Boundary {
            address,
            ranges: vec![(address, address + size)],
            names: names.iter().map(|name| (*name).into()).collect(),
            annotations: vec![],
            references: vec![],
        };
        let index = |window_names: &[&str]| {
            let mut index = Index::new();
            index
                .add_unit(
                    UnitInput {
                        layout: UnitLayout {
                            firmware: "test".into(),
                            unit: "main".into(),
                            architecture: Architecture::Aarch64,
                            address_ranges: vec![(0x1000, 0x2000)],
                            address_aliases: vec![],
                        },
                        functions: vec![
                            function(0x1000, 4, &["flash_read"]),
                            function(0x1010, 12, window_names),
                        ],
                    },
                    vec![Region {
                        address: 0x1000,
                        bytes: words.iter().flat_map(|word| word.to_le_bytes()).collect(),
                    }],
                )
                .unwrap();
            index
        };
        for window_names in [&[][..], &["flash_window_address"][..]] {
            let index = index(window_names);
            assert!(firmware_names_flash_read(&index, "test").unwrap());
            let locator = Locator {
                index: &index,
                firmware: "test",
                unit: "main".into(),
            };
            let reader = locator.routine(0x1000).unwrap();
            let window = flash_window_address(&locator, &reader).unwrap();
            assert_eq!(window.header.key.address, 0x1010, "names {window_names:?}");
        }
    }

    #[test]
    fn nominations_are_verified_before_ambiguity_is_decided() {
        let index = candidates(2);
        let locator = Locator {
            index: &index,
            firmware: "test",
            unit: "main".into(),
        };
        let routine = locator
            .named("candidate", |r| r.has("mov", "x0, #1"))
            .unwrap();
        assert_eq!(routine.header.key.address, 0x1000);
        assert!(
            locator
                .named("candidate", |r| r.has("mov", "x0, #3"))
                .is_err()
        );
        let index = candidates(1);
        let locator = Locator {
            index: &index,
            firmware: "test",
            unit: "main".into(),
        };
        assert!(
            locator
                .named("candidate", |r| r.has("mov", "x0, #1"))
                .is_err()
        );
    }

    /// A self-authored A32 driver: a staging copy and a decoy called by the
    /// reader, the scratch stores of the initializer, a part identification
    /// with two descriptor stores and a mode setter. `part_stores` and
    /// `mode_writers` replace those routines' words and write references.
    fn stock_driver(part_stores: &[(u32, u32)], mode_writers: &[u64]) -> Index {
        const STATE: u32 = 0x2000;
        let movw = |rd: u32, value: u32| {
            0xe300_0000 | ((value & 0xf000) << 4) | (rd << 12) | (value & 0xfff)
        };
        let movt = |rd: u32, value: u32| movw(rd, value >> 16) | 0x0040_0000;
        let mut words = vec![0xe1a0_0000u32; 0x500];
        let at = |address: u64| ((address - 0x1000) / 4) as usize;
        let copy = at(0x1400);
        words[copy + 5] = movw(3, STATE);
        words[copy + 6] = movt(3, STATE);
        words[copy + 7] = 0xe593_9014;
        words[copy + 8] = 0xe1a0_7003;
        words[copy + 17] = 0xe597_0038;
        let init = at(0x1800);
        words[init + 26] = movw(4, STATE);
        words[init + 27] = movt(4, STATE);
        words[init + 39] = 0xe584_0014;
        words[init + 44] = 0xe584_3038;
        let mut part_sites = vec![];
        for (n, &(descriptor, store)) in part_stores.iter().enumerate() {
            let site = at(0x1a00) + n * 5;
            words[site..site + 5].copy_from_slice(&[
                movw(3, STATE + 0x58),
                movt(3, STATE + 0x58),
                movw(2, descriptor),
                movt(2, descriptor),
                store,
            ]);
            part_sites.push(0x1a10 + n as u64 * 20);
        }
        for &setter in mode_writers {
            let site = at(setter);
            words[site + 2] = movw(3, STATE + 0x5c);
            words[site + 3] = movt(3, STATE + 0x5c);
            words[site + 4] = 0xe5c3_0000;
        }
        let write = |site: u64, target: u32| Reference {
            site,
            target: u64::from(target),
            kind: "WRITE".into(),
            text: None,
        };
        let function = |address: u64, size: u64, references: Vec<Reference>| Boundary {
            address,
            ranges: vec![(address, address + size)],
            names: vec![],
            annotations: vec![],
            references,
        };
        let mut functions = vec![
            function(0x1400, 0x48, vec![]),
            function(0x1600, 0x48, vec![]),
            function(
                0x1a00,
                0x80,
                part_sites
                    .iter()
                    .map(|&site| write(site, STATE + 0x58))
                    .collect(),
            ),
        ];
        functions.extend(
            mode_writers
                .iter()
                .map(|&setter| function(setter, 0x20, vec![write(setter + 16, STATE + 0x5c)])),
        );
        let mut index = Index::new();
        index
            .add_unit(
                UnitInput {
                    layout: UnitLayout {
                        firmware: "test".into(),
                        unit: "main".into(),
                        architecture: Architecture::Arm32,
                        address_ranges: vec![(0x1000, 0x2400)],
                        address_aliases: vec![],
                    },
                    functions,
                },
                vec![Region {
                    address: 0x1000,
                    bytes: words.iter().flat_map(|word| word.to_le_bytes()).collect(),
                }],
            )
            .unwrap();
        index
    }

    #[test]
    fn stock_query_facts_come_from_the_driver_code() {
        let branch = |site: u64, target: u64| {
            0xeb00_0000 | (((target as i64 - site as i64 - 8) / 4) as u32 & 0xff_ffff)
        };
        let reader = [0, 0, 0, branch(0x100c, 0x1400), 0, branch(0x1014, 0x1600)];
        let facts = |index: &Index| {
            let locator = Locator {
                index,
                firmware: "test",
                unit: "main".into(),
            };
            xp4_stock_query_facts(&locator, &reader, 0x1000, 0x1800, 0x2000)
        };
        const STORE: u32 = 0xe583_2000;
        let found = facts(&stock_driver(
            &[(0x2200, STORE), (0x2100, STORE), (0x2200, STORE)],
            &[0x1c00],
        ))
        .unwrap();
        assert_eq!(found.copy.header.key.address, 0x1400);
        assert_eq!(
            found.part,
            json!({"address":0x2058,"descriptors":[0x2100,0x2200]})
        );
        assert_eq!(found.scratch["pointer"], 0x2038);
        assert_eq!(found.mode_check["address"], 0x205c);

        // A store of another register, an unmapped descriptor, no
        // identification, or a second mode setter refuses.
        for (stores, setters) in [
            (&[(0x2100, STORE), (0x2200, 0xe583_1000)][..], &[0x1c00][..]),
            (&[(0x2100, STORE), (0x9000, STORE)], &[0x1c00]),
            (&[], &[0x1c00]),
            (&[(0x2100, STORE)], &[0x1c00, 0x1d00]),
            (&[(0x2100, STORE)], &[]),
        ] {
            assert!(facts(&stock_driver(stores, setters)).is_err());
        }
    }
}
