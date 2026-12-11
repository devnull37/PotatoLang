use ptl_rt::{
    builtins::{host::MemoryHost, Runtime},
    Value,
};
use ptl_vm::{bytecode::*, Outcome, Vm};
use std::{cell::OnceCell, rc::Rc};

fn function(mut proto: Proto) -> Function {
    proto.spans = vec![
        Span {
            line: 7,
            col: 3,
            end_line: 7,
            end_col: 8
        };
        proto.code.len()
    ];
    let name = proto.name.clone();
    let code = OnceCell::new();
    code.set(Rc::new(proto)).unwrap();
    Function {
        name,
        file: "frames.ptl".into(),
        code,
        compile: Box::new(|| unreachable!()),
    }
}
fn program(functions: Vec<Function>) -> Program {
    Program {
        functions,
        globals: vec![],
        entry: 0,
        tests: vec![],
    }
}

#[test]
fn deep_recursion_uses_no_native_call_stack() {
    std::thread::Builder::new()
        // Above the 256 KiB `stacker` red zone, and still far too small for 20,000 native
        // frames: the VM must not grow the native stack per call.
        .stack_size(512 * 1024)
        .spawn(|| {
            let p = program(vec![function(Proto {
                name: "depth".into(),
                nregs: 5,
                required: 1,
                params: vec!["n".into()],
                constants: vec![Value::Int(0), Value::Int(1)],
                code: vec![
                    Op::Const(1, 0),
                    Op::Compare(Compare::Eq, 2, 0, 1),
                    Op::Branch(2, false, 4),
                    Op::Return(0),
                    Op::Const(1, 1),
                    Op::Binary(Binary::Sub, 3, 0, 1),
                    Op::Call(0),
                    Op::Binary(Binary::Add, 4, 4, 1),
                    Op::Return(4),
                ],
                calls: vec![Call {
                    callee: Callee::Direct(0),
                    args: vec![(3, false)],
                    kwargs: vec![],
                    dst: 4,
                }],
                ..Proto::default()
            })]);
            let mut vm = Vm::new(&p);
            vm.max_depth = 20_000;
            let mut rt = Runtime::new(MemoryHost::default(), 0);
            let result = vm.call_entry(0, &[Value::Int(10_000)], &mut rt).unwrap();
            assert!(matches!(result, Outcome::Value(Value::Int(10_000))));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn fault_discards_frames_and_allows_another_entry() {
    let p = program(vec![function(Proto {
        name: "divide".into(),
        file: "frames.ptl".into(),
        source: "return 1 / n".into(),
        nregs: 3,
        required: 1,
        params: vec!["n".into()],
        locals: vec![("n".into(), 0)],
        constants: vec![Value::Int(1)],
        code: vec![
            Op::Const(1, 0),
            Op::Binary(Binary::Div, 2, 1, 0),
            Op::Return(2),
        ],
        ..Proto::default()
    })]);
    let mut vm = Vm::new(&p);
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let fault = vm.call_entry(0, &[Value::Int(0)], &mut rt).unwrap_err();
    assert_eq!(fault.fault.code, "R201");
    assert_eq!(fault.stack.len(), 1);
    assert_eq!(fault.span.line, 7);
    assert_eq!(fault.locals, vec![("n".into(), "0".into())]);
    assert!(matches!(
        vm.call_entry(0, &[Value::Int(2)], &mut rt).unwrap(),
        Outcome::Value(Value::Float(0.5))
    ));
}

#[test]
fn heap_return_remains_valid_after_frame_cleanup() {
    let p = program(vec![function(Proto {
        name: "heap".into(),
        nregs: 2,
        required: 1,
        params: vec!["x".into()],
        code: vec![Op::Move(1, 0), Op::Return(1)],
        ..Proto::default()
    })]);
    let mut vm = Vm::new(&p);
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let original = Value::list(vec![Value::Int(1), Value::Int(2)]);
    for _ in 0..10 {
        let Outcome::Value(mut result) = vm
            .call_entry(0, std::slice::from_ref(&original), &mut rt)
            .unwrap()
        else {
            panic!()
        };
        result.set_item(Value::Int(0), Value::Int(9)).unwrap();
        assert_eq!(original.get_item(&Value::Int(0)).unwrap(), Value::Int(1));
        assert_eq!(result.get_item(&Value::Int(0)).unwrap(), Value::Int(9));
    }
}

#[test]
fn exit_releases_frames_before_another_entry() {
    let p = program(vec![
        function(Proto {
            name: "exit".into(),
            nregs: 2,
            constants: vec![Value::Int(5)],
            code: vec![Op::Const(0, 0), Op::Call(0), Op::Return(1)],
            calls: vec![Call {
                callee: Callee::Builtin("exit".into()),
                args: vec![(0, false)],
                kwargs: vec![],
                dst: 1,
            }],
            ..Proto::default()
        }),
        function(Proto {
            name: "divide".into(),
            nregs: 3,
            constants: vec![Value::Int(1), Value::Int(0)],
            code: vec![
                Op::Const(0, 0),
                Op::Const(1, 1),
                Op::Binary(Binary::Div, 2, 0, 1),
                Op::Return(2),
            ],
            ..Proto::default()
        }),
    ]);
    let mut vm = Vm::new(&p);
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    assert!(matches!(
        vm.call_entry(0, &[], &mut rt).unwrap(),
        Outcome::Exit(5)
    ));
    let fault = vm.call_entry(1, &[], &mut rt).unwrap_err();
    assert_eq!(fault.fault.code, "R201");
    assert_eq!(fault.stack.len(), 1);
    assert_eq!(fault.stack[0].symbol, "divide");
}
