//! A64 EL1 execution using Dynarmic and the board's physical address space.
mod ffi;

use fujimod_emulator_cpu::{
    code::{CodeTracker, Invalidations},
    memory::{self, Backing},
    *,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ffi::c_void,
    ptr::NonNull,
    rc::Rc,
    sync::Arc,
};

const SCTLR: u16 = 0xc080;
const TTBR0: u16 = 0xc100;
const TTBR1: u16 = 0xc101;
const TCR: u16 = 0xc102;
const MAIR: u16 = 0xc510;

#[derive(Clone)]
enum Region {
    Ram {
        pointer: NonNull<u8>,
        physical: u64,
        permissions: u32,
        _allocation: Option<Rc<Backing>>,
    },
    Mmio {
        callbacks: Mmio,
        origin: u64,
    },
}

#[derive(Clone)]
struct Mapping {
    end: u64,
    region: Region,
}

struct State {
    jit: Cell<Option<NonNull<ffi::Raw>>>,
    maps: RefCell<BTreeMap<u64, Mapping>>,
    controls: RefCell<BTreeMap<u16, u64>>,
    count: Cell<u64>,
    clock: Cell<Option<Clock>>,
    fault: RefCell<Option<(u64, ExecutionError)>>,
    tracker: CodeTracker,
    invalidations: RefCell<Invalidations>,
}

impl State {
    fn jit(&self) -> *mut ffi::Raw {
        self.jit.get().expect("initialized A64 engine").as_ptr()
    }

    fn control(&self, encoding: u16) -> u64 {
        self.controls.borrow().get(&encoding).copied().unwrap_or(0)
    }

    fn translation(&self) -> arm64::TranslationState {
        arm64::TranslationState {
            sctlr: self.control(SCTLR),
            tcr: self.control(TCR),
            ttbr0: self.control(TTBR0),
            ttbr1: self.control(TTBR1),
            pstate: unsafe { ffi::dynarmic_a64_get_reg(self.jit(), 33) },
        }
    }

    fn physical(&self, address: u64, access: Access) -> Result<u64, String> {
        self.translation().translate(address, access, |physical| {
            let mut bytes = [0; 8];
            self.read_phys(physical, &mut bytes, 0)?;
            Ok(u64::from_le_bytes(bytes))
        })
    }

    fn ram(
        &self,
        address: u64,
        bytes: usize,
        access: Option<Access>,
    ) -> Result<(*mut u8, u64), String> {
        let maps = self.maps.borrow();
        let (&base, map) = mapped(&maps, address, bytes)?;
        let Region::Ram {
            pointer,
            physical,
            permissions,
            ..
        } = map.region
        else {
            return Err(format!("inspected A64 address {address:#x} is MMIO"));
        };
        if let Some(access) = access {
            let required = match access {
                Access::Read => 1,
                Access::Write => 2,
                Access::Fetch => 4,
            };
            if permissions & required == 0 {
                return Err(format!(
                    "A64 {access:?} at protected physical address {address:#x}"
                ));
            }
        }
        let offset = address - base;
        Ok((
            unsafe { pointer.as_ptr().add(offset as usize) },
            physical + offset,
        ))
    }

    fn read_phys(&self, address: u64, bytes: &mut [u8], at: usize) -> Result<(), String> {
        let (pointer, _) = self.ram(address, bytes.len() - at, None)?;
        unsafe { memory::read_shared(pointer, &mut bytes[at..]) };
        Ok(())
    }

    fn fetch(&self, address: u64) -> Result<u32, String> {
        let physical = self.physical(address, Access::Fetch)?;
        let (pointer, _) = self.ram(physical, 4, Some(Access::Fetch))?;
        let mut bytes = [0; 4];
        unsafe { memory::read_shared(pointer, &mut bytes) };
        self.tracker.watch_bytes(pointer, &bytes);
        Ok(u32::from_le_bytes(bytes))
    }

