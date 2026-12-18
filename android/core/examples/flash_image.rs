// Host test tool: run the real flash() against a disk image file instead of
// a USB stick.
//
//   cargo run --example flash_image -- <windows.iso> <disk.img> [--bypass=<local account>]
//
// Then check the image with sgdisk -v, fsck.fat, mtools, 7z, ...

use std::fs::{File, OpenOptions};
use std::sync::atomic::AtomicBool;

use windusb::block::FileDevice;
use windusb::flash::{flash, Reporter};

struct Print;
impl Reporter for Print {
    fn progress(&self, text: &str, fraction: f64) {
        eprint!("\r\x1b[K{:5.1}%  {}", fraction * 100.0, text);
    }
    fn pulse(&self, text: &str) {
        eprint!("\r\x1b[K  ...   {}", text);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: flash_image <iso> <disk.img> [--bypass=<local account>]");
        std::process::exit(2);
    }
    let iso = File::open(&args[1]).expect("open iso");
    let img = OpenOptions::new().read(true).write(true).open(&args[2]).expect("open image");
    let mut dev = FileDevice::new(img, 512).expect("image");
    let bypass = args.iter().find_map(|a| a.strip_prefix("--bypass="));
    let cancel = AtomicBool::new(false);
    let t = std::time::Instant::now();
    match flash(&mut dev, "test image", iso, bypass, &cancel, &Print) {
        Ok(()) => eprintln!("\nOK in {:.1}s", t.elapsed().as_secs_f64()),
        Err(e) => {
            eprintln!("\nERROR: {}", e);
            std::process::exit(1);
        }
    }
}
