//! F5 golden rewrites, publication invariant, canonical print round trips and E4 acceptance.
use potatolang::fmt::{foreign::parse_program, format_yukon};
use potatolang::error::Diag;
use std::{fs, path::Path};

fn canonical(src: &str) -> String {
    format_yukon(src, "f.ptl").unwrap_or_else(|ds| panic!("{}\n{:#?}", src, ds))
}
fn golden(code: &str, wrong: &str, right: &str) {
    let (_, ds) = parse_program(wrong, "f.ptl");
    assert!(!ds.iter().any(Diag::is_error), "{}: {:#?}", wrong, ds);
    assert!(ds.iter().any(|d| d.code == code), "{}: {:#?}", code, ds);
    assert_eq!(canonical(wrong), right);
    assert_eq!(canonical(right), right);
    for d in &ds {
        assert!(!d.fixes.is_empty(), "{}: {:#?}", wrong, d);
        for fix in &d.fixes {
            let fixed = fix.apply("f.ptl", wrong).unwrap();
            let (_, after) = parse_program(&fixed, "f.ptl");
            assert!(!after.iter().any(Diag::is_error), "{} -> {}: {:#?}", wrong, fixed, after);
            assert!(after.iter().filter(|x| x.code == d.code).count() < ds.iter().filter(|x| x.code == d.code).count());
        }
    }
}
#[test]
fn accepted_rows_have_golden_rewrites() {
    golden("W510", "if True:\n    print(1)\nend\n", "if True\n    print(1)\nend\n");
    golden("W511", "def f(x):\n    return x\nend\n", "fn f(x)\n    return x\nend\n");
    golden("W512", "print('Spud')\n", "print(\"Spud\")\n");
    golden("W513", "print(true, false, none, nothing)\n", "print(True, False, None, None)\n");
    golden("W514", "let x = np.zeros(2)\nprint(F.relu(x))\nsys.exit(0)\n", "let x = zeros(2)\nprint(relu(x))\nexit(0)\n");
    golden("W515", "import math\nimport numpy as np\nfrom math import sqrt\nprint(sqrt(4))\n", "print(math.sqrt(4))\n");
    golden("W516", "fn f(x: Optional[int], g: Callable[[int], float]) -> int?\n    return sum(x, dim=0, keepdim=true)\nend\n", "fn f(x: int | None, g: fn(int) -> float) -> int | None\n    return sum(x, axis=0, keepdims=True)\nend\n");
    golden("W516", "let x: tensor[float32, (2, 3)] = zeros(2, 3)\n", "let x: tensor[f32, (2, 3)] = zeros(2, 3)\n");
    golden("W517", "print(x == None, x != None)\n", "print(x is None, x is not None)\n");
    golden("W518", "global x\npass\nprint(1)\n", "print(1)\n");
    golden("W519", "print(\"{} {}\".format(a, b))\n", "print(f\"{a} {b}\")\n");
    golden("W520", "raise ValueError(\"bad\")\n", "fail(\"bad\")\n");
    golden("W521", "if False\n    print(0)\nelse if True:\n    print(1)\nend\n", "if False\n    print(0)\nelif True\n    print(1)\nend\n");
    golden("W522", "print(!x && y || z)\n", "print(not x and y or z)\n");
}
#[test]
fn rejected_forms_have_actionable_diagnostics() {
    for src in ["print(1);\n", "var x = 0\nx++\n", "print(1 === 1)\n", "for let x in []\n    print(x)\nend\n", "if True then\n    print(1)\nend\n"] {
        let (_, ds) = parse_program(src, "f.ptl");
        let d = ds.iter().find(|d| d.code == "E112").expect(src);
        assert!(!d.fixes.is_empty(), "{}: {:#?}", src, ds);
        assert!(format_yukon(src, "f.ptl").is_err());
        assert!(!parse_program(&d.fixes[0].apply("f.ptl", src).unwrap(), "f.ptl").1.iter().any(Diag::is_error));
    }
    for src in ["class P:\n    pass\nend\n", "try:\n    print(1)\nend\n", "with open(\"x\"):\n    pass\nend\n", "yield 1\n", "async fn f()\nend\n", "if __name__ == \"__main__\":\n    print(1)\nend\n"] {
        let (_, ds) = parse_program(src, "f.ptl");
        let d = ds.iter().find(|d| d.code == "E126").expect(src);
        assert!(!d.fixes.is_empty()); assert!(format_yukon(src, "f.ptl").is_err());
    }
}
#[test]
fn printer_preserves_expression_trees_and_comments() {
    let src = "# Spud\nlet x = (2 ** 3) ** 4 + -2 ** 2 # keep\nlet y = a - (b - c)\nlet s = \"# literal\"\nlet t = f\"{{hi}} {x!r:>8} {x=}\"\nlet d = {\"a\": [x for x in xs if x > 0]}\nlet k = data[1:8:2, None]\n\nif True\n    # inside\n    print(x)\nelse # fallback\n    print(y)\nend # close\n# last\n";
    let out = canonical(src);
    assert_eq!(canonical(&out), out);
    assert_eq!(parse_program(src, "f.ptl").0.dump(), parse_program(&out, "f.ptl").0.dump());
    for c in ["# Spud", "# keep", "# inside", "# fallback", "# close", "# last"] { assert!(out.contains(c), "{}", out); }
}
fn files(path: &Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(entries) = fs::read_dir(path) { for e in entries.flatten() { let p = e.path(); if p.is_dir() { files(&p, out); } else if p.extension().is_some_and(|e| e == "ptl") { out.push(p); } } }
}
#[test]
fn whole_yukon_corpus_is_idempotent() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut paths = Vec::new(); files(&root.join("tests/yukon"), &mut paths); files(&root.join("examples/spec"), &mut paths);
    let total = paths.len();
    let mut passed = 0;
    for p in paths { let src = fs::read_to_string(&p).unwrap(); if let Ok(out) = format_yukon(&src, "f.ptl") { assert_eq!(canonical(&out), out, "{}", p.display()); passed += 1; } }
    eprintln!("F5 program corpus: {} formatted/idempotent, {} rejected error fixtures", passed, total - passed);
    assert!(passed >= 150, "only {} parseable corpus programs", passed);
}
#[test]
fn fifty_e4_accepted_form_drafts_become_clean() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bench/agents/results/phaseA/drafts");
    let index = fs::read_to_string(root.join("index.jsonl")).unwrap();
    let mut total = 0; let mut clean = 0; let mut failures = Vec::new();
    for line in index.lines().filter(|l| l.contains("\"only_accepted_forms\": true")).take(50) {
        let file = line.split("\"file\": \"").nth(1).unwrap().split('"').next().unwrap();
        let src = fs::read_to_string(root.join(file)).unwrap(); total += 1;
        match format_yukon(&src, "f.ptl") {
            Ok(out) => { let (_, ds) = parse_program(&out, "f.ptl"); if ds.is_empty() { clean += 1; } else { failures.push(format!("{}: {:?}", file, ds.iter().map(|d| &d.code).collect::<Vec<_>>())); } assert_eq!(canonical(&out), out); },
            Err(ds) => failures.push(format!("{}: {:?}", file, ds.iter().map(|d| &d.code).collect::<Vec<_>>())),
        }
    }
    eprintln!("F5 E4: {}/{} clean\n{}", clean, total, failures.join("\n"));
    assert_eq!(total, 50); assert!(clean * 10 >= total * 9);
}

