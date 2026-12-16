//! An owned helper allocation, independent of the lifetime of any USB session.
//! Every callback borrow restores the stock slot before returning.
use fujimod_catalog_bulk::{BulkSource, FirmwareBulk};
use fujimod_catalog_card::{FirmwareCard, Mechanism, QueryService};
use fujimod_usb::{
    Error, Result,
    ff80::{
        Session, SessionState,
        commands::{
            diagnostic::DiagnosticTag,
            memory::{Address, DebugMemoryLimits, MemoryRange},
        },
    },
    operations::{
        borrowed::BorrowedQueries,
        card::QueryTrigger,
        checks::{Sha256Check, sha256_bytes, verify_sha256},
        memory,
    },
};
use std::num::NonZeroU32;

const CALL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/call.bin"));
const IMAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/card.bin"));
const SHARED: u32 = 0x2000;
const BUFFER: u32 = 0x3000;
const CAPACITY: u32 = 8 << 20;
const ALIAS: u32 = 0x40000000;
/// A failure followed by a failed cleanup step: report both, the first one
/// first, so the cleanup error never hides why the operation failed.
pub(crate) fn then_failed(failure: Error, cleanup: &str, error: Error) -> Error {
    let text = |error: Error| match error {
        Error::Card(message) => message,
        error => error.to_string(),
    };
    Error::Card(format!(
        "{}; {cleanup} then failed: {}",
        text(failure),
        text(error)
    ))
}
fn require(ok: bool, message: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::Card(message.into()))
    }
}
fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|n| n.to_le_bytes()).collect()
}
fn word(raw: &[u8]) -> u32 {
    u32::from_le_bytes(raw[..4].try_into().unwrap())
}
async fn read(
    session: &mut Session,
    limits: DebugMemoryLimits,
    address: u32,
    size: u32,
) -> Result<Vec<u8>> {
    memory::read_range(
        session,
        MemoryRange::new(
            Address(address),
            NonZeroU32::new(size).ok_or(Error::InvalidLength)?,
        )?,
        limits,
    )
    .await
}
/// Write without a readback, for bytes a later read of their uncached alias
/// verifies after the cache synchronization that publishes them.
async fn put(
    session: &mut Session,
    limits: DebugMemoryLimits,
    address: u32,
    raw: &[u8],
) -> Result<()> {
    memory::write_range(session, Address(address), raw, limits).await
}
async fn write(
    session: &mut Session,
    limits: DebugMemoryLimits,
    address: u32,
    raw: &[u8],
) -> Result<()> {
    put(session, limits, address, raw).await?;
    require(
        read(session, limits, address, raw.len() as u32).await? == raw,
        "Owned service write readback differs",
    )
}
/// The stock routine that holds the call stub: its checked bytes, read
/// through both aliases, and the stub's address. The stub needs no data that
/// stock reads or saves; the routine runs only through the callback slot that
/// every stub call borrows.
async fn bootstrap(
    session: &mut Session,
    limits: DebugMemoryLimits,
    bulk: Option<&FirmwareBulk>,
    facts: &QueryService,
) -> Result<(u32, Vec<u8>)> {
    let check = &facts.bootstrap;
    let address = u32::try_from(check.address).map_err(|_| Error::AddressOverflow)?;
    let size = u32::try_from(check.size).map_err(|_| Error::InvalidLength)?;
    require(
        address & ALIAS == 0 && size >= 32,
        "Invalid bootstrap routine",
    )?;
    if let Some(bulk) = bulk {
        require(
            bulk.window.address <= u64::from(address | ALIAS)
                && u64::from(address | ALIAS) + u64::from(size)
                    <= bulk.window.address + bulk.window.size,
            "Bootstrap routine outside DRAM",
        )?;
    }
    let routine = read(session, limits, address | ALIAS, size).await?;
    require(
        format!("{:x}", sha2::Sha256::digest(&routine)) == check.sha256,
        "Bootstrap routine differs from the stock code",
    )?;
    let original = read(session, limits, address, 32).await?;
    require(original == routine[..32], "Bootstrap aliases disagree")?;
    Ok((address, original))
}
#[derive(Clone)]
struct Query {
    slot: u32,
    stock: u32,
    outputs: u32,
}
impl Query {
    /// Run `calls` as one borrowed sequence: one guard and restoration, one
    /// host wait. Each call is (entry, argument, output, void).
    async fn calls(
        &self,
        session: &mut Session,
        limits: DebugMemoryLimits,
        calls: &[(u32, u32, [u32; 2], bool)],
    ) -> Result<Vec<Vec<u8>>> {
        let saved = read(session, limits, self.outputs, 8).await?;
        let mut batch = BorrowedQueries::new(
            Address(self.slot),
            Address(self.stock),
            Address(self.outputs),
            saved,
        )?;
        for &(entry, argument, output, void) in calls {
            let statuses = if void {
                vec![(0, 0), (1, 0xffff)]
            } else {
                vec![(0, 0)]
            };
            batch.call(
                Address(entry),
                DiagnosticTag::Research(argument),
                statuses,
                words(&output),
            )?;
        }
        Ok(batch
            .invoke(session, limits)
            .await?
            .into_iter()
            .map(|(_, output)| output)
            .collect())
    }
    async fn call(
        &self,
        session: &mut Session,
        limits: DebugMemoryLimits,
        entry: u32,
        argument: u32,
        output: [u32; 2],
        void: bool,
    ) -> Result<Vec<u8>> {
        Ok(self
            .calls(session, limits, &[(entry, argument, output, void)])
            .await?
            .remove(0))
    }
    /// Clean, barrier, invalidate, barrier, instruction barrier: each is safe
    /// to run whatever the previous one returned, so they share one sequence.
    async fn sync(
        &self,
        session: &mut Session,
        limits: DebugMemoryLimits,
        facts: &QueryService,
    ) -> Result<()> {
        let barrier = (facts.barrier, self.outputs, [self.outputs + 4, 0], true);
        self.calls(
            session,
            limits,
            &[
                (facts.cache_clean, 0, [0, 0], true),
                barrier,
                (facts.instruction_invalidate, 0, [0, 0], false),
                barrier,
                (facts.instruction_barrier, 0, [0, 0], false),
            ],
        )
        .await?;
        Ok(())
    }
}

