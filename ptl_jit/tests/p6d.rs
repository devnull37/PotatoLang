//! P6d checked arithmetic: branch facts, widened loops and cache entry variants.
use ptl_jit::{ir::{*, build::*}, CallError, Jit, OptLevel};

fn same(m: &Module, name: &str, inputs: &[i64]) {
    for opt in [OptLevel::None, OptLevel::Speed] {
        for osr in [false, true] {
            let mut jit = Jit::new().with_opt_level(opt); jit.osr = osr;
            let code = jit.compile(m).unwrap();
            for x in inputs {
                let expected = ptl_jit::refinterp::run(m, name, &[Value::I64(*x)]).0;
                let actual = code.call(name, &[Value::I64(*x)]);
                match (expected, actual) {
                    (Ok(a), Ok(b)) => assert_eq!(a,b,"{name}({x}), {opt:?}, osr={osr}"),
                    (Err(a), Err(CallError::Runtime(b))) => assert_eq!((a.kind,a.line),(b.kind,b.line),"{name}({x})"),
                    (a,b) => panic!("{name}({x}): {a:?} != {b:?}"),
                }
            }
        }
    }
}

#[test]
fn branch_guards_keep_extreme_inputs_and_fault_sites_exact() {
    let mut m=Module::new();
    let mut f=Function::new("guard",&[("x",Ty::I64)],Some(Ty::I64)); let x=f.param(0);
    f.body=vec![if_(lt(var(x),int(2)),vec![ret(var(x))],vec![]),
                ret(add(sub(var(x),int(2)),int(3)).at(9)).at(9)]; m.add(f);
    same(&m,"guard",&[i64::MIN,-1,0,1,2,3,i64::MAX-1,i64::MAX]);
    // A comparison saved before a mutation describes the old value.
    let mut f=Function::new("stale",&[("x",Ty::I64)],Some(Ty::I64)); let x=f.param(0); let c=f.local("$tmp_cond",Ty::Bool);
    f.body=vec![set(c,ge(var(x),int(2))),set(x,int(i64::MIN)),
                if_(var(c),vec![ret(sub(var(x),int(2)).at(12)).at(12)],vec![ret(int(0))])]; m.add(f);
    same(&m,"stale",&[1,2,i64::MAX]);
    let mut f=Function::new("saved_operand",&[("x",Ty::I64)],Some(Ty::I64));let x=f.param(0);let t=f.local("$cmpfirst",Ty::I64);
    f.body=vec![set(t,var(x)),if_(lt(var(t),int(2)),vec![ret(var(x))],vec![]),ret(sub(var(x),int(2)).at(13)).at(13)];m.add(f);
    same(&m,"saved_operand",&[i64::MIN,-1,1,2,i64::MAX]);
    let mut f=Function::new("saved_stale",&[("x",Ty::I64)],Some(Ty::I64));let x=f.param(0);let t=f.local("$cmpfirst",Ty::I64);let c=f.local("condition",Ty::Bool);
    f.body=vec![set(t,var(x)),set(c,ge(var(t),int(2))),set(x,int(i64::MIN)),
        if_(var(c),vec![ret(sub(var(x),int(2)).at(13)).at(13)],vec![ret(int(0))])];m.add(f);
    same(&m,"saved_stale",&[1,2,i64::MAX]);
    // Branch facts cannot leak into their sibling or a join.
    let mut f=Function::new("join",&[("x",Ty::I64)],Some(Ty::I64)); let x=f.param(0);
    f.body=vec![if_(ge(var(x),int(0)),vec![set(x,int(1))],vec![]),ret(sub(var(x),int(1)).at(14)).at(14)]; m.add(f);
    same(&m,"join",&[i64::MIN,-1,0,i64::MAX]);
}

