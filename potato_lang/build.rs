// Embeds every program in ../examples into the `potato` binary, so
// `potato examples` works from a single downloaded executable.
use std::env;
use std::fs;
use std::path::Path;

fn main() {
    let manifest = env::var("CARGO_MANIFEST_DIR").unwrap();
    let dir = Path::new(&manifest).join("..").join("examples");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut entries = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            println!("cargo:rerun-if-changed={}", p.display());
            if p.extension().map(|x| x == "ptl").unwrap_or(false) {
                let name = p.file_stem().unwrap().to_string_lossy().to_string();
                let input = p.with_extension("in");
                entries.push((name, p.clone(), if input.exists() { Some(input) } else { None }));
            }
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::from("/// (name, source, stdin) for every bundled example.\npub static EXAMPLES: &[(&str, &str, &str)] = &[\n");
    for (name, src, input) in entries {
        let inp = match input {
            Some(i) => format!("include_str!({:?})", i.canonicalize().unwrap().display().to_string()),
            None => "\"\"".to_string(),
        };
        out.push_str(&format!(
            "    ({:?}, include_str!({:?}), {}),\n",
            name,
            src.canonicalize().unwrap().display().to_string(),
            inp
        ));
    }
    out.push_str("];\n");
    let dest = Path::new(&env::var("OUT_DIR").unwrap()).join("examples.rs");
    fs::write(dest, out).unwrap();
    registries();
    version_info();
    // S1: a fixed-address executable needs no startup relocations (the PIE build carried ~26k
    // relative relocations that ld.so applied on every launch).
    // Not for musl: its static start code relocates itself, and crashes in an executable that is not PIE.
    let is = |k: &str, v: &str| env::var(k).as_deref() == Ok(v);
    if is("CARGO_CFG_TARGET_OS", "linux") && is("CARGO_CFG_TARGET_ARCH", "x86_64") && is("CARGO_CFG_TARGET_ENV", "gnu") {
        println!("cargo:rustc-link-arg-bins=-no-pie");
        println!("cargo:rustc-link-arg-bins=-Wl,-z,lazy");
    }
}

