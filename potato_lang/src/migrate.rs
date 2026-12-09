//! F6: migrate PotatoLang 1.x "Russet" and 2.0-alpha programs to Yukon.
//!
//! Russet is first read with the parser kept in `legacy`; the alpha adapter then rewrites
//! the old expression/library surface and uses F5 to print canonical Yukon. Comments stay.
//! Numeric, input and output compatibility helpers preserve the old behavior,
//! except where a note says otherwise (for example when a 1.0 `count` loop's direction can
//! only be guessed).

use std::collections::{HashMap, HashSet};

use crate::builtins;
use crate::error::PResult;
use crate::legacy::ast::*;
use crate::legacy::lexer as old_lexer;
use crate::lexer::quote_text;
use crate::parser::{KEYWORDS, STATEMENT_CALLS};

mod alpha;

/// The result of a migration.
pub struct Migration {
    /// The program in 2.0 syntax.
    pub source: String,
    /// Things a person should look at, as (line in the old file, note).
    pub notes: Vec<(usize, String)>,
}

/// Migrate 1.x or 2.0-alpha to Yukon. Migration deliberately uses the old grammar: in its
/// input `^` means power and ordinary strings interpolate. Use `fmt` for Yukon input.
pub fn migrate(src: &str) -> PResult<Migration> {
    if crate::parser::parse_program(src).is_ok() {
        return alpha::migrate(src);
    }
    // Annotated alpha drafts use the Yukon type syntax but the old expression surface.
    if alpha::has_annotations(src) {
        return alpha::migrate_annotated(src);
    }
    let prog = crate::legacy::parser::parse_program(src)?;
    let mut m = Migrator::new(src, &prog);
    m.analyse();
    m.program();
    let mut out = m.out;
    while out.ends_with("\n\n") {
        out.pop();
    }
    if out.is_empty() {
        out.push('\n');
    }
    // The printer already writes the canonical form; formatting again makes sure of it.
    if let Ok(f) = crate::fmt::format_source(&out) {
        out = f;
    }
    let mut result = alpha::migrate(&out)?;
    m.notes.append(&mut result.notes);
    result.notes = m.notes;
    Ok(result)
}

/// What happens to a `new var` / input line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Decision {
    Let,
    Var,
    Assign,
}

struct Migrator<'a> {
    prog: &'a Program,
    src_lines: Vec<&'a str>,
    /// Comments by old line number, already turned into `# ...` text.
    full_comments: Vec<(usize, String)>,
    trailing: HashMap<usize, String>,
    next_comment: usize,
    /// line of a `new var`/input statement -> what it becomes.
    decisions: HashMap<usize, Decision>,
    /// line of a statement -> names to declare with `var name = nothing` just before it.
    hoists: HashMap<usize, Vec<String>>,
    renames: HashMap<String, String>,
    fn_renames: HashMap<String, String>,
    out: String,
    depth: usize,
    notes: Vec<(usize, String)>,
    last_line: usize,
}

#[derive(Default)]
struct NameInfo {
    /// (line, line of the top-level statement of the scope that holds it, nested?)
    decls: Vec<(usize, usize, bool)>,
    loops: Vec<usize>,
    loop_top: Option<usize>,
    assigned: bool,
}

impl<'a> Migrator<'a> {
    fn new(src: &'a str, prog: &'a Program) -> Self {
        let src_lines: Vec<&str> = src.lines().map(|l| l.trim_end_matches('\r')).collect();
        let mut full_comments = Vec::new();
        let mut trailing = HashMap::new();
        for (i, raw) in src_lines.iter().enumerate() {
            let no = i + 1;
            let t = raw.trim();
            if t.is_empty() {
                continue;
            }
            if old_lexer::is_comment_line(t) {
                full_comments.push((no, convert_comment(t)));
                continue;
            }
            if let Ok(toks) = old_lexer::lex_line(raw, no, 0) {
                if let Some(last) = toks.last() {
                    let rest: String = raw.chars().skip(last.col - 1 + last.len).collect();
                    let r = rest.trim();
                    if r.starts_with('#') || r.starts_with("//") {
                        trailing.insert(no, convert_comment(r));
                    }
                }
            }
        }
        let mut m = Migrator {
            prog,
            src_lines,
            full_comments,
            trailing,
            next_comment: 0,
            decisions: HashMap::new(),
            hoists: HashMap::new(),
            renames: HashMap::new(),
            fn_renames: HashMap::new(),
            out: String::new(),
            depth: 0,
            notes: Vec::new(),
            last_line: 0,
        };
        // Names that are keywords in 2.0 get a trailing underscore.
        let mut names: Vec<String> = prog.globals.clone();
        for f in &prog.funcs {
            names.extend(f.locals.iter().cloned());
            let taken = KEYWORDS.contains(&f.name.as_str()) || builtins::find(&f.name).is_some() || STATEMENT_CALLS.contains(&f.name.as_str()) || f.name == "draw";
            if taken {
                m.fn_renames.insert(f.name.clone(), format!("{}_", f.name));
                m.notes.push((f.line, format!("the function '{}' is now called '{}_' ('{}' is taken in 2.0)", f.name, f.name, f.name)));
            }
        }
        for n in names {
            if KEYWORDS.contains(&n.as_str()) && !m.renames.contains_key(&n) {
                m.renames.insert(n.clone(), format!("{}_", n));
                m.notes.push((0, format!("the variable '{}' is now called '{}_' ('{}' is a keyword in 2.0)", n, n, n)));
            }
        }
        m
    }

