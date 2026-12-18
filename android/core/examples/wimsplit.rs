// Host test for the Rust splitter:
//   wimsplit <install.wim | windows.iso> <out dir> [part MB]
// With an ISO, sources/install.wim is read straight out of it.
use std::fs::{self, File};
use std::io::BufWriter;
use std::time::Instant;
use windusb::iso::IsoImage;
use windusb::wimsplit::{Plan, ReadAt};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: wimsplit <install.wim|iso> <out dir> [part MB]");
        std::process::exit(2);
    }
    let mb: u64 = a.get(3).map(|s| s.parse().unwrap()).unwrap_or(3400);
    let out = std::path::Path::new(&a[2]);
    fs::create_dir_all(out).unwrap();
    let file = File::open(&a[1]).unwrap();
    let t = Instant::now();
    if a[1].to_lowercase().ends_with(".iso") {
        let iso = IsoImage::open(file).unwrap();
        let e = iso.find("sources/install.wim").expect("no install.wim").clone();
        let src = iso.at(&e);
        run(&src, e.size, mb, out);
    } else {
        let size = file.metadata().unwrap().len();
        run(&file, size, mb, out);
    }
    eprintln!("done in {:.1}s", t.elapsed().as_secs_f64());
}

fn run(src: &dyn ReadAt, size: u64, mb: u64, out: &std::path::Path) {
    let plan = Plan::new(src, size, mb * 1024 * 1024, "install.swm").unwrap();
    for (i, p) in plan.parts.iter().enumerate() {
        eprintln!("{}: {} bytes", p.name, p.size);
        let mut w = BufWriter::with_capacity(4 << 20, File::create(out.join(&p.name)).unwrap());
        plan.write_part(i, src, &mut w, &mut |_| Ok(())).unwrap();
    }
}
