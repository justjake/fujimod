use super::*;
use crate::{
    ff80::{SessionState, framing::RequestKind},
    testing::{Peer, peer_session},
};
use fujimod_catalog_card::StockSdk;
use futures_lite::future::block_on;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

const TABLE: u32 = 0x2000;
const SLOT: u32 = TABLE + 12;
const REQUEST: u32 = 0x3000;
const OUTPUT: u32 = 0x4000;
const STATUS: u32 = 0x5000;
const VALUE: u32 = 0x5100;
const ERROR: u32 = 0x5200;
const BASE: u32 = 0x10004;

#[derive(Default)]
struct Camera {
    memory: BTreeMap<u32, u8>,
    files: BTreeMap<String, Vec<u8>>,
    reply: Vec<u8>,
    opened: Option<(String, usize)>,
    allocated: bool,
    scan: Vec<(String, Vec<u8>, u8)>,
    allocations: usize,
    failure: Option<&'static str>,
    mutations: usize,
    cache_calls: usize,
    reject_update: bool,
    mailbox_operations: Vec<u32>,
    triggered: bool,
}
impl Camera {
    fn read(&self, a: u32, n: usize) -> Vec<u8> {
        (0..n)
            .map(|i| *self.memory.get(&(a + i as u32)).unwrap_or(&0))
            .collect()
    }
    fn write(&mut self, a: u32, b: &[u8]) {
        for (i, &v) in b.iter().enumerate() {
            self.memory.insert(a + i as u32, v);
        }
    }
    fn word(&self, a: u32) -> u32 {
        u32_at(&self.read(a, 4), 0)
    }
    fn put(&mut self, a: u32, v: u32) {
        self.write(a, &v.to_le_bytes())
    }
    fn text(&self, a: u32) -> String {
        String::from_utf8(
            (0..48)
                .map(|i| self.read(a + i, 1)[0])
                .take_while(|&b| b != 0)
                .collect(),
        )
        .unwrap()
    }
    fn done(&mut self, status: u32, value: u32) {
        self.put(STATUS, status);
        self.put(VALUE, value);
    }
    fn mailbox(&mut self) {
        let request = self.word(0x40104);
        let op = request & 255;
        self.mailbox_operations.push(op);
        let size = request >> 8;
        let path = self.text(0x40200);
        let mut count = 0;
        let mut status = 0;
        match op {
            1 | 5 => {
                assert!(self.files.contains_key(&path));
                if op == 5 && self.reject_update {
                    status = 5;
                } else {
                    self.opened = Some((path, 0));
                    self.put(0x4011c, 16)
                }
            }
            9 => {
                self.files.insert(path.clone(), vec![]);
                self.opened = Some((path, 0));
                self.put(0x4011c, 16);
            }
            2 => {
                let (name, offset) = self.opened.clone().unwrap();
                let data = &self.files[&name];
                let n = (size as usize).min(data.len().saturating_sub(offset));
                let raw = data[offset..offset + n].to_vec();
                self.write(0x41000, &raw);
                self.opened = Some((name, offset + n));
                count = n as u32;
            }
            3 | 4 => {
                self.opened = None;
                self.put(0x4011c, u32::MAX)
            }
            6 => {
                assert_eq!(self.word(0x40120), 0);
                let (name, offset) = self.opened.clone().unwrap();
                let raw = self.read(0x41000, size as usize);
                let data = self.files.get_mut(&name).unwrap();
                data.resize(data.len().max(offset + size as usize), 0);
                data[offset..offset + size as usize].copy_from_slice(&raw);
                self.opened = Some((name, offset + size as usize));
                count = size;
            }
            11 => {
                let offset = self.word(0x41000) as usize;
                self.opened.as_mut().unwrap().1 = offset;
            }
            7 => {
                assert!(self.opened.is_none());
                self.files.remove(&path);
            }
            8 => {
                let entries: Vec<_> = self
                    .files
                    .iter()
                    .filter(|(name, _)| path == "A:\\*.*" || **name == path)
                    .skip(size as usize)
                    .take(2)
                    .map(|(name, data)| (name.clone(), data.len()))
                    .collect();
                let mut raw = vec![];
                for (name, n) in entries {
                    let mut row = vec![0; 24];
                    row[..4].copy_from_slice(&(n as u32).to_le_bytes());
                    let name = name.rsplit('\\').next().unwrap().as_bytes();
                    row[4..4 + name.len()].copy_from_slice(name);
                    raw.extend(row)
                }
                count = raw.len() as u32;
                self.write(0x41000, &raw);
            }
            14 => {
                assert!(self.opened.is_none());
                assert_eq!(self.word(0x4011c), u32::MAX);
                let offset = self.word(0x41000) as usize;
                let data = &self.files[&path];
                let n = (size as usize).min(data.len().saturating_sub(offset));
                let raw = if n == 0 {
                    vec![]
                } else {
                    data[offset..offset + n].to_vec()
                };
                self.write(0x41000, &raw);
                count = n as u32;
            }
            _ => panic!("Unexpected mailbox operation {op}"),
        }
        self.put(0x40104, 0);
        self.put(0x40108, if status == 0 { 2 } else { 3 });
        self.put(0x4010c, status);
        self.put(0x40110, count);
        self.put(0x40114, self.word(0x40114).wrapping_add(1));
    }
    fn query(&mut self) -> Result<()> {
        assert_eq!(self.word(SLOT), 0x9000);
        if self.failure == Some("lost") {
            return Err(fail("lost during callback"));
        }
        let target = self.word(REQUEST);
        let a: Vec<_> = (1..7).map(|i| self.word(REQUEST + i * 4)).collect();
        match target {
            1 => {
                assert_eq!(a[0], 9);
                assert_eq!(a[2], OUTPUT);
                self.allocated = true;
                self.allocations += 1;
                self.put(OUTPUT, BASE);
            }
            2 => {
                assert_eq!(&a[..2], &[9, BASE]);
                assert!(self.opened.is_none());
                self.allocated = false;
            }
            3 => {
                self.cache_calls += 1;
            }
            4 => {
                assert_eq!(a[0], 0x9100);
                let name = self.text(a[1]);
                if a[2] == 1 {
                    self.files.insert(name.clone(), Vec::new());
                }
                if self.files.contains_key(&name) {
                    self.opened = Some((name, 0));
                    self.done(0, 16);
                } else {
                    self.done(6, 0);
                }
            }
            5 => {
                assert_eq!(a[1], 16);
                let (name, offset) = self.opened.clone().unwrap();
                let data = &self.files[&name];
                let n = (a[2] as usize).min(data.len().saturating_sub(offset));
                let raw = data[offset..offset + n].to_vec();
                self.write(a[3], &raw);
                self.opened = Some((name, offset + n));
                self.done(0, n as u32);
            }
            6 => {
                assert_eq!(a[1], 16);
                let (name, offset) = self.opened.clone().unwrap();
                let mut n = a[2];
                if self.failure == Some("short") {
                    n = n.saturating_sub(1)
                }
                let raw = self.read(a[3], n as usize);
                let data = self.files.get_mut(&name).unwrap();
                data.resize(data.len().max(offset + n as usize), 0);
                data[offset..offset + n as usize].copy_from_slice(&raw);
                self.opened = Some((name, offset + n as usize));
                self.done(0, n);
            }
            7 => {
                assert_eq!(a[1], 16);
                if a[2] != 0 {
                    let (name, _) = self.opened.as_ref().unwrap();
                    self.files.get_mut(name).unwrap().truncate(a[2] as usize);
                }
                self.opened = None;
                self.done(0, 0);
            }
            8 => {
                let name = self.text(a[1]);
                self.files.remove(&name);
                self.done(0, 0);
            }
            9 => {
                let packet = a[0];
                let code = self.word(packet) & 0xffff;
                let payload = self.word(packet + 8);
                let details = self.word(payload + 4);
                if code == 100 {
                    let pattern = self.text(payload + 40);
                    self.scan = self
                        .files
                        .iter()
                        .filter(|(n, _)| {
                            pattern == "*.*" || n.rsplit('\\').next().unwrap() == pattern
                        })
                        .map(|(n, d)| (n.clone(), d.clone(), 0x20))
                        .collect();
                    self.scan.reverse();
                } else if code == 102 {
                    self.scan = vec![("A:\\DCIM".into(), Vec::new(), 0x10)];
                } else {
                    assert!(code == 101 || code == 103)
                }
                if let Some((name, data, attributes)) = self.scan.pop() {
                    let mut raw = vec![0; 120];
                    let n = name.rsplit('\\').next().unwrap().as_bytes();
                    raw[..n.len()].copy_from_slice(n);
                    raw[59] = attributes;
                    raw[80..84].copy_from_slice(&(data.len() as u32).to_le_bytes());
                    self.write(details, &raw);
                    self.done(0, 0);
                } else {
                    self.done(6, 0)
                }
            }
            10 => {
                assert_eq!(&a[..2], &[0x9100, 16]);
                let (name, _) = self.opened.clone().unwrap();
                self.opened = Some((name, a[2] as usize));
                self.done(0, 0);
            }
            _ => panic!("Unexpected stock call {target}"),
        }
        self.put(REQUEST, 0);
        Ok(())
    }
}
struct Endpoint(Arc<Mutex<Camera>>);
impl Peer for Endpoint {
    fn control(&mut self, kind: RequestKind, envelope: [u8; 12]) -> Result<()> {
        if kind == RequestKind::Open {
            self.0.lock().unwrap().reply = vec![42, 0, 0, 0, 0, 0, 1, 0];
        }
        if kind == RequestKind::ReadData {
            let mut c = self.0.lock().unwrap();
            let offset = u32::from_be_bytes(envelope[2..6].try_into().unwrap());
            let n = u32::from_be_bytes(envelope[6..10].try_into().unwrap());
            assert!(offset + n <= c.word(OUTPUT + 4));
            let address = c.word(OUTPUT) + offset;
            c.reply = c.read(address, n as usize);
        }
        Ok(())
    }
    fn write(&mut self, raw: &[u8]) -> Result<()> {
        let mut c = self.0.lock().unwrap();
        let command = u32_at(raw, 0);
        match command {
            0x150000 => {
                let text = if u32_at(raw, 16) == 4 { "Model" } else { "1" };
                c.reply = raw[..16].to_vec();
                c.reply.extend(
                    text.encode_utf16()
                        .chain(Some(0))
                        .flat_map(u16::to_le_bytes),
                );
            }
            0x200001 => {
                let function = u32_at(raw, 16);
                let a = u32_at(raw, 28);
                let n = u32_at(raw, 32) as usize;
                c.reply = raw[..36].to_vec();
                match function {
                    2 => {
                        let data = c.read(a, n);
                        c.reply.extend(data);
                    }
                    3 => {
                        c.mutations += 1;
                        c.write(a, &raw[36..36 + n]);
                        if a == 0x40104 && !c.triggered {
                            c.mailbox();
                        }
                    }
                    _ => panic!("Unexpected function {function}"),
                }
            }
            0x450006 => {
                if c.triggered {
                    assert_eq!(c.word(SLOT), 0x9004);
                    c.mailbox();
                } else {
                    c.query()?;
                }
                c.reply = raw.to_vec();
            }
            _ => panic!("Unexpected command {command:#x}"),
        }
        Ok(())
    }
    fn read(&mut self, maximum: usize) -> Result<Vec<u8>> {
        let c = self.0.lock().unwrap();
        assert!(c.reply.len() <= maximum);
        Ok(c.reply.clone())
    }
}
fn profile() -> FirmwareCard {
    FirmwareCard {
        schema_uri: fujimod_catalog_card::SCHEMA_URI.into(),
        schema: 1,
        firmware_id: "model-1".into(),
        product: "Model".into(),
        internal_version: "1".into(),
        code_checks: vec![],
        service: None,
        capture_busy: vec![],
        mechanism: Mechanism::StockSdk(Box::new(StockSdk {
            callback_table_pointer: 0x1000,
            callback_offset: 12,
            stock_callback: 0x8000,
            table_bytes: 16,
            table_sha256: format!("{:x}", Sha256::digest(words(&[0, 0, 0, 0x8000]))),
            query_output: OUTPUT,
            bulk_source: Some(OUTPUT),
            dispatcher: 0x9000,
            request: REQUEST,
            completion: 0x9100,
            status: STATUS,
            value: VALUE,
            error: ERROR,
            pool_id: 0x6000,
            pool_begin: 0x10000,
            pool_bytes: 0x10000,
            allocate: 1,
            release: 2,
            cache: 3,
            sdk_table_cell: 0x6100,
            sdk_table: 0x7000,
            drive_map: 0x6200,
            ui_address: 0x6300,
            normal_ui: 3,
            ui_mode_bytes: 4,
            open: 4,
            read: 5,
            write: 6,
            close: 7,
            seek: 10,
            unlink: 8,
            send: 9,
            list_first_code: 100,
            list_next_code: 101,
            directory_first_code: 102,
            directory_next_code: 103,
            receiver_cell: 0x6400,
            directory_context_bytes: 120,
            directory_attribute_offset: 59,
            directory_size_offset: 80,
            directory_size_bytes: 8,
            chunk_bytes: 64,
            end_of_directory_status: 6,
        })),
    }
}
fn camera() -> Arc<Mutex<Camera>> {
    let mut c = Camera::default();
    for (a, v) in [
        (0x1000, TABLE),
        (SLOT, 0x8000),
        (0x6000, 9),
        (0x6100, 0x7000),
        (0x6300, 3),
        (0x6400, 20),
        (STATUS, 12),
        (VALUE, 34),
        (ERROR, 56),
    ] {
        c.put(a, v)
    }
    c.files.insert("A:\\OLD.BIN".into(), vec![1, 2]);
    Arc::new(Mutex::new(c))
}
fn limits() -> DebugMemoryLimits {
    DebugMemoryLimits {
        read: NonZeroU32::new(256).unwrap(),
        write: NonZeroU32::new(256).unwrap(),
    }
}

