//! W-PKG: lockfile, hashes, content-addressed cache, refusal on mismatch. Local repos only.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn scratch(tag: &str) -> PathBuf {
    let base = std::env::var_os("POTATO_TEST_SCRATCH").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join(format!("pkg-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}
fn ptl(dir: &Path, cache: &Path, args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_potato")).args(args).current_dir(dir).env("POTATO_PKG_CACHE", cache).env("NO_COLOR", "1").output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
}
fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git").args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false"]).args(args).current_dir(dir).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
fn lib(dir: &Path, name: &str, body: &str, deps: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("potato.toml"), format!("[package]\nname = \"{name}\"\nversion = \"1.2.3\"\n\n[dependencies]\n{deps}")).unwrap();
    fs::write(dir.join(format!("{name}.ptl")), body).unwrap();
}

#[test]
fn sha256_known_answers() {
    assert_eq!(potatolang::pkg::sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(potatolang::pkg::sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    let long = vec![b'a'; 1000];
    assert_eq!(potatolang::pkg::sha256_hex(&long), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
}

#[test]
fn path_dep_add_install_import_tree_and_tamper() {
    let root = scratch("path");
    let cache = root.join("cache");
    let util = root.join("util");
    lib(&util, "util", "fn double(x)\n    return x * 2\nend\n", "");
    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("main.ptl"), "import util\nprint(util.double(21))\n").unwrap();

    let (ok, out, err) = ptl(&app, &cache, &["add", "../util", "--json"]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("\"added\":\"util\"") && out.contains("\"sha256\":\""), "{out}");
    let lock = fs::read_to_string(app.join("potato.lock")).unwrap();
    assert!(lock.contains("name = \"util\"") && lock.contains("sha256 = \""), "{lock}");
    let manifest = fs::read_to_string(app.join("potato.toml")).unwrap();
    assert!(manifest.contains("util = { path = \"../util\" }"), "{manifest}");

    let (ok, out, err) = ptl(&app, &cache, &["run", "main.ptl", "--tier", "interp"]);
    assert!(ok && out.trim() == "42", "{out}{err}");

    let (ok, out, _) = ptl(&app, &cache, &["tree", "--json"]);
    assert!(ok && out.contains("\"name\":\"util\"") && out.contains("\"version\":\"1.2.3\""), "{out}");
    let (ok, out, _) = ptl(&app, &cache, &["tree"]);
    assert!(ok && out.contains("app 0.1.0") && out.contains("  util 1.2.3 ("), "{out}");

    // Changing the source after locking is refused.
    fs::write(util.join("util.ptl"), "fn double(x)\n    return 0\nend\n").unwrap();
    let (ok, out, _) = ptl(&app, &cache, &["install", "--json"]);
    assert!(!ok && out.contains("hash mismatch"), "{out}");
    let (ok, out, _) = ptl(&app, &cache, &["install", "--locked"]);
    assert!(!ok, "{out}");

    // Tampering with the cache is caught at import time.
    fs::write(util.join("util.ptl"), "fn double(x)\n    return x * 2\nend\n").unwrap();
    let (ok, _, err) = ptl(&app, &cache, &["install"]);
    assert!(ok, "{err}");
    let hash = lock.lines().find_map(|l| l.strip_prefix("sha256 = \"")).unwrap().trim_end_matches('"').to_string();
    fs::write(cache.join(&hash).join("util.ptl"), "fn double(x)\n    return 666\nend\n").unwrap();
    let (ok, out, err) = ptl(&app, &cache, &["run", "main.ptl", "--tier", "interp"]);
    assert!(!ok && !out.contains("666") && (format!("{out}{err}")).contains("hash mismatch"), "{out}{err}");
    let (ok, out, _) = ptl(&app, &cache, &["install", "--json"]);
    assert!(!ok && out.contains("corrupt"), "{out}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn git_dep_with_rev_and_transitive() {
    let root = scratch("git");
    let cache = root.join("cache");
    let base = root.join("base");
    lib(&base, "base", "fn one()\n    return 1\nend\n", "");
    git(&base, &["init", "-q", "-b", "main"]);
    git(&base, &["add", "."]);
    git(&base, &["commit", "-q", "-m", "one"]);
    let first = Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&base).output().unwrap();
    let first = String::from_utf8_lossy(&first.stdout).trim().to_string();
    fs::write(base.join("base.ptl"), "fn one()\n    return 100\nend\n").unwrap();
    git(&base, &["commit", "-q", "-am", "two"]);
    let url = format!("file://{}", base.display());
    let mid = root.join("mid");
    lib(&mid, "mid", "import base\nfn two()\n    return base.one() + 1\nend\n", &format!("base = {{ git = \"{url}\", rev = \"{first}\" }}\n"));

    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("main.ptl"), "import mid\nprint(mid.two())\n").unwrap();
    let (ok, out, err) = ptl(&app, &cache, &["add", "../mid", "--json"]);
    assert!(ok, "{out}{err}");
    assert!(out.contains(&format!("\"rev\":\"{first}\"")) && out.contains("\"name\":\"base\""), "{out}");
    let (ok, out, err) = ptl(&app, &cache, &["run", "main.ptl", "--tier", "interp"]);
    assert!(ok && out.trim() == "2", "{out}{err}");
    assert!(!cache.join(".tmp").exists());
    // The cached tree has no .git and the install is repeatable offline from cache.
    let (ok, out, _) = ptl(&app, &cache, &["install", "--json"]);
    assert!(ok && out.contains("\"fetched\":[]") && out.contains("\"cached\":[\"mid\",\"base\"]"), "{out}");
    let (_, tree, _) = ptl(&app, &cache, &["tree"]);
    assert!(tree.contains("  mid 1.2.3") && tree.contains("    base 1.2.3"), "{tree}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bad_specs_fail_cleanly() {
    let root = scratch("bad");
    let cache = root.join("cache");
    let (ok, out, _) = ptl(&root, &cache, &["add", "./nope", "--json"]);
    assert!(!ok && out.contains("\"ok\":false"), "{out}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn package_import_is_identical_on_every_tier() {
    let root = scratch("tiers");
    let cache = root.join("cache");
    let util = root.join("util");
    lib(&util, "util", "fn double(x)\n    return x * 2\nend\n", "");
    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("main.ptl"), "import util\nprint(util.double(21))\n").unwrap();
    let (ok, out, err) = ptl(&app, &cache, &["add", "../util"]);
    assert!(ok, "{out}{err}");
    let runs: [&[&str]; 5] = [
        &["run", "main.ptl", "--tier", "interp"],
        &["run", "main.ptl", "--tier", "vm"],
        &["run", "main.ptl", "--tier", "jit"],
        &["run", "main.ptl"],
        &["main.ptl"],
    ];
    for args in runs {
        let (ok, out, err) = ptl(&app, &cache, args);
        assert!(ok && out == "42\n", "{args:?}: {out}{err}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn editions_are_recorded_and_link_across_packages() {
    let root = scratch("edition");
    let cache = root.join("cache");
    let util = root.join("util");
    lib(&util, "util", "# edition: 2026\nfn double(x)\n    return x * 2\nend\n", "");
    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("potato.toml"), "[package]\nname = \"app\"\nedition = \"2026\"\n\n[dependencies]\nutil = { path = \"../util\" }\n").unwrap();
    fs::write(app.join("main.ptl"), "import util\nprint(util.double(4))\n").unwrap();
    let (ok, out, err) = ptl(&app, &cache, &["install"]);
    assert!(ok, "{out}{err}");
    let (ok, out, err) = ptl(&app, &cache, &["main.ptl"]);
    assert!(ok && out == "8\n", "{out}{err}");
    // Unknown editions are refused, in a manifest and in a file header.
    fs::write(app.join("potato.toml"), "[package]\nname = \"app\"\nedition = \"2099\"\n").unwrap();
    let (ok, out, err) = ptl(&app, &cache, &["run", "main.ptl", "--tier", "vm"]);
    assert!(!ok && format!("{out}{err}").contains("unsupported edition `2099`"), "{out}{err}");
    fs::remove_file(app.join("potato.toml")).unwrap();
    fs::write(app.join("one.ptl"), "# edition: 2026\nprint(1)\n").unwrap();
    let (ok, out, _) = ptl(&app, &cache, &["run", "one.ptl", "--tier", "vm"]);
    assert!(ok && out == "1\n");
    fs::write(app.join("one.ptl"), "# edition: 3000\nprint(1)\n").unwrap();
    let (ok, ..) = ptl(&app, &cache, &["run", "one.ptl", "--tier", "vm"]);
    assert!(!ok);
    let (ok, _, err) = ptl(&app, &cache, &["migrate", "--edition"]);
    assert!(ok && err.contains("nothing to migrate"), "{err}");
    let (ok, ..) = ptl(&app, &cache, &["migrate", "--edition", "1999"]);
    assert!(!ok);
    let _ = fs::remove_dir_all(&root);
}
