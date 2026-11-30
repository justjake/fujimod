//! Optional, located card access. A missing document means unavailable.
use fujimod_catalog_bulk::CodeCheck;
use serde::{Deserialize, Serialize};

pub const SCHEMA_URI: &str = "https://fujimod.com/schemas/card-files.generated.schema.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(missing_as_null)
)]
#[serde(deny_unknown_fields)]
pub struct FirmwareCard {
    #[serde(rename = "$schema")]
    pub schema_uri: String,
    pub schema: u32,
    pub firmware_id: String,
    pub product: String,
    pub internal_version: String,
    pub code_checks: Vec<CodeCheck>,
    pub mechanism: Mechanism,
    /// Optional owned service used when the stock interface cannot implement
    /// the complete file namespace. The client supplies its compiled helper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<QueryService>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify)
)]
#[serde(deny_unknown_fields)]
pub struct QueryService {
    pub allocate: u32,
    pub release: u32,
    pub configuration_pointer: u32,
    pub cache_clean: u32,
    pub instruction_invalidate: u32,
    pub barrier: u32,
    pub instruction_barrier: u32,
    pub worker_slots: u32,
    /// Stock file, dispatch, and cursor entrypoints in the helper ABI's order.
    pub functions: Vec<u32>,
    pub checks: Vec<CodeCheck>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify)
)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mechanism {
    /// An installed file service, discovered by its FIL1 descriptor. The
    /// descriptor, pointers and build identity are checked on every operation.
    Mailbox {
        search_address: u32,
        search_bytes: u32,
        address_alias: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        build: Option<u32>,
    },
    /// Existing asynchronous file SDK, invoked through a stock dispatcher.
    StockSdk(Box<StockSdk>),
    /// X-Processor Pro storage path, catalogued as driver-table routine and
    /// cell addresses. The calls are recorded but not executed here.
    DriverTable(Box<DriverTable>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify)
)]
#[serde(deny_unknown_fields)]
pub struct DriverTable {
    /// Selects a drive from the path's drive letter through `drive_map` and
    /// calls the driver object found in `driver_table`.
    pub open: u32,
    /// Maps a path's drive letter to the storage unit behind it.
    pub drive_select: u32,
    /// Cell holding the drive-letter map consulted during selection.
    pub drive_map: u32,
    /// Table of driver-object pointers the entry points look up by slot.
    pub driver_table: u32,
    /// Cell holding the driver context passed to the table calls.
    pub context_slot: u32,
    /// Byte cell holding the media code handed over with each queued packet.
    pub media_queue: u32,
    /// Reports whether media for the selected drive is present and ready.
    pub media_ready: u32,
    /// Copies a caller record into a `packet_bytes`-sized stack frame and
    /// hands it to `queue_send` together with the byte at `media_queue`.
    pub request_packet: u32,
    /// Enqueues a prepared packet for the selected driver object.
    pub queue_send: u32,
    /// Alias bit applied to storage addresses, as in the mailbox reservation.
    pub address_alias: u32,
    /// Size in bytes of the stack frame holding the copied request packet.
    pub packet_bytes: u32,
    /// Handle-checked entry points that look a driver object up in
    /// `driver_table` and call the function pointer at `slot`.
    pub windows: Vec<DriverWindow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify)
)]
#[serde(deny_unknown_fields)]
pub struct DriverWindow {
    /// Entry point reached only after its handle check succeeds.
    pub address: u32,
    /// Byte offset of the function pointer the entry point calls.
    pub slot: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify)
)]
#[serde(deny_unknown_fields)]
pub struct StockSdk {
    pub callback_table_pointer: u32,
    pub callback_offset: u32,
    pub stock_callback: u32,
    pub table_bytes: u32,
    pub table_sha256: String,
    pub query_output: u32,
    /// Optional checked E1 source pair. Each read borrows and restores it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bulk_source: Option<u32>,
    pub dispatcher: u32,
    pub request: u32,
    pub completion: u32,
    pub status: u32,
    pub value: u32,
    pub error: u32,
    pub pool_id: u32,
    pub pool_begin: u32,
    pub pool_bytes: u32,
    pub allocate: u32,
    pub release: u32,
    pub cache: u32,
    pub sdk_table_cell: u32,
    pub sdk_table: u32,
    pub drive_map: u32,
    pub ui_address: u32,
    pub normal_ui: u32,
    pub open: u32,
    pub read: u32,
    pub write: u32,
    pub close: u32,
    pub seek: u32,
    pub unlink: u32,
    /// The SDK request sender takes a persistent command descriptor in RAM.
    pub send: u32,
    pub list_first_code: u16,
    pub list_next_code: u16,
    pub directory_first_code: u16,
    pub directory_next_code: u16,
    pub receiver_cell: u32,
    pub directory_context_bytes: u32,
    pub directory_attribute_offset: u32,
    pub directory_size_offset: u32,
    /// Width of the checked SDK size field, independent of adjacent metadata.
    pub directory_size_bytes: u32,
    pub chunk_bytes: u32,
    pub end_of_directory_status: u32,
}