#[test]
fn loop_widening_and_mutations_keep_later_iteration_overflow() {
    let mut m=Module::new();
    let mut f=Function::new("grow",&[("n",Ty::I64)],Some(Ty::I64)); let n=f.param(0); let i=f.local("i",Ty::I64); let x=f.local("x",Ty::I64);
    f.body=vec![set(x,int(1)),for_range(i,int(0),var(n),vec![set(x,mul(var(x),int(2)).at(7)).at(7)]),ret(var(x))]; m.add(f);
    same(&m,"grow",&[-1,0,1,5,61,62,63,64]);
    let mut f=Function::new("count",&[("n",Ty::I64)],Some(Ty::I64)); let n=f.param(0); let k=f.local("k",Ty::I64);
    f.body=vec![set(k,var(n)),while_(lt(var(k),int(50)),vec![set(k,add(var(k),int(1)).at(8)).at(8)]),ret(var(k))]; m.add(f);
    same(&m,"count",&[0,1,49,50,51,i64::MAX]);
    // A continue bypasses the ordinary tail; forgetting modified facts is required.
    let mut f=Function::new("continue",&[("n",Ty::I64)],Some(Ty::I64)); let n=f.param(0); let i=f.local("i",Ty::I64); let x=f.local("x",Ty::I64);
    f.body=vec![set(x,int(i64::MAX-1)),for_range(i,int(0),var(n),vec![set(x,add(var(x),int(1)).at(11)).at(11),cont()]),ret(var(x))]; m.add(f);
    same(&m,"continue",&[0,1,2,3]);
}

#[test]
fn positive_and_negative_additions_still_check_the_boundaries() {
    let mut m=Module::new();
    for (name,guard,op) in [("positive",BinOp::Ge,BinOp::Add),("negative",BinOp::Le,BinOp::Add),
                           ("subtract_positive",BinOp::Ge,BinOp::Sub),("subtract_negative",BinOp::Le,BinOp::Sub)] {
        let mut f=Function::new(name,&[("x",Ty::I64),("y",Ty::I64)],Some(Ty::I64));
        let (x,y)=(f.param(0),f.param(1));
        f.body=vec![if_(bin(guard,var(y),int(0)),vec![ret(bin(op,var(x),var(y)).at(17)).at(17)],vec![ret(int(0))])]; m.add(f);
    }
    for opt in [OptLevel::None,OptLevel::Speed] {
        let code=Jit::new().with_opt_level(opt).compile(&m).unwrap();
        for f in &m.funcs { for x in [i64::MIN,i64::MIN+1,-1,0,1,i64::MAX-1,i64::MAX] { for y in [i64::MIN,-2,-1,0,1,2,i64::MAX] {
            let args=[Value::I64(x),Value::I64(y)];
            let expected=ptl_jit::refinterp::run(&m,&f.name,&args).0;
            match (expected,code.call(&f.name,&args)) {
                (Ok(a),Ok(b))=>assert_eq!(a,b),
                (Err(a),Err(CallError::Runtime(b)))=>assert_eq!((a.kind,a.line),(b.kind,b.line)),
                (a,b)=>panic!("{}({x},{y}): {a:?} != {b:?}",f.name),
            }
        } } }
    }
}

#[test]
fn positive_constant_multiplication_preserves_first_overflow() {
    let mut m=Module::new();
    for k in [0,1,2,3,7,1<<40,i64::MAX,-1,-2,i64::MIN] {
        let mut f=Function::new(format!("mul{k}"),&[("x",Ty::I64)],Some(Ty::I64)); let x=f.param(0);
        f.body=vec![if_(lt(var(x),int(0)),vec![ret(int(0))],vec![]),ret(mul(var(x),int(k)).at(20)).at(20)];
        let name=f.name.clone(); m.add(f);
        same(&m,&name,&[i64::MIN,-1,0,1,2,3,i64::MAX/7,i64::MAX/3,i64::MAX/2,i64::MAX/2+1,i64::MAX]);
        let mut f=Function::new(format!("any{k}"),&[("x",Ty::I64)],Some(Ty::I64));let x=f.param(0);
        f.body=vec![ret(mul(var(x),int(k)).at(21)).at(21)];let name=f.name.clone();m.add(f);
        same(&m,&name,&[i64::MIN,i64::MIN+1,i64::MIN/7-1,i64::MIN/7,-2,-1,0,1,2,
            i64::MAX/7,i64::MAX/7+1,i64::MAX/3,i64::MAX/2,i64::MAX/2+1,i64::MAX]);
    }
}

