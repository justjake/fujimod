//! Bounded exFAT formatter and directory/cluster helpers for `fat`.

use super::{DirEntry, MAX_ENTRIES, Options, err, put16, put32, u16_at, u32_at};
use fujimod_emulator_devices::parts::sd_card::Card;
use std::collections::{BTreeMap, BTreeSet};

const FAT_OFFSET: u32 = 24;
const SECTOR_BYTES: usize = 512;

fn put64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn boot_checksum(sectors_0_to_10: &[u8]) -> u32 {
    let mut sum = 0u32;
    for (idx, &byte) in sectors_0_to_10.iter().enumerate() {
        if matches!(idx, 106 | 107 | 112) {
            continue;
        }
        sum = sum.rotate_right(1).wrapping_add(byte as u32);
    }
    sum
}

fn table_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    for &byte in data {
        sum = sum.rotate_right(1).wrapping_add(byte as u32);
    }
    sum
}

fn entry_set_checksum(entry_set: &[u8]) -> u16 {
    let mut sum = 0u16;
    for (idx, &byte) in entry_set.iter().enumerate() {
        if matches!(idx, 2 | 3) {
            continue;
        }
        sum = sum.rotate_right(1).wrapping_add(byte as u16);
    }
    sum
}

fn name_hash(name: &str) -> u16 {
    let mut sum = 0u16;
    for ch in name.chars() {
        let up = ch.to_ascii_uppercase() as u16;
        for byte in up.to_le_bytes() {
            sum = sum.rotate_right(1).wrapping_add(byte as u16);
        }
    }
    sum
}

fn upcase_table() -> Vec<u8> {
    let mut table = vec![0u8; 256];
    for code in 0u16..128 {
        let mapped = if (b'a' as u16..=b'z' as u16).contains(&code) {
            code - 32
        } else {
            code
        };
        put16(&mut table, code as usize * 2, mapped);
    }
    table
}

fn entry_set(
    name: &str,
    first_cluster: u32,
    data_length: u64,
    attributes: u16,
) -> Result<Vec<u8>, String> {
    let utf16: Vec<u16> = name.encode_utf16().collect();
    let char_count = utf16.len();
    if char_count == 0 || char_count > 255 {
        return err("Invalid exFAT filename length");
    }
    let name_entries = char_count.div_ceil(15);
    let mut buf = vec![0u8; (2 + name_entries) * 32];
    buf[0] = 0x85;
    buf[1] = (1 + name_entries) as u8;
    put16(&mut buf, 4, attributes);

    buf[32] = 0xC0;
    buf[33] = 0x01; // AllocationPossible
    buf[35] = char_count as u8;
    put16(&mut buf, 36, name_hash(name));
    put64(&mut buf, 40, data_length);
    put32(&mut buf, 52, first_cluster);
    put64(&mut buf, 56, data_length);

    for (chunk_idx, chunk) in utf16.chunks(15).enumerate() {
        let base = (2 + chunk_idx) * 32;
        buf[base] = 0xC1;
        for (i, &unit) in chunk.iter().enumerate() {
            put16(&mut buf, base + 2 + i * 2, unit);
        }
    }
    let checksum = entry_set_checksum(&buf);
    put16(&mut buf, 2, checksum);
    Ok(buf)
}

fn volume_label_entry(label: &str) -> [u8; 32] {
    let mut entry = [0u8; 32];
    entry[0] = 0x83;
    let utf16: Vec<u16> = label.encode_utf16().collect();
    entry[1] = utf16.len() as u8;
    for (i, &unit) in utf16.iter().take(11).enumerate() {
        put16(&mut entry, 2 + i * 2, unit);
    }
    entry
}

fn bitmap_entry(first_cluster: u32, data_length: u64) -> [u8; 32] {
    let mut entry = [0u8; 32];
    entry[0] = 0x81;
    put32(&mut entry, 20, first_cluster);
    put64(&mut entry, 24, data_length);
    entry
}

fn upcase_entry(checksum: u32, first_cluster: u32, data_length: u64) -> [u8; 32] {
    let mut entry = [0u8; 32];
    entry[0] = 0x82;
    put32(&mut entry, 4, checksum);
    put32(&mut entry, 20, first_cluster);
    put64(&mut entry, 24, data_length);
    entry
}

struct ExfatDir {
    clusters: Vec<u32>,
    bytes: Vec<u8>,
    used_entries: usize,
}

impl ExfatDir {
    fn new(cluster: u32, cluster_bytes: usize) -> Self {
        Self {
            clusters: vec![cluster],
            bytes: vec![0; cluster_bytes],
            used_entries: 0,
        }
    }

