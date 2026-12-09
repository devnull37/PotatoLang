//! F7 acceptance: wrong/right diagnostics, compiler-verified fixes, resolved slots and imports.
use potatolang::error::diag::App;
use potatolang::yukon::resolver::{BindingKind, check_program, check_with_loader, resolve_program};
use potatolang::yukon::ast::Pos;
use std::path::Path;

fn errors(source: &str) -> Vec<String> {
    let c = check_program(source, "s.ptl");
    c.diags.iter().filter(|d| d.is_error()).map(|d| d.code.clone()).collect()
}
fn clean(source: &str) {
    let c = check_program(source, "s.ptl");
    assert!(c.ok(), "{source}\n{:#?}", c.diags);
}
fn pair(code: &str, wrong: &str, right: &str) {
    let c = check_program(wrong, "s.ptl");
    assert!(c.diags.iter().any(|d| d.code == code), "missing {code}: {wrong}\n{:#?}", c.diags);
    let c = check_program(right, "s.ptl");
    assert!(c.ok() && c.diags.iter().all(|d| d.code != code), "bad right for {code}: {right}\n{:#?}", c.diags);
}

#[test]
fn every_f7_code_wrong_right() {
    for (code, wrong, right) in [
        ("E105", "print(lenght([1]))", "print(len([1]))"),
        ("E107", "let x = 1\nx = 2", "var x = 1\nx = 2\nprint(x)"),
        ("E108", "let x = 1\nlet x = 2", "let x = 1\nlet y = 2\nprint(x, y)"),
        ("E109", "newname = 1\nprint(newname)", "let newname = 1\nprint(newname)"),
        ("E110", "break", "for x in range(3)\n    break\nend"),
        ("E111", "return 1", "fn f()\n    return 1\nend\nprint(f())"),
        ("E120", "for x in range(3)\n    x = 2\nend", "for x in range(3)\n    var y = x\n    y += 1\n    print(y)\nend"),
        ("E123", "print(missing)", "let found = 1\nprint(found)"),
        ("E124", "var xs = [2, 1]\nsorted(xs)", "var xs = [2, 1]\nxs.sort()\nprint(xs)"),
        ("E127", "fn f(x)\n    return x\nend\nprint(f(y=1))", "fn f(x)\n    return x\nend\nprint(f(x=1))"),
        ("E128", "print(1, sep=\" \", 2)", "print(1, 2, sep=\" \")"),
        ("E129", "type P(x: int, x: int)", "type P(x: int, y: int)\nprint(P(1, 2))"),
        ("E130", "import no_such_module_here", "print(math.sqrt(9.0))"),
        ("W500", "let unused = 1", "let used = 1\nprint(used)"),
        ("W501", "fn f()\n    return 1\n    print(2)\nend", "fn f()\n    print(2)\n    return 1\nend"),
        ("W504", "var xs = [1]\nprint(xs)", "var xs = [1]\nxs.append(2)\nprint(xs)"),
        ("W505", "let a = [1]\nvar b = a\nb.append(2)\nprint(a)", "let a = [1]\nvar b = a\nb.append(2)\nprint(b)"),
        ("W518", "if True\n    pass\nend", "if True\n    print(1)\nend"),
    ] { pair(code, wrong, right); }
}

#[test]
fn e107_deep_fixes_recheck_clean() {
    for source in [
        "let xs = [1]\nxs[0] = 9\nprint(xs)",
        "let xs = [[1]]\nxs[0].append(2)\nprint(xs)",
        "type P(xs: list[int])\nlet p = P([1])\np.xs[0] += 1\nprint(p)",
        "type P(x: int)\nlet p = P(1)\np.x = 2\nprint(p)",
        "let d = {\"a\": [1]}\nd[\"a\"].append(2)\nprint(d)",
        "let xs = [1, 2]\ndel xs[0]\nprint(xs)",
        "let xs = [1, 2]\nxs[:] = [3]\nprint(xs)",
        "let xs = [1, 2]\nrandom.shuffle(xs)\nprint(xs)",
        "fn f(xs)\n    xs.append(1)\n    return xs\nend\nprint(f([]))",
        "fn f(xs: list[int])\n    xs[0] = 9\n    return xs\nend\nprint(f([1]))",
    ] {
        let c = check_program(source, "s.ptl");
        let d = c.diags.iter().find(|d| d.code == "E107").expect(source);
        let fix = d.fixes.iter().find(|f| f.app == App::Machine).expect(source);
        let fixed = fix.apply("s.ptl", source).unwrap();
        clean(&fixed);
        assert!(!check_program(&fixed, "s.ptl").diags.iter().any(|d| d.code == "E107"));
    }
}

