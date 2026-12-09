//! F4 acceptance: statement/type trees, independent-error recovery, reparsing fixes and the
//! TS §2.3 mutation experiment on Yukon grammar (one-line indentation and end slips).
use potatolang::error::diag::App;
use potatolang::yukon::ast::*;
use potatolang::yukon::parse_program;

fn clean(src: &str) -> Program {
    let (p, ds) = parse_program(src, "s.ptl");
    assert!(ds.iter().all(|d| !d.is_error()), "{src}\n{ds:#?}");
    p
}

#[test]
fn statement_trees() {
    let cases = [
        ("let a, b = 1, 2", "(program (let (tuple a b) (tuple 1 2)))"),
        ("var (lo, hi) = 0, n", "(program (var (tuple lo hi) (tuple 0 n)))"),
        ("a, b = b, a", "(program (= (tuple a b) (tuple b a)))"),
        ("p.x = 2.0", "(program (= (. p x) 2.0))"),
        ("xs[1:3] = ys", "(program (= (idx xs (slice 1 3 _)) ys))"),
        ("del d[k], xs[i]", "(program (del (tuple (idx d k) (idx xs i))))"),
        ("import util\nfail(\"bad\")\ndraw potato", "(program (import util) (fail \"bad\") (draw potato))"),
        ("assert x == 2, \"wrong\"", "(program (assert (cmp x == 2) \"wrong\"))"),
        ("test \"small\"\n    assert True\nend", "(program (test \"small\" (block (assert True))))"),
        ("fn f()\n    return\nend", "(program (fn f () (block (return))))"),
        ("while True\n    break\n    continue\n    pass\nend", "(program (while True (block (break) (continue) (pass))))"),
        ("for i, x in enumerate(xs)\n    print(i, x, end=\"\")\nend", "(program (for (tuple i x) (call enumerate xs) (block (expr (call print i x (kw end \"\"))))))"),
        ("if a\n    f()\nelif b\n    g()\nelse\n    h()\nend", "(program (if (arm a (block (expr (call f)))) (arm b (block (expr (call g)))) (else (block (expr (call h))))))"),
    ];
    for (src, expected) in cases { assert_eq!(clean(src).dump(), expected, "{src}"); }
    for op in ["+=", "-=", "*=", "/=", "//=", "%=", "**=", "&=", "|=", "^=", "<<=", ">>=", "@="] {
        assert_eq!(clean(&format!("xs[i] {op} 2")).dump(), format!("(program ({op} (idx xs i) 2))"));
    }
}

#[test]
fn type_trees_and_defaults() {
    let cases = [
        ("int", "int"), ("None", "None"), ("int | None", "(| int None)"),
        ("list[dict[str, tuple[int, float]]]", "(list (dict str (tuple int float)))"),
        ("fn(int, str) -> bool", "(fn (int str) bool)"),
        ("fn() -> list[int] | None", "(fn () (| (list int) None))"),
        ("tensor", "(tensor)"), ("tensor[f32]", "(tensor f32)"),
        ("tensor[f32, (B, 784)]", "(tensor f32 (shape B 784))"),
        ("tensor[f64, (..., _, H)]", "(tensor f64 (shape ... _ H))"),
        ("tensor[i64, (H)]", "(tensor i64 (shape H))"),
        ("tensor[bool, ()]", "(tensor bool (shape))"),
        ("(int | None)", "(| int None)"),
    ];
    for (ty, expected) in cases {
        let p = clean(&format!("let x: {ty} = None"));
        let StmtKind::Bind { annotation: Some(ty), .. } = &p.body[0].kind else { panic!() };
        assert_eq!(ty.dump(), expected);
    }
    assert_eq!(clean("type Cfg(lr: float = 0.1, steps: int = 100,)").dump(),
        "(program (type Cfg ((lr (: float) (= 0.1)) (steps (: int) (= 100)))))");
    assert_eq!(clean("fn area(var xs: list[int], h: float = 1.0) -> float\n    return h\nend").dump(),
        "(program (fn area ((var xs (: (list int))) (h (: float) (= 1.0))) (: float) (block (return h))))");
}

#[test]
fn multiline_comments_unicode_and_eof() {
    let src = "# header\r\ntype P(\r\n x: int,\r\n y: str = \"ä\",\r\n)\r\nfn f(\r\n    var xs: list[int],\r\n) -> tuple[int, str]\r\n    # comment\r\n    let α = [\r\n1,\r\n 2,\r\n]\r\n    return α[0], \"ä\"\r\nend";
    let p = clean(src);
    assert_eq!(p.body.len(), 2);
    let StmtKind::Fn { body, .. } = &p.body[1].kind else { panic!() };
    let StmtKind::Bind { target: Target::Name(n, pos), .. } = &body[0].kind else { panic!() };
    assert_eq!(n, "α");
    assert_eq!((pos.line, pos.col, pos.end_col), (10, 9, 10));
    clean(""); clean("# comment");
}

