//! Generates `$OUT_DIR/library.rs`: an `include_bytes!` table of every file in
//! `library/*.shader/` (16 of the 18 bsnes shader packages, bundled verbatim, and the presets
//! added by this port).

use std::fs;
use std::path::{Path, PathBuf};

fn collect(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        if path.is_dir() {
            collect(&path, &rel, out);
        } else {
            out.push((rel, path));
        }
    }
}

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("library");
    println!("cargo:rerun-if-changed=library");
    let mut packages: Vec<PathBuf> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir() && p.extension().map(|e| e == "shader").unwrap_or(false))
        .collect();
    packages.sort_by_key(|p| p.file_name().unwrap().to_string_lossy().to_lowercase());

    let mut code = String::from("#[allow(clippy::type_complexity)]\npub(crate) static LIBRARY: &[(&str, &[(&str, &[u8])])] = &[\n");
    for package in packages {
        println!("cargo:rerun-if-changed={}", package.display());
        let name = package.file_stem().unwrap().to_string_lossy().to_string();
        let mut files = Vec::new();
        collect(&package, "", &mut files);
        code.push_str(&format!("    ({name:?}, &[\n"));
        for (rel, path) in files {
            code.push_str(&format!("        ({rel:?}, include_bytes!({:?})),\n", path.display().to_string()));
        }
        code.push_str("    ]),\n");
    }
    code.push_str("];\n");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("library.rs");
    fs::write(out, code).unwrap();
}
