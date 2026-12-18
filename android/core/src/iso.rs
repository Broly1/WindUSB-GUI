// Reading Windows ISOs, the Rust replacement for 7z.
//
// Microsoft's ISOs are UDF 1.02 with a stub ISO9660 tree that only holds a
// README, so UDF comes first; plain ISO9660 (with Joliet names) is the
// fallback for other images. The whole tree is listed once up front, and each
// file is then streamed straight from its extents in the ISO.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::util::{get_u16, get_u32, get_u64};

const SECTOR: u64 = 2048;

#[derive(Debug, Clone)]
pub struct Entry {
    /// Path inside the ISO with '/' separators and no leading slash.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// (byte offset in the ISO, length). `None` offset means a sparse run of zeros.
    extents: Vec<(Option<u64>, u64)>,
}

pub struct IsoImage {
    file: File,
    pub entries: Vec<Entry>,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

impl IsoImage {
    pub fn open(file: File) -> io::Result<IsoImage> {
        let mut img = IsoImage { file, entries: Vec::new() };
        let udf = img.read_udf();
        match udf {
            Ok(entries) if !entries.is_empty() => img.entries = entries,
            udf_result => match img.read_iso9660() {
                Ok(entries) => img.entries = entries,
                Err(e) => return Err(udf_result.err().unwrap_or(e)),
            },
        }
        Ok(img)
    }

    pub fn find(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.path.eq_ignore_ascii_case(path))
    }

    /// The Windows install image: ("sources/install.wim" entry, is_wim).
    pub fn install_image(&self) -> Option<(&Entry, bool)> {
        if let Some(e) = self.find("sources/install.wim").filter(|e| !e.is_dir) {
            return Some((e, true));
        }
        self.find("sources/install.esd").filter(|e| !e.is_dir).map(|e| (e, false))
    }