fn one_block_error(src: &str) {
    let (_, ds) = parse_program(src, "s.ptl");
    let errors: Vec<_> = ds.iter().filter(|d| d.is_error()).collect();
    assert_eq!(errors.len(), 1, "{src}\n{ds:#?}");
    let d = errors[0];
    assert!(matches!(d.code.as_str(), "E103" | "E104" | "E122"), "{ds:#?}");
    assert!(!d.fixes.is_empty(), "missing fix: {src}\n{ds:#?}");
    assert!(d.fixes.iter().any(|fix| {
        assert_eq!(fix.app, App::Machine);
        let fixed = fix.apply("s.ptl", src).unwrap();
        let (_, after) = parse_program(&fixed, "s.ptl");
        after.iter().all(|d| !d.is_error())
    }), "no clean fix: {src}\n{ds:#?}");
}

#[test]
fn missing_extra_and_misaligned_end_corpus() {
    for src in [
        "if True\n    f()", "if True\n    f()\n", "if True\n    f()\ng()",
        "if True\n    f()\nif False\n    g()\nend",
        "fn f()\n    if True\n        return 1\nend",
        "fn f()\n    if True\n        return 1\n    return 2\nend",
        "if True\n    while True\n        f()\nelse\n    g()\nend",
        "if True\n    f()\nelif False\n    g()\nelse\n    h()",
        "end", "end\n", "f()\nend", "f()\nend\ng()",
        "if True\n    f()\nend\nend", "fn f()\n    return 1\nend\nend",
        "if True\n    f()\n    end", "if True\n  f()\nend",
        "fn f()\n    if True\n        f()\nend\nend",
        "if True\n\tf()\nend", "\t# comment\nf()", "  # comment\nf()",
    ] {
        if src == "  # comment\nf()" { clean(src); } else { one_block_error(src); }
    }
    // Delete each closer from a nested program: always one root cause, including at EOF.
    let base = "fn f()\n    for x in xs\n        if True\n            g()\n        end\n    end\nend\nh()\n";
    for (i, line) in base.lines().enumerate() {
        if line.trim() != "end" { continue; }
        let mutated = base.lines().enumerate().filter(|(j, _)| *j != i).map(|(_, l)| l).collect::<Vec<_>>().join("\n");
        one_block_error(&mutated);
    }
}

#[test]
fn independent_errors_and_header_recovery() {
    let src = "let a =\nlet b =\nfn bad(x:)\n    return 1\nend\nlet c =\nlet valid = 9";
    let (p, ds) = parse_program(src, "s.ptl");
    let errors: Vec<_> = ds.iter().filter(|d| d.is_error()).collect();
    assert_eq!(errors.len(), 4, "{ds:#?}");
    assert_eq!(errors.iter().map(|d| d.at.as_ref().unwrap().line).collect::<Vec<_>>(), [1, 2, 3, 6]);
    assert!(matches!(&p.body.last().unwrap().kind, StmtKind::Bind { target: Target::Name(n, _), .. } if n == "valid"));
    assert_eq!(errors[2].sym.as_deref(), Some("fn bad"));
    let (_, ds) = parse_program("fn f(x, x)\n    return x\nend\ntype P(x: int, x: int)", "s.ptl");
    assert_eq!(ds.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["E129", "E129"]);
}

#[test]
fn invalid_targets_and_one_line_blocks() {
    for src in ["1 = 2", "f() = 2", "a, b += 1", "del 2", "del x", "if True f()\nend", "if True: f()\nend", "fn f() = 1"] {
        let (_, ds) = parse_program(src, "s.ptl");
        assert!(ds.iter().any(|d| d.is_error()), "accepted: {src}");
    }
    let (_, ds) = parse_program("fn f()\n    fn g()\n        return 1\n    end\n    return 2\nend", "s.ptl");
    assert_eq!(ds.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["E126"]);
}

