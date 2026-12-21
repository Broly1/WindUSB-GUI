use gtk4::glib;
use gtk4::prelude::*;
use libadwaita::prelude::*;
use std::env;
use std::ffi::CString;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{self, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

mod about;
mod donate;
mod i18n;
mod links;
use i18n::{tr, tr_msg, trf};

// ───────────────────────── shared ─────────────────────────

static START: OnceLock<Instant> = OnceLock::new();

const APP_ID: &str = "io.github.windusb";

/// Live trace to stderr: [seconds] [tag] message
fn log(tag: &str, msg: &str) {
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f64();
    // Never panic if stderr is gone (terminal closed): a panic here would skip cleanup.
    let _ = writeln!(io::stderr(), "[{:8.3}] [{:<8}] {}", t, tag, msg);
}

/// Read a pipe and log every line as it arrives. Splits on \n and \r so
/// progress-style output (mkfs, 7z) shows up live too.
fn stream<R: Read + Send + 'static>(r: R, tag: &'static str) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buf: Vec<u8> = Vec::new();
        for b in BufReader::new(r).bytes() {
            match b {
                Ok(b'\n') | Ok(b'\r') => {
                    if !buf.is_empty() {
                        log(tag, &String::from_utf8_lossy(&buf));
                        buf.clear();
                    }
                }
                Ok(c) => buf.push(c),
                Err(_) => break,
            }
        }
        if !buf.is_empty() {
            log(tag, &String::from_utf8_lossy(&buf));
        }
    })
}

/// For commands whose output we need to read (lsblk, 7z l). Also logs it.
fn capture(cmd: &mut Command) -> Result<String, String> {
    log("RUN", &format!("{:?}", cmd));
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Failed to start {:?}: {}", cmd.get_program(), e))?;
    let s = String::from_utf8_lossy(&out.stdout).to_string();
    for l in s.lines().take(20) {
        log("out", l);
    }
    if s.lines().count() > 20 {
        log("out", "... (truncated)");
    }
    for l in String::from_utf8_lossy(&out.stderr).lines() {
        log("err", l);
    }
    log("exit", &format!("{}", out.status));
    Ok(s)
}

/// Path of a tool bundled in the AppImage (bin-local), or the bare name
/// to be resolved from the host PATH. Bundled tools NEED the bundled libs.
fn get_local_bin(bin_name: &str) -> String {
    if let Ok(appdir) = env::var("APPDIR") {
        let local_path = format!("{}/bin-local/{}", appdir, bin_name);
        if Path::new(&local_path).exists() {
            return local_path;
        }
    }
    bin_name.to_string()
}

/// Command for a HOST binary (sync, cp, du, ...). Strips the AppImage's
/// library overrides so it links against the system libs, not the
/// Ubuntu-built ones in lib-local.
fn host_cmd(name: &str) -> Command {
    let mut c = Command::new(name);
    c.env_remove("LD_LIBRARY_PATH");
    c.env_remove("LD_PRELOAD");
    c
}

fn get_system_dirty_bytes() -> f64 {
    let mut total_kb = 0.0;
    if let Ok(content) = fs::read_to_string("/proc/meminfo") {
        for line in content.lines() {
            if line.starts_with("Dirty:") || line.starts_with("Writeback:") {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 2 {
                    if let Ok(kb) = parts[1].parse::<f64>() {
                        total_kb += kb;
                    }
                }
            }
        }
    }
    total_kb * 1024.0
}

fn device_exists(drive: &str) -> bool {
    Path::new(drive).exists()
}

// ── free space / work directory selection ──

fn free_bytes(path: &str) -> Option<u64> {
    let c = CString::new(path).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(st.f_bavail as u64 * st.f_frsize as u64)
}

