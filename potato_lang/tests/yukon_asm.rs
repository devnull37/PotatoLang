//! P9: standalone Yukon assembly, compared against the R3 reference interpreter.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use potatolang::{
    backends::asm,
    interp::yukon::{Interpreter, Options},
};
use ptl_rt::builtins::host::MemoryHost;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ptl-p9-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn native(source: &str, input: &str, stress: bool) -> (String, String, i32) {
    let t = Temp::new();
    let s = t.0.join("prog.s");
    let o = t.0.join("prog.o");
    let exe = t.0.join("prog");
    let code = asm::bake_source(source, "program.ptl")
        .unwrap_or_else(|d| panic!("{}\n{source}", d.to_json()));
    std::fs::write(&s, &code).unwrap();
    let output = Command::new("as")
        .arg(&s)
        .arg("-o")
        .arg(&o)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new("ld")
        .args([
            "-z",
            "noseparate-code",
            "--gc-sections",
            "-s",
            "-e",
            "_start",
        ])
        .arg(&o)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stress {
        cmd.env("POTATO_GC_STRESS", "1");
    }
    let mut p = cmd.spawn().unwrap();
    p.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = p.wait_with_output().unwrap();
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
        out.status.code().unwrap_or(-1),
    )
}
fn parity(source: &str, input: &str) {
    let mut it = Interpreter::new(MemoryHost::new(input), Options::default());
    let r = it.run(source, "program.ptl");
    assert_eq!(r, Ok(0), "{source}");
    let (out, err, exit) = native(source, input, false);
    assert_eq!(exit, 0, "{err}\n{source}");
    assert_eq!(out, it.runtime.host.output, "{source}");
}
#[test]
fn numerics() {
    parity("print(7 / 2, -7 // 2, -7 % 3, 7 % -3, 2 ** -2, -2 ** 2, 6 ^ 3)\nprint(round(2.5), round(3.5), round(-2.5), round(-3.5), 1e-5)\nprint(8 << 2, -9 >> 2, ~7, 7 & 3, 7 | 8)\nprint(divmod(-7, 3), -7.5 // 2.0, -7.5 % 2.0)\nprint(inf + 1.0, -inf * 2.0)","");
}
#[test]
fn containers() {
    parity("var d = {\"a\": 1, \"b\": 2}\nvar e = d\ne[\"a\"] = 3\nprint(d, e, d.get(\"z\"), d.get(\"z\", 9), d.items())\nprint((1,), (1, 2), {}, set(), {1, 2, 1})\nprint([1, \"a\\n\", True, None, [2]])\nprint({\"a\": 1, \"b\": 2} == {\"b\": 2, \"a\": 1})","");
}
#[test]
fn control_and_comprehensions() {
    parity("fn fib(n)\n    if n < 2\n        return n\n    end\n    return fib(n - 1) + fib(n - 2)\nend\nprint(fib(12))\nlet xs = [(a, b) for a in range(3) for b in range(a) if b != 1]\nprint(xs)\nprint({str(i): i * i for i in range(4)})\nvar a, b = 1, 2\na, b = b, a\nprint(a, b)\nvar total = 0\nfor i, n in enumerate([3, 4, 5])\n    if i == 1\n        continue\n    end\n    total += n\nend\nprint(total)","");
}
#[test]
fn cow_paths_and_records() {
    parity("type P(xs: list[list[int]])\nvar a = P([[1, 2], [3]])\nvar b = a\nb.xs[0].append(4)\nb.xs[0][1] = 12\nprint(a, b)\nfn add(var xs = [])\n    xs.append(1)\n    return xs\nend\nprint(add(), add())","");
}
#[test]
fn strings_slices_and_print() {
    parity("let s = \"é🥔中\"\nprint(s[-2], s[::-1], len(s))\nprint([0, 1, 2, 3, 4][::-2], (1, 2, 3)[1:])\nprint(f\"{7:03}|{s!r}|{s:>5}\")\nprint(1, 2, sep=\"|\", end=\"!\")\nprint(input())","  spaces  \n");
}
#[test]
fn gc_stress_value_semantics() {
    let source="var a = [[1, 2], [3]]\nvar b = a\nb[0].append(4)\nprint(a, b)\nprint({\"x\": [1, 2], \"y\": (3, 4)})";
    let (out, err, exit) = native(source, "", true);
    assert_eq!(exit, 0, "{err}");
    assert_eq!(
        out,
        "[[1, 2], [3]] [[1, 2, 4], [3]]\n{'x': [1, 2], 'y': (3, 4)}\n"
    );
}
#[test]
fn faults_and_static_guards() {
    for (source, code) in [
        ("print(1 / 0)", "R201"),
        ("print(9223372036854775807 + 1)", "R202"),
        ("print({\"x\": 1}[\"z\"])", "R214"),
        ("fail(\"stop\")", "R216"),
    ] {
        let (out, err, exit) = native(source, "", false);
        assert_eq!(out, "");
        assert_eq!(exit, 1);
        assert!(err.contains(&format!("\"code\":\"{code}\"")), "{err}");
        assert!(err.contains("ptl.diag/2"), "{err}");
    }
    assert_eq!(
        asm::bake_source("let xs = [1]\nxs.append(2)", "program.ptl")
            .unwrap_err()
            .code,
        "E107"
    );
}
#[test]
fn callbacks_and_closure_copies() {
    parity("var k = 5\nlet f = lambda x: x + k\nk = 99\nprint(f(2))\nprint(sorted([3, 1, 2], key=lambda x: -x))\nprint(list(map(f, [1, 2])))\nprint(list(filter(lambda x: x > 2, [1, 3, 2, 4])))\nprint(sorted([(2, 1), (1, 3), (1, 2)], reverse=True))","");
}
#[test]
fn set_algebra_and_scoped_comprehensions() {
    parity("let x = 10\nprint([x * x for x in range(4)], x)\nprint(sorted({1, 2} | {2, 3}), sorted({1, 2} & {2, 3}), sorted({1, 2} - {2, 3}), sorted({1, 2} ^ {2, 3}))\nprint(bool([]), bool(1), any([False, True]), all([True, True]))","");
}