    fn transfer(
        &self,
        address: u64,
        bytes: usize,
        value: &mut [u8; 16],
        write: bool,
    ) -> Result<(), String> {
        let access = if write { Access::Write } else { Access::Read };
        // Preflight both halves of a page-crossing access before committing a store.
        let first = bytes.min((0x1000 - (address & 0xfff)) as usize);
        let physical = self.physical(address, access)?;
        if first != bytes {
            let second = self.physical(address.wrapping_add(first as u64), access)?;
            let (a, _) = self.ram(physical, first, Some(access))?;
            let (b, _) = self.ram(second, bytes - first, Some(access))?;
            unsafe {
                if write {
                    self.store(a, &value[..first]);
                    self.store(b, &value[first..bytes]);
                } else {
                    memory::read_shared(a, &mut value[..first]);
                    memory::read_shared(b, &mut value[first..bytes]);
                }
            }
            return Ok(());
        }
        {
            let maps = self.maps.borrow();
            if let Region::Mmio { callbacks, origin } = mapped(&maps, physical, bytes)?.1.region {
                if bytes > 8 {
                    return Err(format!(
                        "unsupported {bytes}-byte A64 MMIO access at {physical:#x}"
                    ));
                }
                let offset = physical - origin;
                unsafe {
                    if write {
                        let word = u64::from_le_bytes(value[..8].try_into().unwrap());
                        (callbacks.write)(offset, bytes as u32, word, callbacks.data);
                    } else {
                        let word = (callbacks.read)(offset, bytes as u32, callbacks.data);
                        value[..8].copy_from_slice(&word.to_le_bytes());
                    }
                }
                return Ok(());
            }
        }
        let (pointer, _) = self.ram(physical, bytes, Some(access))?;
        unsafe {
            if write {
                self.store(pointer, &value[..bytes]);
            } else {
                memory::read_shared(pointer, &mut value[..bytes]);
            }
        }
        Ok(())
    }

    unsafe fn store(&self, pointer: *mut u8, bytes: &[u8]) {
        unsafe { memory::write_shared(pointer, bytes) };
        self.tracker.note_possible_write(pointer, bytes.len());
        if self.invalidations.borrow().pending() {
            // Dynarmic services a cache clear at its next block boundary.
            unsafe { ffi::dynarmic_a64_clear_cache(self.jit()) };
        }
    }

    fn finish_transfer(&self, pc: u64, access: Access, result: Result<(), String>) -> bool {
        if let Err(message) = result {
            let fault = if access == Access::Write {
                Fault::WriteUnmapped
            } else {
                Fault::ReadUnmapped
            };
            self.fault
                .replace(Some((pc, ExecutionError::Memory { fault, message })));
            false
        } else {
            true
        }
    }
}

fn mapped(
    maps: &BTreeMap<u64, Mapping>,
    address: u64,
    bytes: usize,
) -> Result<(&u64, &Mapping), String> {
    maps.range(..=address)
        .next_back()
        .filter(|(_, map)| {
            address
                .checked_add(bytes as u64)
                .is_some_and(|end| end <= map.end && address < map.end)
        })
        .ok_or_else(|| format!("unmapped physical A64 span {address:#x}+{bytes:#x}"))
}

/// Core and callbacks belong to the thread that constructs the engine.
pub struct Core {
    identity: Identity,
    state: Box<State>,
    pins: Arc<InterruptPins>,
}

impl Core {
    pub fn new(tracker: CodeTracker, pins: Arc<InterruptPins>) -> Result<Self, String> {
        let state = Box::new(State {
            jit: Cell::new(None),
            maps: RefCell::default(),
            controls: RefCell::new(BTreeMap::from([(0xe088, 1 << 31), (0xf088, 1 << 10)])),
            count: Cell::new(0),
            clock: Cell::new(None),
            fault: RefCell::new(None),
            invalidations: RefCell::new(tracker.subscribe()),
            tracker,
        });
        let callbacks = ffi::Callbacks {
            data: (&*state as *const State).cast_mut().cast(),
            fetch: Self::fetch,
            read: Self::read,
            write: Self::write,
        };
        let jit = unsafe { ffi::dynarmic_a64_create(&callbacks) };
        state.jit.set(Some(
            NonNull::new(jit).ok_or("cannot create Dynarmic A64 engine")?,
        ));
        Ok(Self {
            identity: Identity::allocate(),
            state,
            pins,
        })
    }

    unsafe extern "C" fn fetch(data: *mut c_void, address: u64, word: *mut u32) -> bool {
        let state = unsafe { &*data.cast::<State>() };
        let Ok(value) = state.fetch(address) else {
            return false;
        };
        unsafe { word.write(value) };
        true
    }

