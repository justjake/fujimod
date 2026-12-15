//! Read-only NOR flash-storage aperture and sparse session NOR storage. Evidence and
//! erased-tail behavior is an explicit storage assumption.
use fujimod_emulator_devices::storage_reads::StorageReads;
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_devices::{capability::FlashStore, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const BASE: u64 = 0xf0000000;
pub const SIZE: u64 = 0x08000000;
const PAGE: usize = 4096;
pub type Shared = Arc<Mutex<Storage>>;
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WriteKind {
    Erase,
    Program,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WriteOperation {
    pub(crate) kind: WriteKind,
    pub(crate) offset: u64,
    pub(crate) size: usize,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Session {
    pages: BTreeMap<u64, Vec<u8>>,
    pub write_enable: bool,
    pub program_mode: bool,
    #[serde(default)]
    pub controller_complete: bool,
    /// Set by the controller when its latched read opcode/dummy setup is one the
    /// part does not answer; the next aperture or DMA read through it fails.
    #[serde(default)]
    pub aperture_fault: Option<String>,
    pub reads: StorageReads,
    #[serde(default)]
    writes: Vec<WriteOperation>,
}
impl Session {
    fn export_state(
        &self,
        sink: &mut dyn fujimod_emulator_devices::state::export::Sink,
    ) -> Result<Value, String> {
        use fujimod_emulator_devices::state::export;
        let pages = self
            .pages
            .iter()
            .map(|(page, data)| export::bytes(sink, data).map(|data| (page.to_string(), data)))
            .collect::<Result<serde_json::Map<_, _>, String>>()?;
        export::compact(
            serde_json::json!({
                "pages": pages, "write_enable": self.write_enable,
                "program_mode": self.program_mode, "controller_complete": self.controller_complete,
                "aperture_fault": self.aperture_fault, "reads": self.reads, "writes": self.writes,
            }),
            sink,
        )
    }
    fn validate(&self) -> Result<(), String> {
        let pages = SIZE / PAGE as u64;
        if self.pages.keys().any(|&index| index >= pages)
            || self.pages.values().any(|page| page.len() != PAGE)
        {
            return Err("Invalid flash storage checkpoint pages".into());
        }
        for write in &self.writes {
            Storage::extent(write.offset, write.size)?;
            if write.size == 0 {
                return Err("Empty flash storage checkpoint write".into());
            }
        }
        self.reads.validate(SIZE)
    }
}
#[derive(Serialize)]
enum StoredRef<'a> {
    Nor(&'a Session),
    Nand(&'a crate::nand_storage::NandSession),
}
#[derive(Deserialize)]
enum Stored {
    Nor(Session),
    Nand(crate::nand_storage::NandSession),
}
#[derive(Serialize, Deserialize)]
enum CommittedFlash {
    Nor {
        base: Value,
        pages: BTreeMap<u64, Vec<u8>>,
    },
    Nand(fujimod_emulator_devices::parts::nand::Changes),
}
const COMMITTED_FLASH: &str = "serial-flash-committed";

pub struct Storage {
    image: Vec<u8>,
    pub session: Session,
    /// Overlay pages written (seed, program, erase) since the last `take_dirty_pages`.
    dirty: std::collections::BTreeSet<u64>,
}
impl Storage {
    pub fn new(image: Vec<u8>) -> Result<Self, String> {
        if image.len() as u64 > SIZE {
            return Err("update payload exceeds flash storage aperture".into());
        }
        Ok(Self {
            image,
            session: Session::default(),
            dirty: Default::default(),
        })
    }
    fn extent(offset: u64, n: usize) -> Result<(), String> {
        if offset.checked_add(n as u64).is_none_or(|e| e > SIZE) {
            return Err("flash storage access outside aperture".into());
        }
        Ok(())
    }
    pub fn read(&self, offset: u64, n: usize) -> Result<Vec<u8>, String> {
        Self::extent(offset, n)?;
        let mut bytes = vec![0xff; n];
        let start = offset as usize;
        if start < self.image.len() {
            let count = n.min(self.image.len() - start);
            bytes[..count].copy_from_slice(&self.image[start..start + count]);
        }
        if n != 0 {
            let end = offset + n as u64;
            for (&index, page) in self
                .session
                .pages
                .range(offset / PAGE as u64..=(end - 1) / PAGE as u64)
            {
                let page_start = index * PAGE as u64;
                let lo = offset.max(page_start);
                let hi = end.min(page_start + PAGE as u64);
                bytes[(lo - offset) as usize..(hi - offset) as usize]
                    .copy_from_slice(&page[(lo - page_start) as usize..(hi - page_start) as usize]);
            }
        }
        Ok(bytes)
    }
    /// A controller or DMA transfer; observational host reads use `read`.
    pub fn read_device(&mut self, offset: u64, n: usize) -> Result<Vec<u8>, String> {
        let bytes = self.read(offset, n)?;
        self.session.reads.record(offset, n as u64, SIZE)?;
        Ok(bytes)
    }
    /// Indices (4 KiB) of the pages changed since the previous call. A caller that keeps its own
    /// copy of the linear image refreshes exactly these.
    pub fn take_dirty_pages(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.dirty).into_iter().collect()
    }
    fn page(&mut self, index: u64) -> &mut Vec<u8> {
        self.dirty.insert(index);
        self.session.pages.entry(index).or_insert_with(|| {
            let start = index as usize * PAGE;
            (start..start + PAGE)
                .map(|a| self.image.get(a).copied().unwrap_or(0xff))
                .collect()
        })
    }
    /// Explicit declarative data seeds, never an implicit firmware change.
    pub fn seed(&mut self, offset: u64, value: u8) -> Result<(), String> {
        Self::extent(offset, 1)?;
        self.page(offset / PAGE as u64)[offset as usize % PAGE] = value;
        Ok(())
    }
    /// Declared data seed from a file: the bytes land as if every byte had been seeded. Used for
    /// optional private inputs (a stored-settings record) that must stay out of the repository.
    pub fn seed_bytes(&mut self, offset: u64, bytes: &[u8]) -> Result<(), String> {
        Self::extent(offset, bytes.len())?;
        let mut address = offset as usize;
        let mut remaining = bytes;
        while !remaining.is_empty() {
            let start = address % PAGE;
            let count = remaining.len().min(PAGE - start);
            self.page((address / PAGE) as u64)[start..start + count]
                .copy_from_slice(&remaining[..count]);
            address += count;
            remaining = &remaining[count..];
        }
        Ok(())
    }
    pub fn program(&mut self, offset: u64, bytes: &[u8]) -> Result<(), String> {
        Self::extent(offset, bytes.len())?;
        if bytes.is_empty()
            || bytes.len() > 256
            || offset / 256 != (offset + bytes.len() as u64 - 1) / 256
        {
            return Err("unsupported flash storage program extent/page crossing".into());
        }
        if !self.session.write_enable {
            return Err("flash storage program without WREN".into());
        }
        for (a, &b) in (offset..).zip(bytes) {
            self.page(a / PAGE as u64)[a as usize % PAGE] &= b;
        }
        self.session.writes.push(WriteOperation {
            kind: WriteKind::Program,
            offset,
            size: bytes.len(),
        });
        self.session.write_enable = false;
        Ok(())
    }
    pub fn erase(&mut self, offset: u64, size: usize) -> Result<(), String> {
        Self::extent(offset, size)?;
        if size == 0
            || !size.is_multiple_of(PAGE)
            || !self.session.write_enable
            || !offset.is_multiple_of(size as u64)
        {
            return Err("flash storage erase without WREN or unaligned sector".into());
        }
        for a in offset..offset + size as u64 {
            self.page(a / PAGE as u64)[a as usize % PAGE] = 0xff;
        }
        self.session.writes.push(WriteOperation {
            kind: WriteKind::Erase,
            offset,
            size,
        });
        self.session.write_enable = false;
        Ok(())
    }
}
/// Parse `XT5_FLASH_ERASED="OFFSET+SIZE,..."` (numbers decimal or `0x` hexadecimal) and erase
/// those extents of the installed flash image before the board starts. A host input like
/// `XT5_ADC`, kept outside the manifest: the image is otherwise the update's own payload, and
/// the stock storage driver compares each sector with the new data and skips an equal one
/// (X-T5 4.31 `0x138494c`), so an install of the installed version programs nothing. An erased
/// extent is flash that an install has to program. Offsets and sizes are whole 4 KiB pages
/// inside the image; an extent the start reads before the install must not be erased.
pub fn erase_installed(image: &mut [u8], spec: &str) -> Result<(), String> {
    fn number(text: &str) -> Option<usize> {
        let text = text.trim();
        match text.strip_prefix("0x") {
            Some(hex) => usize::from_str_radix(hex, 16).ok(),
            None => text.parse().ok(),
        }
    }
    for item in spec
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
    {
        let (offset, size) = item
            .split_once('+')
            .and_then(|(offset, size)| Some((number(offset)?, number(size)?)))
            .ok_or_else(|| format!("XT5_FLASH_ERASED needs OFFSET+SIZE[,...], not {item}"))?;
        let end = offset
            .checked_add(size)
            .filter(|end| {
                size != 0 && offset % PAGE == 0 && size % PAGE == 0 && *end <= image.len()
            })
            .ok_or_else(|| {
                format!("XT5_FLASH_ERASED: {item} is not whole pages of the installed image")
            })?;
        image[offset..end].fill(0xff);
    }
    Ok(())
}
/// The flash-storage medium behind the aperture, controller and DMA devices.
/// Serial NOR keeps the sparse session overlay; serial NAND is die-backed
/// (parts::nand) with the same linear evidence surface.
#[derive(Clone)]
pub enum Medium {
    Nor(Shared),
    Nand(crate::nand_storage::NandShared),
}

impl Medium {
    pub(crate) fn read_device(&self, offset: u64, n: usize) -> Result<Vec<u8>, String> {
        match self {
            Medium::Nor(s) => {
                let mut s = s.lock().unwrap();
                if let Some(fault) = &s.session.aperture_fault {
                    return Err(fault.clone());
                }
                s.read_device(offset, n)
            }
            Medium::Nand(s) => s.lock().unwrap().read_device(offset, n),
        }
    }
    /// Declared seed bytes: a NOR session overlay, or initial main-area input of the NAND die.
    pub fn seed_bytes(&self, offset: u64, bytes: &[u8]) -> Result<(), String> {
        match self {
            Medium::Nor(s) => s.lock().unwrap().seed_bytes(offset, bytes),
            Medium::Nand(s) => s.lock().unwrap().seed_bytes(offset, bytes),
        }
    }
    /// Apply a caller's initialization range over earlier storage inputs.
    pub fn overlay_seed(&self, offset: u64, bytes: Vec<u8>) -> Result<(), String> {
        Storage::extent(offset, bytes.len())?;
        if bytes.is_empty() {
            return Err("flash storage seed is empty".into());
        }
        match self {
            Medium::Nor(s) => s.lock().unwrap().seed_bytes(offset, &bytes),
            Medium::Nand(s) => s.lock().unwrap().overlay_seed(offset, bytes),
        }
    }
    /// One declared data byte seed; a NAND die takes its seeds as ranges through `seed_bytes`.
    pub fn seed(&self, offset: u64, value: u8) -> Result<(), String> {
        match self {
            Medium::Nor(s) => s.lock().unwrap().seed(offset, value),
            Medium::Nand(_) => Err("serial NAND storage takes no data seeds".into()),
        }
    }
}

/// Bus masters (general DMA) read the CPU aperture from the same backing as the aperture device,
/// including the erased tail, and the read is recorded as guest evidence like a CPU read.
impl fujimod_emulator_devices::dma::ReadSource for Medium {
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), String> {
        out.copy_from_slice(&self.read_device(offset, out.len())?);
        Ok(())
    }
}

impl Medium {
    /// The CPU aperture `BASE..BASE + SIZE` as a read-only bus-master window.
    pub fn read_window(&self) -> fujimod_emulator_devices::dma::ReadWindow {
        fujimod_emulator_devices::dma::ReadWindow {
            base: BASE,
            size: SIZE,
            source: Arc::new(self.clone()),
        }
    }
}

pub struct Aperture(pub Medium);
impl Device for Aperture {
    fn name(&self) -> &'static str {
        "firmware-flash-storage"
    }
    fn flash_store(&self) -> Option<&(dyn FlashStore + 'static)> {
        Some(&self.0)
    }
    fn flash_store_mut(&mut self) -> Option<&mut (dyn FlashStore + 'static)> {
        Some(&mut self.0)
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, n: u8) -> u64 {
        let o = address.wrapping_sub(BASE);
        match self.0.read_device(o, n as usize) {
            Ok(b) => b
                .iter()
                .enumerate()
                .fold(0, |v, (i, b)| v | (*b as u64) << (i * 8)),
            Err(e) => {
                cx.fail(e);
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, _: u64, _: u8, _: u64) {
        cx.fail("CPU write to read-only flash storage aperture");
    }
    fn save(&self) -> Value {
        match &self.0 {
            Medium::Nor(s) => serde_json::json!({
                "medium": "nor",
                "session": serde_json::to_value(&s.lock().unwrap().session).unwrap(),
            }),
            Medium::Nand(s) => serde_json::json!({
                "medium": "nand",
                "session": serde_json::to_value(&s.lock().unwrap().session).unwrap(),
            }),
        }
    }
    fn export_state(
        &self,
        sink: &mut dyn fujimod_emulator_devices::state::export::Sink,
    ) -> Result<Value, String> {
        match &self.0 {
            Medium::Nor(s) => Ok(serde_json::json!({
                "medium": "nor", "session": s.lock().unwrap().session.export_state(sink)?,
            })),
            Medium::Nand(_) => fujimod_emulator_devices::state::export::compact(self.save(), sink),
        }
    }
    fn restore(&mut self, v: &Value) -> Result<(), String> {
        let medium = v
            .get("medium")
            .and_then(Value::as_str)
            .ok_or("flash storage checkpoint without a medium tag")?;
        let session = v
            .get("session")
            .ok_or("flash storage checkpoint without a session")?;
        match (medium, &mut self.0) {
            ("nor", Medium::Nor(s)) => {
                let session: Session = serde_json::from_value(session.clone())
                    .map_err(|e| format!("invalid flash storage checkpoint: {e}"))?;
                session.validate()?;
                s.lock().unwrap().session = session;
                Ok(())
            }
            ("nand", Medium::Nand(s)) => {
                let session: crate::nand_storage::NandSession =
                    serde_json::from_value(session.clone())
                        .map_err(|e| format!("invalid flash storage checkpoint: {e}"))?;
                session.validate()?;
                s.lock().unwrap().session = session;
                Ok(())
            }
            _ => Err("flash storage checkpoint medium differs from the device".into()),
        }
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        match &self.0 {
            Medium::Nor(s) => {
                let s = s.lock().unwrap();
                Checkpoint::encode(self.name(), &StoredRef::Nor(&s.session))
            }
            Medium::Nand(s) => {
                let s = s.lock().unwrap();
                Checkpoint::encode(self.name(), &StoredRef::Nand(&s.session))
            }
        }
    }
    fn validate_checkpoint(&self, checkpoint: &Checkpoint) -> Result<(), String> {
        self.validate_stored(&checkpoint.decode::<Stored>(self.name())?)
    }
    fn restore_checkpoint(&mut self, checkpoint: &Checkpoint) -> Result<(), String> {
        let stored: Stored = checkpoint.decode(self.name())?;
        self.validate_stored(&stored)?;
        match (&self.0, stored) {
            (Medium::Nor(s), Stored::Nor(session)) => s.lock().unwrap().session = session,
            (Medium::Nand(s), Stored::Nand(session)) => s.lock().unwrap().session = session,
            _ => unreachable!("validated flash storage checkpoint medium changed"),
        }
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(match &self.0 {
            Medium::Nor(s) => {
                let session =
                    serde_json::to_value(&s.lock().unwrap().session).map_err(|e| e.to_string())?;
                serde_json::json!({"medium": "nor", "session": session})
            }
            Medium::Nand(s) => {
                let session =
                    serde_json::to_value(&s.lock().unwrap().session).map_err(|e| e.to_string())?;
                serde_json::json!({"medium": "nand", "session": session})
            }
        })
    }
}

impl FlashStore for Medium {
    fn committed(&self) -> Result<Checkpoint, String> {
        let data = match self {
            Self::Nor(storage) => {
                let storage = storage.lock().map_err(|_| "NOR storage poisoned")?;
                let pages = storage
                    .session
                    .pages
                    .keys()
                    .map(|&page| Ok((page, storage.read(page * PAGE as u64, PAGE)?)))
                    .collect::<Result<_, String>>()?;
                CommittedFlash::Nor {
                    base: fujimod_emulator_devices::state::bytes(&storage.image),
                    pages,
                }
            }
            Self::Nand(storage) => CommittedFlash::Nand(
                storage
                    .lock()
                    .map_err(|_| "NAND storage poisoned")?
                    .changes(),
            ),
        };
        Checkpoint::encode(COMMITTED_FLASH, &data)
    }

    fn validate_committed(&self, saved: &Checkpoint) -> Result<(), String> {
        self.checked_committed(saved).map(|_| ())
    }

    fn retain_committed(&mut self, saved: &Checkpoint) -> Result<(), String> {
        match (&*self, self.checked_committed(saved)?) {
            (Self::Nor(storage), CommittedFlash::Nor { pages, .. }) => {
                let mut storage = storage.lock().map_err(|_| "NOR storage poisoned")?;
                let old_pages = std::mem::replace(&mut storage.session.pages, pages);
                let Storage { session, dirty, .. } = &mut *storage;
                dirty.extend(old_pages.into_keys().chain(session.pages.keys().copied()));
                Ok(())
            }
            (Self::Nand(storage), CommittedFlash::Nand(changes)) => storage
                .lock()
                .map_err(|_| "NAND storage poisoned")?
                .retain_changes(&changes),
            _ => Err("committed flash medium differs from the device".into()),
        }
    }
}

impl Medium {
    fn checked_committed(&self, saved: &Checkpoint) -> Result<CommittedFlash, String> {
        let data = saved.decode(COMMITTED_FLASH)?;
        match (self, &data) {
            (Self::Nor(storage), CommittedFlash::Nor { base, pages }) => {
                let storage = storage.lock().map_err(|_| "NOR storage poisoned")?;
                if *base != fujimod_emulator_devices::state::bytes(&storage.image)
                    || pages.keys().any(|&index| index >= SIZE / PAGE as u64)
                    || pages.values().any(|page| page.len() != PAGE)
                {
                    return Err("committed NOR image or page extent differs".into());
                }
            }
            (Self::Nand(storage), CommittedFlash::Nand(changes)) => storage
                .lock()
                .map_err(|_| "NAND storage poisoned")?
                .validate_changes(changes)?,
            _ => return Err("committed flash medium differs from the device".into()),
        }
        Ok(data)
    }
}
impl Aperture {
    fn validate_stored(&self, stored: &Stored) -> Result<(), String> {
        match (&self.0, stored) {
            (Medium::Nor(_), Stored::Nor(session)) => session.validate(),
            (Medium::Nand(_), Stored::Nand(session)) => session.validate(),
            _ => Err("flash storage checkpoint medium differs from the device".into()),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_restore_keeps_committed_pages_and_resets_flash_commands() {
        let mut old_storage = Storage::new(vec![0xff; 2 * PAGE]).unwrap();
        old_storage.session.write_enable = true;
        old_storage.program(PAGE as u64, &[0x4a, 0x5a]).unwrap();
        old_storage.session.write_enable = true;
        old_storage.session.program_mode = true;
        let old = Medium::Nor(Arc::new(Mutex::new(old_storage)));
        let saved = old.committed().unwrap();

        let new_storage = Arc::new(Mutex::new(Storage::new(vec![0xff; 2 * PAGE]).unwrap()));
        let mut fresh = Medium::Nor(new_storage.clone());
        fresh.retain_committed(&saved).unwrap();
        let mut flash = new_storage.lock().unwrap();
        assert_eq!(flash.read(PAGE as u64, 2).unwrap(), [0x4a, 0x5a]);
        assert!(!flash.session.write_enable);
        assert!(!flash.session.program_mode);
        assert!(flash.session.writes.is_empty());
        assert_eq!(flash.take_dirty_pages(), vec![1]);
    }

    #[test]
    fn diagnostic_export_preserves_sparse_pages_and_never_changes_flash() {
        let storage = Arc::new(Mutex::new(Storage::new(vec![0x55; PAGE * 4]).unwrap()));
        let aperture = Aperture(Medium::Nor(storage.clone()));
        {
            let mut s = storage.lock().unwrap();
            s.seed_bytes(PAGE as u64, &vec![0x89; PAGE]).unwrap();
            s.seed_bytes((PAGE * 3) as u64, &vec![0xab; PAGE]).unwrap();
            s.session.write_enable = true;
            s.session.program_mode = true;
            s.session.controller_complete = true;
            s.read_device(0, 16).unwrap();
        }
        let before = aperture.checkpoint().unwrap();
        let dirty = storage.lock().unwrap().dirty.clone();
        let mut sink = fujimod_emulator_devices::test_host::state_export::Memory::default();
        let exported = aperture.export_state(&mut sink).unwrap();
        assert_eq!(sink.0.len(), 2 * PAGE);
        assert!(serde_json::to_vec(&exported).unwrap().len() < 2000);
        assert_eq!(sink.expand(exported), aperture.save());
        assert_eq!(aperture.checkpoint().unwrap(), before);
        assert_eq!(storage.lock().unwrap().dirty, dirty);
    }
    #[test]
    fn journal_records_only_successful_guest_writes_and_survives_checkpoints() {
        let storage = Arc::new(Mutex::new(Storage::new(vec![]).unwrap()));
        let mut aperture = Aperture(Medium::Nor(storage.clone()));
        {
            let mut s = storage.lock().unwrap();
            s.seed(4096, 0).unwrap();
            assert!(s.erase(4096, 4096).is_err());
            s.session.write_enable = true;
            s.erase(4096, 4096).unwrap();
            s.session.write_enable = true;
            assert!(s.program(4351, &[0, 0]).is_err());
            s.program(4096, &[0, 0xff]).unwrap();
            s.session.write_enable = true;
            s.program(4096, &[0, 0xff]).unwrap();
        }
        let saved = aperture.save();
        assert_eq!(
            saved["session"]["writes"],
            serde_json::json!([
                {"kind": "erase", "offset": 4096, "size": 4096},
                {"kind": "program", "offset": 4096, "size": 2},
                {"kind": "program", "offset": 4096, "size": 2},
            ])
        );
        let checkpoint = aperture.checkpoint().unwrap();
        storage.lock().unwrap().session.writes.clear();
        aperture.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(aperture.save(), saved);
    }

    #[test]
    fn guest_reads_are_checkpointed_but_host_inspection_is_observational() {
        use fujimod_emulator_devices::test_host::recording::RecordingHost;
        let storage = Arc::new(Mutex::new(Storage::new(vec![0xa5; 16]).unwrap()));
        let mut aperture = Aperture(Medium::Nor(storage.clone()));
        let mut host = RecordingHost::default();
        assert_eq!(
            aperture.read(&mut Cx::new(&mut host, 0, 0, 0), BASE + 4, 4),
            0xa5a5a5a5
        );
        assert_eq!(storage.lock().unwrap().session.reads.ranges, [(4, 8)]);
        let saved = aperture.save();
        assert_eq!(saved["medium"], "nor");
        for _ in 0..2 {
            storage.lock().unwrap().read(0, 16).unwrap();
            aperture.save();
        }
        assert_eq!(aperture.save(), saved);
        // The erased tail is still an internal-medium dependency.
        storage.lock().unwrap().read_device(SIZE - 1, 1).unwrap();
        assert_eq!(storage.lock().unwrap().session.reads.bytes, 5);
        aperture.restore(&saved).unwrap();
        assert_eq!(aperture.save(), saved);
        let mut invalid = saved;
        invalid["session"]["reads"]["ranges"] = serde_json::json!([[SIZE, SIZE + 1]]);
        assert!(aperture.restore(&invalid).is_err());
        assert!(storage.lock().unwrap().read_device(SIZE - 1, 2).is_err());
        assert_eq!(storage.lock().unwrap().session.reads.bytes, 4);
    }
    #[test]
    fn seed_bytes_overlays_a_file_across_pages_without_touching_neighbours() {
        let mut s = Storage::new(vec![0xa5; PAGE * 2]).unwrap();
        let bytes: Vec<u8> = (0..16u8).collect();
        s.seed_bytes(PAGE as u64 - 8, &bytes).unwrap();
        assert_eq!(s.read(PAGE as u64 - 9, 18).unwrap()[0], 0xa5);
        assert_eq!(s.read(PAGE as u64 - 8, 16).unwrap(), bytes);
        assert_eq!(s.read(PAGE as u64 + 8, 1).unwrap(), [0xa5]);
        assert!(s.seed_bytes(SIZE - 1, &[0, 1]).is_err());
    }
    #[test]
    fn nor_overlay_crosses_pages_and_restores_without_mutating_image() {
        let mut s = Storage::new(vec![0xa5; PAGE + 2]).unwrap();
        assert!(s.program(PAGE as u64 - 1, &[0, 0]).is_err());
        s.session.write_enable = true;
        s.program(PAGE as u64 - 1, &[0x0f]).unwrap();
        s.session.write_enable = true;
        s.program(PAGE as u64, &[0xff, 0x50]).unwrap();
        assert_eq!(s.read(PAGE as u64 - 1, 3).unwrap(), [5, 0xa5, 0]);
        let saved = serde_json::to_value(&s.session).unwrap();
        s.session.write_enable = true;
        s.erase(0, PAGE).unwrap();
        assert_eq!(s.read(PAGE as u64 - 1, 2).unwrap(), [0xff, 0xa5]);
        s.session = serde_json::from_value(saved).unwrap();
        assert_eq!(s.read(PAGE as u64 - 1, 3).unwrap(), [5, 0xa5, 0]);
        assert_eq!(s.image[PAGE - 1], 0xa5);
        assert_eq!(s.read(SIZE - 1, 1).unwrap(), [0xff]);
        assert!(s.read(SIZE - 1, 2).is_err());
    }

    #[test]
    fn erased_installed_extents_are_whole_pages_inside_the_image() {
        let mut image = vec![0x5a; 4 * PAGE];
        erase_installed(&mut image, "0x1000+0x1000, 12288+4096").unwrap();
        assert!(image[..PAGE].iter().all(|byte| *byte == 0x5a));
        assert!(image[PAGE..2 * PAGE].iter().all(|byte| *byte == 0xff));
        assert!(image[2 * PAGE..3 * PAGE].iter().all(|byte| *byte == 0x5a));
        assert!(image[3 * PAGE..].iter().all(|byte| *byte == 0xff));
        erase_installed(&mut image, "").unwrap();
        for bad in [
            "0x1000",
            "0x800+0x1000",
            "0+0x800",
            "0+0",
            "0x3000+0x2000",
            "x+0x1000",
        ] {
            let mut copy = vec![0x5a; 4 * PAGE];
            assert!(erase_installed(&mut copy, bad).is_err(), "{bad}");
            assert!(copy.iter().all(|byte| *byte == 0x5a), "{bad}");
        }
    }
    #[test]
    fn programmed_and_erased_pages_are_reported_once() {
        let mut storage = Storage::new(vec![0; 3 * 4096]).unwrap();
        assert!(storage.take_dirty_pages().is_empty());
        storage.seed(5000, 1).unwrap();
        storage.session.write_enable = true;
        storage.erase(8192, 4096).unwrap();
        assert_eq!(storage.take_dirty_pages(), vec![1, 2]);
        assert!(storage.take_dirty_pages().is_empty());
        assert_eq!(storage.read(5000, 1).unwrap(), vec![1]);
    }
    #[test]
    fn bus_master_window_reads_the_aperture_bytes_and_erased_tail() {
        let storage = Arc::new(Mutex::new(Storage::new(vec![0xa5; 16]).unwrap()));
        let medium = Medium::Nor(storage.clone());
        let window = medium.read_window();
        assert_eq!((window.base, window.size), (BASE, SIZE));
        let mut aperture = Aperture(medium);
        let mut host = fujimod_emulator_devices::test_host::recording::RecordingHost::default();
        let cpu = aperture.read(&mut Cx::new(&mut host, 0, 0, 0), BASE + 12, 8);
        let mut bytes = [0; 8];
        window.source.read(12, &mut bytes).unwrap();
        assert_eq!(u64::from_le_bytes(bytes), cpu);
        assert_eq!(bytes, [0xa5, 0xa5, 0xa5, 0xa5, 0xff, 0xff, 0xff, 0xff]);
        window.source.read(SIZE - 8, &mut bytes).unwrap();
        assert_eq!(bytes, [0xff; 8]);
        assert!(window.source.read(SIZE - 4, &mut bytes).is_err());
        // DMA reads are guest evidence, as CPU aperture reads are.
        assert_eq!(storage.lock().unwrap().session.reads.bytes, 24);
    }
    #[test]
    fn session_checkpoint_round_trips_overlay_and_reads() {
        let storage = Arc::new(Mutex::new(Storage::new(vec![0xa5; 16]).unwrap()));
        let mut aperture = Aperture(Medium::Nor(storage.clone()));
        storage.lock().unwrap().read_device(4, 4).unwrap();
        let saved = aperture.save();
        let checkpoint = aperture.checkpoint().unwrap();
        aperture.validate_checkpoint(&checkpoint).unwrap();
        storage.lock().unwrap().session.write_enable = true;
        aperture.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(aperture.save(), saved);
    }
}
