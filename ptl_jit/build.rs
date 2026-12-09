use std::{fs, path::Path};
fn main() {
    // Any compiler/ABI edit invalidates persisted machine code, including local
    // unreleased changes. Cranelift's exact dependency resolution is included.
    let mut paths = fs::read_dir("src").unwrap().map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "rs")).collect::<Vec<_>>();
    paths.extend([Path::new("Cargo.lock").to_owned(), Path::new("Cargo.toml").to_owned()]);
    // The CLI resolves this path dependency with its own lockfile. Include
    // that resolution as well as the standalone crate's dependency versions.
    let cli_lock = Path::new("../potato_lang/Cargo.lock");
    if cli_lock.exists() { paths.push(cli_lock.to_owned()); }
    paths.sort();
    let mut hash = 0xcbf29ce484222325u64;
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
        for byte in fs::read(path).unwrap() { hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3); }
    }
    println!("cargo:rustc-env=PTL_JIT_BUILD={hash:016x}");
}
