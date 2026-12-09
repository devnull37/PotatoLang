use potatolang::yukon::{check_program, check_typed_program, infer_program};
use std::{fs, path::Path};
fn checked(src: &str) -> potatolang::yukon::TypedProgram {
    check_typed_program(src, "t.ptl")
}
fn clean(src: &str) -> potatolang::yukon::TypedProgram {
    let c = checked(src);
    assert!(c.ok(), "{src}\n{:#?}", c.diags);
    c
}
fn ty(c: &potatolang::yukon::TypedProgram, name: &str) -> String {
    let id = c
        .hir
        .resolution
        .bindings
        .iter()
        .position(|b| b.name == name)
        .unwrap();
    c.hir.bindings[id].to_string()
}
#[test]
fn basics() {
    let c = clean("fn double(x)\n    return x * 2\nend\nlet n = double(3)\nprint(n)");
    assert_eq!(ty(&c, "double"), "fn(int) -> int");
    assert_eq!(ty(&c, "n"), "int");
    let c = clean("var xs = []\nxs.append(1)\nlet a = xs[0]\nprint(a)");
    assert_eq!(ty(&c, "xs"), "list[int]");
    let c = clean("var d = {}\nd[\"x\"] = 1\nlet v = d.get(\"x\", 0)\nprint(v)");
    assert_eq!(ty(&c, "d"), "dict[str, int]");
    assert_eq!(ty(&c, "v"), "int");
}
#[test]
fn narrowing_and_guard_fix() {
    let src = "let n = parse_int(\"1\")\nprint(n + 1)";
    let c = checked(src);
    let d = c.diags.iter().find(|d| d.code == "T301").unwrap();
    let f = d
        .fixes
        .iter()
        .find(|f| f.app == potatolang::error::App::Machine)
        .unwrap();
    clean(&f.apply("t.ptl", src).unwrap());
    clean("fn f(x: int | None) -> int\n    if x is None\n        return 0\n    end\n    return x + 1\nend\nprint(f(None), f(1))");
    clean("fn f(x: int | None) -> int\n    if x is not None\n        return x + 1\n    else\n        return 0\n    end\nend\nprint(f(None))");
}
#[test]
fn wrong_right_codes() {
    let cases=[
        ("T300","var n = 1\nn = \"x\"","var n = 1\nn = 2\nprint(n)"),
        ("T301","let n = parse_int(\"1\")\nprint(n + 1)","let n = parse_int(\"1\")\nif n is not None\n    print(n + 1)\nend"),
        ("T302","type P(x: int)\nlet p = P(1)\nprint(p.z)","type P(x: int)\nlet p = P(1)\nprint(p.x)"),
        ("T303","print(len(5))","print(len([5]))"),
        ("T304","fn f(x: bool)\n    if x\n        return 1\n    end\n    return \"x\"\nend\nprint(f(True))","fn f(x: bool)\n    if x\n        return 1\n    end\n    return 2\nend\nprint(f(True))"),
        ("T305","fn f(x: int | str)\n    print(x)\nend\nf(1)","fn f(x: int | None)\n    print(x)\nend\nf(1)"),
        ("T306","let d = {[1]: 2}\nprint(d)","let d = {(1,): 2}\nprint(d)"),
        ("T307","let xs = []\nprint(xs)","let xs: list[int] = []\nprint(xs)"),
        ("T308","if 1\n    print(1)\nend","if 1 > 0\n    print(1)\nend"),
        ("T309","var s = \"cat\"\ns[0] = \"b\"\nprint(s)","var s = \"cat\"\ns = \"b\" + s[1:]\nprint(s)"),
        ("T310","let f = lambda x: x + 1\nprint(f(1, 2))","let f = lambda x: x + 1\nprint(f(1))"),
        ("W507","fn f(x)\n    return str(x)\nend\nprint(f(1), f(\"s\"))","fn f(x)\n    return str(x)\nend\nprint(f(1), f(2))"),
    ];
    for (code, wrong, right) in cases {
        let c = checked(wrong);
        assert!(
            c.diags.iter().any(|d| d.code == code),
            "missing {code}: {wrong}\n{:#?}",
            c.diags
        );
        let c = clean(right);
        assert!(!c.diags.iter().any(|d| d.code == code), "{code} on {right}");
    }
}
#[test]
fn pydiff_acceptance() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/yukon/pydiff");
    let mut failures = Vec::new();
    let (mut concrete, mut total, mut programs) = (0, 0, 0);
    for entry in fs::read_dir(root).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().and_then(|s| s.to_str()) != Some("ptl") {
            continue;
        }
        programs += 1;
        let src = fs::read_to_string(&p).unwrap();
        let r = check_program(&src, p.to_str().unwrap());
        let (hir, ds) = infer_program(&r.program, &r.resolution, &src, p.to_str().unwrap());
        for d in ds.iter().filter(|d| d.is_error()) {
            failures.push(d.one_line());
        }
        for (b, t) in hir.resolution.bindings.iter().zip(hir.bindings) {
            if b.kind == potatolang::yukon::resolver::BindingKind::Function {
                total += 1;
                if t.is_concrete() {
                    concrete += 1;
                }
            }
        }
    }
    eprintln!("F8 Python-diff: {programs} programs, {concrete}/{total} concrete functions");
    assert!(
        failures.is_empty(),
        "{} type errors:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        concrete * 100 >= total * 80,
        "only {concrete}/{total} functions concrete"
    );
}
#[test]
fn valid_r5_acceptance() {
    fn files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                if p.file_name().unwrap() != "tensors" && p.file_name().unwrap() != "__pycache__" {
                    files(&p, out);
                }
            } else if p.extension().and_then(|s| s.to_str()) == Some("ptl") {
                out.push(p);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/yukon");
    let mut ps = Vec::new();
    files(&root, &mut ps);
    let mut fails = Vec::new();
    let mut count = 0;
    for p in ps {
        let Ok(expect) = fs::read_to_string(p.with_extension("expect.json")) else {
            continue;
        };
        let compact = expect.split_whitespace().collect::<String>();
        if !compact.contains("\"exit\":0")
            || compact.contains("\"code\":\"T")
            || compact.contains("\"code\":\"E")
            || compact.contains("\"code\":\"X")
        {
            continue;
        }
        count += 1;
        let src = fs::read_to_string(&p).unwrap();
        let r = check_program(&src, p.to_str().unwrap());
        let (_, ds) = infer_program(&r.program, &r.resolution, &src, p.to_str().unwrap());
        for d in ds.iter().filter(|d| d.is_error()) {
            fails.push(d.one_line());
        }
    }
    eprintln!("F8 R5 valid programs: {count}, {} type errors", fails.len());
    assert!(count >= 250);
    assert!(
        fails.is_empty(),
        "{} errors:\n{}",
        fails.len(),
        fails.join("\n")
    );
}
#[test]
fn three_hundred_type_dump_goldens() {
    let text = include_str!("yukon_types/golden.txt");
    let mut count = 0;
    let mut failures = Vec::new();
    for case in text.split("=== ").skip(1) {
        let (name, case) = case.split_once('\n').unwrap();
        let (src, expected) = case.split_once("\n--- types\n").unwrap();
        let c = checked(src);
        let mut dump = c.hir.dump().lines().map(str::to_string).collect::<Vec<_>>();
        dump.sort();
        let mut wanted = expected
            .trim()
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>();
        wanted.sort();
        if !c.ok() || dump != wanted {
            failures.push(format!(
                "{name}: expected {wanted:?}, found {dump:?}\n{:#?}",
                c.diags
            ));
        }
        count += 1;
    }
    assert_eq!(count, 300);
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
#[allow(dead_code)]
#[path = "diag/json.rs"]
mod json;
#[test]
fn cli_types_and_scope_are_schema_valid_and_deterministic() {
    use std::process::Command;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let file = root.join("tests/yukon_types/query.ptl");
    let output = Command::new(env!("CARGO_BIN_EXE_potato"))
        .args(["check", file.to_str().unwrap(), "--types", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(output.stderr.is_empty());
    let value = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert_eq!(
        value.get("schema").and_then(json::Json::as_str),
        Some("ptl.check/2")
    );
    assert_eq!(
        value
            .get("types")
            .unwrap()
            .get("schema")
            .and_then(json::Json::as_str),
        Some("ptl.types/2")
    );
    let schemas = json::Schemas::load(&root.join("../schemas"), Vec::new());
    schemas.validate("ptl.check-2.schema.json", &value).unwrap();
    let point = format!("{}:5:18", file.display());
    let query = || {
        Command::new(env!("CARGO_BIN_EXE_potato"))
            .args(["type-at", &point, "--json"])
            .output()
            .unwrap()
    };
    let out = query();
    assert!(out.status.success());
    assert_eq!(out.stdout, query().stdout);
    let value = json::parse(std::str::from_utf8(&out.stdout).unwrap()).unwrap();
    schemas.validate("ptl.scope-2.schema.json", &value).unwrap();
    assert_eq!(
        value.get("expected").and_then(json::Json::as_str),
        Some("float")
    );
    let json::Json::Arr(names) = value.get("names").unwrap() else {
        panic!("names")
    };
    assert!(names.iter().any(
        |n| n.get("name").and_then(json::Json::as_str) == Some("width")
            && n.get("type").and_then(json::Json::as_str) == Some("float")
    ));
}
#[test]
fn constraints_boundaries_callbacks_and_flow() {
    let c=clean("fn size(x: Any) -> int\n    if isinstance(x, str)\n        return len(x)\n    end\n    return 0\nend\nprint(size(\"spud\"))");
    assert_eq!(ty(&c, "size"), "fn(Any) -> int");
    let c =
        clean("fn f(x: int) -> int\n    return x + 1\nend\nlet n = json.loads(\"1\")\nprint(f(n))");
    assert!(c
        .hir
        .boundary_guards
        .iter()
        .any(|g| g.expected.to_string() == "int"));
    assert_eq!(ty(&c, "f"), "fn(int) -> int");
    for src in [
        "var xs: list[int] = [1]\nxs.append(\"s\")\nprint(xs)",
        "var xs = [1]\nxs.extend([\"s\"])\nprint(xs)",
    ] {
        assert!(checked(src).diags.iter().any(|d| d.code == "T303"), "{src}");
    }
    let c=clean("fn apply(f, x)\n    return f(x)\nend\nlet result = apply(lambda n: n + 1, 3)\nprint(result)");
    assert_eq!(ty(&c, "result"), "int");
    clean("let n = parse_int(\"1\")\nif n is None\n    fail(\"bad\")\nend\nprint(n + 1)");
    clean("let n = parse_int(\"1\")\nprint(n + 1 if n is not None else 0)");
}
#[test]
fn hir_empty_expressions_resolve_and_recursive_growth_is_bounded() {
    let c = clean("var xs = []\nxs.append(1)\nprint(xs)");
    let potatolang::yukon::ast::StmtKind::Bind { value, .. } = &c.hir.program.body[0].kind else {
        panic!("binding")
    };
    assert_eq!(
        c.hir.expression_type(value.pos).unwrap().to_string(),
        "list[int]"
    );
    let c = checked("fn f(x)\n    return (f(x), f(x))\nend\nprint(f(1))");
    assert!(c.diags.iter().any(|d| d.code == "I703"));
}
#[test]
fn existing_type_code_corpus_and_fix_invariant() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/yukon/codes");
    let mut count = 0;
    for entry in fs::read_dir(root).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().and_then(|s| s.to_str()) != Some("ptl") {
            continue;
        }
        let n = p.file_stem().unwrap().to_str().unwrap();
        if !n.starts_with('T') && !n.starts_with("W507") {
            continue;
        }
        let code = &n[..4];
        let src = fs::read_to_string(&p).unwrap();
        let c = checked(&src);
        if n.ends_with("_wrong") {
            assert!(
                c.diags.iter().any(|d| d.code == code),
                "{n}: {:#?}",
                c.diags
            );
        } else if n.ends_with("_right") {
            assert!(c.ok(), "{n}: {:#?}", c.diags);
        }
        for d in &c.diags {
            for fix in d
                .fixes
                .iter()
                .filter(|f| f.app == potatolang::error::App::Machine)
            {
                let next = checked(&fix.apply("t.ptl", &src).unwrap());
                assert!(
                    next.diags.iter().filter(|v| v.code == d.code).count()
                        < c.diags.iter().filter(|v| v.code == d.code).count()
                );
                assert!(next
                    .diags
                    .iter()
                    .filter(|d| d.is_error())
                    .all(|d| c.diags.iter().any(|b| b.code == d.code)));
            }
        }
        count += 1;
    }
    assert!(count >= 25, "{count} type diagnostic cases");
}
#[test]
fn named_function_arity_retains_e106_and_dynamic_power_stays_boxed() {
    let c = checked("fn f(x: int) -> int\n    return x\nend\nprint(f())");
    assert!(c.diags.iter().any(|d| d.code == "E106"));
    assert!(!c.diags.iter().any(|d| d.code == "T310"));
    let c = clean("fn f(x, exponent)\n    return x ** exponent\nend\nlet n = f(2, -1)\nprint(n)");
    assert_eq!(ty(&c, "n"), "Any");
    let c = checked("if zeros(2)\n    print(1)\nend");
    assert!(c.diags.iter().any(|d| d.code == "T308"));
}
#[test]
fn registry_generics_defaults_and_overloaded_builtin_callbacks() {
    let c = clean("let xs = map(abs, [-1.5, 2.5])\nprint(xs)");
    assert_eq!(ty(&c, "xs"), "list[float]");
    let c = clean("var d = {}\nlet v = d.setdefault(\"key\")\nprint(d, v)");
    assert_eq!(ty(&c, "d"), "dict[str, None]");
    assert_eq!(ty(&c, "v"), "None");
    let c = clean("let d = {\"key\": 1}\nlet v = d.get(\"key\", None)\nprint(v)");
    assert_eq!(ty(&c, "v"), "int | None");
    let c = checked("var xs = [1]\nxs.insert(x=\"s\", index=0)\nprint(xs)");
    assert!(c.diags.iter().any(|d| d.code == "T303"));
    let c = checked("print(len(5))");
    let d = c.diags.iter().find(|d| d.code == "T303").unwrap();
    assert!(d.expected.as_ref().unwrap().contains("list"));
}
