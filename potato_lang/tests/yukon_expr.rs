//! Work package F3: the Yukon lexer and expression parser.
//!
//! - `golden`: hand-written snippets in `tests/yukon_expr/golden.txt` with their AST dump and
//!   diagnostics. `BLESS=1 cargo test --test yukon_expr golden` rewrites the expected lines.
//! - `cpython_cross_check`: 10k generated expressions whose expected tree is CPython's own `ast`
//!   (`scripts/gen-expr-cases.py`).
//! - `fuzz_no_panic`: 100k random token streams.
//! - `throughput`: lex + parse ≥ 1 M lines/s (release builds only).

use potatolang::error::diag::Span;
use potatolang::yukon::ast::{Expr, ExprKind, FPart, FSpec};
use potatolang::yukon::lexer::{lex, Tok};
use potatolang::yukon::{parse_expr, parse_expr_lines};
use std::fs;
use std::path::PathBuf;

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("yukon_expr").join(name)
}

/// The expected output of one snippet: `= DUMP` when it parsed, then one `! ...` per diagnostic.
fn render(src: &str) -> Vec<String> {
    let (e, diags) = parse_expr(src, "e.ptl");
    let mut out = Vec::new();
    if let Some(e) = e {
        out.push(format!("= {}", e.dump()));
    }
    for d in &diags {
        out.push(format!("! {}", d.one_line()));
    }
    out
}

#[test]
fn golden() {
    let path = data("golden.txt");
    let text = fs::read_to_string(&path).expect("golden.txt");
    let bless = std::env::var("BLESS").is_ok();
    let mut out = String::new();
    let mut failures = Vec::new();
    let mut cases = 0;
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if !l.starts_with(">>> ") {
            if !(l.starts_with("= ") || l.starts_with("! ")) {
                out.push_str(l);
                out.push('\n');
            }
            i += 1;
            continue;
        }
        let mut src = l[4..].to_string();
        out.push_str(l);
        out.push('\n');
        i += 1;
        while i < lines.len() && (lines[i].starts_with("... ") || lines[i] == "...") {
            src.push('\n');
            src.push_str(lines[i].get(4..).unwrap_or(""));
            out.push_str(lines[i]);
            out.push('\n');
            i += 1;
        }
        let mut expected = Vec::new();
        while i < lines.len() && (lines[i].starts_with("= ") || lines[i].starts_with("! ")) {
            expected.push(lines[i].to_string());
            i += 1;
        }
        let got = render(&src);
        for g in &got {
            out.push_str(g);
            out.push('\n');
        }
        cases += 1;
        if got != expected {
            failures.push(format!("{}\n  expected: {:?}\n  got:      {:?}", src, expected, got));
        }
    }
    if bless {
        fs::write(&path, out).unwrap();
        return;
    }
    assert!(cases >= 400, "only {} golden cases", cases);
    assert!(failures.is_empty(), "{} of {} golden cases differ:\n{}", failures.len(), cases, failures.join("\n"));
}

#[test]
fn cpython_cross_check() {
    let text = fs::read_to_string(data("cpython.txt")).expect("cpython.txt");
    let mut n = 0;
    let mut failures = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let (src, want) = line.split_once('\t').expect("SOURCE<TAB>DUMP");
        n += 1;
        let (e, diags) = parse_expr(src, "e.ptl");
        let got = match e {
            Some(e) => e.dump(),
            None => format!("<no parse: {}>", diags.iter().map(|d| d.one_line()).collect::<Vec<_>>().join(" | ")),
        };
        if got != want && failures.len() < 20 {
            failures.push(format!("{}\n  cpython: {}\n  ptl:     {}", src, want, got));
        }
    }
    assert!(n >= 10_000, "only {} cases", n);
    assert!(failures.is_empty(), "differences from CPython:\n{}", failures.join("\n"));
}

/// xorshift64*: deterministic, no dependencies.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const PIECES: &[&str] = &[
    "x", "y", "end", "type", "lambda", "for", "in", "if", "else", "not", "and", "or", "is", "None", "True", "fn", "let", "0", "1_0", "0x", "0b2",
    "1e", "1e5", ".5", "5.", "9223372036854775808", "99999999999999999999", "1__0", "\"", "'", "\"\"\"", "f\"", "f'{", "{", "}", "(", ")", "[",
    "]", ",", ":", "::", ".", "...", "+", "-", "*", "**", "/", "//", "%", "@", "&", "|", "^", "~", "<<", ">>", "<", "<=", "==", "!=", "===",
    "!==", "!", "&&", "||", "=", ":=", "->", ";", "?", "\\", "\n", "\t", "    ", "#c", "\"a{b}\"", "f\"{x:>{w}}\"", "f\"{x!r}\"", "f\"{x=}\"",
    "f\"{\"", "f\"}\"", "\"\\q\"", "\"\\x4\"", "\"\\u12\"", "r\"\\d\"", "b\"x\"", "é", "“", "\u{0}", "\r", "f\"{x:%}\"", "f\"{'a'}\"",
];

