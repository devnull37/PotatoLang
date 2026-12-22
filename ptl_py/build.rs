//! Lists the embedded Python library files.
use std::fmt::Write;
fn main() {
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR")).join("src/pylib");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<_> = std::fs::read_dir(&dir).expect("pylib").flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "py")).collect();
    names.sort();
    let mut o = String::from("pub const PYLIB: &[(&str, &str)] = &[\n");
    for p in names {
        println!("cargo:rerun-if-changed={}", p.display());
        let _ = writeln!(o, "    ({:?}, include_str!({:?})),", p.file_stem().unwrap_or_default().to_string_lossy(), p.display().to_string());
    }
    o.push_str("];\n");
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("pylib.rs"), o).expect("write");
}
