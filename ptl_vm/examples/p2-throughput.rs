//! VM-only throughput probe using P1's fib register layout; CLI gates use bench/p2.py.
use ptl_rt::{builtins::{host::MemoryHost, Runtime}, Value};
use ptl_vm::{bytecode::*, Outcome, Vm};
use std::{cell::OnceCell, rc::Rc, time::Instant};
fn main() {
    let proto=Proto { name:"fn fib".into(),nregs:8,params:vec!["n".into()],required:1,
        constants:vec![Value::Int(2),Value::Int(1),Value::None],
        code:vec![Op::Const(1,0),Op::Compare(Compare::Lt,2,0,1),Op::Branch(2,false,5),
            Op::Return(0),Op::Jump(5),Op::Clear(1,3),Op::Const(1,1),
            Op::Binary(Binary::Sub,2,0,1),Op::Call(0),Op::Const(4,0),
            Op::Binary(Binary::Sub,5,0,4),Op::Call(1),Op::Binary(Binary::Add,7,3,6),
            Op::Return(7),Op::Clear(1,8),Op::Const(1,2),Op::Return(1)],
        calls:vec![Call{callee:Callee::Direct(0),args:vec![(2,false)],kwargs:vec![],dst:3},
            Call{callee:Callee::Direct(0),args:vec![(5,false)],kwargs:vec![],dst:6}],
        ..Proto::default() };
    let code=OnceCell::new();code.set(Rc::new(proto)).unwrap();
    let p=Program {functions:vec![Function{name:"fn fib".into(),file:"fib.ptl".into(),code,
        compile:Box::new(||unreachable!())}],globals:vec![],entry:0,tests:vec![]};
    let repetitions=std::env::args().nth(1).and_then(|s|s.parse().ok()).unwrap_or(7);
    for i in 0..repetitions {
        for enabled in if i%2==0 {[false,true]}else{[true,false]} {
            let mut vm=Vm::new(&p);vm.quickening=enabled;
            let cpu_start=cpu_ticks();
            let start=Instant::now();let result=vm.call_entry(0,&[Value::Int(32)],&mut Runtime::new(MemoryHost::default(),0)).unwrap();
            assert!(matches!(result,Outcome::Value(Value::Int(2178309))));
            println!("{{\"quickening\":{enabled},\"wall_ms\":{},\"cpu_ticks\":{}}}",start.elapsed().as_secs_f64()*1000.,cpu_ticks()-cpu_start);
        }
    }
}

fn cpu_ticks() -> u64 {
    let text=std::fs::read_to_string("/proc/self/stat").unwrap();
    let fields:Vec<_>=text.rsplit_once(") ").unwrap().1.split_whitespace().collect();
    fields[11].parse::<u64>().unwrap()+fields[12].parse::<u64>().unwrap()
}
