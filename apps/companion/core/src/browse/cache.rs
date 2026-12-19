//! One cache owner per folder. Modification times persist approximate LRU order.
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::SystemTime;

const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_FILES: usize = 4096;
const PENDING: &str = ".fujimod-thumbnail.pending";

struct Entry {
    path: PathBuf,
    size: u64,
}

pub(super) struct ThumbnailCache {
    folder: PathBuf,
    oldest_first: VecDeque<Entry>,
    bytes: u64,
    max_bytes: u64,
    max_files: usize,
}

fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// Check framing without loading or decoding the image on every hit.
fn jpeg(start: &[u8], end: &[u8]) -> bool {
    start.starts_with(&[0xff, 0xd8, 0xff]) && end.ends_with(&[0xff, 0xd9])
}

fn remove(path: &std::path::Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

impl ThumbnailCache {
    pub(super) fn open(folder: PathBuf) -> Self {
        Self::with_limits(folder, MAX_BYTES, MAX_FILES)
    }

    fn with_limits(folder: PathBuf, max_bytes: u64, max_files: usize) -> Self {
        let mut cache = Self {
            folder,
            oldest_first: VecDeque::new(),
            bytes: 0,
            max_bytes,
            max_files,
        };
        // Never admit writes against an incomplete inventory.
        if cache.scan().is_err() {
            cache.max_files = 0;
        }
        cache
    }

    fn scan(&mut self) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        remove(&self.folder.join(PENDING))?;
        let mut files = Vec::new();
        for item in fs::read_dir(&self.folder)? {
            let item = item?;
            if !item
                .file_name()
                .to_str()
                .and_then(|s| s.strip_suffix(".jpg"))
                .is_some_and(valid_key)
            {
                continue;
            }
            let meta = match item.metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            if !meta.is_file() {
                continue;
            }
            let path = item.path();
            let size = meta.len();
            if !(5..=self.max_bytes).contains(&size) {
                remove(&path)?;
                continue;
            }
            files.push((meta.modified()?, Entry { path, size }));
            self.bytes += size;
        }
        files.sort_unstable_by_key(|(time, _)| *time);
        self.oldest_first = files.into_iter().map(|(_, entry)| entry).collect();
        self.make_room(0, 0)
    }

    fn discard(&mut self, index: usize) -> io::Result<()> {
        let entry = &self.oldest_first[index];
        remove(&entry.path)?;
        self.bytes -= entry.size;
        self.oldest_first.remove(index);
        Ok(())
    }

    fn make_room(&mut self, bytes: u64, files: usize) -> io::Result<()> {
        while self.bytes + bytes > self.max_bytes
            || self.oldest_first.len() + files > self.max_files
        {
            self.discard(0)?;
        }
        Ok(())
    }

    pub(super) fn lookup(&mut self, key: &str) -> Option<PathBuf> {
        if !valid_key(key) {
            return None;
        }
        let path = self.folder.join(format!("{key}.jpg"));
        let index = self
            .oldest_first
            .iter()
            .position(|entry| entry.path == path)?;
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        let mut file = File::open(&path).ok()?;
        let mut start = [0; 3];
        let mut end = [0; 2];
        if meta.len() != self.oldest_first[index].size
            || file.read_exact(&mut start).is_err()
            || file.seek(SeekFrom::End(-2)).is_err()
            || file.read_exact(&mut end).is_err()
            || !jpeg(&start, &end)
        {
            let _ = self.discard(index);
            return None;
        }
        let _ = file.set_modified(SystemTime::now());
        let entry = self.oldest_first.remove(index)?;
        self.oldest_first.push_back(entry);
        Some(path)
    }

    pub(super) fn store(&mut self, key: &str, bytes: &[u8]) -> Option<PathBuf> {
        let size = bytes.len() as u64;
        if !valid_key(key)
            || self.max_files == 0
            || !(5..=self.max_bytes).contains(&size)
            || !jpeg(bytes, bytes)
        {
            return None;
        }
        fs::create_dir_all(&self.folder).ok()?;
        let path = self.folder.join(format!("{key}.jpg"));
        // Reserve the staging file too. Keep the old version until rename
        // when both versions fit within the limits.
        self.make_room(size, 1).ok()?;
        let pending = self.folder.join(PENDING);
        let mut file = File::create_new(&pending).ok()?;
        if file
            .write_all(bytes)
            .and_then(|_| fs::rename(&pending, &path))
            .is_err()
        {
            let _ = remove(&pending);
            return None;
        }
        if let Some(index) = self
            .oldest_first
            .iter()
            .position(|entry| entry.path == path)
        {
            self.bytes -= self.oldest_first.remove(index)?.size;
        }
        self.bytes += size;
        self.oldest_first.push_back(Entry {
            path: path.clone(),
            size,
        });
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const JPEG: &[u8] = b"\xff\xd8\xff\xe0test\xff\xd9";

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "thumbnail-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn hits_survive_restart_and_protect_against_both_limits() {
        for (bytes, files) in [(20, 10), (100, 2)] {
            let dir = Folder::new();
            let open = || ThumbnailCache::with_limits(dir.0.clone(), bytes, files);
            let [a, b, c] = ["a", "b", "c"].map(|s| s.repeat(64));
            let mut cache = open();
            let first = cache.store(&a, JPEG).unwrap();
            let second = cache.store(&b, JPEG).unwrap();
            for path in [&first, &second] {
                File::open(path)
                    .unwrap()
                    .set_modified(SystemTime::UNIX_EPOCH)
                    .unwrap();
            }
            assert_eq!(cache.lookup(&a), Some(first.clone()));
            assert!(first.metadata().unwrap().modified().unwrap() > SystemTime::UNIX_EPOCH);
            drop(cache);
            let mut cache = open();
            cache.store(&c, JPEG).unwrap();
            assert!(!second.exists());
            assert_eq!(cache.lookup(&a), Some(first));
            assert_eq!(cache.bytes, 20);
            assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
        }
    }

    #[test]
    fn damaged_and_purged_entries_are_misses() {
        let dir = Folder::new();
        let mut cache = ThumbnailCache::open(dir.0.clone());
        let key = "1".repeat(64);
        for damage in [&b"x"[..], b"0123456789", b"\xff\xd8\xff\xe0testxx"] {
            let path = cache.store(&key, JPEG).unwrap();
            fs::write(&path, damage).unwrap();
            assert_eq!(cache.lookup(&key), None);
            assert!(!path.exists());
        }
        fs::remove_file(cache.store(&key, JPEG).unwrap()).unwrap();
        assert_eq!(cache.lookup(&key), None);
        let path = cache.store(&key, JPEG).unwrap();
        let replacement = b"\xff\xd8\xff\xe0new\xff\xd9";
        assert_eq!(cache.store(&key, replacement), Some(path.clone()));
        assert_eq!(fs::read(path).unwrap(), replacement);
        assert_eq!(cache.bytes, replacement.len() as u64);
    }

    #[test]
    fn restart_trims_only_owned_files() {
        let dir = Folder::new();
        let key = "a".repeat(64);
        fs::write(dir.0.join(PENDING), JPEG).unwrap();
        fs::write(dir.0.join("other.jpg"), JPEG).unwrap();
        fs::write(dir.0.join(format!("{key}.jpg")), JPEG).unwrap();
        let mut cache = ThumbnailCache::with_limits(dir.0.clone(), 9, 1);
        assert!(cache.store(&key, JPEG).is_none());
        assert!(cache.store(&key, b"not jpeg").is_none());
        assert!(
            cache
                .store(&"A".repeat(64), b"\xff\xd8\xff\xff\xd9")
                .is_none()
        );
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        assert_eq!(fs::read(dir.0.join("other.jpg")).unwrap(), JPEG);
    }
}
