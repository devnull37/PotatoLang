//! P4 acceptance measurements. Run with `cargo run --release --example p4_measure`.
//! HIR construction, lowering (including verification), and JIT compilation are separate.
//! Timings are best of seven and median; execution starts after compiling and a warm call.
#[cfg(feature = "jit")]
fn main() {
    use potatolang::{jit::lower_checked, yukon::check_typed_program};
    use ptl_jit::{Jit, OptLevel};
    use std::{process::Command, time::Instant};
    fn summary(mut xs: Vec<f64>) -> (f64, f64) {
        xs.sort_by(f64::total_cmp);
        (xs[0], xs[xs.len() / 2])
    }
    let source = include_str!("../tests/yukon_p4/perf.ptl");
    let start = Instant::now();
    let checked = check_typed_program(source, "perf.ptl");
    let frontend = start.elapsed().as_secs_f64() * 1000.;
    assert!(checked.ok(), "{:#?}", checked.diags);
    let mut lowering = Vec::new();
    for _ in 0..7 {
        let t = Instant::now();
        std::hint::black_box(lower_checked(&checked).unwrap());
        lowering.push(t.elapsed().as_secs_f64() * 1000.);
    }
    let (best, median) = summary(lowering);
    let lower = lower_checked(&checked).unwrap();
    let (native, total) = lower.coverage();
    assert!(native * 100 >= total * 90);
    println!("coverage={native}/{total}, frontend_ms={frontend:.3}, lower_best_ms={best:.3}, lower_median_ms={median:.3}");
    let start = Instant::now();
    let code = Jit::new()
        .with_opt_level(OptLevel::Speed)
        .compile(&lower.module)
        .unwrap();
    println!(
        "jit_compile_ms={:.3}, native_code_bytes={}",
        start.elapsed().as_secs_f64() * 1000.,
        code.code_size()
    );
    let mut native_times = Vec::new();
    for (name, n, expected) in [("fib", 32, 2178309), ("loop3m", 3_000_000, 315)] {
        assert_eq!(code.call_i64(name, &[n]).unwrap(), expected);
        let mut times = Vec::new();
        for _ in 0..7 {
            let t = Instant::now();
            assert_eq!(
                std::hint::black_box(code.call_i64(name, &[n]).unwrap()),
                expected
            );
            times.push(t.elapsed().as_secs_f64() * 1000.);
        }
        let (best, median) = summary(times);
        println!(
            "{name} native_best_ms={best:.3}, native_median_ms={median:.3}, output={expected}"
        );
        native_times.push((name, best));
    }
    let py = r#"
import sys,time,platform
print('python='+platform.python_version())
def fib(n):
    if n < 2:
        return n
    return fib(n-1)+fib(n-2)
def loop3m(n):
    acc=0
    for i in range(n):
        acc=(acc+i*7)%1000003
    return acc
for name,f,n,expected in [('fib',fib,32,2178309),('loop3m',loop3m,3000000,315)]:
    timings=[]
    for _ in range(7):
        start=time.perf_counter(); result=f(n);timings.append((time.perf_counter()-start)*1000)
        assert result==expected
    timings.sort(); print(name+'|'+str(timings[0])+'|'+str(timings[3])+'|'+str(result))
"#;
    let output = Command::new("python3")
        .args(["-c", py])
        .output()
        .expect("python3");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if line.starts_with("python=") {
            println!("{line}");
            continue;
        }
        let parts = line.split('|').collect::<Vec<_>>();
        let py_best: f64 = parts[1].parse().unwrap();
        let py_med: f64 = parts[2].parse().unwrap();
        let native = native_times
            .iter()
            .find(|(name, _)| *name == parts[0])
            .unwrap()
            .1;
        println!("{} python_best_ms={py_best:.3}, python_median_ms={py_med:.3}, speedup={:.2}x, output={}",parts[0],py_best/native,parts[3]);
    }
    for many_functions in [false, true] {
        let mut source = String::new();
        if many_functions {
            for k in 0..4000 {
                source.push_str(&format!(
                    "fn f{k}(n: int) -> int\n    var x = n\n    x += 1\n    return x\nend\n"
                ));
            }
        } else {
            source.push_str("fn compile_big(n: int) -> int\n    var x = n\n");
            for _ in 0..19996 {
                source.push_str("    x += 1\n");
            }
            source.push_str("    return x\nend\n");
        }
        assert_eq!(source.lines().count(), 20_000);
        let checked = check_typed_program(&source, "big.ptl");
        assert!(checked.ok());
        let mut times = Vec::new();
        for _ in 0..7 {
            let start = Instant::now();
            let lower = lower_checked(&checked).unwrap();
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            assert!(lower.fallback.is_empty());
            times.push(elapsed);
            std::hint::black_box(lower);
        }
        let (best, median) = summary(times);
        println!("compile_big_many_functions={many_functions}, lines=20000, lower_best_ms={best:.3}, lower_median_ms={median:.3}");
        assert!(best <= 20.0);
    }
}
#[cfg(not(feature = "jit"))]
fn main() {
    eprintln!("p4_measure requires --features jit");
}