    fn name(&self, n: &str) -> String {
        self.renames.get(n).cloned().unwrap_or_else(|| n.to_string())
    }

    // ------------------------------------------------------------------ analysis

    fn analyse(&mut self) {
        let prog = self.prog;
        let mut global: HashMap<String, NameInfo> = HashMap::new();
        scan(&prog.stmts, 0, None, &mut global, &HashSet::new());
        for f in &prog.funcs {
            let locals: HashSet<String> = f.locals.iter().cloned().collect();
            let mut info: HashMap<String, NameInfo> = HashMap::new();
            for p in &f.params {
                info.entry(p.clone()).or_default().assigned = true;
            }
            let mut outside = Vec::new();
            scan_fn(&f.body, &locals, &mut outside);
            for n in outside {
                global.entry(n).or_default().assigned = true;
            }
            scan(&f.body, 0, None, &mut info, &locals);
            self.decide(info, &f.params);
        }
        self.decide(global, &[]);
    }

    fn decide(&mut self, info: HashMap<String, NameInfo>, params: &[String]) {
        let mut names: Vec<(&String, &NameInfo)> = info.iter().collect();
        names.sort_by_key(|(n, _)| (*n).clone());
        for (name, ni) in names {
            if params.contains(name) {
                // Parameters already exist (and may change): every `new var` of one is a change.
                for (l, _, _) in &ni.decls {
                    self.decisions.insert(*l, Decision::Assign);
                }
                continue;
            }
            let mutable = ni.decls.len() > 1 || ni.assigned || (!ni.loops.is_empty() && !ni.decls.is_empty());
            if ni.decls.is_empty() {
                if ni.assigned && !ni.loops.is_empty() {
                    // A loop variable that the program changes: it needs a real `var`.
                    if let Some(top) = ni.loop_top {
                        self.hoists.entry(top).or_default().push(name.clone());
                    }
                }
                continue;
            }
            let mut decls = ni.decls.clone();
            decls.sort();
            let (first, top, nested) = decls[0];
            if !nested || decls.len() == 1 {
                self.decisions.insert(first, if mutable { Decision::Var } else { Decision::Let });
                for (l, _, _) in &decls[1..] {
                    self.decisions.insert(*l, Decision::Assign);
                }
            } else {
                self.hoists.entry(top).or_default().push(name.clone());
                for (l, _, _) in &decls {
                    self.decisions.insert(*l, Decision::Assign);
                }
            }
        }
    }

    // ------------------------------------------------------------------ output

    fn note(&mut self, line: usize, msg: impl Into<String>) {
        self.notes.push((line, msg.into()));
    }

    fn blank_before(&mut self, line: usize) {
        if line >= 2 && self.src_lines.get(line - 2).map(|l| l.trim().is_empty()).unwrap_or(false) && !self.out.is_empty() && !self.out.ends_with("\n\n") {
            self.out.push('\n');
        }
    }

    /// Emit the full-line comments that come before `line`.
    fn comments_before(&mut self, line: usize) {
        while self.next_comment < self.full_comments.len() && self.full_comments[self.next_comment].0 < line {
            let (l, text) = self.full_comments[self.next_comment].clone();
            self.next_comment += 1;
            self.blank_before(l);
            self.put(&text);
        }
        // Comments at the end of lines that are not statements (like `end  # done`).
        let mut orphans: Vec<usize> = self.trailing.keys().copied().filter(|l| *l < line && *l > self.last_line).collect();
        orphans.sort();
        for l in orphans {
            if let Some(t) = self.trailing.remove(&l) {
                self.put(&t);
            }
        }
    }