    unsafe extern "C" fn read(
        data: *mut c_void,
        address: u64,
        width: u32,
        pc: u64,
        retired: u64,
        result: *mut [u64; 2],
    ) -> bool {
        let state = unsafe { &*data.cast::<State>() };
        state.count.set(retired);
        let mut bytes = [0; 16];
        if !state.finish_transfer(
            pc,
            Access::Read,
            state.transfer(address, width as usize, &mut bytes, false),
        ) {
            return false;
        }
        let value = [
            u64::from_le_bytes(bytes[..8].try_into().unwrap()),
            u64::from_le_bytes(bytes[8..].try_into().unwrap()),
        ];
        unsafe { result.write(value) };
        true
    }

    unsafe extern "C" fn write(
        data: *mut c_void,
        address: u64,
        width: u32,
        pc: u64,
        retired: u64,
        value: *const [u64; 2],
    ) -> bool {
        let state = unsafe { &*data.cast::<State>() };
        state.count.set(retired);
        let value = unsafe { *value };
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&value[0].to_le_bytes());
        bytes[8..].copy_from_slice(&value[1].to_le_bytes());
        state.finish_transfer(
            pc,
            Access::Write,
            state.transfer(address, width as usize, &mut bytes, true),
        )
    }

    fn map(&self, address: u64, bytes: usize, region: Region) -> Result<(), String> {
        let end = address
            .checked_add(bytes as u64)
            .filter(|end| *end > address)
            .ok_or("invalid A64 map range")?;
        let mut maps = self.state.maps.borrow_mut();
        if maps
            .range(..end)
            .next_back()
            .is_some_and(|(_, map)| map.end > address)
        {
            return Err(format!("overlapping A64 mapping at {address:#x}"));
        }
        maps.insert(address, Mapping { end, region });
        drop(maps);
        self.invalidate_code(None)
    }

    fn system_read(&self, encoding: u16) -> Result<u64, String> {
        let mut value = 0;
        if unsafe { ffi::dynarmic_a64_get_system(self.state.jit(), encoding, &mut value) } {
            return Ok(value);
        }
        self.state
            .controls
            .borrow()
            .get(&encoding)
            .copied()
            .or_else(|| matches!(encoding, SCTLR | TTBR0 | TTBR1 | TCR | MAIR).then_some(0))
            .ok_or_else(|| format!("unsupported Dynarmic A64 system register {encoding:#06x}"))
    }

    fn system_write(&self, encoding: u16, value: u64) -> Result<(), String> {
        if unsafe { ffi::dynarmic_a64_set_system(self.state.jit(), encoding, value) } {
            return Ok(());
        }
        self.state.controls.borrow_mut().insert(encoding, value);
        if matches!(encoding, SCTLR | TTBR0 | TTBR1 | TCR | MAIR) {
            self.invalidate_code(None)?;
        }
        Ok(())
    }

    fn settle_invalidations(&self) -> Result<(), String> {
        if self
            .state
            .invalidations
            .borrow_mut()
            .drain(|_| {})
            .is_some()
        {
            self.invalidate_code(None)?;
        }
        Ok(())
    }

    fn resize_mapping(
        &self,
        address: u64,
        bytes: usize,
        permissions: Option<u32>,
    ) -> Result<(), String> {
        let end = address
            .checked_add(bytes as u64)
            .filter(|end| *end > address)
            .ok_or("invalid A64 map edit")?;
        let mut maps = self.state.maps.borrow_mut();
        // Check complete coverage before changing the map.
        let mut cuts = Vec::new();
        let mut at = address;
        while at < end {
            let (&base, map) = mapped(&maps, at, 1)?;
            cuts.push((base, at, end.min(map.end), map.clone()));
            at = map.end;
        }
        for (base, lo, hi, map) in cuts {
            maps.remove(&base);
            if base < lo {
                maps.insert(
                    base,
                    Mapping {
                        end: lo,
                        region: map.region.clone(),
                    },
                );
            }
            let region_at = |address| match &map.region {
                Region::Ram {
                    pointer,
                    physical,
                    permissions,
                    _allocation,
                } => {
                    let offset = address - base;
                    Region::Ram {
                        pointer: unsafe {
                            NonNull::new_unchecked(pointer.as_ptr().add(offset as usize))
                        },
                        physical: physical + offset,
                        permissions: *permissions,
                        _allocation: _allocation.clone(),
                    }
                }
                region => region.clone(),
            };
            if let Some(permissions) = permissions {
                let mut region = region_at(lo);
                if let Region::Ram {
                    permissions: current,
                    ..
                } = &mut region
                {
                    *current = permissions;
                }
                maps.insert(lo, Mapping { end: hi, region });
            }
            if hi < map.end {
                maps.insert(
                    hi,
                    Mapping {
                        end: map.end,
                        region: region_at(hi),
                    },
                );
            }
        }
        drop(maps);
        self.invalidate_code(None)
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        unsafe { ffi::dynarmic_a64_destroy(self.state.jit()) };
    }
}

