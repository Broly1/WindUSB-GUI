// The whole job, mirroring the desktop helper's flash():
//   check ISO -> GPT -> FAT32 -> copy everything but the install image
//   -> copy the install image, or split it (wimsplit.rs) straight from the ISO
//   -> write directories/FATs and flush. Nothing is written to phone storage.
//
// Messages are the desktop's English msgids, so the shared po/ catalogs
// translate them (the JNI layer runs them through i18n::tr_msg).

use std::fs::File;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::block::BlockDevice;
use crate::fat32::{Fat32, Geometry, MAX_FILE_SIZE};
use crate::gpt;
use crate::iso::IsoImage;
use crate::dd;
use crate::log;
use crate::unattend;
use crate::wimsplit::{self, PlanError};

/// Part size of the .swm files, same as the desktop (`wimlib-imagex split ... 3400`).
pub const SPLIT_PART_MB: u64 = 3400;
const MIB: u64 = 1024 * 1024;

pub trait Reporter {
    fn progress(&self, text: &str, fraction: f64);
    fn pulse(&self, text: &str);
}

fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("Cancelled".into())
    } else {
        Ok(())
    }
}

/// An I/O error during a copy: either the user cancelled, or `msg`.
fn io_fail(e: io::Error, cancel: &AtomicBool, msg: &str) -> String {
    if cancel.load(Ordering::Relaxed) || e.kind() == io::ErrorKind::Interrupted {
        return "Cancelled".into();
    }
    log("flash", &format!("{}: {}", msg, e));
    if e.kind() == io::ErrorKind::StorageFull {
        return "USB drive is full".into();
    }
    if e.kind() == io::ErrorKind::FileTooLarge {
        return "A file is larger than 4 GB and cannot be stored on FAT32".into();
    }
    msg.to_string()
}

/// What `check_iso` found: the install image's name and size.
pub struct IsoInfo {
    pub install_name: String,
    pub install_size: u64,
    pub is_wim: bool,
    pub total_size: u64,
    /// Windows build of the first image (22000+ is Windows 11), if readable.
    pub build: Option<u32>,
    /// WIM <ARCH>: 0 x86, 9 amd64, 12 arm64.
    pub arch: Option<u32>,
}

impl IsoInfo {
    /// The bypass is offered for Windows 11, and when the version is unknown.
    pub fn is_windows_11(&self) -> bool {
        self.build.map_or(true, |b| b >= 22000)
    }
}

/// What an ISO is, and so how it will be written.
pub enum IsoKind {
    /// A Windows installer: GPT + FAT32, files copied, install.wim split.
    Windows(IsoInfo),
    /// A hybrid ISO (Linux and others): written as-is, DD mode.
    Image(dd::ImageInfo),
}

/// Windows first; otherwise only a bootable hybrid ISO is accepted.
pub fn identify(file: File) -> Result<IsoKind, String> {
    let raw = file.try_clone().map_err(|e| e.to_string())?;
    let windows = check_iso(file);
    if let Ok(info) = windows {
        return Ok(IsoKind::Windows(info));
    }
    match dd::probe(&raw) {
        Ok(img) => Ok(IsoKind::Image(img)),
        Err(e) => {
            log("iso", &format!("not Windows ({}), not DD: {}", windows.err().unwrap_or_default(), e));
            Err(e)
        }
    }
}

pub fn check_iso(file: File) -> Result<IsoInfo, String> {
    let iso = IsoImage::open(file).map_err(|e| format!("Cannot read ISO: {}", e))?;
    let (inst, is_wim) = iso.install_image().ok_or("Invalid ISO: install.wim/esd not found")?;
    let (build, arch) = wim_version(&iso, inst);
    Ok(IsoInfo {
        install_name: inst.path.rsplit('/').next().unwrap_or("").to_string(),
        install_size: inst.size,
        is_wim,
        total_size: iso.entries.iter().map(|e| e.size).sum(),
        build,
        arch,
    })
}