#[test]
fn declarations_fix_uses_future_writes_and_destructuring() {
    for (source, prefix) in [
        ("x = 1\nprint(x)", "let "),
        ("x = 1\nx = 2\nprint(x)", "var "),
        ("x = []\nx.append(2)\nprint(x)", "var "),
        ("a, b = 1, 2\nprint(a, b)", "let "),
        ("a, b = 1, 2\na += 2\nprint(a, b)", "var "),
        ("fn f()\n    x = 1\n    if True\n        x += 1\n    end\n    return x\nend\nprint(f())", "var "),
    ] {
        let c = check_program(source, "s.ptl");
        let d = c.diags.iter().find(|d| d.code == "E109").unwrap();
        let fix = d.fixes.iter().find(|f| f.app == App::Machine).unwrap_or_else(|| panic!("{source}\n{:#?}", c.diags));
        assert_eq!(fix.edits[0].new, prefix);
        clean(&fix.apply("s.ptl", source).unwrap());
    }
}

#[test]
fn globals_parameters_slots_and_forward_functions() {
    let source = "var total = 0\nprint(add(2))\nfn add(n)\n    total += n\n    return total\nend";
    let c = check_program(source, "s.ptl");
    assert!(c.ok(), "{:#?}", c.diags);
    let r = c.resolution;
    let total = r.bindings.iter().position(|b| b.name == "total").unwrap();
    assert_eq!(r.references[&Pos::new(4, 5, 4, 10)], total);
    assert_eq!(r.references[&Pos::new(5, 12, 5, 17)], total);
    assert_eq!(r.bindings[total].writes, 1);
    let n = r.bindings.iter().find(|b| b.name == "n").unwrap();
    assert_eq!(n.kind, BindingKind::Param);
    assert_eq!(n.slot, 0);
    assert_eq!(r.scopes[n.scope].symbol.as_deref(), Some("fn add"));
    pair("W518", "var n = 0\nfn bump()\n    global n\n    n += 1\nend\nbump()\nprint(n)", "var n = 0\nfn bump()\n    n += 1\nend\nbump()\nprint(n)");
    pair("E108", "let x = 1\nif True\n    let x = 2\nend", "let x = 1\nif True\n    let y = 2\n    print(x, y)\nend");
}

#[test]
fn private_comprehensions_lambda_captures_and_fn_values() {
    clean("let xs = [1, 2]\nlet ys = [x * x for x in xs if x > 0]\nprint(ys)");
    assert_eq!(errors("let xs = [1, 2]\nlet ys = [x for x in xs]\nprint(x)"), ["E123"]);
    let c = check_program("var base = 2\nlet f = lambda x: base + x\nbase = 3\nprint(f(x=4))", "s.ptl");
    assert!(c.ok(), "{:#?}", c.diags);
    let base = c.resolution.bindings.iter().position(|b| b.name == "base").unwrap();
    assert_eq!(c.resolution.scopes.iter().find(|s| !s.captures.is_empty()).unwrap().captures, [base]);
    pair("E107", "var xs = [1]\nlet f = lambda: xs.append(2)\nf()", "var xs = [1]\nxs.append(2)\nprint(xs)");
    pair("E127", "let f = lambda x: x + 1\nprint(f(y=2))", "let f = lambda x: x + 1\nprint(f(x=2))");
}

#[test]
fn keyword_validation_and_purity_from_registry() {
    pair("E127", "print(1, separator=\" \")", "print(1, sep=\" \")");
    pair("E127", "var xs = [1]\nxs.sort(descending=True)", "var xs = [1]\nxs.sort(reverse=True)");
    pair("E127", "print(math.isclose(1.0, 1.0, tolerance=0.1))", "print(math.isclose(1.0, 1.0, rel_tol=0.1))");
    pair("E129", "fn f(x)\n    return x\nend\nprint(f(1, x=2))", "fn f(x)\n    return x\nend\nprint(f(x=2))");
    for source in ["let s = \"ab\"\ns.upper()", "let xs = [1]\nxs + [2]", "math.sqrt(9.0)", "json.loads(\"{}\")"] { assert!(errors(source).contains(&"E124".into()), "{source}"); }
    for source in ["print(1)", "time.sleep(0.0)", "var xs = []\nxs.append(1)", "fn f()\n    print(1)\nend\nf()"] { clean(source); }
}