fn scalar(register: Register) -> Result<(u32, usize), String> {
    Ok(match register {
        Register::X(n @ 0..=30) => (u32::from(n), 8),
        Register::Sp => (31, 8),
        Register::Pc => (32, 8),
        Register::Pstate => (33, 8),
        Register::Fpcr => (34, 4),
        Register::Fpsr => (35, 4),
        _ => return Err(format!("invalid A64 register {register:?}")),
    })
}

impl Cpu for Core {
    fn identity(&self) -> Identity {
        self.identity
    }
    fn model(&self) -> Model {
        Model::ArmV8A
    }
    fn features(&self) -> Features {
        Features {
            architectural_exits: true,
            guest_clock: true,
            instruction_limit: true,
            instruction_progress: true,
            ..Features::default()
        }
    }
    fn set_execution_policy(&self, _policy: ExecutionPolicy) -> Result<(), String> {
        Ok(())
    }
    fn set_guest_clock(&self, clock: Clock) -> Result<(), String> {
        self.state.clock.set(Some(clock));
        Ok(())
    }
    fn interrupt_pins(&self) -> Option<Arc<InterruptPins>> {
        Some(self.pins.clone())
    }
    fn set_interrupt(&self, line: Interrupt, asserted: bool) -> Result<(), String> {
        self.pins.set(line, asserted);
        Ok(())
    }

    fn read_register(&self, register: Register, out: &mut [u8]) -> Result<usize, String> {
        let jit = self.state.jit();
        if let Register::V(n @ 0..=31) = register {
            let dest = out.get_mut(..16).ok_or("A64 register buffer too small")?;
            let mut words = [0; 2];
            unsafe { ffi::dynarmic_a64_get_vector(jit, u32::from(n), &mut words) };
            dest[..8].copy_from_slice(&words[0].to_le_bytes());
            dest[8..].copy_from_slice(&words[1].to_le_bytes());
            return Ok(16);
        }
        let (value, width) = match register {
            Register::Arm64System(r) => (self.system_read(r.encoding()?)?, 8),
            Register::Diagnostic(Diagnostic::ExceptionSyndrome) => (self.system_read(0xc290)?, 8),
            _ => {
                let (id, width) = scalar(register)?;
                (unsafe { ffi::dynarmic_a64_get_reg(jit, id) }, width)
            }
        };
        out.get_mut(..width)
            .ok_or("A64 register buffer too small")?
            .copy_from_slice(&value.to_le_bytes()[..width]);
        Ok(width)
    }

    fn write_register(&self, register: Register, bytes: &[u8]) -> Result<(), String> {
        let jit = self.state.jit();
        if let Register::V(n @ 0..=31) = register {
            let bytes = bytes.get(..16).ok_or("A64 register buffer too small")?;
            let value = [
                u64::from_le_bytes(bytes[..8].try_into().unwrap()),
                u64::from_le_bytes(bytes[8..].try_into().unwrap()),
            ];
            unsafe { ffi::dynarmic_a64_set_vector(jit, u32::from(n), &value) };
            return Ok(());
        }
        let (value, width) = if let Ok(bytes) = <[u8; 8]>::try_from(bytes) {
            (u64::from_le_bytes(bytes), 8)
        } else if let Ok(bytes) = <[u8; 4]>::try_from(bytes) {
            (u64::from(u32::from_le_bytes(bytes)), 4)
        } else {
            return Err("invalid A64 scalar width".into());
        };
        if let Register::Arm64System(r) = register {
            return self.system_write(r.encoding()?, value);
        }
        let (id, expected) = scalar(register)?;
        if width < expected || !unsafe { ffi::dynarmic_a64_set_reg(jit, id, value) } {
            return Err(format!(
                "invalid A64 register value {register:?}={value:#x}"
            ));
        }
        Ok(())
    }