/// True for RAM-backed filesystems (tmpfs/ramfs), which must not hold the install image.
fn is_ram_backed(path: &str) -> bool {
    let c = match CString::new(path) {
        Ok(c) => c,
        Err(_) => return false,
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    const TMPFS_MAGIC: u64 = 0x0102_1994;
    const RAMFS_MAGIC: u64 = 0x8584_58f6;
    let t = (st.f_type as u64) & 0xFFFF_FFFF;
    t == TMPFS_MAGIC || t == RAMFS_MAGIC
}

/// Parse the exact size of `install_file` from `7z l -slt` output.
fn image_size_from_listing(listing: &str, install_file: &str) -> Option<u64> {
    let mut in_target = false;
    for line in listing.lines() {
        if let Some(p) = line.strip_prefix("Path = ") {
            in_target = p.replace('\\', "/").to_lowercase() == install_file;
        } else if in_target {
            if let Some(s) = line.strip_prefix("Size = ") {
                return s.trim().parse().ok();
            }
        }
    }
    None
}

/// First disk-backed candidate with enough free space for the extracted image.
/// /var/tmp comes before /tmp because /tmp is RAM-backed (tmpfs) on Fedora and
/// others; RAM-backed directories are skipped automatically.
fn pick_work_dir(needed: u64, iso_parent: Option<&str>) -> Result<String, String> {
    let mut candidates: Vec<String> = vec!["/var/tmp".into(), "/tmp".into()];
    if let Some(p) = iso_parent {
        candidates.push(p.to_string());
    }
    let mut report = Vec::new();
    for dir in &candidates {
        if is_ram_backed(dir) {
            report.push(format!("{}: RAM-backed, skipped", dir));
            continue;
        }
        match free_bytes(dir) {
            Some(free) if free >= needed => {
                log(
                    "helper",
                    &format!(
                        "work dir {} ({} MB free, need {} MB)",
                        dir,
                        free / 1024 / 1024,
                        needed / 1024 / 1024
                    ),
                );
                return Ok(dir.clone());
            }
            Some(free) => report.push(format!("{}: {} MB free", dir, free / 1024 / 1024)),
            None => report.push(format!("{}: unavailable", dir)),
        }
    }
    Err(format!(
        "Not enough temporary disk space: need {} MB ({}). Free up space and try again.",
        needed / 1024 / 1024,
        report.join(", ")
    ))
}

// ── mount / umount via syscalls (no dependency on host `mount` + libmount) ──

fn sys_mount_vfat(dev: &str, target: &str) -> Result<(), String> {
    let src = CString::new(dev).map_err(|e| e.to_string())?;
    let tgt = CString::new(target).map_err(|e| e.to_string())?;
    let fstype = CString::new("vfat").unwrap();
    let data = CString::new("iocharset=utf8").unwrap();

    // First try with utf8 charset, then fall back to kernel defaults.
    let rc = unsafe {
        libc::mount(
            src.as_ptr(),
            tgt.as_ptr(),
            fstype.as_ptr(),
            libc::MS_NOATIME,
            data.as_ptr() as *const libc::c_void,
        )
    };
    if rc == 0 {
        log("helper", &format!("mounted {} on {}", dev, target));
        return Ok(());
    }
    let first_err = io::Error::last_os_error();
    log(
        "helper",
        &format!(
            "mount with iocharset=utf8 failed ({}), retrying without",
            first_err
        ),
    );
    let rc = unsafe {
        libc::mount(
            src.as_ptr(),
            tgt.as_ptr(),
            fstype.as_ptr(),
            libc::MS_NOATIME,
            std::ptr::null(),
        )
    };
    if rc != 0 {
        return Err(format!("mount failed: {}", io::Error::last_os_error()));
    }
    log("helper", &format!("mounted {} on {}", dev, target));
    Ok(())
}

fn sys_umount(target: &str) -> bool {
    match CString::new(target) {
        Ok(t) => unsafe { libc::umount2(t.as_ptr(), 0) == 0 },
        Err(_) => false,
    }
}

fn sys_umount_lazy(target: &str) -> bool {
    match CString::new(target) {
        Ok(t) => unsafe { libc::umount2(t.as_ptr(), libc::MNT_DETACH) == 0 },
        Err(_) => false,
    }
}

fn main() {
    START.get_or_init(Instant::now);
    let args: Vec<String> = env::args().collect();
    if args.len() >= 2 && args[1] == "--flash" {
        let bypass = args.len() == 5 && args[4] == "--bypass";
        if args.len() != 4 && !bypass {
            eprintln!("usage: {} --flash <device> <iso> [--bypass]", args[0]);
            process::exit(2);
        }
        helper_main(&args[2], &args[3], bypass);
    }
    gui_main();
}

// ───────────────────── privileged helper ─────────────────────
// Runs as root via pkexec. Talks to the GUI over stdout (progress)
// and stdin (EOF == cancel). Diagnostics go to stderr.
// Messages stay in English; the GUI translates them (see src/i18n.rs).
// If you reword one, update its msgid in po/ too, or it shows in English.
//
// Protocol lines (stdout):
//   PROGRESS <fraction> <text>   determinate progress
//   PULSE <text>                 indeterminate (bar bounces)
//   DONE
//   ERROR <text>

static CANCELLED: AtomicBool = AtomicBool::new(false);
static CHILD_PID: AtomicI32 = AtomicI32::new(0);
static DIRS: Mutex<Option<(String, String)>> = Mutex::new(None);
static CANCEL_STARTED: AtomicBool = AtomicBool::new(false);
static SIG_PIPE_W: AtomicI32 = AtomicI32::new(-1);

fn emit(line: &str) {
    if line.starts_with("ERROR") || line == "DONE" {
        log("result", line);
    }
    let out = io::stdout();
    let mut l = out.lock();
    let _ = writeln!(l, "{}", line.replace('\n', " "));
    let _ = l.flush();
}

fn emit_progress(text: &str, fraction: f64) {
    log("progress", &format!("{:.0}% {}", fraction * 100.0, text));
    emit(&format!(
        "PROGRESS {:.4} {}",
        fraction.clamp(0.0, 1.0),
        text
    ));
}

/// Run a command, streaming its stdout/stderr live to our stderr trace.
/// Tracks the PID so a cancel can kill it. Returns Ok(success).
fn run(cmd: &mut Command) -> Result<bool, String> {
    if CANCELLED.load(Ordering::SeqCst) {
        return Err("Cancelled".into());
    }
    log("RUN", &format!("{:?}", cmd));
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to start {:?}: {}", cmd.get_program(), e))?;
    CHILD_PID.store(child.id() as i32, Ordering::SeqCst);
    // Cancel may have fired between the check above and the spawn.
    if CANCELLED.load(Ordering::SeqCst) {
        let _ = child.kill();
    }

    let h1 = stream(child.stdout.take().unwrap(), "out");
    let h2 = stream(child.stderr.take().unwrap(), "err");

    let status = child.wait();
    let _ = h1.join();
    let _ = h2.join();
    CHILD_PID.store(0, Ordering::SeqCst);
    log("exit", &format!("{:?}", status));

    if CANCELLED.load(Ordering::SeqCst) {
        return Err("Cancelled".into());
    }
    status
        .map(|s| s.success())
        .map_err(|e| format!("Wait failed: {}", e))
}

/// Remove the temp dirs. Idempotent and safe to call from several threads
/// (the removals simply find nothing to do the second time).
// ── keep desktop automounters off the drive while we write it ──
// Right after a flash the kernel re-reads the drive's partitions, and KDE or
// GNOME mounts them read-write at once. That alone changes the stick: the
// kernel sets the FAT "dirty" flag, file reads update access dates, and on a
// Windows flash the desktop would mount the new FAT32 partition while we are
// still writing to it. So for the whole flash a udev rule marks the drive and
// its partitions UDISKS_IGNORE (KDE's Solid only honours this one) and
// UDISKS_AUTO=0 (GNOME). It lives in /run, so it never outlives a reboot.

const UDEV_RULES_DIR: &str = "/run/udev/rules.d";
static AUTOMOUNT_RULE: Mutex<Option<String>> = Mutex::new(None);

fn automount_rule_path(pid: u32) -> String {
    format!("{}/99-windusb-{}.rules", UDEV_RULES_DIR, pid)
}

fn udevadm(args: &[&str]) -> bool {
    log("RUN", &format!("udevadm {}", args.join(" ")));
    host_cmd("udevadm")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Hide `drive` (e.g. /dev/sdb) and its partitions from desktop automounters
/// until unblock_automount(). Best effort: a failure only costs the block.
fn block_automount(drive: &str) {
    let Some(name) = Path::new(drive).file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let mut rule = String::from("# WindUSB: no automounting while this drive is being written\n");
    for k in [name.to_string(), format!("{}[0-9]*", name), format!("{}p[0-9]*", name)] {
        rule.push_str(&format!(
            "SUBSYSTEM==\"block\", KERNEL==\"{}\", ENV{{UDISKS_IGNORE}}=\"1\", ENV{{UDISKS_AUTO}}=\"0\"\n",
            k
        ));
    }
    let path = automount_rule_path(process::id());
    if let Err(e) = fs::create_dir_all(UDEV_RULES_DIR).and_then(|_| fs::write(&path, rule)) {
        log("helper", &format!("automount block: cannot write {}: {}", path, e));
        return;
    }
    *AUTOMOUNT_RULE.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
    if !udevadm(&["control", "--reload"]) {
        log("helper", "automount block: udevadm reload failed");
    }
    // Apply it to the drive as it is now, so the desktop lets go of it too.
    let _ = udevadm(&["trigger", "--action=change", "--settle", &format!("--sysname-match={}*", name)]);
    log("helper", &format!("automount blocked for {}", drive));
}

/// Let the events from our last writes (partition re-read, closing the device)
/// pass while the rule still applies; the rule is removed afterwards.
fn settle_udev() {
    thread::sleep(Duration::from_secs(1)); // udev's inotify watch reacts to the close
    let _ = udevadm(&["settle", "--timeout=15"]);
}

/// Remove the rule. Nothing is re-triggered: the drive is not mounted now,
/// and shows up as usual the next time it is plugged in.
fn unblock_automount() {
    let rule = AUTOMOUNT_RULE.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(path) = rule {
        log("cleanup", &format!("rm {}", path));
        let _ = fs::remove_file(&path);
        let _ = udevadm(&["control", "--reload"]);
    }
}

fn cleanup_dirs() {
    unblock_automount();
    let dirs = DIRS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some((usb, iso)) = dirs {
        log(
            "cleanup",
            &format!("umount -l {} ; rm {} {}", usb, usb, iso),
        );
        sys_umount_lazy(&usb);
        let _ = fs::remove_dir(&usb); // non-recursive on purpose
        let _ = fs::remove_dir_all(&iso);
    }
}

/// Start an orderly shutdown: stop the running tool, then guarantee cleanup
/// and exit even if the main thread is stuck. Safe to call repeatedly.
fn begin_cancel(reason: &str) {
    log("helper", &format!("{} -> cancelling", reason));
    CANCELLED.store(true, Ordering::SeqCst);
    if CANCEL_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let pid = CHILD_PID.load(Ordering::SeqCst);
    if pid > 0 {
        log("helper", &format!("killing child pid {}", pid));
        unsafe {
            libc::kill(pid, libc::SIGKILL);
        }
    }
    // Normally the main thread notices CANCELLED, cleans up and exits.
    // This is the failsafe in case it is stuck (e.g. in sync).
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(5));
        cleanup_dirs();
        process::exit(130);
    });
}

