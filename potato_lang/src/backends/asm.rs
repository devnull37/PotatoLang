//! Bake PotatoLang into x86-64 assembly: GNU `as`, Intel syntax, Linux, no libc.
//!
//! The output is one `.s` file: a hand-written runtime (`asm/rt_*.s`, see `asm/ABI.md`)
//! followed by the code for the program. Every value is 16 bytes (a tag and a payload), every
//! expression leaves its value in `(rax, rdx)`, and temporaries live on the machine stack in
//! 16-byte steps, so the stack is always aligned for calls. Assemble and link with:
//!
//! ```text
//! as prog.s -o prog.o && ld -z noseparate-code --gc-sections -s -e _start prog.o -o prog
//! ```

use super::{place_of, Place};
use crate::ast::*;
use crate::facts;
use std::collections::HashMap;
use std::fmt::Write as _;

#[path = "asm/yukon.rs"]
mod yukon;
pub use yukon::{bake_source, bake_yukon, dispatch};

/// The runtime, in the order it must be concatenated.
const RUNTIME: &[(&str, &str)] = &[
    ("rt_core.s", include_str!("asm/rt_core.s")),
    ("rt_gc.s", include_str!("asm/rt_gc.s")),
    ("rt_float.s", include_str!("asm/rt_float.s")),
    ("rt_ops.s", include_str!("asm/rt_ops.s")),
    ("rt_text.s", include_str!("asm/rt_text.s")),
    ("rt_list.s", include_str!("asm/rt_list.s")),
    ("rt_misc.s", include_str!("asm/rt_misc.s")),
];

/// Every runtime symbol the generated code (or one runtime part) may call. If a part of the
/// runtime does not define one yet, the baker adds a stub that stops with a clear message,
/// so half-cooked runtimes still assemble.
const RUNTIME_SYMBOLS: &[&str] = &[
    "p_alloc", "p_alloc_atomic", "p_gc_init", "p_gc_collect", "p_gc_report",
    "sb_float", "p_parse_number", "p_powf", "p_fmodf",
    "p_add", "p_sub", "p_mul", "p_div", "p_mod", "p_pow", "p_neg", "p_eq", "p_ne", "p_lt", "p_gt", "p_le", "p_ge", "p_in", "p_not_in",
    "p_index", "p_set_index", "p_add_to", "p_remove_from", "p_order",
    "bi_length", "bi_upper", "bi_lower", "bi_trim", "bi_peel", "bi_split", "bi_join", "bi_contains", "bi_replace", "bi_starts_with",
    "bi_ends_with", "bi_chars", "bi_index_of", "bi_slice", "bi_reverse", "p_text_upper", "p_text_lower", "p_text_chars",
    "bi_range", "bi_sort", "bi_copy", "bi_pop", "bi_pick", "bi_shuffle", "bi_sum", "bi_min", "bi_max",
    "bi_number", "bi_int", "bi_float", "bi_text", "bi_round", "bi_floor", "bi_ceil", "bi_abs", "bi_sqrt", "bi_random", "bi_time",
    "bi_type_of", "bi_potato", "bi_potato_fact", "bi_spud", "bi_ask", "bi_ask_num", "p_input", "p_sleep", "p_exit",
];

/// How to turn the `.s` file into a program. `{obj}`, `{out}` and `{src}` are filled in by callers.
pub const ASSEMBLE_ARGS: &[&str] = &["{src}", "-o", "{obj}"];
pub const LINK_ARGS: &[&str] = &["-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start", "{obj}", "-o", "{out}"];

/// The symbol a built-in is called by (aliases share one implementation).
fn builtin_symbol(name: &str) -> String {
    let canonical = match name {
        "len" => "length",
        "mash" => "join",
        other => other,
    };
    format!("bi_{}", canonical)
}

pub fn bake(prog: &Program, source_name: &str, source: Option<&str>) -> String {
    let mut g = Gen::new(prog, source);
    let stem = source_name.trim_end_matches(".ptl");
    let mut out = String::new();
    let _ = writeln!(out, "# Baked from {} by PotatoLang {} \"{}\". 🥔", source_name, crate::VERSION, crate::CODENAME);
    out.push_str("# x86-64 assembly for Linux (GNU as, Intel syntax). No libc, no runtime library: just syscalls.\n");
    let _ = writeln!(out, "# Build it:  as {stem}.s -o {stem}.o && ld -z noseparate-code --gc-sections -s -e _start {stem}.o -o {stem} && ./{stem}");
    let _ = writeln!(out, "# Or simply: potato bake {stem}.ptl --to exe\n");

    out.push_str(&runtime_source());

    out.push_str("\n# ======================================================================\n");
    out.push_str("#  Your program\n");
    out.push_str("# ======================================================================\n");
    g.program();
    out.push_str(&g.code);
    out.push_str(&g.data_section());
    out
}