/// S1: the builtin registry is parsed here, once, and compiled into static tables. The runtime
/// used to split and scan the 4000-line builtins.toml on every process start.
fn registries() {
    let toml = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("..").join("builtins.toml");
    println!("cargo:rerun-if-changed={}", toml.display());
    let text = fs::read_to_string(&toml).unwrap();
    let blocks: Vec<&str> = text.split("[[builtin]]").skip(1).collect();

    // Signature registry (src/yukon/signatures.rs): file order plus an index sorted by key.
    let mut sig = format!("pub(super) static ENTRIES: [Builtin; {}] = [\n", blocks.len());
    let mut keys: Vec<(String, String, usize)> = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        let field = |key: &str| {
            block.lines().find_map(|line| {
                let (k, v) = line.split_once('=')?;
                (k.trim() == key).then(|| v.trim())
            })
        };
        let name = field("name").unwrap_or("\"\"").trim_matches('"').to_string();
        let receiver = field("receiver").unwrap_or("\"\"").trim_matches('"').to_string();
        sig.push_str(&format!(
            "    Builtin {{ name: {:?}, receiver: {:?}, overloads: {:?}, signature: {:?}, parsed: OnceLock::new() }},\n",
            name, receiver, field("overloads"), field("signature").unwrap_or("")
        ));
        keys.push((name, receiver, i));
    }
    sig.push_str("];\n");
    keys.sort();
    sig.push_str("pub(super) static INDEX: &[u16] = &[");
    for k in &keys { sig.push_str(&format!("{},", k.2)); }
    sig.push_str("];\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("sig_registry.rs"), sig).unwrap();

    // Resolver registry (src/yukon/resolver.rs): functions sorted by name (last duplicate wins),
    // methods grouped by name in file order.
    struct Row { name: String, receiver: String, purity: String, keywords: Vec<String>, tensor: bool }
    let mut funcs: Vec<Row> = Vec::new();
    let mut methods: Vec<(String, Vec<Row>)> = Vec::new();
    for block in &blocks {
        let mut b = Row { name: String::new(), receiver: String::new(), purity: String::new(), keywords: Vec::new(), tensor: false };
        for line in block.lines() {
            let Some((key, value)) = line.split_once('=') else { continue; };
            let value = value.trim();
            let string = || value.trim_matches('"').to_string();
            match key.trim() {
                "name" => b.name = string(), "receiver" => b.receiver = string(),
                "purity" => b.purity = string(),
                "signature" => b.tensor |= value.contains("tensor"),
                "keywords" => b.keywords = value.trim_matches(['[', ']']).split(',').map(|v| v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty()).collect(),
                "overloads" if value.contains("tensor") => {
                    b.tensor = true;
                    for keyword in ["axis", "keepdims"] {
                        if value.contains(&format!("{keyword}:")) && !b.keywords.iter().any(|k| k == keyword) {
                            b.keywords.push(keyword.into());
                        }
                    }
                }
                _ => {}
            }
        }
        if b.receiver.is_empty() {
            if let Some(slot) = funcs.iter_mut().find(|f| f.name == b.name) { *slot = b; } else { funcs.push(b); }
        } else if let Some(slot) = methods.iter_mut().find(|m| m.0 == b.name) {
            slot.1.push(b);
        } else {
            methods.push((b.name.clone(), vec![b]));
        }
    }
    funcs.sort_by(|a, b| a.name.cmp(&b.name));
    methods.sort_by(|a, b| a.0.cmp(&b.0));
    let row = |b: &Row| format!(
        "Builtin {{ name: {:?}, receiver: {:?}, purity: {:?}, keywords: Cow::Borrowed(&{:?}), tensor: {} }}",
        b.name, b.receiver, b.purity, b.keywords, b.tensor
    );
    let mut res = String::from("static FUNCTIONS: &[Builtin] = &[\n");
    for f in &funcs { res.push_str(&format!("    {},\n", row(f))); }
    res.push_str("];\nstatic METHODS: &[(&str, &[Builtin])] = &[\n");
    for (name, rows) in &methods {
        res.push_str(&format!("    ({:?}, &[{}]),\n", name, rows.iter().map(&row).collect::<Vec<_>>().join(", ")));
    }
    res.push_str("];\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("res_registry.rs"), res).unwrap();
}

/// Commit hash (short, "-dirty" when the tree has changes) and UTC build date, as compile-time
/// constants for `potato --version`. Falls back to "unknown" without git; honors SOURCE_DATE_EPOCH.
fn version_info() {
    use std::process::Command;
    let manifest = env::var("CARGO_MANIFEST_DIR").unwrap();
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").args(args).current_dir(&manifest).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    if let Some(dir) = git(&["rev-parse", "--git-dir"]) {
        let dir = Path::new(&manifest).join(dir);
        println!("cargo:rerun-if-changed={}", dir.join("HEAD").display());
        if let Some(r) = git(&["symbolic-ref", "-q", "HEAD"]) {
            println!("cargo:rerun-if-changed={}", dir.join(r).display());
        }
    }
    let commit = match git(&["rev-parse", "--short=9", "HEAD"]) {
        Some(h) if !h.is_empty() => {
            let dirty = git(&["status", "--porcelain", "--untracked-files=no", "--", "."]).map(|s| !s.is_empty()).unwrap_or(false);
            if dirty { format!("{h}-dirty") } else { h }
        }
        _ => "unknown".to_string(),
    };
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let secs: Option<i64> = env::var("SOURCE_DATE_EPOCH").ok().and_then(|v| v.trim().parse().ok()).or_else(|| {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
    });
    let date = match secs {
        Some(t) => {
            // civil-from-days (Howard Hinnant)
            let days = t.div_euclid(86400) + 719468;
            let era = days.div_euclid(146097);
            let doe = days.rem_euclid(146097);
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
            format!("{y:04}-{m:02}-{d:02}")
        }
        None => "unknown".to_string(),
    };
    println!("cargo:rustc-env=PTL_GIT_COMMIT={commit}");
    println!("cargo:rustc-env=PTL_BUILD_DATE={date}");
}
