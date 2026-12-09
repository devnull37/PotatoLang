//! Bake PotatoLang into Python 3.

use super::{fill_prelude, place_of, quote, Place};
use crate::ast::*;

const PRELUDE: &str = include_str!("prelude.py");

struct Gen<'a> {
    prog: &'a Program,
    locals: Option<&'a [String]>,
    out: String,
    depth: usize,
    tmp: usize,
    /// The line of the statement being generated (restored after calls to user functions).
    cur_line: usize,
}

pub fn bake(prog: &Program, source_name: &str) -> String {
    let mut g = Gen { prog, locals: None, out: String::new(), depth: 0, tmp: 0, cur_line: 0 };
    g.out.push_str("#!/usr/bin/env python3\n");
    g.out.push_str(&format!("# Baked from {} by PotatoLang {}. 🥔\n# Run it with:  python3 {}\n", source_name, crate::VERSION, source_name.trim_end_matches(".ptl").to_string() + ".py"));
    g.out.push_str(&fill_prelude(PRELUDE, "__", "__", quote));
    g.out.push_str("\n# ---- your program ----\nclass _Globals:\n    pass\n\ng = _Globals()\n");
    for n in &prog.globals {
        g.out.push_str(&format!("g.v_{} = None\n", n));
    }
    for f in &prog.funcs {
        g.locals = Some(&f.locals);
        let params: Vec<String> = f.params.iter().map(|p| format!("v_{}", p)).collect();
        g.out.push_str(&format!("\ndef f_{}({}):\n", f.name, params.join(", ")));
        for l in f.locals.iter().filter(|l| !f.params.contains(l)) {
            g.out.push_str(&format!("    v_{} = None\n", l));
        }
        g.out.push_str(&format!("    p_enter({})\n    try:\n", quote(&f.name)));
        g.depth = 2;
        g.block(&f.body);
        g.out.push_str("        return None\n    finally:\n        p_depth[0] -= 1\n");
    }
    g.locals = None;
    g.out.push_str("\ndef main():\n");
    g.depth = 1;
    g.block(&prog.stmts);
    g.line("pass");
    g.out.push_str("\np_main(main)\n");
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

    fn fresh(&mut self, base: &str) -> String {
        self.tmp += 1;
        format!("_{}{}", base, self.tmp)
    }

    fn var(&self, name: &str) -> String {
        match place_of(name, self.locals, self.prog) {
            Place::Local => format!("v_{}", name),
            Place::Global => format!("g.v_{}", name),
            Place::Unknown => format!("p_undef({})", quote(name)),
        }
    }

    fn lvalue(&self, name: &str) -> String {
        match place_of(name, self.locals, self.prog) {
            Place::Local => format!("v_{}", name),
            _ => format!("g.v_{}", name),
        }
    }

    fn expr(&self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(n) => {
                if *n < 0 {
                    format!("({})", n)
                } else {
                    n.to_string()
                }
            }
            ExprKind::Float(f) => format!("({:?})", f),
            ExprKind::Text(s) => quote(s),
            ExprKind::Bool(b) => if *b { "True".into() } else { "False".into() },
            ExprKind::Nothing => "None".into(),
            ExprKind::List(items) => format!("[{}]", items.iter().map(|i| self.expr(i)).collect::<Vec<_>>().join(", ")),
            ExprKind::Var(n) => self.var(n),
            ExprKind::Interp(parts) => format!("p_cat([{}])", parts.iter().map(|i| self.expr(i)).collect::<Vec<_>>().join(", ")),
            ExprKind::Neg(x) => format!("p_neg({})", self.expr(x)),
            ExprKind::Not(x) => format!("(not p_truth({}))", self.expr(x)),
            ExprKind::And(a, b) => format!("(p_truth({}) and p_truth({}))", self.expr(a), self.expr(b)),
            ExprKind::Or(a, b) => format!("(p_truth({}) or p_truth({}))", self.expr(a), self.expr(b)),
            ExprKind::Binary(op, a, b) => {
                let (a, b) = (self.expr(a), self.expr(b));
                match op {
                    BinOp::Add => format!("p_add({}, {})", a, b),
                    BinOp::Sub => format!("p_sub({}, {})", a, b),
                    BinOp::Mul => format!("p_mul({}, {})", a, b),
                    BinOp::Div => format!("p_div({}, {})", a, b),
                    BinOp::Mod => format!("p_mod({}, {})", a, b),
                    BinOp::Pow => format!("p_pow({}, {})", a, b),
                    BinOp::Eq => format!("p_eq({}, {})", a, b),
                    BinOp::Ne => format!("(not p_eq({}, {}))", a, b),
                    BinOp::In => format!("p_in({}, {})", a, b),
                    BinOp::NotIn => format!("(not p_in({}, {}))", a, b),
                    _ => format!("p_cmp(\"{}\", {}, {})", op.symbol(), a, b),
                }
            }
            ExprKind::Index(x, i) => format!("p_index({}, {})", self.expr(x), self.expr(i)),
            ExprKind::Call(name, args) => {
                let args: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                if self.prog.func_map.contains_key(name) {
                    format!("p_back(f_{}({}), {})", name, args.join(", "), self.cur_line)
                } else {
                    format!("p_builtin({}, [{}])", quote(name), args.join(", "))
                }
            }
        }
    }

    fn target_get(&self, t: &Target) -> String {
        let mut s = self.var(&t.name);
        for i in &t.indexes {
            s = format!("p_index({}, {})", s, self.expr(i));
        }
        s
    }

    fn store(&mut self, t: &Target, value: &str) {
        if t.indexes.is_empty() {
            if matches!(place_of(&t.name, self.locals, self.prog), Place::Unknown) {
                self.line(&format!("p_undef({})", quote(&t.name)));
            }
            let lv = self.lvalue(&t.name);
            self.line(&format!("{} = {}", lv, value));
            return;
        }
        let mut c = self.var(&t.name);
        for i in &t.indexes[..t.indexes.len() - 1] {
            c = format!("p_index({}, {})", c, self.expr(i));
        }
        let last = self.expr(t.indexes.last().unwrap());
        self.line(&format!("p_set_index({}, {}, {})", c, last, value));
    }

    fn block(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            self.stmt(s);
        }
    }

    fn body(&mut self, stmts: &[Stmt]) {
        self.depth += 1;
        self.block(stmts);
        self.line("pass");
        self.depth -= 1;
    }

    fn stmt(&mut self, s: &Stmt) {
        self.line(&format!("p_line[0] = {}", s.line));
        self.cur_line = s.line;
        match &s.kind {
            StmtKind::Print { args, style } => {
                let st = match style {
                    PrintStyle::Normal => 0,
                    PrintStyle::NoNewline => 3,
                };
                let a: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                self.line(&format!("p_print([{}], {})", a.join(", "), st));
            }
            StmtKind::NewVar { name, value, .. } => {
                let v = self.expr(value);
                let lv = self.lvalue(name);
                self.line(&format!("{} = {}", lv, v));
            }
            StmtKind::Assign { target, value } => {
                let t = self.fresh("t");
                let v = self.expr(value);
                self.line(&format!("{} = {}", t, v));
                self.store(target, &t);
            }
            StmtKind::Compound { target, op, value } => {
                let f = match op {
                    CompoundOp::AddTo => "p_add_to",
                    CompoundOp::Sub => "p_sub",
                    CompoundOp::Mul => "p_mul",
                    CompoundOp::Div => "p_div",
                };
                let cur = self.target_get(target);
                let v = self.expr(value);
                let t = self.fresh("t");
                self.line(&format!("{} = {}({}, {})", t, f, cur, v));
                self.store(target, &t);
            }
            StmtKind::Remove { value, target } => {
                let cur = self.target_get(target);
                let v = self.expr(value);
                self.line(&format!("p_remove_from({}, {})", cur, v));
            }
            StmtKind::If { branches, otherwise } => {
                for (i, (c, b)) in branches.iter().enumerate() {
                    let ln = c.line;
                    self.cur_line = ln;
                    let c = self.expr(c);
                    if i == 0 {
                        self.line(&format!("if p_truth({}):", c));
                    } else {
                        self.line(&format!("elif p_at({}) and p_truth({}):", ln, c));
                    }
                    self.body(b);
                }
                if let Some(b) = otherwise {
                    self.line("else:");
                    self.body(b);
                }
            }
            StmtKind::While { cond, body } => {
                let c = self.expr(cond);
                self.line(&format!("while p_at({}) and p_truth({}):", s.line, c));
                self.body(body);
            }
            StmtKind::Repeat { times, body } => {
                let n = self.expr(times);
                let r = self.fresh("r");
                self.line(&format!("for {} in p_repeat({}):", r, n));
                self.body(body);
            }
            StmtKind::Count { var, from, to, body } => {
                let c = self.fresh("c");
                let (a, b) = (self.expr(from), self.expr(to));
                self.line(&format!("for {} in p_count({}, {}):", c, a, b));
                let lv = self.lvalue(var);
                self.line(&format!("    {} = {}", lv, c));
                self.body(body);
            }
            StmtKind::ForEach { var, iter, body } => {
                let c = self.fresh("item");
                let it = self.expr(iter);
                self.line(&format!("for {} in p_items({}):", c, it));
                let lv = self.lvalue(var);
                self.line(&format!("    {} = {}", lv, c));
                self.body(body);
            }
            StmtKind::Break => self.line("break"),
            StmtKind::Continue => self.line("continue"),
            StmtKind::Return(e) => {
                let v = e.as_ref().map(|e| self.expr(e)).unwrap_or_else(|| "None".into());
                self.line(&format!("return {}", v));
            }
            StmtKind::Call(e) => {
                let c = self.expr(e);
                self.line(&c);
            }
            StmtKind::Assert { cond, src } => {
                let c = self.expr(cond);
                self.line(&format!("p_assert({}, {})", c, quote(src)));
            }
            StmtKind::Sleep { amount } => {
                let a = self.expr(amount);
                self.line(&format!("p_sleep({})", a));
            }
            StmtKind::ClearScreen => self.line("p_write(\"\\x1b[2J\\x1b[H\")"),
            StmtKind::DrawPotato => self.line("p_write(P_SPUD)"),
            StmtKind::Exit(e) => {
                let v = e.as_ref().map(|e| self.expr(e)).unwrap_or_else(|| "0".into());
                self.line(&format!("p_exit({})", v));
            }
        }
    }
}
