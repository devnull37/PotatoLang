use ptl_jit::{ir::{*, build::*}, Jit, OptLevel, RtCtx};
use std::{path::PathBuf, sync::atomic::{AtomicU64, Ordering}};
static NEXT: AtomicU64 = AtomicU64::new(0);
fn directory() -> PathBuf {
    let root = std::env::var_os("PTL_JIT_TEST_SCRATCH").or_else(|| std::env::var_os("CARGO_TARGET_DIR")).map(PathBuf::from)
        .unwrap_or_else(|| ptl_jit::cache::user_cache_dir().unwrap().join("ptl-targets/p7"));
    let p = root.join(format!("scratch/jit-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::create_dir_all(&p).unwrap(); p
}
fn module() -> Module {
    let mut m = Module::new();
    let mut f = Function::new("add", &[("x", Ty::I64)], Some(Ty::I64));
    f.body = vec![ret(add(var(f.param(0)),int(1)).at(9))]; m.add(f); m
}
#[test]
fn roundtrip_invalidation_and_corruption_are_safe_misses() {
    let dir = directory(); let m = module(); let mut jit = Jit::new(); jit.cache_dir = Some(dir.clone());
    assert!(jit.load_cached(&m).unwrap().is_none());
    let first = jit.compile(&m).unwrap(); assert!(!first.cache_hit());
    let cached = jit.compile(&m).unwrap(); assert!(cached.cache_hit());
    assert_eq!(cached.call_i64("add",&[41]).unwrap(),42);
    assert_eq!(cached.call_i64("add",&[i64::MAX]).unwrap_err().runtime().unwrap().line,9);
    assert!(jit.clone().with_opt_level(OptLevel::None).load_cached(&m).unwrap().is_none());
    let mut changed = m.clone(); changed.funcs[0].body = vec![ret(int(99))];
    assert!(jit.load_cached(&changed).unwrap().is_none());
    let mut changed = m.clone(); changed.funcs[0].body[0].line = 100;
    assert!(jit.load_cached(&changed).unwrap().is_none());
    let mut invalid = m.clone(); invalid.funcs[0].n_params = 100;
    assert!(matches!(jit.compile(&invalid), Err(ptl_jit::JitError::Verify { .. })));
    let mut changed = jit.clone(); changed.max_call_depth = Some(10);
    assert!(changed.load_cached(&m).unwrap().is_none());
    let path = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let mut corrupt = std::fs::read(&path).unwrap();
    let last = corrupt.len()-1; corrupt[last] ^= 1;
    std::fs::write(&path,&corrupt).unwrap();
    assert!(jit.load_cached(&m).unwrap().is_none());
    jit.compile(&m).unwrap();
    for p in std::fs::read_dir(&dir).unwrap() { std::fs::write(p.unwrap().path(), b"partial or corrupt cache").unwrap(); }
    assert!(!jit.compile(&m).unwrap().cache_hit());
    assert!(jit.compile(&m).unwrap().cache_hit());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn compact_keys_preserve_float_bits_and_all_ir_operands() {
    let dir = directory();
    let mut jit = Jit::new(); jit.cache_dir = Some(dir.clone());
    let mut m = Module::new();
    let mut f = Function::new("constant", &[], Some(Ty::F64));
    f.body = vec![ret(float(0.0))]; m.add(f);
    assert!(!jit.compile(&m).unwrap().cache_hit());
    assert!(jit.compile(&m).unwrap().cache_hit());
    m.funcs[0].body = vec![ret(float(-0.0))];
    assert!(jit.load_cached(&m).unwrap().is_none());
    let code = jit.compile(&m).unwrap();
    let cached = jit.compile(&m).unwrap(); assert!(cached.cache_hit());
    for code in [&code, &cached] {
        let Value::F64(value) = code.call("constant", &[]).unwrap() else { panic!("float result"); };
        assert_eq!(value.to_bits(), (-0.0f64).to_bits());
    }
    m.funcs[0].body = vec![ret(float(128.0))];
    assert!(jit.load_cached(&m).unwrap().is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn preferred_speed_probe_falls_back_and_then_reuses_speed_code() {
    let dir = directory(); let m = module();
    let mut jit = Jit::new().with_opt_level(OptLevel::None);
    jit.cache_dir = Some(dir.clone());
    let (first, speed) = jit.compile_with_cached_speed(&m).unwrap();
    assert!(!speed); assert!(!first.cache_hit());
    assert_eq!(first.call_i64("add", &[41]).unwrap(), 42);
    assert!(first.compile_time() >= first.cache_probe_time());
    let (cold_hit, speed) = jit.compile_with_cached_speed(&m).unwrap();
    assert!(!speed); assert!(cold_hit.cache_hit());
    assert_eq!(cold_hit.call_i64("add", &[41]).unwrap(), 42);
    jit.clone().with_opt_level(OptLevel::Speed).compile(&m).unwrap();
    let (speed_hit, speed) = jit.compile_with_cached_speed(&m).unwrap();
    assert!(speed); assert!(speed_hit.cache_hit());
    assert_eq!(speed_hit.call_i64("add", &[41]).unwrap(), 42);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scalar_update_keys_invalidate_each_operand_and_source_line() {
    let dir = directory(); let mut m = Module::new();
    let mut f = Function::new("update", &[("x",Ty::I64),("y",Ty::I64)],Some(Ty::I64));
    let x=f.param(0); let y=f.param(1);
    f.body=vec![assign(place(x,vec![]),add(var(x).at(7),int(1).at(8)).at(9)).at(10),ret(var(x))];
    m.add(f); let mut jit=Jit::new(); jit.cache_dir=Some(dir.clone());
    jit.compile(&m).unwrap();
    assert_eq!(jit.compile(&m).unwrap().call_i64("update",&[41,10]).unwrap(),42);
    for expr in [add(var(x).at(6),int(1).at(8)).at(9),add(var(x).at(7),int(2).at(8)).at(9),
        add(var(y).at(7),int(1).at(8)).at(9),sub(var(x).at(7),int(1).at(8)).at(9)] {
        let mut changed=m.clone(); changed.funcs[0].body[0]=assign(place(x,vec![]),expr).at(10);
        assert!(jit.load_cached(&changed).unwrap().is_none());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scalar_update_runs_preserve_mid_run_edits_and_fault_lines() {
    let dir=directory(); let mut m=Module::new();
    let mut f=Function::new("sequence",&[("x",Ty::I64)],Some(Ty::I64)); let x=f.param(0);
    for line in 20..28 {
        f.body.push(assign(place(x,vec![]),add(var(x).at(line),int(1).at(line)).at(line)).at(line));
    }
    f.body.push(ret(var(x))); m.add(f);
    let mut jit=Jit::new(); jit.cache_dir=Some(dir.clone());
    jit.compile(&m).unwrap(); let cached=jit.compile(&m).unwrap(); assert!(cached.cache_hit());
    assert_eq!(cached.call_i64("sequence",&[0]).unwrap(),8);
    assert_eq!(cached.call_i64("sequence",&[i64::MAX]).unwrap_err().runtime().unwrap().line,20);
    let mut changed=m.clone();
    changed.funcs[0].body[4]=assign(place(x,vec![]),add(var(x).at(24),int(2).at(24)).at(24)).at(24);
    assert!(jit.load_cached(&changed).unwrap().is_none());
    assert_eq!(jit.compile(&changed).unwrap().call_i64("sequence",&[0]).unwrap(),9);
    let mut changed=m.clone(); changed.funcs[0].body[4].line=25;
    assert!(jit.load_cached(&changed).unwrap().is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
extern "C" fn one(_: *mut RtCtx, x: i64) -> i64 { x + 1 }
extern "C" fn two(_: *mut RtCtx, x: i64) -> i64 { x + 2 }
#[test]
fn runtime_addresses_are_rebound_for_the_current_registry() {
    let dir = directory(); let mut m = Module::new();
    let h = m.import_host("increment", &[Ty::I64],Some(Ty::I64));
    let mut f = Function::new("increment", &[("x",Ty::I64)],Some(Ty::I64));
    f.body = vec![ret(host(h,vec![var(f.param(0))]))]; m.add(f);
    let mut jit = Jit::new(); jit.cache_dir=Some(dir.clone());
    unsafe { jit.register_host("increment",&[Ty::I64],Some(Ty::I64),one as *const u8); }
    assert_eq!(jit.compile(&m).unwrap().call_i64("increment",&[40]).unwrap(),41);
    unsafe { jit.register_host("increment",&[Ty::I64],Some(Ty::I64),two as *const u8); }
    let code = jit.compile(&m).unwrap(); assert!(code.cache_hit());
    assert_eq!(code.call_i64("increment",&[40]).unwrap(),42);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn background_compilation_returns_owned_code_without_executing_hosts() {
    let m=module(); let job=ptl_jit::background::submit(Jit::new(),m).unwrap();
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(10);
    let code=loop {
        if let Some(result)=job.poll() { break result.unwrap(); }
        assert!(std::time::Instant::now()<deadline); std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(code.call_i64("add",&[41]).unwrap(),42);
}
#[test]
fn concurrent_cache_writers_publish_complete_artifacts() {
    let dir=directory();
    let jobs=(0..2).map(|_| { let dir=dir.clone(); std::thread::spawn(move || {
        let mut jit=Jit::new(); jit.cache_dir=Some(dir);
        assert_eq!(jit.compile(&module()).unwrap().call_i64("add",&[41]).unwrap(),42);
    }) }).collect::<Vec<_>>();
    for job in jobs { job.join().unwrap(); }
    let mut jit=Jit::new(); jit.cache_dir=Some(dir.clone());
    assert!(jit.compile(&module()).unwrap().cache_hit());
    assert!(std::fs::read_dir(&dir).unwrap().all(|e| e.unwrap().path().extension().unwrap()=="ptlc"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cached_compound_returns_preserve_list_ownership() {
    let dir=directory(); let mut m=Module::new();
    let li=m.list_of(Ty::I64);
    let pair=m.record_type("Pair",&[("original",li),("changed",li)]);
    let mut f=Function::new("cow",&[("xs",li)],Some(pair));
    let xs=f.param(0); let ys=f.local("ys",li);
    f.body=vec![set(ys,var(xs)),assign(place(ys,vec![pi(int(0))]),int(99)),
        push(place(ys,vec![]),int(7)),ret(record(pair,vec![var(xs),var(ys)]))];
    m.add(f);
    let value_list=|xs: &[i64]| Value::List(xs.iter().copied().map(Value::I64).collect());
    let expected=Value::Rec(vec![value_list(&[1,2,3]),value_list(&[99,2,3,7])]);
    let mut jit=Jit::new();jit.cache_dir=Some(dir.clone());
    let first=jit.compile(&m).unwrap();
    assert_eq!(first.call("cow",&[value_list(&[1,2,3])]).unwrap(),expected);
    let cached=jit.compile(&m).unwrap();assert!(cached.cache_hit());
    assert_eq!(cached.call("cow",&[value_list(&[1,2,3])]).unwrap(),expected);
    // Different runtime-symbol uses in caller/callee must remain correct when
    // the speed inliner copies the callee's symbol global values.
    let mut bump=Function::new("bump",&[("xs",li)],Some(Ty::I64));
    let xs=bump.param(0);
    bump.body=vec![assign(place(xs,vec![pi(int(-1))]),int(0)),ret(index(var(xs),int(-1)))];
    let bump=m.add(bump);
    let mut caller=Function::new("caller",&[],Some(li));
    let xs=caller.local("xs",li);let n=caller.local("n",Ty::I64);
    caller.body=vec![set(xs,list(li,vec![int(5),int(6)])),set(n,call(bump,vec![var(xs)])),
        push(place(xs,vec![]),var(n)),ret(var(xs))];
    m.add(caller);
    assert_eq!(jit.compile(&m).unwrap().call("caller",&[]).unwrap(),value_list(&[5,6,0]));
    let cached=jit.compile(&m).unwrap();assert!(cached.cache_hit());
    assert_eq!(cached.call("caller",&[]).unwrap(),value_list(&[5,6,0]));
    std::fs::remove_dir_all(dir).unwrap();
}