/// The whole runtime as assembly text: every `rt_*.s` part, plus a stub for each runtime
/// function that is not written yet. A program (or a test harness) that defines
/// `potato_main` can be appended to it.
pub fn runtime_source() -> String {
    let mut runtime = String::new();
    for (name, text) in runtime_parts() {
        let _ = writeln!(runtime, "\n# ######################## {} ########################", name);
        runtime.push_str(&text);
        if !text.ends_with('\n') {
            runtime.push('\n');
        }
    }
    let missing: Vec<&str> = RUNTIME_SYMBOLS.iter().copied().filter(|s| !defines(&runtime, s)).collect();
    if !missing.is_empty() {
        runtime.push_str("\n# ---- stubs: parts of the runtime that are not cooked yet ----\n");
        for s in missing {
            let _ = writeln!(runtime, "    TEXTLIT p_stubtxt_{s}, \"The x86-64 baker can't cook '{s}' yet.\"");
            let _ = writeln!(runtime, "    .section .text.{s},\"ax\",@progbits\n{s}:\n    and rsp, -16\n    lea rdi, [rip + p_stubtxt_{s}]\n    xor esi, esi\n    call p_fail");
        }
    }
    runtime
}

/// A complete assembly file for a hand-written test harness: the runtime, the harness code
/// (which must define `potato_main`), and the data every program has (globals, pantry, case
/// tables when `with_case_tables`).
pub fn harness_source(harness_asm: &str, with_case_tables: bool) -> String {
    let prog = Program::default();
    let mut g = Gen::new(&prog, None);
    g.uses_case = with_case_tables;
    let mut out = runtime_source();
    out.push_str("\n# ---- test harness ----\n");
    out.push_str(harness_asm);
    out.push('\n');
    out.push_str(&g.data_section());
    out
}

/// The runtime parts. For hacking on the runtime, `POTATO_ASM_RUNTIME_DIR=<dir>` makes the
/// baker read the `rt_*.s` files from that folder instead of the copies built into `potato`.
fn runtime_parts() -> Vec<(&'static str, String)> {
    let dir = std::env::var("POTATO_ASM_RUNTIME_DIR").ok();
    RUNTIME
        .iter()
        .map(|(name, text)| {
            let from_dir = dir.as_ref().and_then(|d| std::fs::read_to_string(std::path::Path::new(d).join(name)).ok());
            (*name, from_dir.unwrap_or_else(|| text.to_string()))
        })
        .collect()
}

/// Does the runtime text define `sym` (a line that starts with `sym:`)?
fn defines(runtime: &str, sym: &str) -> bool {
    runtime.lines().any(|l| l.strip_prefix(sym).map(|rest| rest.starts_with(':')).unwrap_or(false))
}

/// A GNU `as` string literal body (for `.ascii "..."`): printable ASCII stays, the rest is octal.
fn ascii_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(b as char),
            _ => {
                let _ = write!(out, "\\{:03o}", b);
            }
        }
    }
    out
}

/// One line of source for a comment: trimmed and kept short.
fn comment_text(s: &str) -> String {
    let t = s.trim();
    let mut c: String = t.chars().take(90).collect();
    if t.chars().count() > 90 {
        c.push_str(" ...");
    }
    c
}

struct Loop {
    cont: String,
    brk: String,
}

struct Gen<'a> {
    prog: &'a Program,
    src_lines: Vec<&'a str>,
    code: String,
    /// The body of the function being generated (its prologue is written once we know the frame size).
    body: String,
    texts: HashMap<String, String>,
    text_data: String,
    next_label: usize,
    locals: Option<&'a [String]>,
    slot_of: HashMap<String, usize>,
    hidden_base: usize,
    hidden_used: usize,
    hidden_max: usize,
    loops: Vec<Loop>,
    ret_label: String,
    uses_case: bool,
    /// The source line of the statement being generated (restored after user calls).
    cur_line: usize,
}

impl<'a> Gen<'a> {
    fn new(prog: &'a Program, source: Option<&'a str>) -> Self {
        Gen {
            prog,
            src_lines: source.map(|s| s.lines().collect()).unwrap_or_default(),
            code: String::new(),
            body: String::new(),
            texts: HashMap::new(),
            text_data: String::new(),
            next_label: 0,
            locals: None,
            slot_of: HashMap::new(),
            hidden_base: 0,
            hidden_used: 0,
            hidden_max: 0,
            loops: Vec::new(),
            ret_label: String::new(),
            uses_case: false,
            cur_line: 0,
        }
    }

    fn label(&mut self, what: &str) -> String {
        self.next_label += 1;
        format!(".L{}{}", what, self.next_label)
    }

    /// Emit one instruction (indented) into the current function body.
    fn i(&mut self, s: &str) {
        self.body.push_str("    ");
        self.body.push_str(s);
        self.body.push('\n');
    }

    fn put_label(&mut self, l: &str) {
        self.body.push_str(l);
        self.body.push_str(":\n");
    }

    /// The label of a text object holding `s` (made once, shared).
    fn text(&mut self, s: &str) -> String {
        if let Some(l) = self.texts.get(s) {
            return l.clone();
        }
        let l = format!(".Ls{}", self.texts.len());
        let _ = writeln!(self.text_data, "    .balign 8\n{}:\n    .quad {}\n    .ascii \"{}\"", l, s.len(), ascii_escape(s));
        self.texts.insert(s.to_string(), l.clone());
        l
    }

