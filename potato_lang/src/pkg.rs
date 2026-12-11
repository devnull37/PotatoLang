//! W-PKG: a minimal, secure package manager. `potato.toml` manifest, `potato.lock` with a sha256
//! of every dependency tree, a content-addressed cache (`~/.cache/potato/pkgs/<sha256>`), and
//! `import name` resolution through the lockfile. Nothing in a package is ever executed at
//! install time (no build scripts, git hooks off, `.git` stripped, symlinks refused).
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::json_str;

// ---------------------------------------------------------------------------------------------
// sha256
// ---------------------------------------------------------------------------------------------

const K: [u32; 64] = [
    0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
    0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
    0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
    0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2];

pub struct Sha256 { h: [u32; 8], buf: Vec<u8>, len: u64 }
impl Sha256 {
    pub fn new() -> Sha256 {
        Sha256 { h: [0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19], buf: vec![], len: 0 }
    }
    pub fn update(&mut self, data: &[u8]) {
        self.len += data.len() as u64;
        self.buf.extend_from_slice(data);
        let n = self.buf.len() / 64 * 64;
        let chunk: Vec<u8> = self.buf.drain(..n).collect();
        for block in chunk.chunks(64) { self.block(block); }
    }
    fn block(&mut self, b: &[u8]) {
        let mut w = [0u32; 64];
        for i in 0..16 { w[i] = u32::from_be_bytes([b[4*i], b[4*i+1], b[4*i+2], b[4*i+3]]); }
        for i in 16..64 {
            let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
            let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let mut v = self.h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 { self.h[i] = self.h[i].wrapping_add(v[i]); }
    }
    pub fn finish(mut self) -> String {
        let bits = self.len * 8;
        let mut pad = vec![0x80u8];
        while (self.buf.len() + pad.len()) % 64 != 56 { pad.push(0); }
        pad.extend_from_slice(&bits.to_be_bytes());
        let buf = std::mem::take(&mut self.buf);
        let mut all = buf; all.extend(pad);
        for block in all.chunks(64) { self.block(block); }
        self.h.iter().map(|x| format!("{x:08x}")).collect()
    }
}
pub fn sha256_hex(data: &[u8]) -> String { let mut s = Sha256::new(); s.update(data); s.finish() }

// ---------------------------------------------------------------------------------------------
// Manifest and lockfile (a TOML subset, written by hand)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Source { Git { url: String, rev: Option<String> }, Path(String) }

#[derive(Clone, Debug, Default)]
pub struct Manifest { pub name: String, pub version: String, pub edition: String, pub deps: BTreeMap<String, Source> }

#[derive(Clone, Debug, Default)]
pub struct Locked { pub name: String, pub version: String, pub source: String, pub rev: String, pub sha256: String, pub deps: Vec<String> }

fn unq(s: &str) -> String { s.trim().trim_matches('"').to_string() }

fn inline_table(v: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for part in v.trim().trim_start_matches('{').trim_end_matches('}').split(',') {
        if let Some((k, val)) = part.split_once('=') { m.insert(k.trim().to_string(), unq(val)); }
    }
    m
}

pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !n.starts_with(|c: char| c.is_ascii_digit())
}

pub fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let mut m = Manifest { edition: CURRENT_EDITION.into(), version: "0.1.0".into(), ..Default::default() };
    let mut section = String::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() { continue; }
        if line.starts_with('[') { section = line.trim_matches(|c| c == '[' || c == ']').trim().to_string(); continue; }
        let (k, v) = line.split_once('=').ok_or_else(|| format!("potato.toml line {}: expected `key = value`", i + 1))?;
        let (k, v) = (k.trim(), v.trim());
        match section.as_str() {
            "package" => match k { "name" => m.name = unq(v), "version" => m.version = unq(v), "edition" => m.edition = unq(v), _ => {} },
            "dependencies" => {
                if !valid_name(k) { return Err(format!("bad dependency name `{k}`")); }
                let t = inline_table(v);
                let src = if let Some(p) = t.get("path") { Source::Path(p.clone()) }
                    else if let Some(g) = t.get("git") { Source::Git { url: g.clone(), rev: t.get("rev").cloned() } }
                    else { return Err(format!("dependency `{k}` needs `git` or `path`")) };
                m.deps.insert(k.to_string(), src);
            }
            _ => {}
        }
    }
    if m.name.is_empty() { return Err("potato.toml has no [package] name".into()); }
    if !valid_name(&m.name) { return Err(format!("bad package name `{}`", m.name)); }
    Ok(m)
}

