#![allow(dead_code)]
use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Every (name, .ptl path) in a directory, sorted.
pub fn programs(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().map(|x| x == "ptl").unwrap_or(false)).map(|p| (p.file_stem().unwrap().to_string_lossy().to_string(), p)).collect())
        .unwrap_or_default();
    v.sort();
    v
}

pub fn stdin_for(p: &Path) -> String {
    std::fs::read_to_string(p.with_extension("in")).unwrap_or_default()
}

pub fn norm(s: &str) -> String {
    s.replace("\r\n", "\n")
}
