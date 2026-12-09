#![cfg(feature="jit")]
use potatolang::{jit::tier::Tiered, yukon, vm::yukon as compiler};
use ptl_rt::{builtins::{Runtime,host::MemoryHost},Value};
use ptl_vm::{Vm,Outcome};
use std::{path::PathBuf,sync::atomic::{AtomicU64,Ordering}};
static NEXT: AtomicU64=AtomicU64::new(0);
fn directory()->PathBuf {
    let root=std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from)
        .unwrap_or_else(|| ptl_jit::cache::user_cache_dir().unwrap().join("ptl-targets/p7"));
    let path=root.join(format!("scratch/cli-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::create_dir_all(&path).unwrap();path
}
fn cli(source:&str, cache:&std::path::Path, tier:&str)->std::process::Output {
    let file=cache.join("program.ptl");std::fs::write(&file,source).unwrap();
    std::process::Command::new(env!("CARGO_BIN_EXE_potato")).args(["run",file.to_str().unwrap(),"--tier",tier,"--json","--format","detailed"])
        .env("PTL_CODE_CACHE_DIR",cache).env("PTL_JIT_CACHE","1").env("PTL_JIT_STATS","1").env("PTL_JIT_THREADS","0").output().unwrap()
}
#[test]
fn fresh_process_cache_rebinds_strings_lists_calls_and_faults() {
    let dir=directory();
    for source in [
        "fn f(n: int) -> str\n    var xs = [1, 2, 3]\n    xs.append(n)\n    return f\"answer {xs[-1]}\"\nend\nprint(f(42))\n",
        "fn bad(n: int) -> int\n    var xs = [1, 2, 3]\n    xs.append(n)\n    return xs[99]\nend\nprint(bad(42))\n",
        "fn f(n: int) -> str\n    if n == 0\n        return \"Spud\"\n    end\n    return f(n - 1)\nend\nprint(f(2))\n",
    ] {
        let before=cli(source,&dir,"jit"); let after=cli(source,&dir,"jit"); let reference=cli(source,&dir,"vm");
        assert_eq!(before.status.code(),after.status.code()); assert_eq!(after.status.code(),reference.status.code());
        // JSON's timing and tier fields vary; compare diagnostic and output via the existing parser.
        for field in ["stdout","error","exit"] {
            let a=json::parse(std::str::from_utf8(&before.stdout).unwrap()).unwrap();
            let b=json::parse(std::str::from_utf8(&after.stdout).unwrap()).unwrap();
            let c=json::parse(std::str::from_utf8(&reference.stdout).unwrap()).unwrap();
            assert_eq!(a.get(field),b.get(field));assert_eq!(b.get(field),c.get(field));
        }
        let plain=std::process::Command::new(env!("CARGO_BIN_EXE_potato"))
            .args(["run",dir.join("program.ptl").to_str().unwrap(),"--tier","jit"])
            .env("PTL_CODE_CACHE_DIR",&dir).env("PTL_JIT_CACHE","1").env("PTL_JIT_STATS","1").env("PTL_JIT_THREADS","0").output().unwrap();
        assert!(String::from_utf8_lossy(&plain.stderr).contains("cache_hits: 1"),"{}",String::from_utf8_lossy(&plain.stderr));
    }
    // An edited constant with the same function shape must never reuse stale text.
    let out=cli("fn f() -> str\n    return \"new string\"\nend\nprint(f())\n",&dir,"jit");
    assert!(String::from_utf8_lossy(&out.stdout).contains("new string"));
    std::fs::remove_dir_all(dir).unwrap();
}
#[allow(dead_code)]
#[path="diag/json.rs"] mod json;
#[test]
fn background_tier_up_installs_at_safepoints_and_preserves_cow_and_osr() {
    let source="fn loop(n: int) -> int\n    var xs = [1, 2]\n    let copy = xs\n    var total = 0\n    for i in range(n)\n        xs[0] = i\n        total += xs[0]\n    end\n    return total + copy[0]\nend\n";
    let checked=yukon::check_typed_program(source,"p7.ptl");assert!(checked.ok(),"{:?}",checked.diags);
    let p=compiler::compile_hir(&checked.hir,source,"p7.ptl").unwrap();
    let id=p.functions.iter().position(|f|f.name=="fn loop").unwrap() as u32;
    let mut vm=Vm::new(&p);let tier=Tiered::new(&p,&checked.hir).with_background(true);let stats=tier.stats.clone();vm.native=Some(Box::new(tier));
    let mut runtime=Runtime::new(MemoryHost::default(),0);
    assert!(matches!(vm.call_entry(id,&[Value::Int(1_000_000)],&mut runtime).unwrap(),Outcome::Value(Value::Int(499999500001))));
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(10);
    while stats.borrow().speed_compiles==0 {
        assert!(std::time::Instant::now()<deadline);std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(matches!(vm.call_entry(id,&[Value::Int(2)],&mut runtime).unwrap(),Outcome::Value(Value::Int(2))));
    }
    let stats=stats.borrow();assert_eq!(stats.background_submitted,1);assert_eq!(stats.speed_compiles,1);assert!(stats.background_time>std::time::Duration::ZERO);
}

#[test]
fn asynchronous_osr_fault_replay_preserves_output_and_complete_diagnostics() {
    let dir=directory();
    let source="fn bad(n: int) -> int\n    var xs = [7]\n    for i in range(n)\n        xs[0] = i\n    end\n    print(\"once\")\n    return xs[n]\nend\nprint(bad(1000000))\n";
    let file=dir.join("program.ptl");std::fs::write(&file,source).unwrap();
    let execute=|tier:&str| std::process::Command::new(env!("CARGO_BIN_EXE_potato"))
        .args(["run",file.to_str().unwrap(),"--tier",tier,"--json","--format","detailed"])
        .env("PTL_CODE_CACHE_DIR",&dir).env("PTL_JIT_CACHE","1").env("PTL_JIT_THREADS","1").env("PTL_JIT_STATS","1").output().unwrap();
    let plain=std::process::Command::new(env!("CARGO_BIN_EXE_potato"))
        .args(["run",file.to_str().unwrap(),"--tier","jit"])
        .env("PTL_CODE_CACHE_DIR",&dir).env("PTL_JIT_CACHE","1").env("PTL_JIT_THREADS","1").env("PTL_JIT_STATS","1").output().unwrap();
    assert!(String::from_utf8_lossy(&plain.stderr).contains("background_submitted: 1"),"{}",String::from_utf8_lossy(&plain.stderr));
    let reference=execute("vm");let native=execute("jit");
    assert_eq!(native.status.code(),reference.status.code());
    let a=json::parse(std::str::from_utf8(&native.stdout).unwrap()).unwrap();
    let b=json::parse(std::str::from_utf8(&reference.stdout).unwrap()).unwrap();
    for field in ["stdout","error","exit"] {assert_eq!(a.get(field),b.get(field));}
    std::fs::remove_dir_all(dir).unwrap();
}
