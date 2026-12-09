//! M3 acceptance adapter. Uses the real F4 AST and ptl_rt dispatch; intentionally
//! supports only the straight-line tensor corpus. R3/P1 own general execution.
use potatolang::yukon::{ast::*, parse_program};
use ptl_rt::{
    Fault, RtResult, Value,
    builtins::{self, CallResult, Runtime, host::MemoryHost},
    tensor,
};
use std::{collections::BTreeMap, path::Path};
struct Adapter {
    values: BTreeMap<String, Value>,
    rt: Runtime<MemoryHost>,
}
impl Adapter {
    fn new() -> Self {
        Self {
            values: BTreeMap::new(),
            rt: Runtime::default(),
        }
    }
    fn indices(&mut self, e: &Expr) -> RtResult<Vec<tensor::Idx>> {
        use tensor::Idx;
        Ok(match &e.kind {
            ExprKind::Tuple(xs) => xs
                .iter()
                .map(|x| self.indices(x))
                .collect::<RtResult<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect(),
            ExprKind::Slice { lo, hi, step } => vec![Idx::Range {
                start: lo
                    .as_ref()
                    .map(|e| self.int(e))
                    .transpose()?
                    .map(|n| n as isize),
                end: hi
                    .as_ref()
                    .map(|e| self.int(e))
                    .transpose()?
                    .map(|n| n as isize),
                step: step.as_ref().map(|e| self.int(e)).transpose()?.unwrap_or(1) as isize,
            }],
            ExprKind::None => vec![Idx::NewAxis],
            ExprKind::Ellipsis => vec![Idx::Ellipsis],
            _ => vec![Idx::At(self.int(e)? as isize)],
        })
    }
    fn int(&mut self, e: &Expr) -> RtResult<i64> {
        match self.eval(e)? {
            Value::Int(n) => Ok(n),
            _ => Err(Fault::wrong_type("expected integer in acceptance adapter")),
        }
    }
    fn eval(&mut self, e: &Expr) -> RtResult<Value> {
        match &e.kind {
            ExprKind::Int(n) => Ok(Value::Int(*n)),
            ExprKind::Float(n) => Ok(Value::Float(*n)),
            ExprKind::Bool(b) => Ok(Value::Bool(*b)),
            ExprKind::None => Ok(Value::None),
            ExprKind::Str { value, .. } => Ok(Value::str(value)),
            ExprKind::Name(n) => self
                .values
                .get(n)
                .cloned()
                .or_else(|| builtins::constant(n))
                .or_else(|| builtins::function(n))
                .ok_or_else(|| Fault::wrong_type(format!("unbound adapter name {n}"))),
            ExprKind::List(xs) => Ok(Value::list(
                xs.iter()
                    .map(|x| self.eval(x))
                    .collect::<RtResult<Vec<_>>>()?,
            )),
            ExprKind::Tuple(xs) => Ok(Value::tuple(
                xs.iter()
                    .map(|x| self.eval(x))
                    .collect::<RtResult<Vec<_>>>()?,
            )),
            ExprKind::Unary { op, operand } => {
                let v = self.eval(operand)?;
                if matches!(v, Value::Tensor(_)) {
                    tensor::unary(op.symbol(), &v)
                } else {
                    match (op, v) {
                        (UnaryOp::Neg, Value::Int(n)) => Ok(Value::Int(-n)),
                        (UnaryOp::Neg, Value::Float(n)) => Ok(Value::Float(-n)),
                        (_, v) => Ok(v),
                    }
                }
            }
            ExprKind::Binary { op, left, right } => {
                let a = self.eval(left)?;
                let b = self.eval(right)?;
                tensor::binary(op.symbol(), &a, &b)
            }
            ExprKind::Attr { obj, name, .. } => {
                let v = self.eval(obj)?;
                if let Value::Tensor(t) = v {
                    t.attribute(name)
                } else {
                    Err(Fault::wrong_type("adapter attribute on non-tensor"))
                }
            }
            ExprKind::Index { obj, index } => {
                let v = self.eval(obj)?;
                if let Value::Tensor(t) = v {
                    if matches!(
                        &index.kind,
                        ExprKind::Tuple(_)
                            | ExprKind::Slice { .. }
                            | ExprKind::None
                            | ExprKind::Ellipsis
                    ) {
                        t.slice(&self.indices(index)?)
                    } else {
                        t.index(&self.eval(index)?)
                    }
                } else {
                    v.get_item(&self.eval(index)?)
                }
            }
            ExprKind::Call { func, args, kwargs } => {
                let a = args
                    .iter()
                    .map(|e| self.eval(e))
                    .collect::<RtResult<Vec<_>>>()?;
                let kw = kwargs
                    .iter()
                    .map(|k| {
                        Ok((
                            k.name
                                .clone()
                                .ok_or_else(|| Fault::wrong_type("adapter **kwargs"))?,
                            self.eval(&k.value)?,
                        ))
                    })
                    .collect::<RtResult<Vec<_>>>()?;
                match &func.kind {
                    ExprKind::Name(n) => match self.rt.call(n, &a, &kw)? {
                        CallResult::Value(v) => Ok(v),
                        CallResult::Exit(_) => Err(Fault::wrong_type("adapter exit")),
                    },
                    ExprKind::Attr { obj, name, .. } => {
                        if let ExprKind::Name(n) = &obj.kind {
                            if matches!(n.as_str(), "random" | "math" | "json") {
                                return match self.rt.call(&format!("{n}.{name}"), &a, &kw)? {
                                    CallResult::Value(v) => Ok(v),
                                    _ => unreachable!(),
                                };
                            }
                        }
                        {
                            let mut receiver = self.eval(obj)?;
                            self.rt.method(&mut receiver, name, &a, &kw)
                        }
                    }
                    _ => Err(Fault::wrong_type("unsupported adapter call")),
                }
            }
            ExprKind::Compare { first, ops, rest } => {
                let mut a = self.eval(first)?;
                let mut result = Value::Bool(true);
                for (op, e) in ops.iter().zip(rest) {
                    let b = self.eval(e)?;
                    result = if matches!(a, Value::Tensor(_)) || matches!(b, Value::Tensor(_)) {
                        tensor::binary(op.symbol(), &a, &b)?
                    } else {
                        Value::Bool(match op {
                            CmpOp::Eq => a.py_eq(&b),
                            CmpOp::Ne => !a.py_eq(&b),
                            _ => return Err(Fault::wrong_type("adapter scalar comparison")),
                        })
                    };
                    a = b;
                }
                Ok(result)
            }
            _ => Err(Fault::wrong_type("unsupported expression in M3 adapter")),
        }
    }
    fn run(&mut self, source: &str, file: &str) -> RtResult<()> {
        let (p, ds) = parse_program(source, file);
        if ds
            .iter()
            .any(|d| d.sev == potatolang::error::Severity::Error)
        {
            return Err(Fault::wrong_type(format!("parser diagnostics: {ds:?}")));
        }
        for stmt in &p.body {
            match &stmt.kind {
                StmtKind::Bind {
                    target: Target::Name(n, _),
                    value,
                    ..
                } => {
                    let v = self.eval(value)?;
                    self.values.insert(n.clone(), v);
                }
                StmtKind::Expr(e) => {
                    self.eval(e)?;
                }
                StmtKind::Assign { target, value } => {
                    let val = self.eval(value)?;
                    match &target.kind {
                        ExprKind::Name(n) => {
                            self.values.insert(n.clone(), val);
                        }
                        ExprKind::Index { obj, index } => {
                            let ExprKind::Name(n) = &obj.kind else {
                                return Err(Fault::wrong_type("adapter assignment root"));
                            };
                            let ix = self.indices(index)?;
                            let Value::Tensor(t) = self.values.get_mut(n).unwrap() else {
                                return Err(Fault::wrong_type("adapter tensor write"));
                            };
                            t.assign_slice(&ix, &val)?;
                        }
                        _ => return Err(Fault::wrong_type("unsupported adapter assignment")),
                    }
                }
                StmtKind::Assert { cond, .. } => {
                    if !self.eval(cond)?.as_bool()? {
                        return Err(Fault::new("R209", "adapter assert failed"));
                    }
                }
                _ => return Err(Fault::wrong_type("unsupported statement in M3 adapter")),
            }
        }
        Ok(())
    }
}
fn close(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::List(a), Value::List(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| close(a, b))
        }
        (Value::Float(a), Value::Float(b)) => a == b || (a - b).abs() <= 1e-6 + 1e-5 * b.abs(),
        _ => a.py_eq(b),
    }
}
fn check_file(path: &Path) -> Result<(), String> {
    let source = std::fs::read_to_string(path).unwrap();
    let mut adapter = Adapter::new();
    let result = adapter.run(&source, path.to_str().unwrap());
    if path.with_extension("fault").exists() {
        let expected = std::fs::read_to_string(path.with_extension("fault")).unwrap();
        let fault = result.err().ok_or("expected a fault")?;
        if fault.code != expected.trim() {
            return Err(format!("expected {expected}, got {fault}"));
        }
        return Ok(());
    }
    result.map_err(|e| e.to_string())?;
    let expected = std::fs::read_to_string(path.with_extension("out")).unwrap();
    let a = adapter.rt.host.output.lines().collect::<Vec<_>>();
    let b = expected.lines().collect::<Vec<_>>();
    if a.len() != b.len() {
        return Err(format!("line count mismatch: {:?} vs {:?}", a, b));
    }
    for (i, (a, b)) in a.iter().zip(&b).enumerate() {
        if a == b {
            continue;
        }
        let parsed =
            |s: &str| builtins::json::loads(&s.replace("True", "true").replace("False", "false"));
        match (parsed(a), parsed(b)) {
            (Ok(a), Ok(b)) if close(&a, &b) => {}
            _ => return Err(format!("line {}: {a} != {b}", i + 1)),
        }
    }
    Ok(())
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args[0] == "--goldens" {
        let mut files = std::fs::read_dir(&args[1])
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "ptl"))
            .collect::<Vec<_>>();
        files.sort();
        let mut failed = 0;
        for f in &files {
            if let Err(e) = check_file(f) {
                eprintln!("{}: {e}", f.display());
                failed += 1;
            }
        }
        println!(
            "M3 tensor goldens: {}/{} passed (AST/runtime acceptance adapter)",
            files.len() - failed,
            files.len()
        );
        std::process::exit(i32::from(failed > 0));
    } else {
        let mut adapter = Adapter::new();
        let source = std::fs::read_to_string(&args[0]).unwrap();
        if let Err(e) = adapter.run(&source, &args[0]) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        print!("{}", adapter.rt.host.output);
    }
}