    /// Stream `entry` into `out`, calling `progress(bytes)` after each chunk.
    pub fn copy_to(
        &self,
        entry: &Entry,
        out: &mut dyn Write,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64),
    ) -> io::Result<()> {
        let mut buf = vec![0u8; 1 << 20];
        let mut left = entry.size;
        for &(off, len) in &entry.extents {
            let mut done = 0u64;
            let len = len.min(left);
            while done < len {
                if cancel.load(Ordering::Relaxed) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
                }
                let n = (buf.len() as u64).min(len - done) as usize;
                match off {
                    Some(o) => {
                        self.file.read_exact_at(&mut buf[..n], o + done)?;
                        self.drop_cache(o + done, n);
                    }
                    None => buf[..n].fill(0),
                }
                out.write_all(&buf[..n])?;
                done += n as u64;
                progress(n as u64);
            }
            left -= len;
        }
        if left != 0 {
            return Err(bad("file extents are shorter than the file"));
        }
        Ok(())
    }

    /// The data was read once and won't be needed again: let the kernel drop it
    /// from the page cache, so streaming a 9 GB ISO doesn't squeeze the phone's
    /// memory (and the USB transfer buffers with it).
    fn drop_cache(&self, offset: u64, len: usize) {
        unsafe {
            libc::posix_fadvise(self.file.as_raw_fd(), offset as libc::off_t, len as libc::off_t, libc::POSIX_FADV_DONTNEED);
        }
    }

    /// Random access to one file inside the ISO.
    pub fn at<'a>(&'a self, entry: &'a Entry) -> EntryAt<'a> {
        EntryAt { img: self, entry }
    }

    pub fn reader<'a>(&'a self, entry: &'a Entry) -> EntryReader<'a> {
        EntryReader { img: self, entry, extent: 0, pos_in_extent: 0, left: entry.size }
    }

    fn sector(&self, lba: u64) -> io::Result<Vec<u8>> {
        let mut b = vec![0u8; SECTOR as usize];
        self.file.read_exact_at(&mut b, lba * SECTOR)?;
        Ok(b)
    }

    // ───────────────────────────── UDF ─────────────────────────────

    fn read_udf(&self) -> io::Result<Vec<Entry>> {
        let avdp = self.sector(256)?;
        if get_u16(&avdp, 0) != 2 {
            return Err(bad("no UDF anchor"));
        }
        let vds_len = get_u32(&avdp, 16) as u64;
        let vds_loc = get_u32(&avdp, 20) as u64;

        let mut part_start = None;
        let mut fsd_lbn = None;
        for i in 0..(vds_len / SECTOR).min(64) {
            let d = self.sector(vds_loc + i)?;
            match get_u16(&d, 0) {
                5 => part_start = Some(get_u32(&d, 188) as u64), // Partition Descriptor
                6 => {
                    // Logical Volume Descriptor
                    if get_u32(&d, 212) != SECTOR as u32 {
                        return Err(bad("unsupported UDF block size"));
                    }
                    fsd_lbn = Some(get_u32(&d, 252) as u64);
                }
                8 => break, // Terminating Descriptor
                _ => {}
            }
        }
        let part = part_start.ok_or_else(|| bad("no UDF partition"))?;
        let fsd = self.sector(part + fsd_lbn.ok_or_else(|| bad("no UDF volume"))?)?;
        if get_u16(&fsd, 0) != 256 {
            return Err(bad("bad UDF file set descriptor"));
        }
        let root = get_u32(&fsd, 404) as u64;

        let mut out = Vec::new();
        let mut seen = HashSet::new();
        self.udf_walk(part, root, String::new(), &mut out, &mut seen, 0)?;
        Ok(out)
    }

    /// Reads a (Extended) File Entry: returns (is_dir, size, extents, embedded data).
    fn udf_file_entry(&self, part: u64, lbn: u64) -> io::Result<(bool, u64, Vec<(Option<u64>, u64)>, Option<Vec<u8>>)> {
        let fe = self.sector(part + lbn)?;
        let (l_ea, l_ad, base) = match get_u16(&fe, 0) {
            261 => (get_u32(&fe, 168) as usize, get_u32(&fe, 172) as usize, 176usize),
            266 => (get_u32(&fe, 208) as usize, get_u32(&fe, 212) as usize, 216usize),
            _ => return Err(bad("bad UDF file entry")),
        };
        let file_type = fe[16 + 11];
        let is_dir = file_type == 4;
        let ad_type = get_u16(&fe, 16 + 18) & 7;
        let size = get_u64(&fe, 56);
        let ads_start = base + l_ea;
        let ads_end = ads_start + l_ad;
        if ads_end > fe.len() {
            return Err(bad("UDF allocation descriptors overflow"));
        }
        let ads = &fe[ads_start..ads_end];
        let mut extents = Vec::new();
        match ad_type {
            0 | 1 => {
                let step = if ad_type == 0 { 8 } else { 16 };
                for ad in ads.chunks_exact(step) {
                    let raw = get_u32(ad, 0);
                    let len = (raw & 0x3FFF_FFFF) as u64;
                    let kind = raw >> 30;
                    if len == 0 {
                        break;
                    }
                    let pos = get_u32(ad, 4) as u64;
                    match kind {
                        0 => extents.push((Some((part + pos) * SECTOR), len)),
                        1 | 2 => extents.push((None, len)),
                        _ => return Err(bad("UDF extent continuation is not supported")),
                    }
                }
            }
            3 => return Ok((is_dir, size, Vec::new(), Some(ads.to_vec()))),
            _ => return Err(bad("unsupported UDF allocation type")),
        }
        Ok((is_dir, size, extents, None))
    }

    fn udf_walk(
        &self,
        part: u64,
        icb: u64,
        prefix: String,
        out: &mut Vec<Entry>,
        seen: &mut HashSet<u64>,
        depth: u32,
    ) -> io::Result<()> {
        if depth > 32 || !seen.insert(icb) {
            return Err(bad("UDF directory loop"));
        }
        let (_, size, extents, embedded) = self.udf_file_entry(part, icb)?;
        let data = match embedded {
            Some(d) => d,
            None => {
                if size > 64 << 20 {
                    return Err(bad("UDF directory too large"));
                }
                let mut d = Vec::with_capacity(size as usize);
                let e = Entry { path: String::new(), is_dir: true, size, extents };
                self.reader(&e).read_to_end(&mut d)?;
                d
            }
        };

        let mut off = 0usize;
        while off + 38 <= data.len() {
            let fid = &data[off..];
            if get_u16(fid, 0) != 257 {
                break;
            }
            let chars = fid[18];
            let l_fi = fid[19] as usize;
            let child_lbn = get_u32(fid, 24) as u64;
            let l_iu = get_u16(fid, 36) as usize;
            let name_start = 38 + l_iu;
            let total = (name_start + l_fi + 3) & !3;
            if off + name_start + l_fi > data.len() {
                break;
            }
            let raw_name = &fid[name_start..name_start + l_fi];
            off += total;
            if chars & 0x08 != 0 || chars & 0x04 != 0 {
                continue; // parent link, or deleted
            }
            let name = decode_dstring(raw_name);
            if name.is_empty() || name == "." || name == ".." || name.contains('/') {
                continue;
            }
            let path = if prefix.is_empty() { name } else { format!("{}/{}", prefix, name) };
            let (is_dir, fsize, fext, emb) = self.udf_file_entry(part, child_lbn)?;
            if is_dir {
                out.push(Entry { path: path.clone(), is_dir: true, size: 0, extents: Vec::new() });
                self.udf_walk(part, child_lbn, path, out, seen, depth + 1)?;
            } else {
                if emb.is_some() && fsize > 0 {
                    return Err(bad("embedded UDF file data is not supported"));
                }
                out.push(Entry { path, is_dir: false, size: fsize, extents: fext });
            }
        }
        Ok(())
    }

    // ─────────────────────────── ISO9660 ───────────────────────────

    fn read_iso9660(&self) -> io::Result<Vec<Entry>> {
        let mut root = None;
        let mut joliet = false;
        for lba in 16..64 {
            let d = self.sector(lba)?;
            if &d[1..6] != b"CD001" {
                return Err(bad("not an ISO 9660 image"));
            }
            match d[0] {
                1 if root.is_none() => root = Some(d[156..190].to_vec()),
                2 if &d[88..90] == b"%/" && matches!(d[90], b'@' | b'C' | b'E') => {
                    root = Some(d[156..190].to_vec());
                    joliet = true;
                }
                255 => break,
                _ => {}
            }
        }
        let root = root.ok_or_else(|| bad("no ISO 9660 volume descriptor"))?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        self.iso_walk(get_u32(&root, 2) as u64, get_u32(&root, 10) as u64, String::new(), joliet, &mut out, &mut seen, 0)?;
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn iso_walk(
        &self,
        lba: u64,
        len: u64,
        prefix: String,
        joliet: bool,
        out: &mut Vec<Entry>,
        seen: &mut HashSet<u64>,
        depth: u32,
    ) -> io::Result<()> {
        if depth > 32 || !seen.insert(lba) || len > 16 << 20 {
            return Err(bad("bad ISO 9660 directory"));
        }
        let mut data = vec![0u8; len as usize];
        self.file.read_exact_at(&mut data, lba * SECTOR)?;
        let mut off = 0usize;
        let mut pending: Option<Entry> = None; // multi-extent file being assembled
        while off < data.len() {
            let rl = data[off] as usize;
            if rl == 0 {
                off = (off / SECTOR as usize + 1) * SECTOR as usize; // records never cross sectors
                continue;
            }
            if off + rl > data.len() || rl < 34 {
                break;
            }
            let r = &data[off..off + rl];
            off += rl;
            let ext = get_u32(r, 2) as u64;
            let size = get_u32(r, 10) as u64;
            let flags = r[25];
            let nl = r[32] as usize;
            let raw = &r[33..33 + nl.min(rl - 33)];
            if nl == 1 && (raw[0] == 0 || raw[0] == 1) {
                continue; // "." and ".."
            }
            let mut name = if joliet {
                let u: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&u)
            } else {
                String::from_utf8_lossy(raw).to_string()
            };
            if let Some(i) = name.find(';') {
                name.truncate(i);
            }
            if !joliet && name.ends_with('.') {
                name.pop();
            }
            let path = if prefix.is_empty() { name } else { format!("{}/{}", prefix, name) };
            if flags & 0x02 != 0 {
                out.push(Entry { path: path.clone(), is_dir: true, size: 0, extents: Vec::new() });
                self.iso_walk(ext, size, path, joliet, out, seen, depth + 1)?;
                continue;
            }
            let extent = (Some(ext * SECTOR), size);
            match pending.as_mut() {
                Some(p) if p.path == path => {
                    p.extents.push(extent);
                    p.size += size;
                }
                _ => {
                    if let Some(p) = pending.take() {
                        out.push(p);
                    }
                    pending = Some(Entry { path, is_dir: false, size, extents: vec![extent] });
                }
            }
            if flags & 0x80 == 0 {
                if let Some(p) = pending.take() {
                    out.push(p);
                }
            }
        }
        if let Some(p) = pending.take() {
            out.push(p);
        }
        Ok(())
    }
}