#[test]
fn numeric_formatting_and_conversions() {
    parity("print(f\"{2.675:.2f}|{1.25:.1f}|{-0.005:.2f}|{1234567:,}|{255:#x}|{-255:#010x}|{0.12:.1%}\")\nprint(f\"{1234.567:.2e}|{0.000012345:.3g}|{1234.0:.6g}|{999.99:.3g}|{0.0:.2e}|{-0.0:.3g}\")\nprint(f\"{1.0:#.3g}|{1e-300:.5e}|{5e-324:.3g}\")\nprint(round(2.675, 2), round(-0.004, 2), round(1250.0, -2))\nprint(int(), int(True), int(\"-9223372036854775808\"), int(\"ff\", 16), int(\"0b1_01\", base=0))\nprint(float(), float(True), float(\"-0\"), float(\"Infinity\"), parse_float(\"-inf\"))\nprint(sum([0.1] * 10), sum((1, 2), start=10), min(\"cab\"))", "");
}

#[test]
fn collection_mutators_and_dynamic_formats() {
    parity("var d = {\"a\": 1}\nprint(d.setdefault(\"b\", 2), d.setdefault(\"a\", 3), d.pop(\"z\", 9))\nd.update([(\"a\", 7), (\"c\", 8)])\nprint(d, d.copy(), dict(zip([\"x\", \"y\"], [1, 2])))\nvar xs = [0, 1, 2, 3, 4]\nxs[1:3] = [8]\nxs[::-2] = [9, 7]\nxs.insert(-99, 6)\nprint(xs, xs.count(7), xs.index(7), (1, 1, 2).count(1))\nprint([1, 2] * 2, (1,) + (2,), (1, 2) in {(1, 2)})\nprint(max([3, -7, 5], key=abs), min([], default=9))\nlet w = 5\nprint(f\"{7:0{w}d}|{2.675:.{2}f}\")", "");
}

#[test]
fn scalar_specialization_retains_dynamic_fallback_and_overflow() {
    parity("fn f(n)\n    if n < 2\n        return n\n    end\n    return f(n - 1) + f(n - 2)\nend\nprint(f(10), f(5.0))", "");
    let (_, err, exit) = native(
        "fn f(n)\n    return n * n\nend\nprint(f(3037000500))",
        "",
        false,
    );
    assert_eq!(exit, 1);
    assert!(err.contains("R202"), "{err}");
}

