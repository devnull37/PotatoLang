//! Diagnostics v2 (work package F2): golden tests for every renderer, byte-identical output,
//! schema validation of every envelope, spans, fixes, the code registry and exit codes.
//! Regenerate the goldens with:  UPDATE_GOLDEN=1 cargo test --test diag

#[path = "diag/json.rs"]
mod json;

use potatolang::error::diag::{apply_edits, Diag, Edit, Fix, SourceMap, Span};
use potatolang::error::envelope::{exit, exit_code_for, Applied, Check, FixReport, Run, Skipped, TestEvent, Usage};
use potatolang::error::registry;
use potatolang::error::render::Format;
use std::path::{Path, PathBuf};

const F: &str = "src/main.ptl";

fn manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// One reference diagnostic: its name, the file's source and the diagnostic.
struct Ref {
    name: &'static str,
    source: &'static str,
    diag: Diag,
}

/// The 10 reference diagnostics (one per family the checker will produce most).
fn references() -> Vec<Ref> {
    let mut v = Vec::new();

    let s = "fn tally(xs)\n    let total = 0\n    for x in xs\n        total += x\n    end\n    return total\nend\n";
    v.push(Ref {
        name: "E107 let changed",
        source: s,
        diag: Diag::new("E107", "`total` is a let, it cannot change")
            .at(Span::on_line(F, 4, 9, 14))
            .hint("make it a var")
            .expected("a var binding")
            .found("let total")
            .fix(Fix::machine("E107.use-var", "change `let total` to `var total`").edit(Span::on_line(F, 2, 5, 8), "var"))
            .with_source(s),
    });

    let s = "count = 0\nfor w in read_lines()\n    count += 1\nend\nprint(count)\n";
    v.push(Ref {
        name: "E109 never made",
        source: s,
        diag: Diag::new("E109", "`count` is assigned but never made")
            .at(Span::on_line(F, 1, 1, 6))
            .hint("make it with `var` (it changes later)")
            .fix(Fix::machine("E109.add-var", "add `var `").edit(Span::point(F, 1, 1), "var "))
            .with_source(s),
    });

    let s = "fn area(w, h)\n    return w * h\nprint(area(2, 3))\n";
    v.push(Ref {
        name: "E103 missing end",
        source: s,
        diag: Diag::new("E103", "`fn area` has no `end`")
            .at(Span::on_line(F, 1, 1, 14))
            .hint("the body stops where the indentation drops")
            .fix(Fix::machine("E103.insert-end", "insert `end` where the indentation drops").edit(Span::point(F, 3, 1), "end\n"))
            .with_source(s),
    });

    let s = "let total = 10\nprint(totl)\n";
    v.push(Ref {
        name: "E123 unknown name",
        source: s,
        diag: Diag::new("E123", "unknown name `totl`")
            .at(Span::on_line(F, 2, 7, 11))
            .hint("did you mean `total`?")
            .fix(Fix::machine("E123.did-you-mean", "use `total`").edit(Span::on_line(F, 2, 7, 11), "total"))
            .with_source(s),
    });

    let s = "let x = 3\nif x > 0\n  print(x)\nend\n";
    v.push(Ref {
        name: "E122 indentation",
        source: s,
        diag: Diag::new("E122", "block body must be indented 4 spaces, found 2")
            .at(Span::on_line(F, 3, 1, 3))
            .expected("4 spaces")
            .found("2 spaces")
            .fix(Fix::machine("E122.reindent", "indent the body by 4 spaces").edit(Span::on_line(F, 3, 1, 3), "    "))
            .with_source(s),
    });

    let s = "fn next(s: str) -> int\n    let n = parse_int(s)\n    return n + 1\nend\n";
    v.push(Ref {
        name: "T301 None not narrowed",
        source: s,
        diag: Diag::new("T301", "`n` may be None here")
            .at(Span::on_line(F, 3, 12, 13))
            .hint("check `n is None` first")
            .expected("int")
            .found("int | None")
            .fix(Fix::machine("T301.guard", "fail when `n` is None").edit(Span::point(F, 3, 5), "if n is None\n        fail(\"bad int\")\n    end\n    "))
            .with_source(s),
    });

    let s = "fn third(xs)\n    return xs[5]\nend\nprint(third([1, 2, 3]))\n";
    v.push(Ref {
        name: "R205 index",
        source: s,
        diag: Diag::new("R205", "index 5 is out of range for a list of length 3")
            .at(Span::on_line(F, 2, 15, 16))
            .expected("an index from -3 to 2")
            .found("5")
            .frame("fn third", Span::on_line(F, 2, 12, 17))
            .frame("<main>", Span::on_line(F, 4, 7, 23))
            .local("xs", "[1, 2, 3]")
            .with_source(s),
    });

    let s = "test \"sums\"\n    assert sum([1, 2]) == 4\nend\n";
    v.push(Ref {
        name: "R209 assert",
        source: s,
        diag: Diag::new("R209", "assert failed: sum([1, 2]) == 4")
            .at(Span::on_line(F, 2, 12, 28))
            .sides("3", "4")
            .with_source(s),
    });

    let s = "fn center(x: tensor[f32, (N)], m: tensor[f32, (N, 1)])\n    return x - m\nend\n";
    v.push(Ref {
        name: "X402 broadcast",
        source: s,
        diag: Diag::new("X402", "cannot broadcast (N) with (N, 1)")
            .at(Span::on_line(F, 2, 12, 17))
            .hint("make the ranks equal; NumPy would give (N, N) here")
            .shapes("(N)", "(N, 1)")
            .fix(Fix::maybe("X402.squeeze", "use `m[:, 0]`").edit(Span::on_line(F, 2, 16, 17), "m[:, 0]"))
            .with_source(s),
    });

    let s = "def double(x):\n    return x * 2\nend\n";
    v.push(Ref {
        name: "W511 def",
        source: s,
        diag: Diag::new("W511", "`def` is written `fn`")
            .at(Span::on_line(F, 1, 1, 4))
            .fix(Fix::machine("W511.fn", "write `fn double(x)`").edit(Span::on_line(F, 1, 1, 4), "fn").edit(Span::on_line(F, 1, 14, 15), ""))
            .with_source(s),
    });
    v
}