    fn push_raw(
        &mut self,
        record: &[u8],
        cluster_bytes: usize,
        next: &mut u32,
        cluster_count: u32,
        fat: &mut BTreeMap<u32, u32>,
    ) -> Result<(), String> {
        let count = record.len() / 32;
        let cap = self.bytes.len() / 32;
        if self.used_entries + count > cap {
            if *next as u64 > cluster_count as u64 + 1 {
                return err("Directories exceed exFAT volume");
            }
            let prev = *self.clusters.last().unwrap();
            let new_cluster = *next;
            *next += 1;
            fat.insert(prev, new_cluster);
            fat.insert(new_cluster, u32::MAX);
            self.clusters.push(new_cluster);
            self.bytes.resize(self.bytes.len() + cluster_bytes, 0);
        }
        let offset = self.used_entries * 32;
        self.bytes[offset..offset + record.len()].copy_from_slice(record);
        self.used_entries += count;
        Ok(())
    }
}

pub(super) fn format<T: AsRef<[u8]>>(
    card: &mut Card,
    options: &Options,
    normalized: &[String],
    read_only: &BTreeSet<String>,
    files: &[(String, T)],
) -> Result<(), String> {
    if !options.sectors_per_cluster.is_power_of_two()
        || options.sectors_per_cluster > 128
        || options.partition_start == 0
        || options.partition_start >= options.sectors
        || options.label.len() > 11
        || !options.label.is_ascii()
    {
        return err("Invalid exFAT format geometry or label");
    }
    let spc = options.sectors_per_cluster as u32;
    let start = options.partition_start;
    let total = options.sectors - start;
    let clusters_est = total
        .checked_sub(FAT_OFFSET)
        .ok_or("exFAT boot region exceeds partition")?
        / spc;
    let fat_length_est = ((clusters_est as u64 + 2) * 4).div_ceil(SECTOR_BYTES as u64) as u32;
    let heap_offset = FAT_OFFSET + fat_length_est;
    let cluster_count = total
        .checked_sub(heap_offset)
        .ok_or("exFAT FAT exceeds partition")?
        / spc;
    if cluster_count < 4 {
        return err("Volume too small for exFAT");
    }
    let fat_length = ((cluster_count as u64 + 2) * 4).div_ceil(SECTOR_BYTES as u64) as u32;

    let cluster_bytes = spc as usize * SECTOR_BYTES;
    let bitmap_bytes = (cluster_count as usize).div_ceil(8);
    let bitmap_clusters = bitmap_bytes.div_ceil(cluster_bytes) as u32;
    let upcase = upcase_table();
    let upcase_clusters = upcase.len().div_ceil(cluster_bytes) as u32;
    let upcase_cluster = 2 + bitmap_clusters;
    let root_cluster = upcase_cluster + upcase_clusters;
    if root_cluster as u64 >= cluster_count as u64 + 2 {
        return err("Volume too small for exFAT metadata");
    }

    let mut mbr = [0u8; SECTOR_BYTES];
    mbr[450] = 0x07;
    mbr[447..450].copy_from_slice(&[0xfe, 0xff, 0xff]);
    mbr[451..454].copy_from_slice(&[0xfe, 0xff, 0xff]);
    put32(&mut mbr, 454, start);
    put32(&mut mbr, 458, total);
    mbr[510..].copy_from_slice(&[0x55, 0xaa]);
    card.write_bytes(0, &mbr)?;

    let mut boot = vec![0u8; 12 * SECTOR_BYTES];
    boot[..3].copy_from_slice(&[0xeb, 0x76, 0x90]);
    boot[3..11].copy_from_slice(b"EXFAT   ");
    put64(&mut boot, 64, start as u64);
    put64(&mut boot, 72, total as u64);
    put32(&mut boot, 80, FAT_OFFSET);
    put32(&mut boot, 84, fat_length);
    put32(&mut boot, 88, heap_offset);
    put32(&mut boot, 92, cluster_count);
    put32(&mut boot, 96, root_cluster);
    put32(&mut boot, 100, 0x70707070);
    put16(&mut boot, 104, 0x0100);
    boot[108] = 9;
    boot[109] = spc.trailing_zeros() as u8;
    boot[110] = 1;
    boot[111] = 0x80;
    boot[112] = 0xff;
    boot[510..512].copy_from_slice(&[0x55, 0xaa]);
    for sector in 1..9 {
        let base = sector * SECTOR_BYTES;
        boot[base + 510..base + 512].copy_from_slice(&[0x55, 0xaa]);
    }
    let vbr_sum = boot_checksum(&boot[..11 * SECTOR_BYTES]);
    for i in 0..128 {
        put32(&mut boot, 11 * SECTOR_BYTES + i * 4, vbr_sum);
    }
    for copy_offset in [0u32, 12] {
        card.write_bytes((start + copy_offset) as u64 * SECTOR_BYTES as u64, &boot)?;
    }

    let mut fat = BTreeMap::from([(0u32, 0xfffffff8u32), (1u32, u32::MAX)]);
    for c in 2..upcase_cluster {
        fat.insert(
            c,
            if c + 1 < upcase_cluster {
                c + 1
            } else {
                u32::MAX
            },
        );
    }
    for c in upcase_cluster..root_cluster {
        fat.insert(
            c,
            if c + 1 < root_cluster {
                c + 1
            } else {
                u32::MAX
            },
        );
    }
    fat.insert(root_cluster, u32::MAX);

    let mut next = root_cluster + 1;
    let mut root = ExfatDir::new(root_cluster, cluster_bytes);
    if !options.label.is_empty() {
        root.push_raw(
            &volume_label_entry(&options.label),
            cluster_bytes,
            &mut next,
            cluster_count,
            &mut fat,
        )?;
    }
    root.push_raw(
        &bitmap_entry(2, bitmap_bytes as u64),
        cluster_bytes,
        &mut next,
        cluster_count,
        &mut fat,
    )?;
    root.push_raw(
        &upcase_entry(table_checksum(&upcase), upcase_cluster, upcase.len() as u64),
        cluster_bytes,
        &mut next,
        cluster_count,
        &mut fat,
    )?;

    let mut dirs = BTreeMap::from([(String::new(), root)]);
    for (path, (_, payload)) in normalized.iter().zip(files) {
        let mut parts: Vec<_> = path.split('/').collect();
        let leaf = parts.pop().unwrap();
        let mut parent = String::new();
        for part in parts {
            let current = if parent.is_empty() {
                part.to_owned()
            } else {
                format!("{parent}/{part}")
            };
            if !dirs.contains_key(&current) {
                if next as u64 > cluster_count as u64 + 1 {
                    return err("Directories exceed exFAT volume");
                }
                let cluster = next;
                next += 1;
                fat.insert(cluster, u32::MAX);
                let rec = entry_set(part, cluster, cluster_bytes as u64, 0x10)?;
                dirs.get_mut(&parent).unwrap().push_raw(
                    &rec,
                    cluster_bytes,
                    &mut next,
                    cluster_count,
                    &mut fat,
                )?;
                dirs.insert(current.clone(), ExfatDir::new(cluster, cluster_bytes));
            }
            parent = current;
        }
        let data = payload.as_ref();
        let count = data.len().div_ceil(cluster_bytes) as u32;
        let first = if count == 0 { 0 } else { next };
        if next as u64 + count as u64 > cluster_count as u64 + 2 {
            return err("Files exceed exFAT volume");
        }
        for cluster in next..next + count {
            fat.insert(
                cluster,
                if cluster + 1 < next + count {
                    cluster + 1
                } else {
                    u32::MAX
                },
            );
        }
        let attr = 0x20 | u16::from(read_only.contains(path));
        let rec = entry_set(leaf, first, data.len() as u64, attr)?;
        dirs.get_mut(&parent).unwrap().push_raw(
            &rec,
            cluster_bytes,
            &mut next,
            cluster_count,
            &mut fat,
        )?;
        if count > 0 {
            for (i, chunk) in data.chunks(65536 * SECTOR_BYTES).enumerate() {
                card.write_bytes(
                    (start + heap_offset + (first - 2) * spc) as u64 * SECTOR_BYTES as u64
                        + (i * 65536 * SECTOR_BYTES) as u64,
                    chunk,
                )?;
            }
        }
        next += count;
    }

    let allocated_clusters = next - 2;
    if allocated_clusters > cluster_count {
        return err("Files exceed exFAT volume");
    }

    let mut bitmap = vec![0u8; bitmap_clusters as usize * cluster_bytes];
    for c in 0..allocated_clusters as usize {
        bitmap[c / 8] |= 1 << (c % 8);
    }
    card.write_bytes((start + heap_offset) as u64 * SECTOR_BYTES as u64, &bitmap)?;
    card.write_bytes(
        (start + heap_offset + (upcase_cluster - 2) * spc) as u64 * SECTOR_BYTES as u64,
        &upcase,
    )?;

    for dir in dirs.into_values() {
        for (idx, cluster) in dir.clusters.into_iter().enumerate() {
            let slice = &dir.bytes[idx * cluster_bytes..(idx + 1) * cluster_bytes];
            card.write_bytes(
                (start + heap_offset + (cluster - 2) * spc) as u64 * SECTOR_BYTES as u64,
                slice,
            )?;
        }
    }

    let mut fat_sectors_data = BTreeMap::<u32, [u8; SECTOR_BYTES]>::new();
    for (cluster, value) in fat {
        let sector = cluster / 128;
        let offset = (cluster % 128 * 4) as usize;
        let buf = fat_sectors_data.entry(sector).or_insert([0; SECTOR_BYTES]);
        put32(buf, offset, value);
    }
    for (sector, buf) in fat_sectors_data {
        card.write_bytes(
            (start + FAT_OFFSET + sector) as u64 * SECTOR_BYTES as u64,
            &buf,
        )?;
    }

    Ok(())
}

