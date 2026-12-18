// FAT32, the Rust replacement for the desktop's `mkfs.fat -F32 -I -n WINDUSB`
// plus the mounted filesystem the ISO was extracted onto.
//
// Writes a fresh volume in one pass:
//   * `format` lays down the boot sector, FSInfo and empty FATs;
//   * files are streamed one at a time into contiguous clusters
//     (`create_file` -> `FileWriter`), so data goes out in big sequential
//     writes, which is what USB sticks are fastest at;
//   * `finish` places the directories after the data, then writes every
//     directory, both FATs and FSInfo.
// Nothing is read back from the stick, and there is no delete or rewrite:
// this is exactly what building an installer needs.

use std::collections::HashSet;
use std::io::{self, Write};

use crate::block::BlockDevice;
use crate::gpt::Partition;
use crate::util::{dos_datetime_now, put_u16, put_u32, random_bytes};

const EOC: u32 = 0x0FFF_FFFF;
const ATTR_DIR: u8 = 0x10;
const ATTR_ARCHIVE: u8 = 0x20;
const ATTR_VOLUME: u8 = 0x08;
const ATTR_LFN: u8 = 0x0F;
/// Largest file FAT32 can hold.
pub const MAX_FILE_SIZE: u64 = u32::MAX as u64;
/// File data is buffered and written in chunks this big (a multiple of any cluster size).
const CHUNK: usize = 4 << 20;

#[derive(Debug, Clone, Copy)]
pub struct Geometry {
    pub bytes_per_sector: u32,
    pub sectors_per_cluster: u32,
    pub reserved_sectors: u32,
    pub fat_sectors: u32,
    pub total_sectors: u32,
    pub clusters: u32,
    /// First LBA of the partition on the device.
    pub part_lba: u64,
}

impl Geometry {
    pub fn cluster_bytes(&self) -> u64 {
        self.bytes_per_sector as u64 * self.sectors_per_cluster as u64
    }
    fn data_start(&self) -> u64 {
        self.reserved_sectors as u64 + 2 * self.fat_sectors as u64
    }
    fn cluster_lba(&self, c: u32) -> u64 {
        self.part_lba + self.data_start() + (c as u64 - 2) * self.sectors_per_cluster as u64
    }

    /// Same cluster sizes Windows and mkfs.fat pick for FAT32.
    pub fn compute(part: Partition, bytes_per_sector: u32) -> io::Result<Geometry> {
        let bs = bytes_per_sector as u64;
        let total = part.block_count.min(u32::MAX as u64);
        let size = total * bs;
        let mut cluster_bytes: u64 = match size {
            s if s <= 260 << 20 => 512,
            s if s <= 8 << 30 => 4096,
            s if s <= 16 << 30 => 8192,
            s if s <= 32 << 30 => 16384,
            _ => 32768,
        };
        cluster_bytes = cluster_bytes.max(bs);
        loop {
            let spc = cluster_bytes / bs;
            let base_reserved = 32u64;
            // Smallest FAT that covers every cluster it leaves room for.
            let mut fat = 1u64;
            loop {
                let clusters = (total.saturating_sub(base_reserved + 2 * fat)) / spc;
                let need = ((clusters + 2) * 4).div_ceil(bs);
                if need <= fat {
                    break;
                }
                fat = need;
            }
            // Pad the reserved area so clusters line up with the (1 MiB aligned) partition.
            let meta = base_reserved + 2 * fat;
            let reserved = base_reserved + (spc - meta % spc) % spc;
            let clusters = (total.saturating_sub(reserved + 2 * fat)) / spc;
            if clusters >= 65_525 && clusters < 0x0FFF_FFF5 {
                return Ok(Geometry {
                    bytes_per_sector,
                    sectors_per_cluster: spc as u32,
                    reserved_sectors: reserved as u32,
                    fat_sectors: fat as u32,
                    total_sectors: total as u32,
                    clusters: clusters as u32,
                    part_lba: part.first_lba,
                });
            }
            if clusters < 65_525 && cluster_bytes > bs {
                cluster_bytes /= 2; // too few clusters for FAT32: try smaller ones
                continue;
            }
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "USB drive is too small"));
        }
    }
}