#[test]
fn ts23_one_line_slips_have_zero_silent_changes() {
    let mut mutations = 0;
    let mut same = 0;
    let mut loud = 0;
    let mut silent = Vec::new();
    for n in 0..12 {
        let mut base = format!("fn f{n}(xs: list[int]) -> int\n    var total = {n}\n    for i, x in enumerate(xs)\n        if x > 0\n            total += x\n        elif x == 0\n            continue\n        else\n            total -= x\n        end\n    end\n    while total < 0\n        total += 1\n    end\n    return total\nend\nprint(f{n}([1, 2]))\n");
        // Vary topology and statement forms, not only identifier names and constants.
        match n % 4 {
            1 => base = format!("type Point(x: float, y: float = 0.0)\nvar p = Point(1.0)\np.y += 2.0\n{base}"),
            2 => {
                base = base.replace("for i, x in enumerate(xs)", "while total < 100");
                base.push_str(&format!("test \"f{n}\"\n    let a, b = 1, 2\n    if a < b\n        assert True, \"ordered\"\n    else\n        fail(\"unexpected\")\n    end\nend\n"));
            }
            3 => base.push_str("fn other(x: int | None = None)\n    if x is None\n        return\n    end\n    for y in range(x)\n        while y > 0\n            break\n        end\n    end\n    return x\nend\n"),
            _ => {}
        }
        let expected = clean(&base).dump();
        let lines: Vec<_> = base.lines().map(str::to_string).collect();
        let mut check = |changed: Vec<String>| {
            mutations += 1;
            let src = changed.join("\n");
            let (p, ds) = parse_program(&src, "s.ptl");
            if ds.iter().any(|d| d.is_error()) { loud += 1; }
            else if p.dump() == expected { same += 1; }
            else { silent.push(src); }
        };
        for i in 0..lines.len() {
            // Shift one line by one level in either direction, including headers/arms/closers.
            let mut changed = lines.clone(); changed[i] = format!("    {}", changed[i]); check(changed);
            if lines[i].starts_with("    ") {
                let mut changed = lines.clone(); changed[i] = changed[i][4..].to_string(); check(changed);
            }
            if lines[i].trim() == "end" {
                let mut changed = lines.clone(); changed.remove(i); check(changed);
                let mut changed = lines.clone(); changed.insert(i, lines[i].clone()); check(changed);
                if i > 0 { let mut changed = lines.clone(); changed.swap(i, i - 1); check(changed); }
                if i + 1 < lines.len() { let mut changed = lines.clone(); changed.swap(i, i + 1); check(changed); }
            }
        }
    }
    assert!(mutations >= 500, "only {mutations} slips");
    assert!(silent.is_empty(), "{} silent changes of {mutations}:\n{}", silent.len(), silent.join("\n---\n"));
    eprintln!("TS §2.3: {mutations} slips, {same} same meaning, {loud} loud errors, 0 silent changes");
}

#[test]
fn deeply_nested_input_is_bounded() {
    let mut src = String::new();
    for n in 0..250 { src.push_str(&format!("{}if True\n", "    ".repeat(n))); }
    for n in (0..250).rev() { src.push_str(&format!("{}end\n", "    ".repeat(n))); }
    let (_, ds) = parse_program(&src, "s.ptl");
    assert_eq!(ds.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["E100"]);
    let src = format!("let x: {}int{} = None", "list[".repeat(250), "]".repeat(250));
    let (_, ds) = parse_program(&src, "s.ptl");
    assert!(ds.iter().any(|d| d.code == "E100"));
}

#[test]
fn every_nested_extra_end_is_one_repair() {
    let base = "fn f()\n    for x in xs\n        if True\n            g()\n        end\n        h()\n    end\n    return 1\nend\nprint(f())\n";
    let lines: Vec<_> = base.lines().collect();
    for i in 1..lines.len() {
        let indent = lines[i].chars().take_while(|c| *c == ' ').count();
        let mut changed: Vec<_> = lines.iter().map(|s| s.to_string()).collect();
        changed.insert(i, format!("{}end", " ".repeat(indent)));
        one_block_error(&changed.join("\n"));
    }
}

#[test]
fn f1_spec_examples_parse() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/spec");
    let mut count = 0;
    for entry in std::fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("ptl") { continue; }
        let src = std::fs::read_to_string(&path).unwrap();
        clean(&src);
        count += 1;
    }
    assert!(count >= 10);
}

#[test]
fn statement_spans_end_at_tokens() {
    let p = clean("let α = 1 # comment\nfn f()\n    return 1\nend\n");
    assert_eq!(p.body[0].pos, Pos::new(1, 1, 1, 10));
    assert_eq!(p.body[1].pos, Pos::new(2, 1, 4, 4));
}

#[test]
fn malformed_closers_and_branches_preserve_later_statements() {
    for src in [
        "fn f()\n    return 1\nend garbage\nlet valid = 9",
        "if True\n    f()\nelif\n    g()\nelse\n    h()\nend\nlet valid = 9",
        "if True\n    f()\nelif False garbage\n    g()\nend\nlet valid = 9",
        "if True\n    f()\nelse garbage\n    g()\nend\nlet valid = 9",
    ] {
        let (p, ds) = parse_program(src, "s.ptl");
        assert_eq!(ds.iter().filter(|d| d.is_error()).count(), 1, "{src}\n{ds:#?}");
        assert!(matches!(&p.body.last().unwrap().kind, StmtKind::Bind { target: Target::Name(n, _), .. } if n == "valid"));
    }
}

#[test]
fn tabs_in_continuations_are_indent_but_string_tabs_are_data() {
    one_block_error("print(\n\tx\n)");
    clean("let s = \"\"\"a\n\tb\n\"\"\"");
    clean("let s = f\"\"\"a\n\tb {x}\n\"\"\"");
    clean("print(\"a\tb\")");
}
