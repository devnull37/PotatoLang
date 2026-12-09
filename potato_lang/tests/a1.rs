//! A1 registry, CLI, generated docs and full-corpus fix-publication acceptance harness.
#[path = "diag/json.rs"]
mod json;
use potatolang::error::{registry, Diag};
use potatolang::error::diag::{App, Fix, Span};
use registry::fixes::{self, Sources};
use std::{fs, path::{Path, PathBuf}, process::Command};

fn root() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf() }
fn coverage() -> json::Json { json::parse(include_str!("a1/coverage.json")).unwrap() }
fn codes(ds: &[Diag]) -> Vec<&str> { ds.iter().map(|d| d.code.as_str()).collect() }
fn only_code(ds: &[Diag], code: &str) -> bool { !ds.is_empty() && ds.iter().all(|d| d.code == code) }

#[test]
fn every_registry_entry_is_complete_and_has_bounded_examples() {
    let coverage = coverage();
    let schemas = json::Schemas::load(&root().join("schemas"), vec![("^[ERTXWAIP][0-9]{3}$".into(), |s: &str| {
        s.len() == 4 && s.as_bytes().first().is_some_and(|c| b"ERTXWAIP".contains(c)) && s.as_bytes()[1..].iter().all(u8::is_ascii_digit)
    })]);
    assert!(schemas.names().contains(&"ptl.explain-2.schema.json"));
    for c in registry::all() {
        for (field, text) in [("title", &c.title), ("summary", &c.summary), ("why", &c.why), ("wrong", &c.wrong), ("right", &c.right)] {
            assert!(!text.trim().is_empty(), "{} missing {field}", c.code);
        }
        assert!(c.wrong.lines().count() <= 6 && c.right.lines().count() <= 6, "{} examples exceed six lines", c.code);
        for code in &c.related { assert!(registry::lookup(code).is_some(), "{} unknown related {code}", c.code); }
        let meta = coverage.get(&c.code).unwrap_or_else(|| panic!("{} has no CI coverage classification", c.code));
        let stage = meta.get("stage").and_then(json::Json::as_str).unwrap();
        assert!(["check", "types", "run", "edit", "pending", "inactive"].contains(&stage));
        if stage == "pending" { assert!(!meta.get("reason").and_then(json::Json::as_str).unwrap().is_empty()); }
        let j = json::parse(&c.to_json()).unwrap();
        schemas.validate("ptl.explain-2.schema.json", &j).unwrap();
        assert_eq!(j.get("schema").and_then(json::Json::as_str), Some("ptl.explain/2"));
        assert_eq!(j.get("wrong").and_then(json::Json::as_str), Some(c.wrong.as_str()));
        assert_eq!(j.get("right").and_then(json::Json::as_str), Some(c.right.as_str()));
        assert_eq!(c.to_json(), c.to_json());
    }
    let json::Json::Obj(entries) = coverage else { panic!() };
    assert_eq!(entries.len(), registry::all().len());
}

#[test]
fn wrong_right_examples_use_actual_compiler_diagnostics() {
    let coverage = coverage();
    let mut failures = Vec::new(); let mut verified = 0; let mut pending = Vec::new();
    for c in registry::all() {
        let stage = coverage.get(&c.code).unwrap().get("stage").and_then(json::Json::as_str).unwrap();
        if stage == "inactive" { continue; }
        // All source examples' right forms must parse, even before their semantic emitter lands.
        if !c.code.starts_with('A') {
            let (_, ds) = potatolang::yukon::parse_program(&c.right, "example.ptl");
            if ds.iter().any(Diag::is_error) { failures.push(format!("{} right does not parse: {:?}", c.code, codes(&ds))); }
        }
        let wrong = fixes::check_program(&c.wrong, "example.ptl");
        let right = fixes::check_program(&c.right, "example.ptl");
        let exact = codes(&wrong.diags);
        if stage == "edit" {
            let context = coverage.get(&c.code).unwrap().get("context").and_then(json::Json::as_str).unwrap();
            let wrong = potatolang::agent::EditRequest::from_json(&c.wrong).and_then(|r| potatolang::agent::prepare_edit(context, &r));
            match wrong {
                Err(ds) if ds.first().is_some_and(|d| d.code == c.code) => {},
                Err(ds) => failures.push(format!("{} edit wrong: {:?}", c.code, codes(&ds))),
                Ok(_) => failures.push(format!("{} edit wrong was accepted", c.code)),
            }
            let right = potatolang::agent::EditRequest::from_json(&c.right).and_then(|r| potatolang::agent::prepare_edit(context, &r));
            if let Err(ds) = right { failures.push(format!("{} edit right: {:?}", c.code, codes(&ds))); }
            verified += 1;
        } else if stage == "run" {
            let wrong = run_example(&c.wrong);
            let right = run_example(&c.right);
            if wrong.as_deref() != Some(c.code.as_str()) { failures.push(format!("{} runtime wrong: {:?}", c.code, wrong)); }
            if right.is_some() { failures.push(format!("{} runtime right: {:?}", c.code, right)); }
            verified += 1;
        } else if stage == "types" {
            let wrong = fixes::check_typed_program(&c.wrong, "example.ptl");
            let right = fixes::check_typed_program(&c.right, "example.ptl");
            if !only_code(&wrong.diags, &c.code) { failures.push(format!("{} typed wrong: {:?}", c.code, codes(&wrong.diags))); }
            if !right.ok() || right.diags.iter().any(|d| d.code == c.code) { failures.push(format!("{} typed right: {:?}", c.code, codes(&right.diags))); }
            verified += 1;
        } else if stage == "check" {
            if !only_code(&wrong.diags, &c.code) { failures.push(format!("{} wrong: {:?}, all {:?}", c.code, exact, codes(&wrong.diags))); }
            if !right.ok() || right.diags.iter().any(|d| d.code == c.code) { failures.push(format!("{} right: {:?}", c.code, codes(&right.diags))); }
            verified += 1;
        } else { pending.push(c.code.as_str()); }
    }
    eprintln!("A1 examples: {verified} compiler-checked pairs; {} pending emitters: {}", pending.len(), pending.join(", "));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}


