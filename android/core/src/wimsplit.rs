// Splits a WIM into .swm parts, streaming: read from anywhere (a file, or the
// install.wim inside the ISO), write each part front to back (straight onto the
// FAT32 stick). No temporary files, no recompression.
//
// A split WIM is made of ordinary WIM files that share a GUID. Each part holds
// some of the original's resources, copied byte for byte, plus its own blob table
// (where its resources now sit) and the original XML. Part 1 also carries the
// images' metadata resources. Which resource goes in which part follows wimlib's
// wimlib_split(): metadata first, then the rest in on-disk order, starting a new
// part whenever adding a resource would reach the part size. Unlike wimlib, the
// resources are not recompressed (as DISM /Split-Image does), so every size is
// known up front and each header can be written first, with its final values.
//
// On-disk formats: wimlib's include/wimlib/{header,resource}.h and
// src/blob_table.c (struct blob_descriptor_disk).

use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::FileExt;

use crate::util::random_bytes;

pub const HEADER_SIZE: u64 = 208;
const ENTRY_SIZE: usize = 50;
const MAGIC: &[u8; 8] = b"MSWIM\0\0\0";

// Header flags.
const HDR_COMPRESSION: u32 = 0x0000_0002;
const HDR_READONLY: u32 = 0x0000_0004;
const HDR_SPANNED: u32 = 0x0000_0008;
const HDR_RP_FIX: u32 = 0x0000_0080;
const HDR_COMPRESS_ALL: u32 = 0x0001_0000 | 0x0002_0000 | 0x0004_0000 | 0x0008_0000 | 0x0020_0000;

// Resource flags.
const RES_METADATA: u8 = 0x02;
const RES_COMPRESSED: u8 = 0x04;
const RES_SOLID: u8 = 0x10;

const VERSION_SOLID: u32 = 0xe00;

/// Random-access reads from the source WIM.
pub trait ReadAt {
    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()>;
}

impl ReadAt for File {
    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        FileExt::read_exact_at(self, buf, offset)
    }
}

/// Why a WIM can't be split here.
#[derive(Debug)]
pub enum PlanError {
    Unsupported(String),
    Io(io::Error),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            PlanError::Unsupported(s) => write!(f, "unsupported WIM: {}", s),
            PlanError::Io(e) => write!(f, "{}", e),
        }
    }
}

impl From<io::Error> for PlanError {
    fn from(e: io::Error) -> Self {
        PlanError::Io(e)
    }
}

