#[cfg(feature = "jit")]
fn main() {
    use potatolang::{jit::tier::Tiered, vm::yukon as compiler, yukon};
    use ptl_rt::{builtins::{Runtime,host::MemoryHost},Value};
    use ptl_vm::{Outcome,Vm};
    use std::time::Instant;
    if std::env::args().any(|a| a == "--coverage") {
        std::env::set_var("PTL_JIT_STATS", "1");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        for file in ["bench/perf/p5/fib.ptl", "bench/perf/p5/loop3m.ptl", "bench/perf/p5/startup.ptl",
            "bench/speed/p5/fib.ptl", "bench/speed/p5/loops.ptl", "bench/speed/p5/strings.ptl", "bench/speed/p5/lists.ptl"] {
            let source = std::fs::read_to_string(root.join(file)).unwrap();
            let checked = yukon::check_typed_program(&source, file);
            assert!(checked.ok(), "{:?}", checked.diags);
            let mut rt = Runtime::new(MemoryHost::default(), 0);
            eprintln!("{file}:");
            // Use the public runner, including its top-level loop lifting.
            potatolang::jit::tier::run(&checked.hir, &source, file, &mut rt, false).unwrap();
            println!("{file}: stdout={:?}", rt.host.output);
        }
        return;
    }
    let numeric = "fn fib(n: int) -> int\n    if n < 2\n        return n\n    end\n    return fib(n - 1) + fib(n - 2)\nend\nfn loop3m(n: int) -> int\n    var i = 0\n    var acc = 0\n    while i < n\n        acc = (acc + i * 7) % 1000003\n        i += 1\n    end\n    return acc\nend\n";
    let mut cases = vec![("fib",numeric.to_string(),vec![Value::Int(32)],Value::Int(2178309)),("loop3m",numeric.to_string(),vec![Value::Int(3000000)],Value::Int(315))];
    let dir=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../bench/perf/p6");
    for (file,name,args,want) in [
        ("points","points",vec![Value::Int(10000000)],Value::Int(149999985000000)),
        ("sum_floats","sum_floats",vec![Value::Int(10000000)],Value::Float(6250004375000.0)),
        ("bounds","scan",vec![Value::list(vec![Value::Int(1);100000]),Value::Int(100)],Value::Int(10000000)),
        ("inline","inline_loop",vec![Value::Int(10000000)],Value::Int(150000055000000)),
    ] { cases.push((name,std::fs::read_to_string(dir.join(format!("{file}.ptl"))).unwrap(),args,want)); }
    for (name,source,args,want) in cases {
        let start=Instant::now();let checked=yukon::check_typed_program(&source,"measure.ptl");assert!(checked.ok(),"{:?}",checked.diags);
        let frontend=start.elapsed().as_secs_f64()*1000.;
        let start=Instant::now();let program=compiler::compile_hir(&checked.hir,&source,"measure.ptl").unwrap();let bytecode=start.elapsed().as_secs_f64()*1000.;
        let mut vm=Vm::new(&program);let tier=Tiered::new(&program,&checked.hir);let stats=tier.stats.clone();vm.native=Some(Box::new(tier));
        let mut rt=Runtime::new(MemoryHost::default(),0);
        let id=program.functions.iter().position(|f|f.name==format!("fn {name}")).unwrap() as u32;
        let start=Instant::now();let first=vm.call_entry(id,&args,&mut rt).unwrap();assert!(matches!(first,Outcome::Value(ref value) if value.py_eq(&want)));let first_ms=start.elapsed().as_secs_f64()*1000.;
        let mut samples=vec![];
        for _ in 0..7 { let start=Instant::now();let result=vm.call_entry(id,&args,&mut rt).unwrap();samples.push(start.elapsed().as_secs_f64()*1000.);assert!(matches!(result,Outcome::Value(ref value) if value.py_eq(&want))); }
        let mut sorted=samples.clone();sorted.sort_by(f64::total_cmp);
        println!("{name}: frontend_ms={frontend:.6} bytecode_ms={bytecode:.6} first_ms={first_ms:.6} warm_best_ms={:.6} warm_median_ms={:.6} raw_ms={samples:?} stats={:?}",sorted[0],sorted[3],stats.borrow());
    }
}
#[cfg(not(feature="jit"))]
fn main(){eprintln!("p6_measure requires jit");std::process::exit(2);}
