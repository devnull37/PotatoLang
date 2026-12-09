//! Bake PotatoLang into JavaScript (Node.js).

use super::{fill_prelude, place_of, quote, Place};
use crate::ast::*;

const PRELUDE: &str = include_str!("prelude.js");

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
    g.out.push_str("#!/usr/bin/env node\n");
    g.out.push_str(&format!("// Baked from {} by PotatoLang {}. 🥔\n// Run it with:  node {}\n\"use strict\";\n", source_name, crate::VERSION, source_name.trim_end_matches(".ptl").to_string() + ".js"));
    g.out.push_str(&fill_prelude(PRELUDE, "/*", "*/", quote));
    g.out.push_str("\n// ---- your program ----\n");
    let globals: Vec<String> = prog.globals.iter().map(|n| format!("v_{}: null", n)).collect();
    g.out.push_str(&format!("const g = {{ {} }};\n", globals.join(", ")));
    for f in &prog.funcs {
        g.locals = Some(&f.locals);
        let params: Vec<String> = f.params.iter().map(|p| format!("v_{}", p)).collect();
        g.out.push_str(&format!("\nfunction f_{}({}) {{\n", f.name, params.join(", ")));
        let extra: Vec<String> = f.locals.iter().filter(|l| !f.params.contains(l)).map(|l| format!("v_{} = null", l)).collect();
        if !extra.is_empty() {
            g.out.push_str(&format!("  let {};\n", extra.join(", ")));
        }
        g.out.push_str(&format!("  p_enter({});\n  try {{\n", quote(&f.name)));
        g.depth = 2;
        g.block(&f.body);
        g.out.push_str("    return null;\n  } finally { p_depth--; }\n}\n");
    }
    g.locals = None;
    g.out.push_str("\nfunction main() {\n");
    g.depth = 1;
    g.block(&prog.stmts);
    g.out.push_str("}\n\np_main(main);\n");
    g.out
}

