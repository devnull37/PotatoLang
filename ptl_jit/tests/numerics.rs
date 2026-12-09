//! Scalar numerics against CPython: every case runs on the JIT and on the reference
//! interpreter, and both must give CPython's result under the Yukon rules (see
//! `tests/py_numerics.py`): the same int, the same float bits (and the same `repr`), the same
//! bool, or the same error code.
//!
//! The test needs `python3` (3.13 is the reference); without it the test prints a note and
//! passes. `PTL_NUM_CASES` sets the number of cases (default 200000), `PTL_NUM_SEED` the seed,
//! `PTL_NUM_DUMP=FILE` writes the cases with CPython's answers (`case<TAB>expected` lines) so
//! other implementations of the Yukon numerics (`ptl_rt`, R1b) can check the same cases.

use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};

use ptl_jit::ir::build::*;
use ptl_jit::ir::*;
use ptl_jit::{num, refinterp, CallError, CompiledModule, Jit};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u64) as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum K {
    I,
    F,
}

const INT_BIN: &[&str] =
    &["add", "sub", "mul", "div", "floordiv", "mod", "pow", "and", "or", "xor", "shl", "shr", "min", "max", "eq", "ne", "lt", "le", "gt", "ge"];
const FLOAT_BIN: &[&str] =
    &["add", "sub", "mul", "div", "floordiv", "mod", "pow", "atan2", "hypot", "min", "max", "eq", "ne", "lt", "le", "gt", "ge"];
const MIXED: &[&str] = &["eq", "ne", "lt", "le", "gt", "ge"];
const INT_UN: &[&str] = &["neg", "abs", "bitnot", "tofloat"];
const FLOAT_UN: &[&str] =
    &["neg", "abs", "sqrt", "floor", "ceil", "sin", "cos", "tan", "exp", "ln", "log2", "log10", "toint", "round"];
/// Constant divisors compiled into their own functions (the JIT's constant fast paths).
const CONST_DIV: &[i64] = &[1, -1, 2, 3, -7, 10, 1 << 40, i64::MIN, 0];

fn binop(op: &str) -> BinOp {
    match op {
        "add" => BinOp::Add,
        "sub" => BinOp::Sub,
        "mul" => BinOp::Mul,
        "div" => BinOp::Div,
        "floordiv" => BinOp::FloorDiv,
        "mod" => BinOp::Mod,
        "pow" => BinOp::Pow,
        "atan2" => BinOp::Atan2,
        "hypot" => BinOp::Hypot,
        "min" => BinOp::Min,
        "max" => BinOp::Max,
        "and" => BinOp::BitAnd,
        "or" => BinOp::BitOr,
        "xor" => BinOp::BitXor,
        "shl" => BinOp::Shl,
        "shr" => BinOp::Shr,
        "eq" => BinOp::Eq,
        "ne" => BinOp::Ne,
        "lt" => BinOp::Lt,
        "le" => BinOp::Le,
        "gt" => BinOp::Gt,
        "ge" => BinOp::Ge,
        _ => panic!("{op}"),
    }
}

fn unop(op: &str) -> UnOp {
    match op {
        "neg" => UnOp::Neg,
        "abs" => UnOp::Abs,
        "bitnot" => UnOp::BitNot,
        "tofloat" => UnOp::IntToFloat,
        "sqrt" => UnOp::Sqrt,
        "floor" => UnOp::Floor,
        "ceil" => UnOp::Ceil,
        "sin" => UnOp::Sin,
        "cos" => UnOp::Cos,
        "tan" => UnOp::Tan,
        "exp" => UnOp::Exp,
        "ln" => UnOp::Ln,
        "log2" => UnOp::Log2,
        "log10" => UnOp::Log10,
        "toint" => UnOp::FloatToInt,
        "round" => UnOp::Round,
        _ => panic!("{op}"),
    }
}

fn ty(k: K) -> Ty {
    match k {
        K::I => Ty::I64,
        K::F => Ty::F64,
    }
}

fn fname(op: &str, ks: &[K]) -> String {
    let s: String = ks.iter().map(|k| if *k == K::I { 'i' } else { 'f' }).collect();
    format!("{op}_{s}")
}

