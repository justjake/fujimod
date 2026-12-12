//! Resolve declared board RAM lazily. A successful Unicorn fault hook reloads
//! the TLB and retries the access, including instruction fetches.
use super::{Core, ffi};
use fujimod_emulator_cpu::{RamMapping, RamPager};
use std::{
    cell::{Cell, OnceCell},
    ffi::c_void,
    rc::Rc,
};

type Map = dyn Fn(&Core, RamMapping) -> Result<(), String>;
struct Pager {
    source: Rc<dyn RamPager>,
    map: Box<Map>,
}
#[derive(Default)]
pub(super) struct Faults {
    pub(super) last: Cell<Option<u64>>,
    active: Cell<*const Core>,
    pager: OnceCell<Pager>,
}
impl Faults {
    pub(super) fn install(
        &self,
        source: Rc<dyn RamPager>,
        map: impl Fn(&Core, RamMapping) -> Result<(), String> + 'static,
    ) -> Result<(), String> {
        self.pager
            .set(Pager {
                source,
                map: Box::new(map),
            })
            .map_err(|_| "RAM pager already installed".into())
    }
    pub(super) fn enter<'a>(&'a self, cpu: &'a Core) -> Active<'a> {
        Active(self, self.active.replace(cpu))
    }
}
/// A Core can move between runs. Only lend its address to the synchronous
/// fault callback while borrowed by the owner thread.
pub(super) struct Active<'a>(&'a Faults, *const Core);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.active.set(self.1);
    }
}