    fn global_index(&self, name: &str) -> Option<usize> {
        self.prog.globals.iter().position(|n| n == name)
    }

    /// Memory operands for (tag, payload) of a variable, if it exists.
    fn var_mem(&self, name: &str, for_store: bool) -> Option<(String, String)> {
        let place = place_of(name, self.locals, self.prog);
        match place {
            Place::Local => {
                let s = self.slot_of[name];
                let off = 16 * (s + 1);
                Some((format!("QWORD PTR [rbp - {}]", off), format!("QWORD PTR [rbp - {}]", off - 8)))
            }
            Place::Global => {
                let i = self.global_index(name).unwrap();
                Some((format!("QWORD PTR [rip + p_globals + {}]", 16 * i), format!("QWORD PTR [rip + p_globals + {}]", 16 * i + 8)))
            }
            Place::Unknown if for_store => None,
            Place::Unknown => None,
        }
    }

    fn load_var(&mut self, name: &str) {
        match self.var_mem(name, false) {
            Some((t, p)) => {
                self.i(&format!("mov rax, {}", t));
                self.i(&format!("mov rdx, {}", p));
                // A variable whose `let`/`var` has not run yet holds TAG_UNSET (6).
                let ok = self.label("set");
                self.i("cmp rax, 6                   # no value yet?");
                self.i(&format!("jne {}", ok));
                if matches!(place_of(name, self.locals, self.prog), Place::Local) {
                    let l = self.text(name);
                    self.i(&format!("lea rdi, [rip + {}]", l));
                    self.i("call p_used_before");
                } else {
                    self.undef(name);
                }
                self.put_label(&ok);
            }
            None => self.undef(name),
        }
    }

    /// Stop with "There is no variable called 'x'.", with a "Did you mean" hint when a
    /// known name is close (worked out now, at bake time).
    fn undef(&mut self, name: &str) {
        let mut names: Vec<&str> = self.prog.globals.iter().map(|s| s.as_str()).collect();
        if let Some(l) = self.locals {
            names.extend(l.iter().map(|s| s.as_str()));
        }
        let l = self.text(name);
        match crate::error::suggest(name, names) {
            Some(s) => {
                let h = self.text(&format!("Did you mean '{}'?", s));
                self.i(&format!("lea rsi, [rip + {}]", h));
            }
            None => self.i("xor esi, esi"),
        }
        self.i(&format!("lea rdi, [rip + {}]", l));
        self.i("call p_undef");
    }

    /// Store (tag_reg, payload_reg) into a variable.
    fn store_var(&mut self, name: &str, tag: &str, payload: &str) {
        match self.var_mem(name, true) {
            Some((t, p)) => {
                self.i(&format!("mov {}, {}", t, tag));
                self.i(&format!("mov {}, {}", p, payload));
            }
            None => self.undef(name),
        }
    }

    /// Make `line` the current source line: `p_line` for the errors that follow, and `cur_line`
    /// for the restore after a user call. Used where an expression sits on a line of its own
    /// (an `elif` condition) or is checked again later (a `while` condition).
    fn at_line(&mut self, line: usize) {
        self.cur_line = line;
        self.i(&format!("mov QWORD PTR [rip + p_line], {}", line));
    }

    fn push_value(&mut self) {
        self.i("push rdx");
        self.i("push rax");
    }

    /// Move the value in (rax, rdx) into the second argument pair (rdx, rcx).
    fn value_to_second(&mut self) {
        self.i("mov rcx, rdx");
        self.i("mov rdx, rax");
    }

    fn pop_first(&mut self) {
        self.i("pop rdi");
        self.i("pop rsi");
    }

    fn hidden_slot(&mut self, n: usize) -> usize {
        let s = self.hidden_base + self.hidden_used;
        self.hidden_used += n;
        self.hidden_max = self.hidden_max.max(self.hidden_used);
        s
    }

    fn slot_q(slot: usize, qword: usize) -> String {
        format!("QWORD PTR [rbp - {}]", 16 * (slot + 1) - 8 * qword)
    }

    // ------------------------------------------------------------------------------
    // Program and functions
    // ------------------------------------------------------------------------------

    fn program(&mut self) {
        let prog = self.prog;
        for (k, f) in prog.funcs.iter().enumerate() {
            self.function(k, f);
        }
        // The top level.
        self.locals = None;
        self.slot_of.clear();
        self.hidden_base = 0;
        self.hidden_used = 0;
        self.hidden_max = 0;
        self.body.clear();
        self.block(&prog.stmts);
        let frame = 16 * self.hidden_max;
        let _ = writeln!(self.code, "\n# The top level of the program.\n    .section .text.potato_main,\"ax\",@progbits\n    .globl potato_main\npotato_main:");
        self.code.push_str("    push rbp\n    mov rbp, rsp\n");
        if frame > 0 {
            let _ = writeln!(self.code, "    sub rsp, {}                  # room for loop counters", frame);
        }
        let body = std::mem::take(&mut self.body);
        self.code.push_str(&body);
        self.code.push_str("    leave\n    ret\n");
    }