#[test]
fn installed_report_service_uses_the_same_file_operations_and_preserves_source_pointer() {
    block_on(async {
        let camera = camera();
        {
            let mut c = camera.lock().unwrap();
            let descriptor = words(&[
                0x314c4946, 2, 123, 0x40100, 0x40104, 0x40108, 0x4010c, 0x40110, 0x40200, 0x41000,
                0x40114, 0x40118, 0x4011c, 0x40120, 0, 0,
            ]);
            c.write(0x40000, &descriptor);
            c.put(0x40100, 64);
            c.put(0x4011c, u32::MAX);
            c.put(0x40120, 0x1234);
        }
        let mut p = profile();
        p.mechanism = Mechanism::Mailbox {
            search_address: 0x40000,
            search_bytes: 0x4000,
            address_alias: 0,
            build: Some(123),
        };
        let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
            .await
            .unwrap();
        let Response::Entries(entries) = execute(
            &mut session,
            limits(),
            &p,
            Request::List {
                pattern: "A:\\*.*".into(),
            },
        )
        .await
        .unwrap() else {
            panic!()
        };
        assert_eq!(entries.len(), 1);
        execute(
            &mut session,
            limits(),
            &p,
            Request::Write {
                path: "A:\\OLD.BIN".into(),
                data: vec![8, 9],
            },
        )
        .await
        .unwrap();
        assert_eq!(camera.lock().unwrap().word(0x40120), 0x1234);
        let Response::Bytes(data) = execute(
            &mut session,
            limits(),
            &p,
            Request::Read {
                path: "A:\\OLD.BIN".into(),
                max_bytes: 2,
            },
        )
        .await
        .unwrap() else {
            panic!()
        };
        assert_eq!(data, vec![8, 9]);
        execute(
            &mut session,
            limits(),
            &p,
            Request::Delete {
                path: "A:\\OLD.BIN".into(),
            },
        )
        .await
        .unwrap();
        assert!(camera.lock().unwrap().files.is_empty());
    })
}

