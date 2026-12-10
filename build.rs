//! Puts the shape library (assets/formas/<categoria>/<nome>.svg) inside the
//! program, so it works without installing extra files.

use std::fmt::Write;
use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("formas");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut out = String::from("pub static BUILTIN: &[(&str, &str, &[u8])] = &[\n");
    let mut cats: Vec<_> = std::fs::read_dir(&root).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    cats.sort();
    for cat in cats {
        println!("cargo:rerun-if-changed={}", cat.display());
        let cname = cat.file_name().unwrap().to_string_lossy().to_string();
        let mut files: Vec<_> = std::fs::read_dir(&cat).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "svg")).collect();
        files.sort();
        for f in files {
            println!("cargo:rerun-if-changed={}", f.display());
            let key = f.file_stem().unwrap().to_string_lossy().to_string();
            writeln!(out, "    ({cname:?}, {key:?}, include_bytes!({:?})),", f.display().to_string()).unwrap();
        }
    }
    out.push_str("];\n");
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join("formas.rs");
    std::fs::write(dest, out).unwrap();
}