#[test]
fn mutated_copy_warnings_track_consumption_after_mutation() {
    pair("W505", "let a = [1]\nvar b = a\nprint(b)\nb.append(2)", "let a = [1]\nvar b = a\nb.append(2)\nprint(b)");
    pair("W505", "fn f(var xs)\n    xs.append(2)\nend", "fn f(var xs)\n    xs.append(2)\n    return xs\nend");
    assert!(!check_program("var xs = []\nxs.append(2)", "s.ptl").diags.iter().any(|d| d.code == "W505"));
    pair("W501", "fn f(x)\n    if x\n        return 1\n    else\n        fail(\"bad\")\n    end\n    print(2)\nend", "fn f(x)\n    if x\n        return 1\n    end\n    print(2)\nend");
    assert_eq!(check_program("fn f()\n    return 1\n    print(2)\n    print(3)\nend", "s.ptl").diags.iter().filter(|d| d.code == "W501").count(), 1);
}

#[test]
fn sibling_imports_exports_keywords_bad_modules_and_cycles() {
    let mut load = |path: &Path| match path.to_str().unwrap() {
        "project/util.ptl" => Ok("fn double(x)\n    return x * 2\nend\ntype Point(x: int)".to_string()),
        _ => Err("missing module".to_string()),
    };
    let source = "import util\nprint(util.double(x=2), util.Point(1))";
    let c = check_with_loader(source, "project/main.ptl", &mut load);
    assert!(c.ok(), "{:#?}", c.diags);
    assert_eq!(c.resolution.modules["util"].file, "project/util.ptl");
    let c = check_with_loader("import util\nprint(util.double(y=2))", "project/main.ptl", &mut load);
    assert!(c.diags.iter().any(|d| d.code == "E127"), "{:#?}", c.diags);
    let c = check_with_loader("import util\nprint(util.missing)", "project/main.ptl", &mut load);
    assert!(c.diags.iter().any(|d| d.code == "E123"));
    let mut bad = |_: &Path| Ok("fn bad(\n".to_string());
    assert!(check_with_loader("import bad", "project/main.ptl", &mut bad).diags.iter().any(|d| d.code == "E130"));
    let mut cyclic = |_: &Path| Ok("import main".to_string());
    let c = check_with_loader("import util", "project/main.ptl", &mut cyclic);
    assert_eq!(c.diags.iter().filter(|d| d.is_error()).map(|d| d.code.as_str()).collect::<Vec<_>>(), ["E130"]);
}

#[test]
fn diagnostics_fixes_are_deterministic_and_semantically_verified() {
    let source = "let α = []\nα.append(1)\nprint(α)\nlet unused = 2\nprint(lenght(α))";
    let first = check_program(source, "s.ptl");
    for _ in 0..5 { assert_eq!(first.diags, check_program(source, "s.ptl").diags); }
    for d in &first.diags {
        assert!(d.src.is_some(), "{d:#?}");
        for f in &d.fixes {
            let after = check_program(&f.apply("s.ptl", source).unwrap(), "s.ptl");
            if f.app == App::Machine {
                assert!(after.diags.iter().filter(|x| x.code == d.code).count() < first.diags.iter().filter(|x| x.code == d.code).count());
                assert!(after.diags.iter().filter(|x| x.is_error()).all(|x| first.diags.iter().any(|d| d.code == x.code)));
            }
        }
    }
    // `var` cannot fix a loop variable; a capture cannot be made writable by changing its source.
    assert!(check_program("let xs = []\nfor x in xs\n    x = 2\nend", "s.ptl").diags.iter().find(|d| d.code == "E120").unwrap().fixes.is_empty());
}

#[test]
fn existing_f7_conformance_wrong_right_cases() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/yukon/codes");
    let codes = ["E105", "E107", "E108", "E109", "E110", "E111", "E120", "E123", "E124", "E127", "E128", "E129", "E130", "W500", "W501", "W504", "W505", "W518"];
    let mut count = 0;
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|v| v.to_str()) != Some("ptl") { continue; }
        let name = path.file_stem().unwrap().to_str().unwrap();
        let Some(code) = codes.iter().find(|c| name.starts_with(**c)) else { continue; };
        let source = std::fs::read_to_string(&path).unwrap();
        let c = check_program(&source, path.to_str().unwrap());
        if name.ends_with("_wrong") { assert!(c.diags.iter().any(|d| &d.code == code), "{name}\n{:#?}", c.diags); }
        else if name.ends_with("_right") { assert!(c.ok() && c.diags.iter().all(|d| &d.code != code), "{name}\n{:#?}", c.diags); }
        count += 1;
    }
    assert!(count >= 40, "only {count} corpus cases");
}