impl FirmwareCard {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_uri != SCHEMA_URI
            || self.schema != 1
            || self.firmware_id.is_empty()
            || self.product.trim().is_empty()
            || self.internal_version.is_empty()
        {
            return Err("Invalid card capability identity".into());
        }
        for c in &self.code_checks {
            if c.size == 0
                || c.address
                    .checked_add(c.size)
                    .is_none_or(|end| end > 1u64 << 32)
                || c.sha256.len() != 64
                || !c.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid card code check".into());
            }
        }
        if let Some(service) = &self.service {
            if service.checks.iter().any(|c| {
                c.size == 0
                    || c.address
                        .checked_add(c.size)
                        .is_none_or(|end| end > 1u64 << 32)
                    || c.sha256.len() != 64
                    || !c.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            }) {
                return Err("Invalid owned file-service code check".into());
            }
            if !matches!(
                self.mechanism,
                Mechanism::Mailbox {
                    address_alias: 0x40000000,
                    ..
                }
            ) || service.functions.len() != 20
                || service.functions.iter().any(|n| *n == 0 || n % 4 != 0)
                || service.configuration_pointer == 0
                || service.configuration_pointer % 4 != 0
                || service.worker_slots == 0
                || service.worker_slots % 4 != 0
            {
                return Err("Invalid owned file-service contract".into());
            }
            for address in [
                service.allocate,
                service.release,
                service.cache_clean,
                service.instruction_invalidate,
                service.barrier,
                service.instruction_barrier,
            ]
            .into_iter()
            .chain(
                service
                    .functions
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(|(i, _)| *i != 15)
                    .map(|(_, a)| a),
            ) {
                if address == 0
                    || address % 4 != 0
                    || !service.checks.iter().any(|c| {
                        c.size > 0
                            && u64::from(address) >= c.address
                            && u64::from(address) < c.address + c.size
                            && c.sha256.len() == 64
                            && c.sha256.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                {
                    return Err("Unpinned owned file-service primitive".into());
                }
            }
        }
        match &self.mechanism {
            Mechanism::Mailbox {
                search_address,
                search_bytes,
                address_alias,
                ..
            } => {
                if search_address % 32 != 0
                    || *search_bytes < 64
                    || *search_bytes > 16 * 1024 * 1024
                    || *address_alias != 0 && !address_alias.is_power_of_two()
                    || search_address & address_alias != 0
                    || u64::from(*search_address | *address_alias) + u64::from(*search_bytes)
                        > 1u64 << 32
                {
                    return Err("Invalid file-service reservation".into());
                }
            }
            Mechanism::StockSdk(p) => {
                if p.bulk_source
                    .is_some_and(|source| source != p.query_output || p.chunk_bytes % 32 != 0)
                {
                    return Err(
                        "E1 card source does not match the checked query output pair".into(),
                    );
                }
                let capacity = u64::from(p.chunk_bytes) + 544;
                if p.chunk_bytes == 0
                    || p.chunk_bytes > 1024 * 1024
                    || u64::from(p.pool_bytes) < capacity
                    || u64::from(p.pool_begin) + u64::from(p.pool_bytes) > u64::from(u32::MAX)
                    || p.table_bytes < 4
                    || p.table_bytes > 4096
                    || u64::from(p.callback_offset) + 4 > u64::from(p.table_bytes)
                    || p.directory_context_bytes < 48
                    || p.directory_context_bytes > 256
                    || p.directory_attribute_offset >= p.directory_context_bytes
                    || !matches!(p.directory_size_bytes, 4 | 8)
                    || u64::from(p.directory_size_offset) + u64::from(p.directory_size_bytes)
                        > u64::from(p.directory_context_bytes)
                {
                    return Err("Invalid stock card SDK geometry".into());
                }
                let ranges = [
                    (p.request, 36u64),
                    (p.query_output, 8),
                    (p.status, 4),
                    (p.value, 4),
                    (p.error, 4),
                ];
                for (i, &(a, n)) in ranges.iter().enumerate() {
                    if a % 4 != 0 || u64::from(a) + n > 1u64 << 32 {
                        return Err("Invalid stock card RAM range".into());
                    }
                    for &(b, m) in &ranges[i + 1..] {
                        if u64::from(a) < u64::from(b) + m && u64::from(b) < u64::from(a) + n {
                            return Err("Stock card RAM ranges overlap".into());
                        }
                    }
                    if u64::from(a) < u64::from(p.pool_begin) + u64::from(p.pool_bytes)
                        && u64::from(p.pool_begin) < u64::from(a) + n
                    {
                        return Err("Stock card control range overlaps its pool".into());
                    }
                }
            }
            Mechanism::DriverTable(p) => {
                if p.address_alias != 0 && !p.address_alias.is_power_of_two() {
                    return Err("Invalid driver-table card reservation".into());
                }
                if p.packet_bytes < 8 || p.packet_bytes > 4096 || p.packet_bytes % 4 != 0 {
                    return Err("Invalid driver-table card packet size".into());
                }
                for a in [
                    p.open,
                    p.drive_select,
                    p.drive_map,
                    p.driver_table,
                    p.context_slot,
                    p.media_queue,
                    p.media_ready,
                    p.request_packet,
                    p.queue_send,
                ] {
                    if a == 0 || a % 4 != 0 {
                        return Err("Invalid driver-table card routine".into());
                    }
                }
                let entry_points = [
                    p.open,
                    p.request_packet,
                    p.queue_send,
                    p.media_ready,
                    p.drive_select,
                ];
                for (i, a) in entry_points.into_iter().enumerate() {
                    for &b in &entry_points[i + 1..] {
                        if a == b {
                            return Err("Driver-table card routines overlap".into());
                        }
                    }
                }
                if p.windows.is_empty() || p.windows.len() > 32 {
                    return Err("Invalid driver-table card window set".into());
                }
                for w in &p.windows {
                    if w.address == 0
                        || w.address % 4 != 0
                        || w.slot == 0
                        || w.slot % 4 != 0
                        || w.slot >= 0x1000
                    {
                        return Err("Invalid driver-table card window".into());
                    }
                }
            }
        }
        Ok(())
    }
}