#[test]
fn camera_without_installed_file_service_reports_no_file_service() {
    block_on(async {
        let camera = camera();
        let mut p = profile();
        p.mechanism = Mechanism::Mailbox {
            search_address: 0x40000,
            search_bytes: 0x4000,
            address_alias: 0,
            build: Some(123),
        };
        let mut session = peer_session(Endpoint(camera), 8192, None).await.unwrap();
        let result = execute(
            &mut session,
            limits(),
            &p,
            Request::List {
                pattern: "A:\\*.*".into(),
            },
        )
        .await;
        assert!(matches!(result, Err(Error::NoFileService)));
    });
}

#[test]
fn owned_range_read_is_one_operation_and_preserves_eof_and_closed_handles() {
    block_on(async {
        let camera = camera();
        {
            let mut c = camera.lock().unwrap();
            c.write(
                0x40000,
                &words(&[
                    0x314c4946, 3, 123, 0x40100, 0x40104, 0x40108, 0x4010c, 0x40110, 0x40200,
                    0x41000, 0x40114, 0x40118, 0x4011c, 0x40120, 1, 0,
                ]),
            );
            c.put(0x40100, 64);
            c.put(0x4011c, u32::MAX);
        }
        let mut p = profile();
        p.mechanism = Mechanism::Mailbox {
            search_address: 0x40000,
            search_bytes: 0x4000,
            address_alias: 0,
            build: Some(123),
        };
        let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
            .await
            .unwrap();
        for (offset, expected) in [(1, vec![2]), (2, vec![])] {
            let Response::Bytes(bytes) = execute(
                &mut session,
                limits(),
                &p,
                Request::ReadAt {
                    path: "A:\\OLD.BIN".into(),
                    offset,
                    size: 16,
                },
            )
            .await
            .unwrap() else {
                panic!()
            };
            assert_eq!(bytes, expected);
            assert!(camera.lock().unwrap().opened.is_none());
        }
        assert_eq!(camera.lock().unwrap().word(0x40114), 2);
    })
}