// Without bulk I/O, disjoint ranges can share one proxy request.
async fn verify_ranges(
    session: &mut Session,
    limits: DebugMemoryLimits,
    checks: &[Sha256Check],
) -> Result<()> {
    let ranges = checks.iter().map(|check| check.range).collect::<Vec<_>>();
    let bytes = memory::read_ranges(session, &ranges, limits).await?;
    for (check, raw) in checks.iter().zip(bytes) {
        if sha256_bytes(&raw) != check.expected {
            return Err(Error::Card(format!(
                "Code differs at {:#x}",
                check.range.address().0
            )));
        }
    }
    Ok(())
}

fn stock_checks(facts: &QueryService) -> Result<Vec<Sha256Check>> {
    facts
        .checks
        .iter()
        .map(|check| {
            Sha256Check::from_hex(
                (check.address as u32) | ALIAS,
                check.size.try_into().map_err(|_| Error::InvalidLength)?,
                &check.sha256,
            )
        })
        .collect()
}

pub(crate) struct Service {
    raw: u32,
    pub base: u32,
    bytes: u32,
    query: Query,
    facts: QueryService,
}
impl Service {
    pub fn trigger(&self) -> QueryTrigger {
        QueryTrigger {
            slot: self.query.slot,
            stock: self.query.stock,
            outputs: self.query.outputs,
            entry: self.base,
            argument: (self.base + SHARED) | ALIAS,
        }
    }
    pub fn capability(&self, original: &FirmwareCard) -> FirmwareCard {
        let mut capability = original.clone();
        capability.mechanism = Mechanism::Mailbox {
            search_address: self.base,
            search_bytes: self.bytes - 32,
            address_alias: ALIAS,
            build: Some(1),
        };
        capability.service = None;
        capability
    }
    async fn check_image(&self, session: &mut Session, limits: DebugMemoryLimits) -> Result<()> {
        // The final word is the helper's private uncached active-request cell.
        require(
            read(session, limits, self.base | ALIAS, (IMAGE.len() - 4) as u32).await?
                == IMAGE[..IMAGE.len() - 4],
            "Owned file-service code changed",
        )
    }
    pub async fn check(
        &self,
        session: &mut Session,
        limits: DebugMemoryLimits,
        io: Option<&mut dyn fujimod_usb::operations::card::BufferIo>,
    ) -> Result<()> {
        let mut checks = stock_checks(&self.facts)?;
        checks.push(Sha256Check {
            range: MemoryRange::new(
                Address(self.base | ALIAS),
                NonZeroU32::new((IMAGE.len() - 4) as u32).unwrap(),
            )?,
            expected: sha256_bytes(&IMAGE[..IMAGE.len() - 4]),
        });
        if io.is_none() {
            return verify_ranges(session, limits, &checks).await;
        }
        verify_sha256(session, limits, &checks, io).await
    }
    pub async fn install(
        session: &mut Session,
        limits: DebugMemoryLimits,
        bulk: &FirmwareBulk,
        facts: &QueryService,
    ) -> Result<Self> {
        require(
            CALL.len() <= 32 && IMAGE.len() < SHARED as usize && IMAGE.len() > 4,
            "Invalid bundled service image",
        )?;
        let BulkSource::Query {
            callback_table,
            callback_offset,
            stock_callback,
            source_state,
            ..
        } = bulk.source
        else {
            return Err(Error::Card(
                "Owned file service requires the selected query mechanism".into(),
            ));
        };
        require(
            bulk.code_alias == u64::from(ALIAS),
            "Owned service alias differs",
        )?;
        // Before installation there is no qualified bulk mapping. Pipeline
        // the exact stock ranges even when they are far apart in memory.
        let checks = stock_checks(facts)?;
        verify_ranges(session, limits, &checks).await?;
        let table = word(&read(session, limits, callback_table as u32, 4).await?) & !ALIAS;
        let query = Query {
            slot: table + callback_offset as u32,
            stock: stock_callback as u32,
            outputs: source_state as u32 & !ALIAS,
        };
        require(
            word(&read(session, limits, query.slot, 4).await?) == query.stock,
            "Query callback is occupied",
        )?;
        let slots = read(session, limits, facts.worker_slots, 100).await?;
        require(
            slots.as_chunks::<20>().0.iter().any(|row| {
                word(&row[4..]) == 1 && word(row) != 0 && row[8..].iter().all(|b| *b == 0)
            }),
            "CPU1 synchronization worker is unavailable or busy",
        )?;
        let (bootstrap, original) = bootstrap(session, limits, Some(bulk), facts).await?;
        let mut stub = CALL.to_vec();
        stub.resize(32, 0);
        let mut raw = None;
        // The setup step in progress, for a failure's report.
        let mut step = "bootstrap_stub";
        let started = std::time::Instant::now();
        let result: Result<Self> = async {
            put(session, limits, bootstrap, &stub).await?;
            step = "bootstrap_sync";
            query.sync(session, limits, facts).await?;
            require(
                read(session, limits, bootstrap | ALIAS, 32).await? == stub,
                "Bootstrap synchronization differs",
            )?;
            step = "allocate";
            let mut capacity = CAPACITY;
            let allocated = loop {
                let allocated = word(
                    &query
                        .call(
                            session,
                            limits,
                            bootstrap,
                            BUFFER + capacity + 32,
                            [0, facts.allocate],
                            false,
                        )
                        .await?,
                );
                if allocated != 0 {
                    break allocated;
                }
                require(capacity > 65536, "Owned service allocation failed")?;
                capacity /= 2;
            };
            let bytes = BUFFER + capacity + 32;
            require(
                allocated != 0
                    && allocated < ALIAS
                    && allocated % 8 == 0
                    && u64::from(allocated | ALIAS) >= bulk.window.address
                    && u64::from(allocated | ALIAS) + u64::from(bytes)
                        <= bulk.window.address + bulk.window.size,
                "Owned service allocation failed or is outside DRAM",
            )?;
            raw = Some(allocated);
            for (at, size) in [
                (bootstrap, facts.bootstrap.size as u32),
                (query.slot, 4),
                (query.outputs, 8),
            ]
            .into_iter()
            .chain(
                facts
                    .checks
                    .iter()
                    .map(|c| (c.address as u32, c.size as u32)),
            ) {
                require(
                    !(u64::from(allocated) < u64::from(at) + u64::from(size)
                        && u64::from(at) < u64::from(allocated) + u64::from(bytes)),
                    "Allocation overlaps protected state",
                )?;
            }
            let base = (allocated + 31) & !31;
            step = "upload";
            put(session, limits, base, IMAGE).await?;
            let shared = (base + SHARED) | ALIAS;
            let mut data = vec![0u8; 512];
            let api = [
                0x314c4946,
                3,
                1,
                shared + 64,
                shared + 68,
                shared + 72,
                shared + 76,
                shared + 80,
                shared + 84,
                (base + BUFFER) | ALIAS,
                shared + 148,
                shared + 152,
                shared + 156,
                shared + 160,
                1, // Descriptor feature: one asynchronous open/seek/read/close.
                0,
            ];
            data[..64].copy_from_slice(&words(&api));
            data[64..68].copy_from_slice(&capacity.to_le_bytes());
            data[156..160].copy_from_slice(&u32::MAX.to_le_bytes());
            data[164..244].copy_from_slice(&words(&facts.functions));
            // Initialize through the cacheable view, then publish the complete
            // allocation before any callback uses its uncached shared view.
            put(session, limits, base + SHARED, &data).await?;
            step = "shared_sync";
            query.sync(session, limits, facts).await?;
            require(
                read(session, limits, shared, data.len() as u32).await? == data,
                "Shared service initialization differs",
            )?;
            let service = Self {
                raw: allocated,
                base,
                bytes,
                query: query.clone(),
                facts: facts.clone(),
            };
            crate::trace::emit(|| serde_json::json!({"service_capacity_bytes":capacity}));
            step = "image_check";
            service.check_image(session, limits).await?;
            // The helper's instruction synchronization runs on the second core.
            step = "helper_instruction_sync";
            write(session, limits, shared + 68, &13u32.to_le_bytes()).await?;
            query
                .call(session, limits, base, shared, [0, 0], false)
                .await?;
            let state = read(session, limits, shared + 68, 16).await?;
            require(
                word(&state) == 0 && word(&state[4..]) == 2 && word(&state[8..]) == 0,
                "Helper instruction synchronization did not complete",
            )?;
            Ok(service)
        }
        .await;
        let cleanup = async {
            require(
                session.state() == SessionState::Ready,
                "Setup completion unknown; helper allocation retained",
            )?;
            require(
                read(session, limits, bootstrap, 32).await? == stub,
                "Bootstrap ownership changed",
            )?;
            if result.is_err()
                && let Some(raw) = raw
            {
                query
                    .call(session, limits, bootstrap, raw, [0, facts.release], false)
                    .await?;
            }
            write(session, limits, bootstrap, &original).await?;
            query.sync(session, limits, facts).await?;
            require(
                read(session, limits, bootstrap | ALIAS, 32).await? == original,
                "Bootstrap restoration differs",
            )
        }
        .await;
        crate::trace::emit(|| {
            let mut report = serde_json::json!({"service_install":step,"success":result.is_ok(),
                "cleanup":cleanup.is_ok(),"seconds":started.elapsed().as_secs_f64()});
            if let Err(error) = &result {
                report["error"] = error.to_string().into();
            }
            report
        });
        if let Err(error) = cleanup {
            session.invalidate_completion();
            return Err(match result {
                Err(failure) => {
                    then_failed(failure, &format!("helper setup ({step}) cleanup"), error)
                }
                Ok(_) => error,
            });
        }
        result
    }
    pub async fn release(&self, session: &mut Session, limits: DebugMemoryLimits) -> Result<()> {
        self.check(session, limits, None).await?;
        let shared = (self.base + SHARED) | ALIAS;
        let state = read(session, limits, shared + 68, 16).await?;
        if word(&state) != 0
            || word(&state[4..]) == 1
            || word(&read(session, limits, shared + 156, 4).await?) != u32::MAX
        {
            session.invalidate_completion();
            return Err(Error::CompletionUnknown);
        }
        let (bootstrap, original) = bootstrap(session, limits, None, &self.facts).await?;
        let mut stub = CALL.to_vec();
        stub.resize(32, 0);
        let result = async {
            write(session, limits, bootstrap, &stub).await?;
            self.query.sync(session, limits, &self.facts).await?;
            self.query
                .call(
                    session,
                    limits,
                    bootstrap,
                    self.raw,
                    [0, self.facts.release],
                    false,
                )
                .await?;
            Ok(())
        }
        .await;
        let cleanup = async {
            require(
                session.state() == SessionState::Ready,
                "Release completion unknown",
            )?;
            require(
                read(session, limits, bootstrap, 32).await? == stub,
                "Bootstrap ownership changed",
            )?;
            write(session, limits, bootstrap, &original).await?;
            self.query.sync(session, limits, &self.facts).await
        }
        .await;
        if let Err(error) = cleanup {
            session.invalidate_completion();
            return Err(match result {
                Err(failure) => then_failed(failure, "helper release cleanup", error),
                Ok(()) => error,
            });
        }
        result
    }
}
use sha2::Digest;
#[cfg(test)]
mod tests;