/// One function per (op, operand kinds), plus constant-divisor variants.
fn build() -> Module {
    let mut m = Module::new();
    let mut add = |name: String, params: &[K], body: &dyn Fn(&[LocalId]) -> Expr, ret_ty: Ty| {
        let ps: Vec<(&str, Ty)> = params.iter().enumerate().map(|(i, k)| (["a", "b"][i], ty(*k))).collect();
        let mut f = Function::new(name, &ps, Some(ret_ty));
        let ids: Vec<LocalId> = (0..params.len()).map(|i| f.param(i)).collect();
        f.body = vec![ret(body(&ids).at(7)).at(7)];
        m.add(f);
    };
    let result = |op: &str, k: K| -> Ty {
        match op {
            "eq" | "ne" | "lt" | "le" | "gt" | "ge" => Ty::Bool,
            "div" | "atan2" | "hypot" | "tofloat" | "floor" | "ceil" | "sqrt" | "sin" | "cos" | "tan" | "exp" | "ln"
            | "log2" | "log10" => Ty::F64,
            "toint" | "round" | "bitnot" => Ty::I64,
            _ => ty(k),
        }
    };
    for op in INT_BIN {
        add(fname(op, &[K::I, K::I]), &[K::I, K::I], &|p| bin(binop(op), var(p[0]), var(p[1])), result(op, K::I));
    }
    for op in ["div", "floordiv", "mod"] {
        for (i, c) in CONST_DIV.iter().enumerate() {
            add(format!("{op}_c{i}"), &[K::I], &|p| bin(binop(op), var(p[0]), int(*c)), result(op, K::I));
        }
    }
    for op in FLOAT_BIN {
        add(fname(op, &[K::F, K::F]), &[K::F, K::F], &|p| bin(binop(op), var(p[0]), var(p[1])), result(op, K::F));
    }
    for op in MIXED {
        add(fname(op, &[K::I, K::F]), &[K::I, K::F], &|p| bin(binop(op), var(p[0]), var(p[1])), Ty::Bool);
        add(fname(op, &[K::F, K::I]), &[K::F, K::I], &|p| bin(binop(op), var(p[0]), var(p[1])), Ty::Bool);
    }
    for op in INT_UN {
        add(fname(op, &[K::I]), &[K::I], &|p| un(unop(op), var(p[0])), result(op, K::I));
    }
    for op in FLOAT_UN {
        add(fname(op, &[K::F]), &[K::F], &|p| un(unop(op), var(p[0])), result(op, K::F));
    }
    m
}

fn int_val(rng: &mut Rng) -> i64 {
    match rng.below(10) {
        0..=2 => rng.pick(&[
            0,
            1,
            -1,
            2,
            -2,
            3,
            7,
            -7,
            10,
            63,
            64,
            65,
            i64::MAX,
            i64::MIN,
            i64::MAX - 1,
            i64::MIN + 1,
            1 << 31,
            1 << 32,
            1 << 53,
            (1 << 53) + 1,
            -(1 << 53) - 1,
            3_037_000_499,
            3_037_000_500,
            -3_037_000_500,
            1 << 62,
        ]),
        3..=5 => rng.below(201) as i64 - 100,
        6 => rng.next() as i64,
        _ => {
            let bits = rng.below(64);
            (rng.next() >> (63 - bits)) as i64 * if rng.below(2) == 0 { 1 } else { -1 }
        }
    }
}

fn float_val(rng: &mut Rng) -> f64 {
    match rng.below(10) {
        0..=2 => rng.pick(&[
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            2.0,
            -2.5,
            2.5,
            3.5,
            -3.5,
            3.0,
            0.1,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1e308,
            -1e308,
            5e-324,
            2.2250738585072014e-308,
            1e-300,
            9007199254740992.0,
            9.223372036854775808e18,
            -9.223372036854775808e18,
            1e16,
            0.49999999999999994,
            4503599627370496.5,
            -7.0,
            1e-5,
            710.0,
            -745.5,
        ]),
        3..=5 => (rng.below(4001) as f64 - 2000.0) / 8.0,
        6 => (rng.below(2001) as f64 - 1000.0) * 10f64.powi(rng.below(40) as i32 - 20),
        _ => loop {
            let x = f64::from_bits(rng.next());
            if !x.is_nan() {
                break x;
            }
        },
    }
}

struct Case {
    op: &'static str,
    func: String,
    args: Vec<Value>,
}

fn arg_str(v: &Value) -> String {
    match v {
        Value::I64(x) => format!("i{x}"),
        Value::F64(x) => format!("f{}", x.to_bits()),
        _ => unreachable!(),
    }
}

