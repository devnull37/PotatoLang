//! P2 checks both executable modes against the same source and interpreter.
use potatolang::{vm::yukon, yukon::check_program};
use ptl_rt::builtins::{host::MemoryHost, Runtime};
fn compare(source: &str) {
    let checked=check_program(source,"p2.ptl");
    let program=yukon::compile(&checked,source,"p2.ptl").unwrap_or_else(|d| panic!("{}",d.one_line()));
    let mut interp=potatolang::interp::yukon::Interpreter::new(MemoryHost::default(),Default::default());
    let reference=interp.run_checked(checked,source,"p2.ptl");
    for enabled in [false,true] {
        let mut vm=ptl_vm::Vm::new(&program);vm.quickening=enabled;
        let mut rt=Runtime::new(MemoryHost::default(),0);
        let result=vm.run(&mut rt).map_err(|e|yukon::diagnostic(e,source));
        assert_eq!(result,reference,"quickening={enabled}");
        assert_eq!(rt.host.output,interp.runtime.host.output,"quickening={enabled}");
    }
}
#[test]
fn changing_scalar_kinds_and_closure_values() {
    compare("fn add(a: Any, b: Any)\n    return a + b\nend\nfor i in range(30)\n    print(add(i, 1))\nend\nprint(add(1.5, 2), add(\"x\", 2), add([1], [2]))\nfor i in range(30)\n    print(add(1.5, 2.5))\nend\nprint(add(3, 4))\nfn apply(f, x)\n    return f(x)\nend\nfn identity(x)\n    return x\nend\nfor i in range(30)\n    print(apply(identity, i))\nend\nfor i in range(3)\n    let f = lambda x: x + i\n    print(apply(f, 7))\nend\n");
}
#[test]
fn field_cache_global_changes_and_value_semantics() {
    compare("type P(x, y)\ntype Q(y, x)\nvar g = P(1, 2)\nfn field(p: Any)\n    return p.x\nend\nfn read_global()\n    return g.x\nend\nfor i in range(30)\n    print(field(g), read_global())\nend\nlet old = g\ng.x = 9\nprint(field(g), read_global(), old.x, field(Q(5, 8)))\n");
}
#[test]
fn warmed_sites_keep_runtime_diagnostics() {
    compare("fn add(a: Any, b: Any)\n    return a + b\nend\nfor i in range(30)\n    print(add(i, 1))\nend\nprint(add(9223372036854775807, 1))\n");
    compare("fn quotient(a: Any, b: Any)\n    return a // b\nend\nfor i in range(30)\n    print(quotient(i, 2))\nend\nprint(quotient(1, 0))\n");
}
#[test]
fn corpus_quickened_and_generic_modes_match() {
    fn files(dir:&std::path::Path,out:&mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path=entry.unwrap().path();
            if path.is_dir(){files(&path,out)}else if path.extension().is_some_and(|x|x=="ptl"){out.push(path)}
        }
    }
    let mut paths=vec![]; files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/yukon"),&mut paths); paths.sort();
    for path in paths {
        let source=std::fs::read_to_string(&path).unwrap(); let file=path.to_str().unwrap();
        let checked=check_program(&source,file);
        let Ok(program)=yukon::compile(&checked,&source,file) else {continue};
        let input=std::fs::read_to_string(path.with_extension("in")).unwrap_or_default();
        let mut expected=None;
        for enabled in [false,true] {
            let mut vm=ptl_vm::Vm::new(&program);vm.quickening=enabled;
            let mut rt=Runtime::new(MemoryHost::new(&input),0);
            let result=vm.run(&mut rt).map_err(|e|yukon::diagnostic(e,&source));
            let actual=(result,rt.host.output);
            if let Some(expected)=&expected {assert_eq!(&actual,expected,"{}",path.display())}else{expected=Some(actual)}
        }
    }
}
/// Prints measured adjacent pairs for the P2 fusion hook without affecting normal runs.
#[test]
#[ignore = "development instruction profiling"]
fn profile_fib_pairs() {
    let source=std::fs::read_to_string("../ptl_vm/bench/fib.ptl").unwrap().replace("fib(32)","fib(20)");
    let checked=check_program(&source,"fib.ptl"); let program=yukon::compile(&checked,&source,"fib.ptl").unwrap();
    let mut vm=ptl_vm::Vm::new(&program);vm.profile=Some(Default::default());
    vm.run(&mut Runtime::new(MemoryHost::default(),0)).unwrap();
    for pair in vm.profile.as_ref().unwrap().candidates(100) {println!("{} -> {}: {}",pair.first,pair.second,pair.count)}
}