struct Node {
    name: String,
    dir: bool,
    parent: usize,
    children: Vec<usize>,
    first_cluster: u32,
    size: u64,
}

pub struct Fat32<'a> {
    dev: &'a mut dyn BlockDevice,
    g: Geometry,
    /// In-memory FAT for clusters [0, fat.len()); everything after is free (zeroed on disk).
    fat: Vec<u32>,
    nodes: Vec<Node>,
    label: [u8; 11],
    stamp: (u16, u16),
    file_open: bool,
}

impl<'a> Fat32<'a> {
    pub fn format(dev: &'a mut dyn BlockDevice, part: Partition, label: &str) -> io::Result<Self> {
        let g = Geometry::compute(part, dev.block_size())?;
        let bs = g.bytes_per_sector as usize;

        let mut lab = [b' '; 11];
        for (i, c) in label.bytes().take(11).enumerate() {
            lab[i] = c.to_ascii_uppercase();
        }

        // Empty reserved area, both FATs and the root directory cluster.
        dev.zero_blocks(g.part_lba, g.data_start() + g.sectors_per_cluster as u64)?;

        let mut boot = vec![0u8; bs];
        boot[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
        boot[3..11].copy_from_slice(b"MSWIN4.1");
        put_u16(&mut boot, 11, g.bytes_per_sector as u16);
        boot[13] = g.sectors_per_cluster as u8;
        put_u16(&mut boot, 14, g.reserved_sectors as u16);
        boot[16] = 2; // number of FATs
        boot[21] = 0xF8; // media: fixed disk
        put_u16(&mut boot, 24, 63);
        put_u16(&mut boot, 26, 255);
        put_u32(&mut boot, 28, g.part_lba.min(u32::MAX as u64) as u32);
        put_u32(&mut boot, 32, g.total_sectors);
        put_u32(&mut boot, 36, g.fat_sectors);
        put_u32(&mut boot, 44, 2); // root directory cluster
        put_u16(&mut boot, 48, 1); // FSInfo sector
        put_u16(&mut boot, 50, 6); // backup boot sector
        boot[64] = 0x80;
        boot[66] = 0x29;
        boot[67..71].copy_from_slice(&random_bytes::<4>());
        boot[71..82].copy_from_slice(&lab);
        boot[82..90].copy_from_slice(b"FAT32   ");
        // Not a boot disk on its own (the firmware boots EFI files): park the CPU.
        boot[90..94].copy_from_slice(&[0xFA, 0xF4, 0xEB, 0xFD]);
        boot[510] = 0x55;
        boot[511] = 0xAA;
        if bs > 512 {
            boot[bs - 2] = 0x55;
            boot[bs - 1] = 0xAA;
        }
        dev.write_blocks(g.part_lba, &boot)?;
        dev.write_blocks(g.part_lba + 6, &boot)?;

        let mut fs = Fat32 {
            dev,
            g,
            fat: vec![0x0FFF_FFF8, EOC, EOC], // media, clean-shutdown flags, root directory
            nodes: vec![Node {
                name: String::new(),
                dir: true,
                parent: 0,
                children: Vec::new(),
                first_cluster: 2,
                size: 0,
            }],
            label: lab,
            stamp: dos_datetime_now(),
            file_open: false,
        };
        fs.write_fsinfo()?;
        Ok(fs)
    }

    pub fn geometry(&self) -> Geometry {
        self.g
    }

    /// Bytes still free, counting whole clusters.
    pub fn free_bytes(&self) -> u64 {
        (self.g.clusters as u64 + 2 - self.fat.len() as u64) * self.g.cluster_bytes()
    }

    /// Space a file of `size` bytes takes on this volume.
    pub fn allocated_size(&self, size: u64) -> u64 {
        size.div_ceil(self.g.cluster_bytes()) * self.g.cluster_bytes()
    }

    fn lookup(&self, path: &str) -> Option<usize> {
        let mut cur = 0;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            cur = *self.nodes[cur]
                .children
                .iter()
                .find(|&&c| self.nodes[c].name.eq_ignore_ascii_case(part) || self.nodes[c].name.to_lowercase() == part.to_lowercase())?;
        }
        Some(cur)
    }