pub fn write_manifest(m: &Manifest) -> String {
    let mut s = format!("[package]\nname = \"{}\"\nversion = \"{}\"\nedition = \"{}\"\n\n[dependencies]\n", m.name, m.version, m.edition);
    for (k, v) in &m.deps {
        match v {
            Source::Path(p) => s += &format!("{k} = {{ path = \"{p}\" }}\n"),
            Source::Git { url, rev: Some(r) } => s += &format!("{k} = {{ git = \"{url}\", rev = \"{r}\" }}\n"),
            Source::Git { url, rev: None } => s += &format!("{k} = {{ git = \"{url}\" }}\n"),
        }
    }
    s
}

pub fn parse_lock(text: &str) -> Vec<Locked> {
    let mut out: Vec<Locked> = vec![];
    for raw in text.lines() {
        let line = raw.trim();
        if line == "[[package]]" { out.push(Locked::default()); continue; }
        let Some(cur) = out.last_mut() else { continue };
        if let Some((k, v)) = line.split_once('=') {
            let v = v.trim();
            match k.trim() {
                "name" => cur.name = unq(v), "version" => cur.version = unq(v), "source" => cur.source = unq(v),
                "rev" => cur.rev = unq(v), "sha256" => cur.sha256 = unq(v),
                "deps" => cur.deps = v.trim_matches(|c| c == '[' || c == ']').split(',').map(unq).filter(|s| !s.is_empty()).collect(),
                _ => {}
            }
        }
    }
    out
}

pub fn write_lock(pkgs: &[Locked]) -> String {
    let mut s = String::from("# potato.lock: generated by `potato install`. Do not edit; hashes are verified on every use.\nversion = 1\n");
    for p in pkgs {
        let deps: Vec<String> = p.deps.iter().map(|d| format!("\"{d}\"")).collect();
        s += &format!("\n[[package]]\nname = \"{}\"\nversion = \"{}\"\nsource = \"{}\"\nrev = \"{}\"\nsha256 = \"{}\"\ndeps = [{}]\n", p.name, p.version, p.source, p.rev, p.sha256, deps.join(", "));
    }
    s
}

// ---------------------------------------------------------------------------------------------
// Hashing, cache, fetching
// ---------------------------------------------------------------------------------------------

pub fn cache_root() -> PathBuf {
    if let Some(p) = std::env::var_os("POTATO_PKG_CACHE") { return PathBuf::from(p); }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(".cache/potato/pkgs")
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let mut entries: Vec<_> = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        if name == ".git" || name == ".potato-deps" { continue; }
        let p = e.path();
        let ft = e.file_type().map_err(|e| e.to_string())?;
        if ft.is_symlink() { return Err(format!("symlink `{}` refused in package", p.display())); }
        if ft.is_dir() { collect(root, &p, out)?; }
        else { out.push((p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), p)); }
    }
    Ok(())
}