#[test]
fn refused_update_recreates_only_a_confirmed_empty_file() {
    block_on(async {
        for initial in [vec![], vec![7, 8]] {
            let camera = camera();
            {
                let mut c = camera.lock().unwrap();
                c.files.insert("A:\\NEW.BIN".into(), initial.clone());
                c.reject_update = true;
                c.write(
                    0x40000,
                    &words(&[
                        0x314c4946, 3, 123, 0x40100, 0x40104, 0x40108, 0x4010c, 0x40110, 0x40200,
                        0x41000, 0x40114, 0x40118, 0x4011c, 0x40120, 1, 0,
                    ]),
                );
                c.put(0x40100, 64);
                c.put(0x4011c, u32::MAX);
            }
            let mut p = profile();
            p.mechanism = Mechanism::Mailbox {
                search_address: 0x40000,
                search_bytes: 0x4000,
                address_alias: 0,
                build: Some(123),
            };
            let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
                .await
                .unwrap();
            let result = execute(
                &mut session,
                limits(),
                &p,
                Request::WriteAt {
                    path: "A:\\NEW.BIN".into(),
                    offset: 0,
                    data: vec![4, 5, 6],
                },
            )
            .await;
            assert_eq!(result.is_ok(), initial.is_empty());
            let c = camera.lock().unwrap();
            assert_eq!(
                c.files["A:\\NEW.BIN"],
                if initial.is_empty() {
                    vec![4, 5, 6]
                } else {
                    initial.clone()
                }
            );
            assert_eq!(c.files["A:\\OLD.BIN"], vec![1, 2]);
            assert!(c.opened.is_none());
            if initial.is_empty() {
                assert!(c.mailbox_operations.contains(&9));
                assert!(!c.mailbox_operations.contains(&5));
            } else {
                assert!(c.mailbox_operations.contains(&5));
                assert!(!c.mailbox_operations.contains(&9));
            }
        }
    })
}

