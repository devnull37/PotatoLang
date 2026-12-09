//! Benchmarks: fib(35), a 100M-iteration integer loop and a 100M-iteration float loop, built as
//! IR, JIT-compiled and run. Run with `cargo run --release --example bench`.
//! Compare with `bench/run.sh` (C with gcc -O2, and python3).

use std::time::{Duration, Instant};

use ptl_jit::ir::build::*;
use ptl_jit::ir::*;
use ptl_jit::{refinterp, Jit};

fn build(m: &mut Module, suffix: &str) {
    // fn fib(n: i64) -> i64: if n < 2: return n; return fib(n-1) + fib(n-2)
    let fib = m.add(Function::new(format!("fib{suffix}"), &[("n", Ty::I64)], Some(Ty::I64)));
    let f = m.func_mut(fib);
    let n = f.param(0);
    f.body = vec![
        if_(lt(var(n), int(2)).at(2), vec![ret(var(n)).at(3)], vec![]).at(2),
        ret(add(call(fib, vec![sub(var(n), int(1)).at(4)]).at(4), call(fib, vec![sub(var(n), int(2)).at(4)]).at(4)).at(4)).at(4),
    ];

    // fn intloop(n: i64) -> i64: s = 0; for i in 0..n: s = s + (i * i) % 7 + i; return s
    let mut f = Function::new(format!("intloop{suffix}"), &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let s = f.local("s", Ty::I64);
    let i = f.local("i", Ty::I64);
    f.body = vec![
        set(s, int(0)).at(7),
        for_range(i, int(0), var(n), vec![set(s, add(add(var(s), rem(mul(var(i), var(i)).at(9), int(7)).at(9)).at(9), var(i)).at(9)).at(9)]).at(8),
        ret(var(s)).at(10),
    ];
    m.add(f);

    // fn floatloop(n: i64) -> f64: Leibniz pi: s += sign / (2i + 1); sign = -sign; return 4s
    let mut f = Function::new(format!("floatloop{suffix}"), &[("n", Ty::I64)], Some(Ty::F64));
    let n = f.param(0);
    let s = f.local("s", Ty::F64);
    let sign = f.local("sign", Ty::F64);
    let i = f.local("i", Ty::I64);
    f.body = vec![
        set(sign, float(1.0)).at(13),
        for_range(
            i,
            int(0),
            var(n),
            vec![
                set(s, add(var(s), div(var(sign), add(mul(float(2.0), to_float(var(i))).at(15), float(1.0)).at(15)).at(15)).at(15)).at(15),
                set(sign, un(UnOp::Neg, var(sign))).at(16),
            ],
        )
        .at(14),
        ret(mul(float(4.0), var(s)).at(17)).at(17),
    ];
    m.add(f);
}

fn best_of<T>(runs: usize, mut f: impl FnMut() -> T) -> (T, Duration) {
    let mut best = Duration::MAX;
    let mut out = None;
    for _ in 0..runs {
        let t = Instant::now();
        let r = f();
        best = best.min(t.elapsed());
        out = Some(r);
    }
    (out.unwrap(), best)
}

fn main() {
    let runs: usize = std::env::var("RUNS").ok().and_then(|s| s.parse().ok()).unwrap_or(5);
    let mut m = Module::new();
    build(&mut m, "");

    let jit = Jit::new();
    let t = Instant::now();
    let code = jit.compile(&m).unwrap();
    let cold = t.elapsed();
    let (_, warm) = best_of(5, || jit.compile(&m).unwrap());
    println!("compile (3 functions): cold {:.3} ms, warm best {:.3} ms, {} bytes of code", ms(cold), ms(warm), code.code_size());

    // Larger module: 100 copies of the three functions = 300 functions.
    let mut big = Module::new();
    for k in 0..100 {
        build(&mut big, &format!("_{k}"));
    }
    let (bc, bt) = best_of(3, || jit.compile(&big).unwrap());
    let jit0 = Jit::new().with_opt_level(ptl_jit::OptLevel::None);
    let (_, bt0) = best_of(3, || jit0.compile(&big).unwrap());
    println!("compile (300 functions, opt_level=none): best {:.2} ms = {:.1} us/function", ms(bt0), bt0.as_secs_f64() * 1e6 / 300.0);
    println!("compile (300 functions): best {:.2} ms = {:.1} us/function, {} bytes", ms(bt), bt.as_secs_f64() * 1e6 / 300.0, bc.code_size());

    let (r, t) = best_of(runs, || code.call_i64("fib", &[35]).unwrap());
    println!("fib(35)            = {r:<22} jit {:8.1} ms", ms(t));
    let mut jd = Jit::new();
    jd.max_call_depth = Some(3000);
    let coded = jd.compile(&m).unwrap();
    let (_, t) = best_of(runs, || coded.call_i64("fib", &[35]).unwrap());
    println!("fib(35) with exact depth limit (max_call_depth=3000): jit {:8.1} ms", ms(t));
    let (r, t) = best_of(runs, || code.call_i64("intloop", &[100_000_000]).unwrap());
    println!("intloop(100M)      = {r:<22} jit {:8.1} ms", ms(t));
    let (r, t) = best_of(runs, || code.call("floatloop", &[Value::I64(100_000_000)]).unwrap());
    let Value::F64(r) = r else { unreachable!() };
    println!("floatloop(100M)    = {r:<22.17} jit {:8.1} ms", ms(t));

    // The reference tree-walking interpreter, for scale (smaller inputs, extrapolated).
    if std::env::var("SKIP_REF").is_err() {
        let (_, t) = best_of(1, || refinterp::run(&m, "fib", &[Value::I64(27)]));
        println!("refinterp fib(27): {:.1} ms (fib(35) is ~47x more calls: ~{:.0} ms)", ms(t), ms(t) * 46.98);
        let (_, t) = best_of(1, || refinterp::run(&m, "intloop", &[Value::I64(2_000_000)]));
        println!("refinterp intloop(2M): {:.1} ms (x50 for 100M: ~{:.0} ms)", ms(t), ms(t) * 50.0);
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}