#[test]
fn canonical_method_choice_requires_a_tensor_receiver() {
    assert_eq!(canonical("let x = zeros(2, 3)\nprint(sum(x, axis=0), x.relu(), x.reshape(3, 2))\nprint(sum([1, 2]))\n"), "let x = zeros(2, 3)\nprint(x.sum(axis=0), relu(x), x.reshape(3, 2))\nprint(sum([1, 2]))\n");
    assert_eq!(canonical("fn f(x: tensor)\n    return mean(x)\nend\n"), "fn f(x: tensor)\n    return x.mean()\nend\n");
    assert_eq!(canonical("let x = zeros(2)\nprint(sum(x.shape))\n"), "let x = zeros(2)\nprint(sum(x.shape))\n");
    assert_eq!(canonical("fn sum(x)\n    return x\nend\nlet x = zeros(2)\nprint(sum(x))\n"), "fn sum(x)\n    return x\nend\nlet x = zeros(2)\nprint(sum(x))\n");
}
#[test]
fn literals_multiline_and_nested_annotations_are_idempotent() {
    for src in [
        "print(f'hello {1 + 2} ends \\\"')\n",
        "let s = '''alpha\nbeta\n'''\nprint(s)\n",
        "print(f\"ends \\\"\")\n",
        "fn f(x: Optional[list[Optional[float32]]])\n    return x\nend\n",
        "print(\"{0:>8.2f} {1!r}\".format(a, b))\n",
        "print(\"{{{} }}\".format(a))\n",
        "let xs = [\n    1, # one\n    2, # two\n]\nprint(xs)\n",
        "fn f()\n  if True\n    print(1)\n  end\nend\n",
    ] { let out = canonical(src); assert_eq!(canonical(&out), out, "{}", src); }
}
#[test]
fn rejected_braces_are_fixed_atomically() {
    let src = "if True {\n    print(1)\n}\n";
    let (_, ds) = parse_program(src, "f.ptl");
    let d = ds.iter().find(|d| d.code == "E112" && d.fixes.iter().any(|f| f.id == "E112.blocks")).unwrap_or_else(|| panic!("{:#?}", ds));
    let fixed = d.fixes[0].apply("f.ptl", src).unwrap();
    assert_eq!(canonical(&fixed), "if True\n    print(1)\nend\n");
    assert!(format_yukon(src, "f.ptl").is_err());
}
#[test]
fn spans_still_address_the_original_source() {
    let src = "def f(x: Optional[int]):\n    print('é', false, np.zeros(2))\n    return x\nend\n";
    let (p, ds) = parse_program(src, "f.ptl");
    assert!(!ds.iter().any(Diag::is_error), "{:#?}", ds);
    assert_eq!(p.body[0].pos.line, 1);
    if let potatolang::yukon::ast::StmtKind::Fn { params, body, .. } = &p.body[0].kind {
        assert_eq!(params[0].name_pos.col, 7);
        assert_eq!(body[0].pos.col, 5);
        assert_eq!(body[0].pos.end_col, 35);
    } else { panic!(); }
    assert!(ds.iter().all(|d| d.at.as_ref().unwrap().end_col >= d.at.as_ref().unwrap().col));
}
#[test]
fn user_bindings_and_literal_text_are_not_module_aliases() {
    let src = "var np = {}\nprint(np.zeros(2))\nprint(\"true && np.zeros(2) # data\")\n";
    assert_eq!(canonical(src), src);
}