#[test]
fn shrink_rewrites_a_bounded_prefix_instead_of_leaving_tail_clusters() {
    block_on(async {
        let camera = camera();
        {
            let mut c = camera.lock().unwrap();
            c.files.insert("A:\\OLD.BIN".into(), vec![1, 2]);
            c.write(
                0x40000,
                &words(&[
                    0x314c4946, 3, 123, 0x40100, 0x40104, 0x40108, 0x4010c, 0x40110, 0x40200,
                    0x41000, 0x40114, 0x40118, 0x4011c, 0x40120, 1, 0,
                ]),
            );
            c.put(0x40100, 64);
            c.put(0x4011c, u32::MAX);
        }
        let mut p = profile();
        p.mechanism = Mechanism::Mailbox {
            search_address: 0x40000,
            search_bytes: 0x4000,
            address_alias: 0,
            build: Some(123),
        };
        let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
            .await
            .unwrap();
        execute(
            &mut session,
            limits(),
            &p,
            Request::Shrink {
                path: "A:\\OLD.BIN".into(),
                size: 1,
            },
        )
        .await
        .unwrap();
        let c = camera.lock().unwrap();
        assert_eq!(c.files["A:\\OLD.BIN"], vec![1]);
        assert!(c.opened.is_none());
        for operation in [1, 2, 3, 7, 9, 6] {
            assert!(c.mailbox_operations.contains(&operation));
        }
        assert!(!c.mailbox_operations.contains(&12));
    })
}
fn restored(c: &Camera) {
    assert_eq!(c.word(SLOT), 0x8000);
    assert_eq!(c.read(REQUEST, 36), vec![0; 36]);
    assert_eq!(c.word(STATUS), 12);
    assert_eq!(c.word(VALUE), 34);
    assert_eq!(c.word(ERROR), 56);
    assert!(!c.allocated);
    assert!(c.opened.is_none())
}