pub(super) fn parse_boot(
    card: &Card,
    start: u32,
    count: u32,
) -> Result<(u32, u32, u32, u32, u32, u32), String> {
    let boot = card.sector(start)?;
    if boot[510..] != [0x55, 0xaa] || &boot[3..11] != b"EXFAT   " {
        return err("Unsupported exFAT boot sector");
    }
    let bytes_shift = boot[108];
    let spc_shift = boot[109];
    let fats = boot[110] as u32;
    if bytes_shift != 9 || spc_shift > 7 || !(1..=2).contains(&fats) {
        return err("Unsupported exFAT geometry");
    }
    let spc = 1u32 << spc_shift;
    let volume_len = u64_at(boot, 72);
    let fat_offset = u32_at(boot, 80);
    let fat_length = u32_at(boot, 84);
    let heap_offset = u32_at(boot, 88);
    let cluster_count = u32_at(boot, 92);
    let root = u32_at(boot, 96);
    if volume_len == 0
        || volume_len > count as u64
        || fat_offset < 24
        || fat_length == 0
        || heap_offset < fat_offset + fat_length
        || cluster_count < 4
        || (heap_offset as u64) + (cluster_count as u64) * (spc as u64) > volume_len
        || (fat_length as u64) * 128 < cluster_count as u64 + 2
        || !(2..cluster_count + 2).contains(&root)
    {
        return err("exFAT cluster table out of bounds");
    }
    Ok((
        start + fat_offset,
        start + heap_offset,
        spc,
        fat_length,
        cluster_count,
        root,
    ))
}