/// Async-signal-safe: just poke the self-pipe; a normal thread does the work.
extern "C" fn on_signal(_sig: libc::c_int) {
    let fd = SIG_PIPE_W.load(Ordering::Relaxed);
    if fd >= 0 {
        let b = 1u8;
        unsafe {
            libc::write(fd, &b as *const u8 as *const libc::c_void, 1);
        }
    }
}

/// Without this, Ctrl+C / closing the terminal / `kill` kills the root helper
/// instantly (default signal action) and nothing is cleaned up.
fn install_signal_handlers() {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        log("helper", "pipe2 failed, signal handling disabled");
        return;
    }
    let rfd = fds[0];
    SIG_PIPE_W.store(fds[1], Ordering::SeqCst);
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
        unsafe {
            libc::signal(sig, on_signal as *const () as libc::sighandler_t);
        }
    }
    thread::spawn(move || {
        let mut b = [0u8; 1];
        loop {
            // Read end is non-blocking too (same pipe2 flags), so poll gently.
            let n = unsafe { libc::read(rfd, b.as_mut_ptr() as *mut libc::c_void, 1) };
            if n > 0 {
                begin_cancel("signal received");
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    });
}

fn pid_alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) }
}

/// Remove leftovers from earlier runs that were hard-killed (SIGKILL, VM
/// power-off, crash). Only touches root-owned directories named
/// windusb_{usb,iso}_<pid> whose pid no longer exists.
/// Automount blocks left by helpers that were hard-killed (their pid is gone).
fn sweep_stale_automount_rules() {
    let Ok(rd) = fs::read_dir(UDEV_RULES_DIR) else {
        return;
    };
    let mut removed = false;
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(pid) = name
            .strip_prefix("99-windusb-")
            .and_then(|s| s.strip_suffix(".rules"))
            .and_then(|s| s.parse::<i32>().ok())
        else {
            continue;
        };
        if pid == process::id() as i32 || pid_alive(pid) {
            continue;
        }
        log("cleanup", &format!("removing stale {}", entry.path().display()));
        removed |= fs::remove_file(entry.path()).is_ok();
    }
    if removed {
        let _ = udevadm(&["control", "--reload"]);
    }
}

fn sweep_stale_dirs(extra_root: Option<&str>) {
    sweep_stale_automount_rules();
    let mut roots: Vec<String> = vec!["/var/tmp".into(), "/tmp".into()];
    if let Some(p) = extra_root {
        roots.push(p.to_string());
    }
    let me = process::id() as i32;
    for root in roots {
        let rd = match fs::read_dir(&root) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let (is_usb, pid_str) = if let Some(p) = name.strip_prefix("windusb_usb_") {
                (true, p)
            } else if let Some(p) = name.strip_prefix("windusb_iso_") {
                (false, p)
            } else {
                continue;
            };
            let pid: i32 = match pid_str.parse() {
                Ok(p) => p,
                Err(_) => continue,
            };
            if pid == me || pid_alive(pid) {
                continue;
            }
            let path = entry.path();
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if !meta.is_dir() || meta.uid() != 0 {
                continue;
            }
            let p = path.to_string_lossy().to_string();
            log("cleanup", &format!("removing stale {}", p));
            if is_usb {
                sys_umount_lazy(&p);
                let _ = fs::remove_dir(&p); // never recursive on a mount point
            } else {
                let _ = fs::remove_dir_all(&p);
            }
        }
    }
}

fn helper_main(drive: &str, iso: &str, bypass: bool) -> ! {
    if unsafe { libc::getuid() } != 0 {
        emit("ERROR Helper must run as root");
        process::exit(1);
    }
    log("helper", &format!("started: drive={} iso={} bypass={}", drive, iso, bypass));

    // Ctrl+C / SIGTERM / SIGHUP must trigger cleanup instead of killing us.
    install_signal_handlers();

    // Cancel watcher: GUI closing our stdin means "stop" (also fires if the
    // GUI crashes or is SIGKILLed, since the kernel closes the pipe).
    thread::spawn(|| {
        let mut buf = [0u8; 64];
        let mut stdin = io::stdin();
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
        begin_cancel("stdin closed");
    });

    // Leftovers from earlier runs that were hard-killed.
    let iso_parent = Path::new(iso).parent().map(|p| p.to_string_lossy().to_string());
    sweep_stale_dirs(iso_parent.as_deref());

    // catch_unwind: a panic must still reach cleanup_dirs().
    let result = std::panic::catch_unwind(|| flash(drive, iso, bypass))
        .unwrap_or_else(|_| Err("Internal error".to_string()));
    if AUTOMOUNT_RULE.lock().map(|r| r.is_some()).unwrap_or(false) && !CANCELLED.load(Ordering::SeqCst) {
        emit("PULSE Finishing writes, please don't unplug...");
        settle_udev();
    }
    cleanup_dirs(); // also removes the automount block
    match result {
        Ok(()) => {
            emit("DONE");
            process::exit(0);
        }
        Err(e) => {
            emit(&format!("ERROR {}", e));
            process::exit(1);
        }
    }
}

fn validate_drive(drive: &str) -> Result<String, String> {
    let canon = fs::canonicalize(drive).map_err(|e| format!("Device not found: {}", e))?;
    let canon_s = canon.to_string_lossy().to_string();
    if !canon_s.starts_with("/dev/") {
        return Err("Target is not under /dev".into());
    }
    let meta = fs::metadata(&canon).map_err(|e| format!("Cannot stat device: {}", e))?;
    if !meta.file_type().is_block_device() {
        return Err("Target is not a block device".into());
    }
    let text = capture(Command::new(get_local_bin("lsblk")).args(["-dnro", "TYPE,TRAN", &canon_s]))
        .map_err(|e| format!("lsblk failed: {}", e))?;
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.first() != Some(&"disk") || parts.get(1) != Some(&"usb") {
        return Err("Refusing to write: target is not a USB disk".into());
    }
    Ok(canon_s)
}