impl<'a> Gen<'a> {
    fn line(&mut self, s: &str) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn fresh(&mut self, base: &str) -> String {
        self.tmp += 1;
        format!("{}{}", base, self.tmp)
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
            ExprKind::Int(n) => format!("{}n", n),
            ExprKind::Float(f) => format!("{:?}", f),
            ExprKind::Text(s) => quote(s),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Nothing => "null".into(),
            ExprKind::List(items) => format!("[{}]", items.iter().map(|i| self.expr(i)).collect::<Vec<_>>().join(", ")),
            ExprKind::Var(n) => self.var(n),
            ExprKind::Interp(parts) => format!("p_cat([{}])", parts.iter().map(|i| self.expr(i)).collect::<Vec<_>>().join(", ")),
            ExprKind::Neg(x) => format!("p_neg({})", self.expr(x)),
            ExprKind::Not(x) => format!("!p_truth({})", self.expr(x)),
            ExprKind::And(a, b) => format!("(p_truth({}) && p_truth({}))", self.expr(a), self.expr(b)),
            ExprKind::Or(a, b) => format!("(p_truth({}) || p_truth({}))", self.expr(a), self.expr(b)),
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
                    BinOp::Ne => format!("!p_eq({}, {})", a, b),
                    BinOp::In => format!("p_in({}, {})", a, b),
                    BinOp::NotIn => format!("!p_in({}, {})", a, b),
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

    /// The current value of a target (`x` or `x[1][2]`).
    fn target_get(&self, t: &Target) -> String {
        let mut s = self.var(&t.name);
        for i in &t.indexes {
            s = format!("p_index({}, {})", s, self.expr(i));
        }
        s
    }

    fn store(&mut self, t: &Target, value: &str) {
        if t.indexes.is_empty() {
            let lv = self.lvalue(&t.name);
            if matches!(place_of(&t.name, self.locals, self.prog), Place::Unknown) {
                self.line(&format!("p_undef({});", quote(&t.name)));
            }
            self.line(&format!("{} = {};", lv, value));
            return;
        }
        let mut c = self.var(&t.name);
        for i in &t.indexes[..t.indexes.len() - 1] {
            c = format!("p_index({}, {})", c, self.expr(i));
        }
        let last = self.expr(t.indexes.last().unwrap());
        self.line(&format!("p_set_index({}, {}, {});", c, last, value));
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
        self.line(&format!("p_line = {};", s.line));
        self.cur_line = s.line;
        match &s.kind {
            StmtKind::Print { args, style } => {
                let st = match style {
                    PrintStyle::Normal => 0,
                    PrintStyle::NoNewline => 3,
                };
                let a: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                self.line(&format!("p_print([{}], {});", a.join(", "), st));
            }
            StmtKind::NewVar { name, value, .. } => {
                let v = self.expr(value);
                let lv = self.lvalue(name);
                self.line(&format!("{} = {};", lv, v));
            }
            StmtKind::Assign { target, value } => {
                let t = self.fresh("t");
                let v = self.expr(value);
                self.line(&format!("{{ const {} = {};", t, v));
                self.store(target, &t);
                self.line("}");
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
                self.line(&format!("{{ const {} = {}({}, {});", t, f, cur, v));
                self.store(target, &t);
                self.line("}");
            }
            StmtKind::Remove { value, target } => {
                let cur = self.target_get(target);
                let v = self.expr(value);
                self.line(&format!("p_remove_from({}, {});", cur, v));
            }
            StmtKind::If { branches, otherwise } => {
                for (i, (c, b)) in branches.iter().enumerate() {
                    let ln = c.line;
                    self.cur_line = ln;
                    let c = self.expr(c);
                    if i == 0 {
                        self.line(&format!("if (p_truth({})) {{", c));
                    } else {
                        self.line(&format!("}} else if ((p_line = {}, p_truth({}))) {{", ln, c));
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
                self.line(&format!("while ((p_line = {}, p_truth({}))) {{", s.line, c));
                self.body(body);
                self.line("}");
            }
            StmtKind::Repeat { times, body } => {
                let r = self.fresh("r");
                let n = self.expr(times);
                self.line(&format!("for (let {r} = p_repeat({n}); {r} > 0n; {r}--) {{"));
                self.body(body);
                self.line("}");
            }
            StmtKind::Count { var, from, to, body } => {
                let c = self.fresh("c");
                let (a, b) = (self.expr(from), self.expr(to));
                self.line(&format!("for (const {} of p_count({}, {})) {{", c, a, b));
                let lv = self.lvalue(var);
                self.line(&format!("  {} = {};", lv, c));
                self.body(body);
                self.line("}");
            }
            StmtKind::ForEach { var, iter, body } => {
                let c = self.fresh("item");
                let it = self.expr(iter);
                self.line(&format!("for (const {} of p_items({})) {{", c, it));
                let lv = self.lvalue(var);
                self.line(&format!("  {} = {};", lv, c));
                self.body(body);
                self.line("}");
            }
            StmtKind::Break => self.line("break;"),
            StmtKind::Continue => self.line("continue;"),
            StmtKind::Return(e) => {
                let v = e.as_ref().map(|e| self.expr(e)).unwrap_or_else(|| "null".into());
                self.line(&format!("return {};", v));
            }
            StmtKind::Call(e) => {
                let c = self.expr(e);
                self.line(&format!("{};", c));
            }
            StmtKind::Assert { cond, src } => {
                let c = self.expr(cond);
                self.line(&format!("p_assert({}, {});", c, quote(src)));
            }
            StmtKind::Sleep { amount } => {
                let a = self.expr(amount);
                self.line(&format!("p_sleep({});", a));
            }
            StmtKind::ClearScreen => self.line("p_write(\"\\x1b[2J\\x1b[H\");"),
            StmtKind::DrawPotato => self.line("p_write(p_spud);"),
            StmtKind::Exit(e) => {
                let v = e.as_ref().map(|e| self.expr(e)).unwrap_or_else(|| "0n".into());
                self.line(&format!("p_exit({});", v));
            }
        }
    }
}