    fn function(&mut self, k: usize, f: &'a FuncDef) {
        self.locals = Some(&f.locals);
        self.slot_of = f.locals.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
        self.hidden_base = f.locals.len();
        self.hidden_used = 0;
        self.hidden_max = 0;
        self.body.clear();
        self.ret_label = format!(".Lret{}", k);
        self.block(&f.body);
        let frame = 16 * (f.locals.len() + self.hidden_max);
        let name_text = self.text(&f.name);
        let sig = if f.params.is_empty() { String::new() } else { format!("({})", f.params.join(", ")) };
        let _ = writeln!(self.code, "\n# func {}{}   (line {})", f.name, sig, f.line);
        let _ = writeln!(self.code, "    .section .text.pf_{k},\"ax\",@progbits\npf_{k}:");
        self.code.push_str("    push rbp\n    mov rbp, rsp\n");
        if frame > 0 {
            let _ = writeln!(self.code, "    sub rsp, {}", frame);
        }
        if !f.locals.is_empty() {
            self.code.push_str("    mov eax, 6                   # every local starts with no value (TAG_UNSET)\n");
            for (i, n) in f.locals.iter().enumerate() {
                let _ = writeln!(self.code, "    mov QWORD PTR [rbp - {}], rax   # {}", 16 * (i + 1), n);
            }
        }
        for (i, p) in f.params.iter().enumerate() {
            let s = self.slot_of[p];
            let _ = writeln!(self.code, "    mov rax, QWORD PTR [rdi + {}]   # parameter {}", 16 * i, p);
            let _ = writeln!(self.code, "    mov QWORD PTR [rbp - {}], rax", 16 * (s + 1));
            let _ = writeln!(self.code, "    mov rax, QWORD PTR [rdi + {}]", 16 * i + 8);
            let _ = writeln!(self.code, "    mov QWORD PTR [rbp - {}], rax", 16 * (s + 1) - 8);
        }
        let _ = writeln!(
            self.code,
            "    mov rax, QWORD PTR [rip + p_depth]   # one call deeper (max 3000)\n    inc rax\n    mov QWORD PTR [rip + p_depth], rax\n    cmp rax, 3000\n    jle .Ldeep{k}\n    lea rdi, [rip + {}]\n    call p_enter                 # too deep: p_enter explains\n.Ldeep{k}:",
            name_text
        );
        let body = std::mem::take(&mut self.body);
        self.code.push_str(&body);
        let _ = writeln!(self.code, "    xor eax, eax                 # no `ret`: the answer is nothing\n    xor edx, edx\n{}:\n    dec QWORD PTR [rip + p_depth]\n    leave\n    ret", self.ret_label);
    }

    // ------------------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------------------