impl Pager {
    fn map_missing(&self, cpu: &Core, address: u64) -> Result<bool, String> {
        let Some(view) = self.source.resolve(address)? else {
            return Ok(false);
        };
        let end = view
            .address
            .checked_add(view.bytes as u64)
            .ok_or("RAM view overflow")?;
        if !(view.address..end).contains(&address)
            || view.physical.checked_add(view.bytes as u64).is_none()
            || view.permissions == 0
            || view.permissions & !7 != 0
        {
            return Err(format!("invalid RAM view for {address:#x}"));
        }
        (self.map)(cpu, view)?;
        Ok(true)
    }
}
impl Core {
    /// Host reads and writes bypass the guest fault hook. Advance one mapped
    /// span at a time so a transfer straddling a sparse boundary works too.
    pub(super) fn prepare_ram(&self, address: u64, bytes: usize) -> Result<(), String> {
        let Some(pager) = self.unmapped.pager.get() else {
            return Ok(());
        };
        let end = address
            .checked_add(bytes as u64)
            .ok_or("physical transfer overflow")?;
        let mut at = address;
        while at < end {
            let mapped = self
                .cached_memory_regions()?
                .iter()
                .find(|r| r.begin <= at && at <= r.end)
                .map(|r| r.end);
            if let Some(last) = mapped {
                at = last.saturating_add(1);
            } else if !pager.map_missing(self, at)? {
                break;
            }
        }
        Ok(())
    }
}
pub(super) unsafe extern "C" fn unmapped(
    _raw: ffi::Engine,
    _kind: i32,
    address: u64,
    _size: i32,
    _value: i64,
    data: *mut c_void,
) -> bool {
    // The boxed context outlives the native hook. The active pointer is
    // installed and removed by Active on this engine's owner thread.
    let faults = unsafe { &*data.cast::<Faults>() };
    if let Some(pager) = faults.pager.get()
        && let Some(cpu) = unsafe { faults.active.get().as_ref() }
    {
        match pager.map_missing(cpu, address) {
            Ok(true) => return true,
            Ok(false) => (),
            Err(error) => {
                cpu.callback_error.replace(Some(error));
            }
        }
    }
    faults.last.set(Some(address));
    false
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{aprofile, memory::Memory, test_support};
    use fujimod_emulator_cpu::{Cpu, Model, Register, Run, arm, memory::Backing};
    use std::ptr::NonNull;

    struct Pages {
        code: Backing,
        data: Backing,
        requests: Cell<usize>,
    }
    impl RamPager for Pages {
        fn resolve(&self, address: u64) -> Result<Option<RamMapping>, String> {
            self.requests.set(self.requests.get() + 1);
            let base = address & !0xfff;
            let (physical, backing, permissions) = match base {
                0x1000 => (base, self.code.as_ptr(), 5),
                0x4000 | 0x8000 => (0x4000, self.data.as_ptr(), 3),
                0x5000 => (base, unsafe { self.data.as_ptr().add(4096) }, 3),
                _ => return Ok(None),
            };
            Ok(Some(RamMapping {
                address: base,
                physical,
                bytes: 4096,
                permissions,
                backing: NonNull::new(backing).unwrap(),
            }))
        }
    }
    fn run(cpu: &dyn Cpu, begin: u64, count: usize) -> Result<(), String> {
        cpu.run(Run {
            begin,
            until: None,
            instructions: Some(count),
            watchdog_us: 0,
        })
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
    }
    fn check_paging(cpu: &dyn Cpu, code: &[u8], begin: u64) {
        let pages = Rc::new(Pages {
            code: Backing::aligned_zeros(4096, 4096).unwrap(),
            data: Backing::aligned_zeros(8192, 4096).unwrap(),
            requests: Cell::new(0),
        });
        // The pager is retained by the CPU; no allocation moves or leaves
        // scope while its mappings are live.
        unsafe {
            pages
                .code
                .as_ptr()
                .copy_from_nonoverlapping(code.as_ptr(), code.len());
            cpu.install_ram_pager(pages.clone()).unwrap();
            assert!(cpu.install_ram_pager(pages.clone()).is_err());
        }
        let write = |i: u8, value: u32| {
            if cpu.model() == Model::ArmV8A {
                cpu.write_register(Register::X(i), &u64::from(value).to_le_bytes())
                    .unwrap()
            } else {
                cpu.write_register(arm::CORE[i as usize], &value.to_le_bytes())
                    .unwrap()
            }
        };
        write(0, 0x12345678);
        write(1, 0x4000);
        write(3, 0x8000);
        assert_eq!(pages.requests.get(), 0);
        run(cpu, begin, 2).unwrap();
        assert_eq!(pages.requests.get(), 3);
        let mut value = [0; 8];
        let output = if cpu.model() == Model::ArmV8A {
            Register::X(2)
        } else {
            arm::CORE[2]
        };
        cpu.read_register(output, &mut value).unwrap();
        assert_eq!(u64::from_le_bytes(value), 0x12345678);
        cpu.write_memory(0x4ffe, &[1, 2, 3, 4]).unwrap();
        let mut read = [0; 4];
        cpu.read_memory(0x4ffe, &mut read).unwrap();
        assert_eq!(read, [1, 2, 3, 4]);
        assert_eq!(pages.requests.get(), 4);
        assert_eq!(cpu.checkpoint_backings().unwrap().len(), 4);
        let checkpoint = cpu.snapshot(None).unwrap();
        cpu.restore(&*checkpoint).unwrap();
        run(cpu, begin, 2).unwrap();
        assert_eq!(pages.requests.get(), 4);
        write(3, 0x9000);
        let error = run(cpu, begin, 2).expect_err("an undeclared read must fault");
        assert!(error.contains("0x9000"), "{error}");
        assert!(cpu.read_memory(0x9000, &mut read).is_err());
    }
    #[test]
    fn a53_fetch_store_and_alias_load() {
        let raw = test_support::library()
            .open(Model::ArmV8A, 1 << 20)
            .unwrap();
        let cpu = aprofile::Core::new(raw, Memory::default()).unwrap();
        // STR X0,[X1]; LDR X2,[X3]; B .
        check_paging(
            &cpu,
            &[0x20, 0, 0, 0xf9, 0x62, 0, 0x40, 0xf9, 0, 0, 0, 0x14],
            0x1000,
        )
    }
    #[test]
    fn m4_fetch_store_and_alias_load() {
        let cpu = test_support::library()
            .open(Model::CortexM4, 1 << 20)
            .unwrap();
        // STR R0,[R1]; LDR R2,[R3]; B .
        check_paging(&cpu, &[8, 0x60, 0x1a, 0x68, 0xfe, 0xe7], 0x1001)
    }
}