pub(super) fn decode_directory_sectors<'a>(
    sectors: impl Iterator<Item = &'a [u8]>,
) -> Result<Vec<DirEntry>, String> {
    let mut entries = Vec::new();
    let mut names = BTreeSet::new();
    let mut pending_attr = 0u16;
    let mut pending_secondary = 0u8;
    let mut pending_seen = 0u8;
    let mut pending_has_stream = false;
    let mut pending_first = 0u32;
    let mut pending_size = 0u64;
    let mut pending_no_fat_chain = false;
    let mut pending_name_len = 0usize;
    let mut pending_utf16 = Vec::<u16>::new();

    for block in sectors {
        for raw in block.as_chunks::<32>().0 {
            let etype = raw[0];
            if etype == 0x00 {
                return Ok(entries);
            }
            if etype & 0x80 == 0 {
                pending_secondary = 0;
                continue;
            }
            match etype {
                0x85 => {
                    pending_secondary = raw[1];
                    pending_seen = 0;
                    pending_has_stream = false;
                    pending_attr = u16_at(raw, 4);
                    pending_utf16.clear();
                }
                0xC0 if pending_secondary > 0 => {
                    pending_seen += 1;
                    pending_has_stream = true;
                    pending_no_fat_chain = raw[1] & 0x02 != 0;
                    pending_name_len = raw[3] as usize;
                    pending_first = u32_at(raw, 20);
                    pending_size = u64_at(raw, 24);
                }
                0xC1 if pending_secondary > 0 && pending_has_stream => {
                    pending_seen += 1;
                    for i in 0..15 {
                        if pending_utf16.len() < pending_name_len {
                            pending_utf16.push(u16_at(raw, 2 + i * 2));
                        }
                    }
                    if pending_seen == pending_secondary {
                        let name = String::from_utf16(&pending_utf16)
                            .map_err(|_| "Invalid UTF-16 in exFAT name")?;
                        if name.is_empty() || !names.insert(name.clone()) {
                            return err("Empty or duplicate exFAT name");
                        }
                        if pending_size > u32::MAX as u64 {
                            return err("exFAT file exceeds 4 GiB reader bound");
                        }
                        entries.push(DirEntry {
                            name,
                            attributes: pending_attr as u8,
                            first: pending_first,
                            size: pending_size as u32,
                            no_fat_chain: pending_no_fat_chain,
                        });
                        pending_secondary = 0;
                        if entries.len() > MAX_ENTRIES {
                            return err("Directory exceeds entry bound");
                        }
                    }
                }
                _ => {
                    pending_secondary = 0;
                }
            }
        }
    }
    Ok(entries)
}
