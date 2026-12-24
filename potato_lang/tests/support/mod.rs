//! Helpers for tests that link baked programs.
use std::path::{Path, PathBuf};

/// The newest runtime archive cargo made for this profile. Its directory depends on the version of
/// cargo (`deps/`, or a directory for each package below `build/`), so look below the whole profile.
pub fn runtime_archive() -> PathBuf {
    fn look(dir: &Path, deep: u32, found: &mut Vec<PathBuf>) {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if name.starts_with("libpotatolang") && name.ends_with(".a") {
                found.push(path);
            } else if deep > 0 && name != "incremental" && path.is_dir() {
                look(&path, deep - 1, found);
            }
        }
    }
    let profile = Path::new(env!("CARGO_BIN_EXE_potato")).parent().unwrap();
    let mut found = vec![];
    look(profile, 5, &mut found);
    found.into_iter().max_by_key(|p| std::fs::metadata(p).unwrap().modified().unwrap()).unwrap_or_else(|| panic!("no libpotatolang*.a below {}", profile.display()))
}
