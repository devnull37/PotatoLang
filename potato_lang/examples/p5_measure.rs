#[cfg(feature = "jit")]
fn main() {
    use potatolang::{jit::tier::Tiered, vm::yukon as compiler, yukon};
    use ptl_rt::{builtins::{Runtime,host::MemoryHost},Value};
    use ptl_vm::{Outcome,Vm};
    use std::time::Instant;
    let source = "fn fib(n)\n    if n < 2\n        return n\n    end\n    return fib(n - 1) + fib(n - 2)\nend\nfn loop3m(n)\n    var i = 0\n    var acc = 0\n    while i < n\n        acc = (acc + i * 7) % 1000003\n        i += 1\n    end\n    return acc\nend\nprint(fib(0))\nprint(loop3m(0))\n";
    let start=Instant::now();
    let checked=yukon::check_typed_program(source,"measure.ptl");assert!(checked.ok());
    let frontend=start.elapsed().as_secs_f64()*1000.;
    let start=Instant::now();let program=compiler::compile_hir(&checked.hir,source,"measure.ptl").unwrap();
    let bytecode=start.elapsed().as_secs_f64()*1000.;
    let mut vm=Vm::new(&program);let tier=Tiered::new(&program,&checked.hir);let stats=tier.stats.clone();vm.native=Some(Box::new(tier));
    let mut rt=Runtime::new(MemoryHost::default(),0);
    println!("frontend_ms={frontend:.6} bytecode_entry_ms={bytecode:.6}");
    for (name,n,want) in [("fib",32,2178309),("loop3m",3000000,315)] {
        let id=program.functions.iter().position(|f|f.name==format!("fn {name}")).unwrap() as u32;
        let start=Instant::now();let first=vm.call_entry(id,&[Value::Int(n)],&mut rt).unwrap();
        assert!(matches!(first,Outcome::Value(Value::Int(v)) if v==want));
        let first_ms=start.elapsed().as_secs_f64()*1000.;
        let mut samples=vec![];
        for _ in 0..7{let start=Instant::now();let r=vm.call_entry(id,&[Value::Int(n)],&mut rt).unwrap();samples.push(start.elapsed().as_secs_f64()*1000.);assert!(matches!(r,Outcome::Value(Value::Int(v)) if v==want));}
        let mut sorted=samples.clone();sorted.sort_by(f64::total_cmp);
        println!("{name}: first_call_ms={first_ms:.6} warm_best_ms={:.6} warm_median_ms={:.6} raw_warm_ms={samples:?}",sorted[0],sorted[3]);
    }
    println!("tier_stats={:?}",stats.borrow());
}
#[cfg(not(feature="jit"))]
fn main(){eprintln!("p5_measure requires jit");std::process::exit(2);}