    fn add_child(&mut self, parent: usize, name: &str, dir: bool) -> io::Result<usize> {
        if name.is_empty() || name == "." || name == ".." || name.encode_utf16().count() > 255 {
            return Err(invalid(format!("invalid file name {:?}", name)));
        }
        if name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name.chars().any(|c| (c as u32) < 0x20) {
            return Err(invalid(format!("invalid file name {:?}", name)));
        }
        let lower = name.to_lowercase();
        if let Some(&existing) = self.nodes[parent].children.iter().find(|&&c| self.nodes[c].name.to_lowercase() == lower) {
            if dir && self.nodes[existing].dir {
                return Ok(existing);
            }
            return Err(invalid(format!("{:?} already exists", name)));
        }
        let idx = self.nodes.len();
        self.nodes.push(Node { name: name.to_string(), dir, parent, children: Vec::new(), first_cluster: 0, size: 0 });
        self.nodes[parent].children.push(idx);
        Ok(idx)
    }

    /// Create a directory and any missing parents (like `mkdir -p`).
    pub fn mkdir_all(&mut self, path: &str) -> io::Result<()> {
        let mut cur = 0;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            cur = self.add_child(cur, part, true)?;
            if !self.nodes[cur].dir {
                return Err(invalid(format!("{:?} is a file", part)));
            }
        }
        Ok(())
    }

    /// Start a new file; its parent directory is created if needed.
    /// Only one file can be open at a time.
    pub fn create_file<'w>(&'w mut self, path: &str) -> io::Result<FileWriter<'w, 'a>> {
        if self.file_open {
            return Err(invalid("another file is still open".into()));
        }
        let (dir, name) = match path.trim_matches('/').rsplit_once('/') {
            Some((d, n)) => (d, n),
            None => ("", path.trim_matches('/')),
        };
        self.mkdir_all(dir)?;
        let parent = self.lookup(dir).ok_or_else(|| invalid("parent missing".into()))?;
        let node = self.add_child(parent, name, false)?;
        self.file_open = true;
        Ok(FileWriter { fs: self, node, first: 0, last: 0, size: 0, buf: Vec::with_capacity(CHUNK) })
    }

    fn alloc_run(&mut self, prev: u32, count: u32) -> io::Result<u32> {
        let start = self.fat.len() as u32;
        if start as u64 + count as u64 > self.g.clusters as u64 + 2 {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "USB drive is full"));
        }
        if prev != 0 {
            self.fat[prev as usize] = start;
        }
        for i in 0..count {
            self.fat.push(if i + 1 == count { EOC } else { start + i + 1 });
        }
        Ok(start)
    }

    /// Write every directory, both FATs and FSInfo, then flush the device.
    pub fn finish(mut self) -> io::Result<()> {
        if self.file_open {
            return Err(invalid("a file is still open".into()));
        }
        let cb = self.g.cluster_bytes() as usize;

        // Pass 1: names for every directory, and clusters to hold them.
        let dirs: Vec<usize> = (0..self.nodes.len()).filter(|&i| self.nodes[i].dir).collect();
        let mut listings: Vec<(usize, Vec<Vec<[u8; 32]>>)> = Vec::new();
        for &d in &dirs {
            let mut used: HashSet<[u8; 11]> = HashSet::new();
            let mut groups = Vec::new();
            for &c in &self.nodes[d].children {
                let (sfn, lfn) = short_name(&self.nodes[c].name, &used);
                used.insert(sfn);
                let mut group = Vec::new();
                if lfn {
                    group.extend(lfn_entries(&self.nodes[c].name, &sfn));
                }
                // The short entry; cluster and size are filled in pass 2.
                let mut e = [0u8; 32];
                e[0..11].copy_from_slice(&sfn);
                group.push(e);
                groups.push(group);
            }
            let fixed = if d == 0 { 1 } else { 2 }; // volume label, or "." and ".."
            let entries = fixed + groups.iter().map(|g| g.len()).sum::<usize>() + 1; // + end marker
            let clusters = ((entries * 32).div_ceil(cb)).max(1) as u32;
            if d == 0 {
                if clusters > 1 {
                    self.alloc_run(2, clusters - 1)?;
                }
            } else {
                let first = self.alloc_run(0, clusters)?;
                self.nodes[d].first_cluster = first;
            }
            listings.push((d, groups));
        }

        // Pass 2: serialize each directory and write it along its cluster chain.
        let (date, time) = self.stamp;
        for (d, groups) in listings {
            let mut out: Vec<u8> = Vec::new();
            if d == 0 {
                out.extend_from_slice(&dirent(&self.label, ATTR_VOLUME, 0, 0, date, time));
            } else {
                let parent = self.nodes[d].parent;
                let up = if parent == 0 { 0 } else { self.nodes[parent].first_cluster };
                out.extend_from_slice(&dirent(b".          ", ATTR_DIR, self.nodes[d].first_cluster, 0, date, time));
                out.extend_from_slice(&dirent(b"..         ", ATTR_DIR, up, 0, date, time));
            }
            for (group, &c) in groups.iter().zip(self.nodes[d].children.clone().iter()) {
                let n = &self.nodes[c];
                for e in &group[..group.len() - 1] {
                    out.extend_from_slice(e);
                }
                let mut sfn = [0u8; 11];
                sfn.copy_from_slice(&group[group.len() - 1][0..11]);
                let (attr, size) = if n.dir { (ATTR_DIR, 0) } else { (ATTR_ARCHIVE, n.size as u32) };
                out.extend_from_slice(&dirent(&sfn, attr, n.first_cluster, size, date, time));
            }
            let mut cluster = self.nodes[d].first_cluster;
            out.resize(out.len().div_ceil(cb).max(1) * cb, 0);
            for chunk in out.chunks(cb) {
                let lba = self.g.cluster_lba(cluster);
                self.dev.write_blocks(lba, chunk)?;
                cluster = self.fat[cluster as usize];
            }
        }

        // Both FAT copies: only the used prefix; the rest was zeroed by format.
        let bs = self.g.bytes_per_sector as usize;
        let mut fat_bytes = Vec::with_capacity(self.fat.len() * 4);
        for v in &self.fat {
            fat_bytes.extend_from_slice(&v.to_le_bytes());
        }
        fat_bytes.resize(fat_bytes.len().div_ceil(bs) * bs, 0);
        for copy in 0..2u64 {
            let lba = self.g.part_lba + self.g.reserved_sectors as u64 + copy * self.g.fat_sectors as u64;
            for (i, chunk) in fat_bytes.chunks(CHUNK).enumerate() {
                self.dev.write_blocks(lba + (i * CHUNK / bs) as u64, chunk)?;
            }
        }
        self.write_fsinfo()?;
        self.dev.flush()
    }

    fn write_fsinfo(&mut self) -> io::Result<()> {
        let bs = self.g.bytes_per_sector as usize;
        let mut s = vec![0u8; bs];
        put_u32(&mut s, 0, 0x4161_5252);
        put_u32(&mut s, 484, 0x6141_7272);
        put_u32(&mut s, 488, self.g.clusters + 2 - self.fat.len() as u32);
        put_u32(&mut s, 492, self.fat.len() as u32);
        put_u32(&mut s, 508, 0xAA55_0000);
        self.dev.write_blocks(self.g.part_lba + 1, &s)?;
        self.dev.write_blocks(self.g.part_lba + 7, &s)
    }
}