/// Decode the octal escapes (\040 for space, etc.) used in /proc/mounts.
fn unescape_mount_path(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 3 < b.len()
            && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            let v = ((b[i + 1] - b'0') as u32) * 64
                + ((b[i + 2] - b'0') as u32) * 8
                + (b[i + 3] - b'0') as u32;
            out.push(v as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Unmount every mounted partition of `drive`. umount2() takes the MOUNT
/// POINT, so we read it from the second field of /proc/mounts.
fn unmount_device(drive: &str) {
    if let Ok(mounts) = fs::read_to_string("/proc/mounts") {
        for line in mounts.lines() {
            let mut it = line.split_whitespace();
            let dev = it.next().unwrap_or("");
            let mountpoint = it.next().unwrap_or("");
            if let Some(rest) = dev.strip_prefix(drive) {
                if rest.is_empty() || rest.chars().all(|c| c.is_ascii_digit() || c == 'p') {
                    let mp = unescape_mount_path(mountpoint);
                    log("helper", &format!("unmounting {} from {}", dev, mp));
                    if !sys_umount_lazy(&mp) {
                        log(
                            "helper",
                            &format!("umount {} failed: {}", mp, io::Error::last_os_error()),
                        );
                    }
                }
            }
        }
    }
}

/// The USB drive as a block device for the DD writer shared with Android.
/// Syncs every 32 MiB, so progress follows what reaches the stick rather
/// than what sits in the page cache, and the final sync is short.
struct LinuxDisk {
    file: fs::File,
    size: u64,
    unsynced: u64,
}

impl windusb::block::BlockDevice for LinuxDisk {
    fn block_size(&self) -> u32 {
        512
    }
    fn block_count(&self) -> u64 {
        self.size / 512
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> io::Result<()> {
        use std::os::unix::fs::FileExt;
        self.file.read_exact_at(buf, lba * 512)
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> io::Result<()> {
        use std::os::unix::fs::FileExt;
        self.file.write_all_at(buf, lba * 512)?;
        self.unsynced += buf.len() as u64;
        if self.unsynced >= 32 << 20 {
            self.file.sync_data()?;
            self.unsynced = 0;
        }
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.unsynced = 0;
        self.file.sync_all()
    }
}

struct HelperReporter;

impl windusb::flash::Reporter for HelperReporter {
    fn progress(&self, text: &str, fraction: f64) {
        emit_progress(text, fraction);
    }
    fn pulse(&self, text: &str) {
        emit(&format!("PULSE {}", text));
    }
}

/// DD mode: write a hybrid ISO (Linux and others) to the drive as-is.
fn flash_dd(drive: &str, iso: &fs::File, info: &windusb::dd::ImageInfo) -> Result<(), String> {
    log(
        "helper",
        &format!("DD image {:?} ({} bytes, gpt={})", info.label, info.size, info.gpt),
    );
    emit_progress(&format!("Formatting drive {}...", drive), 0.0);
    unmount_device(drive);
    if !device_exists(drive) {
        return Err("Drive disconnected before formatting".into());
    }
    let _ = run(Command::new(get_local_bin("blockdev")).args(["--flushbufs", drive]));
    let _ = run(Command::new(get_local_bin("wipefs")).args(["-af", drive]));

    // O_EXCL: the kernel refuses if anything still has the drive mounted.
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_EXCL)
        .open(drive)
        .map_err(|e| format!("Cannot open {}: {}", drive, e))?;
    let size = {
        use std::io::Seek;
        (&file)
            .seek(io::SeekFrom::End(0))
            .map_err(|e| format!("Cannot read drive size: {}", e))?
    };
    let mut disk = LinuxDisk { file, size, unsynced: 0 };
    windusb::dd::write(&mut disk, iso, info, &CANCELLED, &HelperReporter)?;
    drop(disk);

    // Let the kernel (and the desktop) see the image's partitions.
    let _ = run(Command::new(get_local_bin("partprobe")).arg(drive));
    if !device_exists(drive) {
        return Err("Drive was unplugged during final sync.".into());
    }
    Ok(())
}

fn flash(drive_arg: &str, iso_arg: &str, bypass: bool) -> Result<(), String> {
    let drive = validate_drive(drive_arg)?;
    block_automount(&drive);
    let iso = fs::canonicalize(iso_arg).map_err(|e| format!("ISO not found: {}", e))?;
    if !iso.is_file() {
        return Err("ISO path is not a regular file".into());
    }
    let iso_s = iso.to_string_lossy().to_string();
    let z_bin = get_local_bin("7z");

    // Find install image inside the ISO (-slt gives exact sizes).
    let listing = capture(Command::new(&z_bin).args(["l", "-slt", &iso_s]))
        .map_err(|e| format!("7z failed: {}", e))?;
    let stdout = listing.to_lowercase();
    let (install_file, is_wim) = if stdout.contains("sources/install.wim") {
        ("sources/install.wim", true)
    } else if stdout.contains("sources/install.esd") {
        ("sources/install.esd", false)
    } else {
        // Not Windows: a hybrid ISO is written as-is (DD mode), anything else is refused.
        let f = fs::File::open(&iso).map_err(|e| format!("Cannot open ISO: {}", e))?;
        let info = windusb::dd::probe(&f)?;
        return flash_dd(&drive, &f, &info);
    };
    log(
        "helper",
        &format!("found {} (wim={})", install_file, is_wim),
    );
    let install_name = install_file.rsplit('/').next().unwrap().to_string();

    // Exact size if we can parse it, otherwise the ISO size (always >= the image).
    let image_size = image_size_from_listing(&listing, install_file)
        .or_else(|| fs::metadata(&iso).ok().map(|m| m.len()))
        .unwrap_or(0);
    log(
        "helper",
        &format!("install image size (listing): {} bytes", image_size),
    );
    let needed = image_size + image_size / 50; // ~2% filesystem slack
    let iso_parent = iso.parent().map(|p| p.to_string_lossy().to_string());
    let work_base = pick_work_dir(needed, iso_parent.as_deref())?;

    let pid = process::id();
    let usb_mt = format!("/tmp/windusb_usb_{}", pid); // tiny mount point, RAM-backed is fine
    let iso_mt = format!("{}/windusb_iso_{}", work_base, pid); // big temp file, disk-backed
    // Register BEFORE creating, so any failure (or cancel) from here on is cleaned up.
    *DIRS.lock().unwrap_or_else(|e| e.into_inner()) = Some((usb_mt.clone(), iso_mt.clone()));
    fs::create_dir(&usb_mt).map_err(|e| format!("Cannot create {}: {}", usb_mt, e))?;
    fs::create_dir(&iso_mt).map_err(|e| format!("Cannot create {}: {}", iso_mt, e))?;
    log("helper", &format!("temp dirs: {} {}", usb_mt, iso_mt));

    // ── format ──
    emit_progress(&format!("Formatting drive {}...", drive), 0.02);
    unmount_device(&drive);
    if !device_exists(&drive) {
        return Err("Drive disconnected before formatting".into());
    }
    let _ = run(Command::new(get_local_bin("blockdev")).args(["--flushbufs", &drive]));
    let _ = run(Command::new(get_local_bin("wipefs")).args(["-af", &drive]));
    let _ = run(Command::new(get_local_bin("sgdisk")).args(["-Z", &drive]));
    if !run(Command::new(get_local_bin("sgdisk")).args(["-n=1:0:0", "-t=1:0700", &drive]))? {
        return Err("Partitioning failed (sgdisk). Drive may have been removed.".into());
    }
    let _ = run(Command::new(get_local_bin("partprobe")).arg(&drive));

    let part = if drive.chars().last().map_or(false, |c| c.is_ascii_digit()) {
        format!("{}p1", drive)
    } else {
        format!("{}1", drive)
    };
    log("helper", &format!("waiting for partition {}", part));
    for _ in 0..20 {
        if Path::new(&part).exists() {
            break;
        }
        thread::sleep(Duration::from_millis(250));
    }
    thread::sleep(Duration::from_secs(1));
    let part_exists = Path::new(&part).exists();
    log("helper", &format!("partition exists: {}", part_exists));
    if !part_exists {
        return Err("Partition did not appear after partitioning.".into());
    }

    if !run(Command::new(get_local_bin("mkfs.fat")).args(["-F32", "-I", "-n", "WINDUSB", &part]))? {
        return Err("Formatting failed. Drive may have been removed.".into());
    }
    if let Err(e) = sys_mount_vfat(&part, &usb_mt) {
        return Err(format!("Failed to mount USB drive: {}", e));
    }

    // ── extract install image to temp ──
    emit_progress("Extracting install image...", 0.04);
    let ok = run(Command::new(&z_bin).args([
        "e",
        "-bd",
        &iso_s,
        &format!("-o{}", iso_mt),
        install_file,
        "-y",
    ]))?;
    if !ok || !device_exists(&drive) {
        return Err("Failed to extract install.wim/esd from ISO".into());
    }
    let install_full_path = format!("{}/{}", iso_mt, install_name);
    let wim_size = fs::metadata(&install_full_path)
        .map(|m| m.len() as f64)
        .unwrap_or(image_size as f64);
    log(
        "helper",
        &format!("install image size: {:.0} bytes", wim_size),
    );

    if !is_wim && wim_size >= 4_294_967_295.0 {
        return Err("install.esd is larger than 4 GB and cannot be stored on FAT32".into());
    }

    // ── progress monitor ──
    let active = Arc::new(AtomicBool::new(true));
    let phase = Arc::new(AtomicU8::new(1));
    {
        let active = active.clone();
        let phase = phase.clone();
        let usb_mt = usb_mt.clone();
        let drive = drive.clone();
        thread::spawn(move || {
            let total_mb = wim_size / 1024.0 / 1024.0;
            let mut baseline = 0.0;
            while active.load(Ordering::SeqCst) {
                if !device_exists(&drive) {
                    break;
                }
                let out = host_cmd("du").args(["-sb", &usb_mt]).output();
                if let Ok(out) = out {
                    let s = String::from_utf8_lossy(&out.stdout);
                    if let Some(Ok(cur)) = s.split_whitespace().next().map(|x| x.parse::<f64>()) {
                        if phase.load(Ordering::SeqCst) == 1 {
                            let dirty = get_system_dirty_bytes();
                            let actual = (cur - dirty).max(0.0);
                            let p = 0.05 + ((actual / 500_000_000.0).min(1.0) * 0.20);
                            emit_progress("Extracting boot files...", p);
                            baseline = cur;
                        } else {
                            let done = (cur - baseline).max(0.0);
                            let p = 0.25 + ((done / wim_size).min(1.0) * 0.55);
                            emit_progress(
                                &format!(
                                    "Writing install image: {:.0} / {:.0} MB",
                                    done / 1024.0 / 1024.0,
                                    total_mb
                                ),
                                p,
                            );
                        }
                    }
                }
                thread::sleep(Duration::from_millis(500));
            }
        });
    }

    // ── extract everything except the install image onto the USB ──
    let ok = run(Command::new(&z_bin).args([
        "x",
        "-bd",
        &iso_s,
        &format!("-o{}", usb_mt),
        &format!("-xr!{}", install_name),
        "-y",
    ]));
    if !matches!(ok, Ok(true)) || !device_exists(&drive) {
        active.store(false, Ordering::SeqCst);
        return Err(match ok {
            Err(e) => e,
            _ => "Drive removed or 7z error during extraction.".into(),
        });
    }
    phase.store(2, Ordering::SeqCst);

    // ── "Bypass Windows 11 requirements": autounattend.xml at the root ──
    // Windows Setup reads it from removable drives by itself. It replaces any
    // autounattend.xml the ISO brought (FAT32 names are case-insensitive).
    if bypass {
        let arch = fs::File::open(&iso)
            .ok()
            .and_then(|f| windusb::flash::check_iso(f).ok())
            .and_then(|i| i.arch);
        let arch = windusb::unattend::arch_name(arch);
        log("helper", &format!("bypass: on, {}", arch));
        let xml = format!("{}/autounattend.xml", usb_mt);
        if let Err(e) = fs::write(&xml, windusb::unattend::bypass_xml(arch)) {
            active.store(false, Ordering::SeqCst);
            return Err(format!("Cannot write autounattend.xml: {}", e));
        }
    }

    // ── split (wim) or copy (esd) ──
    let ok = if is_wim {
        let dst = format!("{}/sources/install.swm", usb_mt);
        run(Command::new(get_local_bin("wimlib-imagex")).args([
            "split",
            &install_full_path,
            &dst,
            "3400",
        ]))
    } else {
        let dst = format!("{}/sources/install.esd", usb_mt);
        run(host_cmd("cp").args([&install_full_path, &dst]))
    };
    active.store(false, Ordering::SeqCst);
    if !matches!(ok, Ok(true)) || !device_exists(&drive) {
        return Err(match ok {
            Err(e) => e,
            _ => "Drive removed or error while writing install image.".into(),
        });
    }
    let _ = fs::remove_file(&install_full_path);

    // ── flush + unmount (both can block, so run them off-thread) ──
    let initial_dirty = get_system_dirty_bytes().max(1.0);
    log(
        "helper",
        &format!(
            "dirty before sync: {:.1} MB",
            initial_dirty / 1024.0 / 1024.0
        ),
    );
    let finish_done = Arc::new(AtomicBool::new(false));
    {
        let finish_done = finish_done.clone();
        let usb_mt = usb_mt.clone();
        thread::spawn(move || {
            let _ = run(&mut host_cmd("sync"));
            if !sys_umount(&usb_mt) {
                log(
                    "helper",
                    &format!(
                        "umount failed ({}), trying lazy",
                        io::Error::last_os_error()
                    ),
                );
                sys_umount_lazy(&usb_mt);
            }
            finish_done.store(true, Ordering::SeqCst);
        });
    }
    while !finish_done.load(Ordering::SeqCst) {
        if CANCELLED.load(Ordering::SeqCst) {
            return Err("Cancelled".into());
        }
        if !device_exists(&drive) {
            return Err("Drive disconnected during final sync.".into());
        }
        let dirty = get_system_dirty_bytes();
        if dirty > 10.0 * 1024.0 * 1024.0 {
            let p = 0.80 + ((1.0 - (dirty / initial_dirty)) * 0.19);
            emit_progress(
                &format!("Flushing cache: {:.1} MB left", dirty / 1024.0 / 1024.0),
                p.min(0.99),
            );
        } else {
            emit("PULSE Finishing writes, please don't unplug...");
        }
        thread::sleep(Duration::from_millis(200));
    }
    if !device_exists(&drive) {
        return Err("Drive was unplugged during final sync.".into());
    }
    Ok(())
}

// ─────────────────────────── GUI ───────────────────────────
// Runs as the normal user.

struct AppState {
    drive: Option<String>,
    iso: Option<PathBuf>,
    /// "Bypass Windows 11 requirements": off unless the user turns it on,
    /// and only ever on for a Windows 11 ISO (the switch is hidden otherwise).
    bypass: bool,
}

enum ProgressMsg {
    Update(String, f64),
    Pulse(String),
    Finished,
    Error(String),
}

// Keeping this open keeps the helper alive; dropping it cancels the flash.
static HELPER_STDIN: Mutex<Option<ChildStdin>> = Mutex::new(None);

fn close_helper_pipe() {
    if let Ok(mut g) = HELPER_STDIN.lock() {
        if g.take().is_some() {
            log("gui", "closed helper stdin (cancel signal)");
        }
    }
}

fn cleanup_processes() {
    log("gui", "exiting");
    close_helper_pipe();
    // Give the helper a moment to see EOF before we vanish.
    thread::sleep(Duration::from_millis(100));
    process::exit(0);
}

fn gui_main() {
    log("gui", "starting");
    ctrlc::set_handler(move || {
        cleanup_processes();
    })
    .expect("Error setting Ctrl-C handler");

    // X11 WM_CLASS comes from the program name; make it match the app id too.
    glib::set_prgname(Some(APP_ID));
    install_desktop_entry();

    let app = libadwaita::Application::builder()
        .application_id(APP_ID)
        .build();
    app.connect_activate(build_ui);
    app.run();
}

/// Quote a path for a .desktop Exec= key (Desktop Entry spec, "Exec key").
fn desktop_exec_quote(path: &str) -> String {
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// On Wayland the compositor (KWin, GNOME Shell, ...) picks the window icon by
/// looking up <app id>.desktop, so an AppImage that was never "installed" shows
/// a generic icon. Write a hidden entry plus the icon into the user's data dir.
/// Hidden (NoDisplay) so it doesn't add a menu item that goes stale when the
/// AppImage is moved; it's rewritten on every launch if the path changed.
/// An entry at the same path that we didn't write (no X-WindUSB-Generated) is
/// left alone: AppImage managers such as AppManager install the bundled
/// io.github.windusb.desktop there, and overwriting it hid the app.
fn install_desktop_entry() {
    let (Some(appimage), Ok(appdir)) = (env::var_os("APPIMAGE"), env::var("APPDIR")) else {
        return; // not running from an AppImage (e.g. cargo run)
    };
    if unsafe { libc::getuid() } == 0 {
        return; // don't litter root's home
    }
    let data_home = match env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => match env::var_os("HOME") {
            Some(h) => PathBuf::from(h).join(".local/share"),
            None => return,
        },
    };

    let icon_dir = data_home.join("icons/hicolor/256x256/apps");
    let icon_path = icon_dir.join(format!("{}.png", APP_ID));
    let desktop_dir = data_home.join("applications");
    let desktop_path = desktop_dir.join(format!("{}.desktop", APP_ID));

    // Someone else's entry (an AppImage manager, a distro package, the user's
    // own) already gives GNOME/KDE the icon for our app id: keep it as it is.
    if let Ok(existing) = fs::read_to_string(&desktop_path) {
        if !existing.lines().any(|l| l.trim() == "X-WindUSB-Generated=true") {
            log("gui", &format!("desktop entry: keeping {} (not ours)", desktop_path.display()));
            return;
        }
    }

    let icon_src = Path::new(&appdir).join(format!("{}.png", APP_ID));
    let icon_changed = match (fs::read(&icon_src), fs::read(&icon_path)) {
        (Ok(new), Ok(old)) => new != old,
        (Ok(_), Err(_)) => true,
        (Err(e), _) => {
            log("gui", &format!("desktop entry: no icon at {}: {}", icon_src.display(), e));
            return;
        }
    };
    if icon_changed {
        if let Err(e) = fs::create_dir_all(&icon_dir).and_then(|_| fs::copy(&icon_src, &icon_path)) {
            log("gui", &format!("desktop entry: cannot write {}: {}", icon_path.display(), e));
            return;
        }
    }

    // Absolute Icon= path: works even when a stale icon-theme.cache in
    // ~/.local/share/icons/hicolor hides newly added theme icons.
    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=WindUSB\n\
         Comment=Create Windows Bootable USB\n\
         Exec={}\n\
         Icon={}\n\
         Terminal=false\n\
         Categories=System;\n\
         StartupWMClass={}\n\
         NoDisplay=true\n\
         X-WindUSB-Generated=true\n",
        desktop_exec_quote(&appimage.to_string_lossy()),
        icon_path.display(),
        APP_ID,
    );
    if !icon_changed && fs::read_to_string(&desktop_path).ok().as_deref() == Some(entry.as_str()) {
        return; // already up to date
    }
    if let Err(e) = fs::create_dir_all(&desktop_dir).and_then(|_| fs::write(&desktop_path, &entry)) {
        log("gui", &format!("desktop entry: cannot write {}: {}", desktop_path.display(), e));
        return;
    }
    log("gui", &format!("desktop entry: installed {}", desktop_path.display()));

    // KWin reads the .desktop file directly, but Plasma's task manager goes
    // through the KService cache, so refresh it now (before our window maps).
    // Host binaries: drop the AppImage's bundled lib path.
    for tool in ["kbuildsycoca6", "kbuildsycoca5"] {
        let ok = Command::new(tool)
            .env_remove("LD_LIBRARY_PATH")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            log("gui", &format!("desktop entry: refreshed cache with {}", tool));
            break;
        }
    }
}

/// What the selected ISO is, and so how the helper will write it.
enum IsoKind {
    /// win11: offer the requirements bypass (Windows 11, or version unknown).
    Windows { win11: bool },
    /// A hybrid ISO written as-is; the volume label, e.g. "Pop_OS_26.04_amd64".
    Image(String),
}

/// Windows first (same 7z check as the helper); otherwise only a bootable
/// hybrid ISO is accepted. Err(untranslated reason) if neither.
fn classify_iso(path: &Path) -> Result<IsoKind, String> {
    let z_bin = get_local_bin("7z");
    if let Ok(s) = capture(Command::new(z_bin).args(["l", &path.to_string_lossy()])) {
        let l = s.to_lowercase();
        if l.contains("sources/install.wim") || l.contains("sources/install.esd") {
            let win11 = fs::File::open(path)
                .ok()
                .and_then(|f| windusb::flash::check_iso(f).ok())
                .map_or(true, |i| i.is_windows_11());
            return Ok(IsoKind::Windows { win11 });
        }
    }
    let f = fs::File::open(path).map_err(|e| format!("Cannot open ISO: {}", e))?;
    let info = windusb::dd::probe(&f)?;
    log("gui", &format!("DD image {:?} ({} bytes)", info.label, info.size));
    Ok(IsoKind::Image(info.label))
}

fn spawn_helper(drive: String, iso: PathBuf, bypass: bool, tx: mpsc::Sender<ProgressMsg>) {
    let exe = env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|| env::current_exe().ok());
    let exe = match exe {
        Some(e) => e,
        None => {
            let _ = tx.send(ProgressMsg::Error("Cannot locate application path".into()));
            return;
        }
    };

    log(
        "gui",
        &format!(
            "pkexec {} --flash {} {}{}",
            exe.display(),
            drive,
            iso.display(),
            if bypass { " --bypass" } else { "" }
        ),
    );
    let mut cmd = Command::new("pkexec");
    cmd.arg(&exe).arg("--flash").arg(&drive).arg(&iso);
    if bypass {
        cmd.arg("--bypass");
    }
    let mut child = match cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(ProgressMsg::Error(format!("Cannot start pkexec: {}", e)));
            return;
        }
    };

    if let Some(stdin) = child.stdin.take() {
        *HELPER_STDIN.lock().unwrap() = Some(stdin);
    }
    let stdout = child.stdout.take();

    thread::spawn(move || {
        let mut finished = false;
        if let Some(out) = stdout {
            for line in BufReader::new(out).lines() {
                let line = match line {
                    Ok(l) => l,
                    Err(_) => break,
                };
                // PULSE lines arrive every 200 ms; don't flood the trace with them.
                if !line.starts_with("PULSE ") {
                    log("gui<-", &line);
                }
                if let Some(rest) = line.strip_prefix("PROGRESS ") {
                    let mut it = rest.splitn(2, ' ');
                    let frac = it.next().and_then(|f| f.parse::<f64>().ok()).unwrap_or(0.0);
                    let text = it.next().unwrap_or("").to_string();
                    let _ = tx.send(ProgressMsg::Update(text, frac));
                } else if let Some(text) = line.strip_prefix("PULSE ") {
                    let _ = tx.send(ProgressMsg::Pulse(text.to_string()));
                } else if line == "DONE" {
                    finished = true;
                    let _ = tx.send(ProgressMsg::Finished);
                } else if let Some(e) = line.strip_prefix("ERROR ") {
                    finished = true;
                    let _ = tx.send(ProgressMsg::Error(e.to_string()));
                }
            }
        }
        let status = child.wait();
        log("gui", &format!("helper exited: {:?}", status));
        close_helper_pipe();
        if !finished {
            let msg = match status.ok().and_then(|s| s.code()) {
                Some(126) | Some(127) => "Authentication was cancelled or failed.",
                _ => "The flashing helper exited unexpectedly.",
            };
            let _ = tx.send(ProgressMsg::Error(msg.into()));
        }
    });
}