fn gen_cases(n: usize, seed: u64) -> Vec<Case> {
    let mut rng = Rng(seed | 1);
    let mut cases = Vec::with_capacity(n);
    while cases.len() < n {
        let fam = rng.below(5);
        let case = match fam {
            0 => {
                let op = rng.pick(INT_BIN);
                let a = int_val(&mut rng);
                let mut b = int_val(&mut rng);
                if matches!(op, "shl" | "shr" | "pow") && rng.below(3) != 0 {
                    b = rng.below(72) as i64 - 4;
                }
                let mut func = fname(op, &[K::I, K::I]);
                let mut args = vec![Value::I64(a), Value::I64(b)];
                if matches!(op, "div" | "floordiv" | "mod") && rng.below(3) == 0 {
                    let i = rng.below(CONST_DIV.len() as u64) as usize;
                    func = format!("{op}_c{i}");
                    args = vec![Value::I64(a)];
                }
                Case { op, func, args }
            }
            1 => {
                let op = rng.pick(FLOAT_BIN);
                Case { op, func: fname(op, &[K::F, K::F]), args: vec![Value::F64(float_val(&mut rng)), Value::F64(float_val(&mut rng))] }
            }
            2 => {
                let op = rng.pick(MIXED);
                let (i, x) = (int_val(&mut rng), float_val(&mut rng));
                // Mostly pairs that are close, where the exact comparison matters.
                let x = if rng.below(2) == 0 { i as f64 } else { x };
                if rng.below(2) == 0 {
                    Case { op, func: fname(op, &[K::I, K::F]), args: vec![Value::I64(i), Value::F64(x)] }
                } else {
                    Case { op, func: fname(op, &[K::F, K::I]), args: vec![Value::F64(x), Value::I64(i)] }
                }
            }
            3 => {
                let op = rng.pick(INT_UN);
                Case { op, func: fname(op, &[K::I]), args: vec![Value::I64(int_val(&mut rng))] }
            }
            _ => {
                let op = rng.pick(FLOAT_UN);
                Case { op, func: fname(op, &[K::F]), args: vec![Value::F64(float_val(&mut rng))] }
            }
        };
        cases.push(case);
    }
    cases
}

/// The Python input line (a constant-divisor case passes its constant as the second operand).
fn py_line(c: &Case) -> String {
    let mut parts = vec![c.op.to_string()];
    parts.extend(c.args.iter().map(arg_str));
    if let Some(i) = c.func.strip_prefix(&format!("{}_c", c.op)) {
        parts.push(format!("i{}", CONST_DIV[i.parse::<usize>().unwrap()]));
    }
    parts.join(" ")
}

fn outcome(r: &Result<Value, String>) -> String {
    match r {
        Ok(Value::I64(v)) => format!("i {v}"),
        Ok(Value::F64(v)) => format!("f {} {}", v.to_bits(), num::repr_f64(*v)),
        Ok(Value::Bool(v)) => format!("b {}", *v as u8),
        Ok(v) => format!("? {v:?}"),
        Err(code) => format!("e {code}"),
    }
}

fn jit_outcome(code: &CompiledModule, c: &Case) -> Result<Value, String> {
    match code.call(&c.func, &c.args) {
        Ok(v) => Ok(v),
        Err(CallError::Runtime(e)) => {
            assert_eq!(e.line, 7, "{}: error line", c.func);
            Err(e.code().to_string())
        }
        Err(e) => panic!("{}: {e}", c.func),
    }
}

#[test]
fn numerics_match_cpython() {
    let n: usize = std::env::var("PTL_NUM_CASES").ok().and_then(|s| s.parse().ok()).unwrap_or(200_000);
    let seed: u64 = std::env::var("PTL_NUM_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x0bad_cafe);
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/py_numerics.py");
    let child = Command::new("python3").arg("-I").arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
    let Ok(mut child) = child else {
        eprintln!("numerics_match_cpython: python3 not found, skipped");
        return;
    };
    let cases = gen_cases(n, seed);
    let input: String = cases.iter().map(|c| py_line(c) + "\n").collect();
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(out.status.success(), "py_numerics.py failed");
    let want: Vec<&str> = std::str::from_utf8(&out.stdout).unwrap().lines().collect();
    assert_eq!(want.len(), cases.len());
    if let Ok(path) = std::env::var("PTL_NUM_DUMP") {
        // `case<TAB>expected` lines, for other implementations of the same numerics (R1b).
        let text: String = cases.iter().zip(&want).map(|(c, w)| format!("{}\t{w}\n", py_line(c))).collect();
        std::fs::write(&path, text).unwrap();
    }

    let m = build();
    let code = Jit::new().compile(&m).unwrap();
    let mut bad: HashMap<&str, (usize, String)> = HashMap::new();
    let mut per_op: HashMap<&str, usize> = HashMap::new();
    for (c, w) in cases.iter().zip(&want) {
        *per_op.entry(c.op).or_default() += 1;
        let j = outcome(&jit_outcome(&code, c));
        let r = refinterp::run(&m, &c.func, &c.args).0.map_err(|e| e.code().to_string());
        let r = outcome(&r);
        if j != *w || r != *w {
            let e = bad.entry(c.op).or_insert((0, String::new()));
            e.0 += 1;
            if e.1.is_empty() {
                e.1 = format!("{} -> python `{w}`, jit `{j}`, ref `{r}`", py_line(c));
            }
        }
    }
    eprintln!("numerics: {n} cases vs CPython, per op: {:?}", {
        let mut v: Vec<_> = per_op.into_iter().collect();
        v.sort();
        v
    });
    if !bad.is_empty() {
        let mut v: Vec<_> = bad.into_iter().collect();
        v.sort();
        let lines: Vec<String> = v.iter().map(|(op, (k, ex))| format!("{op}: {k} mismatches, e.g. {ex}")).collect();
        panic!("numerics differ from CPython:\n{}", lines.join("\n"));
    }
}
