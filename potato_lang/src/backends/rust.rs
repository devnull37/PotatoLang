//! Bake PotatoLang into Rust (std only). This is the classic PotatoLang path: the original
//! v0.1 and v0.2 transpilers turned .ptl files into Rust and ran rustc.

use super::{fill_prelude, place_of, Place};
use crate::ast::*;

const PRELUDE: &str = include_str!("prelude.rs");

fn rq(s: &str) -> String {
    format!("{:?}", s)
}

struct Gen<'a> {
    prog: &'a Program,
    locals: Option<&'a [String]>,
    out: String,
    depth: usize,
    /// The line of the statement being generated (restored after calls to user functions).
    cur_line: usize,
}

pub fn bake(prog: &Program, source_name: &str) -> String {
    let mut g = Gen { prog, locals: None, out: String::new(), depth: 0, cur_line: 0 };
    let stem = source_name.trim_end_matches(".ptl");
    g.out.push_str(&format!("// Baked from {} by PotatoLang {}. 🥔\n// Build it with:  rustc -O {}.rs\n#![allow(warnings)]\n", source_name, crate::VERSION, stem));
    g.out.push_str(&fill_prelude(PRELUDE, "/*", "*/", rq));
    g.out.push_str("\n// ---- your program ----\nstruct G {\n");
    for n in &prog.globals {
        g.out.push_str(&format!("    v_{}: V,\n", n));
    }
    g.out.push_str("}\n");
    for f in &prog.funcs {
        g.locals = Some(&f.locals);
        let params: Vec<String> = f.params.iter().map(|p| format!("mut v_{}: V", p)).collect();
        let sep = if params.is_empty() { "" } else { ", " };
        g.out.push_str(&format!("\nfn f_{}(g: &mut G{}{}) -> V {{\n", f.name, sep, params.join(", ")));
        g.out.push_str(&format!("    let _depth = p_enter({});\n", rq(&f.name)));
        for l in f.locals.iter().filter(|l| !f.params.contains(l)) {
            g.out.push_str(&format!("    let mut v_{}: V = V::N;\n", l));
        }
        g.depth = 1;
        g.block(&f.body);
        g.out.push_str("    V::N\n}\n");
    }
    g.locals = None;
    g.out.push_str("\nfn potato_main(g: &mut G) {\n");
    g.depth = 1;
    g.block(&prog.stmts);
    g.out.push_str("}\n\nfn run() {\n    let mut globals = G {");
    let inits: Vec<String> = prog.globals.iter().map(|n| format!(" v_{}: V::N", n)).collect();
    g.out.push_str(&inits.join(","));
    g.out.push_str(" };\n    potato_main(&mut globals);\n}\n\nfn main() {\n    p_main(run);\n}\n");
    g.out
}