/// Build and architecture of the first image, from the WIM/ESD's XML
/// description (stored uncompressed in both formats).
fn wim_version(iso: &IsoImage, inst: &crate::iso::Entry) -> (Option<u32>, Option<u32>) {
    use crate::wimsplit::ReadAt;
    let src = iso.at(inst);
    let mut h = [0u8; 208];
    if src.read_exact_at(&mut h, 0).is_err() || &h[..5] != b"MSWIM" {
        return (None, None);
    }
    let mut size = [0u8; 8];
    size[..7].copy_from_slice(&h[0x48..0x4f]);
    let size = u64::from_le_bytes(size).min(8 << 20);
    let off = u64::from_le_bytes(h[0x50..0x58].try_into().unwrap());
    let mut raw = vec![0u8; size as usize & !1];
    if src.read_exact_at(&mut raw, off).is_err() {
        return (None, None);
    }
    let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let xml = String::from_utf16_lossy(&units);
    let tag = |name: &str| -> Option<u32> {
        let open = format!("<{}>", name);
        let i = xml.find(&open)? + open.len();
        let j = xml[i..].find('<')? + i;
        xml[i..j].trim().parse().ok()
    };
    (tag("BUILD"), tag("ARCH"))
}

pub fn flash(
    dev: &mut dyn BlockDevice,
    drive_name: &str,
    iso_file: File,
    bypass_user: Option<&str>,
    cancel: &AtomicBool,
    rep: &dyn Reporter,
) -> Result<(), String> {
    let raw = iso_file.try_clone().map_err(|e| e.to_string())?;
    let windows = IsoImage::open(iso_file).ok().filter(|iso| iso.install_image().is_some());
    let Some(iso) = windows else {
        // Not Windows: DD mode, if (and only if) it's a bootable hybrid ISO.
        let img = dd::probe(&raw)?;
        return dd::write(dev, &raw, &img, cancel, rep);
    };
    drop(raw);
    flash_windows(dev, drive_name, iso, bypass_user, cancel, rep)
}