/// Hash of a package tree: sorted relative paths and contents, length-framed. `.git` is ignored.
pub fn hash_dir(dir: &Path) -> Result<String, String> {
    let mut files = vec![];
    collect(dir, dir, &mut files)?;
    let mut h = Sha256::new();
    for (rel, p) in files {
        let data = fs::read(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
        h.update(format!("{}:{}\n", rel.len(), rel).as_bytes());
        h.update(format!("{}\n", data.len()).as_bytes());
        h.update(&data);
    }
    Ok(h.finish())
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let mut files = vec![];
    collect(from, from, &mut files)?;
    for (rel, p) in files {
        let dest = to.join(&rel);
        fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::copy(&p, &dest).map_err(|e| e.to_string())?;
    }
    fs::create_dir_all(to).map_err(|e| e.to_string())
}

fn git(dir: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new("git");
    // No hooks, no external transports, no prompts: fetching must never execute package code.
    c.args(["-c", "core.hooksPath=/dev/null", "-c", "protocol.ext.allow=never", "-c", "core.fsmonitor=false"]);
    c.env("GIT_TERMINAL_PROMPT", "0");
    if let Some(d) = dir { c.current_dir(d); }
    let o = c.args(args).output().map_err(|e| format!("cannot run git: {e}"))?;
    if !o.status.success() { return Err(format!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim())); }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn scratch_dir(tag: &str) -> Result<PathBuf, String> {
    let root = cache_root().join(".tmp");
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let d = root.join(format!("{tag}-{}-{n}", std::process::id()));
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

/// A fetched working tree (without `.git`) plus its resolved revision.
struct Fetched { dir: PathBuf, rev: String, source: String }

fn fetch(src: &Source, base: &Path, pinned: Option<&str>) -> Result<Fetched, String> {
    match src {
        Source::Path(p) => {
            let abs = if Path::new(p).is_absolute() { PathBuf::from(p) } else { base.join(p) };
            let abs = abs.canonicalize().map_err(|e| format!("path dependency `{p}`: {e}"))?;
            Ok(Fetched { dir: abs.clone(), rev: String::new(), source: format!("path+{}", abs.display()) })
        }
        Source::Git { url, rev } => {
            let tmp = scratch_dir("git")?;
            let clone = tmp.join("repo");
            git(None, &["clone", "--quiet", "--no-checkout", "--", url, &clone.to_string_lossy()])?;
            let want = pinned.or(rev.as_deref()).unwrap_or("HEAD");
            let full = git(Some(&clone), &["rev-parse", "--verify", &format!("{want}^{{commit}}")])?;
            git(Some(&clone), &["checkout", "--quiet", "--detach", &full])?;
            let _ = fs::remove_dir_all(clone.join(".git"));
            Ok(Fetched { dir: clone, rev: full, source: format!("git+{url}") })
        }
    }
}

fn src_of(l: &Locked) -> Source {
    if let Some(p) = l.source.strip_prefix("path+") { Source::Path(p.to_string()) }
    else { Source::Git { url: l.source.trim_start_matches("git+").to_string(), rev: Some(l.rev.clone()) } }
}

// ---------------------------------------------------------------------------------------------
// Resolve / install
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct Report { pub installed: Vec<Locked>, pub fetched: Vec<String>, pub cached: Vec<String> }

fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    let p = dir.join("potato.toml");
    parse_manifest(&fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?)
}

struct Ctx<'a> { old: &'a BTreeMap<String, Locked>, locked_only: bool, out: BTreeMap<String, Locked>, rep: Report }

fn store(dir: &Path, hash: &str, name: &str, rep: &mut Report) -> Result<(), String> {
    let dest = cache_root().join(hash);
    if dest.exists() {
        let h = hash_dir(&dest)?;
        if h != hash { return Err(format!("cache entry for `{name}` is corrupt (expected {hash}, found {h}); remove {} and retry", dest.display())); }
        rep.cached.push(name.into());
        return Ok(());
    }
    let tmp = scratch_dir("put")?;
    copy_tree(dir, &tmp.join("p"))?;
    fs::rename(tmp.join("p"), &dest).or_else(|e| if dest.exists() { Ok(()) } else { Err(e.to_string()) })?;
    let _ = fs::remove_dir_all(&tmp);
    rep.fetched.push(name.into());
    Ok(())
}

fn visit(ctx: &mut Ctx, name: &str, src: &Source, base: &Path) -> Result<(), String> {
    if let Some(prev) = ctx.out.get(name) {
        let same = match (&src_of(prev), src) { (Source::Path(a), Source::Path(b)) => Path::new(a) == base.join(b).canonicalize().unwrap_or_default() || a == b, (Source::Git { url: a, .. }, Source::Git { url: b, .. }) => a == b, _ => false };
        if same { return Ok(()); }
        return Err(format!("conflicting sources for dependency `{name}`"));
    }
    let old = ctx.old.get(name);
    if ctx.locked_only && old.is_none() { return Err(format!("`{name}` is not in potato.lock (--locked); run `potato install`")); }
    let pinned = old.filter(|o| !o.rev.is_empty()).map(|o| o.rev.clone());
    let f = fetch(src, base, pinned.as_deref())?;
    let hash = hash_dir(&f.dir)?;
    if let Some(o) = old {
        if o.sha256 != hash {
            return Err(format!("hash mismatch for `{name}`: potato.lock has {} but the source is {hash}; refusing to install (remove the lock entry only if you trust the change)", o.sha256));
        }
    }
    let m = read_manifest(&f.dir).ok();
    let (version, depm) = m.map(|m| (m.version, m.deps)).unwrap_or(("0.0.0".into(), BTreeMap::new()));
    store(&f.dir, &hash, name, &mut ctx.rep)?;
    if matches!(src, Source::Git { .. }) { if let Some(p) = f.dir.parent() { let _ = fs::remove_dir_all(p); } }
    ctx.out.insert(name.into(), Locked { name: name.into(), version, source: f.source, rev: f.rev, sha256: hash.clone(), deps: depm.keys().cloned().collect() });
    // Transitive dependencies are read from the cached (verified) copy.
    let stored = cache_root().join(&hash);
    if matches!(src, Source::Git { .. }) && depm.values().any(|d| matches!(d, Source::Path(_))) {
        return Err(format!("git dependency `{name}` declares a path dependency; only git sources are allowed there"));
    }
    for (dn, ds) in &depm { visit(ctx, dn, ds, &f.dir)?; }
    let mut lines = String::new();
    for dn in depm.keys() { if let Some(l) = ctx.out.get(dn) { lines += &format!("{} {}\n", dn, l.sha256); } }
    let _ = fs::write(stored.join(".potato-deps"), lines);
    Ok(())
}