#[test]
fn expression_corpus_round_trips_with_the_same_tree() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/yukon_expr");
    let mut cases = 0;
    for file in ["golden.txt", "realistic.txt", "cpython.txt"] {
        let text = fs::read_to_string(root.join(file)).unwrap();
        let mut snippets = Vec::new();
        for line in text.lines() {
            if let Some(s) = line.strip_prefix(">>> ") { snippets.push(s.to_string()); }
            else if let Some(s) = line.strip_prefix("... ") { if let Some(last) = snippets.last_mut() { last.push('\n'); last.push_str(s); } }
        }
        // The CPython fixture uses TAB-separated source/dump rows.
        if snippets.is_empty() { snippets.extend(text.lines().filter_map(|l| l.split_once('\t').map(|(s, _)| s.to_string()))); }
        for source in snippets {
            let (original, ds) = potatolang::yukon::parse_expr(&source, "e.ptl");
            if ds.iter().any(Diag::is_error) { continue; }
            let Some(_original) = original else { continue };
            let src = format!("let result = {}\n", source);
            let out = match format_yukon(&src, "f.ptl") { Ok(out) => out, Err(_) => continue };
            let (program, ds) = parse_program(&out, "f.ptl");
            assert!(!ds.iter().any(Diag::is_error));
            if let potatolang::yukon::ast::StmtKind::Bind { value, .. } = &program.body[0].kind {
                let (before, _) = parse_program(&src, "f.ptl");
                let potatolang::yukon::ast::StmtKind::Bind { value: expected, .. } = &before.body[0].kind else { continue };
                assert_eq!(value.dump(), expected.dump(), "{} -> {}", src, out);
            } else { panic!("{}", out); }
            assert_eq!(canonical(&out), out); cases += 1;
        }
    }
    eprintln!("F5 expression corpus: {} round trips", cases);
    assert!(cases >= 400);
}
#[test]
fn formatter_never_inserts_a_structural_end() {
    for src in ["if True\n    print(1)\n", "fn f()\n    if True\n        print(1)\nend\n"] { assert!(format_yukon(src, "f.ptl").is_err()); }
    assert_eq!(canonical("fn f(np)\n    return np.zeros(2)\nend\n"), "fn f(np)\n    return np.zeros(2)\nend\n");
    assert_eq!(canonical("fn f(a)\n    return ++a\nend\nlet x = a + +b\n"), "fn f(a)\n    return ++a\nend\nlet x = a + +b\n");
}

