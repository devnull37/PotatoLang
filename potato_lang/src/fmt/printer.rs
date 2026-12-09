//! F5 canonical Yukon printer. Precedence comes from the F3 AST, never source heuristics.
use crate::yukon::ast::*;
use crate::yukon::lexer::{lex, Tok};
use std::collections::BTreeMap;

pub fn string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""), '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"), '\r' => out.push_str("\\r"), '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"'); out
}
fn join(xs: &[Expr]) -> String { xs.iter().map(expr).collect::<Vec<_>>().join(", ") }
fn target(t: &Target) -> String {
    match t { Target::Name(n, _) => n.clone(), Target::Tuple(xs, _) => format!("({}{})", xs.iter().map(target).collect::<Vec<_>>().join(", "), if xs.len() == 1 { "," } else { "" }) }
}
fn gens(gs: &[CompFor]) -> String {
    gs.iter().map(|g| format!(" for {} in {}{}", target(&g.target), at(&g.iter, 2), g.conds.iter().map(|c| format!(" if {}", at(c, 2))).collect::<String>())).collect()
}
fn parts(ps: &[FPart]) -> String {
    ps.iter().map(|p| match p {
        FPart::Lit(s) => { let quoted = string(s); quoted[1..quoted.len() - 1].replace('{', "{{").replace('}', "}}") },
        FPart::Field(f) => {
            // Debug fields retain the original expression spelling: it is part of the output.
            let mut s = f.debug.clone().unwrap_or_else(|| expr(&f.expr));
            if let Some(c) = f.conv { s.push('!'); s.push(c); }
            if let Some(spec) = &f.spec { s.push(':'); s.push_str(&match spec { FSpec::Static(s) => s.text(), FSpec::Dynamic(p) => parts(p) }); }
            format!("{{{}}}", s)
        }
    }).collect()
}
fn precedence(e: &Expr) -> u8 {
    match &e.kind {
        ExprKind::Lambda { .. } => 0, ExprKind::IfExp { .. } => 1,
        ExprKind::BoolOp { op: BoolOp::Or, .. } => 2, ExprKind::BoolOp { .. } => 3,
        ExprKind::Unary { op: UnaryOp::Not, .. } => 4, ExprKind::Compare { .. } => 5,
        ExprKind::Binary { op, .. } => match op {
            BinOp::BitOr => 6, BinOp::BitXor => 7, BinOp::BitAnd => 8, BinOp::Shl | BinOp::Shr => 9,
            BinOp::Add | BinOp::Sub => 10, BinOp::Pow => 13, _ => 11,
        },
        ExprKind::Unary { .. } => 12, _ => 14,
    }
}
fn at(e: &Expr, context: u8) -> String {
    let p = precedence(e);
    let s = match &e.kind {
        ExprKind::Int(n) => n.to_string(),
        ExprKind::Float(n) => {
            let s = format!("{:?}", n);
            if let Some((m, exp)) = s.split_once('e') {
                let (sign, digits) = if let Some(d) = exp.strip_prefix('-') { ("-", d) } else { ("+", exp.trim_start_matches('+')) };
                format!("{}e{}{:0>2}", m.trim_end_matches(".0"), sign, digits)
            } else { s }
        },
        ExprKind::Str { value, .. } => string(value),
        ExprKind::FStr { parts: ps, .. } => format!("f\"{}\"", parts(ps)),
        ExprKind::Bool(b) => if *b { "True" } else { "False" }.into(),
        ExprKind::None => "None".into(), ExprKind::Name(n) => n.clone(), ExprKind::Ellipsis => "...".into(),
        ExprKind::Unary { op, operand } => format!("{}{}{}", op.symbol(), if *op == UnaryOp::Not { " " } else { "" }, at(operand, p)),
        ExprKind::Binary { op, left, right } => format!("{} {} {}", at(left, p + u8::from(*op == BinOp::Pow)), op.symbol(), at(right, if *op == BinOp::Pow { 12 } else { p + 1 })),
        ExprKind::BoolOp { op, values } => values.iter().map(|v| at(v, p + 1)).collect::<Vec<_>>().join(if *op == BoolOp::And { " and " } else { " or " }),
        ExprKind::Compare { first, ops, rest } => format!("{}{}", at(first, 6), ops.iter().zip(rest).map(|(o, r)| format!(" {} {}", o.symbol(), at(r, 6))).collect::<String>()),
        ExprKind::IfExp { cond, then, other } => format!("{} if {} else {}", at(then, 2), at(cond, 2), at(other, 1)),
        ExprKind::Lambda { params, body } => format!("lambda {}: {}", params.iter().map(|p| format!("{}{}", p.name, p.default.as_ref().map(|d| format!("={}", expr(d))).unwrap_or_default())).collect::<Vec<_>>().join(", "), expr(body)),
        ExprKind::Call { func, args, kwargs } => {
            let mut xs: Vec<_> = args.iter().map(expr).collect();
            xs.extend(kwargs.iter().map(|k| format!("{}{}", k.name.as_ref().map(|n| format!("{}=", n)).unwrap_or_else(|| "**".into()), expr(&k.value))));
            format!("{}({})", at(func, 14), xs.join(", "))
        },
        ExprKind::Attr { obj, name, .. } => {
            let o = if matches!(obj.kind, ExprKind::Int(_) | ExprKind::Float(_)) { format!("({})", expr(obj)) } else { at(obj, 14) };
            format!("{}.{}", o, name)
        },
        ExprKind::Index { obj, index } => {
            let i = if let ExprKind::Tuple(xs) = &index.kind { join(xs) + if xs.len() == 1 { "," } else { "" } } else { expr(index) };
            format!("{}[{}]", at(obj, 14), i)
        },
        ExprKind::Slice { lo, hi, step } => format!("{}:{}{}", lo.as_ref().map(|e| expr(e)).unwrap_or_default(), hi.as_ref().map(|e| expr(e)).unwrap_or_default(), step.as_ref().map(|e| format!(":{}", expr(e))).unwrap_or_default()),
        ExprKind::Tuple(xs) => format!("({}{})", join(xs), if xs.len() == 1 { "," } else { "" }),
        ExprKind::List(xs) => format!("[{}]", join(xs)), ExprKind::Set(xs) => format!("{{{}}}", join(xs)),
        ExprKind::Dict(xs) => format!("{{{}}}", xs.iter().map(|x| match x { DictItem::Pair(k, v) => format!("{}: {}", expr(k), expr(v)), DictItem::Spread(e) => format!("**{}", expr(e)) }).collect::<Vec<_>>().join(", ")),
        ExprKind::Starred(e) => format!("*{}", at(e, 12)),
        ExprKind::Comp { kind, elt, gens: gs } => { let (a, b) = match kind { CompKind::List => ("[", "]"), CompKind::Set => ("{", "}"), CompKind::Gen => ("(", ")") }; format!("{}{}{}{}", a, expr(elt), gens(gs), b) },
        ExprKind::DictComp { key, value, gens: gs } => format!("{{{}: {}{}}}", expr(key), expr(value), gens(gs)),
        ExprKind::Error => "⟨expression⟩".into(),
    };
    if p < context { format!("({})", s) } else { s }
}
pub fn expr(e: &Expr) -> String { at(e, 0) }
fn ty(t: &Type) -> String {
    match &t.kind {
        TypeKind::Name(n) => n.clone(), TypeKind::None => "None".into(),
        TypeKind::Apply { name, args } => format!("{}[{}]", name, args.iter().map(ty).collect::<Vec<_>>().join(", ")),
        TypeKind::Union(ts) => ts.iter().map(ty).collect::<Vec<_>>().join(" | "),
        TypeKind::Fn { params, returns } => format!("fn({}) -> {}", params.iter().map(ty).collect::<Vec<_>>().join(", "), ty(returns)),
        TypeKind::Tensor { dtype, shape } => {
            let mut xs = Vec::new();
            if let Some(d) = dtype { xs.push(ty(d)); }
            if let Some(ds) = shape { xs.push(format!("({})", ds.iter().map(|d| match &d.kind { DimKind::Name(n) => n.clone(), DimKind::Fixed(n) => n.to_string(), DimKind::Any => "_".into(), DimKind::Ellipsis => "...".into() }).collect::<Vec<_>>().join(", "))); }
            if xs.is_empty() { "tensor".into() } else { format!("tensor[{}]", xs.join(", ")) }
        },
    }
}
fn annotation(t: &Option<Type>) -> String { t.as_ref().map(|t| format!(": {}", ty(t))).unwrap_or_default() }
fn params(ps: &[Param]) -> String {
    ps.iter().map(|p| format!("{}{}{}{}", if p.mutable { "var " } else { "" }, p.name, annotation(&p.annotation), p.default.as_ref().map(|d| format!(" = {}", expr(d))).unwrap_or_default())).collect::<Vec<_>>().join(", ")
}
struct Printer<'a> {
    out: String, source: &'a str, lines: Vec<&'a str>, comments: BTreeMap<u32, (bool, String)>, last: u32,
}
impl Printer<'_> {
    fn line(&mut self, text: String, line: u32, depth: usize) {
        let pending: Vec<_> = self.comments.range(..line).map(|(l, _)| *l).collect();
        for l in pending {
            let (_, c) = self.comments.remove(&l).unwrap();
            self.blank_before(l);
            self.out.push_str(&format!("{}{}\n", "    ".repeat(depth), c)); self.last = l;
        }
        self.blank_before(line);
        self.out.push_str(&"    ".repeat(depth)); self.out.push_str(&text);
        if let Some((_, c)) = self.comments.remove(&line) { self.out.push_str(" #"); self.out.push_str(c.strip_prefix('#').unwrap_or(&c)); }
        self.out.push('\n'); self.last = line;
    }
    fn blank_before(&mut self, line: u32) {
        if !self.out.is_empty() && self.lines.get(self.last as usize..line.saturating_sub(1) as usize).is_some_and(|ls| ls.iter().any(|s| s.trim().is_empty())) && !self.out.ends_with("\n\n") { self.out.push('\n'); }
    }
    fn block(&mut self, body: &[Stmt], depth: usize) {
        for s in body {
            if self.foreign(s,depth) { continue; }
            let line = s.pos.line;
            match &s.kind {
                // I1: `let np = py_import("numpy")` prints as the canonical `import py "numpy" as np`.
                StmtKind::Bind { mutable: false, target: Target::Name(alias, _), annotation: None, value: Expr { kind: ExprKind::Call { func, args, kwargs }, .. } }
                    if kwargs.is_empty() && matches!(&func.kind, ExprKind::Name(n) if n == "py_import") && matches!(args.as_slice(), [Expr { kind: ExprKind::Str { .. }, .. }]) => {
                    let ExprKind::Str { value: module, .. } = &args[0].kind else { unreachable!() };
                    let tail = if module.rsplit('.').next() == Some(alias.as_str()) { String::new() } else { format!(" as {alias}") };
                    self.line(format!("import py {}{tail}", expr(&args[0])), line, depth)
                }
                StmtKind::Bind { mutable, target: t, annotation: a, value } => self.line(format!("{} {}{} = {}", if *mutable { "var" } else { "let" }, target(t), annotation(a), expr(value)), line, depth),
                StmtKind::Assign { target, value } => self.line(format!("{} = {}", expr(target), expr(value)), line, depth),
                StmtKind::AugAssign { target, op, value } => self.line(format!("{} {}= {}", expr(target), op.symbol(), expr(value)), line, depth),
                StmtKind::Del(e) => self.line(format!("del {}", expr(e)), line, depth),
                StmtKind::Import { name, .. } => self.line(format!("import {}", name), line, depth),
                StmtKind::Fail(e) => self.line(format!("fail({})", expr(e)), line, depth),
                StmtKind::Assert { cond, message } => self.line(format!("assert {}{}", expr(cond), message.as_ref().map(|e| format!(", {}", expr(e))).unwrap_or_default()), line, depth),
                StmtKind::Expr(e) => self.line(expr(e), line, depth),
                StmtKind::Return(e) => self.line(format!("return{}", e.as_ref().map(|e| format!(" {}", expr(e))).unwrap_or_default()), line, depth),
                StmtKind::Break => self.line("break".into(), line, depth), StmtKind::Continue => self.line("continue".into(), line, depth),
                StmtKind::Pass => {}, StmtKind::DrawPotato => self.line("draw potato".into(), line, depth),
                StmtKind::Record { name, fields, .. } => self.line(format!("type {}({})", name, params(fields)), line, depth),
                StmtKind::If { arms, otherwise } => {
                    for (i, a) in arms.iter().enumerate() { self.line(format!("{} {}", if i == 0 { "if" } else { "elif" }, expr(&a.cond)), a.pos.line, depth); self.block(&a.body, depth + 1); }
                    if let Some(b) = otherwise {
                        let start = self.last + 1;
                        let end = b.first().map(|s| s.pos.line).unwrap_or(s.pos.end_line);
                        let l = self.source.lines().enumerate().find(|(i, t)| *i as u32 + 1 >= start && *i as u32 + 1 <= end && t.trim_start().starts_with("else")).map(|(i, _)| i as u32 + 1).unwrap_or(start);
                        self.line("else".into(), l, depth); self.block(b, depth + 1);
                    }
                    self.line("end".into(), s.pos.end_line, depth);
                },
                StmtKind::While { cond, body } => { self.line(format!("while {}", expr(cond)), line, depth); self.block(body, depth + 1); self.line("end".into(), s.pos.end_line, depth); },
                StmtKind::For { target: t, iter, body } => { self.line(format!("for {} in {}", target(t), expr(iter)), line, depth); self.block(body, depth + 1); self.line("end".into(), s.pos.end_line, depth); },
                StmtKind::Fn { name, params: ps, returns, body, .. } => { self.line(format!("fn {}({}){}", name, params(ps), returns.as_ref().map(|t| format!(" -> {}", ty(t))).unwrap_or_default()), line, depth); self.block(body, depth + 1); self.line("end".into(), s.pos.end_line, depth); },
                StmtKind::Test { name, body, .. } => { self.line(format!("test {}", string(name)), line, depth); self.block(body, depth + 1); self.line("end".into(), s.pos.end_line, depth); },
                StmtKind::Error => unreachable!("printer requires a parsed program"),
            }
        }
    }
}
pub fn program(p: &Program, source: &str) -> String {
    let strings: Vec<_> = lex(source, "fmt.ptl").tokens.into_iter().filter(|t| matches!(t.tok, Tok::Str(..) | Tok::FStr(..))).map(|t| t.pos).collect();
    let mut comments = BTreeMap::new();
    for (i, raw) in source.lines().enumerate() {
        let line = i as u32 + 1;
        for (col, c) in raw.chars().enumerate() {
            let col = col as u32 + 1;
            if c == '#' && !strings.iter().any(|p| (line, col) >= (p.line, p.col) && (line, col) < (p.end_line, p.end_col)) {
                comments.insert(line, (raw.trim_start().starts_with('#'), raw.chars().skip(col as usize - 1).collect())); break;
            }
        }
    }
    let mut printer = Printer { out: String::new(), source, lines: source.lines().collect(), comments, last: 0 };
    printer.block(&p.body, 0);
    let rest: Vec<_> = printer.comments.keys().copied().collect();
    for l in rest { let (_, c) = printer.comments.remove(&l).unwrap(); printer.blank_before(l); printer.out.push_str(&c); printer.out.push('\n'); printer.last = l; }
    while printer.out.ends_with("\n\n") { printer.out.pop(); }
    printer.out
}

#[path="../ffi/fmt.rs"]
mod ffi;