impl<'a> Gen<'a> {
    fn line(&mut self, s: &str) {
        for _ in 0..self.depth {
            self.out.push_str("    ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn var(&self, name: &str) -> String {
        match place_of(name, self.locals, self.prog) {
            Place::Local => format!("v_{}.clone()", name),
            Place::Global => format!("g.v_{}.clone()", name),
            Place::Unknown => format!("{{ let u: V = p_undef({}); u }}", rq(name)),
        }
    }

    fn lvalue(&self, name: &str) -> String {
        match place_of(name, self.locals, self.prog) {
            Place::Local => format!("v_{}", name),
            _ => format!("g.v_{}", name),
        }
    }

    fn list(&self, items: &[Expr]) -> String {
        format!("vec![{}]", items.iter().map(|i| self.expr(i)).collect::<Vec<_>>().join(", "))
    }

    fn expr(&self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(n) => format!("V::I({}i64)", n),
            ExprKind::Float(f) => format!("V::F({:?}f64)", f),
            ExprKind::Text(s) => format!("p_text({})", rq(s)),
            ExprKind::Bool(b) => format!("V::B({})", b),
            ExprKind::Nothing => "V::N".into(),
            ExprKind::List(items) => format!("p_list({})", self.list(items)),
            ExprKind::Var(n) => self.var(n),
            ExprKind::Interp(parts) => format!("p_cat({})", self.list(parts)),
            ExprKind::Neg(x) => format!("p_neg(&({}))", self.expr(x)),
            ExprKind::Not(x) => format!("V::B(!p_truth(&({})))", self.expr(x)),
            ExprKind::And(a, b) => format!("V::B(p_truth(&({})) && p_truth(&({})))", self.expr(a), self.expr(b)),
            ExprKind::Or(a, b) => format!("V::B(p_truth(&({})) || p_truth(&({})))", self.expr(a), self.expr(b)),
            ExprKind::Binary(op, a, b) => {
                let (a, b) = (self.expr(a), self.expr(b));
                match op {
                    BinOp::Add => format!("p_add(&({}), &({}))", a, b),
                    BinOp::Sub => format!("p_sub(&({}), &({}))", a, b),
                    BinOp::Mul => format!("p_mul(&({}), &({}))", a, b),
                    BinOp::Div => format!("p_div(&({}), &({}))", a, b),
                    BinOp::Mod => format!("p_mod(&({}), &({}))", a, b),
                    BinOp::Pow => format!("p_pow(&({}), &({}))", a, b),
                    BinOp::Eq => format!("V::B(p_eq(&({}), &({})))", a, b),
                    BinOp::Ne => format!("V::B(!p_eq(&({}), &({})))", a, b),
                    BinOp::In => format!("V::B(p_in(&({}), &({})))", a, b),
                    BinOp::NotIn => format!("V::B(!p_in(&({}), &({})))", a, b),
                    _ => format!("p_cmp(\"{}\", &({}), &({}))", op.symbol(), a, b),
                }
            }
            ExprKind::Index(x, i) => format!("p_index(&({}), &({}))", self.expr(x), self.expr(i)),
            ExprKind::Call(name, args) => {
                if self.prog.func_map.contains_key(name) {
                    // Evaluate arguments first, so `g` is free when the function borrows it.
                    let mut s = String::from("{ ");
                    for (i, a) in args.iter().enumerate() {
                        s.push_str(&format!("let a{}: V = {}; ", i, self.expr(a)));
                    }
                    let names: Vec<String> = (0..args.len()).map(|i| format!(", a{}", i)).collect();
                    s.push_str(&format!("p_back(f_{}(g{}), {}) }}", name, names.join(""), self.cur_line));
                    s
                } else {
                    format!("p_builtin({}, {})", rq(name), self.list(args))
                }
            }
        }
    }

    fn target_get(&self, t: &Target) -> String {
        let mut s = self.var(&t.name);
        for i in &t.indexes {
            s = format!("p_index(&({}), &({}))", s, self.expr(i));
        }
        s
    }

    fn store(&mut self, t: &Target, value: &str) {
        if t.indexes.is_empty() {
            let lv = self.lvalue(&t.name);
            self.line(&format!("{} = {};", lv, value));
            return;
        }
        let mut c = self.var(&t.name);
        for i in &t.indexes[..t.indexes.len() - 1] {
            c = format!("p_index(&({}), &({}))", c, self.expr(i));
        }
        let last = self.expr(t.indexes.last().unwrap());
        self.line(&format!("p_set_index(&({}), &({}), {});", c, last, value));
    }

    fn block(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            self.stmt(s);
        }
    }

    fn body(&mut self, stmts: &[Stmt]) {
        self.depth += 1;
        self.block(stmts);
        self.depth -= 1;
    }

