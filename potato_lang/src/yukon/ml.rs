//! M5 numerical misuse warnings. Resolved builtin references avoid user-function false positives.
use super::{
    ast::*,
    resolver::{BindingId, Resolution},
};
use crate::error::diag::{Diag, Fix};
use std::collections::HashMap;
#[derive(Clone)]
struct Softmax {
    logits: Expr,
    axis: Option<Expr>,
}
fn source<'a>(s: &'a str, p: Pos) -> &'a str {
    let offset = |line: u32, col: u32| {
        let start = s
            .split_inclusive('\n')
            .take(line.saturating_sub(1) as usize)
            .map(str::len)
            .sum::<usize>();
        start
            + s[start..]
                .char_indices()
                .nth(col.saturating_sub(1) as usize)
                .map(|(i, _)| i)
                .unwrap_or(s.len() - start)
    };
    &s[offset(p.line, p.col)..offset(p.end_line, p.end_col)]
}
struct Check<'a> {
    res: &'a Resolution,
    source: &'a str,
    file: &'a str,
    diags: Vec<Diag>,
    symbol: Option<String>,
}
impl Check<'_> {
    fn call<'a>(&self, e: &'a Expr) -> Option<(&'static str, Vec<&'a Expr>, &'a [Keyword])> {
        let ExprKind::Call { func, args, kwargs } = &e.kind else {
            return None;
        };
        let name = *self.res.builtins.get(&func.pos)?;
        let mut arguments = Vec::new();
        if let ExprKind::Attr { obj, .. } = &func.kind {
            if !matches!(obj.kind,ExprKind::Name(ref n) if matches!(n.as_str(),"math"|"numpy"|"torch"|"np"|"F"))
            {
                arguments.push(obj.as_ref());
            }
        }
        arguments.extend(args);
        Some((name, arguments, kwargs))
    }
    fn origin(&self, e: &Expr, env: &HashMap<BindingId, Softmax>) -> Option<Softmax> {
        if let ExprKind::Name(_) = &e.kind {
            return self
                .res
                .references
                .get(&e.pos)
                .and_then(|id| env.get(id))
                .cloned();
        }
        let (name, args, kwargs) = self.call(e)?;
        if name != "softmax" {
            return None;
        }
        Some(Softmax {
            logits: args
                .first()
                .copied()
                .or_else(|| {
                    kwargs
                        .iter()
                        .find(|k| k.name.as_deref() == Some("x"))
                        .map(|k| &k.value)
                })?
                .clone(),
            axis: args
                .get(1)
                .copied()
                .or_else(|| {
                    kwargs
                        .iter()
                        .find(|k| k.name.as_deref() == Some("axis"))
                        .map(|k| &k.value)
                })
                .cloned(),
        })
    }
    fn expr(&mut self, e: &Expr, env: &HashMap<BindingId, Softmax>) {
        if let Some((name, args, kwargs)) = self.call(e) {
            if matches!(name, "cross_entropy" | "log" | "math.log") {
                if let Some(arg) = args.first().copied().or_else(|| {
                    kwargs
                        .iter()
                        .find(|k| {
                            k.name.as_deref()
                                == Some(if name == "cross_entropy" {
                                    "logits"
                                } else {
                                    "x"
                                })
                        })
                        .map(|k| &k.value)
                }) {
                    if let Some(origin) = self.origin(arg, env) {
                        let (code, msg, at, new) = if name == "cross_entropy" {
                            (
                                "W550",
                                "cross_entropy expects raw logits; its input comes from softmax",
                                arg.pos,
                                source(self.source, origin.logits.pos).to_string(),
                            )
                        } else {
                            let axis = origin
                                .axis
                                .as_ref()
                                .map(|a| format!(", axis={}", source(self.source, a.pos)))
                                .unwrap_or_default();
                            (
                                "W551",
                                "log(softmax(x)) can underflow; use log_softmax(x)",
                                e.pos,
                                format!(
                                    "log_softmax({}{axis})",
                                    source(self.source, origin.logits.pos)
                                ),
                            )
                        };
                        self.diags.push(
                            Diag::new(code, msg)
                                .at(at.span(self.file))
                                .with_source(self.source)
                                .fix(
                                    Fix::maybe(
                                        format!("{code}.stable"),
                                        "use the stable logits operation",
                                    )
                                    .edit(at.span(self.file), new),
                                ),
                        );
                        if let Some(symbol) = &self.symbol {
                            self.diags.last_mut().unwrap().sym = Some(symbol.clone());
                        }
                    }
                }
            }
        }
        match &e.kind {
            ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) => self.expr(operand, env),
            ExprKind::Binary { left, right, .. } => {
                self.expr(left, env);
                self.expr(right, env);
            }
            ExprKind::Call { func, args, kwargs } => {
                self.expr(func, env);
                for a in args {
                    self.expr(a, env);
                }
                for k in kwargs {
                    self.expr(&k.value, env);
                }
            }
            ExprKind::Attr { obj, .. } => self.expr(obj, env),
            ExprKind::Index { obj, index } => {
                self.expr(obj, env);
                self.expr(index, env);
            }
            ExprKind::Tuple(v)
            | ExprKind::List(v)
            | ExprKind::Set(v)
            | ExprKind::BoolOp { values: v, .. } => {
                for e in v {
                    self.expr(e, env);
                }
            }
            ExprKind::Compare { first, rest, .. } => {
                self.expr(first, env);
                for e in rest {
                    self.expr(e, env);
                }
            }
            ExprKind::IfExp { cond, then, other } => {
                self.expr(cond, env);
                self.expr(then, env);
                self.expr(other, env);
            }
            ExprKind::Lambda { body, .. } => self.expr(body, env),
            ExprKind::Dict(v) => {
                for d in v {
                    match d {
                        DictItem::Pair(a, b) => {
                            self.expr(a, env);
                            self.expr(b, env);
                        }
                        DictItem::Spread(a) => self.expr(a, env),
                    }
                }
            }
            ExprKind::Slice { lo, hi, step } => {
                for e in [lo, hi, step].into_iter().flatten() {
                    self.expr(e, env);
                }
            }
            ExprKind::Comp { elt, gens, .. } => {
                self.expr(elt, env);
                for g in gens {
                    self.expr(&g.iter, env);
                    for c in &g.conds {
                        self.expr(c, env);
                    }
                }
            }
            ExprKind::DictComp { key, value, gens } => {
                self.expr(key, env);
                self.expr(value, env);
                for g in gens {
                    self.expr(&g.iter, env);
                    for c in &g.conds {
                        self.expr(c, env);
                    }
                }
            }
            ExprKind::FStr { parts, .. } => {
                for p in parts {
                    if let FPart::Field(f) = p {
                        self.expr(&f.expr, env);
                    }
                }
            }
            _ => {}
        }
    }
    fn bind(&self, p: Pos) -> Option<BindingId> {
        self.res
            .references
            .get(&p)
            .copied()
            .or_else(|| self.res.bindings.iter().position(|b| b.pos == p))
    }
    fn block(&mut self, body: &[Stmt], env: &mut HashMap<BindingId, Softmax>) {
        for stmt in body {
            match &stmt.kind {
                StmtKind::Bind { target, value, .. } => {
                    self.expr(value, env);
                    if let Target::Name(_, p) = target {
                        if let Some(id) = self.bind(*p) {
                            if let Some(s) = self.origin(value, env) {
                                env.insert(id, s);
                            } else {
                                env.remove(&id);
                            }
                        }
                    }
                }
                StmtKind::Assign { target, value } | StmtKind::AugAssign { target, value, .. } => {
                    self.expr(value, env);
                    self.expr(target, env);
                    if let Some(id) = self.bind(target.pos) {
                        if let Some(s) = self.origin(value, env) {
                            env.insert(id, s);
                        } else {
                            env.remove(&id);
                        }
                    }
                }
                StmtKind::Expr(e)
                | StmtKind::Fail(e)
                | StmtKind::Del(e)
                | StmtKind::Return(Some(e)) => self.expr(e, env),
                StmtKind::Assert { cond, message } => {
                    self.expr(cond, env);
                    if let Some(e) = message {
                        self.expr(e, env);
                    }
                }
                StmtKind::Fn { name, body, .. } => {
                    let previous = self.symbol.replace(format!("fn {name}"));
                    self.block(body, &mut env.clone());
                    self.symbol = previous;
                }
                StmtKind::Test { name, body, .. } => {
                    let previous = self.symbol.replace(format!("test {name:?}"));
                    self.block(body, &mut env.clone());
                    self.symbol = previous;
                }
                StmtKind::While { cond, body } => {
                    self.expr(cond, env);
                    self.block(body, &mut env.clone());
                    env.clear();
                }
                StmtKind::For { iter, body, .. } => {
                    self.expr(iter, env);
                    self.block(body, &mut env.clone());
                    env.clear();
                }
                StmtKind::If { arms, otherwise } => {
                    for a in arms {
                        self.expr(&a.cond, env);
                        self.block(&a.body, &mut env.clone());
                    }
                    if let Some(b) = otherwise {
                        self.block(b, &mut env.clone());
                    }
                    env.clear();
                }
                _ => {}
            }
        }
    }
}
pub fn warnings(program: &Program, res: &Resolution, source: &str, file: &str) -> Vec<Diag> {
    let mut check = Check {
        res,
        source,
        file,
        diags: Vec::new(),
        symbol: None,
    };
    check.block(&program.body, &mut HashMap::new());
    check.diags
}