fn sources_of(refs: &[Ref]) -> Vec<SourceMap> {
    refs.iter().map(|r| SourceMap::single(F, r.source)).collect()
}

/// Compare with (or, under UPDATE_GOLDEN, write) `tests/diag/golden/NAME`.
fn golden(name: &str, got: &str) {
    let path = manifest().join("tests/diag/golden").join(name);
    if std::env::var("UPDATE_GOLDEN").is_ok() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden {} (run with UPDATE_GOLDEN=1)", path.display()));
    assert!(want == got, "golden {name} differs\n--- want\n{want}\n--- got\n{got}");
}

// ---------------------------------------------------------------------------------------------
// Every rendering of the reference set (also what the determinism test compares).

fn render_one_line(refs: &[Ref]) -> String {
    refs.iter().map(|r| r.diag.one_line() + "\n").collect()
}

fn render_pretty(refs: &[Ref], color: bool) -> String {
    refs.iter().zip(sources_of(refs)).map(|(r, s)| r.diag.render_pretty(&s, color) + "\n").collect()
}

fn render_json(refs: &[Ref], format: Format) -> String {
    refs.iter().zip(sources_of(refs)).map(|(r, s)| r.diag.to_json_format(format, &s) + "\n").collect()
}

/// A check over several files, one reference per file, given in reverse order on purpose.
fn sample_check(max: usize) -> (Check, SourceMap) {
    let mut sources = SourceMap::new();
    let mut diags = Vec::new();
    for (i, r) in references().into_iter().enumerate().rev() {
        let file = format!("src/f{i}.ptl");
        sources.add(file.clone(), r.source);
        diags.push(retarget(r.diag, &file));
    }
    (Check::with_max(10, diags, max), sources)
}

/// The same diagnostic in another file.
fn retarget(mut d: Diag, file: &str) -> Diag {
    let mv = |s: &mut Span| s.file = file.to_string();
    if let Some(a) = d.at.as_mut() {
        mv(a);
    }
    for f in d.fixes.iter_mut() {
        for e in f.edits.iter_mut() {
            mv(&mut e.at);
        }
    }
    for fr in d.stack.iter_mut() {
        mv(&mut fr.at);
    }
    d
}

fn sample_run() -> (Run, Run) {
    let r = references().into_iter().find(|r| r.diag.code == "R205").unwrap();
    let failed = Run { exit: 1, stdout: "start\n".into(), stdout_truncated: false, ms: 3, tier: "vm".into(), error: Some(r.diag) };
    let ok = Run { exit: 0, stdout: "6\n".into(), stdout_truncated: false, ms: 1, tier: "vm".into(), error: None };
    (failed, ok)
}