// Explanation examples never read the test runner's stdin, clock or filesystem.
struct ExampleHost;
impl ptl_rt::builtins::host::Host for ExampleHost {
    fn write(&mut self, _: &str) -> ptl_rt::RtResult<()> { Ok(()) }
    fn read_line(&mut self) -> ptl_rt::RtResult<Option<String>> { Ok(None) }
    fn read_all(&mut self) -> ptl_rt::RtResult<String> { Ok(String::new()) }
    fn read_file(&mut self, _: &str) -> ptl_rt::RtResult<String> { Err(ptl_rt::Fault::new("R218", "example file is missing")) }
    fn write_file(&mut self, _: &str, _: &str) -> ptl_rt::RtResult<()> { Err(ptl_rt::Fault::new("R218", "example files are read-only")) }
    fn perf_counter(&mut self) -> ptl_rt::RtResult<f64> { Ok(0.0) }
    fn time(&mut self) -> ptl_rt::RtResult<f64> { Ok(0.0) }
}

fn run_example(source: &str) -> Option<String> {
    let source = source.to_string();
    std::thread::Builder::new().stack_size(64 * 1024 * 1024).spawn(move || {
        let mut it = potatolang::interp::yukon::Interpreter::new(
            ExampleHost,
            potatolang::interp::yukon::Options { seed: 0, max_depth: 32, ..Default::default() });
        it.run(&source, "example.ptl").err().map(|d| d.code)
    }).unwrap().join().unwrap()
}

#[test]
fn generated_pages_match_the_single_registry() {
    assert!(fs::read_to_string(root().join("docs/codes.md")).unwrap() == registry::codes_markdown(), "docs/codes.md is stale; run python3 scripts/codes.py");
    assert!(fs::read_to_string(root().join("spec/errors.md")).unwrap() == registry::errors_markdown(), "spec/errors.md is stale; run python3 scripts/codes.py");
}

#[test]
fn explain_cli_returns_deterministic_json_and_usage_exit_two() {
    let bin = env!("CARGO_BIN_EXE_potato");
    for c in registry::all() {
        let out = Command::new(bin).args(["explain", &c.code, "--json"]).output().unwrap();
        assert!(out.status.success(), "{}", c.code);
        assert!(out.stderr.is_empty());
        assert_eq!(String::from_utf8(out.stdout).unwrap(), format!("{}\n", c.to_json()));
    }
    for args in [vec!["explain", "--json"], vec!["explain", "E999", "--json"], vec!["explain", "E107", "extra", "--json"], vec!["explain", "E107", "--bad", "--json"]] {
        let out = Command::new(bin).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2)); assert!(out.stderr.is_empty());
        assert_eq!(json::parse(&String::from_utf8(out.stdout).unwrap()).unwrap().get("schema").and_then(json::Json::as_str), Some("ptl.usage/2"));
    }
    let out = Command::new(bin).args(["explain", "E107"]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("🥔") && text.contains("Wrong:") && text.contains("Right:") && text.contains("var total"));
    let out = Command::new(bin).args(["spec", "--section", "errors"]).output().unwrap();
    assert!(out.status.success()); assert_eq!(String::from_utf8(out.stdout).unwrap(), registry::errors_markdown());
}

fn files(path: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(path).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() { files(&p, out); }
        else if p.extension().is_some_and(|e| e == "ptl") { out.push(p); }
    }
}