pub fn install(project: &Path, locked_only: bool) -> Result<Report, String> {
    let m = read_manifest(project)?;
    let old: BTreeMap<String, Locked> = fs::read_to_string(project.join("potato.lock")).map(|t| parse_lock(&t)).unwrap_or_default().into_iter().map(|l| (l.name.clone(), l)).collect();
    let mut ctx = Ctx { old: &old, locked_only, out: BTreeMap::new(), rep: Report::default() };
    for (n, s) in &m.deps { visit(&mut ctx, n, s, project)?; }
    let list: Vec<Locked> = ctx.out.values().cloned().collect();
    let text = write_lock(&list);
    if fs::read_to_string(project.join("potato.lock")).ok().as_deref() != Some(&text) {
        if locked_only { return Err("potato.lock is out of date (--locked)".into()); }
        fs::write(project.join("potato.lock"), text).map_err(|e| e.to_string())?;
    }
    let _ = fs::remove_dir_all(cache_root().join(".tmp"));
    ctx.rep.installed = list;
    Ok(ctx.rep)
}

/// Split `<spec>[@rev]` and classify it as git or path.
pub fn parse_spec(spec: &str) -> Result<Source, String> {
    let (body, rev) = match spec.rsplit_once('@') {
        Some((l, r)) if !l.is_empty() && l != "git" && !r.contains('/') && !r.contains(':') && !r.is_empty() => (l, Some(r.to_string())),
        _ => (spec, None),
    };
    let body = body.strip_prefix("git+").unwrap_or(body);
    let is_git = spec.starts_with("git+") || body.contains("://") || body.starts_with("git@") || body.ends_with(".git");
    if is_git { Ok(Source::Git { url: body.to_string(), rev }) }
    else if rev.is_none() && Path::new(body).is_dir() { Ok(Source::Path(body.to_string())) }
    else { Err(format!("`{spec}` is not a git URL or an existing directory (use a `git+` prefix for local repos)")) }
}

pub fn add(project: &Path, spec: &str) -> Result<(String, Report), String> {
    let src = parse_spec(spec)?;
    let mp = project.join("potato.toml");
    let mut m = if mp.exists() { read_manifest(project)? } else {
        let n: String = project.canonicalize().ok().and_then(|p| p.file_name().map(|s| s.to_string_lossy().to_string())).unwrap_or("app".into())
            .chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        Manifest { name: if valid_name(&n) { n } else { "app".into() }, version: "0.1.0".into(), edition: CURRENT_EDITION.into(), deps: BTreeMap::new() }
    };
    let f = fetch(&src, project, None)?;
    let name = read_manifest(&f.dir).map(|d| d.name).unwrap_or_else(|_| {
        let b = match &src { Source::Path(p) => p.clone(), Source::Git { url, .. } => url.clone() };
        Path::new(b.trim_end_matches('/').trim_end_matches(".git")).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
    });
    if let Source::Git { .. } = src { if let Some(p) = f.dir.parent() { let _ = fs::remove_dir_all(p); } }
    if !valid_name(&name) { return Err(format!("package name `{name}` is not a valid identifier")); }
    // Pin git deps to the full commit so the manifest is reproducible.
    let src = match src { Source::Git { url, .. } => Source::Git { url, rev: Some(f.rev) }, p => p };
    m.deps.insert(name.clone(), src);
    fs::write(&mp, write_manifest(&m)).map_err(|e| e.to_string())?;
    let rep = install(project, false)?;
    Ok((name, rep))
}

// ---------------------------------------------------------------------------------------------
// Import resolution (called by the resolver when no sibling `<name>.ptl` exists)
// ---------------------------------------------------------------------------------------------