fn sample_test_events() -> Vec<TestEvent> {
    let r = references().into_iter().find(|r| r.diag.code == "R209").unwrap();
    vec![
        TestEvent::Start { files: 1, tests: 2 },
        TestEvent::Pass { test: "empty".into(), file: F.into(), ms: 0 },
        TestEvent::Fail { test: "sums".into(), file: F.into(), ms: 1, failure: r.diag, output: "".into() },
        TestEvent::Summary { passed: 1, failed: 1, skipped: 0, ms: 2, rerun: Some("potato test src/main.ptl --filter \"sums\" --json".into()) },
    ]
}

fn sample_fix_report() -> FixReport {
    let refs = references();
    FixReport {
        applied: vec![Applied { id: "E107.use-var".into(), at: Span::on_line(F, 2, 5, 8), sym: Some("fn tally".into()) }, Applied { id: "E109.add-var".into(), at: Span::point(F, 1, 1), sym: None }],
        skipped: vec![Skipped { id: "X402.squeeze".into(), reason: "level is machine; this fix is maybe".into() }],
        remaining: vec![refs[8].diag.clone()],
        diff: "--- a/src/main.ptl\n+++ b/src/main.ptl\n@@ -2 +2 @@\n-    let total = 0\n+    var total = 0\n".into(),
    }
}

fn sample_usage() -> Usage {
    Usage::new("unknown flag --jsn", "did you mean --json? run `potato check --help`")
}

/// Every JSON document the renderers make: (schema reference, JSON text).
fn all_documents() -> Vec<(&'static str, String)> {
    let refs = references();
    let mut docs = Vec::new();
    for (r, s) in refs.iter().zip(sources_of(&refs)) {
        docs.push(("ptl.diag-2.schema.json", r.diag.to_json()));
        docs.push(("ptl.diag-2.schema.json", r.diag.to_json_detailed(&s)));
    }
    for max in [20, 4] {
        let (c, s) = sample_check(max);
        docs.push(("ptl.check-2.schema.json", c.to_json(Format::Concise, &s)));
        docs.push(("ptl.check-2.schema.json", c.to_json(Format::Detailed, &s)));
    }
    docs.push(("ptl.check-2.schema.json", Check::new(1, vec![]).to_json(Format::Concise, &SourceMap::new())));
    let (failed, ok) = sample_run();
    let s = SourceMap::single(F, references()[6].source);
    docs.push(("ptl.run-2.schema.json", failed.to_json(Format::Concise, &s)));
    docs.push(("ptl.run-2.schema.json", failed.to_json(Format::Detailed, &s)));
    docs.push(("ptl.run-2.schema.json", ok.to_json(Format::Concise, &s)));
    docs.push(("ptl.run-2.schema.json#/$defs/stdout_event", Run::stdout_event("6\n")));
    let s = SourceMap::single(F, references()[7].source);
    for e in sample_test_events() {
        docs.push(("ptl.test-2.schema.json", e.to_json(Format::Concise, &s)));
        docs.push(("ptl.test-2.schema.json", e.to_json(Format::Detailed, &s)));
    }
    docs.push(("ptl.test-2.schema.json", TestEvent::Summary { passed: 3, failed: 0, skipped: 0, ms: 2, rerun: None }.to_json(Format::Concise, &s)));
    docs.push(("ptl.fix-2.schema.json", sample_fix_report().to_json()));
    docs.push(("ptl.usage-2.schema.json", sample_usage().to_json()));
    docs
}