/// OSTA compressed unicode: first byte 8 = 8-bit chars, 16 = UTF-16BE.
fn decode_dstring(b: &[u8]) -> String {
    match b.first() {
        Some(8) => b[1..].iter().map(|&c| c as char).collect(),
        Some(16) => {
            let u: Vec<u16> = b[1..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&u)
        }
        _ => String::new(),
    }
}

/// `Read` over one file inside the ISO.
pub struct EntryReader<'a> {
    img: &'a IsoImage,
    entry: &'a Entry,
    extent: usize,
    pos_in_extent: u64,
    left: u64,
}

impl Read for EntryReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.left > 0 {
            let Some(&(off, len)) = self.entry.extents.get(self.extent) else {
                return Err(bad("file extents are shorter than the file"));
            };
            if self.pos_in_extent >= len {
                self.extent += 1;
                self.pos_in_extent = 0;
                continue;
            }
            let n = (buf.len() as u64).min(len - self.pos_in_extent).min(self.left) as usize;
            match off {
                Some(o) => self.img.file.read_exact_at(&mut buf[..n], o + self.pos_in_extent)?,
                None => buf[..n].fill(0),
            }
            self.pos_in_extent += n as u64;
            self.left -= n as u64;
            return Ok(n);
        }
        Ok(0)
    }
}

