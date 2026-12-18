// Embeds every ../../po/<lang>.po file, exactly like the desktop build.rs,
// so the Android app and the desktop app share one set of translations.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    embed_catalogs(&manifest.join("../../po"));
}

fn embed_catalogs(po_dir: &Path) {
    println!("cargo:rerun-if-changed={}", po_dir.display());
    let mut entries: Vec<(String, String)> = Vec::new();
    if let Ok(rd) = fs::read_dir(po_dir) {
        for e in rd.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("po") {
                continue;
            }
            println!("cargo:rerun-if-changed={}", path.display());
            let lang = path.file_stem().unwrap().to_string_lossy().to_string();
            let abs = fs::canonicalize(&path).unwrap();
            entries.push((lang, abs.to_string_lossy().to_string()));
        }
    }
    entries.sort();

    let mut code = String::from("pub static CATALOGS: &[(&str, &str)] = &[\n");
    for (lang, path) in &entries {
        code.push_str(&format!("    ({:?}, include_str!({:?})),\n", lang, path));
    }
    code.push_str("];\n");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("catalogs.rs");
    fs::write(out, code).unwrap();
}
