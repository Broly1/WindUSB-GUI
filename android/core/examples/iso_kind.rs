// Host test: how would the app write this ISO?   iso_kind <file.iso>...
use windusb::flash::{identify, IsoKind};

fn main() {
    for path in std::env::args().skip(1) {
        let kind = std::fs::File::open(&path).map_err(|e| e.to_string()).and_then(identify);
        match kind {
            Ok(IsoKind::Windows(i)) => println!("{path}: Windows (build {:?}, arch {:?}, offer bypass: {})", i.build, i.arch, i.is_windows_11()),
            Ok(IsoKind::Image(i)) => println!("{path}: DD mode ({:?}, {} bytes, gpt {})", i.label, i.size, i.gpt),
            Err(e) => println!("{path}: refused: {e}"),
        }
    }
}