    fn stmt(&mut self, s: &Stmt) {
        self.line(&format!("p_set_line({});", s.line));
        self.cur_line = s.line;
        match &s.kind {
            StmtKind::Print { args, style } => {
                let st = match style {
                    PrintStyle::Normal => 0,
                    PrintStyle::NoNewline => 3,
                };
                let a = self.list(args);
                self.line(&format!("p_print({}, {});", a, st));
            }
            StmtKind::NewVar { name, value, .. } => {
                let v = self.expr(value);
                let lv = self.lvalue(name);
                self.line(&format!("{{ let t: V = {}; {} = t; }}", v, lv));
            }
            StmtKind::Assign { target, value } => {
                let v = self.expr(value);
                self.line(&format!("{{ let t: V = {};", v));
                self.depth += 1;
                self.store(target, "t");
                self.depth -= 1;
                self.line("}");
            }
            StmtKind::Compound { target, op, value } => {
                let cur = self.target_get(target);
                let v = self.expr(value);
                let call = match op {
                    CompoundOp::AddTo => "p_add_to(&cur, v)",
                    CompoundOp::Sub => "p_sub(&cur, &v)",
                    CompoundOp::Mul => "p_mul(&cur, &v)",
                    CompoundOp::Div => "p_div(&cur, &v)",
                };
                self.line(&format!("{{ let cur: V = {}; let v: V = {}; let t: V = {};", cur, v, call));
                self.depth += 1;
                self.store(target, "t");
                self.depth -= 1;
                self.line("}");
            }
            StmtKind::Remove { value, target } => {
                let cur = self.target_get(target);
                let v = self.expr(value);
                self.line(&format!("{{ let cur: V = {}; let v: V = {}; p_remove_from(&cur, &v); }}", cur, v));
            }
            StmtKind::If { branches, otherwise } => {
                for (i, (c, b)) in branches.iter().enumerate() {
                    let ln = c.line;
                    self.cur_line = ln;
                    let c = self.expr(c);
                    if i == 0 {
                        self.line(&format!("if p_truth(&({})) {{", c));
                    } else {
                        self.line(&format!("}} else if {{ p_set_line({}); p_truth(&({})) }} {{", ln, c));
                    }
                    self.body(b);
                }
                if let Some(b) = otherwise {
                    self.line("} else {");
                    self.body(b);
                }
                self.line("}");
            }
            StmtKind::While { cond, body } => {
                let c = self.expr(cond);
                self.line(&format!("while {{ p_set_line({}); p_truth(&({})) }} {{", s.line, c));
                self.body(body);
                self.line("}");
            }
            StmtKind::Repeat { times, body } => {
                let n = self.expr(times);
                self.line(&format!("for _ in 0..p_repeat(&({})) {{", n));
                self.body(body);
                self.line("}");
            }
            StmtKind::Count { var, from, to, body } => {
                let (a, b) = (self.expr(from), self.expr(to));
                self.line(&format!("for c in p_count(&({}), &({})) {{", a, b));
                let lv = self.lvalue(var);
                self.line(&format!("    {} = V::I(c);", lv));
                self.body(body);
                self.line("}");
            }
            StmtKind::ForEach { var, iter, body } => {
                let it = self.expr(iter);
                self.line(&format!("for item in p_items(&({})) {{", it));
                let lv = self.lvalue(var);
                self.line(&format!("    {} = item;", lv));
                self.body(body);
                self.line("}");
            }
            StmtKind::Break => self.line("break;"),
            StmtKind::Continue => self.line("continue;"),
            StmtKind::Return(e) => {
                let v = e.as_ref().map(|e| self.expr(e)).unwrap_or_else(|| "V::N".into());
                self.line(&format!("return {};", v));
            }
            StmtKind::Call(e) => {
                let c = self.expr(e);
                self.line(&format!("let _ = {};", c));
            }
            StmtKind::Assert { cond, src } => {
                let c = self.expr(cond);
                self.line(&format!("p_assert(&({}), {});", c, rq(src)));
            }
            StmtKind::Sleep { amount } => {
                let a = self.expr(amount);
                self.line(&format!("p_sleep(&({}));", a));
            }
            StmtKind::ClearScreen => self.line("p_write(\"\\x1b[2J\\x1b[H\");"),
            StmtKind::DrawPotato => self.line("p_write(P_SPUD);"),
            StmtKind::Exit(e) => {
                let v = e.as_ref().map(|e| self.expr(e)).unwrap_or_else(|| "V::I(0)".into());
                self.line(&format!("p_exit(&({}));", v));
            }
        }
    }
}