#[test]
fn fuzz_no_panic() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut buf = String::new();
    for case in 0..100_000 {
        buf.clear();
        let n = 1 + rng.below(24);
        for _ in 0..n {
            buf.push_str(PIECES[rng.below(PIECES.len())]);
            if rng.below(3) == 0 {
                buf.push(' ');
            }
        }
        let src = buf.clone();
        let r = std::panic::catch_unwind(|| {
            let (e, diags) = parse_expr(&src, "f.ptl");
            // Every span must be well formed and inside the text; every fix must apply.
            for d in &diags {
                let at = d.at.as_ref().expect("a diagnostic without a place");
                assert!(at.line >= 1 && at.col >= 1, "bad span {:?}", at);
                assert!(Span::parse(&at.render()).as_ref() == Some(at));
                for f in &d.fixes {
                    let fixed = f.apply("f.ptl", &src).expect("a fix that does not apply");
                    // A machine fix removes its own problem (other problems may stay).
                    if f.app.as_str() == "machine" {
                        let (_, after) = parse_expr(&fixed, "f.ptl");
                        let count = |ds: &[potatolang::error::Diag]| ds.iter().filter(|x| x.code == d.code).count();
                        assert!(count(&after) < count(&diags), "fix {} on {:?} gives {:?}: {:?}", f.id, src, fixed, after.iter().map(|x| x.one_line()).collect::<Vec<_>>());
                    }
                }
            }
            if e.is_some() {
                assert!(diags.iter().all(|d| !d.is_error()));
            }
            let _ = parse_expr_lines(&src, "f.ptl");
        });
        assert!(r.is_ok(), "case {} panicked on {:?}", case, src);
    }
}

#[test]
fn deep_nesting_is_an_error_not_a_crash() {
    for src in ["(".repeat(5000) + "1" + &")".repeat(5000), "-".repeat(100_000) + "1", "not ".repeat(50_000) + "x", "2 ** ".repeat(20_000) + "2", "[".repeat(3000)] {
        let (e, diags) = parse_expr(&src, "deep.ptl");
        assert!(e.is_none());
        assert!(diags.iter().any(|d| d.code == "E100"), "{:?}", diags.iter().map(|d| d.one_line()).collect::<Vec<_>>());
    }
    // Reasonable nesting still parses.
    let ok = "(".repeat(40) + "1" + &")".repeat(40);
    assert!(parse_expr(&ok, "ok.ptl").0.is_some());
}

/// Long, dense lines (≈ 15–25 tokens each): reported, not gated.
const DENSE: &[&str] = &[
    "sorted(stats, key=lambda s: (-s.count, s.word))[:k]",
    "[Stat(w, c) for w, c in counts.items()]",
    "print(f\"{s.word:<10} {s.count:>4}\")",
    "n // 2 if n % 2 == 0 else 3 * n + 1",
    "relu(x @ p.w1 + p.b1) @ p.w2 + p.b2",
    "{k: v for k, v in pairs if v is not None}",
    "x[0:32, :].sum(axis=0, keepdims=True)",
    "1 <= i < len(grid) and grid[i][j] == \"#\"",
];

/// Lines per second for `src` (`lines` lines): best of 10 runs.
fn rate(src: &str, lines: usize) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..10 {
        let t = std::time::Instant::now();
        let r = parse_expr_lines(src, "big.ptl");
        best = best.min(t.elapsed().as_secs_f64());
        std::hint::black_box(r);
    }
    lines as f64 / best
}

/// §4.7 "parse + check throughput ≥ 1 M lines/s", for this WP's part (lex + parse of
/// expressions). Input: the expression part of every line of the spec's code blocks
/// (`realistic.txt`), repeated to a 20k-line file (the `compile_big` size).
#[test]
fn throughput() {
    let text = fs::read_to_string(data("realistic.txt")).unwrap();
    let real: Vec<&str> = text.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).collect();
    let lines = 20_000;
    let mut src = String::new();
    for i in 0..lines {
        src.push_str(real[i % real.len()]);
        src.push('\n');
    }
    let (exprs, diags) = parse_expr_lines(&src, "big.ptl");
    assert!(diags.is_empty(), "{:?}", diags.iter().take(3).map(|d| d.one_line()).collect::<Vec<_>>());
    assert_eq!(exprs.len(), lines);
    let real_rate = rate(&src, lines);
    let mut dense = String::new();
    for i in 0..lines {
        dense.push_str(DENSE[i % DENSE.len()]);
        dense.push('\n');
    }
    let dense_rate = rate(&dense, lines);
    eprintln!("yukon lex + parse: {:.2} M lines/s on spec lines, {:.2} M lines/s on dense lines", real_rate / 1e6, dense_rate / 1e6);
    // A floor that holds on a busy shared VPS and still catches a quadratic slip. The 1 M lines/s
    // gate is `throughput_gate` (run it on a quiet machine).
    if !cfg!(debug_assertions) {
        assert!(real_rate >= 1e5, "only {:.0} lines/s", real_rate);
    }
}