fn entry(dir: &Path, name: &str) -> Option<PathBuf> {
    [format!("{name}.ptl"), "lib.ptl".into(), "main.ptl".into()].iter().map(|f| dir.join(f)).find(|p| p.is_file())
}

/// Resolve `import name` for a file through the nearest `potato.lock` (or, inside the cache, the
/// package's `.potato-deps`). The cached tree is re-hashed and refused on mismatch.
pub fn resolve_import(from_file: &str, name: &str) -> Option<Result<PathBuf, String>> {
    let start = Path::new(from_file).parent().unwrap_or(Path::new("."));
    let start = start.canonicalize().unwrap_or_else(|_| start.to_path_buf());
    let root = cache_root().canonicalize().unwrap_or_else(|_| cache_root());
    let hash = if let Ok(rest) = start.strip_prefix(&root) {
        let pkg = root.join(rest.components().next()?);
        let t = fs::read_to_string(pkg.join(".potato-deps")).ok()?;
        t.lines().find_map(|l| l.split_once(' ').filter(|(n, _)| *n == name).map(|(_, h)| h.to_string()))?
    } else {
        let mut d = Some(start.as_path());
        let mut found = None;
        while let Some(dir) = d {
            if let Ok(t) = fs::read_to_string(dir.join("potato.lock")) { found = Some(parse_lock(&t)); break; }
            d = dir.parent();
        }
        found?.into_iter().find(|l| l.name == name)?.sha256
    };
    if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Some(Err(format!("invalid sha256 in lockfile for package `{name}`")));
    }
    let dir = root.join(&hash);
    if !dir.is_dir() { return Some(Err(format!("package `{name}` is locked but not installed; run `potato install`"))); }
    match hash_dir(&dir) {
        Ok(h) if h == hash => {}
        Ok(h) => return Some(Err(format!("hash mismatch for package `{name}`: lock {hash}, cache {h}; refusing to load"))),
        Err(e) => return Some(Err(e)),
    }
    Some(entry(&dir, name).ok_or_else(|| format!("package `{name}` has no `{name}.ptl` or `lib.ptl`")))
}

// ---------------------------------------------------------------------------------------------
// CLI
// ---------------------------------------------------------------------------------------------

fn pkg_json(l: &Locked) -> String {
    let deps: Vec<String> = l.deps.iter().map(|d| json_str(d)).collect();
    format!("{{\"name\":{},\"version\":{},\"source\":{},\"rev\":{},\"sha256\":{},\"deps\":[{}]}}", json_str(&l.name), json_str(&l.version), json_str(&l.source), json_str(&l.rev), json_str(&l.sha256), deps.join(","))
}

fn tree_text(m: &Manifest, lock: &BTreeMap<String, Locked>, name: &str, depth: usize, out: &mut String, seen: &mut Vec<String>) {
    if let Some(l) = lock.get(name) {
        out.push_str(&format!("{}{} {} ({})\n", "  ".repeat(depth), l.name, l.version, &l.sha256[..12.min(l.sha256.len())]));
        if seen.contains(&l.name) { return; }
        seen.push(l.name.clone());
        for d in &l.deps { tree_text(m, lock, d, depth + 1, out, seen); }
        seen.pop();
    }
}
fn tree_json(lock: &BTreeMap<String, Locked>, name: &str, seen: &mut Vec<String>) -> String {
    let Some(l) = lock.get(name) else { return "null".into() };
    let kids: Vec<String> = if seen.contains(&l.name) { vec![] } else { seen.push(l.name.clone()); let k = l.deps.iter().map(|d| tree_json(lock, d, seen)).collect(); seen.pop(); k };
    format!("{{\"name\":{},\"version\":{},\"sha256\":{},\"deps\":[{}]}}", json_str(&l.name), json_str(&l.version), json_str(&l.sha256), kids.join(","))
}

fn fail(json: bool, msg: &str) -> i32 {
    if json { println!("{{\"ok\":false,\"error\":{}}}", json_str(msg)); } else { eprintln!("🥔 {msg}"); }
    1
}

fn report_json(r: &Report) -> String {
    let p: Vec<String> = r.installed.iter().map(pkg_json).collect();
    let q = |v: &Vec<String>| v.iter().map(|s| json_str(s)).collect::<Vec<_>>().join(",");
    format!("\"packages\":[{}],\"fetched\":[{}],\"cached\":[{}]", p.join(","), q(&r.fetched), q(&r.cached))
}