fn audit_source(source: &str, file: &str) -> (usize, usize) {
    let checked = fixes::check_typed_program(source, file);
    let mut fixes_count = 0; let mut templates = 0;
    for d in &checked.diags {
        for f in &d.fixes {
            assert!(registry::lookup(&d.code).unwrap().fix_kinds.iter().any(|k| k == f.app.as_str()), "{file}: {} missing fix kind {} in registry", d.code, f.app.as_str());
            if f.app == App::Placeholder {
                assert!(f.edits.iter().any(|e| e.new.contains('⟨') && e.new.contains('⟩')));
                templates += 1; continue;
            }
            let after = f.apply(file, source).unwrap();
            let (_, parsed) = potatolang::yukon::parse_program(&after, file);
            assert!(!parsed.iter().any(Diag::is_error), "{file}: {} did not parse: {:?}", f.id, codes(&parsed));
            if f.app == App::Machine {
                // Recheck the applied source with the real parser, resolver and type inference.
                // We only need diagnostics here, not verification of its remaining fixes.
                // Retain original parser warnings so foreign-form own-code counts stay exact.
                let canonical = potatolang::fmt::format_yukon(&after, file).unwrap();
                let (program, mut checked_after) = potatolang::yukon::parse_program(&canonical, file);
                let resolution = potatolang::yukon::resolve_program(&program, &canonical, file);
                checked_after.extend(resolution.diags.iter().cloned());
                checked_after.extend(potatolang::yukon::infer_program(&program, &resolution, &canonical, file).1);
                checked_after.extend(potatolang::yukon::ml::warnings(&program, &resolution, &canonical, file));
                checked_after.extend(parsed);
                potatolang::error::diag::sort_diags(&mut checked_after);
                assert!(fixes::machine_preserves_errors(&checked.diags, &checked_after, &d.code), "{file}: {} violates the machine invariant", f.id);
            }
            fixes_count += 1;
        }
    }
    (fixes_count, templates)
}

#[test]
fn every_published_fix_in_corpus_and_all_e4_drafts_satisfies_invariant() {
    let mut paths = Vec::new();
    files(&root().join("tests/yukon"), &mut paths);
    files(&root().join("examples/spec"), &mut paths);
    let corpus = paths.len();
    files(&root().join("bench/agents/results/phaseA/drafts"), &mut paths);
    paths.sort();
    let drafts = paths.len() - corpus;
    assert!(corpus >= 400 && drafts >= 100);
    let mut executable = 0; let mut templates = 0;
    let workers = std::thread::available_parallelism().map(usize::from).unwrap_or(1).min(4);
    eprintln!("A1 audit: {} files across {workers} workers", paths.len());
    let totals = std::thread::scope(|scope| {
        // Distribute sorted drafts across workers; contiguous chunks put all E4 drafts on one.
        let handles: Vec<_> = (0..workers).map(|worker| {
            let paths = &paths;
            scope.spawn(move || {
                let mut executable = 0; let mut templates = 0; let mut processed = 0;
                for p in paths.iter().skip(worker).step_by(workers) {
                    let source = fs::read_to_string(p).unwrap();
                    let (n, t) = audit_source(&source, p.to_str().unwrap());
                    executable += n; templates += t; processed += 1;
                }
                (executable, templates, processed)
            })
        }).collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>()
    });
    let mut processed = 0;
    for (n, t, p) in totals { executable += n; templates += t; processed += p; }
    assert_eq!(processed, paths.len(), "every corpus source and draft must be audited");
    eprintln!("A1 invariant: {} executable fixes; {} explicit non-executable templates; {} corpus files + {} E4 drafts", executable, templates, corpus, drafts);
    assert!(executable >= 100);
}

#[test]
fn unsafe_fixes_are_suppressed_and_multifile_application_is_atomic() {
    let source = "print(1)\n";
    let sources = Sources::from([("a.ptl".into(), source.into()), ("b.ptl".into(), "print(2)\n".into())]);
    let good = Fix::machine("E123.correct", "correct a name").edit(Span::on_line("a.ptl", 1, 7, 8), "3").edit(Span::on_line("b.ptl", 1, 7, 8), "4");
    let changed = fixes::apply_project(&sources, &good).unwrap();
    assert_eq!(changed["a.ptl"], "print(3)\n"); assert_eq!(changed["b.ptl"], "print(4)\n");
    assert_eq!(sources["a.ptl"], source);
    let overlap = good.clone().edit(Span::on_line("b.ptl", 1, 7, 8), "5");
    assert!(fixes::apply_project(&sources, &overlap).is_err());
    let unloaded = good.clone().edit(Span::point("missing.ptl", 1, 1), "print(0)");
    assert!(fixes::apply_project(&sources, &unloaded).is_err());
    let mut ds = vec![Diag::new("E123", "unknown name old").fix(good.clone())];
    fixes::verify_project(&mut ds, &sources, |src, file| potatolang::yukon::parse_program(src, file).1,
        |_| vec![Diag::new("E123", "unknown name new")]);
    assert!(ds[0].fixes.is_empty(), "a new instance of the same error code is not safe");
    let mut ds = vec![Diag::new("E123", "unknown name old").fix(good)];
    fixes::verify_project(&mut ds, &sources, |src, file| potatolang::yukon::parse_program(src, file).1, |_| vec![]);
    assert_eq!(ds[0].fixes.len(), 1);
    let mut ds = vec![Diag::new("E123", "unknown name old").fix(Fix::maybe("bad", "broken syntax").edit(Span::point("a.ptl", 1, 1), "fn broken(\n"))];
    fixes::verify_project(&mut ds, &sources, |src, file| potatolang::yukon::parse_program(src, file).1, |_| vec![]);
    assert!(ds[0].fixes.is_empty());
}
