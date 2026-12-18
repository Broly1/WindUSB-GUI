// Partitioning, the Rust replacement for the desktop's
//   wipefs -af; sgdisk -Z; sgdisk -n=1:0:0 -t=1:0700
// Wipes the old signatures at both ends of the disk, then writes a protective
// MBR and primary + backup GPT holding one "Microsoft basic data" partition
// that is 1 MiB aligned and spans the whole disk.

use std::io;

use crate::block::BlockDevice;
use crate::util::{crc32, put_u16, put_u32, put_u64, random_guid};

/// sgdisk type code 0700: EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, on-disk byte order.
const BASIC_DATA: [u8; 16] = [
    0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7,
];
const ENTRY_COUNT: u32 = 128;
const ENTRY_SIZE: u32 = 128;
const ALIGN_BYTES: u64 = 1 << 20;
const WIPE_BYTES: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Partition {
    pub first_lba: u64,
    pub block_count: u64,
}

/// Where the single partition goes on a disk of `n` blocks of `bs` bytes.
pub fn layout(bs: u32, n: u64) -> io::Result<Partition> {
    let bs = bs as u64;
    let entries_blocks = (ENTRY_COUNT * ENTRY_SIZE) as u64 / bs;
    let align = (ALIGN_BYTES / bs).max(1);
    if n < 4 * align + 2 * (entries_blocks + 2) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "USB drive is too small"));
    }
    let first_lba = align.max(2 + entries_blocks);
    let last_lba = (n - 2 - entries_blocks + 1) / align * align - 1;
    Ok(Partition { first_lba, block_count: last_lba - first_lba + 1 })
}

pub fn wipe_and_partition(dev: &mut dyn BlockDevice) -> io::Result<Partition> {
    let bs = dev.block_size() as u64;
    let n = dev.block_count();
    let part = layout(dev.block_size(), n)?;
    let entries_blocks = (ENTRY_COUNT * ENTRY_SIZE) as u64 / bs; // 32 for 512-byte blocks
    let first_usable = 2 + entries_blocks;
    let last_usable = n - 2 - entries_blocks;
    let (first_lba, last_lba) = (part.first_lba, part.first_lba + part.block_count - 1);

    // wipefs / sgdisk -Z: clear old partition tables and filesystem signatures.
    let wipe = (WIPE_BYTES / bs).min(n / 2);
    dev.zero_blocks(0, wipe)?;
    dev.zero_blocks(n - wipe, wipe)?;

    // Partition entry array (identical for primary and backup).
    let mut entries = vec![0u8; (ENTRY_COUNT * ENTRY_SIZE) as usize];
    entries[0..16].copy_from_slice(&BASIC_DATA);
    entries[16..32].copy_from_slice(&random_guid());
    put_u64(&mut entries, 32, first_lba);
    put_u64(&mut entries, 40, last_lba);
    for (i, c) in "Microsoft basic data".encode_utf16().enumerate() {
        put_u16(&mut entries, 56 + 2 * i, c);
    }
    let entries_crc = crc32(&entries);
    let disk_guid = random_guid();

    let header = |my_lba: u64, alt_lba: u64, entries_lba: u64| -> Vec<u8> {
        let mut h = vec![0u8; bs as usize];
        h[0..8].copy_from_slice(b"EFI PART");
        put_u32(&mut h, 8, 0x0001_0000);
        put_u32(&mut h, 12, 92);
        put_u64(&mut h, 24, my_lba);
        put_u64(&mut h, 32, alt_lba);
        put_u64(&mut h, 40, first_usable);
        put_u64(&mut h, 48, last_usable);
        h[56..72].copy_from_slice(&disk_guid);
        put_u64(&mut h, 72, entries_lba);
        put_u32(&mut h, 80, ENTRY_COUNT);
        put_u32(&mut h, 84, ENTRY_SIZE);
        put_u32(&mut h, 88, entries_crc);
        let crc = crc32(&h[0..92]);
        put_u32(&mut h, 16, crc);
        h
    };

    // Protective MBR.
    let mut mbr = vec![0u8; bs as usize];
    let pe = 446;
    mbr[pe + 1] = 0x00; // CHS of start: 0/0/2
    mbr[pe + 2] = 0x02;
    mbr[pe + 4] = 0xEE;
    mbr[pe + 5] = 0xFF;
    mbr[pe + 6] = 0xFF;
    mbr[pe + 7] = 0xFF;
    put_u32(&mut mbr, pe + 8, 1);
    put_u32(&mut mbr, pe + 12, (n - 1).min(u32::MAX as u64) as u32);
    mbr[510] = 0x55;
    mbr[511] = 0xAA;

    dev.write_blocks(0, &mbr)?;
    dev.write_blocks(1, &header(1, n - 1, 2))?;
    dev.write_blocks(2, &entries)?;
    dev.write_blocks(n - 1 - entries_blocks, &entries)?;
    dev.write_blocks(n - 1, &header(n - 1, 1, n - 1 - entries_blocks))?;
    Ok(part)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::FileDevice;
    use crate::util::{get_u32, get_u64};

    #[test]
    fn layout_and_checksums() {
        let path = std::env::temp_dir().join(format!("windusb-gpt-{}.img", std::process::id()));
        let f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        f.set_len(64 << 20).unwrap();
        let mut dev = FileDevice::new(f, 512).unwrap();
        let p = wipe_and_partition(&mut dev).unwrap();
        assert_eq!(p.first_lba, 2048);
        assert_eq!((p.first_lba + p.block_count) % 2048, 0);

        let mut h = vec![0u8; 512];
        dev.read_blocks(1, &mut h).unwrap();
        assert_eq!(&h[0..8], b"EFI PART");
        let stored = get_u32(&h, 16);
        h[16..20].fill(0);
        assert_eq!(crc32(&h[0..92]), stored);
        assert_eq!(get_u64(&h, 32), dev.block_count() - 1);

        let mut e = vec![0u8; 16384];
        dev.read_blocks(2, &mut e).unwrap();
        assert_eq!(&e[0..16], &BASIC_DATA);
        assert_eq!(crc32(&e), get_u32(&h, 88));
        std::fs::remove_file(path).ok();
    }
}
