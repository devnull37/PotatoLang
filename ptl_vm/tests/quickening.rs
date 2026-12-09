use ptl_rt::{builtins::{host::MemoryHost, Runtime}, Func, FuncKind, Record, RecordType, Value};
use ptl_vm::{bytecode::*, quicken::Profile, Outcome, Vm};
use std::{cell::OnceCell, rc::Rc};
fn function(mut p: Proto) -> Function {
    p.spans = vec![Span { line: 3, col: 5, end_line: 3, end_col: 12 }; p.code.len()];
    let name = p.name.clone(); let code = OnceCell::new(); code.set(Rc::new(p)).unwrap();
    Function { name, file: "p2.ptl".into(), code, compile: Box::new(|| unreachable!()) }
}
fn program(p: Proto) -> Program { Program { functions: vec![function(p)], globals: vec![], entry: 0, tests: vec![] } }
fn eval(vm: &mut Vm, args: &[Value]) -> Result<Value, ptl_vm::VmFault> {
    match vm.call_entry(0,args,&mut Runtime::new(MemoryHost::default(),0))? {
        Outcome::Value(v) => Ok(v), _ => panic!("unexpected exit")
    }
}
fn binary(op: Binary) -> Program {
    program(Proto { name: "fn binary".into(), file: "p2.ptl".into(), source: "return a + b".into(),
        nregs: 3, params: vec!["a".into(),"b".into()], required: 2,
        locals: vec![("a".into(),0),("b".into(),1)],
        code: vec![Op::Binary(op,2,0,1),Op::Return(2)], ..Proto::default() })
}
#[test]
fn specialize_deopt_and_respecialize_without_changing_bytecode() {
    let p=binary(Binary::Add); let mut vm=Vm::new(&p);
    for _ in 0..12 { assert_eq!(eval(&mut vm,&[Value::Int(4),Value::Int(2)]).unwrap(),Value::Int(6)); }
    let proto=p.functions[0].get_ref().unwrap(); let cache=proto.adaptive.get().unwrap();
    assert!(matches!(cache.instruction(0),Op::IntAdd(..)));
    assert!(matches!(proto.code[0],Op::Binary(..)));
    assert_eq!(eval(&mut vm,&[Value::Float(1.5),Value::Int(2)]).unwrap(),Value::Float(3.5));
    assert!(matches!(cache.instruction(0),Op::Binary(..)));
    assert_eq!(cache.stats().1,1);
    for _ in 0..40 { eval(&mut vm,&[Value::str("a"),Value::str("b")]).unwrap(); }
    assert!(matches!(cache.instruction(0),Op::TextAdd(..)));
    assert_eq!(eval(&mut vm,&[Value::str("a"),Value::Int(2)]).unwrap(),Value::str("a2"));
    assert_eq!(cache.stats().1,2);
}
#[test]
fn quickened_faults_keep_exact_diagnostic_state() {
    for op in [Binary::Add,Binary::Sub,Binary::Mul,Binary::FloorDiv,Binary::Mod] {
        let p=binary(op); let mut fast=Vm::new(&p); let mut generic=Vm::new(&p); generic.quickening=false;
        for _ in 0..12 { eval(&mut fast,&[Value::Int(6),Value::Int(2)]).unwrap(); }
        let cases = [ [Value::Int(i64::MAX),Value::Int(2)], [Value::Int(i64::MIN),Value::Int(-1)],
            [Value::Int(2),Value::Int(0)], [Value::None,Value::Int(2)] ];
        for values in cases {
            let a=eval(&mut fast,&values); let b=eval(&mut generic,&values);
            match (a,b) {
                (Ok(a),Ok(b)) => assert_eq!(a,b),
                (Err(a),Err(b)) => {
                    assert_eq!(a.fault,b.fault); assert_eq!(a.span,b.span); assert_eq!(a.locals,b.locals);
                    assert_eq!(a.stack.len(),b.stack.len()); assert_eq!(a.stack[0].span,b.stack[0].span);
                }, (a,b) => panic!("{op:?}: {a:?} vs {b:?}"),
            }
        }
    }
}
#[test]
fn float_specialization_uses_shared_python_numeric_rules() {
    for op in [Binary::Add,Binary::Sub,Binary::Mul,Binary::Div,Binary::FloorDiv,Binary::Mod,Binary::Pow] {
        let p=binary(op); let mut fast=Vm::new(&p); let mut generic=Vm::new(&p); generic.quickening=false;
        for _ in 0..12 { eval(&mut fast,&[Value::Float(6.),Value::Float(2.)]).unwrap(); }
        assert!(p.functions[0].get_ref().unwrap().adaptive.get().unwrap().instruction(0).name().starts_with("Float"));
        for values in [[-7.,3.],[7.,-3.],[-0.,2.],[1.,0.],[f64::MAX,2.],[f64::INFINITY,2.],[f64::INFINITY,f64::INFINITY],[f64::NAN,1.]] {
            let args=values.map(Value::Float); let a=eval(&mut fast,&args); let b=eval(&mut generic,&args);
            match (a,b) {
                (Ok(Value::Float(a)),Ok(Value::Float(b))) => assert_eq!(a.to_bits(),b.to_bits(),"{op:?}"),
                (Ok(a),Ok(b)) => assert_eq!(a,b),
                (Err(a),Err(b)) => { assert_eq!(a.fault,b.fault); assert_eq!(a.span,b.span); },
                (a,b) => panic!("{op:?}: {a:?} vs {b:?}"),
            }
        }
    }
}
#[test]
fn cached_fields_guard_declaration_identity_and_keep_cow() {
    let p=program(Proto { nregs: 3, params: vec!["p".into(),"v".into()], required: 2,
        names: vec!["x".into()], code: vec![Op::SetAttr(0,0,1),Op::Attr(2,0,0),Op::Return(2)], ..Proto::default() });
    let a=Value::Record(Record::new(RecordType::new("P",&["x","y"]),vec![Value::Int(1),Value::Int(2)]).unwrap());
    let b=Value::Record(Record::new(RecordType::new("P",&["y","x"]),vec![Value::Int(3),Value::Int(4)]).unwrap());
    let mut vm=Vm::new(&p);
    for _ in 0..12 { assert_eq!(eval(&mut vm,&[a.clone(),Value::Int(9)]).unwrap(),Value::Int(9)); }
    let cache=p.functions[0].get_ref().unwrap().adaptive.get().unwrap();
    assert!(matches!(cache.instruction(0),Op::SetAttrCached(..)));
    assert!(matches!(cache.instruction(1),Op::AttrCached(..)));
    assert_eq!(eval(&mut vm,&[b,Value::Int(8)]).unwrap(),Value::Int(8));
    assert_eq!(cache.stats().1,2);
    let Value::Record(a)=a else { panic!() }; assert_eq!(a.get("x").unwrap(),&Value::Int(1));
    let missing=Value::Record(Record::new(RecordType::new("P",&["z"]),vec![Value::Int(1)]).unwrap());
    assert_eq!(eval(&mut vm,&[missing,Value::Int(3)]).unwrap_err().fault.code,"R206");
}
#[test]
fn global_cache_never_keeps_a_value_or_an_initialization_assumption() {
    let mut p=program(Proto { nregs: 2, code: vec![Op::GlobalGet(0,0),Op::Return(0)], ..Proto::default() });
    p.globals.push("g".into());
    p.functions.push(function(Proto { nregs: 1, params: vec!["g".into()],required:1,
        code:vec![Op::GlobalSet(0,0),Op::Return(0)], ..Proto::default() }));
    let mut vm=Vm::new(&p); let mut rt=Runtime::new(MemoryHost::default(),0);
    assert!(eval(&mut vm,&[]).is_err());
    vm.call_entry(1,&[Value::Int(1)],&mut rt).unwrap();
    for _ in 0..12 { assert_eq!(eval(&mut vm,&[]).unwrap(),Value::Int(1)); }
    assert!(matches!(p.functions[0].get_ref().unwrap().adaptive.get().unwrap().instruction(0),Op::GlobalCached(..)));
    vm.call_entry(1,&[Value::str("new")],&mut rt).unwrap(); assert_eq!(eval(&mut vm,&[]).unwrap(),Value::str("new"));
    // A different VM shares the executable code, but has its own uninitialized globals.
    assert!(eval(&mut Vm::new(&p),&[]).is_err());
}
#[test]
fn indirect_call_cache_guards_target_and_current_captures() {
    let mut p=program(Proto { nregs: 3, params: vec!["f".into(),"x".into()], required:2,
        calls:vec![Call { callee:Callee::Value(0),args:vec![(1,false)],kwargs:vec![],dst:2 }],
        code:vec![Op::Call(0),Op::Return(2)], ..Proto::default() });
    p.functions.push(function(Proto { nregs:1,params:vec!["x".into()],required:1,code:vec![Op::Return(0)],..Proto::default() }));
    p.functions.push(function(Proto { nregs:3,params:vec!["x".into()],required:1,capture_slots:vec![1],
        code:vec![Op::Binary(Binary::Add,2,0,1),Op::Return(2)],..Proto::default() }));
    let f=Value::Func(Func::new(FuncKind::User(1),"identity",vec![])); let mut vm=Vm::new(&p);
    for _ in 0..12 { assert_eq!(eval(&mut vm,&[f.clone(),Value::Int(7)]).unwrap(),Value::Int(7)); }
    let cache=p.functions[0].get_ref().unwrap().adaptive.get().unwrap(); assert!(matches!(cache.instruction(0),Op::CallUser(0,1)));
    for n in [3,5] {
        let f=Value::Func(Func::new(FuncKind::User(2),"lambda",vec![Value::Int(n)]));
        assert_eq!(eval(&mut vm,&[f,Value::Int(7)]).unwrap(),Value::Int(7+n));
    }
    assert_eq!(cache.stats().1,1);
    assert_eq!(eval(&mut vm,&[Value::Int(1),Value::Int(7)]).unwrap_err().fault.code,"R206");
}
#[test]
fn profiling_is_opt_in_and_pair_candidates_are_deterministic() {
    let p=binary(Binary::Add);let mut vm=Vm::new(&p); vm.profile=Some(Profile::default());
    for _ in 0..20 { eval(&mut vm,&[Value::Int(1),Value::Int(2)]).unwrap(); }
    let profile=vm.profile.as_ref().unwrap(); let pairs=profile.candidates(1);
    assert!(pairs.iter().any(|p|p.first=="IntAdd" && p.second=="Return"));
    assert!(!pairs.iter().any(|p|p.first=="Return"));
    assert_eq!(pairs,profile.candidates(1));
    assert!(Vm::new(&p).profile.is_none());
}

