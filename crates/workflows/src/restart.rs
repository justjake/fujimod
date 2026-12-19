//! Camera restart over debug USB through stock code, from a firmware's catalog
//! restart facts.
//!
//! The camera must report the selected product and internal version, and
//! every stock routine on the path must match before anything is written. The
//! stock power-off sender is then called once with the power-off request and a
//! wake deadline, either through a borrowed diagnostic query or through the
//! debug console's command callback and a short stub. The stock power-off arms
//! the power controller's alarm and cuts power; the alarm boots the camera
//! again. Where the firmware publishes a boot flag, its bit is set and read
//! back just before the request, so the alarm boot takes its normal path. The
//! host observes the camera return.
use crate::{
    Limits,
    bulk::{Access, BulkError, Result, check_camera, hex},
};
use fujimod_catalog_restart::{
    BootFlag, DeferredTimer, FirmwareRestart, RecIdle, RequestTransport, WakeConfiguration,
    WordValue,
};
use fujimod_usb::{
    ff80::{
        Session, SessionState,
        commands::{
            diagnostic::DiagnosticTag,
            memory::{Address, MemoryRange},
            research::{CommandCode, Request},
        },
    },
    operations::{
        borrowed::BorrowedQueries,
        callback::{self, CallbackSlot, ExpectedOutcome, GuardedWrite, Invocation, Precondition},
        checks,
    },
};
use std::num::NonZeroU32;

/// A deadline at or before the camera's clock arms the stock minimum, one second.
pub const WAKE_DEADLINE: u32 = 1;

/// Debug console command that runs the command callback.
const CONSOLE_COMMAND: CommandCode = CommandCode(0x200001);
/// Console operation word, echoed at the start of the reply body.
const CONSOLE_OPERATION: u32 = 5;
/// Byte offset of the parameters in the stub.
const STUB_PARAMETERS: usize = 16;

/// How the request left the camera.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Requested {
    /// The call returned; the power-off runs after it.
    Accepted,
    /// The session ended during the call: the camera cut power before
    /// answering. The session cannot issue further commands.
    SessionEnded,
}

fn require(condition: bool, message: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(BulkError::Check(message.into()))
    }
}

fn word(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0, |value, byte| (value << 8) | u64::from(*byte))
}

fn address(value: u64) -> Result<Address> {
    u32::try_from(value)
        .map(Address)
        .map_err(|_| BulkError::Check(format!("{value:#x} is beyond 32-bit addressing")))
}