fn flash_windows(
    dev: &mut dyn BlockDevice,
    drive_name: &str,
    iso: IsoImage,
    bypass_user: Option<&str>,
    cancel: &AtomicBool,
    rep: &dyn Reporter,
) -> Result<(), String> {
    let (inst, is_wim) = iso.install_image().ok_or("Invalid ISO: install.wim/esd not found")?;
    let inst = inst.clone();
    // "Bypass Windows 11 requirements": checked before the stick is touched.
    let unattend = match bypass_user {
        Some(user) => {
            let user = unattend::check_user_name(user)?;
            let (_, arch) = wim_version(&iso, &inst);
            log("flash", &format!("bypass: on, local account {:?}, {}", user, unattend::arch_name(arch)));
            Some(unattend::bypass_xml(unattend::arch_name(arch), &user))
        }
        None => None,
    };
    let install_name = inst.path.rsplit('/').next().unwrap_or("install.wim").to_string();
    log("flash", &format!("found {} (wim={}, {} bytes)", inst.path, is_wim, inst.size));

    let must_split = inst.size > MAX_FILE_SIZE;
    if must_split && !is_wim {
        return Err("install.esd is larger than 4 GB and cannot be stored on FAT32".into());
    }

    if let Some(e) = iso.entries.iter().find(|e| e.size > MAX_FILE_SIZE && e.path != inst.path) {
        return Err(format!("{} is larger than 4 GB and cannot be stored on FAT32", e.path));
    }

    // Will it all fit? Checked before anything on the stick is touched.
    let bs = dev.block_size();
    let planned = gpt::layout(bs, dev.block_count()).map_err(|e| e.to_string())?;
    let geo = Geometry::compute(planned, bs).map_err(|e| e.to_string())?;
    let cb = geo.cluster_bytes();
    let needed: u64 = iso.entries.iter().map(|e| e.size.div_ceil(cb) * cb + if e.is_dir { cb } else { 0 }).sum::<u64>()
        + if must_split { inst.size / 50 } else { 0 };
    let capacity = geo.clusters as u64 * cb;
    if needed > capacity {
        return Err(format!(
            "USB drive is too small: needs {} MB, has {} MB",
            needed / MIB,
            capacity / MIB
        ));
    }

    // ── how to split: straight from the ISO onto the stick ──
    let mut plan = None;
    if must_split {
        match wimsplit::Plan::new(&iso.at(&inst), inst.size, SPLIT_PART_MB * MIB, "install.swm") {
            Ok(p) => {
                log("flash", &format!("splitting in Rust: {} parts", p.parts.len()));
                if let Some(big) = p.parts.iter().find(|p| p.size > MAX_FILE_SIZE) {
                    log("flash", &format!("{} would be {} bytes", big.name, big.size));
                    return Err("A file is larger than 4 GB and cannot be stored on FAT32".into());
                }
                plan = Some(p);
            }
            Err(PlanError::Unsupported(why)) => {
                log("flash", &format!("cannot split install.wim: {}", why));
                return Err(format!("install.wim cannot be split for FAT32: {}", why));
            }
            Err(PlanError::Io(e)) => return Err(format!("Cannot read ISO: {}", e)),
        }
    }
    let boot_total: u64 = iso.entries.iter().filter(|e| !e.is_dir && e.path != inst.path).map(|e| e.size).sum();
    let (boot_from, install_from) = (0.05, 0.25);
    let install_span = 0.97 - install_from;
    let install_total = plan.as_ref().map_or(inst.size, |p| p.total_size());
    let total_mb = install_total as f64 / MIB as f64;

    cancelled(cancel)?;

    // ── partition + format ──
    rep.progress(&format!("Formatting drive {}...", drive_name), boot_from);
    let part = gpt::wipe_and_partition(dev).map_err(|e| {
        log("flash", &format!("partitioning: {}", e));
        "Partitioning failed. Drive may have been removed.".to_string()
    })?;
    let mut fs = Fat32::format(dev, part, "WINDUSB").map_err(|e| {
        log("flash", &format!("format: {}", e));
        "Formatting failed. Drive may have been removed.".to_string()
    })?;
    log("flash", &format!("FAT32: {:?}", fs.geometry()));

    // ── everything except the install image ──
    let mut boot_done = 0u64;
    for e in &iso.entries {
        cancelled(cancel)?;
        if e.is_dir {
            fs.mkdir_all(&e.path).map_err(|err| io_fail(err, cancel, "Drive removed or error while writing boot files."))?;
            continue;
        }
        if e.path == inst.path || (unattend.is_some() && e.path.eq_ignore_ascii_case("autounattend.xml")) {
            continue;
        }
        let mut w = fs.create_file(&e.path).map_err(|err| io_fail(err, cancel, "Drive removed or error while writing boot files."))?;
        iso.copy_to(e, &mut w, cancel, &mut |n| {
            boot_done += n;
            let f = boot_from + (install_from - boot_from) * boot_done as f64 / boot_total.max(1) as f64;
            rep.progress("Extracting boot files...", f);
        })
        .and_then(|_| w.close())
        .map_err(|err| io_fail(err, cancel, "Drive removed or error while writing boot files."))?;
    }

    if let Some(xml) = &unattend {
        let mut w = fs.create_file("autounattend.xml").map_err(|e| io_fail(e, cancel, "Drive removed or error while writing boot files."))?;
        w.write_all(xml.as_bytes())
            .and_then(|_| w.close())
            .map_err(|e| io_fail(e, cancel, "Drive removed or error while writing boot files."))?;
    }

    // ── the install image: straight copy, or split into .swm parts ──
    const WRITE_FAIL: &str = "Drive removed or error while writing install image.";
    let report_install = |done: u64, fraction: f64| {
        rep.progress(
            &format!("Writing install image: {:.0} / {:.0} MB", done as f64 / MIB as f64, total_mb),
            install_from + install_span * fraction.min(1.0),
        );
    };
    match &plan {
        Some(plan) => {
            let src = iso.at(&inst);
            let mut done = 0u64;
            for (i, part) in plan.parts.iter().enumerate() {
                log("flash", &format!("writing {} ({} bytes)", part.name, part.size));
                let mut w = fs
                    .create_file(&format!("sources/{}", part.name))
                    .map_err(|e| io_fail(e, cancel, WRITE_FAIL))?;
                plan.write_part(i, &src, &mut w, &mut |n| {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
                    }
                    done += n;
                    report_install(done, done as f64 / install_total as f64);
                    Ok(())
                })
                .and_then(|_| w.close())
                .map_err(|e| io_fail(e, cancel, WRITE_FAIL))?;
            }
        }
        None => {
            let mut w = fs
                .create_file(&format!("sources/{}", install_name))
                .map_err(|e| io_fail(e, cancel, WRITE_FAIL))?;
            let mut done = 0u64;
            iso.copy_to(&inst, &mut w, cancel, &mut |n| {
                done += n;
                report_install(done, done as f64 / inst.size as f64);
            })
            .and_then(|_| w.close())
            .map_err(|e| io_fail(e, cancel, WRITE_FAIL))?;
        }
    }

    // ── directories, FATs, flush ──
    rep.pulse("Finishing writes, please don't unplug...");
    fs.finish().map_err(|e| {
        log("flash", &format!("finish: {}", e));
        "Drive disconnected during final sync.".to_string()
    })?;
    Ok(())
}