    fn block(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        let src = self.src_lines.get(s.line.wrapping_sub(1)).map(|l| comment_text(l)).unwrap_or_default();
        let _ = writeln!(self.body, "    # line {}: {}", s.line, src);
        self.cur_line = s.line;
        self.i(&format!("mov QWORD PTR [rip + p_line], {}", s.line));
        match &s.kind {
            StmtKind::Print { args, style } => {
                let st = match style {
                    PrintStyle::Normal => 0,
                    PrintStyle::NoNewline => 3,
                };
                self.args_array(args);
                self.i("mov rdi, rsp");
                self.i(&format!("mov esi, {}", args.len()));
                self.i(&format!("mov edx, {}", st));
                self.i("call p_print");
                self.drop_array(args.len());
            }
            StmtKind::NewVar { name, value, .. } => {
                self.expr(value);
                self.store_var(name, "rax", "rdx");
            }
            StmtKind::Assign { target, value } => {
                self.expr(value);
                self.push_value();
                self.store_target(target);
            }
            StmtKind::Compound { target, op, value } => {
                let f = match op {
                    CompoundOp::AddTo => "p_add_to",
                    CompoundOp::Sub => "p_sub",
                    CompoundOp::Mul => "p_mul",
                    CompoundOp::Div => "p_div",
                };
                self.target_get(target);
                self.push_value();
                self.expr(value);
                self.value_to_second();
                self.pop_first();
                self.i(&format!("call {}", f));
                self.push_value();
                self.store_target(target);
            }
            StmtKind::Remove { value, target } => {
                self.target_get(target);
                self.push_value();
                self.expr(value);
                self.value_to_second();
                self.pop_first();
                self.i("call p_remove_from");
            }
            StmtKind::If { branches, otherwise } => {
                let end = self.label("endif");
                for (c, b) in branches {
                    let next = self.label("else");
                    // An `elif` condition is written on a line of its own.
                    self.at_line(c.line);
                    self.cond(c);
                    self.i(&format!("jz {}", next));
                    self.block(b);
                    self.i(&format!("jmp {}", end));
                    self.put_label(&next);
                }
                if let Some(b) = otherwise {
                    self.block(b);
                }
                self.put_label(&end);
            }
            StmtKind::While { cond, body } => {
                let top = self.label("while");
                let end = self.label("wend");
                self.put_label(&top);
                // The condition is checked again after every pass, and a problem there is
                // reported on the `while` line, not on the last line of the body.
                self.at_line(s.line);
                self.cond(cond);
                self.i(&format!("jz {}", end));
                self.loop_body(body, &top, &end);
                self.i(&format!("jmp {}", top));
                self.put_label(&end);
            }
            StmtKind::Repeat { times, body } => {
                let slot = self.hidden_slot(1);
                let r = Self::slot_q(slot, 0);
                let top = self.label("repeat");
                let cont = self.label("rnext");
                let end = self.label("rend");
                self.expr(times);
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("call p_repeat_count");
                self.i(&format!("mov {}, rax", r));
                self.put_label(&top);
                self.i(&format!("cmp {}, 0", r));
                self.i(&format!("jle {}", end));
                self.loop_body(body, &cont, &end);
                self.put_label(&cont);
                self.i(&format!("dec {}", r));
                self.i(&format!("jmp {}", top));
                self.put_label(&end);
                self.hidden_used -= 1;
            }
            StmtKind::Count { var, from, to, body } => {
                // for var in from..to: from, from+1, ..., to-1 (nothing when from >= to).
                let slot = self.hidden_slot(1);
                let (c, b) = (Self::slot_q(slot, 0), Self::slot_q(slot, 1));
                let top = self.label("count");
                let cont = self.label("cnext");
                let end = self.label("cend");
                self.expr(from);
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("call p_want_count_int");
                self.i(&format!("mov {}, rax", c));
                self.expr(to);
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("call p_want_count_int");
                self.i(&format!("mov {}, rax", b));
                self.put_label(&top);
                self.i(&format!("mov rax, {}", c));
                self.i(&format!("cmp rax, {}", b));
                self.i(&format!("jge {}", end));
                self.i("mov ecx, 1");
                self.store_var(var, "rcx", "rax");
                self.loop_body(body, &cont, &end);
                self.put_label(&cont);
                self.i(&format!("inc {}", c));
                self.i(&format!("jmp {}", top));
                self.put_label(&end);
                self.hidden_used -= 1;
            }
            StmtKind::ForEach { var, iter, body } => {
                let slot = self.hidden_slot(1);
                let (l, idx) = (Self::slot_q(slot, 0), Self::slot_q(slot, 1));
                let top = self.label("each");
                let end = self.label("eend");
                self.expr(iter);
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("call p_items                 # a fresh list to walk");
                self.i(&format!("mov {}, rax", l));
                self.i(&format!("mov {}, 0", idx));
                self.put_label(&top);
                self.i(&format!("mov rax, {}", l));
                self.i(&format!("mov rcx, {}", idx));
                self.i("cmp rcx, QWORD PTR [rax]");
                self.i(&format!("jae {}", end));
                self.i("mov rax, QWORD PTR [rax + 16]");
                self.i("shl rcx, 4");
                self.i("mov r8, QWORD PTR [rax + rcx]");
                self.i("mov r9, QWORD PTR [rax + rcx + 8]");
                self.i(&format!("inc {}", idx));
                self.store_var(var, "r8", "r9");
                self.loop_body(body, &top, &end);
                self.i(&format!("jmp {}", top));
                self.put_label(&end);
                self.hidden_used -= 1;
            }
            StmtKind::Break => {
                let l = self.loops.last().map(|l| l.brk.clone()).expect("break outside a loop");
                self.i(&format!("jmp {}", l));
            }
            StmtKind::Continue => {
                let l = self.loops.last().map(|l| l.cont.clone()).expect("continue outside a loop");
                self.i(&format!("jmp {}", l));
            }
            StmtKind::Return(e) => {
                match e {
                    Some(e) => self.expr(e),
                    None => {
                        self.i("xor eax, eax");
                        self.i("xor edx, edx");
                    }
                }
                let l = self.ret_label.clone();
                self.i(&format!("jmp {}", l));
            }
            StmtKind::Call(e) => self.expr(e),
            StmtKind::Assert { cond, src } => {
                let ok = self.label("assert");
                self.cond(cond);
                self.i(&format!("jnz {}", ok));
                let msg = self.text(&format!("This assert failed: {}", src));
                self.i(&format!("lea rdi, [rip + {}]", msg));
                self.i("xor esi, esi");
                self.i("call p_fail");
                self.put_label(&ok);
            }
            StmtKind::Sleep { amount } => {
                self.expr(amount);
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("mov edx, 1");
                self.i("call p_sleep");
            }
            StmtKind::ClearScreen => {
                self.i("lea rdi, [rip + p_txt_clear]");
                self.i("call p_write_text");
            }
            StmtKind::DrawPotato => {
                self.i("lea rdi, [rip + p_spud_art]");
                self.i("call p_write_text");
            }
            StmtKind::Exit(e) => {
                match e {
                    Some(e) => self.expr(e),
                    None => {
                        self.i("mov eax, 1");
                        self.i("xor edx, edx");
                    }
                }
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("call p_exit");
            }
        }
    }