/// Random-access reads of one file inside the ISO, by offset in that file.
pub struct EntryAt<'a> {
    img: &'a IsoImage,
    entry: &'a Entry,
}

impl crate::wimsplit::ReadAt for EntryAt<'_> {
    fn read_exact_at(&self, mut buf: &mut [u8], offset: u64) -> io::Result<()> {
        if offset.checked_add(buf.len() as u64).map_or(true, |end| end > self.entry.size) {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "read past the end of the file"));
        }
        let mut ext_start = 0u64; // offset in the file where the current extent begins
        let mut pos = offset;
        for &(off, len) in &self.entry.extents {
            if buf.is_empty() {
                break;
            }
            let ext_end = ext_start + len;
            if pos < ext_end {
                let n = (ext_end - pos).min(buf.len() as u64) as usize;
                let (now, rest) = buf.split_at_mut(n);
                match off {
                    Some(o) => {
                        FileExt::read_exact_at(&self.img.file, now, o + (pos - ext_start))?;
                        // Big reads are resource data, read once; small ones (header,
                        // blob table) stay cached.
                        if n >= 1 << 20 {
                            self.img.drop_cache(o + (pos - ext_start), n);
                        }
                    }
                    None => now.fill(0),
                }
                pos += n as u64;
                buf = rest;
            }
            ext_start = ext_end;
        }
        if !buf.is_empty() {
            return Err(bad("file extents are shorter than the file"));
        }
        Ok(())
    }
}