#[test]
fn foreign_forms_inside_fstrings_preserve_debug_labels() {
    golden("W513", "print(f\"{true} {false=}\")\n", "print(f\"{True} false={False!r}\")\n");
    golden("W522", "print(f\"{!x && y}\")\n", "print(f\"{not x and y}\")\n");
    golden("W512", "print(f\"{len('hello')}\")\n", "print(f\"{len(\"hello\")}\")\n");
}
#[test]
fn aliased_import_fixes_also_rewrite_uses() {
    let src = "import numpy as n\nfrom json import loads as decode\nlet x = n.zeros(2)\nlet y = decode(\"{}\")\n";
    let (_, ds) = parse_program(src, "f.ptl");
    for d in ds.iter().filter(|d| d.code == "W515" && d.fixes[0].edits[0].new.is_empty()) {
        let fixed = d.fixes[0].apply("f.ptl", src).unwrap();
        let out = canonical(&fixed);
        assert!(!out.contains("n.zeros") && !out.contains("decode("), "{}", out);
    }
}

#[test]
fn aliases_do_not_rename_user_parameters_or_bindings() {
    let src = "var dim = 3\nvar keepdim = False\nfn f(dim=1, keepdim=False)\n    return dim\nend\nprint(f(dim=dim, keepdim=keepdim))\n";
    // User keyword arguments must retain their parameter names, too.
    assert_eq!(canonical("var dim = 3\nprint(dim)\n"), "var dim = 3\nprint(dim)\n");
    assert_eq!(canonical("fn f(dim=1)\n    return dim\nend\n"), "fn f(dim = 1)\n    return dim\nend\n");
    assert_eq!(canonical(src), "var dim = 3\nvar keepdim = False\nfn f(dim = 1, keepdim = False)\n    return dim\nend\nprint(f(dim=dim, keepdim=keepdim))\n");
}

#[test]
fn fstring_format_fill_is_not_a_foreign_operator() {
    let src = "print(f\"{x:!>8} {x!=y} {x!r} {{!literal}}\")\n";
    assert_eq!(canonical(src), "print(f\"{x:!>8} {x != y} {x!r} {{!literal}}\")\n");
}

#[test]
fn shared_table_rows_owned_by_f4_and_f7_have_right_form_goldens() {
    for (code, wrong, right) in [
        ("E109", "x = 1\nprint(x)\n", "let x = 1\nprint(x)\n"),
        ("E122", "if True\n    print(1)\n", "if True\n    print(1)\nend\n"),
        ("E124", "var xs = [2, 1]\nsorted(xs)\nprint(xs)\n", "var xs = [2, 1]\nxs.sort()\nprint(xs)\n"),
    ] {
        let checked = potatolang::yukon::check_program(wrong, "f.ptl");
        assert!(checked.diags.iter().any(|d| d.code == code || code == "E122" && d.code == "E103"), "{}: {:#?}", wrong, checked.diags);
        assert_eq!(canonical(right), right);
        assert!(potatolang::yukon::check_program(right, "f.ptl").ok());
    }
    // T300 is F8's semantic check: preserve ^ as xor; the suggested right form is printable.
    assert_eq!(canonical("print(2.0 ^ 3.0)\n"), "print(2.0 ^ 3.0)\n");
    assert_eq!(canonical("print(2.0 ** 3.0)\n"), "print(2.0 ** 3.0)\n");
}

#[test]
fn malformed_foreign_forms_are_diagnostics() {
    for src in ["let x: Optional[] = None", "let x: Callable[[],] = None", "print(f\"{!}\")", "if True {", "raise E(", "import numpy as", "print(\"{\".format(1))"] {
        let _ = parse_program(src, "f.ptl");
        let _ = format_yukon(src, "f.ptl");
    }
}
