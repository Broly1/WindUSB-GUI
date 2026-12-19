// Prints the autounattend.xml that "Bypass Windows 11 requirements" writes,
// exactly as both apps write it (src/unattend.rs), so a change can be
// reviewed and checked without flashing a stick:
//
//   cargo run --example unattend_xml                  # amd64
//   cargo run --example unattend_xml -- arm64 > autounattend.xml
//   xmllint --noout autounattend.xml
use windusb::unattend::bypass_xml;

fn main() {
    let arch = std::env::args().nth(1).unwrap_or_else(|| "amd64".into());
    if !["amd64", "x86", "arm64"].contains(&arch.as_str()) {
        eprintln!("usage: unattend_xml [amd64|x86|arm64]");
        std::process::exit(2);
    }
    print!("{}", bypass_xml(&arch));
}