    fn put(&mut self, s: &str) {
        for _ in 0..self.depth {
            self.out.push_str("    ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    /// Start a statement's line: comments and blank lines before it, then the text.
    fn open_line(&mut self, line: usize, text: &str) {
        self.comments_before(line);
        self.blank_before(line);
        if let Some(names) = self.hoists.remove(&line) {
            for n in names {
                let n = self.name(&n);
                self.put(&format!("var {} = nothing", n));
            }
        }
        let mut t = text.to_string();
        if let Some(c) = self.trailing.remove(&line) {
            t.push(' ');
            t.push_str(&c);
        }
        self.put(&t);
        self.last_line = line;
    }

    fn program(&mut self) {
        let prog = self.prog;
        // Functions go back where they were written, between the top-level statements.
        enum Item<'p> {
            S(&'p Stmt),
            F(&'p FuncDef),
        }
        let mut items: Vec<(usize, Item)> = prog.stmts.iter().map(|s| (s.line, Item::S(s))).collect();
        items.extend(prog.funcs.iter().map(|f| (f.line, Item::F(f))));
        items.sort_by_key(|(l, _)| *l);
        for (_, it) in items {
            match it {
                Item::S(s) => self.stmt(s),
                Item::F(f) => self.function(f),
            }
        }
        self.comments_before(usize::MAX);
    }

    fn function(&mut self, f: &FuncDef) {
        let name = self.fn_renames.get(&f.name).cloned().unwrap_or_else(|| f.name.clone());
        let params: Vec<String> = f.params.iter().map(|p| self.name(p)).collect();
        self.open_line(f.line, &format!("fn {}({})", name, params.join(", ")));
        self.body(&f.body);
        self.put("end");
    }

    fn body(&mut self, stmts: &[Stmt]) {
        self.depth += 1;
        for s in stmts {
            self.stmt(s);
        }
        self.depth -= 1;
    }

    fn stmt(&mut self, s: &Stmt) {
        let line = s.line;
        match &s.kind {
            StmtKind::Print { args, style } => {
                let text = match style {
                    PrintStyle::Normal | PrintStyle::NoNewline => {
                        let kw = if *style == PrintStyle::Normal { "say" } else { "write" };
                        if args.is_empty() {
                            kw.to_string()
                        } else {
                            format!("{} {}", kw, self.list(args))
                        }
                    }
                    PrintStyle::Yell | PrintStyle::Whisper => {
                        let f = if *style == PrintStyle::Yell { "upper" } else { "lower" };
                        if args.is_empty() {
                            "say".to_string()
                        } else if args.len() == 1 && is_text(&args[0]) {
                            format!("say {}({})", f, self.expr(&args[0], 0))
                        } else {
                            let mut parts = Vec::new();
                            for (i, a) in args.iter().enumerate() {
                                if i > 0 {
                                    parts.push(Expr { kind: ExprKind::Text(" ".into()), line: a.line, col: a.col, len: a.len });
                                }
                                parts.push(a.clone());
                            }
                            let e = Expr { kind: ExprKind::Interp(parts), line, col: 0, len: 0 };
                            format!("say {}({})", f, self.expr(&e, 0))
                        }
                    }
                };
                self.open_line(line, &text);
            }
            StmtKind::NewVar { name, value } => {
                let v = self.expr(value, 0);
                self.declare(line, name, &v);
            }
            StmtKind::Input { var, kind, prompt } => {
                let p = match prompt {
                    Some(p) => self.expr(p, 0),
                    None => quote_text("Enter input: \n"),
                };
                let v = match kind {
                    InputKind::Text => format!("ask({})", p),
                    InputKind::Number => format!("ask_num({})", p),
                    InputKind::Int => format!("int(ask({}))", p),
                    InputKind::Float => format!("float(ask({}))", p),
                };
                if matches!(kind, InputKind::Int | InputKind::Float) {
                    self.note(line, "input that is not a number now stops with int()/float()'s message");
                }
                self.declare(line, var, &v);
            }
            StmtKind::Assign { target, value } => {
                let t = format!("{} = {}", self.target(target), self.expr(value, 0));
                self.open_line(line, &t);
            }
            StmtKind::Compound { target, op, value } => {
                let o = match op {
                    CompoundOp::AddTo => "+=",
                    CompoundOp::Sub => "-=",
                    CompoundOp::Mul => "*=",
                    CompoundOp::Div => "/=",
                };
                let t = format!("{} {} {}", self.target(target), o, self.expr(value, 0));
                self.open_line(line, &t);
            }
            StmtKind::Remove { value, target } => {
                let t = format!("remove({}, {})", self.target(target), self.expr(value, 0));
                self.open_line(line, &t);
            }
            StmtKind::If { branches, otherwise } => {
                for (i, (c, b)) in branches.iter().enumerate() {
                    let cond = self.expr(c, 0);
                    if i == 0 {
                        self.open_line(line, &format!("if {}", cond));
                    } else {
                        self.comments_before(c.line);
                        self.put_middle(c.line, &format!("elif {}", cond));
                    }
                    self.body(b);
                }
                if let Some(b) = otherwise {
                    let el = b.first().map(|s| s.line.saturating_sub(1)).unwrap_or(0);
                    self.put_middle(el, "else");
                    self.body(b);
                }
                self.put("end");
            }
            StmtKind::While { cond, body } => {
                let c = self.expr(cond, 0);
                self.open_line(line, &format!("while {}", c));
                self.body(body);
                self.put("end");
            }
            StmtKind::Loop { body } => {
                self.open_line(line, "while true");
                self.body(body);
                self.put("end");
            }
            StmtKind::Repeat { times, body } => {
                let t = self.expr(times, 0);
                self.open_line(line, &format!("repeat {}", t));
                self.body(body);
                self.put("end");
            }
            StmtKind::Count { var, from, to, step, body } => {
                let head = self.count_head(line, from, to, step.as_ref());
                let v = self.name(var);
                self.open_line(line, &format!("for {} in {}", v, head));
                self.body(body);
                self.put("end");
            }
            StmtKind::ForEach { var, iter, body } => {
                let t = format!("for {} in {}", self.name(var), self.expr(iter, 0));
                self.open_line(line, &t);
                self.body(body);
                self.put("end");
            }
            StmtKind::Break => self.open_line(line, "break"),
            StmtKind::Continue => self.open_line(line, "continue"),
            StmtKind::Return(e) => {
                let t = match e {
                    Some(e) => format!("ret {}", self.expr(e, 0)),
                    None => "ret".to_string(),
                };
                self.open_line(line, &t);
            }
            StmtKind::Call(e) => {
                let t = self.expr(e, 0);
                self.open_line(line, &t);
            }
            StmtKind::Sleep { amount, ms_per_unit } => {
                let t = if *ms_per_unit == 1 {
                    format!("sleep({})", self.expr(amount, 0))
                } else {
                    format!("sleep({} * {})", self.expr(amount, 6), ms_per_unit)
                };
                self.open_line(line, &t);
            }
            StmtKind::ClearScreen => self.open_line(line, "clear()"),
            StmtKind::DrawPotato => self.open_line(line, "draw potato"),
            StmtKind::Exit(e) => {
                let t = match e {
                    Some(e) => format!("exit({})", self.expr(e, 0)),
                    None => "exit()".to_string(),
                };
                self.open_line(line, &t);
            }
        }
    }

    /// `elif` / `else` lines, at the depth of their `if`.
    fn put_middle(&mut self, line: usize, text: &str) {
        let mut t = text.to_string();
        if line > 0 {
            if let Some(c) = self.trailing.remove(&line) {
                t.push(' ');
                t.push_str(&c);
            }
        }
        self.put(&t);
    }

    fn declare(&mut self, line: usize, name: &str, value: &str) {
        let n = self.name(name);
        let t = match self.decisions.get(&line).copied().unwrap_or(Decision::Var) {
            Decision::Let => format!("let {} = {}", n, value),
            Decision::Var => format!("var {} = {}", n, value),
            Decision::Assign => format!("{} = {}", n, value),
        };
        self.open_line(line, &t);
    }

    /// The part after `in` for a 1.0 `count` loop (which included its end, and could count down).
    fn count_head(&mut self, line: usize, from: &Expr, to: &Expr, step: Option<&Expr>) -> String {
        let a = self.expr(from, 0);
        let lit = |e: &Expr| match e.kind {
            ExprKind::Int(n) => Some(n),
            _ => None,
        };
        let step_lit = step.map(lit);
        let up = match (step_lit, lit(from), lit(to)) {
            (Some(Some(s)), _, _) => s > 0,
            (Some(None), _, _) => {
                self.note(line, "this count loop has a step that is not a plain number; I assumed it counts up");
                true
            }
            (None, Some(x), Some(y)) => x <= y,
            (None, None, Some(y)) if y <= 1 => {
                self.note(line, "this count loop's direction depends on its values; I assumed it counts down (to 1 or 0)");
                false
            }
            (None, _, _) => {
                self.note(line, "this count loop's direction depends on its values; I assumed it counts up (start <= end)");
                true
            }
        };
        // The end, moved one step past the last value (2.0 ranges leave the end out).
        let end = match lit(to) {
            Some(n) if up => n.checked_add(1).map(int_lit),
            Some(n) => n.checked_sub(1).map(int_lit),
            None => None,
        }
        .unwrap_or_else(|| match &to.kind {
            // `count i from 0 to length of xs - 1` becomes `for i in 0..len(xs)`.
            ExprKind::Binary(BinOp::Sub, x, one) if up && matches!(one.kind, ExprKind::Int(1)) => self.expr(x, 5),
            ExprKind::Binary(BinOp::Add, x, one) if !up && matches!(one.kind, ExprKind::Int(1)) => self.expr(x, 5),
            _ => format!("{} {} 1", self.expr(to, 5), if up { "+" } else { "-" }),
        });
        match step {
            None if up => format!("{}..{}", a, end),
            None => format!("range({}, {}, -1)", a, end),
            Some(s) => format!("range({}, {}, {})", a, end, self.expr(s, 0)),
        }
    }

    fn target(&self, t: &Target) -> String {
        let mut s = self.name(&t.name);
        for i in &t.indexes {
            s.push('[');
            s.push_str(&self.expr(i, 0));
            s.push(']');
        }
        s
    }

    fn list(&self, items: &[Expr]) -> String {
        items.iter().map(|e| self.expr(e, 0)).collect::<Vec<_>>().join(", ")
    }

    /// Print an expression; wrap it in brackets if it binds looser than `min`.
    fn expr(&self, e: &Expr, min: u8) -> String {
        let (prec, s) = self.expr_inner(e);
        if prec < min {
            format!("({})", s)
        } else {
            s
        }
    }

    fn expr_inner(&self, e: &Expr) -> (u8, String) {
        match &e.kind {
            // The smallest whole number can't be written as one literal.
            ExprKind::Int(n) if *n == i64::MIN => (5, "-9223372036854775807 - 1".to_string()),
            ExprKind::Int(n) => (if *n < 0 { 7 } else { 10 }, n.to_string()),
            ExprKind::Float(f) => {
                let mut s = format!("{}", f);
                if !s.contains('.') {
                    s.push_str(".0");
                }
                (if *f < 0.0 || (*f == 0.0 && f.is_sign_negative()) { 7 } else { 10 }, s)
            }
            ExprKind::Text(s) => (10, quote_text(s)),
            ExprKind::Bool(b) => (10, b.to_string()),
            ExprKind::Nothing => (10, "nothing".into()),
            ExprKind::List(items) => (10, format!("[{}]", self.list(items))),
            ExprKind::Var(n) => (10, self.name(n)),
            ExprKind::Interp(parts) => {
                let mut s = String::from("\"");
                for p in parts {
                    match &p.kind {
                        ExprKind::Text(t) => {
                            let q = quote_text(t);
                            s.push_str(&q[1..q.len() - 1]);
                        }
                        _ => {
                            s.push('{');
                            s.push_str(&self.expr(p, 0));
                            s.push('}');
                        }
                    }
                }
                s.push('"');
                (10, s)
            }
            ExprKind::Neg(x) => (7, format!("-{}", self.expr(x, 7))),
            ExprKind::Not(x) => (3, format!("not {}", self.expr(x, 3))),
            ExprKind::And(a, b) => (2, format!("{} and {}", self.expr(a, 2), self.expr(b, 3))),
            ExprKind::Or(a, b) => (1, format!("{} or {}", self.expr(a, 1), self.expr(b, 2))),
            ExprKind::Binary(op, a, b) => match op {
                BinOp::Pow => (8, format!("{} ^ {}", self.expr(a, 9), self.expr(b, 7))),
                BinOp::Mul | BinOp::Div | BinOp::Mod => (6, format!("{} {} {}", self.expr(a, 6), op.symbol(), self.expr(b, 7))),
                BinOp::Add | BinOp::Sub => (5, format!("{} {} {}", self.expr(a, 5), op.symbol(), self.expr(b, 6))),
                _ => (4, format!("{} {} {}", self.expr(a, 5), op.symbol(), self.expr(b, 5))),
            },
            ExprKind::Index(x, i) => (9, format!("{}[{}]", self.expr(x, 9), self.expr(i, 0))),
            ExprKind::Call(name, args) => {
                let n = match name.as_str() {
                    "length" => "len".to_string(),
                    "chips" => "chars".to_string(),
                    other => self.fn_renames.get(other).cloned().unwrap_or_else(|| other.to_string()),
                };
                if name == "range" && args.len() == 2 && self.prog.func_map.get("range").is_none() {
                    return (10, self.old_range(&args[0], &args[1]));
                }
                (10, format!("{}({})", n, self.list(args)))
            }
        }
    }

    /// 1.0 `range(a, b)` included b, and counted down when a > b.
    fn old_range(&self, a: &Expr, b: &Expr) -> String {
        let lit = |e: &Expr| match e.kind {
            ExprKind::Int(n) => Some(n),
            _ => None,
        };
        let sa = self.expr(a, 0);
        match (lit(a), lit(b)) {
            (Some(x), Some(y)) if x > y && y > i64::MIN => format!("range({}, {}, -1)", sa, int_lit(y - 1)),
            (_, Some(y)) if y < i64::MAX => format!("range({}, {})", sa, int_lit(y + 1)),
            _ => format!("range({}, {} + 1)", sa, self.expr(b, 5)),
        }
    }
}

/// Is this expression always text?
fn is_text(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Text(_) | ExprKind::Interp(_) => true,
        ExprKind::Binary(BinOp::Add, a, b) => is_text(a) || is_text(b),
        _ => false,
    }
}

/// A whole number as PotatoLang source (the smallest one can't be a single literal).
fn int_lit(n: i64) -> String {
    if n == i64::MIN {
        "(-9223372036854775807 - 1)".to_string()
    } else {
        n.to_string()
    }
}

fn convert_comment(t: &str) -> String {
    let body = if let Some(r) = t.strip_prefix("//") {
        r
    } else if let Some(r) = t.strip_prefix("btw") {
        r
    } else if let Some(r) = t.strip_prefix('#') {
        r
    } else {
        t
    };
    let body = body.trim_end();
    if body.is_empty() {
        "#".to_string()
    } else if body.starts_with(' ') {
        format!("#{}", body)
    } else {
        format!("# {}", body)
    }
}

/// Record declarations, loop variables and changes in one scope. `top` is the line of the
/// statement at depth 0 that holds what is being scanned.
fn scan(stmts: &[Stmt], depth: usize, top: Option<usize>, info: &mut HashMap<String, NameInfo>, _locals: &HashSet<String>) {
    for s in stmts {
        let top_here = top.unwrap_or(s.line);
        let nested = depth > 0;
        match &s.kind {
            StmtKind::NewVar { name, .. } => info.entry(name.clone()).or_default().decls.push((s.line, top_here, nested)),
            StmtKind::Input { var, .. } => info.entry(var.clone()).or_default().decls.push((s.line, top_here, nested)),
            StmtKind::Assign { target, .. } | StmtKind::Compound { target, .. } if target.indexes.is_empty() => {
                info.entry(target.name.clone()).or_default().assigned = true;
            }
            StmtKind::Count { var, body, .. } | StmtKind::ForEach { var, body, .. } => {
                let ni = info.entry(var.clone()).or_default();
                ni.loops.push(s.line);
                if ni.loop_top.is_none() {
                    ni.loop_top = Some(top_here);
                }
                scan(body, depth + 1, Some(top_here), info, _locals);
            }
            StmtKind::If { branches, otherwise } => {
                for (_, b) in branches {
                    scan(b, depth + 1, Some(top_here), info, _locals);
                }
                if let Some(b) = otherwise {
                    scan(b, depth + 1, Some(top_here), info, _locals);
                }
            }
            StmtKind::While { body, .. } | StmtKind::Loop { body } | StmtKind::Repeat { body, .. } => scan(body, depth + 1, Some(top_here), info, _locals),
            _ => {}
        }
    }
}

/// Names a function changes that are not its own (so they are globals that change).
fn scan_fn(stmts: &[Stmt], locals: &HashSet<String>, out: &mut Vec<String>) {
    let mut assigned = Vec::new();
    assigned_names(stmts, &mut assigned);
    for n in assigned {
        if !locals.contains(&n) {
            out.push(n);
        }
    }
}