#[test]
fn generated_20k_line_check_benchmark() {
    let mut source = String::new();
    for i in 0..10_000 { source.push_str(&format!("let value_{i} = {i}\nprint(value_{i})\n")); }
    let (program, ds) = potatolang::yukon::parse_program(&source, "big.ptl");
    assert!(ds.iter().all(|d| !d.is_error()));
    let mut resolve = std::time::Duration::MAX;
    let mut full = std::time::Duration::MAX;
    for _ in 0..7 {
        let start = std::time::Instant::now();
        let r = resolve_program(&program, &source, "big.ptl");
        resolve = resolve.min(start.elapsed());
        assert!(r.diags.is_empty(), "{} diagnostics", r.diags.len());
        let start = std::time::Instant::now();
        let checked = check_program(&source, "big.ptl");
        full = full.min(start.elapsed());
        assert!(checked.diags.is_empty());
    }
    eprintln!("F7 20k lines, best of 7: resolve={resolve:?}, parse+check={full:?}");
    // Wall-clock performance assertions are opt-in because the shared VPS runs other WPs.
    if std::env::var_os("PTL_F7_PERF_GATE").is_some() { assert!(full <= std::time::Duration::from_millis(20), "parse+check took {full:?}; resolver alone took {resolve:?}"); }
}

#[test]
fn removed_builtin_forms_offer_verified_machine_rewrites() {
    for source in [
        "print(upper(\"spud\"))", "print(lower(\"SPUD\"))", "print(trim(\" spud \"))",
        "print(split(\"a b\", \" \"))", "print(join([\"a\", \"b\"], \" \"))",
        "print(replace(\"ab\", \"a\", \"c\"))", "print(starts_with(\"spud\", \"s\"))",
        "print(ends_with(\"spud\", \"d\"))", "print(chars(\"ab\"))",
        "print(index_of(\"spud\", \"p\"))", "print(slice(\"spud\", 1, 3))",
        "print(contains(\"spud\", \"p\"))", "var xs = [1]\nprint(pop(xs))",
        "print(length([1]))", "print(sort([2, 1]))",
    ] {
        let checked = check_program(source, "s.ptl");
        let d = checked.diags.iter().find(|d| d.code == "E105").expect(source);
        let f = d.fixes.iter().find(|f| f.app == App::Machine).unwrap_or_else(|| panic!("{source}\n{d:#?}"));
        clean(&f.apply("s.ptl", source).unwrap());
    }
}

#[test]
fn imported_fn_is_visible_even_before_its_import_statement() {
    let mut load = |_: &Path| Ok("fn twice(n)\n    return n * 2\nend".to_string());
    let checked = check_with_loader("fn f()\n    return util.twice(bogus=1)\nend\nimport util\nprint(f())", "project/main.ptl", &mut load);
    assert!(checked.diags.iter().any(|d| d.code == "E127"), "{:#?}", checked.diags);
}

#[test]
fn pydiff_resolution_audit() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/yukon/pydiff");
    let mut failures = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) != Some("ptl") { continue; }
        let source = std::fs::read_to_string(&p).unwrap();
        let checked = check_program(&source, p.to_str().unwrap());
        for d in checked.diags.iter().filter(|d| d.is_error()) { failures.push(format!("{}: {}", p.file_name().unwrap().to_str().unwrap(), d.one_line())); }
    }
    assert!(failures.is_empty(), "Python-diff resolution errors:\n{}", failures.join("\n"));
}

#[test]
fn aliases_cannot_bypass_mutation_or_keyword_checks() {
    pair("E107", "let shuffle = random.shuffle\nlet xs = [1, 2]\nshuffle(xs)", "let shuffle = random.shuffle\nvar xs = [1, 2]\nshuffle(xs)\nprint(xs)");
    pair("E127", "let output = print\noutput(1, separator=\" \")", "let output = print\noutput(1, sep=\" \")");
    pair("E124", "let ordering = sorted\nordering([2, 1])", "let ordering = sorted\nprint(ordering([2, 1]))");
    pair("E127", "let f = g\nfn g(x)\n    return x\nend\nprint(f(y=2))", "let f = g\nfn g(x)\n    return x\nend\nprint(f(x=2))");
    clean("let x = 10\nfn f(x)\n    return x\nend\nprint(x, f(2))");
    clean("let x = 10\nlet ys = [x for x in range(2)]\nprint(x, ys)");
}

#[test]
fn parser_root_causes_do_not_cascade_into_binding_errors() {
    assert_eq!(errors("fn f(x, x)\n    return x\nend"), ["E129"]);
    assert_eq!(errors("let f = lambda x, x: x\nprint(f(1))"), ["E129"]);
}