/// Streams one file's data into contiguous clusters. Call `close` when done.
pub struct FileWriter<'w, 'a> {
    fs: &'w mut Fat32<'a>,
    node: usize,
    first: u32,
    last: u32,
    size: u64,
    buf: Vec<u8>,
}

impl FileWriter<'_, '_> {
    fn write_out(&mut self, data: &[u8]) -> io::Result<()> {
        let cb = self.fs.g.cluster_bytes() as usize;
        debug_assert!(data.len() % cb == 0);
        let count = (data.len() / cb) as u32;
        if count == 0 {
            return Ok(());
        }
        let start = self.fs.alloc_run(self.last, count)?;
        if self.first == 0 {
            self.first = start;
        }
        self.last = start + count - 1;
        let lba = self.fs.g.cluster_lba(start);
        self.fs.dev.write_blocks(lba, data)
    }

    pub fn close(mut self) -> io::Result<()> {
        let cb = self.fs.g.cluster_bytes() as usize;
        let mut tail = std::mem::take(&mut self.buf);
        tail.resize(tail.len().div_ceil(cb) * cb, 0);
        self.write_out(&tail)?;
        let n = &mut self.fs.nodes[self.node];
        n.first_cluster = self.first;
        n.size = self.size;
        self.fs.file_open = false;
        Ok(())
    }
}