#[test]
fn stock_sdk_replaces_reads_lists_and_deletes_with_restoration() {
    block_on(async {
        let camera = camera();
        let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
            .await
            .unwrap();
        let profile = profile();
        let data: Vec<_> = (0..513).map(|n| (n * 37) as u8).collect();
        execute(
            &mut session,
            limits(),
            &profile,
            Request::Write {
                path: "A:\\NEW.BIN".into(),
                data: data.clone(),
            },
        )
        .await
        .unwrap();
        restored(&camera.lock().unwrap());
        let Response::Bytes(got) = execute(
            &mut session,
            limits(),
            &profile,
            Request::Read {
                path: "A:\\NEW.BIN".into(),
                max_bytes: 513,
            },
        )
        .await
        .unwrap() else {
            panic!()
        };
        assert_eq!(got, data);
        restored(&camera.lock().unwrap());
        let Response::Entries(entries) = execute(
            &mut session,
            limits(),
            &profile,
            Request::List {
                pattern: "A:\\*.*".into(),
            },
        )
        .await
        .unwrap() else {
            panic!()
        };
        assert_eq!(entries.len(), 2);
        assert!(entries.contains(&Entry {
            name: "NEW.BIN".into(),
            bytes: 513
        }));
        restored(&camera.lock().unwrap());
        execute(
            &mut session,
            limits(),
            &profile,
            Request::Delete {
                path: "A:\\OLD.BIN".into(),
            },
        )
        .await
        .unwrap();
        assert!(!camera.lock().unwrap().files.contains_key("A:\\OLD.BIN"));
        restored(&camera.lock().unwrap());
        execute(
            &mut session,
            limits(),
            &profile,
            Request::Delete {
                path: "A:\\MISSING.BIN".into(),
            },
        )
        .await
        .unwrap();
        restored(&camera.lock().unwrap());
    })
}

#[test]
fn short_write_closes_and_releases_but_uncertain_callback_fences() {
    block_on(async {
        for failure in ["short", "lost"] {
            let camera = camera();
            camera.lock().unwrap().failure = Some(failure);
            let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
                .await
                .unwrap();
            assert!(
                execute(
                    &mut session,
                    limits(),
                    &profile(),
                    Request::Write {
                        path: "A:\\NEW.BIN".into(),
                        data: vec![3; 9]
                    }
                )
                .await
                .is_err()
            );
            if failure == "short" {
                restored(&camera.lock().unwrap());
                assert_eq!(session.state(), SessionState::Ready)
            } else {
                assert_eq!(session.state(), SessionState::CompletionUnknown);
                assert_eq!(camera.lock().unwrap().word(SLOT), 0x9000)
            }
        }
    })
}

#[test]
fn a_one_byte_mode_ignores_the_rest_of_its_word() {
    block_on(async {
        // The X-T4 REC word is 0x10303: the mode is byte 0, byte 1 and the
        // upper half belong to other state.
        let mut narrow = profile();
        let Mechanism::StockSdk(sdk) = &mut narrow.mechanism else {
            panic!()
        };
        sdk.ui_mode_bytes = 1;
        narrow.validate().unwrap();
        for (word, narrow_ok, wide_ok) in [
            (0x10303, true, false),
            (0x0303, true, false),
            (0x10309, false, false),
            (3, true, true),
        ] {
            for (card, expected) in [(&narrow, narrow_ok), (&profile(), wide_ok)] {
                let camera = camera();
                camera.lock().unwrap().put(0x6300, word);
                let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
                    .await
                    .unwrap();
                let result = execute(
                    &mut session,
                    limits(),
                    card,
                    Request::Read {
                        path: "A:\\OLD.BIN".into(),
                        max_bytes: 1,
                    },
                )
                .await;
                let refused = result
                    .err()
                    .is_some_and(|e| e.to_string().contains("normal REC"));
                assert_eq!(!refused, expected, "word {word:#x}");
            }
        }
        let mut invalid = narrow.clone();
        let Mechanism::StockSdk(sdk) = &mut invalid.mechanism else {
            panic!()
        };
        sdk.ui_mode_bytes = 3;
        assert!(invalid.validate().is_err());
    })
}

#[test]
fn wrong_mode_and_oversize_read_fail_without_success_receipts() {
    block_on(async {
        let camera = camera();
        camera.lock().unwrap().put(0x6300, 9);
        let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
            .await
            .unwrap();
        assert!(
            execute(
                &mut session,
                limits(),
                &profile(),
                Request::Delete {
                    path: "A:\\OLD.BIN".into()
                }
            )
            .await
            .is_err()
        );
        assert_eq!(camera.lock().unwrap().mutations, 0);
        camera.lock().unwrap().put(0x6300, 3);
        assert!(
            execute(
                &mut session,
                limits(),
                &profile(),
                Request::Read {
                    path: "A:\\OLD.BIN".into(),
                    max_bytes: 1
                }
            )
            .await
            .is_err()
        );
        restored(&camera.lock().unwrap());
    })
}