const APP_CSS: &str = "
    button.pill-btn { border-radius: 99px; padding-left: 24px; padding-right: 24px; min-height: 38px; }
    .invalid-iso { background-color: alpha(@error_color, 0.15); border: 1px solid @error_color; border-radius: 12px; }
    .invalid-iso label { color: @error_color; }
    .title-4 { margin-bottom: 8px; }

    progressbar progress {
        background-color: @accent_bg_color;
        background-image: none;
        min-height: 12px;
        border-radius: 99px;
    }

    progressbar trough {
        background-color: alpha(@accent_bg_color, 0.15);
        min-height: 12px;
        border-radius: 99px;
    }
";

fn build_ui(app: &libadwaita::Application) {
    // Icon setup: let GTK find the bundled hicolor icon inside the AppImage.
    if let Some(display) = gtk4::gdk::Display::default() {
        if let Ok(appdir) = env::var("APPDIR") {
            gtk4::IconTheme::for_display(&display)
                .add_search_path(format!("{}/usr/share/icons", appdir));
        }
    }
    gtk4::Window::set_default_icon_name(APP_ID);

    let provider = gtk4::CssProvider::new();
    let css = format!("{}{}", APP_CSS, donate::CSS);
    provider.load_from_data(css.as_bytes());
    gtk4::StyleContext::add_provider_for_display(
        &gtk4::gdk::Display::default().expect("Could not connect to a display."),
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    // No forced color scheme: libadwaita follows the system light/dark setting.

    let state = Arc::new(Mutex::new(AppState {
        drive: None,
        iso: None,
        bypass: false,
    }));
    let window = libadwaita::ApplicationWindow::builder()
        .application(app)
        .title(&tr("WindUSB Creator"))
        .default_width(550)
        .default_height(380)
        .resizable(false)
        .build();
    window.connect_close_request(|_| {
        cleanup_processes();
        gtk4::Inhibit(false)
    });
    about::install_actions(&window);
    let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let header_bar = libadwaita::HeaderBar::new();
    header_bar.set_show_end_title_buttons(true);
    header_bar.pack_end(&about::menu_button());
    let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    content_box.set_margin_start(30);
    content_box.set_margin_end(30);
    content_box.set_margin_top(30);
    content_box.set_margin_bottom(4); // the donate footer below supplies the rest
    content_box.set_vexpand(true); // keeps the donate footer pinned to the bottom
    let stack = gtk4::Stack::new();
    stack.set_transition_type(gtk4::StackTransitionType::SlideLeftRight);
    let status_label = gtk4::Label::builder()
        .label(&tr("Waiting..."))
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .build();
    let progress_bar = gtk4::ProgressBar::new();
    progress_bar.set_pulse_step(0.15);
    let percent_label = gtk4::Label::builder()
        .label("0%")
        .width_chars(5)
        .valign(gtk4::Align::Center)
        .build();
    percent_label.add_css_class("caption");
    let finish_btn = gtk4::Button::with_label(&tr("Finish & Exit"));
    finish_btn.add_css_class("suggested-action");
    finish_btn.add_css_class("pill-btn");
    finish_btn.set_visible(false);
    finish_btn.connect_clicked(|_| {
        cleanup_processes();
    });
    let cancel_btn = gtk4::Button::with_label(&tr("Cancel"));
    cancel_btn.add_css_class("destructive-action");
    cancel_btn.add_css_class("pill-btn");
    cancel_btn.connect_clicked(|_| {
        cleanup_processes();
    });
    let (sender, receiver) = mpsc::channel::<ProgressMsg>();
    let st_c = status_label.clone();
    let pb_c = progress_bar.clone();
    let fb_c = finish_btn.clone();
    let cb_c = cancel_btn.clone();
    let pl_c = percent_label.clone();
    glib::timeout_add_local(Duration::from_millis(50), move || {
        while let Ok(msg) = receiver.try_recv() {
            match msg {
                ProgressMsg::Update(text, fraction) => {
                    st_c.set_text(&tr_msg(&text));
                    pb_c.set_fraction(fraction);
                    let p = (fraction * 100.0).floor() as u32;
                    pl_c.set_text(&format!("{}%", p));
                }
                ProgressMsg::Pulse(text) => {
                    st_c.set_text(&tr_msg(&text));
                    pb_c.pulse();
                    pl_c.set_text("");
                }
                ProgressMsg::Finished => {
                    st_c.set_text(&tr("Installation Finished! You can now safely unplug the drive."));
                    pb_c.set_visible(false);
                    pl_c.set_visible(false);
                    cb_c.set_visible(false);
                    fb_c.set_visible(true);
                }
                ProgressMsg::Error(err) => {
                    st_c.set_text(&trf("Error: {}", &[&tr_msg(&err)]));
                    pb_c.add_css_class("error");
                    pl_c.set_visible(false);
                    cb_c.set_visible(false);
                    fb_c.set_label(&tr("Close"));
                    fb_c.set_visible(true);
                }
            }
        }
        glib::Continue(true)
    });
    let drive_page = build_drive_page(&stack, state.clone());
    let iso_page = build_iso_page(&stack, state.clone(), sender);
    let prog_page = build_progress_page(
        status_label,
        progress_bar,
        percent_label,
        finish_btn,
        cancel_btn,
    );
    stack.add_named(&drive_page, Some("drive"));
    stack.add_named(&iso_page, Some("iso"));
    stack.add_named(&prog_page, Some("progress"));
    root_box.append(&header_bar);
    content_box.append(&stack);
    root_box.append(&content_box);
    root_box.append(&donate::footer(&window));
    window.set_content(Some(&root_box));
    window.present();
}

fn build_drive_page(stack: &gtk4::Stack, state: Arc<Mutex<AppState>>) -> gtk4::Box {
    let box_ = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    let header_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    let label = gtk4::Label::new(Some(&tr("Select USB Drive")));
    label.add_css_class("title-4");
    label.set_hexpand(true);
    label.set_halign(gtk4::Align::Start);
    let refresh_btn = gtk4::Button::from_icon_name("view-refresh-symbolic");
    refresh_btn.add_css_class("flat");
    header_box.append(&label);
    header_box.append(&refresh_btn);
    box_.append(&header_box);
    let list_box = gtk4::ListBox::new();
    list_box.add_css_class("boxed-list");
    box_.append(&list_box);
    let next_btn = gtk4::Button::with_label(&tr("Next"));
    next_btn.add_css_class("suggested-action");
    next_btn.add_css_class("pill-btn");
    next_btn.set_sensitive(false);
    next_btn.set_halign(gtk4::Align::Center);
    next_btn.set_margin_top(12);
    box_.append(&next_btn);
    refresh_drives(&list_box);
    let lb_ref = list_box.clone();
    let nb_ref = next_btn.clone();
    refresh_btn.connect_clicked(move |_| {
        refresh_drives(&lb_ref);
        nb_ref.set_sensitive(false);
    });
    let nb_c = next_btn.clone();
    let s_c = state.clone();
    list_box.connect_row_selected(move |_, row| {
        if let Some(row) = row {
            let row_action = row.downcast_ref::<libadwaita::ActionRow>().unwrap();
            let title = row_action.title().to_string();
            log("gui", &format!("selected drive {}", title));
            s_c.lock().unwrap().drive = Some(title);
            nb_c.set_sensitive(true);
        }
    });
    let st_c = stack.clone();
    next_btn.connect_clicked(move |_| {
        st_c.set_visible_child_name("iso");
    });
    box_
}

fn build_iso_page(
    stack: &gtk4::Stack,
    state: Arc<Mutex<AppState>>,
    sender: mpsc::Sender<ProgressMsg>,
) -> gtk4::Box {
    let box_ = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    let label = gtk4::Label::new(Some(&tr("Select ISO")));
    label.add_css_class("title-4");
    label.set_halign(gtk4::Align::Start);
    let list_box = gtk4::ListBox::new();
    list_box.add_css_class("boxed-list");
    let iso_row = libadwaita::ActionRow::builder()
        .title(&tr("Select ISO File"))
        .subtitle(&tr("Click to browse"))
        .activatable(true)
        .build();
    let folder_icon = gtk4::Image::from_icon_name("folder-open-symbolic");
    iso_row.add_prefix(&folder_icon);
    list_box.append(&iso_row);

    // "Bypass Windows 11 requirements", like Rufus and the Android app.
    // Shown only for a Windows 11 ISO, and off each time an ISO is picked.
    let bypass_switch = gtk4::Switch::new();
    bypass_switch.set_valign(gtk4::Align::Center);
    let bypass_row = libadwaita::ActionRow::builder()
        .title(&tr("Bypass Windows 11 requirements"))
        .subtitle(&tr(
            "No TPM 2.0, Secure Boot or 4 GB RAM checks, and no Microsoft account required.",
        ))
        .activatable_widget(&bypass_switch)
        .build();
    bypass_row.add_prefix(&gtk4::Image::from_icon_name("security-medium-symbolic"));
    bypass_row.add_suffix(&bypass_switch);
    let bypass_list = gtk4::ListBox::new();
    bypass_list.add_css_class("boxed-list");
    bypass_list.set_selection_mode(gtk4::SelectionMode::None);
    bypass_list.append(&bypass_row);
    bypass_list.set_visible(false);
    {
        let s = state.clone();
        bypass_switch.connect_active_notify(move |sw| {
            log("gui", &format!("bypass {}", if sw.is_active() { "on" } else { "off" }));
            s.lock().unwrap().bypass = sw.is_active();
        });
    }
    let btn_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    btn_box.set_halign(gtk4::Align::Center);
    btn_box.set_margin_top(12);
    let back_btn = gtk4::Button::with_label(&tr("Back"));
    back_btn.add_css_class("pill-btn");
    let start_btn = gtk4::Button::with_label(&tr("Flash USB"));
    start_btn.add_css_class("destructive-action");
    start_btn.add_css_class("pill-btn");
    start_btn.set_sensitive(false);
    let st_c = stack.clone();
    back_btn.connect_clicked(move |_| {
        st_c.set_visible_child_name("drive");
    });
    let s_c = state.clone();
    let b_c = start_btn.clone();
    let r_c = iso_row.clone();
    let bl_c = bypass_list.clone();
    let bs_c = bypass_switch.clone();
    iso_row.connect_activated(move |_| {
        let dialog = gtk4::FileChooserDialog::new(
            Some(&tr("Select ISO")),
            Some(&r_c.root().and_downcast::<gtk4::Window>().unwrap()),
            gtk4::FileChooserAction::Open,
            &[
                (&tr("_Cancel"), gtk4::ResponseType::Cancel),
                (&tr("_Open"), gtk4::ResponseType::Ok),
            ],
        );

        let home = env::var("HOME").unwrap_or_else(|_| "/home".to_string());
        let downloads = format!("{}/Downloads", home);
        if Path::new(&downloads).exists() {
            let _ = dialog.set_current_folder(Some(&gtk4::gio::File::for_path(downloads)));
        }

        let filter = gtk4::FileFilter::new();
        filter.set_name(Some(&tr("ISO images (*.iso)")));
        filter.add_pattern("*.iso");
        filter.add_pattern("*.ISO");
        dialog.add_filter(&filter);
        let s_i = s_c.clone();
        let b_i = b_c.clone();
        let r_i = r_c.clone();
        let bl_i = bl_c.clone();
        let bs_i = bs_c.clone();
        dialog.connect_response(move |d, res| {
            if res == gtk4::ResponseType::Ok {
                if let Some(file) = d.file() {
                    let path = file.path().unwrap();
                    log("gui", &format!("selected ISO {}", path.display()));
                    let name = path.file_name().unwrap().to_string_lossy().to_string();
                    bs_i.set_active(false);
                    let kind = classify_iso(&path);
                    bl_i.set_visible(matches!(kind, Ok(IsoKind::Windows { win11: true })));
                    match kind {
                        Ok(kind) => {
                            r_i.remove_css_class("invalid-iso");
                            r_i.set_title(&tr("Selected (Valid)"));
                            r_i.set_subtitle(&match kind {
                                IsoKind::Windows { .. } => name,
                                IsoKind::Image(label) => {
                                    let label = if label.is_empty() { tr("Bootable image") } else { label };
                                    format!("{}\n{}", name, trf("{} · DD mode: written as-is", &[label.as_str()]))
                                }
                            });
                            s_i.lock().unwrap().iso = Some(path);
                            b_i.set_sensitive(true);
                        }
                        Err(reason) => {
                            log("gui", &format!("invalid ISO: {}", reason));
                            r_i.add_css_class("invalid-iso");
                            r_i.set_title(&tr("Invalid ISO"));
                            r_i.set_subtitle(&tr_msg(&reason));
                            s_i.lock().unwrap().iso = None;
                            b_i.set_sensitive(false);
                        }
                    }
                }
            }
            d.destroy();
        });
        dialog.show();
    });
    let st_flash = stack.clone();
    start_btn.connect_clicked(move |btn| {
        let drive_name = state.lock().unwrap().drive.clone().unwrap_or_default();
        let confirm = gtk4::MessageDialog::new(
            Some(&btn.root().and_downcast::<gtk4::Window>().unwrap()),
            gtk4::DialogFlags::MODAL,
            gtk4::MessageType::Warning,
            gtk4::ButtonsType::None,
            &trf(
                "WARNING: ALL DATA on {} will be DELETED. Proceed?",
                &[&drive_name],
            ),
        );
        // Own Yes/No buttons (same responses as ButtonsType::YesNo) so they follow the app language.
        confirm.add_button(&tr("_No"), gtk4::ResponseType::No);
        confirm.add_button(&tr("_Yes"), gtk4::ResponseType::Yes);
        let st_conf = st_flash.clone();
        let s_conf = state.clone();
        let tx_conf = sender.clone();
        confirm.connect_response(move |d, res| {
            if res == gtk4::ResponseType::Yes {
                st_conf.set_visible_child_name("progress");
                let s = s_conf.lock().unwrap();
                let drv = s.drive.clone().unwrap();
                let iso = s.iso.clone().unwrap();
                let bypass = s.bypass;
                let tx = tx_conf.clone();
                thread::spawn(move || {
                    spawn_helper(drv, iso, bypass, tx);
                });
            }
            d.destroy();
        });
        confirm.show();
    });
    btn_box.append(&back_btn);
    btn_box.append(&start_btn);
    box_.append(&label);
    box_.append(&list_box);
    box_.append(&bypass_list);
    box_.append(&btn_box);
    box_
}

fn build_progress_page(
    status: gtk4::Label,
    bar: gtk4::ProgressBar,
    percent: gtk4::Label,
    finish: gtk4::Button,
    cancel: gtk4::Button,
) -> gtk4::Box {
    let box_ = gtk4::Box::new(gtk4::Orientation::Vertical, 20);
    box_.set_valign(gtk4::Align::Center);
    box_.set_margin_top(20);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    row.set_halign(gtk4::Align::Center);
    bar.set_hexpand(true);
    bar.set_width_request(320);
    bar.set_valign(gtk4::Align::Center);
    row.append(&bar);
    row.append(&percent);
    status.set_margin_bottom(8);
    box_.append(&status);
    box_.append(&row);
    cancel.set_halign(gtk4::Align::Center);
    cancel.set_width_request(160);
    box_.append(&cancel);

    finish.set_halign(gtk4::Align::Center);
    finish.set_width_request(120);
    box_.append(&finish);
    box_
}

fn refresh_drives(list: &gtk4::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    let lsblk_bin = get_local_bin("lsblk");
    // -d: whole disks only, -p: full /dev paths
    if let Ok(stdout) = capture(Command::new(lsblk_bin).args(["-dpno", "NAME,SIZE,MODEL,TRAN"])) {
        for line in stdout.lines().filter(|l| l.contains("usb")) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 {
                let row = libadwaita::ActionRow::builder()
                    .title(parts[0])
                    .subtitle(&parts[1..].join(" "))
                    .activatable(true)
                    .build();
                row.add_prefix(&gtk4::Image::from_icon_name(
                    "drive-removable-media-symbolic",
                ));
                list.append(&row);
            }
        }
    }
}
