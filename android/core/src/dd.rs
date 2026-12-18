// DD mode: write a hybrid ISO (Linux and most other OSes) to the drive as-is.
//
// Only images built to be written raw are accepted: a "hybrid" ISO carries,
// besides the ISO 9660 filesystem and its El Torito (CD) boot record, a disk
// boot sector with a partition table (MBR and/or GPT) in its first 32 KiB.
// That's what makes it boot from a USB stick. Plain ISOs (Windows, data
// discs) leave that area empty, and written raw they would not boot, so they
// are refused.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::block::BlockDevice;
use crate::flash::Reporter;
use crate::log;

const ISO_SECTOR: u64 = 2048;
const MIB: u64 = 1024 * 1024;

/// A hybrid ISO that can be written in DD mode.
#[derive(Debug)]
pub struct ImageInfo {
    /// Volume label, e.g. "Pop_OS_26.04_amd64".
    pub label: String,
    pub size: u64,
    pub gpt: bool,
}

/// Is this a bootable hybrid ISO? Err(untranslated reason) if not.
pub fn probe(file: &File) -> Result<ImageInfo, String> {
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut head = vec![0u8; 64 * 1024];
    if size < head.len() as u64 {
        return Err("The file is too small to be an ISO".into());
    }
    file.read_exact_at(&mut head, 0).map_err(|e| e.to_string())?;

    // ISO 9660 volume descriptors from sector 16: a primary (1) and an El Torito boot record (0).
    let mut label = None;
    let mut el_torito = false;
    for i in 16..32 {
        let d = &head[i * ISO_SECTOR as usize..(i + 1) * ISO_SECTOR as usize];
        if &d[1..6] != b"CD001" {
            break;
        }
        match d[0] {
            0 if d[7..30].starts_with(b"EL TORITO SPECIFICATION") => el_torito = true,
            1 => label = Some(String::from_utf8_lossy(&d[40..72]).trim().to_string()),
            255 => break,
            _ => {}
        }
    }
    let Some(label) = label else {
        return Err("Not an ISO image".into());
    };
    if !el_torito {
        return Err("This ISO is not bootable".into());
    }

    // The hybrid part: a disk boot sector with partitions that fit in the image.
    let sectors = size / 512;
    let mbr_ok = head[510] == 0x55 && head[511] == 0xAA;
    let gpt = &head[512..520] == b"EFI PART";
    let mut parts = 0;
    if mbr_ok {
        for e in head[446..510].chunks_exact(16) {
            let kind = e[4];
            let start = u32::from_le_bytes(e[8..12].try_into().unwrap()) as u64;
            let count = u32::from_le_bytes(e[12..16].try_into().unwrap()) as u64;
            if kind == 0 || count == 0 {
                continue;
            }
            // 0xEE (protective GPT) may claim the whole disk; others must lie inside the image.
            if kind != 0xEE && start + count > sectors + 2048 {
                return Err("The ISO's partition table is not valid".into());
            }
            parts += 1;
        }
    }
    if !mbr_ok || (parts == 0 && !gpt) {
        return Err(
            "Not a Windows ISO, and not a hybrid ISO that can be written in DD mode".into(),
        );
    }
    Ok(ImageInfo { label, size, gpt })
}

/// Writes the image to the start of the drive. Also clears the drive's last
/// MiB, so a backup GPT left by an earlier format can't confuse firmware.
pub fn write(
    dev: &mut dyn BlockDevice,
    file: &File,
    info: &ImageInfo,
    cancel: &AtomicBool,
    rep: &dyn Reporter,
) -> Result<(), String> {
    const WRITE_FAIL: &str = "Drive removed or error while writing image.";
    let fail = |e: io::Error| -> String {
        if cancel.load(Ordering::Relaxed) || e.kind() == io::ErrorKind::Interrupted {
            return "Cancelled".into();
        }
        log("dd", &format!("{}: {}", WRITE_FAIL, e));
        WRITE_FAIL.into()
    };
    let bs = dev.block_size() as u64;
    let capacity = dev.size_bytes();
    if info.size > capacity {
        return Err(format!(
            "USB drive is too small: needs {} MB, has {} MB",
            info.size.div_ceil(MIB),
            capacity / MIB
        ));
    }
    log("dd", &format!("writing {:?} ({} bytes, gpt={}) as-is", info.label, info.size, info.gpt));

    let total_mb = info.size as f64 / MIB as f64;
    rep.progress(&format!("Writing image: 0 / {:.0} MB", total_mb), 0.0);
    let tail_blocks = (MIB / bs).min(dev.block_count());
    let tail = dev.block_count() - tail_blocks;
    if tail * bs >= info.size {
        dev.zero_blocks(tail, tail_blocks).map_err(fail)?;
    }

    let chunk = 4 * MIB;
    let mut buf = vec![0u8; chunk as usize];
    let mut pos = 0u64;
    while pos < info.size {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let n = chunk.min(info.size - pos);
        file.read_exact_at(&mut buf[..n as usize], pos).map_err(|e| e.to_string())?;
        unsafe {
            libc::posix_fadvise(file.as_raw_fd(), pos as libc::off_t, n as libc::off_t, libc::POSIX_FADV_DONTNEED);
        }
        // Pad the last piece to a whole block.
        let padded = n.div_ceil(bs) * bs;
        buf[n as usize..padded as usize].fill(0);
        dev.write_blocks(pos / bs, &buf[..padded as usize]).map_err(fail)?;
        pos += n;
        rep.progress(
            &format!("Writing image: {:.0} / {:.0} MB", pos as f64 / MIB as f64, total_mb),
            0.97 * pos as f64 / info.size as f64,
        );
    }
    rep.pulse("Finishing writes, please don't unplug...");
    dev.flush().map_err(|e| {
        log("dd", &format!("flush: {}", e));
        "Drive disconnected during final sync.".to_string()
    })
}