#[test]
fn mounted_sdk_amortizes_reservation_and_random_io_preserves_file_tail() {
    block_on(async {
        let camera = camera();
        camera
            .lock()
            .unwrap()
            .files
            .insert("A:\\OLD.BIN".into(), (0..=255).cycle().take(4096).collect());
        let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
            .await
            .unwrap();
        let profile = profile();
        let mut volume = Volume::attach(&mut session, limits(), &profile, None, None)
            .await
            .unwrap();
        assert_eq!(camera.lock().unwrap().allocations, 1);
        for offset in [77, 203, 12] {
            let Response::Bytes(data) = volume
                .execute(Request::ReadAt {
                    path: "A:\\OLD.BIN".into(),
                    offset,
                    size: 3,
                })
                .await
                .unwrap()
            else {
                panic!()
            };
            assert_eq!(data, [offset as u8, (offset + 1) as u8, (offset + 2) as u8]);
        }
        volume
            .execute(Request::WriteAt {
                path: "A:\\OLD.BIN".into(),
                offset: 19,
                data: b"new".to_vec(),
            })
            .await
            .unwrap();
        {
            let c = camera.lock().unwrap();
            assert_eq!(&c.files["A:\\OLD.BIN"][19..22], b"new");
            assert_eq!(c.files["A:\\OLD.BIN"].len(), 4096);
            assert_eq!(c.files["A:\\OLD.BIN"][22], 22);
            assert_eq!(c.allocations, 1);
            assert!(c.allocated);
        }
        let Response::Directory(entries) = volume
            .execute(Request::ReadDirectory {
                path: "A:\\".into(),
            })
            .await
            .unwrap()
        else {
            panic!()
        };
        assert!(entries.iter().any(|e| e.name == "DCIM" && e.directory));
        assert!(entries.iter().any(|e| e.name == "OLD.BIN" && !e.directory));
        volume
            .execute(Request::Shrink {
                path: "A:\\OLD.BIN".into(),
                size: 23,
            })
            .await
            .unwrap();
        assert_eq!(camera.lock().unwrap().files["A:\\OLD.BIN"].len(), 23);
        volume.close().await.unwrap();
        restored(&camera.lock().unwrap());
    });
}

#[test]
fn mounted_sdk_retains_uncertain_allocation_and_refuses_further_work() {
    block_on(async {
        let camera = camera();
        let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
            .await
            .unwrap();
        let profile = profile();
        let mut volume = Volume::attach(&mut session, limits(), &profile, None, None)
            .await
            .unwrap();
        camera.lock().unwrap().failure = Some("lost");
        assert!(
            volume
                .execute(Request::ReadAt {
                    path: "A:\\OLD.BIN".into(),
                    offset: 0,
                    size: 1
                })
                .await
                .is_err()
        );
        assert!(volume.read_memory(0x1000, 4).await.is_err());
        assert!(volume.close().await.is_err());
        assert!(camera.lock().unwrap().allocated);
        assert_eq!(session.state(), SessionState::CompletionUnknown);
    });
}

#[test]
fn sdk_delegates_only_owned_file_payloads_to_the_upload_accelerator() {
    struct UploadBuffer {
        camera: Arc<Mutex<Camera>>,
        writes: Arc<Mutex<Vec<(u32, u32)>>>,
    }
    impl BufferIo for UploadBuffer {
        fn admits_write(&self, _: u32, _: u32, _: u32) -> bool {
            true
        }
        fn admits(&self, _: u32, _: u32) -> bool {
            false
        }
        fn read<'a>(
            &'a mut self,
            _: &'a mut Session,
            _: u32,
            _: u32,
        ) -> crate::emulator::EndpointFuture<'a, Result<Vec<u8>>> {
            Box::pin(async { unreachable!() })
        }
        fn write_owned<'a>(
            &'a mut self,
            _: &'a mut Session,
            address: u32,
            data: &'a [u8],
            capacity: u32,
        ) -> crate::emulator::EndpointFuture<'a, Result<bool>> {
            Box::pin(async move {
                assert_eq!(address % 32, 0);
                assert!(data.len() <= capacity as usize);
                self.writes.lock().unwrap().push((address, capacity));
                let mut camera = self.camera.lock().unwrap();
                assert_eq!(
                    camera.cache_calls, 1,
                    "cached aliases must be cleaned before DMA"
                );
                camera.write(address, data);
                Ok(true)
            })
        }
    }
    block_on(async {
        let camera = camera();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let mut upload = UploadBuffer {
            camera: camera.clone(),
            writes: writes.clone(),
        };
        let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
            .await
            .unwrap();
        let profile = profile();
        let mut volume = Volume::attach(&mut session, limits(), &profile, Some(&mut upload), None)
            .await
            .unwrap();
        volume
            .execute(Request::WriteAt {
                path: "A:\\OLD.BIN".into(),
                offset: 1,
                data: b"XYZ".to_vec(),
            })
            .await
            .unwrap();
        volume.close().await.unwrap();
        assert_eq!(
            &camera.lock().unwrap().files["A:\\OLD.BIN"],
            &[1, b'X', b'Y', b'Z']
        );
        assert_eq!(
            writes.lock().unwrap().len(),
            1,
            "control publications never use the payload uploader"
        );
        assert_eq!(
            camera.lock().unwrap().cache_calls,
            2,
            "post-transfer sync precedes SDK consumption"
        );
        restored(&camera.lock().unwrap());
    });
}