    fn loop_body(&mut self, body: &[Stmt], cont: &str, brk: &str) {
        self.loops.push(Loop { cont: cont.to_string(), brk: brk.to_string() });
        self.block(body);
        self.loops.pop();
    }

    /// Evaluate a condition and leave ZF set when it is false.
    fn cond(&mut self, c: &Expr) {
        self.expr(c);
        let ok = self.label("truth");
        self.i("cmp rax, 4                   # a truth?");
        self.i(&format!("je {}", ok));
        self.i("mov rdi, rax                 # no: p_truth explains the problem");
        self.i("mov rsi, rdx");
        self.i("call p_truth");
        self.put_label(&ok);
        self.i("test edx, edx");
    }

    /// Evaluate n expressions into a fresh 16 × n array at [rsp].
    fn args_array(&mut self, args: &[Expr]) {
        if args.is_empty() {
            return;
        }
        self.i(&format!("sub rsp, {}", 16 * args.len()));
        for (k, a) in args.iter().enumerate() {
            self.expr(a);
            if k == 0 {
                self.i("mov QWORD PTR [rsp], rax");
                self.i("mov QWORD PTR [rsp + 8], rdx");
            } else {
                self.i(&format!("mov QWORD PTR [rsp + {}], rax", 16 * k));
                self.i(&format!("mov QWORD PTR [rsp + {}], rdx", 16 * k + 8));
            }
        }
    }

    fn drop_array(&mut self, n: usize) {
        if n > 0 {
            self.i(&format!("add rsp, {}", 16 * n));
        }
    }

    /// Current value of `x` or `x[i][j]` into (rax, rdx).
    fn target_get(&mut self, t: &Target) {
        self.load_var(&t.name);
        for idx in &t.indexes {
            self.push_value();
            self.expr(idx);
            self.value_to_second();
            self.pop_first();
            self.i("call p_index");
        }
    }

    /// Store the value on top of the stack into a target (and pop it).
    fn store_target(&mut self, t: &Target) {
        if t.indexes.is_empty() {
            // `x = 5` changes a variable: a global must already exist (locals are fine).
            if let (Place::Global, Some((tag, _))) = (place_of(&t.name, self.locals, self.prog), self.var_mem(&t.name, true)) {
                let ok = self.label("exists");
                self.i(&format!("cmp {}, 6", tag));
                self.i(&format!("jne {}", ok));
                let l = self.text(&t.name);
                self.i(&format!("lea rdi, [rip + {}]", l));
                self.i("call p_no_var_to_change");
                self.put_label(&ok);
            }
            self.i("pop rax");
            self.i("pop rdx");
            self.store_var(&t.name, "rax", "rdx");
            return;
        }
        self.load_var(&t.name);
        for idx in &t.indexes[..t.indexes.len() - 1] {
            self.push_value();
            self.expr(idx);
            self.value_to_second();
            self.pop_first();
            self.i("call p_index");
        }
        self.push_value();
        self.expr(t.indexes.last().unwrap());
        self.value_to_second();
        self.pop_first();
        self.i("pop r8");
        self.i("pop r9");
        self.i("call p_set_index");
    }

