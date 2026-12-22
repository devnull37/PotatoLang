//! Sessions of several turns with forks: `tests/sessions/NAME.txt` holds the turns, `NAME.out`
//! what they must print. Lines that start with `#%` separate the steps: `turn` (Python),
//! `yukon`, `fork NAME`, `use NAME`, `drop NAME` and `vars`. With `BLESS=1` the test writes the
//! `.out` files again: read the difference before you keep it.

use potatolang::sandbox::{Dialect, Sandbox, SandboxPolicy, SandboxWorkspace};
use std::collections::BTreeMap;
use std::fmt::Write;

#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

fn session(text: &str) -> String {
    let policy = SandboxPolicy::strict_python().with_fuel(Some(2_000_000)).with_timeout(None).with_output(Some(3_000));
    let mut all: BTreeMap<String, SandboxWorkspace> = BTreeMap::from([("main".into(), Sandbox::new(policy).workspace())]);
    let (mut current, mut out) = ("main".to_string(), String::new());
    for (n, step) in text.split("#% ").skip(1).enumerate() {
        let (head, code) = step.split_once('\n').unwrap_or((step, ""));
        let (verb, name) = head.split_once(' ').unwrap_or((head, ""));
        match verb {
            "fork" => {
                let new = all[&current].snapshot().fork();
                all.insert(name.into(), new);
            }
            "use" => current = name.into(),
            "drop" => drop(all.remove(name)),
            "vars" => writeln!(out, "[{} {current}] {}", n + 1, all[&current].variables().join(" ")).unwrap(),
            "turn" | "yukon" => {
                let dialect = if verb == "turn" { Dialect::Python } else { Dialect::Yukon };
                let r = all.get_mut(&current).unwrap().eval_with_dialect(code, dialect);
                writeln!(out, "[{} {current}] exit {} result {}", n + 1, r.exit_code, r.result_json).unwrap();
                out += &r.stdout;
                if let Some(e) = r.error {
                    // how much was in use is no part of the test
                    writeln!(out, "{}: {}", e.code, e.message.split(" (needs").next().unwrap()).unwrap();
                }
                out += &r.stderr;
            }
            _ => panic!("no step '{verb}'"),
        }
    }
    out
}

#[test]
fn sessions_print_what_they_must() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sessions");
    let mut bad = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        if path.extension().is_none_or(|x| x != "txt") {
            continue;
        }
        let got = session(&std::fs::read_to_string(&path).unwrap());
        let out = path.with_extension("out");
        if std::env::var_os("BLESS").is_some() {
            std::fs::write(&out, got).unwrap();
        } else if std::fs::read_to_string(&out).unwrap_or_default() != got {
            bad.push(format!("== {}\n{got}", path.display()));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