#[test]
fn atomic_item_arrays_promote_before_pointer_writes() {
    let source = "var xs: list[Any] = [0, 0]\nxs[0] = [42]\nvar d: dict[int, Any] = {1: 0}\nd[1] = [7]\nfor i in range(50)\n    let garbage = [i, i + 1]\nend\nprint(xs, d)";
    let (out, err, exit) = native(source, "", true);
    assert_eq!(exit, 0, "{err}");
    assert_eq!(out, "[[42], 0] {1: [7]}\n");
}

#[test]
fn unicode_search_and_exact_mixed_order() {
    parity("let s = \"é🥔é中\"\nprint(ord(s[1]), chr(129364), s.count(\"é\"), s.find(\"中\"), s.rfind(\"é\"), s.index(\"é\", 1), s.count(\"\"))\nprint(sorted({1, 2}.union([2, 3])), sorted({1, 2}.intersection([2, 3])))\nprint(9007199254740993 == 9007199254740992.0, 9007199254740993 > 9007199254740992.0)\nprint(-9223372036854775807 < -9223372036854775808.0, 9223372036854775807 < 9223372036854775808.0)\nprint(sorted([9007199254740993, 9007199254740992.0]))", "");
    let (_, err, exit) = native(
        "var d: dict[Any, int] = {}\nvar k: Any = [1]\nd[k] = 2",
        "",
        false,
    );
    assert_eq!(exit, 1);
    assert!(err.contains("R206"), "{err}");
}

#[test]
fn nonfinite_divmod_and_print_defaults() {
    parity("let f = float(\"inf\")\nprint(5.0 // f, 5.0 % f, -5.0 // f, -5.0 % f, divmod(-0.0, 2.0))\nprint(1, 2, sep=None, end=None)", "");
    let (_, err, exit) = native("let f = float(\"inf\")\nprint(f // 2.0)", "", false);
    assert_eq!(exit, 1);
    assert!(err.contains("R202"), "{err}");
}

#[test]
fn standalone_builtin_sections_survive_dead_stripping() {
    for source in [
        "print(max(range(3)))",
        "print(\"abab\".count(\"ab\"))",
        "print(\"abab\".rfind(\"ab\"))",
        "print(sorted({1, 2} ^ {2, 3}))",
        "print(\"x\" * -2, -2 * \"x\")",
    ] {
        parity(source, "");
    }
}

#[test]
fn modular_powers_use_full_width_intermediates_and_inverses() {
    parity("print(pow(2, 100, 17), pow(3, -1, 11), pow(-3, -5, -11))\nprint(pow(2, 63, -9223372036854775808), pow(-9223372036854775808, 2, 9223372036854775807))\nprint(pow(9223372036854775806, 2, 9223372036854775807), pow(3, -9223372036854775808, 11))\nlet missing: Any = None\nprint(pow(2, 5, missing), pow(base=2, exp=5, mod=7), pow(2, mod=7, exp=5))\nlet b: Any = True\nprint(pow(b, b, b), pow(7, -1, 1))", "");
    parity("fn mark(n)\n    print(n)\n    return n\nend\nprint(pow(mod=mark(7), exp=mark(5), base=mark(2)))", "");
    for source in ["print(pow(2, 3, 0))", "print(pow(6, -1, 9))"] {
        let (_, err, exit) = native(source, "", false);
        assert_eq!(exit, 1);
        assert!(err.contains("R213"), "{err}");
    }
}

#[test]
fn ascii_fstring_conversion_precedes_text_formatting() {
    parity(
        "let s = \"é🥔\"\nlet xs = [\"中\", None]\nprint(f\"{s!a}|{xs!a:>25}|{7!a}|{s!a:.5}\")\nprint(f\"{7!r:5}|{True!r:8}|{None!r:8}|{s!r:.3}\")",
        "",
    );
}

#[test]
fn empty_scalar_and_container_constructors() {
    parity(
        "print(repr(str()), int(), float(), bool(), list(), tuple(), dict(), set())",
        "",
    );
}

#[test]
fn repr_uses_python_unicode_printability_and_control_escapes() {
    parity("let s = \"\\x80\\xa0\\xad\\u2028\\ue000\\U0010ffffé🥔\"\nprint(repr(s), f\"{s!r}\", f\"{s!a}\")\nprint(repr(\"'\\x00\\x01\\x7f\"))", "");
    let (_, err, exit) = native("fail(\"quote \\\" and Unicode é\")", "", false);
    assert_eq!(exit, 1);
    assert!(err.contains(r#""msg":"quote \" and Unicode é""#), "{err}");
}