    fn coprocessor(&self, _: arm::Coprocessor, _: Option<u64>) -> Result<u64, String> {
        Err("Dynarmic A64 has no A32 coprocessor interface".into())
    }
    fn read_memory(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.state.read_phys(address, bytes, 0)
    }
    fn translate(&self, address: u64, access: Access) -> Result<u64, String> {
        self.state.physical(address, access)
    }
    fn read_virtual(
        &self,
        mut address: u64,
        access: Access,
        mut bytes: &mut [u8],
    ) -> Result<(), String> {
        while !bytes.is_empty() {
            let width = bytes.len().min((0x1000 - (address & 0xfff)) as usize);
            let (ram, _) = self
                .state
                .ram(self.translate(address, access)?, width, Some(access))?;
            unsafe { memory::read_shared(ram, &mut bytes[..width]) };
            address = address
                .checked_add(width as u64)
                .ok_or("A64 virtual span wraps")?;
            bytes = &mut bytes[width..];
        }
        Ok(())
    }
    fn write_memory(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        let (pointer, _) = self.state.ram(address, bytes.len(), None)?;
        unsafe { self.state.store(pointer, bytes) };
        Ok(())
    }
    fn memory_written(&self, address: u64, bytes: usize) -> Result<(), String> {
        let (pointer, _) = self.state.ram(address, bytes, None)?;
        self.state.tracker.note_possible_write(pointer, bytes);
        Ok(())
    }
    unsafe fn backing_written(
        &self,
        _physical: u64,
        backing: NonNull<u8>,
        bytes: usize,
    ) -> Result<(), String> {
        self.state
            .tracker
            .note_possible_write(backing.as_ptr(), bytes);
        Ok(())
    }
    fn memory_regions(&self) -> Result<Vec<MemoryRegion>, String> {
        Ok(self
            .state
            .maps
            .borrow()
            .iter()
            .map(|(&begin, map)| MemoryRegion {
                begin,
                end: map.end - 1,
                permissions: match map.region {
                    Region::Ram { permissions, .. } => permissions,
                    Region::Mmio { .. } => 3,
                },
            })
            .collect())
    }
    fn backing_pointer(&self, address: u64, bytes: usize) -> Option<NonNull<u8>> {
        NonNull::new(self.state.ram(address, bytes, None).ok()?.0)
    }
    unsafe fn map_backing(
        &self,
        address: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        unsafe { self.map_physical(address, address, bytes, permissions, backing) }
    }
    unsafe fn map_physical(
        &self,
        address: u64,
        physical: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        physical
            .checked_add(bytes as u64)
            .ok_or("A64 physical range wraps")?;
        self.map(
            address,
            bytes,
            Region::Ram {
                pointer: backing,
                physical,
                permissions,
                _allocation: None,
            },
        )
    }
    fn map_zeroed(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String> {
        let allocation = Rc::new(Backing::zeros(bytes));
        let pointer =
            NonNull::new(allocation.as_ptr()).ok_or("A64 private RAM allocation failed")?;
        self.map(
            address,
            bytes,
            Region::Ram {
                pointer,
                physical: address,
                permissions,
                _allocation: Some(allocation),
            },
        )
    }
    unsafe fn map_mmio(&self, address: u64, bytes: usize, callbacks: Mmio) -> Result<(), String> {
        self.map(
            address,
            bytes,
            Region::Mmio {
                callbacks,
                origin: address,
            },
        )
    }
    fn unmap(&self, address: u64, bytes: usize) -> Result<(), String> {
        self.resize_mapping(address, bytes, None)
    }
    fn protect(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String> {
        self.resize_mapping(address, bytes, Some(permissions))
    }
    fn invalidate_code(&self, range: Option<(u64, u64)>) -> Result<(), String> {
        unsafe {
            if let Some((begin, end)) = range {
                ffi::dynarmic_a64_invalidate(
                    self.state.jit(),
                    begin,
                    end.saturating_sub(begin) as usize,
                );
            } else {
                ffi::dynarmic_a64_clear_cache(self.state.jit());
            }
        }
        Ok(())
    }

    fn run(&self, request: Run) -> Result<Exit, ExecutionError> {
        self.state.count.set(0);
        if request.instructions == Some(0) || request.until == Some(request.begin) {
            return Ok(Exit::Stopped);
        }
        if request.until.is_some() || request.watchdog_us > 0 {
            return Err("Dynarmic A64 currently requires an instruction-bounded run".into());
        }
        let budget = request
            .instructions
            .ok_or("missing Dynarmic A64 instruction budget")? as u64;
        self.settle_invalidations()?;
        self.state.fault.replace(None);
        self.write_register(Register::Pc, &request.begin.to_le_bytes())?;
        let (irq, fiq) = self.pins.levels();
        arm64::enter_interrupt(self, irq, fiq)?;
        let mut result = ffi::Run::default();
        unsafe { ffi::dynarmic_a64_run(self.state.jit(), budget, &mut result) };
        self.state.count.set(result.retired);
        match result.reason {
            ffi::STOPPED | ffi::RECHECK_INTERRUPTS => Ok(Exit::Stopped),
            ffi::SYSTEM => Ok(Exit::BeforeInstruction(result.instruction)),
            ffi::WAIT_IRQ => Ok(Exit::Hint(Hint::WaitForInterrupt)),
            ffi::WAIT_EVENT => Ok(Exit::Hint(Hint::WaitForEvent)),
            ffi::SEND_EVENT => Ok(Exit::Hint(Hint::SendEvent)),
            ffi::SEND_LOCAL_EVENT => Ok(Exit::Hint(Hint::SendEventLocal)),
            ffi::FETCH_ABORT | ffi::DATA_ABORT => {
                if let Err(error) = arm64::enter_abort(self, result.reason == ffi::FETCH_ABORT) {
                    if let Some((pc, fault)) =
                        self.state.fault.take().filter(|(pc, _)| *pc == result.pc)
                    {
                        return Err(ExecutionError::Backend(format!(
                            "Dynarmic A64 abort at {pc:#x}: {fault}: {error}"
                        )));
                    }
                    return Err(error.into());
                }
                Ok(Exit::Stopped)
            }
            _ => Err(ExecutionError::InvalidInstruction(format!(
                "unsupported Dynarmic A64 instruction at {:#x}",
                result.pc
            ))),
        }
    }

    fn instruction_progress(&self) -> Option<u64> {
        Some(self.state.count.get())
    }
    fn stop(&self) -> Result<(), String> {
        unsafe { ffi::dynarmic_a64_stop(self.state.jit()) };
        Ok(())
    }
    fn snapshot(&self, _: Option<&dyn Snapshot>) -> Result<Box<dyn Snapshot>, String> {
        Err("Dynarmic A64 checkpoint support is pending".into())
    }
    fn restore(&self, _: &dyn Snapshot) -> Result<(), String> {
        Err("Dynarmic A64 checkpoint support is pending".into())
    }
    unsafe fn install_hook(&self, _: Hook) -> Result<HookId, String> {
        Err("Dynarmic A64 does not install guest hooks".into())
    }
    fn remove_hook(&self, _: HookId) -> Result<(), String> {
        Err("unknown Dynarmic A64 hook".into())
    }
    unsafe fn translation_hooks(&self, hooks: Option<TranslationHooks>) -> Result<(), String> {
        if hooks.is_none() {
            Ok(())
        } else {
            Err("Dynarmic A64 does not install translation hooks".into())
        }
    }

    fn retry_block(&self, _: u32) -> Result<(), String> {
        Err("Dynarmic A64 runs do not replay observed blocks".into())
    }

    fn request_restart(&self) -> Result<(), String> {
        self.stop()
    }

    fn accounting(&self) -> Option<NonNull<BlockAccounting>> {
        None
    }

    unsafe fn observe_backings(&self, ranges: &[BackingObserver]) -> Result<(), String> {
        if ranges.is_empty() {
            Ok(())
        } else {
            Err("Dynarmic A64 backing observation is pending".into())
        }
    }

    fn watch_stores(&self, _: u64, _: u64) -> Result<(), String> {
        Err("Dynarmic A64 does not install watched store hooks".into())
    }

    fn hook_watched(&self, _: HookId, _: bool) -> Result<(), String> {
        Err("unknown Dynarmic A64 hook".into())
    }

    fn precise_store_pc(&self, _: bool) -> Result<(), String> {
        Ok(())
    }

    fn exit_counters(&self) -> Result<BTreeMap<&'static str, u64>, String> {
        Ok(BTreeMap::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(core: &Core, register: Register, value: u64) {
        core.write_register(register, &value.to_le_bytes()).unwrap();
    }

    fn read(core: &Core, register: Register) -> u64 {
        let mut bytes = [0; 8];
        core.read_register(register, &mut bytes).unwrap();
        u64::from_le_bytes(bytes)
    }

    fn sys(encoding: u16) -> Register {
        Register::Arm64System(arm::SystemRegister::from_encoding(encoding))
    }

    fn code(core: &Core, address: u64, words: &[u32]) {
        let bytes: Vec<_> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        core.write_memory(address, &bytes).unwrap();
    }

    fn run(core: &Core, begin: u64, instructions: usize) -> Exit {
        core.run(Run {
            begin,
            instructions: Some(instructions),
            watchdog_us: 0,
            until: None,
        })
        .unwrap()
    }

    fn mapped_el1() -> Core {
        let core = Core::new(CodeTracker::default(), Arc::default()).unwrap();
        core.map_zeroed(0x8000, 0x2000, 3).unwrap();
        core.map_zeroed(0x20_0000, 0x2000, 7).unwrap();
        core.write_memory(0x8000, &0x9003_u64.to_le_bytes())
            .unwrap();
        core.write_memory(0x9000, &0x20_0405_u64.to_le_bytes())
            .unwrap();
        write(&core, Register::Pstate, 4);
        write(&core, sys(TTBR0), 0x8000);
        write(&core, sys(TCR), 0x1a59c251c);
        write(&core, sys(MAIR), 0xff44);
        write(&core, sys(SCTLR), 1);
        assert_eq!(core.translate(0x400, Access::Fetch).unwrap(), 0x20_0400);
        core
    }

    #[test]
    fn el1_fetch_store_load_and_wait_use_stage_one() {
        let core = mapped_el1();
        // mov w0, #42; str w0, [x1]; ldr w2, [x1]; wfi
        code(
            &core,
            0x20_0400,
            &[0x52800540, 0xb9000020, 0xb9400022, 0xd503207f],
        );
        write(&core, Register::X(1), 0x1400);

        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(core.instruction_progress(), Some(4));
        assert_eq!(read(&core, Register::Pc), 0x410);
        assert_eq!(read(&core, Register::X(2)), 42);
        let mut bytes = [0; 4];
        core.read_memory(0x20_1400, &mut bytes).unwrap();
        assert_eq!(u32::from_le_bytes(bytes), 42);
    }

    #[test]
    fn fiq_entry_and_eret_switch_stacks_at_the_instruction_boundary() {
        let core = mapped_el1();
        write(&core, Register::Sp, 0x1300);
        write(&core, sys(0xe208), 0x1400);
        write(&core, sys(0xc600), 0x800);
        // FIQ from EL1t: mov x0, sp; eret.
        code(&core, 0x20_0900, &[0x910003e0, 0xd69f03e0]);
        code(&core, 0x20_0400, &[0xd503207f]);
        core.set_interrupt(Interrupt::Fiq, true).unwrap();

        assert!(matches!(run(&core, 0x400, 8), Exit::Stopped));
        assert_eq!(core.instruction_progress(), Some(2));
        assert_eq!(read(&core, Register::X(0)), 0x1400);
        assert_eq!(read(&core, sys(0xc201)), 0x400);
        assert_eq!(read(&core, sys(0xc200)), 4);
        assert_eq!(read(&core, Register::Pstate), 4);
        assert_eq!(read(&core, Register::Sp), 0x1300);
        assert_eq!(read(&core, Register::Pc), 0x400);
        core.set_interrupt(Interrupt::Fiq, false).unwrap();
        assert!(matches!(
            run(&core, 0x400, 1),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
    }

    #[test]
    fn data_abort_excludes_the_faulting_instruction_and_preserves_the_destination() {
        let core = mapped_el1();
        write(&core, sys(0xc600), 0x800);
        write(&core, Register::X(1), 0x20_0000);
        write(&core, Register::X(2), 29);
        code(&core, 0x20_0400, &[0x52800540, 0xb9400022, 0xd503207f]);
        assert!(matches!(run(&core, 0x400, 8), Exit::Stopped));
        assert_eq!(core.instruction_progress(), Some(1));
        assert_eq!(read(&core, Register::X(0)), 42);
        assert_eq!(read(&core, Register::X(2)), 29);
        assert_eq!(read(&core, sys(0xc201)), 0x404);
        assert_eq!(read(&core, sys(0xc300)), 0x20_0000);
        assert_eq!(read(&core, sys(0xc290)), 0x96000006);
        assert_eq!(read(&core, Register::Pc), 0x800);
    }
}