/// The §4.7 gate itself. Timing on a shared, loaded machine is noise, so it is opt-in:
/// `cargo test --release --test yukon_expr -- --ignored throughput_gate`.
#[test]
#[ignore]
fn throughput_gate() {
    let text = fs::read_to_string(data("realistic.txt")).unwrap();
    let real: Vec<&str> = text.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).collect();
    let src: String = (0..20_000).map(|i| format!("{}\n", real[i % real.len()])).collect();
    let r = rate(&src, 20_000);
    eprintln!("yukon lex + parse: {:.2} M lines/s", r / 1e6);
    assert!(r >= 1e6, "only {:.0} lines/s", r);
}

#[test]
fn lexer_basics() {
    let l = lex("x = 1_000 + 0xff\n\n  # c\ny(\n 2,\n end=\"\")\n", "l.ptl");
    let toks: Vec<&Tok> = l.tokens.iter().map(|t| &t.tok).collect();
    assert!(l.diags.is_empty());
    // One Newline per logical line; `end` inside brackets is a name.
    assert_eq!(toks.iter().filter(|t| matches!(t, Tok::Newline)).count(), 2);
    assert!(toks.contains(&&Tok::Int(1000)) && toks.contains(&&Tok::Int(255)));
    assert!(toks.contains(&&Tok::Name("end".into())));
    assert!(l.tokens.iter().filter(|t| t.line_start).count() == 2);
    // Tabs in indentation are recorded for E122.
    assert_eq!(lex("x\n\ty\n", "t.ptl").tab_indent_lines, vec![2]);
    // Columns count Unicode scalars.
    let u = lex("\"é\" + y", "u.ptl");
    assert_eq!(u.tokens[2].pos.col, 7);
}

#[test]
fn fstring_structure() {
    let (e, d) = parse_expr("f\"{x:>{w}.2f} {y!r} {z=}\"", "f.ptl");
    assert!(d.is_empty(), "{:?}", d);
    let ExprKind::FStr { parts, .. } = e.unwrap().kind else { panic!() };
    let fields: Vec<_> = parts.iter().filter_map(|p| if let FPart::Field(f) = p { Some(f) } else { None }).collect();
    assert_eq!(fields.len(), 3);
    assert!(matches!(&fields[0].spec, Some(FSpec::Dynamic(_))));
    assert_eq!(fields[1].conv, Some('r'));
    assert_eq!(fields[2].debug.as_deref(), Some("z="));
    // Spans of the inner expression point into the file.
    let Expr { pos, .. } = &fields[1].expr;
    assert_eq!((pos.line, pos.col, pos.end_col), (1, 16, 17));
}

#[test]
fn every_published_fix_parses() {
    // The §3.3 invariant for this WP's fixes: applying a machine fix clears its own code and
    // the result parses.
    for src in ["a && b", "a || b", "!a", "a === b", "a !== b", "\"\\d\"", "f(1, 2", "[1, 2", "\"abc", "1__000", "f\"{x}}\"", "“hello”", "‘a’ + b", "f(", "{\"a\": [1, (2,", "f\"{x:>{w}\"", "f\"{x\""] {
        let (_, diags) = parse_expr(src, "x.ptl");
        let fixable: Vec<_> = diags.iter().filter(|d| d.fixes.iter().any(|f| f.app.as_str() == "machine")).collect();
        assert!(!fixable.is_empty(), "no machine fix for {:?}: {:?}", src, diags.iter().map(|d| d.one_line()).collect::<Vec<_>>());
        for d in fixable {
            let fix = d.fixes.iter().find(|f| f.app.as_str() == "machine").unwrap();
            let fixed = fix.apply("x.ptl", src).unwrap();
            let (e, after) = parse_expr(&fixed, "x.ptl");
            assert!(e.is_some(), "{:?} -> {:?} still fails: {:?}", src, fixed, after.iter().map(|d| d.one_line()).collect::<Vec<_>>());
            assert!(!after.iter().any(|a| a.code == d.code), "{:?} -> {:?} keeps {}", src, fixed, d.code);
        }
    }
}
