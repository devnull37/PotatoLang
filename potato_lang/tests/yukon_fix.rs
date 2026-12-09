//! A3 fix-loop acceptance and CLI contracts.
#[path = "diag/json.rs"] mod json;
use potatolang::agent::fix::{self, Options};
use potatolang::error::{Diag, diag::App};
use potatolang::error::registry::fixes::Sources;
use std::{collections::BTreeSet, fs, path::{Path, PathBuf}, process::Command};
fn root() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().into() }
fn one(s: &str) -> Sources { Sources::from([("sample.ptl".into(), s.into())]) }
#[test]
fn machine_loop_repairs_bindings_and_formats_only_touched_symbols() {
    let source = "# keep\nfn untouched( )\n    return 1\nend\n\nfn tally( )\n    let n=0\n    n += 1\n    return n\nend\nprint(tally())\n";
    let p = fix::prepare(&one(source), &Options::default());
    assert!(!p.report.applied.is_empty());
    assert!(p.sources["sample.ptl"].contains("fn untouched( )\n    return 1\nend"));
    assert!(p.sources["sample.ptl"].contains("fn tally()\n    var n = 0"));
    assert!(!p.report.remaining.iter().any(Diag::is_error), "{:?}", p.report.remaining);
    let second = fix::prepare(&p.sources, &Options::default());
    assert!(second.report.applied.is_empty()); assert!(second.report.diff.is_empty());
    assert_eq!(p.sources, second.sources);
}
#[test]
fn dry_run_json_schema_exact_diff_and_usage() {
    let dir = std::env::temp_dir().join(format!("potato-a3-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ptl"); let source = "let n = 0\nn += 1\nprint(n)\n"; fs::write(&file, source).unwrap();
    let args = ["fix", file.to_str().unwrap(), "--only", "E107", "--dry-run", "--json"];
    let first = Command::new(env!("CARGO_BIN_EXE_potato")).args(args).output().unwrap();
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stdout));
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    assert!(first.stderr.is_empty());
    let second = Command::new(env!("CARGO_BIN_EXE_potato")).args(args).output().unwrap(); assert_eq!(first.stdout, second.stdout);
    let parsed = json::parse(std::str::from_utf8(&first.stdout).unwrap()).unwrap();
    let schemas = json::Schemas::load(&root().join("schemas"), vec![
        ("^(.+):([0-9]+):([0-9]+)-(?:([0-9]+):)?([0-9]+)$".into(), |s| potatolang::error::Span::parse(s).is_some()),
        ("^[ERTXWAIP][0-9]{3}$".into(), |s| potatolang::error::registry::lookup(s).is_some()),
    ]);
    assert!(schemas.names().contains(&"ptl.fix-2.schema.json"));
    schemas.validate("ptl.fix-2.schema.json", &parsed).unwrap();
    let diff = parsed.get("diff").unwrap().as_str().unwrap();
    assert!(diff.contains("@@ -1,3 +1,3 @@\n-let n = 0\n+var n = 0\n n += 1\n print(n)\n"), "{diff}");
    let actual = Command::new(env!("CARGO_BIN_EXE_potato")).args(["fix", file.to_str().unwrap(), "--json"]).output().unwrap(); assert!(actual.status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), "var n = 0\nn += 1\nprint(n)\n");
    let again = Command::new(env!("CARGO_BIN_EXE_potato")).args(["fix", file.to_str().unwrap(), "--json"]).output().unwrap();
    let parsed = json::parse(std::str::from_utf8(&again.stdout).unwrap()).unwrap(); assert_eq!(parsed.get("diff").unwrap().as_str(), Some(""));
    for bad in [&["--level", "placeholder"][..], &["--only", "nope"][..], &["--bad"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_potato")).arg("fix").args(bad).arg("--json").output().unwrap();
        assert_eq!(out.status.code(), Some(2)); assert!(String::from_utf8_lossy(&out.stdout).contains("ptl.usage/2"));
    }
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn only_codes_and_unreadable_files_are_guarded() {
    let p = fix::prepare(&one("let n = 0\nn += 1\nprint(n)\n"), &Options { only: BTreeSet::from(["W512".into()]), ..Default::default() });
    assert!(p.report.applied.is_empty()); assert!(p.report.remaining.iter().any(|d| d.code == "E107"));
    let p = fix::prepare(&one("test \"bare\"\n    print(random.random())\nend\n"), &Options::default());
    for code in ["W502", "W552"] { assert!(p.report.remaining.iter().any(|d| d.code == code)); }
    let report = fix::files(&["/missing/a3-source.ptl".into()], &Options::default()); assert_eq!(report.remaining[0].code, "R218"); assert!(report.applied.is_empty());
}
fn visit(p: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(p).unwrap() { let p = e.unwrap().path(); if p.is_dir() { visit(&p, out); } else if p.extension().is_some_and(|x| x == "ptl") { out.push(p); } }
}
fn roots(ds: &[Diag]) -> Vec<(String, String)> { ds.iter().filter(|d| d.is_error()).map(|d| (d.code.clone(), d.msg.clone())).collect() }
#[test]
fn all_phase_a_drafts_remove_ninety_percent_without_new_errors_and_are_idempotent() {
    let mut paths = vec![]; visit(&root().join("bench/agents/results/phaseA/drafts"), &mut paths); paths.sort(); assert!(paths.len() >= 200, "all non-empty Phase A drafts must be present");
    let workers = std::thread::available_parallelism().map(usize::from).unwrap_or(1).min(2);
    let totals = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers).map(|worker| {
            let paths = &paths;
            scope.spawn(move || {
                let mut offered = 0; let mut remaining = 0; let mut applied = 0; let mut processed = 0;
                for path in paths.iter().skip(worker).step_by(workers) {
                    let source = fs::read_to_string(path).unwrap(); let file = path.to_str().unwrap();
                    let before = potatolang::error::registry::fixes::check_typed_program(&source, file).diags;
                    let codes: BTreeSet<_> = before.iter().filter(|d| d.code.starts_with('W') || d.code.starts_with('E')).filter(|d| d.fixes.iter().any(|f| f.app == App::Machine)).map(|d| d.code.clone()).collect();
                    offered += before.iter().filter(|d| codes.contains(&d.code) && d.fixes.iter().any(|f| f.app == App::Machine)).count();
                    let p = fix::prepare(&Sources::from([(file.into(), source.clone())]), &Options::default());
                    remaining += p.report.remaining.iter().filter(|d| codes.contains(&d.code)).count(); applied += p.report.applied.len();
                    let mut existing = roots(&before);
                    for r in roots(&p.report.remaining) { let i = existing.iter().position(|x| *x == r).unwrap_or_else(|| panic!("{} introduces {r:?}", path.display())); existing.remove(i); }
                    let second = fix::prepare(&p.sources, &Options::default());
                    assert_eq!(p.sources, second.sources, "{} not idempotent", path.display()); assert!(second.report.applied.is_empty(), "{} second run applied fixes", path.display());
                    processed += 1;
                }
                (offered, remaining, applied, processed)
            })
        }).collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>()
    });
    let (offered, remaining, applied, processed) = totals.into_iter().fold((0, 0, 0, 0), |a, b| (a.0+b.0, a.1+b.1, a.2+b.2, a.3+b.3));
    assert_eq!(processed, paths.len(), "every Phase A source must be audited");
    eprintln!("A3 Phase A: {} drafts; {offered} machine-fixable W/E occurrences; {remaining} remaining; {applied} applied fixes; removal {:.2}%", paths.len(), 100.0 * (offered-remaining) as f64 / offered as f64);
    assert!(offered > 100); assert!(remaining * 10 <= offered, "removal below 90%: {remaining}/{offered}");
}