#[test]
fn warm_entry_artifact_is_separate_from_live_osr_replacement() {
    let dir=std::env::temp_dir().join(format!("p6d-cache-{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut m=Module::new();
    let mut f=Function::new("sum",&[("n",Ty::I64)],Some(Ty::I64));
    let n=f.param(0);let i=f.local("i",Ty::I64);let total=f.local("total",Ty::I64);
    let li=m.list_of(Ty::F64);let xs=f.local("xs",li);let t=f.local("t",Ty::F64);
    f.body=vec![set(xs,list(li,vec![float(1.0)])),for_range(i,int(0),var(n),vec![
        set(total,add(var(total),var(i))),set(t,add(var(t),index(var(xs),int(0))))]),ret(var(total))];m.add(f);
    let mut cold=Jit::new().with_opt_level(OptLevel::None);cold.osr=true;cold.cache_dir=Some(dir.clone());
    let (code,warm)=cold.compile_with_cached_speed(&m).unwrap();
    assert!(!warm);assert_eq!(code.call_i64("sum",&[10]).unwrap(),45);
    let osr=cold.clone().with_opt_level(OptLevel::Speed);
    let replacement=osr.compile(&m).unwrap();
    let (entry,warm)=cold.compile_with_cached_speed(&m).unwrap();assert!(warm);
    assert_eq!(entry.call_i64("sum",&[10]).unwrap(),45);
    let mut normal=osr.clone();normal.osr=false;
    assert!(normal.load_cached(&m).unwrap().is_some(),"warm entry variant must persist independently");
    assert!(osr.load_cached(&m).unwrap().is_some(),"keep the OSR artifact for cold-to-speed transfers");
    assert!(entry.code_size()<replacement.code_size(),"warm entry should omit snapshot dispatch");
    let (hit,warm)=cold.compile_with_cached_speed(&m).unwrap();assert!(warm);assert!(hit.cache_hit());
    assert_eq!(hit.call_i64("sum",&[10]).unwrap(),45);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn repeated_bounds_facts_do_not_cross_branches_or_changed_lengths() {
    let mut m=Module::new();let li=m.list_of(Ty::I64);
    let mut f=Function::new("branch",&[("i",Ty::I64)],Some(Ty::I64));let i=f.param(0);let xs=f.local("xs",li);let total=f.local("total",Ty::I64);
    f.body=vec![set(xs,list(li,vec![int(3),int(5)])),
        if_(lt(var(i),int(0)),vec![set(total,index(var(xs),var(i)).at(30)).at(30)],vec![]),
        ret(add(var(total),index(var(xs),var(i)).at(31)).at(31)).at(31)];m.add(f);
    same(&m,"branch",&[-3,-2,-1,0,1,2,3]);
    let mut f=Function::new("shrink",&[("i",Ty::I64)],Some(Ty::I64));let i=f.param(0);let xs=f.local("xs",li);let t=f.local("t",Ty::I64);
    f.body=vec![set(xs,list(li,vec![int(3),int(5)])),set(t,index(var(xs),var(i)).at(32)).at(32),
                pop(place(xs,vec![]),None),ret(add(var(t),index(var(xs),var(i)).at(33)).at(33)).at(33)];m.add(f);
    same(&m,"shrink",&[-3,-2,-1,0,1,2,3]);
    let mut f=Function::new("repeat",&[("n",Ty::I64)],Some(Ty::I64));let n=f.param(0);let xs=f.local("xs",li);let i=f.local("i",Ty::I64);let t=f.local("t",Ty::I64);
    f.body=vec![set(xs,list(li,vec![int(3),int(5)])),for_range(i,int(-2),var(n),vec![
        set(t,add(var(t),index(var(xs),var(i)).at(34)).at(34)).at(34),
        assign(place(xs,vec![pi(var(i))]),add(index(var(xs),var(i)).at(35),int(1)).at(35)).at(35),
        set(t,add(var(t),index(var(xs),var(i)).at(36)).at(36)).at(36)]),ret(var(t))];m.add(f);
    same(&m,"repeat",&[-3,-2,-1,0,1,2,3]);
}
