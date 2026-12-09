#[cfg(feature = "jit")]
fn main() {
    use potatolang::{jit::tier::Tiered, vm::yukon as compiler, yukon};
    use ptl_rt::{builtins::{Runtime, host::MemoryHost}, Value};
    use ptl_vm::{Outcome, Vm};
    use std::time::Instant;
    if let Some(file) = std::env::args().nth(1) {
        if file == "--step" { step_measure(); return; }
        let source = std::fs::read_to_string(&file).unwrap();
        let checked = yukon::check_typed_program(&source, &file);
        assert!(checked.ok(), "{:?}", checked.diags);
        let mut rt = Runtime::new(MemoryHost::default(), 0);
        ptl_tensor::copies::enable_copy_events(true);
        potatolang::jit::tier::run(&checked.hir, &source, &file, &mut rt, false).unwrap();
        let events = ptl_tensor::copies::take_copy_events();
        ptl_tensor::copies::enable_copy_events(false);
        let mut counts = std::collections::BTreeMap::new();
        for e in &events {
            let row = counts.entry((e.code, e.operation, e.reason)).or_insert((0usize, 0usize));
            row.0 += 1; row.1 += e.bytes;
        }
        println!("{file}: {}copy_notes={counts:?}", rt.host.output);
        return;
    }
    let source = "fn dispatch(x: tensor[f32, (N)], n: int) -> int\n    var i = 0\n    while i < n\n        let _unused = relu(x)\n        i += 1\n    end\n    return i\nend\nfn control(n: int) -> int\n    var i = 0\n    while i < n\n        i += 1\n    end\n    return i\nend\n";
    let checked = yukon::check_typed_program(source, "dispatch.ptl");
    assert!(checked.ok(), "{:?}", checked.diags);
    let program = compiler::compile_hir(&checked.hir, source, "dispatch.ptl").unwrap();
    let mut vm = Vm::new(&program);
    let tier = Tiered::new(&program, &checked.hir);
    let stats = tier.stats.clone();
    vm.native = Some(Box::new(tier));
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    vm.run(&mut rt).unwrap();
    let n = 200_000;
    let id = |name| program.functions.iter().position(|f| f.name == format!("fn {name}")).unwrap() as u32;
    for size in [0, 1] {
        let x = Value::from(ptl_tensor::Tensor::zeros_dtype(&[size], ptl_tensor::DType::F32));
        for (name, args) in [("dispatch", vec![x.clone(), Value::Int(n)]), ("control", vec![Value::Int(n)])] {
            vm.call_entry(id(name), &args, &mut rt).unwrap();
        }
        let mut samples = vec![];
        let mut kernel_samples = vec![];
        let mut dispatch_samples = vec![];
        for _ in 0..7 {
            let start = Instant::now();
            let out = vm.call_entry(id("control"), &[Value::Int(n)], &mut rt).unwrap();
            let control = start.elapsed().as_secs_f64();
            assert!(matches!(out, Outcome::Value(Value::Int(v)) if v == n));
            let start = Instant::now();
            let out = vm.call_entry(id("dispatch"), &[x.clone(), Value::Int(n)], &mut rt).unwrap();
            let dispatch = start.elapsed().as_secs_f64();
            assert!(matches!(out, Outcome::Value(Value::Int(v)) if v == n));
            let Value::Tensor(input) = &x else { unreachable!() };
            let start = Instant::now();
            for _ in 0..n {
                std::hint::black_box(input.raw().relu().unwrap());
            }
            let kernel = start.elapsed().as_secs_f64();
            samples.push((dispatch - control) * 1e6 / n as f64);
            kernel_samples.push(kernel * 1e6 / n as f64);
            dispatch_samples.push((dispatch - control - kernel) * 1e6 / n as f64);
        }
        let mut sorted = samples.clone(); sorted.sort_by(f64::total_cmp);
        println!("relu size={size} operations={n} overhead_plus_kernel_us best={:.6} median={:.6} raw={samples:?}", sorted[0], sorted[3]);
        let mut sorted_kernel = kernel_samples.clone(); sorted_kernel.sort_by(f64::total_cmp);
        let mut sorted_dispatch = dispatch_samples.clone(); sorted_dispatch.sort_by(f64::total_cmp);
        println!("relu size={size} direct_kernel_us best={:.6} median={:.6} raw={kernel_samples:?}", sorted_kernel[0], sorted_kernel[3]);
        println!("relu size={size} estimated_dispatch_us best={:.6} median={:.6} raw={dispatch_samples:?}", sorted_dispatch[0], sorted_dispatch[3]);
    }
    println!("native_stats={:?}", stats.borrow());
}
#[cfg(not(feature = "jit"))]
fn main() { eprintln!("m6_measure requires jit"); std::process::exit(2); }

#[cfg(feature = "jit")]
fn step_measure() {
    use potatolang::{jit::tier::Tiered, vm::yukon as compiler, yukon};
    use ptl_rt::{builtins::{Runtime, host::MemoryHost}, Value};
    use ptl_vm::Vm;
    let source = "fn forward(w: tensor[f32, (2, 2)], x: tensor[f32, (B, 2)]) -> tensor[f32, (B, 2)]\n    return tanh(x @ w)\nend\nfn loss(w: tensor[f32, (2, 2)], x: tensor[f32, (B, 2)], y: tensor[i64, (B)]) -> float\n    return cross_entropy(forward(w, x), y)\nend\nfn step(w: tensor[f32, (2, 2)], x: tensor[f32, (B, 2)], y: tensor[i64, (B)]) -> tensor[f32, (2, 2)]\n    return sgd(w, grad(loss)(w, x, y), lr=0.1)\nend\n";
    let checked = yukon::check_typed_program(source, "step.ptl");
    assert!(checked.ok(), "{:?}", checked.diags);
    let program = compiler::compile_hir(&checked.hir, source, "step.ptl").unwrap();
    let tier = Tiered::new(&program, &checked.hir);
    let stats = tier.stats.clone();
    let mut vm = Vm::new(&program); vm.native = Some(Box::new(tier));
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    vm.run(&mut rt).unwrap();
    let w = Value::from(ptl_tensor::Tensor::from_vec(vec![0.1f32, 0.2, -0.3, 0.4], &[2, 2]).unwrap());
    let x = Value::from(ptl_tensor::Tensor::ones_dtype(&[16, 2], ptl_tensor::DType::F32));
    let y = Value::from(ptl_tensor::Tensor::from_vec((0..16i64).map(|v| v % 2).collect(), &[16]).unwrap());
    let id = program.functions.iter().position(|f| f.name == "fn step").unwrap() as u32;
    vm.call_entry(id, &[w.clone(), x.clone(), y.clone()], &mut rt).unwrap();
    ptl_tensor::copies::enable_copy_events(true);
    vm.call_entry(id, &[w, x, y], &mut rt).unwrap();
    let events = ptl_tensor::copies::take_copy_events();
    ptl_tensor::copies::enable_copy_events(false);
    let bytes: usize = events.iter().map(|e| e.bytes).sum();
    println!("one warmed SGD step: P801 events={} copied_bytes={bytes}", events.len());
    for event in events { println!("{event:?}"); }
    println!("native_stats={:?}", stats.borrow());
}
