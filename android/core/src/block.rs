// A disk we can read and write by logical block. The phone talks to the USB
// stick through `usb::UsbMassStorage`; tests use `FileDevice` (a disk image).

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

pub trait BlockDevice: Send {
    /// Bytes per logical block (512 on almost every stick, sometimes 4096).
    fn block_size(&self) -> u32;
    fn block_count(&self) -> u64;
    /// `buf.len()` must be a multiple of `block_size()`.
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> io::Result<()>;
    /// `buf.len()` must be a multiple of `block_size()`.
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> io::Result<()>;
    /// Make sure everything written so far is on the medium.
    fn flush(&mut self) -> io::Result<()>;

    fn size_bytes(&self) -> u64 {
        self.block_count() * self.block_size() as u64
    }

    /// Write zeros over `count` blocks starting at `lba`, in large chunks.
    fn zero_blocks(&mut self, lba: u64, count: u64) -> io::Result<()> {
        let bs = self.block_size() as u64;
        let chunk_blocks = (1 << 20) / bs;
        let zeros = vec![0u8; (chunk_blocks * bs) as usize];
        let mut done = 0;
        while done < count {
            let n = chunk_blocks.min(count - done);
            self.write_blocks(lba + done, &zeros[..(n * bs) as usize])?;
            done += n;
        }
        Ok(())
    }
}

/// A disk image file used as a block device (tests and host tooling).
pub struct FileDevice {
    file: File,
    block_size: u32,
    blocks: u64,
}

impl FileDevice {
    pub fn new(file: File, block_size: u32) -> io::Result<Self> {
        let blocks = file.metadata()?.len() / block_size as u64;
        Ok(Self { file, block_size, blocks })
    }
}

impl BlockDevice for FileDevice {
    fn block_size(&self) -> u32 {
        self.block_size
    }
    fn block_count(&self) -> u64 {
        self.blocks
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> io::Result<()> {
        check_range(lba, buf.len(), self.block_size, self.blocks)?;
        self.file.read_exact_at(buf, lba * self.block_size as u64)
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> io::Result<()> {
        check_range(lba, buf.len(), self.block_size, self.blocks)?;
        self.file.write_all_at(buf, lba * self.block_size as u64)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_data()
    }
}

pub(crate) fn check_range(lba: u64, len: usize, bs: u32, blocks: u64) -> io::Result<()> {
    if len % bs as usize != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unaligned block I/O"));
    }
    let n = (len / bs as usize) as u64;
    if lba.checked_add(n).map_or(true, |end| end > blocks) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "block I/O past end of device"));
    }
    Ok(())
}