#[test]
fn seeded_scalar_differential_cases() {
    let mut seed=0x594b_4f4e_5032_u64;
    let mut next=|| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed };
    for op in [Binary::Add,Binary::Sub,Binary::Mul,Binary::FloorDiv,Binary::Mod,Binary::BitAnd,Binary::BitOr,Binary::BitXor] {
        let p=binary(op);let mut fast=Vm::new(&p); let mut generic=Vm::new(&p);generic.quickening=false;
        for _ in 0..12 {eval(&mut fast,&[Value::Int(6),Value::Int(2)]).unwrap();}
        for i in 0..12500 {
            let x=next() as i64; let y=next() as i64;
            let values=if i%11==0 {[Value::Float((x%10000) as f64/7.),Value::Int(y%31)]} else if i%17==0 {[Value::Int(x),Value::Int(0)]} else {[Value::Int(x),Value::Int(y)]};
            match (eval(&mut fast,&values),eval(&mut generic,&values)) {
                (Ok(a),Ok(b)) => assert_eq!(a,b,"{op:?}: {values:?}"),
                (Err(a),Err(b)) => {assert_eq!(a.fault,b.fault);assert_eq!(a.span,b.span);assert_eq!(a.locals,b.locals);},
                (a,b) => panic!("{op:?}: {values:?}: {a:?} vs {b:?}"),
            }
        }
    }
}
#[test]
fn comparison_sites_guard_int_float_and_text() {
    for op in [Compare::Eq,Compare::Ne,Compare::Lt,Compare::Le,Compare::Gt,Compare::Ge] {
        let p=program(Proto{nregs:3,params:vec!["a".into(),"b".into()],required:2,
            code:vec![Op::Compare(op,2,0,1),Op::Return(2)],..Proto::default()});
        let mut fast=Vm::new(&p);let mut generic=Vm::new(&p);generic.quickening=false;
        for values in [[Value::Int(2),Value::Int(3)],[Value::Float(-0.),Value::Float(0.)],[Value::str("😀"),Value::str("𐀀")]] {
            for _ in 0..100 {
                assert_eq!(eval(&mut fast,&values).unwrap(),eval(&mut generic,&values).unwrap());
            }
        }
        // Bool/int equality and None equality must fall back to structural semantics.
        for values in [[Value::Bool(true),Value::Int(1)],[Value::None,Value::None]] {
            match (eval(&mut fast,&values),eval(&mut generic,&values)) {
                (Ok(a),Ok(b))=>assert_eq!(a,b),
                (Err(a),Err(b))=>assert_eq!(a.fault,b.fault),
                (a,b)=>panic!("{op:?}: {a:?} vs {b:?}"),
            }
        }
    }
}