/// Everything rendered, as one string (for byte-identity checks).
fn render_everything() -> String {
    let refs = references();
    let mut out = String::new();
    out += &render_one_line(&refs);
    out += &render_pretty(&refs, false);
    out += &render_pretty(&refs, true);
    out += &render_json(&refs, Format::Concise);
    out += &render_json(&refs, Format::Detailed);
    for max in [20, 4] {
        let (c, s) = sample_check(max);
        out += &c.to_text();
        out += &c.to_pretty(&s, false);
    }
    for (_, d) in all_documents() {
        out += &d;
        out.push('\n');
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Golden tests, one per renderer

#[test]
fn golden_one_line() {
    golden("one-line.txt", &render_one_line(&references()));
}

#[test]
fn golden_pretty() {
    golden("pretty.txt", &render_pretty(&references(), false));
    golden("pretty-color.txt", &render_pretty(&references(), true));
}

#[test]
fn golden_json_concise() {
    golden("concise.ndjson", &render_json(&references(), Format::Concise));
}

#[test]
fn golden_json_detailed() {
    golden("detailed.ndjson", &render_json(&references(), Format::Detailed));
}

#[test]
fn golden_check_envelope() {
    let (c, s) = sample_check(20);
    golden("check.txt", &c.to_text());
    golden("check.json", &(c.to_json(Format::Concise, &s) + "\n"));
    golden("check-pretty.txt", &c.to_pretty(&s, false));
    let (t, s) = sample_check(4);
    golden("check-truncated.txt", &t.to_text());
    golden("check-truncated.json", &(t.to_json(Format::Concise, &s) + "\n"));
    let clean = Check::new(1, vec![]);
    golden("check-clean.txt", &(clean.to_text() + &clean.to_pretty(&SourceMap::new(), false)));
    golden("check-clean.json", &(clean.to_json(Format::Concise, &SourceMap::new()) + "\n"));
}

#[test]
fn golden_other_envelopes() {
    let (failed, ok) = sample_run();
    let s = SourceMap::single(F, references()[6].source);
    golden("run.ndjson", &format!("{}\n{}\n{}\n", Run::stdout_event("start\n"), failed.to_json(Format::Concise, &s), ok.to_json(Format::Concise, &s)));
    let s = SourceMap::single(F, references()[7].source);
    golden("test.ndjson", &sample_test_events().iter().map(|e| e.to_json(Format::Concise, &s) + "\n").collect::<String>());
    golden("fix.json", &(sample_fix_report().to_json() + "\n"));
    let u = sample_usage();
    golden("usage.txt", &format!("{}\n{}\n", u.to_text(), u.to_json()));
}

// ---------------------------------------------------------------------------------------------
// Determinism

#[test]
fn output_is_byte_identical_on_repeated_runs() {
    let first = render_everything();
    for _ in 0..3 {
        assert_eq!(first, render_everything());
    }
    let other_thread = std::thread::spawn(render_everything).join().unwrap();
    assert_eq!(first, other_thread);
    // Input order does not matter: a check sorts.
    let (a, s) = sample_check(20);
    let mut diags = a.diags.clone();
    diags.reverse();
    diags.extend(a.diags.iter().cloned()); // duplicates are dropped
    let b = Check::with_max(10, diags, 20);
    assert_eq!(a.to_json(Format::Detailed, &s), b.to_json(Format::Detailed, &s));
}

#[test]
fn check_sorts_by_file_line_col_code() {
    let d = |f: &str, l, c, code: &str| Diag::new(code, "m").at(Span::on_line(f, l, c, c + 1));
    let c = Check::new(2, vec![d("b.ptl", 1, 1, "E100"), d("a.ptl", 2, 1, "E100"), d("a.ptl", 1, 5, "W500"), d("a.ptl", 1, 5, "E107"), d("a.ptl", 1, 2, "T300")]);
    let order: Vec<String> = c.diags.iter().map(|d| format!("{} {}", d.at.as_ref().unwrap().render(), d.code)).collect();
    assert_eq!(order, ["a.ptl:1:2-3 T300", "a.ptl:1:5-6 E107", "a.ptl:1:5-6 W500", "a.ptl:2:1-2 E100", "b.ptl:1:1-2 E100"]);
}

#[test]
fn truncation_keeps_errors_and_counts_everything() {
    let mut diags = Vec::new();
    for i in 1..=25 {
        diags.push(Diag::new("W500", format!("`x{i}` is never read")).at(Span::on_line(F, i, 1, 3)));
    }
    for i in 26..=30 {
        diags.push(Diag::new("E123", format!("unknown name `y{i}`")).at(Span::on_line(F, i, 1, 3)));
    }
    let c = Check::with_max(1, diags, 20);
    assert_eq!(c.diags.len(), 20);
    assert_eq!((c.counts.error, c.counts.warning), (5, 25));
    assert_eq!(c.diags.iter().filter(|d| d.code == "E123").count(), 5);
    assert_eq!(c.truncated.as_ref().unwrap().omitted, 10);
    assert!(c.diags.windows(2).all(|w| w[0].sort_key() <= w[1].sort_key()));
    assert!(!c.ok());
    assert_eq!(c.exit_code(), exit::FAILED);
}

// ---------------------------------------------------------------------------------------------
// Schemas

fn span_ok(s: &str) -> bool {
    Span::parse(s).map(|sp| sp.render() == s).unwrap_or(false)
}
fn code_ok(s: &str) -> bool {
    s.len() == 4 && "ERTXWAIP".contains(&s[..1]) && s[1..].bytes().all(|b| b.is_ascii_digit())
}
fn docs_ok(s: &str) -> bool {
    s.strip_prefix("potato explain ").map(code_ok).unwrap_or(false)
}

fn schemas() -> json::Schemas {
    json::Schemas::load(
        &manifest().join("../schemas"),
        vec![
            ("^(.+):([0-9]+):([0-9]+)-(?:([0-9]+):)?([0-9]+)$".to_string(), span_ok as fn(&str) -> bool),
            ("^[ERTXWAIP][0-9]{3}$".to_string(), code_ok),
            ("^potato explain [ERTXWAIP][0-9]{3}$".to_string(), docs_ok),
        ],
    )
}

#[test]
fn every_envelope_validates_against_its_schema() {
    let schemas = schemas();
    for name in ["ptl.diag-2.schema.json", "ptl.check-2.schema.json", "ptl.run-2.schema.json", "ptl.test-2.schema.json", "ptl.fix-2.schema.json", "ptl.usage-2.schema.json"] {
        assert!(schemas.names().contains(&name), "missing schemas/{name}");
    }
    let docs = all_documents();
    assert!(docs.len() >= 40);
    for (schema, text) in docs {
        assert!(!text.contains('\n'), "JSON must be one line: {text}");
        let doc = json::parse(&text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"));
        schemas.validate(schema, &doc).unwrap_or_else(|e| panic!("{schema}: {e}\n{text}"));
        if schema != "ptl.diag-2.schema.json" && !schema.contains('#') && schema != "ptl.test-2.schema.json" {
            let want = schema.trim_end_matches(".schema.json").replace("-2", "/2");
            assert_eq!(doc.get("schema").and_then(|s| s.as_str()), Some(want.as_str()));
        }
    }
}

#[test]
fn schema_checker_rejects_bad_documents() {
    let schemas = schemas();
    let bad = [
        ("ptl.diag-2.schema.json", r#"{"code":"E107","sev":"error","msg":"m"}"#),
        ("ptl.diag-2.schema.json", r#"{"code":"E107","sev":"fatal","msg":"m","fixes":[]}"#),
        ("ptl.diag-2.schema.json", r#"{"code":"E107","sev":"error","msg":"m","fixes":[],"at":"main.ptl:3"}"#),
        ("ptl.diag-2.schema.json", r#"{"code":"E107","sev":"error","msg":"m","fixes":[],"colour":1}"#),
        ("ptl.diag-2.schema.json", r#"{"code":"E107","sev":"error","msg":"m","fixes":[{"id":"x","app":"sure","title":"t","edits":[]}]}"#),
        ("ptl.check-2.schema.json", r#"{"schema":"ptl.check/2","ok":true,"files":1,"counts":{"error":0,"warning":0,"info":0},"diags":[]}"#),
        ("ptl.test-2.schema.json", r#"{"type":"pass","test":"t","file":"f","ms":-1}"#),
        ("ptl.usage-2.schema.json", r#"{"schema":"ptl.usage/1","msg":"m","hint":""}"#),
    ];
    for (schema, text) in bad {
        let doc = json::parse(text).unwrap();
        assert!(schemas.validate(schema, &doc).is_err(), "{schema} accepted {text}");
    }
}

// ---------------------------------------------------------------------------------------------
// Budgets and shapes of the one-line format

#[test]
fn one_line_output_is_short() {
    // The o200k budget (≤ 40 tokens each) is measured by scripts/diag-tokens.py on the golden
    // file; this is a cheap guard that runs everywhere.
    for r in references() {
        let line = r.diag.one_line();
        assert!(!line.contains('\n'), "{line}");
        assert!(line.chars().count() <= 150, "{} is {} chars: {line}", r.name, line.chars().count());
    }
}

#[test]
fn one_line_matches_the_design_example() {
    let d = Diag::new("E107", "`total` is a let, it cannot change")
        .at(Span::on_line(F, 12, 5, 10))
        .hint("make it a var")
        .fix(Fix::machine("E107.use-var", "change `let total` to `var total`").edit(Span::on_line(F, 11, 5, 8), "var"));
    assert_eq!(d.one_line(), "src/main.ptl:12:5-10 E107 `total` is a let, it cannot change; fix(machine) 11:5-8 => var");
    let no_fix = Diag::new("R201", "division by zero").at(Span::on_line(F, 3, 9, 14)).hint("check the divisor first");
    assert_eq!(no_fix.one_line(), "src/main.ptl:3:9-14 R201 division by zero; hint: check the divisor first");
    let other_file = Diag::new("E130", "bad import").at(Span::on_line(F, 1, 8, 12)).fix(Fix::maybe("E130.x", "t").edit(Span::point("src/util.ptl", 1, 1), ""));
    let long = Diag::new("T301", "`n` may be None here").fix(Fix::machine("T301.guard", "fail when `n` is None").edit(Span::point(F, 3, 5), "if n is None\n    fail(\"x\")\nend\n"));
    assert_eq!(long.one_line(), "T301 `n` may be None here; fix(machine): fail when `n` is None");
    let end = Diag::new("E103", "no end").fix(Fix::machine("E103.end", "add end").edit(Span::point(F, 3, 9), "\nend"));
    assert_eq!(end.one_line(), "E103 no end; fix(machine) src/main.ptl:3:9-9 => \"\\nend\"");
    assert_eq!(other_file.one_line(), "src/main.ptl:1:8-12 E130 bad import; fix(maybe) src/util.ptl:1:1-1 => \"\"");
}

// ---------------------------------------------------------------------------------------------
// Spans and fixes

#[test]
fn span_strings_round_trip() {
    let cases = [
        (Span::on_line("src/main.ptl", 12, 5, 10), "src/main.ptl:12:5-10"),
        (Span::new("src/main.ptl", 3, 1, 5, 4), "src/main.ptl:3:1-5:4"),
        (Span::point("a.ptl", 7, 1), "a.ptl:7:1-1"),
        (Span::on_line("C:/my-dir/x-y.ptl", 1, 2, 3), "C:/my-dir/x-y.ptl:1:2-3"),
    ];
    for (span, text) in cases {
        assert_eq!(span.render(), text);
        assert_eq!(Span::parse(text), Some(span.clone()));
        assert!(span_ok(text));
    }
    assert!(Span::point("a.ptl", 7, 1).is_point());
    assert_eq!(Span::on_line(F, 11, 5, 8).render_in(F), "11:5-8");
    assert_eq!(Span::parse_in("11:5-8", F), Some(Span::on_line(F, 11, 5, 8)));
    for bad in ["main.ptl:3", "main.ptl:3:5", ":3:1-2", "main.ptl:3:5-2", "main.ptl:x:1-2", "11:5-8", "f:1:1-2:"] {
        assert_eq!(Span::parse(bad), None, "{bad}");
    }
}

#[test]
fn reference_fixes_apply() {
    for r in references() {
        for f in &r.diag.fixes {
            let out = f.apply(F, r.source).unwrap_or_else(|e| panic!("{}: {e}", r.name));
            assert_ne!(out, r.source, "{}", r.name);
        }
    }
    let r = &references()[0];
    assert!(r.diag.fixes[0].apply(F, r.source).unwrap().contains("    var total = 0\n"));
    let r = &references()[2];
    assert_eq!(r.diag.fixes[0].apply(F, r.source).unwrap(), "fn area(w, h)\n    return w * h\nend\nprint(area(2, 3))\n");
}

#[test]
fn apply_edits_is_bottom_up_atomic_and_refuses_overlaps() {
    let src = "let a = 1\nlet b = 2\n";
    let e = |l, c, l2, c2, new: &str| Edit { at: Span::new(F, l, c, l2, c2), new: new.into() };
    // Several edits; positions refer to the original text.
    let out = apply_edits(src, F, &[e(2, 1, 2, 4, "var"), e(1, 1, 1, 4, "var"), e(1, 9, 1, 10, "10")]).unwrap();
    assert_eq!(out, "var a = 10\nvar b = 2\n");
    // Multi-line span, insertion at end of a line, append at end of file.
    assert_eq!(apply_edits(src, F, &[e(1, 9, 2, 10, "3")]).unwrap(), "let a = 3\n");
    assert_eq!(apply_edits(src, F, &[e(1, 10, 1, 10, " # one")]).unwrap(), "let a = 1 # one\nlet b = 2\n");
    assert_eq!(apply_edits(src, F, &[e(3, 1, 3, 1, "end\n")]).unwrap(), "let a = 1\nlet b = 2\nend\n");
    // Unicode columns count scalars.
    assert_eq!(apply_edits("let s = \"🥔\" + x\n", F, &[e(1, 15, 1, 16, "y")]).unwrap(), "let s = \"🥔\" + y\n");
    // Refusals.
    assert!(apply_edits(src, F, &[e(1, 1, 1, 5, "x"), e(1, 3, 1, 6, "y")]).is_err());
    assert!(apply_edits(src, F, &[e(1, 1, 1, 1, "x"), e(1, 1, 1, 1, "y")]).is_err());
    assert!(apply_edits(src, F, &[e(9, 1, 9, 2, "x")]).is_err());
    assert!(apply_edits(src, F, &[e(1, 1, 1, 40, "x")]).is_err());
    // Edits for other files are left out.
    let other = Edit { at: Span::on_line("other.ptl", 1, 1, 4), new: "zzz".into() };
    assert_eq!(apply_edits(src, F, &[other]).unwrap(), src);
}

#[test]
fn with_source_fills_src_and_enclosing_symbol() {
    let r = &references();
    assert_eq!(r[0].diag.sym.as_deref(), Some("fn tally"));
    assert_eq!(r[0].diag.src.as_deref(), Some("        total += x"));
    assert_eq!(r[1].diag.sym, None); // top-level code
    assert_eq!(r[7].diag.sym.as_deref(), Some("test \"sums\""));
    assert_eq!(r[9].diag.sym.as_deref(), Some("fn double")); // `def` reads as fn
    let after_end = "fn f()\n    return 1\nend\nprint(f())\n";
    assert_eq!(Diag::new("E123", "m").at(Span::on_line(F, 4, 1, 6)).with_source(after_end).sym, None);
}

#[test]
fn long_quotes_are_clipped() {
    let long = "x".repeat(500);
    let d = Diag::new("R209", "assert failed").sides(long.clone(), "1").src(long.clone()).local("big", long);
    assert_eq!(d.left.as_ref().unwrap().chars().count(), 200);
    assert!(d.left.as_ref().unwrap().ends_with('…'));
    assert_eq!(d.src.as_ref().unwrap().chars().count(), 200);
    assert_eq!(d.locals[0].1.chars().count(), 80);
}

#[test]
fn retain_parsing_fixes_drops_fixes_that_do_not_parse() {
    let src = "let x = 1\n";
    let mut d = Diag::new("E107", "m")
        .at(Span::on_line(F, 1, 1, 4))
        .fix(Fix::machine("good", "t").edit(Span::on_line(F, 1, 1, 4), "var"))
        .fix(Fix::machine("bad", "t").edit(Span::on_line(F, 1, 1, 4), "lett"))
        .fix(Fix::machine("other-file", "t").edit(Span::on_line("x.ptl", 1, 1, 4), "var"));
    d.retain_parsing_fixes(F, src, |s| s.starts_with("var ") || s.starts_with("let "));
    let ids: Vec<&str> = d.fixes.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["good"]);
}

// ---------------------------------------------------------------------------------------------
// Bridge from PotatoError

#[test]
fn potato_errors_convert_and_keep_only_parsing_fixes() {
    let cases = ["fn f()\n    say 1\n", "if 1 = 1\n    say 2\nend\n", "say lenght([1])\n", "let x = 1\nx = 2\n", "say \"open\n"];
    for src in cases {
        let Err(e) = potatolang::parse_program(src) else { continue };
        let d = e.to_diag(F, src);
        assert_eq!(d.code, e.code);
        assert_eq!(d.msg, e.message);
        assert!(d.at.is_some() || e.line == 0);
        for f in &d.fixes {
            let fixed = f.apply(F, src).unwrap();
            assert!(potatolang::parse_program(&fixed).is_ok(), "published fix does not parse: {fixed:?}");
        }
        let doc = json::parse(&d.to_json()).unwrap();
        schemas().validate("ptl.diag-2.schema.json", &doc).unwrap();
    }
}

// ---------------------------------------------------------------------------------------------
// Exit codes

#[test]
fn exit_codes() {
    let d = |c: &str| Diag::new(c, "m");
    assert_eq!(exit_code_for(&[]), 0);
    assert_eq!(exit_code_for(&[d("W500"), d("P801")]), 0);
    assert_eq!(exit_code_for(&[d("W500"), d("E107")]), 1);
    assert_eq!(exit_code_for(&[d("R205")]), 1);
    assert_eq!(exit_code_for(&[d("E107"), d("A603")]), 3);
    assert_eq!(exit_code_for(&[d("A603"), d("I700")]), 4);
    assert_eq!(exit_code_for(&[d("I701"), d("I799"), d("E100")]), 70);
    assert_eq!(exit_code_for(&[d("I703")]), 1);
    // Sandbox: a denied capability is an ordinary fault; budget faults are limits.
    assert_eq!(exit_code_for(&[d("R222")]), 1);
    for code in ["R223", "R224", "R225", "R226"] {
        assert_eq!(exit_code_for(&[d(code)]), 4, "{code}");
    }
    assert_eq!(sample_usage().exit_code(), 2);
    assert_eq!((exit::OK, exit::FAILED, exit::USAGE, exit::EDIT_REJECTED, exit::LIMIT, exit::INTERNAL), (0, 1, 2, 3, 4, 70));
    assert_eq!(TestEvent::exit_code(0), 0);
    assert_eq!(TestEvent::exit_code(2), 1);
    assert_eq!(sample_fix_report().exit_code(), 1);
    let (failed, ok) = sample_run();
    assert!(!failed.ok() && ok.ok());
}

// ---------------------------------------------------------------------------------------------
// The registry

/// Every code §3.4 of DESIGN-YUKON lists, plus later additions: R220-R221 (threads, §6 W-THREAD),
/// R222-R226 (sandbox capability and budget faults) and P910-P913 (C ABI / FFI, W-FFI).
fn design_codes() -> Vec<String> {
    let mut v = Vec::new();
    let mut range = |p: &str, a: u32, b: u32| (a..=b).for_each(|n| v.push(format!("{p}{n}")));
    range("E", 100, 130);
    range("R", 200, 226);
    range("T", 300, 310);
    range("X", 400, 409);
    range("W", 500, 505);
    range("W", 507, 507);
    range("W", 510, 522);
    range("W", 550, 552);
    range("A", 600, 606);
    range("I", 700, 703);
    range("I", 799, 799);
    range("P", 800, 805);
    range("P", 900, 903);
    range("P", 910, 913);
    v
}

#[test]
fn registry_has_every_code_of_the_design() {
    let all = registry::all();
    let have: Vec<&str> = all.iter().map(|c| c.code.as_str()).collect();
    for code in design_codes() {
        assert!(have.contains(&code.as_str()), "codes.toml is missing {code}");
    }
    assert_eq!(all.len(), design_codes().len(), "codes.toml has codes the design does not list");
    for c in all {
        assert_eq!(c.sev, potatolang::error::Severity::of_code(&c.code).as_str(), "{}", c.code);
        assert!(!c.title.is_empty() && !c.summary.is_empty(), "{}", c.code);
        assert!(["active", "retired", "reserved"].contains(&c.status.as_str()), "{}", c.code);
        assert!(c.fix_kinds.iter().all(|k| ["machine", "maybe", "placeholder"].contains(&k.as_str())), "{}", c.code);
    }
    assert_eq!(registry::lookup("E117").unwrap().status, "retired");
    assert_eq!(registry::lookup("E125").unwrap().status, "reserved");
    // Phase-1 codes keep their numbers.
    for (code, _) in potatolang::error::codes::ALL {
        assert!(registry::lookup(code).is_some(), "{code}");
    }
    // Every reference diagnostic uses a registered, active code.
    for r in references() {
        assert_eq!(registry::lookup(&r.diag.code).map(|c| c.status.as_str()), Some("active"), "{}", r.diag.code);
    }
}

#[test]
fn registry_parser_reads_the_toml_subset() {
    let text = "# c\n[E999]\nsev = \"error\"\ntitle = \"a \\\"b\\\"\" # note\nsummary = \"s\"\nwhy = \"\"\"\nline 1\nline 2\"\"\"\nfix_kinds = [\"machine\", \"maybe\"]\nrelated = []\n";
    let v = registry::parse(text).unwrap();
    assert_eq!(v[0].title, "a \"b\"");
    assert_eq!(v[0].why, "line 1\nline 2");
    assert_eq!(v[0].fix_kinds, ["machine", "maybe"]);
    assert!(registry::parse("[E1]\n[E1]\n").is_err());
    assert!(registry::parse("[E1]\ncolour = \"x\"\n").is_err());
    assert!(registry::parse("sev = \"error\"\n").is_err());
}