pub fn dispatch(args: &[String]) -> Option<i32> {
    let cmd = args.first()?.as_str();
    if cmd == "migrate" && args.iter().any(|a| a == "--edition") { return Some(migrate_edition(args)); }
    if !matches!(cmd, "add" | "install" | "tree") { return None; }
    let json = args.iter().any(|a| a == "--json");
    let locked = args.iter().any(|a| a == "--locked");
    let pos: Vec<&String> = args[1..].iter().filter(|a| !a.starts_with("--")).collect();
    let project = PathBuf::from(".");
    Some(match cmd {
        "add" => {
            let Some(spec) = pos.first() else { return Some(fail(json, "usage: potato add <git-url|path>[@rev]")) };
            match add(&project, spec) {
                Ok((name, r)) => {
                    if json { println!("{{\"ok\":true,\"added\":{},{}}}", json_str(&name), report_json(&r)); }
                    else { eprintln!("🥔 added {name} ({} packages locked)", r.installed.len()); }
                    0
                }
                Err(e) => fail(json, &e),
            }
        }
        "install" => match install(&project, locked) {
            Ok(r) => {
                if json { println!("{{\"ok\":true,{}}}", report_json(&r)); }
                else { eprintln!("🥔 {} packages verified ({} fetched, {} from cache)", r.installed.len(), r.fetched.len(), r.cached.len()); }
                0
            }
            Err(e) => fail(json, &e),
        },
        _ => {
            let m = match read_manifest(&project) { Ok(m) => m, Err(e) => return Some(fail(json, &e)) };
            let lock: BTreeMap<String, Locked> = fs::read_to_string("potato.lock").map(|t| parse_lock(&t)).unwrap_or_default().into_iter().map(|l| (l.name.clone(), l)).collect();
            if json {
                let kids: Vec<String> = m.deps.keys().map(|d| tree_json(&lock, d, &mut vec![])).collect();
                println!("{{\"ok\":true,\"name\":{},\"version\":{},\"deps\":[{}]}}", json_str(&m.name), json_str(&m.version), kids.join(","));
            } else {
                let mut out = format!("{} {}\n", m.name, m.version);
                for d in m.deps.keys() { tree_text(&m, &lock, d, 1, &mut out, &mut vec![]); }
                print!("{out}");
            }
            0
        }
    })
}

// ---------------------------------------------------------------------------------------------
// W-EDIT: editions
// ---------------------------------------------------------------------------------------------

/// The edition this compiler writes into new manifests and assumes when nothing is declared.
pub const CURRENT_EDITION: &str = "2026";
/// Every edition this compiler can build. Packages of different editions link together.
pub const SUPPORTED_EDITIONS: &[&str] = &["2026"];

/// `# edition: 2026` in the leading comment block of a single file.
pub fn header_edition(source: &str) -> Option<String> {
    for line in source.lines() {
        let t = line.trim();
        if t.is_empty() { continue; }
        let Some(c) = t.strip_prefix('#') else { return None };
        if let Some(v) = c.trim().strip_prefix("edition:") { return Some(unq(v.trim())); }
    }
    None
}

/// The edition of a source file: its header, else the nearest `potato.toml`, else the current one.
pub fn edition_of(file: &str, source: &str) -> String {
    if let Some(e) = header_edition(source) { return e; }
    let start = Path::new(file).parent().unwrap_or(Path::new("."));
    let start = start.canonicalize().unwrap_or_else(|_| start.to_path_buf());
    let mut d = Some(start.as_path());
    while let Some(dir) = d {
        if let Ok(t) = fs::read_to_string(dir.join("potato.toml")) {
            if let Ok(m) = parse_manifest(&t) { return m.edition; }
            break;
        }
        d = dir.parent();
    }
    CURRENT_EDITION.into()
}

/// `potato migrate --edition [FROM]`: the hook for future edition migrations. With one edition
/// there is nothing to rewrite; it reports that and exits cleanly.
pub fn migrate_edition(args: &[String]) -> i32 {
    let target = args.iter().position(|a| a == "--edition").and_then(|i| args.get(i + 1)).filter(|a| !a.starts_with("--")).map(String::as_str).unwrap_or(CURRENT_EDITION);
    if !SUPPORTED_EDITIONS.contains(&target) {
        eprintln!("🥔 unknown edition `{target}`; this compiler supports: {}", SUPPORTED_EDITIONS.join(", "));
        return 2;
    }
    eprintln!("🥔 edition {target} is current; nothing to migrate");
    0
}