    // ------------------------------------------------------------------------------
    // Expressions: the value ends up in (rax, rdx)
    // ------------------------------------------------------------------------------

    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Int(n) => {
                self.i("mov eax, 1");
                if *n >= 0 && *n <= u32::MAX as i64 {
                    self.i(&format!("mov edx, {}", n));
                } else if *n >= i32::MIN as i64 && *n <= i32::MAX as i64 {
                    self.i(&format!("mov rdx, {}", n));
                } else {
                    self.i(&format!("movabs rdx, {}", n));
                }
            }
            ExprKind::Float(f) => {
                self.i("mov eax, 2");
                self.i(&format!("movabs rdx, {:#018x}   # {:?}", f.to_bits(), f));
            }
            ExprKind::Text(s) => {
                let l = self.text(s);
                self.i("mov eax, 3");
                self.i(&format!("lea rdx, [rip + {}]", l));
            }
            ExprKind::Bool(b) => {
                self.i("mov eax, 4");
                self.i(&format!("mov edx, {}", *b as u8));
            }
            ExprKind::Nothing => {
                self.i("xor eax, eax");
                self.i("xor edx, edx");
            }
            ExprKind::List(items) => {
                self.args_array(items);
                self.i("mov rdi, rsp");
                self.i(&format!("mov esi, {}", items.len()));
                self.i("call p_list_from");
                self.drop_array(items.len());
            }
            ExprKind::Var(n) => self.load_var(n),
            ExprKind::Interp(parts) => {
                self.args_array(parts);
                self.i("mov rdi, rsp");
                self.i(&format!("mov esi, {}", parts.len()));
                self.i("call p_cat");
                self.drop_array(parts.len());
            }
            ExprKind::Neg(x) => {
                self.expr(x);
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("call p_neg");
            }
            ExprKind::Not(x) => {
                self.expr(x);
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("call p_not");
            }
            ExprKind::And(a, b) | ExprKind::Or(a, b) => {
                // Short-circuit: `and` stops at the first false, `or` at the first true.
                let is_and = matches!(e.kind, ExprKind::And(..));
                let short = self.label(if is_and { "andno" } else { "oryes" });
                let done = self.label("logic");
                let jump = if is_and { "jz" } else { "jnz" };
                self.cond(a);
                self.i(&format!("{} {}", jump, short));
                self.cond(b);
                self.i(&format!("{} {}", jump, short));
                self.i(&format!("mov edx, {}", is_and as u8));
                self.i(&format!("jmp {}", done));
                self.put_label(&short);
                self.i(&format!("mov edx, {}", !is_and as u8));
                self.put_label(&done);
                self.i("mov eax, 4");
            }
            ExprKind::Binary(op, a, b) => {
                let f = match op {
                    BinOp::Add => "p_add",
                    BinOp::Sub => "p_sub",
                    BinOp::Mul => "p_mul",
                    BinOp::Div => "p_div",
                    BinOp::Mod => "p_mod",
                    BinOp::Pow => "p_pow",
                    BinOp::Eq => "p_eq",
                    BinOp::Ne => "p_ne",
                    BinOp::Lt => "p_lt",
                    BinOp::Gt => "p_gt",
                    BinOp::Le => "p_le",
                    BinOp::Ge => "p_ge",
                    BinOp::In => "p_in",
                    BinOp::NotIn => "p_not_in",
                };
                // Whole numbers get an inline fast path; everything else (and overflow) goes
                // to the runtime, which also explains any problem.
                let fast = match op {
                    BinOp::Add => Some(("add", None)),
                    BinOp::Sub => Some(("sub", None)),
                    BinOp::Mul => Some(("imul", None)),
                    BinOp::Lt => Some(("", Some("setl"))),
                    BinOp::Gt => Some(("", Some("setg"))),
                    BinOp::Le => Some(("", Some("setle"))),
                    BinOp::Ge => Some(("", Some("setge"))),
                    BinOp::Eq => Some(("", Some("sete"))),
                    BinOp::Ne => Some(("", Some("setne"))),
                    _ => None,
                };
                let small_literal = match &b.kind {
                    ExprKind::Int(n) if *n >= i32::MIN as i64 && *n <= i32::MAX as i64 => Some(*n),
                    _ => None,
                };
                match (fast, small_literal) {
                    (Some((arith, set)), Some(k)) => {
                        // `x + 1`, `n < 2`: no need to evaluate the literal into registers first.
                        let slow = self.label("slow");
                        let done = self.label("done");
                        self.expr(a);
                        self.i("cmp rax, 1                   # an int?");
                        self.i(&format!("jne {}", slow));
                        match set {
                            None => {
                                self.i("mov rcx, rdx");
                                let instr = if arith == "imul" { format!("imul rcx, rcx, {}", k) } else { format!("{} rcx, {}", arith, k) };
                                self.i(&instr);
                                self.i(&format!("jo {}", slow));
                                self.i("mov rdx, rcx");
                            }
                            Some(setcc) => {
                                self.i("xor ecx, ecx");
                                self.i(&format!("cmp rdx, {}", k));
                                self.i(&format!("{} cl", setcc));
                                self.i("mov edx, ecx");
                                self.i("mov eax, 4");
                            }
                        }
                        self.i(&format!("jmp {}", done));
                        self.put_label(&slow);
                        self.i("mov rdi, rax");
                        self.i("mov rsi, rdx");
                        self.i("mov edx, 1");
                        self.i(&format!("mov rcx, {}", k));
                        self.i(&format!("call {}", f));
                        self.put_label(&done);
                    }
                    (Some((arith, set)), None) => {
                        let slow = self.label("slow");
                        let done = self.label("done");
                        self.expr(a);
                        self.push_value();
                        self.expr(b);
                        self.value_to_second();
                        self.pop_first();
                        self.i("cmp rdi, 1                   # two ints?");
                        self.i(&format!("jne {}", slow));
                        self.i("cmp rdx, 1");
                        self.i(&format!("jne {}", slow));
                        match set {
                            None => {
                                self.i("mov rax, rsi");
                                self.i(&format!("{} rax, rcx", arith));
                                self.i(&format!("jo {}", slow));
                                self.i("mov rdx, rax");
                                self.i("mov eax, 1");
                            }
                            Some(setcc) => {
                                self.i("xor eax, eax");
                                self.i("cmp rsi, rcx");
                                self.i(&format!("{} al", setcc));
                                self.i("mov edx, eax");
                                self.i("mov eax, 4");
                            }
                        }
                        self.i(&format!("jmp {}", done));
                        self.put_label(&slow);
                        self.i(&format!("call {}", f));
                        self.put_label(&done);
                    }
                    _ => {
                        self.expr(a);
                        self.push_value();
                        self.expr(b);
                        self.value_to_second();
                        self.pop_first();
                        self.i(&format!("call {}", f));
                    }
                }
            }
            ExprKind::Index(x, i) => {
                self.expr(x);
                self.push_value();
                self.expr(i);
                self.value_to_second();
                self.pop_first();
                self.i("call p_index");
            }
            ExprKind::Call(name, args) => {
                if let Some(k) = self.prog.funcs.iter().position(|f| &f.name == name) {
                    self.args_array(args);
                    self.i("mov rdi, rsp");
                    self.i(&format!("call pf_{}                    # {}()", k, name));
                    self.drop_array(args.len());
                    // Back in this statement: problems from here on belong to its line.
                    self.i(&format!("mov QWORD PTR [rip + p_line], {}", self.cur_line));
                } else {
                    if matches!(name.as_str(), "upper" | "lower") {
                        self.uses_case = true;
                    }
                    let name_text = self.text(name);
                    self.args_array(args);
                    self.i("mov rdi, rsp");
                    self.i(&format!("mov esi, {}", args.len()));
                    self.i(&format!("lea rdx, [rip + {}]", name_text));
                    self.i(&format!("call {}", builtin_symbol(name)));
                    self.drop_array(args.len());
                }
            }
        }
    }

    // ------------------------------------------------------------------------------
    // Data
    // ------------------------------------------------------------------------------

    fn data_section(&mut self) -> String {
        let mut d = String::new();
        d.push_str("\n# ---- the potato pantry: globals, texts, facts ----\n");
        let _ = writeln!(d, "    .section .data.p_globals,\"aw\",@progbits\n    .balign 16\np_globals:                          # 16 bytes per global; they start with no value (tag 6)");
        for (i, g) in self.prog.globals.iter().enumerate() {
            let _ = writeln!(d, "    .quad 6, 0                      # p_globals + {}: {}", 16 * i, g);
        }
        if self.prog.globals.is_empty() {
            d.push_str("    .quad 6, 0\n");
        }

        // Facts, varieties and Spud (always there: the runtime refers to them).
        let spud = facts::SPUD.trim_start_matches('\n');
        let varieties: Vec<String> = facts::VARIETIES.iter().map(|v| self.text(v)).collect();
        let fact_ls: Vec<String> = facts::FACTS.iter().map(|v| self.text(v)).collect();
        let _ = writeln!(d, "    .section .rodata.p_pantry,\"a\",@progbits\n    .balign 8");
        let _ = writeln!(d, "p_spud_art:                         # draw potato\n    .quad {}\n    .ascii \"{}\"\n    .balign 8", spud.len(), ascii_escape(spud));
        let _ = writeln!(d, "p_varieties:\n    .quad {}", varieties.len());
        for l in &varieties {
            let _ = writeln!(d, "    .quad {}", l);
        }
        let _ = writeln!(d, "p_facts:\n    .quad {}", fact_ls.len());
        for l in &fact_ls {
            let _ = writeln!(d, "    .quad {}", l);
        }

        // Case tables (only when the program changes case).
        let (up, up_multi) = if self.uses_case { case_table(true) } else { (Vec::new(), Vec::new()) };
        let (low, low_multi) = if self.uses_case { case_table(false) } else { (Vec::new(), Vec::new()) };
        let up_multi_l: Vec<String> = up_multi.iter().map(|s| self.text(s)).collect();
        let low_multi_l: Vec<String> = low_multi.iter().map(|s| self.text(s)).collect();
        for (name, table, multi) in [("upper", &up, &up_multi_l), ("lower", &low, &low_multi_l)] {
            let _ = writeln!(d, "    .balign 8\np_{}_table:{}\n    .quad {}", name, if table.is_empty() { "                # (empty: this program never changes case)" } else { "" }, table.len());
            for chunk in table.chunks(6) {
                let items: Vec<String> = chunk.iter().map(|(a, b)| format!("{:#x}, {:#x}", a, b)).collect();
                let _ = writeln!(d, "    .long {}", items.join(", "));
            }
            let _ = writeln!(d, "    .balign 8\np_{}_multi:\n    .quad {}", name, multi.len());
            for l in multi {
                let _ = writeln!(d, "    .quad {}", l);
            }
        }

        let _ = writeln!(d, "\n# ---- texts ----\n    .section .rodata.p_texts,\"a\",@progbits");
        d.push_str(&self.text_data);
        d
    }
}

/// (code point, mapping) pairs for `to_uppercase` / `to_lowercase`, plus the multi-character results.
fn case_table(upper: bool) -> (Vec<(u32, u32)>, Vec<String>) {
    let mut table = Vec::new();
    let mut multi = Vec::new();
    for cp in 0u32..=0x10FFFF {
        let c = match char::from_u32(cp) {
            Some(c) => c,
            None => continue,
        };
        let mapped: String = if upper { c.to_uppercase().collect() } else { c.to_lowercase().collect() };
        let mut it = mapped.chars();
        let first = it.next();
        if it.next().is_none() {
            if first == Some(c) {
                continue;
            }
            table.push((cp, first.unwrap() as u32));
        } else {
            table.push((cp, 0x110000 + multi.len() as u32));
            multi.push(mapped);
        }
    }
    (table, multi)
}