#[test]
fn anonymous_and_zero_parameter_scopes_are_addressable_by_ast_position() {
    let checked = check_program("fn f()\n    return 1\nend\nlet g = lambda: 2\nlet xs = [x for x in range(2)]\nprint(f(), g(), xs)", "s.ptl");
    assert!(checked.ok(), "{:#?}", checked.diags);
    assert_eq!(checked.resolution.scope_at.len(), 3);
    assert!(checked.resolution.scope_at.values().all(|s| *s > 0));
}

#[test]
fn comprehensions_cannot_make_a_lambda_capture_writable() {
    pair("E107", "var xs = [1]\nlet f = lambda: [xs.append(i) for i in range(2)]\nprint(f())", "var xs = [1]\nlet ys = [xs.append(i) for i in range(2)]\nprint(xs, ys)");
}

#[test]
fn tensor_overload_keywords_remain_available_for_f8_f9() {
    clean("let x = zeros(2, 3)\nprint(sum(x, axis=0, keepdims=True), x.sum(axis=0, keepdims=True))");
    pair("E127", "let x = zeros(2, 3)\nprint(x.sum(wrong=0))", "let x = zeros(2, 3)\nprint(x.sum(axis=0))");
}

#[test]
fn declaration_fixes_account_for_mutations_inside_other_expressions() {
    for source in ["xs = [1, 2]\nrandom.shuffle(xs)\nprint(xs)", "xs = [1, 2]\nprint(xs.pop())", "xs = [1, 2]\nprint(random.shuffle(x=xs))", "xs = [1, 2]\nprint([xs.pop() for _ in range(1)])"] {
        let checked = check_program(source, "s.ptl");
        let fix = checked.diags.iter().find(|d| d.code == "E109").unwrap().fixes.iter().find(|f| f.app == App::Machine).unwrap();
        assert_eq!(fix.edits[0].new, "var ");
        clean(&fix.apply("s.ptl", source).unwrap());
    }
}

#[test]
fn did_you_mean_includes_enclosing_function_locals() {
    let checked = check_program("fn f(value)\n    let g = lambda: valu\n    return g()\nend", "s.ptl");
    let d = checked.diags.iter().find(|d| d.code == "E123").unwrap();
    assert!(d.hint.as_ref().unwrap().contains("value"), "{d:#?}");
}

// E6: statement blocks are name scopes. Sibling blocks reuse names; nothing repeats in one block or
// hides an enclosing name; a name made in an ended block is unknown after it (with a pointed hint).
#[test]
fn e6_block_scopes() {
    clean("var t = 0\nfor i in range(3)\n    let r = i * 2\n    t += r\nend\nfor i in range(2)\n    let r = i + 1\n    t += r\nend\nprint(t)");
    clean("var i = 0\nfor i2 in range(2)\n    var row = []\n    row.append(i2)\n    print(row)\nend\nwhile i < 2\n    var row = [i]\n    print(row)\n    i += 1\nend");
    clean("fn f(n: int) -> int\n    for r in range(n)\n        print(r)\n    end\n    var r = 0\n    if n > 1\n        let a = 1\n        r += a\n    else\n        let a = 2\n        r += a\n    end\n    return r\nend\nprint(f(2))");
    // Same block, enclosing block and a sequence of loop targets stay errors.
    assert_eq!(errors("let x = 1\nlet x = 2"), ["E108"]);
    assert_eq!(errors("var x = 1\nif True\n    var x = 2\nend"), ["E108"]);
    assert_eq!(errors("for i in range(2)\n    let d = i\n    let d = 2\nend"), ["E108"]);
    // The two names are distinct bindings with distinct slots.
    let src = "for i in range(2)\n    let r = i\n    print(r)\nend\nfor i in range(2)\n    let r = i\n    print(r)\nend";
    let r = resolve_program(&potatolang::yukon::parse_program(src, "s.ptl").0, src, "s.ptl");
    let rs: Vec<_> = r.bindings.iter().filter(|b| b.name == "r").collect();
    assert_eq!(rs.len(), 2);
    assert_ne!(rs[0].slot, rs[1].slot);
    // Using a block name after the block: E123 with a hint naming the block.
    let c = check_program("if True\n    let msg = \"a\"\nend\nprint(msg)", "s.ptl");
    let d = c.diags.iter().find(|d| d.code == "E123").expect("E123");
    assert!(d.hint.as_deref().unwrap_or("").contains("inside a block"), "{d:#?}");
    // A repeated `var` offers the assignment as a (maybe) fix.
    let c = check_program("var n = 0\nvar n = 5\nprint(n)", "s.ptl");
    let d = c.diags.iter().find(|d| d.code == "E108").expect("E108");
    assert!(d.fixes.iter().any(|f| f.id == "E108.assign"), "{d:#?}");
}