fn unsupported<T>(msg: &str) -> Result<T, PlanError> {
    Err(PlanError::Unsupported(msg.to_string()))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ResHdr {
    size: u64, // 56 bits on disk
    flags: u8,
    offset: u64,
    usize: u64,
}

impl ResHdr {
    fn parse(b: &[u8]) -> ResHdr {
        let mut s = [0u8; 8];
        s[..7].copy_from_slice(&b[..7]);
        ResHdr {
            size: u64::from_le_bytes(s),
            flags: b[7],
            offset: u64::from_le_bytes(b[8..16].try_into().unwrap()),
            usize: u64::from_le_bytes(b[16..24].try_into().unwrap()),
        }
    }

    fn put(&self, b: &mut [u8]) {
        b[..7].copy_from_slice(&self.size.to_le_bytes()[..7]);
        b[7] = self.flags;
        b[8..16].copy_from_slice(&self.offset.to_le_bytes());
        b[16..24].copy_from_slice(&self.usize.to_le_bytes());
    }
}

#[derive(Clone, Debug)]
struct Blob {
    res: ResHdr, // as in the source WIM
    refcnt: u32,
    hash: [u8; 20],
}

#[derive(Debug)]
pub struct Part {
    /// "install.swm", "install2.swm", ...
    pub name: String,
    /// Exact size of the part file.
    pub size: u64,
    blobs: Vec<usize>, // indexes into Plan::blobs, in write order
    with_metadata: bool,
}

/// How a WIM will be split; built from its header and blob table only.
pub struct Plan {
    header: [u8; HEADER_SIZE as usize],
    image_count: u32,
    xml: ResHdr,
    blobs: Vec<Blob>,
    metadata: Vec<usize>,
    pub parts: Vec<Part>,
    guid: [u8; 16],
}

impl Plan {
    /// Reads the WIM's header and blob table and decides the parts.
    /// `base` is the file name of part 1, e.g. "install.swm".
    pub fn new(src: &dyn ReadAt, wim_size: u64, max_part: u64, base: &str) -> Result<Plan, PlanError> {
        let mut header = [0u8; HEADER_SIZE as usize];
        src.read_exact_at(&mut header, 0)?;
        if &header[..8] != MAGIC {
            return unsupported("not a (non-pipable) WIM file");
        }
        let u32_at = |o: usize| u32::from_le_bytes(header[o..o + 4].try_into().unwrap());
        let u16_at = |o: usize| u16::from_le_bytes(header[o..o + 2].try_into().unwrap());
        if u32_at(8) as u64 != HEADER_SIZE {
            return unsupported("unexpected header size");
        }
        if u32_at(12) == VERSION_SOLID {
            return unsupported("solid (ESD-style) WIM");
        }
        if u16_at(0x28) != 1 || u16_at(0x2a) != 1 {
            return unsupported("already a split WIM");
        }
        let image_count = u32_at(0x2c);
        if image_count == 0 {
            return unsupported("no images");
        }
        let table = ResHdr::parse(&header[0x30..0x48]);
        let xml = ResHdr::parse(&header[0x48..0x60]);
        if table.flags & RES_COMPRESSED != 0 || xml.flags & RES_COMPRESSED != 0 {
            return unsupported("compressed blob table or XML");
        }
        if table.size % ENTRY_SIZE as u64 != 0 || table.size > 1 << 30 {
            return unsupported("bad blob table size");
        }
        for r in [table, xml] {
            if r.offset.checked_add(r.size).map_or(true, |end| end > wim_size) {
                return unsupported("blob table or XML beyond the end of the file");
            }
        }

        let mut raw = vec![0u8; table.size as usize];
        src.read_exact_at(&mut raw, table.offset)?;
        let mut blobs = Vec::with_capacity(raw.len() / ENTRY_SIZE);
        let mut metadata = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for e in raw.chunks_exact(ENTRY_SIZE) {
            let res = ResHdr::parse(&e[..24]);
            let refcnt = u32::from_le_bytes(e[26..30].try_into().unwrap());
            let hash: [u8; 20] = e[30..50].try_into().unwrap();
            if res.flags & RES_SOLID != 0 {
                return unsupported("solid resources");
            }
            // Entries wimlib ignores when reading a WIM.
            if hash == [0u8; 20] || res.usize == 0 || (res.flags & RES_METADATA != 0 && refcnt == 0) {
                continue;
            }
            if res.offset.checked_add(res.size).map_or(true, |end| end > wim_size) {
                return unsupported("resource beyond the end of the file");
            }
            let is_meta = res.flags & RES_METADATA != 0;
            if !is_meta && !seen.insert(hash) {
                continue; // duplicate: wimlib keeps the first one
            }
            if is_meta {
                metadata.push(blobs.len());
            }
            blobs.push(Blob { res, refcnt, hash });
        }
        if metadata.len() != image_count as usize {
            return unsupported("metadata resources don't match the image count");
        }

        // Assign resources to parts exactly like wimlib's add_blob_to_swm().
        let mut data: Vec<usize> = (0..blobs.len()).filter(|i| blobs[*i].res.flags & RES_METADATA == 0).collect();
        data.sort_by_key(|&i| blobs[i].res.offset);
        let mut groups: Vec<(u64, Vec<usize>)> = vec![(0, Vec::new())];
        for &m in &metadata {
            groups[0].0 += blobs[m].res.size;
        }
        for i in data {
            let size = blobs[i].res.size;
            let cur = groups.last_mut().unwrap();
            if cur.0 + size >= max_part && cur.0 != 0 {
                groups.push((0, Vec::new()));
            }
            let cur = groups.last_mut().unwrap();
            cur.0 += size;
            cur.1.push(i);
        }

        let (stem, ext) = match base.rfind('.') {
            Some(dot) => (&base[..dot], &base[dot..]),
            None => (base, ""),
        };
        let mut parts = Vec::with_capacity(groups.len());
        for (n, (_, ids)) in groups.into_iter().enumerate() {
            let with_metadata = n == 0;
            let entries = ids.len() + if with_metadata { metadata.len() } else { 0 };
            let mut size = HEADER_SIZE + (entries * ENTRY_SIZE) as u64 + xml.size;
            size += ids.iter().map(|&i| blobs[i].res.size).sum::<u64>();
            if with_metadata {
                size += metadata.iter().map(|&i| blobs[i].res.size).sum::<u64>();
            }
            let name = if n == 0 { base.to_string() } else { format!("{}{}{}", stem, n + 1, ext) };
            parts.push(Part { name, size, blobs: ids, with_metadata });
        }
        if parts.len() > u16::MAX as usize {
            return unsupported("too many parts");
        }

        let guid = random_bytes::<16>();
        Ok(Plan { header, image_count, xml, blobs, metadata, parts, guid })
    }

    /// Total bytes of all parts.
    pub fn total_size(&self) -> u64 {
        self.parts.iter().map(|p| p.size).sum()
    }

    /// Writes part `index` (0-based) to `out`, front to back. `progress(n)` is
    /// called with the bytes written since the last call.
    pub fn write_part(
        &self,
        index: usize,
        src: &dyn ReadAt,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64) -> io::Result<()>,
    ) -> io::Result<()> {
        let part = &self.parts[index];
        let mut offset = HEADER_SIZE;
        // (source resource, its new header) in write order.
        let mut placed: Vec<(usize, ResHdr)> = Vec::with_capacity(part.blobs.len() + self.metadata.len());
        let order = part.blobs.iter().chain(if part.with_metadata { self.metadata.iter() } else { [].iter() });
        for &i in order {
            let r = self.blobs[i].res;
            placed.push((i, ResHdr { offset, ..r }));
            offset += r.size;
        }

        // Blob table: metadata entries first (in image order), then the rest by offset.
        let mut table = Vec::with_capacity(placed.len() * ENTRY_SIZE);
        let meta_first = placed.iter().filter(|(i, _)| self.blobs[*i].res.flags & RES_METADATA != 0);
        let rest = placed.iter().filter(|(i, _)| self.blobs[*i].res.flags & RES_METADATA == 0);
        for (i, res) in meta_first.chain(rest) {
            let b = &self.blobs[*i];
            let mut e = [0u8; ENTRY_SIZE];
            res.put(&mut e[..24]);
            e[24..26].copy_from_slice(&((index + 1) as u16).to_le_bytes());
            let refcnt = if b.res.flags & RES_METADATA != 0 { 1 } else { b.refcnt };
            e[26..30].copy_from_slice(&refcnt.to_le_bytes());
            e[30..50].copy_from_slice(&b.hash);
            table.extend_from_slice(&e);
        }
        let table_res = ResHdr { size: table.len() as u64, flags: RES_METADATA, offset, usize: table.len() as u64 };
        let xml_res = ResHdr { offset: offset + table_res.size, ..self.xml };
        debug_assert_eq!(xml_res.offset + xml_res.size, part.size);

        // Header, final from the start.
        let orig_flags = u32::from_le_bytes(self.header[0x10..0x14].try_into().unwrap());
        let flags = (orig_flags & (HDR_RP_FIX | HDR_READONLY | HDR_COMPRESSION | HDR_COMPRESS_ALL)) | HDR_SPANNED;
        let mut h = [0u8; HEADER_SIZE as usize];
        h[..0x10].copy_from_slice(&self.header[..0x10]); // magic, header size, version
        h[0x10..0x14].copy_from_slice(&flags.to_le_bytes());
        h[0x14..0x18].copy_from_slice(&self.header[0x14..0x18]); // chunk size
        h[0x18..0x28].copy_from_slice(&self.guid);
        h[0x28..0x2a].copy_from_slice(&((index + 1) as u16).to_le_bytes());
        h[0x2a..0x2c].copy_from_slice(&(self.parts.len() as u16).to_le_bytes());
        h[0x2c..0x30].copy_from_slice(&self.image_count.to_le_bytes());
        table_res.put(&mut h[0x30..0x48]);
        xml_res.put(&mut h[0x48..0x60]);
        // Boot metadata, boot index and integrity table stay zero (as wimlib does for split parts).
        out.write_all(&h)?;
        progress(HEADER_SIZE)?;

        // Resources, merging neighbours that were also neighbours in the source.
        let mut buf = vec![0u8; 4 << 20];
        let mut k = 0;
        while k < placed.len() {
            let start = self.blobs[placed[k].0].res.offset;
            let mut end = start + self.blobs[placed[k].0].res.size;
            k += 1;
            while k < placed.len() && self.blobs[placed[k].0].res.offset == end && end - start < 64 << 20 {
                end += self.blobs[placed[k].0].res.size;
                k += 1;
            }
            let mut pos = start;
            while pos < end {
                let n = (buf.len() as u64).min(end - pos) as usize;
                src.read_exact_at(&mut buf[..n], pos)?;
                out.write_all(&buf[..n])?;
                progress(n as u64)?;
                pos += n as u64;
            }
        }

        out.write_all(&table)?;
        progress(table.len() as u64)?;
        let mut xml = vec![0u8; self.xml.size as usize];
        src.read_exact_at(&mut xml, self.xml.offset)?;
        out.write_all(&xml)?;
        progress(xml.len() as u64)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny fake WIM: 1 image, 3 data resources, one duplicate, one zero-hash entry.
    fn fake_wim() -> Vec<u8> {
        let mut w = vec![0u8; HEADER_SIZE as usize];
        let mut res = Vec::new(); // (offset, size, flags, hash byte)
        for (i, len) in [(1u8, 300u64), (2, 500), (3, 200)] {
            res.push((w.len() as u64, len, RES_COMPRESSED, i));
            w.extend(std::iter::repeat(i).take(len as usize));
        }
        let meta_off = w.len() as u64;
        w.extend(std::iter::repeat(9u8).take(100));
        let mut table = Vec::new();
        let mut entry = |off: u64, size: u64, flags: u8, h: u8, refcnt: u32| {
            let mut e = [0u8; ENTRY_SIZE];
            ResHdr { size, flags, offset: off, usize: size * 2 }.put(&mut e[..24]);
            e[24..26].copy_from_slice(&1u16.to_le_bytes());
            e[26..30].copy_from_slice(&refcnt.to_le_bytes());
            if h != 0 {
                e[30..50].fill(h);
            }
            table.extend_from_slice(&e);
        };
        entry(meta_off, 100, RES_METADATA | RES_COMPRESSED, 9, 1);
        for &(o, s, f, h) in res.iter().rev() {
            entry(o, s, f, h, 2);
        }
        entry(res[0].0, res[0].1, RES_COMPRESSED, 1, 2); // duplicate
        entry(0, 0, 0, 0, 0); // zero hash
        let table_off = w.len() as u64;
        w.extend_from_slice(&table);
        let xml_off = w.len() as u64;
        w.extend_from_slice(b"<\0W\0I\0M\0>\0");
        w[..8].copy_from_slice(MAGIC);
        w[8..12].copy_from_slice(&208u32.to_le_bytes());
        w[12..16].copy_from_slice(&0x10d00u32.to_le_bytes());
        w[16..20].copy_from_slice(&(HDR_COMPRESSION | 0x40000 | HDR_RP_FIX).to_le_bytes());
        w[0x28..0x2a].copy_from_slice(&1u16.to_le_bytes());
        w[0x2a..0x2c].copy_from_slice(&1u16.to_le_bytes());
        w[0x2c..0x30].copy_from_slice(&1u32.to_le_bytes());
        let tl = table.len() as u64;
        ResHdr { size: tl, flags: RES_METADATA, offset: table_off, usize: tl }.put(&mut w[0x30..0x48]);
        ResHdr { size: 10, flags: RES_METADATA, offset: xml_off, usize: 10 }.put(&mut w[0x48..0x60]);
        w
    }

    struct Mem(Vec<u8>);
    impl ReadAt for Mem {
        fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
            buf.copy_from_slice(&self.0[offset as usize..offset as usize + buf.len()]);
            Ok(())
        }
    }

    #[test]
    fn splits_like_wimlib() {
        let w = Mem(fake_wim());
        // part 1: metadata (100) + 300 -> 400; +500 >= 600 -> part 2: 500; +200 >= 600 -> part 3.
        let plan = Plan::new(&w, w.0.len() as u64, 600, "install.swm").unwrap();
        let names: Vec<_> = plan.parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["install.swm", "install2.swm", "install3.swm"]);
        for (i, part) in plan.parts.iter().enumerate() {
            let mut out = Vec::new();
            let mut total = 0;
            plan.write_part(i, &w, &mut out, &mut |n| {
                total += n;
                Ok(())
            })
            .unwrap();
            assert_eq!(out.len() as u64, part.size);
            assert_eq!(total, part.size);
            let h = &out[..208];
            assert_eq!(&h[..8], MAGIC);
            assert_eq!(u16::from_le_bytes([h[0x28], h[0x29]]) as usize, i + 1);
            assert_eq!(u16::from_le_bytes([h[0x2a], h[0x2b]]), 3);
            assert_eq!(u32::from_le_bytes(h[16..20].try_into().unwrap()), HDR_COMPRESSION | 0x40000 | HDR_RP_FIX | HDR_SPANNED);
            let t = ResHdr::parse(&h[0x30..0x48]);
            let x = ResHdr::parse(&h[0x48..0x60]);
            assert_eq!(&out[x.offset as usize..], b"<\0W\0I\0M\0>\0");
            // Every entry points at its data, byte for byte.
            for e in out[t.offset as usize..(t.offset + t.size) as usize].chunks_exact(ENTRY_SIZE) {
                let r = ResHdr::parse(&e[..24]);
                let fill = e[30];
                assert!(out[r.offset as usize..(r.offset + r.size) as usize].iter().all(|&b| b == fill));
                assert_eq!(u16::from_le_bytes([e[24], e[25]]) as usize, i + 1);
            }
            let n = t.size as usize / ENTRY_SIZE;
            assert_eq!(n, [2, 1, 1][i]);
        }
    }

    #[test]
    fn rejects_split_and_solid() {
        let mut w = fake_wim();
        w[0x2a] = 2;
        assert!(matches!(Plan::new(&Mem(w.clone()), w.len() as u64, 600, "a.swm"), Err(PlanError::Unsupported(_))));
        let mut w = fake_wim();
        w[12..16].copy_from_slice(&VERSION_SOLID.to_le_bytes());
        assert!(matches!(Plan::new(&Mem(w.clone()), w.len() as u64, 600, "a.swm"), Err(PlanError::Unsupported(_))));
    }
}