/// Request parameters: the power-off request, the wake deadline and, where
/// published, the stock caller's request token.
pub fn parameters(restart: &FirmwareRestart) -> Result<Vec<u8>> {
    let m = &restart.mechanism;
    let (Some(request), Some(request_offset), Some(deadline_offset), Some(bytes)) = (
        m.request,
        m.request_offset,
        m.deadline_offset,
        m.parameter_bytes,
    ) else {
        return Err(BulkError::Check(
            "This firmware's power-off arms a fixed alarm interval and takes no request".into(),
        ));
    };
    let mut parameters = vec![0; bytes as usize];
    let token = m.request_token.map(|token| (token.offset, token.value));
    for (offset, value) in [(request_offset, request), (deadline_offset, WAKE_DEADLINE)]
        .into_iter()
        .chain(token)
    {
        let at = offset as usize;
        parameters[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    Ok(parameters)
}

/// Where a borrowed query stages the parameter record, and how many bytes it
/// borrows there: the published parameter storage, or the query output fields
/// when they hold the whole record. The query passes this address to the
/// sender as its argument.
pub fn staging(restart: &FirmwareRestart) -> Result<(u64, u32)> {
    let Some(RequestTransport::BorrowedQuery {
        output_fields,
        output_bytes,
        ..
    }) = &restart.mechanism.transport
    else {
        return Err(BulkError::Check(
            "Only a borrowed query stages a parameter record".into(),
        ));
    };
    let record = parameters(restart)?.len();
    match &restart.mechanism.parameter_storage {
        Some(storage) => Ok((storage.address, storage.bytes)),
        None if record <= *output_bytes as usize => Ok((*output_fields, *output_bytes)),
        None => Err(BulkError::Check(
            "This firmware's request record is larger than its query output and no parameter storage is published".into(),
        )),
    }
}

/// Bytes for `queue_auto_restart_contract` in the portable ARM32 guard.
///
/// The guard carries no firmware-specific imports: Rust writes this contract
/// only after the selected restart profile and its callback-timer ABI have
/// validated.  The final word is the timer handle, initially zero.
pub fn deferred_guard_contract(restart: &FirmwareRestart, milliseconds: u32) -> Result<Vec<u8>> {
    restart.validate().map_err(BulkError::Check)?;
    let timer = restart
        .mechanism
        .deferred_timer
        .as_ref()
        .ok_or_else(|| BulkError::Check("No deferred callback timer is published".into()))?;
    validate_deferred_timer(timer)?;
    require(milliseconds != 0, "Deferred restart delay must be nonzero")?;
    let sender = restart
        .mechanism
        .sender
        .ok_or_else(|| BulkError::Check("This firmware publishes no restart sender".into()))?;
    let mut request = parameters(restart)?;
    request.resize(12, 0);
    let mut contract = Vec::with_capacity(28);
    for word in [timer.start.address, timer.cancel.address, sender] {
        contract.extend_from_slice(&address(word)?.0.to_le_bytes());
    }
    contract.extend_from_slice(&request);
    contract.extend_from_slice(&0u32.to_le_bytes());
    Ok(contract)
}

fn validate_deferred_timer(timer: &DeferredTimer) -> Result<()> {
    require(
        timer.kind == "software-timer-callback-v1"
            && timer.period_unit == "milliseconds"
            && timer.one_shot_periodic == 0
            && timer.callback_arguments == 0,
        "Unsupported deferred callback timer ABI",
    )
}

/// AArch64 stub at `at`: `adr x0, parameters; b sender`, two `brk #0`, then
/// the parameters. The sender returns straight to the console.
pub fn console_stub(at: u64, sender: u64, parameters: &[u8]) -> Result<Vec<u8>> {
    let displacement = sender as i64 - (at as i64 + 4);
    require(
        displacement % 4 == 0 && (-(1 << 27)..(1 << 27)).contains(&displacement),
        "Sender is beyond a direct branch from the stub area",
    )?;
    let adr = 0x1000_0000u32 | (((STUB_PARAMETERS as u32) >> 2) << 5);
    let branch = 0x1400_0000u32 | ((displacement >> 2) as u32 & 0x03ff_ffff);
    let brk = 0xd420_0000u32;
    let mut stub: Vec<u8> = [adr, branch, brk, brk]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    stub.extend_from_slice(parameters);
    Ok(stub)
}

async fn require_idle(access: &mut Access<'_>, ui: &RecIdle, alias: u64) -> Result<()> {
    let size = u64::from(ui.mode_size);
    let mode = word(&access.raw(ui.mode_address + alias, size).await?);
    let pending = match ui.pending_mode_address {
        Some(at) => word(&access.raw(at + alias, size).await?),
        None => 0,
    };
    let menu = match ui.menu_active_address {
        Some(at) => word(&access.raw(at + alias, 4).await?),
        None => 0,
    };
    require(
        mode == u64::from(ui.rec_mode) && pending == 0 && menu == 0,
        &format!(
            "Camera is not idle in REC (mode {mode}, pending {pending}, menu {menu}); \
             request a recovery restart instead"
        ),
    )
}

/// What was done to the published boot flag before the request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BootFlagStep {
    /// The firmware publishes no boot flag; nothing was read or written.
    NotPublished,
    /// The bit was already set; nothing was written.
    AlreadySet { value: u8 },
    /// The bit was set and read back.
    Set { before: u8, after: u8 },
}

/// Set the boot flag's bit, leaving the byte's other bits as they are, and
/// require it to read back. The power-off publishes the header with the bit
/// set, so the alarm boot takes its normal path.
async fn set_boot_flag(access: &mut Access<'_>, flag: Option<&BootFlag>) -> Result<BootFlagStep> {
    let Some(flag) = flag else {
        return Ok(BootFlagStep::NotPublished);
    };
    let before = access.raw(flag.address, 1).await?[0];
    if before & flag.mask != 0 {
        return Ok(BootFlagStep::AlreadySet { value: before });
    }
    let value = before | flag.mask;
    access.write(flag.address, &[value]).await?;
    let after = access.raw(flag.address, 1).await?[0];
    require(
        after == value,
        &format!(
            "Boot flag {:#x} reads {after:#04x} after writing {value:#04x}",
            flag.address
        ),
    )?;
    Ok(BootFlagStep::Set { before, after })
}

/// Require every stored configuration byte the alarm wake tests to hold its
/// value. Without them the wake cuts power again or resumes an interval session,
/// so nothing is written and the request is refused. Reads only.
async fn require_wake_configuration(
    access: &mut Access<'_>,
    wake: Option<&WakeConfiguration>,
    alias: u64,
) -> Result<()> {
    let Some(wake) = wake else {
        return Ok(());
    };
    let base = word(&access.raw(wake.pointer + alias, 4).await?);
    require(
        base != 0,
        "The camera's configuration pointer is not initialized",
    )?;
    for key in &wake.keys {
        let value = access.raw(base + u64::from(*key), 1).await?[0];
        require(
            value == wake.value,
            &format!(
                "Configuration {key:#x} reads {value:#04x}, not {:#04x}: the alarm wake would not \
                 boot. Store the wake configuration on the camera first",
                wake.value
            ),
        )?;
    }
    Ok(())
}

async fn require_words(access: &mut Access<'_>, words: &[WordValue], message: &str) -> Result<()> {
    for w in words {
        require(
            word(&access.raw(w.address, u64::from(w.size)).await?) == w.value,
            message,
        )?;
    }
    Ok(())
}

/// Request a restart. Without `recover`, the camera must be idle in REC.
/// Nothing is written unless identity, stock code and the stock callback match.
pub async fn request(
    session: &mut Session,
    restart: &FirmwareRestart,
    limits: Limits,
    recover: bool,
) -> Result<Requested> {
    restart.validate().map_err(BulkError::Check)?;
    let m = &restart.mechanism;
    // A request without a located power-off has no return path: the image never
    // shows where the wake is handled, so refuse before touching the camera.
    let power_off = m.power_off.as_ref().ok_or_else(|| {
        BulkError::Check("This image publishes no power-off that returns from the request".into())
    })?;
    // A record that has nowhere to be staged is refused before touching the camera.
    let stage = match &m.transport {
        Some(RequestTransport::BorrowedQuery { .. }) => Some(staging(restart)?),
        _ => None,
    };
    check_camera(session, &restart.product, &restart.internal_version).await?;
    let alias = restart.code_alias;
    let mut access = Access { session, limits };
    for check in &restart.code_checks {
        let bytes = access.raw(check.address + alias, check.size).await?;
        require(
            hex(&checks::sha256_bytes(&bytes)) == check.sha256,
            &format!("Stock code differs: {}", check.name),
        )?;
    }
    require_wake_configuration(&mut access, power_off.wake_configuration.as_ref(), alias).await?;
    match &m.transport {
        None => Err(BulkError::Check(
            "This firmware's power-off arms a fixed alarm interval and takes no request".into(),
        )),
        Some(RequestTransport::BorrowedQuery {
            callback_table,
            callback_offset,
            stock_callback,
            ..
        }) => {
            let (stage, stage_bytes) = stage.expect("a borrowed query has its staging");
            // The table pointer may hold the cached or the uncached alias.
            let table = word(&access.raw(callback_table + alias, 4).await?);
            let physical = if table >= alias { table - alias } else { table };
            let slot = physical + callback_offset;
            require(
                word(&access.raw(slot + alias, 4).await?) == *stock_callback,
                "Require the stock diagnostic query callback",
            )?;
            if !recover {
                require_idle(&mut access, &m.ui, alias).await?;
            }
            let original = access.raw(stage, u64::from(stage_bytes)).await?;
            let mut fields = parameters(restart)?;
            fields.resize(stage_bytes as usize, 0);
            let tag = u32::try_from(stage).map_err(|_| {
                BulkError::Check("Parameter staging beyond 32-bit addressing".into())
            })?;
            let unchanged = original.clone();
            let mut borrowed = BorrowedQueries::new(
                address(slot)?,
                address(*stock_callback)?,
                address(stage)?,
                original,
            )?;
            // The header goes to the power controller before the power-off is
            // requested; the staged record is left as it was for this call.
            if let Some(publish) = power_off.boot_flag.and_then(|flag| flag.publish) {
                let header = u32::try_from(publish.header)
                    .map_err(|_| BulkError::Check("Wake header beyond 32-bit addressing".into()))?;
                borrowed.call(
                    address(publish.function)?,
                    DiagnosticTag::Research(header),
                    vec![(0, 0)],
                    unchanged,
                )?;
            }
            let sender = m
                .sender
                .ok_or_else(|| BulkError::Check("No restart sender is published".into()))?;
            borrowed.call(
                address(sender)?,
                DiagnosticTag::Research(tag),
                vec![(0, 0)],
                fields,
            )?;
            set_boot_flag(&mut access, power_off.boot_flag.as_ref()).await?;
            match borrowed.invoke(access.session, limits.memory).await {
                Ok(_) => Ok(Requested::Accepted),
                // The whole sequence ran and restored both words; the send was refused.
                Err(error) if access.session.state() == SessionState::Ready => Err(error.into()),
                Err(_) => Ok(Requested::SessionEnded),
            }
        }
        Some(RequestTransport::ConsoleCallback {
            slot,
            stock_callback,
            stub_area,
            stub_bytes,
            translation,
            ready_words,
            data_cache_clean,
            instruction_cache_sync,
        }) => {
            require_words(
                &mut access,
                translation,
                "Stub area translation differs from its executable mapping",
            )
            .await?;
            require_words(
                &mut access,
                ready_words,
                "Stock cache maintenance is not ready on every core",
            )
            .await?;
            let stock = stock_callback.to_le_bytes().to_vec();
            require(
                access.raw(*slot, 8).await? == stock,
                "Require the stock console command callback",
            )?;
            if !recover {
                require_idle(&mut access, &m.ui, alias).await?;
            }
            let sender = m
                .sender
                .ok_or_else(|| BulkError::Check("No restart sender is published".into()))?;
            let stub = console_stub(*stub_area, sender, &parameters(restart)?)?;
            require(
                stub.len() <= *stub_bytes as usize,
                "Stub exceeds the stub area",
            )?;
            let area = address(*stub_area)?;
            let empty = vec![0; *stub_bytes as usize];
            let present = access.raw(*stub_area, u64::from(*stub_bytes)).await?;
            let mut placed = stub.clone();
            placed.resize(*stub_bytes as usize, 0);
            require(present == empty || present == placed, "Stub area is in use")?;
            let trigger = {
                let text = b"CMD RESTART\n";
                let mut body: Vec<u8> = [CONSOLE_OPERATION, 0, 0, 0, text.len() as u32]
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect();
                body.extend(text);
                Request::new(CONSOLE_COMMAND, body, NonZeroU32::new(256).unwrap())?
            };
            let call = |entry: u64, success: bool| Invocation {
                preconditions: vec![],
                writes: vec![],
                synchronization: vec![],
                slot: CallbackSlot {
                    address: Address(*slot as u32),
                    required: stock.clone(),
                    value: entry.to_le_bytes().to_vec(),
                },
                trigger: trigger.clone(),
                expected: ExpectedOutcome::Completed {
                    body_prefix: CONSOLE_OPERATION.to_le_bytes().to_vec(),
                    statuses: success.then(|| vec![(0, 0)]),
                    length: None,
                },
                limits: limits.memory,
            };
            require(
                u32::try_from(*slot).is_ok(),
                "Console callback slot beyond 32-bit addressing",
            )?;
            set_boot_flag(&mut access, power_off.boot_flag.as_ref()).await?;
            // Write the stub, clean it out to memory on every core, then drop
            // stale instructions.
            let mut clean = call(*data_cache_clean, true);
            clean.writes.push(GuardedWrite {
                address: area,
                accepted: vec![vec![0; stub.len()], stub.clone()],
                bytes: stub.clone(),
            });
            callback::invoke(access.session, &clean).await?;
            callback::invoke(access.session, &call(*instruction_cache_sync, false)).await?;
            let mut run = call(*stub_area, true);
            run.preconditions.push(Precondition {
                range: MemoryRange::new(
                    area,
                    NonZeroU32::new(stub.len() as u32).expect("stub has instructions"),
                )?,
                accepted: vec![stub],
            });
            match callback::invoke(access.session, &run).await {
                Ok(_) => Ok(Requested::Accepted),
                Err(error) if access.session.state() == SessionState::Ready => Err(error.into()),
                Err(_) => Ok(Requested::SessionEnded),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bulk::tests::{limits, opened, read, write};
    use fujimod_catalog_restart::{AlarmRegisters, ParameterStorage, PowerOff, RequestToken};
    use futures_lite::future::block_on;

    const FLAG: BootFlag = BootFlag {
        address: 0x2882c9c,
        mask: 0x20,
        publish: None,
    };

    fn boot_flag(
        steps: Vec<fujimod_usb::testing::Exchange>,
        flag: Option<&BootFlag>,
    ) -> (Result<BootFlagStep>, usize) {
        let (mut session, script) = opened(steps);
        let mut access = Access {
            session: &mut session,
            limits: limits(),
        };
        let step = block_on(set_boot_flag(&mut access, flag));
        (step, script.remaining())
    }

    #[test]
    fn absent_boot_flag_touches_nothing() {
        let (step, remaining) = boot_flag(vec![], None);
        assert_eq!(step.unwrap(), BootFlagStep::NotPublished);
        assert_eq!(remaining, 0);
    }

    #[test]
    fn clear_boot_flag_is_set_with_one_write_and_read_back() {
        let mut steps = read(0x2882c9c, &[0x0f]);
        steps.extend(write(0x2882c9c, &[0x2f]));
        steps.extend(read(0x2882c9c, &[0x2f]));
        let (step, remaining) = boot_flag(steps, Some(&FLAG));
        assert_eq!(
            step.unwrap(),
            BootFlagStep::Set {
                before: 0x0f,
                after: 0x2f,
            }
        );
        assert_eq!(remaining, 0);
    }

    #[test]
    fn set_boot_flag_is_not_written_again() {
        let (step, remaining) = boot_flag(read(0x2882c9c, &[0x2f]), Some(&FLAG));
        assert_eq!(step.unwrap(), BootFlagStep::AlreadySet { value: 0x2f });
        assert_eq!(remaining, 0);
    }

    #[test]
    fn boot_flag_that_does_not_read_back_stops_before_the_request() {
        let mut steps = read(0x2882c9c, &[0x0f]);
        steps.extend(write(0x2882c9c, &[0x2f]));
        steps.extend(read(0x2882c9c, &[0x0f]));
        let (step, remaining) = boot_flag(steps, Some(&FLAG));
        assert!(matches!(step, Err(BulkError::Check(message)) if message.contains("Boot flag")));
        // Nothing past the readback was sent: the caller's `?` returns before the request.
        assert_eq!(remaining, 0);
    }

    #[test]
    fn boot_flag_validates_as_one_bit_on_a_request_restart() {
        let mut restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../../catalog/firmware/x70/1.10/restart.generated.json"
        ))
        .unwrap();
        let power_off = restart.mechanism.power_off.as_mut().unwrap();
        assert!(power_off.boot_flag.is_none());
        power_off.boot_flag = Some(FLAG);
        restart.validate().unwrap();
        for mask in [0, 0x21] {
            let power_off = restart.mechanism.power_off.as_mut().unwrap();
            power_off.boot_flag = Some(BootFlag { mask, ..FLAG });
            assert!(restart.validate().is_err());
        }
        let mut fixed: FirmwareRestart = serde_json::from_str(include_str!(
            "../../../catalog/firmware/x100s/1.21/restart.generated.json"
        ))
        .unwrap();
        fixed.mechanism.power_off.as_mut().unwrap().boot_flag = Some(FLAG);
        assert!(fixed.validate().is_err());
    }

    const WAKE: fn() -> WakeConfiguration = || WakeConfiguration {
        pointer: 0x0184_3554,
        keys: vec![0x3b5, 0x3b6],
        value: 1,
        alarm_wake: 0x012b_989c,
        boot_cause: 2,
    };

    fn wake_configuration(steps: Vec<fujimod_usb::testing::Exchange>) -> (Result<()>, usize) {
        let (mut session, script) = opened(steps);
        let mut access = Access {
            session: &mut session,
            limits: limits(),
        };
        let wake = WAKE();
        let result = block_on(require_wake_configuration(&mut access, Some(&wake), 0));
        (result, script.remaining())
    }

    #[test]
    fn stored_wake_configuration_is_read_and_accepted() {
        let mut steps = read(0x0184_3554, &0x045e_8000u32.to_le_bytes());
        steps.extend(read(0x045e_83b5, &[1]));
        steps.extend(read(0x045e_83b6, &[1]));
        let (result, remaining) = wake_configuration(steps);
        result.unwrap();
        assert_eq!(remaining, 0);
    }

    #[test]
    fn missing_wake_configuration_refuses_before_any_write() {
        let mut steps = read(0x0184_3554, &0x045e_8000u32.to_le_bytes());
        steps.extend(read(0x045e_83b5, &[1]));
        steps.extend(read(0x045e_83b6, &[0]));
        let (result, remaining) = wake_configuration(steps);
        assert!(
            matches!(&result, Err(BulkError::Check(message)) if message.contains("0x3b6")),
            "{result:?}"
        );
        assert_eq!(remaining, 0);
    }

    #[test]
    fn the_x_s10_document_publishes_a_configured_alarm_wake() {
        let restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../../catalog/firmware/xs10/3.11/restart.generated.json"
        ))
        .unwrap();
        restart.validate().unwrap();
        let power_off = restart.mechanism.power_off.as_ref().unwrap();
        assert!(power_off.boot_flag.is_none());
        let wake = power_off.wake_configuration.as_ref().unwrap();
        assert_eq!(
            (wake.keys.as_slice(), wake.value),
            ([0x3b5, 0x3b6].as_slice(), 1)
        );
        assert_eq!(staging(&restart).unwrap(), (0x033a_1440, 12));
        let mut both = restart.clone();
        both.mechanism.power_off.as_mut().unwrap().boot_flag = Some(FLAG);
        assert!(
            both.validate().is_err(),
            "a configured wake sets no interval flag"
        );
    }

    #[test]
    fn stub_loads_its_parameters_and_branches_to_the_sender() {
        let stub = console_stub(0x20ffc0, 0x02f3eef8, &[0x87, 0, 0, 0, 1, 0, 0, 0]).unwrap();
        let words: Vec<u32> = stub[..16]
            .chunks(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            .collect();
        assert_eq!(words[0], 0x1000_0080, "adr x0, #16");
        assert_eq!(
            (words[1] >> 26, (words[1] & 0x03ff_ffff) << 2),
            (0b000101, 0x02f3eef8 - 0x20ffc4)
        );
        assert_eq!(&stub[16..], &[0x87, 0, 0, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn stub_refuses_a_sender_beyond_direct_branch_range() {
        assert!(console_stub(0x200000, 0x2000_0000, &[0; 8]).is_err());
    }

    #[test]
    fn fixed_interval_document_validates_without_a_request() {
        let restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../../catalog/firmware/x100s/1.21/restart.generated.json"
        ))
        .unwrap();
        restart.validate().unwrap();
        assert!(restart.mechanism.transport.is_none());
        assert_eq!(
            restart.mechanism.power_off.as_ref().unwrap().entry,
            0x692944
        );
        assert_eq!(
            restart
                .mechanism
                .power_off
                .as_ref()
                .unwrap()
                .fixed_interval
                .as_ref()
                .unwrap()
                .seconds,
            [60, 0]
        );
        assert!(parameters(&restart).is_err());
    }

    #[test]
    fn an_x_processor_4_document_validates_and_publishes_no_power_off() {
        let restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../catalog-restart/tests/fixtures/xp4-wake-deadline.json"
        ))
        .unwrap();
        restart.validate().unwrap();
        assert!(restart.mechanism.power_off.is_none());
    }

    #[test]
    fn an_x_processor_4_request_is_refused_before_camera_io() {
        let restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../catalog-restart/tests/fixtures/xp4-wake-deadline.json"
        ))
        .unwrap();
        let (mut session, script) = opened(vec![fujimod_usb::testing::Exchange::Read {
            maximum: 8,
            data: vec![0; 8],
        }]);
        let result = block_on(request(&mut session, &restart, limits(), false));
        assert!(
            matches!(&result, Err(BulkError::Check(message)) if message.contains("power-off")),
            "{result:?}"
        );
        assert_eq!(script.remaining(), 1, "no camera I/O before the refusal");
    }

    #[test]
    fn the_x_e4_document_withholds_its_power_off_and_keeps_record_staging() {
        let restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../../catalog/firmware/xe4/2.01/restart.generated.json"
        ))
        .unwrap();
        restart.validate().unwrap();
        // Its only alarm boot resumes interval timer shooting, which can press
        // the shutter, so the located power-off is withheld.
        assert!(restart.mechanism.power_off.is_none());
        assert_eq!(restart.mechanism.runtime_qualified, Some(false));
        // The record goes whole into the FF80 data-window state with the stock token.
        assert_eq!(staging(&restart).unwrap(), (0x0322_f724, 12));
        let expected: Vec<u8> = [0x86, WAKE_DEADLINE, 0x0102_0001]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        assert_eq!(parameters(&restart).unwrap(), expected);
        let (mut session, script) = opened(vec![fujimod_usb::testing::Exchange::Read {
            maximum: 8,
            data: vec![0; 8],
        }]);
        let result = block_on(request(&mut session, &restart, limits(), false));
        assert!(
            matches!(&result, Err(BulkError::Check(message)) if message.contains("power-off")),
            "{result:?}"
        );
        assert_eq!(script.remaining(), 1, "no camera I/O before the refusal");
    }

    #[test]
    fn the_x_t4_document_stages_its_record_and_publishes_no_power_off() {
        let restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../../catalog/firmware/xt4/2.12/restart.generated.json"
        ))
        .unwrap();
        restart.validate().unwrap();
        assert!(restart.mechanism.power_off.is_none());
        // The record goes whole into the FF80 data-window state with the stock token.
        assert_eq!(staging(&restart).unwrap(), (0x033c_ef30, 12));
        let expected: Vec<u8> = [0x86, WAKE_DEADLINE, 0x0102_0001]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        assert_eq!(parameters(&restart).unwrap(), expected);
        let (mut session, script) = opened(vec![fujimod_usb::testing::Exchange::Read {
            maximum: 8,
            data: vec![0; 8],
        }]);
        let result = block_on(request(&mut session, &restart, limits(), false));
        assert!(
            matches!(&result, Err(BulkError::Check(message)) if message.contains("power-off")),
            "{result:?}"
        );
        assert_eq!(script.remaining(), 1, "no camera I/O before the refusal");
    }

    #[test]
    fn an_x_processor_4_request_without_parameter_storage_is_refused_before_camera_io() {
        let mut restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../catalog-restart/tests/fixtures/xp4-wake-deadline.json"
        ))
        .unwrap();
        restart.mechanism.power_off = Some(PowerOff {
            entry: 0x021a_6508,
            halt: 0x021a_6598,
            power_cut: 0x011c_373c,
            request_deadline_offset: Some(8),
            alarm: AlarmRegisters {
                seconds: vec![37],
                enable: 25,
                enable_value: 1,
            },
            deadline_parameter: None,
            rollover_parameter: None,
            fixed_interval: None,
            boot_flag: None,
            wake_configuration: None,
        });
        restart.validate().unwrap();
        let (mut session, script) = opened(vec![fujimod_usb::testing::Exchange::Read {
            maximum: 8,
            data: vec![0; 8],
        }]);
        let result = block_on(request(&mut session, &restart, limits(), false));
        assert!(
            matches!(&result, Err(BulkError::Check(message)) if message.contains("parameter storage")),
            "{result:?}"
        );
        assert_eq!(script.remaining(), 1, "no camera I/O before the refusal");
    }

    #[test]
    fn an_x_processor_4_record_is_staged_whole_in_its_parameter_storage() {
        let mut restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../catalog-restart/tests/fixtures/xp4-wake-deadline.json"
        ))
        .unwrap();
        assert!(
            staging(&restart).is_err(),
            "eight output bytes hold no 12-byte record"
        );
        restart.mechanism.parameter_storage = Some(ParameterStorage {
            address: 0x0322_f724,
            bytes: 12,
        });
        restart.mechanism.request_token = Some(RequestToken {
            offset: 8,
            value: 0x0102_0001,
        });
        restart.validate().unwrap();
        assert_eq!(staging(&restart).unwrap(), (0x0322_f724, 12));
        let request = restart.mechanism.request.unwrap();
        let expected: Vec<u8> = [request, WAKE_DEADLINE, 0x0102_0001]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        assert_eq!(parameters(&restart).unwrap(), expected);
    }

    #[test]
    fn a_record_that_fits_the_output_fields_is_staged_there() {
        let restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../../catalog/firmware/x70/1.10/restart.generated.json"
        ))
        .unwrap();
        let Some(RequestTransport::BorrowedQuery {
            output_fields,
            output_bytes,
            ..
        }) = restart.mechanism.transport
        else {
            panic!("the X70 restart borrows a query");
        };
        assert_eq!(staging(&restart).unwrap(), (output_fields, output_bytes));
    }

    #[test]
    fn deferred_guard_contract_uses_the_published_timer_and_wake_abi() {
        let restart: FirmwareRestart = serde_json::from_str(include_str!(
            "../../../catalog/firmware/x70/1.10/restart.generated.json"
        ))
        .unwrap();
        let contract = deferred_guard_contract(&restart, 600_000).unwrap();
        let words: Vec<u32> = contract
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| u32::from_le_bytes(*bytes))
            .collect();
        assert_eq!(words.len(), 7);
        assert_eq!(words[0], 0x93d4bc);
        assert_eq!(words[1], 0x93d6b4);
        assert_eq!(words[2], restart.mechanism.sender.unwrap() as u32);
        assert_eq!(words[3], restart.mechanism.request.unwrap());
        assert_eq!(words[4], WAKE_DEADLINE);
        assert_eq!(words[5..], [0, 0]);
    }
}