impl Write for FileWriter<'_, '_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.size + data.len() as u64 > MAX_FILE_SIZE {
            return Err(io::Error::new(io::ErrorKind::FileTooLarge, "file is larger than 4 GB and cannot be stored on FAT32"));
        }
        let mut rest = data;
        while !rest.is_empty() {
            let take = (CHUNK - self.buf.len()).min(rest.len());
            self.buf.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.buf.len() == CHUNK {
                let chunk = std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK));
                self.write_out(&chunk)?;
            }
        }
        self.size += data.len() as u64;
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for FileWriter<'_, '_> {
    fn drop(&mut self) {
        // An unclosed file keeps whatever clusters it got but is listed as empty.
        self.fs.file_open = false;
    }
}

fn invalid(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

fn dirent(name: &[u8; 11], attr: u8, cluster: u32, size: u32, date: u16, time: u16) -> [u8; 32] {
    let mut e = [0u8; 32];
    e[0..11].copy_from_slice(name);
    e[11] = attr;
    put_u16(&mut e, 14, time);
    put_u16(&mut e, 16, date);
    put_u16(&mut e, 18, date);
    put_u16(&mut e, 20, (cluster >> 16) as u16);
    put_u16(&mut e, 22, time);
    put_u16(&mut e, 24, date);
    put_u16(&mut e, 26, cluster as u16);
    put_u32(&mut e, 28, size);
    e
}

fn sfn_char_ok(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || b"!#$%&'()-@^_`{}~".contains(&c)
}

/// 8.3 name for `long`, unique among `used`, and whether long-name entries are needed.
fn short_name(long: &str, used: &HashSet<[u8; 11]>) -> ([u8; 11], bool) {
    let (base, ext) = match long.rfind('.') {
        Some(i) if i > 0 => (&long[..i], &long[i + 1..]),
        _ => (long, ""),
    };
    let pack = |b: &[u8], e: &[u8]| {
        let mut n = [b' '; 11];
        n[..b.len()].copy_from_slice(b);
        n[8..8 + e.len()].copy_from_slice(e);
        n
    };

    // Already a valid 8.3 name (any case): use it upper-cased.
    let upper_b = base.to_ascii_uppercase();
    let upper_e = ext.to_ascii_uppercase();
    if (1..=8).contains(&base.len())
        && ext.len() <= 3
        && upper_b.bytes().all(sfn_char_ok)
        && upper_e.bytes().all(sfn_char_ok)
    {
        let n = pack(upper_b.as_bytes(), upper_e.as_bytes());
        if !used.contains(&n) {
            let exact = base == upper_b && ext == upper_e;
            return (n, !exact);
        }
    }

    let clean = |s: &str| -> Vec<u8> {
        s.chars()
            .filter(|&c| c != ' ' && c != '.')
            .map(|c| {
                let u = c.to_ascii_uppercase();
                if u.is_ascii() && sfn_char_ok(u as u8) { u as u8 } else { b'_' }
            })
            .collect()
    };
    let b = clean(base);
    let mut e = clean(ext);
    e.truncate(3);
    for i in 1u32.. {
        let tail = format!("~{}", i);
        let keep = (8 - tail.len()).min(b.len());
        let mut nb = b[..keep].to_vec();
        nb.extend_from_slice(tail.as_bytes());
        let n = pack(&nb, &e);
        if !used.contains(&n) {
            return (n, true);
        }
    }
    unreachable!()
}

fn lfn_checksum(sfn: &[u8; 11]) -> u8 {
    sfn.iter().fold(0u8, |sum, &b| ((sum & 1) << 7).wrapping_add(sum >> 1).wrapping_add(b))
}

/// Long-name entries for `name`, in on-disk order (last part first).
fn lfn_entries(name: &str, sfn: &[u8; 11]) -> Vec<[u8; 32]> {
    let mut units: Vec<u16> = name.encode_utf16().collect();
    let parts = units.len().div_ceil(13);
    if units.len() % 13 != 0 {
        units.push(0);
    }
    units.resize(parts * 13, 0xFFFF);
    let sum = lfn_checksum(sfn);
    let mut out = Vec::with_capacity(parts);
    for p in (0..parts).rev() {
        let mut e = [0u8; 32];
        e[0] = (p as u8 + 1) | if p + 1 == parts { 0x40 } else { 0 };
        e[11] = ATTR_LFN;
        e[13] = sum;
        let u = &units[p * 13..p * 13 + 13];
        for (i, &c) in u.iter().enumerate() {
            let off = match i {
                0..=4 => 1 + 2 * i,
                5..=10 => 14 + 2 * (i - 5),
                _ => 28 + 2 * (i - 11),
            };
            put_u16(&mut e, off, c);
        }
        out.push(e);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names() {
        let mut used = HashSet::new();
        let (n, l) = short_name("BOOTMGR", &used);
        assert_eq!(&n, b"BOOTMGR    ");
        assert!(!l);
        let (n, l) = short_name("bootmgr.efi", &used);
        assert_eq!(&n, b"BOOTMGR EFI");
        assert!(l);
        let (n, _) = short_name("autorun.inf", &used);
        assert_eq!(&n, b"AUTORUN INF");
        let (n, l) = short_name("segoe_slboot.ttf", &used);
        assert_eq!(&n, b"SEGOE_~1TTF");
        assert!(l);
        used.insert(n);
        let (n, _) = short_name("segoe_slboot2.ttf", &used);
        assert_eq!(&n, b"SEGOE_~2TTF");
        let (n, _) = short_name("en-us", &used);
        assert_eq!(&n, b"EN-US      ");
    }

    #[test]
    fn geometry_matches_windows_defaults() {
        let g = Geometry::compute(Partition { first_lba: 2048, block_count: 60_000_000 }, 512).unwrap();
        assert_eq!(g.cluster_bytes(), 16384); // 30.7 GB
        let g = Geometry::compute(Partition { first_lba: 2048, block_count: 120_000_000 }, 512).unwrap();
        assert_eq!(g.cluster_bytes(), 32768); // 61 GB
        assert_eq!((g.part_lba + g.data_start()) % g.sectors_per_cluster as u64, 0);
        let g = Geometry::compute(Partition { first_lba: 2048, block_count: 15_000_000 }, 512).unwrap();
        assert_eq!(g.cluster_bytes(), 4096);
    }
}