#[test]
fn bounded_requests_accept_the_mount_transfer_size_and_refuse_larger_or_overflowing_ranges() {
    for size in [1, MAX_REQUEST_BYTES] {
        assert!(
            validate_request(&Request::ReadAt {
                path: "A:\\F.BIN".into(),
                offset: 0,
                size
            })
            .is_ok()
        );
        assert!(
            validate_request(&Request::WriteAt {
                path: "A:\\F.BIN".into(),
                offset: 0,
                data: vec![0; size as usize]
            })
            .is_ok()
        );
    }
    for (offset, size) in [(0, MAX_REQUEST_BYTES + 1), (u32::MAX, 1)] {
        assert!(
            validate_request(&Request::ReadAt {
                path: "A:\\F.BIN".into(),
                offset,
                size
            })
            .is_err()
        );
    }
}
#[test]
fn directory_size_width_is_explicit_and_geometry_is_checked() {
    let mut p = profile();
    let Mechanism::StockSdk(sdk) = &mut p.mechanism else {
        panic!()
    };
    let mut value = serde_json::to_value(&**sdk).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .remove("directory_size_bytes");
    assert!(serde_json::from_value::<StockSdk>(value).is_err());
    sdk.directory_size_bytes = 4;
    p.validate().unwrap();
    let Mechanism::StockSdk(sdk) = &mut p.mechanism else {
        panic!()
    };
    sdk.directory_size_bytes = 3;
    assert!(p.validate().is_err());
    let Mechanism::StockSdk(sdk) = &mut p.mechanism else {
        panic!()
    };
    sdk.directory_size_bytes = 4;
    sdk.directory_size_offset = u32::MAX;
    assert!(p.validate().is_err());
}

#[test]
fn owned_helper_groups_publication_and_skips_only_a_short_final_page() {
    block_on(async {
        let camera = camera();
        {
            let mut c = camera.lock().unwrap();
            c.triggered = true;
            c.write(
                0x40000,
                &words(&[
                    0x314c4946, 3, 123, 0x40100, 0x40104, 0x40108, 0x4010c, 0x40110, 0x40200,
                    0x41000, 0x40114, 0x40118, 0x4011c, 0x40120, 1, 0,
                ]),
            );
            c.put(0x40100, 64);
            c.put(0x4011c, u32::MAX);
            c.put(OUTPUT, 42);
            c.files.insert("A:\\SECOND.BIN".into(), vec![3]);
            c.files.insert("A:\\THIRD.BIN".into(), vec![4]);
        }
        let mut p = profile();
        p.mechanism = Mechanism::Mailbox {
            search_address: 0x40000,
            search_bytes: 0x4000,
            address_alias: 0,
            build: Some(123),
        };
        let mut session = peer_session(Endpoint(camera.clone()), 8192, None)
            .await
            .unwrap();
        let before = session.round_trips();
        let mut volume = Volume::attach(&mut session, limits(), &p, None, Some(0x40000))
            .await
            .unwrap();
        volume
            .set_query_trigger(QueryTrigger {
                slot: SLOT,
                stock: 0x8000,
                outputs: OUTPUT,
                entry: 0x9004,
                argument: 0x40000,
            })
            .unwrap();
        let Response::Entries(entries) = volume
            .execute(Request::List {
                pattern: "A:\\*.*".into(),
            })
            .await
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(entries.len(), 3);
        // Per page: idle, publish, guarded query, completion, data. One
        // final idle check. The first two rows leave only 16 bytes free.
        let Response::Bytes(data) = volume
            .execute(Request::ReadAt {
                path: "A:\\OLD.BIN".into(),
                offset: 1,
                size: 1,
            })
            .await
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(data, [2]);
        volume.close().await.unwrap();
        // Attach, two listing pages, range read and close.
        assert_eq!(session.round_trips() - before, 4 + 11 + 6 + 1);
        let c = camera.lock().unwrap();
        assert_eq!(c.mailbox_operations, [8, 8, 14]);
        assert_eq!(c.word(SLOT), 0x8000);
        assert_eq!(c.word(OUTPUT), 42);
        assert_eq!(c.word(0x4011c), u32::MAX);
    });
}
