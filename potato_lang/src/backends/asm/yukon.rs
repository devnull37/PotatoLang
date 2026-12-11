//! Yukon native emitter. The legacy emitter remains available for the 1.x corpus.
use crate::{error::Diag, yukon::ast::*};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::Path,
    process::Command,
};

pub fn bake_source(source: &str, file: &str) -> Result<String, Diag> {
    let checked = crate::yukon::check_typed_program(source, file);
    if let Some(d) = checked.diags.into_iter().find(|d| d.is_error()) {
        return Err(d);
    }
    bake_yukon(&checked.hir.program, file, source)
}

pub fn bake_yukon(program: &Program, file: &str, source: &str) -> Result<String, Diag> {
    let mut g = Gen::new(program, file, source);
    g.program()?;
    // Runtime names remain private to each baked assembly unit. Redirect only Yukon output
    // and faults; existing legacy APIs and their independently tested implementations stay intact.
    let mut rt = super::runtime_source()
        .replace("p_fail:\n", "p_legacy_fail:\n")
        .replace("sb_value:\n", "sb_legacy_value:\n")
        .replace("sb_repr:\n", "sb_legacy_repr:\n")
        .replace("p_order:\n", "p_legacy_order:\n")
        .replace("ops_resolve_index:\n", "p_legacy_resolve_index:\n")
        .replace("p_gc_collect:\n", "p_legacy_gc_collect:\n")
        .replace("p_gc_report:\n", "p_legacy_gc_report:\n")
        .replace("p_list_new:\n", "p_legacy_list_new:\n")
        .replace("p_list_push:\n", "p_legacy_list_push:\n")
        .replace("p_list_from:\n", "p_legacy_list_from:\n")
        .replace(
            "    TEXTLIT p_txt_true, \"true\"",
            "    TEXTLIT p_txt_true, \"True\"",
        )
        .replace(
            "    TEXTLIT p_txt_false, \"false\"",
            "    TEXTLIT p_txt_false, \"False\"",
        )
        .replace(
            "    TEXTLIT p_txt_nothing, \"nothing\"",
            "    TEXTLIT p_txt_nothing, \"None\"",
        );
    // Preserve shortest digits, adding Python's leading zero for single-digit exponents.
    rt = rt.replace("3:  call sb_byte\n    mov rdi, rbx\n    mov rsi, r13\n    call sb_int", "3:  call sb_byte\n    cmp r13, 10\n    jae .Ly_exponent_two\n    mov rdi, rbx\n    mov esi, '0'\n    call sb_byte\n.Ly_exponent_two:\n    mov rdi, rbx\n    mov rsi, r13\n    call sb_int");
    rt.push_str(include_str!("rt_yukon.s"));
    Ok(format!(
        "# Yukon native assembly, from {file}\n{rt}\n{}\n{}",
        g.code, g.data
    ))
}

/// Owned CLI adapter; the main CLI calls this before its legacy bake parser.
pub fn dispatch(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("bake") {
        return None;
    }
    let target = args
        .windows(2)
        .find(|w| w[0] == "--to")
        .map(|w| w[1].as_str());
    if !matches!(target, Some("asm" | "exe")) {
        return None;
    }
    let mut file = None;
    let mut output = None;
    let mut run = false;
    let mut stdout = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--to" => {
                i += 1;
            }
            "-o" | "--out" => {
                i += 1;
                output = args.get(i).cloned();
            }
            "--run" => run = true,
            "--stdout" => stdout = true,
            "--no-color" | "--keep" => {}
            s if !s.starts_with('-') && file.is_none() => file = Some(s.to_string()),
            _ => {
                eprintln!("bake: unknown or incomplete option {}", args[i]);
                return Some(2);
            }
        }
        i += 1;
    }
    let Some(file) = file else {
        eprintln!("bake needs a file");
        return Some(2);
    };
    let result = (|| -> Result<i32, Diag> {
        let source =
            std::fs::read_to_string(&file).map_err(|e| Diag::new("R218", e.to_string()))?;
        let code = bake_source(&source, &file)?;
        if stdout {
            print!("{code}");
            return Ok(0);
        }
        let native = target == Some("exe");
        let out = output
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(&file).with_extension(if native { "" } else { "s" }));
        let asm = if native {
            out.with_extension("s")
        } else {
            out.clone()
        };
        std::fs::write(&asm, code).map_err(|e| Diag::new("R218", e.to_string()))?;
        if native || run {
            let obj = asm.with_extension("o");
            let bin = if native { out } else { asm.with_extension("") };
            for (tool, params) in [
                (
                    "as",
                    vec![
                        asm.as_os_str().to_owned(),
                        "-o".into(),
                        obj.as_os_str().to_owned(),
                    ],
                ),
                (
                    "ld",
                    vec![
                        "-z".into(),
                        "noseparate-code".into(),
                        "--gc-sections".into(),
                        "-s".into(),
                        "-e".into(),
                        "_start".into(),
                        obj.as_os_str().to_owned(),
                        "-o".into(),
                        bin.as_os_str().to_owned(),
                    ],
                ),
            ] {
                let o = Command::new(tool)
                    .args(params)
                    .output()
                    .map_err(|e| Diag::new("I799", e.to_string()))?;
                if !o.status.success() {
                    return Err(Diag::new(
                        "I799",
                        String::from_utf8_lossy(&o.stderr).into_owned(),
                    ));
                }
            }
            let _ = std::fs::remove_file(obj);
            if run {
                let path =
                    std::fs::canonicalize(bin).map_err(|e| Diag::new("R218", e.to_string()))?;
                let status = Command::new(path)
                    .status()
                    .map_err(|e| Diag::new("R218", e.to_string()))?;
                return Ok(status.code().unwrap_or(1));
            }
        }
        Ok(0)
    })();
    Some(match result {
        Ok(code) => code,
        Err(d) => {
            eprintln!("{}", d.to_json());
            if d.code == "I799" {
                70
            } else {
                1
            }
        }
    })
}

struct Gen<'a> {
    program: &'a Program,
    file: &'a str,
    source: &'a str,
    code: String,
    data: String,
    body: String,
    texts: BTreeMap<String, String>,
    globals: BTreeMap<String, usize>,
    locals: BTreeMap<String, usize>,
    funcs: BTreeMap<String, (usize, Vec<Param>, Block)>,
    records: BTreeMap<String, Vec<Param>>,
    slots: usize,
    labels: usize,
    ret: String,
    loops: Vec<(String, String)>,
    line: u32,
    sym: String,
    lambdas: Vec<(String, Vec<LambdaParam>, Expr, Vec<String>)>,
}
impl<'a> Gen<'a> {
    fn new(program: &'a Program, file: &'a str, source: &'a str) -> Self {
        let mut globals = BTreeSet::new();
        collect(&program.body, &mut globals);
        let mut funcs = BTreeMap::new();
        let mut records = BTreeMap::new();
        for s in &program.body {
            match &s.kind {
                StmtKind::Fn {
                    name, params, body, ..
                } => {
                    let id = funcs.len();
                    funcs.insert(name.clone(), (id, params.clone(), body.clone()));
                }
                StmtKind::Record { name, fields, .. } => {
                    records.insert(name.clone(), fields.clone());
                }
                _ => {}
            }
        }
        Self {
            program,
            file,
            source,
            code: String::new(),
            data: String::new(),
            body: String::new(),
            texts: BTreeMap::new(),
            globals: globals
                .into_iter()
                .enumerate()
                .map(|(i, n)| (n, i))
                .collect(),
            locals: BTreeMap::new(),
            funcs,
            records,
            slots: 0,
            labels: 0,
            ret: String::new(),
            loops: vec![],
            line: 1,
            sym: "<module>".into(),
            lambdas: vec![],
        }
    }
    fn i(&mut self, s: impl AsRef<str>) {
        let _ = writeln!(self.body, "    {}", s.as_ref());
    }
    fn label(&mut self, p: &str) -> String {
        self.labels += 1;
        format!(".Ly_{p}_{}", self.labels)
    }
    fn put(&mut self, s: &str) {
        let _ = writeln!(self.body, "{s}:");
    }
    fn text(&mut self, s: &str) -> String {
        if let Some(n) = self.texts.get(s) {
            return n.clone();
        }
        let n = format!(".Lyt{}", self.texts.len());
        let _ = writeln!(
            self.data,
            ".section .rodata.y_text,\"a\",@progbits\n.balign 8\n{n}:\n.quad {}\n.ascii \"{}\"",
            s.len(),
            super::ascii_escape(s)
        );
        self.texts.insert(s.into(), n.clone());
        n
    }
    fn q(slot: usize, word: usize) -> String {
        format!("QWORD PTR [rbp - {}]", 16 * (slot + 1) - 8 * word)
    }
    fn temp(&mut self) -> usize {
        let n = self.slots;
        self.slots += 1;
        n
    }
    fn save(&mut self, n: usize) {
        self.i(format!("mov {}, rax", Self::q(n, 0)));
        self.i(format!("mov {}, rdx", Self::q(n, 1)));
    }
    fn get(&mut self, n: usize) {
        self.i(format!("mov rax, {}", Self::q(n, 0)));
        self.i(format!("mov rdx, {}", Self::q(n, 1)));
    }
    fn push(&mut self) {
        self.i("push rdx");
        self.i("push rax");
    }
    fn pair(&mut self) {
        self.i("mov rcx, rdx");
        self.i("mov rdx, rax");
        self.i("pop rdi");
        self.i("pop rsi");
    }
    fn unary(&mut self, f: &str) {
        self.i("mov rdi, rax");
        self.i("mov rsi, rdx");
        self.i(format!("call {f}"));
    }
    fn mem(&self, n: &str, w: usize) -> Option<String> {
        self.locals.get(n).map(|s| Self::q(*s, w)).or_else(|| {
            self.globals
                .get(n)
                .map(|s| format!("QWORD PTR [rip + p_globals + {}]", 16 * s + 8 * w))
        })
    }
    fn load(&mut self, n: &str, p: Pos) -> Result<(), Diag> {
        if let Some(t) = self.mem(n, 0) {
            self.i(format!("mov rax, {t}"));
            self.i(format!("mov rdx, {}", self.mem(n, 1).unwrap()));
            Ok(())
        } else if n == "inf" {
            self.i("mov eax, 2");
            self.i("movabs rdx, 0x7ff0000000000000");
            Ok(())
        } else {
            Err(self.unsupported(&format!("value {n}"), p))
        }
    }
    fn store(&mut self, n: &str, p: Pos) -> Result<(), Diag> {
        if self.mem(n, 0).is_none() {
            let s = self.temp();
            self.locals.insert(n.into(), s);
        }
        self.i(format!("mov {}, rax", self.mem(n, 0).unwrap()));
        self.i(format!("mov {}, rdx", self.mem(n, 1).unwrap()));
        let _ = p;
        Ok(())
    }
    fn unsupported(&self, s: &str, p: Pos) -> Diag {
        Diag::new("I799", format!("asm emission is not implemented for {s}")).at(p.span(self.file))
    }
    fn at(&mut self, p: Pos) {
        self.line = p.line;
        let src = self
            .source
            .lines()
            .nth(p.line.saturating_sub(1) as usize)
            .unwrap_or("")
            .chars()
            .take(200)
            .collect::<String>();
        let src = self.text(&src);
        let at = self.text(&p.span(self.file).render());
        let sym = self.text(&self.sym.clone());
        let site = self.label("site");
        let _=writeln!(self.data,".section .rodata.y_sites,\"a\",@progbits\n.balign 8\n{site}:\n.quad {at}, {src}, {sym}, {}",p.line);
        self.i(format!("lea rax, [rip + {site}]"));
        self.i("mov QWORD PTR [rip + p_y_site], rax");
    }
    fn share(&mut self) {
        let done = self.label("share_scalar");
        self.i("cmp rax, 5");
        self.i(format!("jb {done}"));
        self.unary("p_y_share");
        self.put(&done);
    }
    fn operation(&mut self, op: BinOp, left: &Expr, right: &Expr, p: Pos) -> Result<(), Diag> {
        let fast = match op {
            BinOp::Add => Some("add"),
            BinOp::Sub => Some("sub"),
            BinOp::Mul => Some("imul"),
            _ => None,
        };
        self.expr(left)?;
        if let (Some(instr), ExprKind::Int(n)) = (fast, &right.kind) {
            if i32::try_from(*n).is_ok() {
                let slow = self.label("arith_slow");
                let done = self.label("arith_done");
                self.i("cmp rax, 1");
                self.i(format!("jne {slow}"));
                self.i("mov rcx, rdx");
                self.i(format!("{instr} rcx, {n}"));
                self.i(format!("jo {slow}"));
                self.i("mov rdx, rcx");
                self.i(format!("jmp {done}"));
                self.put(&slow);
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("mov edx, 1");
                self.i(format!("mov rcx, {n}"));
                self.at(p);
                self.i(format!("call {}", bin(op)));
                self.put(&done);
                return Ok(());
            }
        }
        self.push();
        self.expr(right)?;
        self.pair();
        if let Some(instr) = fast {
            let slow = self.label("arith_slow");
            let done = self.label("arith_done");
            self.i("cmp rdi, 1");
            self.i(format!("jne {slow}"));
            self.i("cmp rdx, 1");
            self.i(format!("jne {slow}"));
            self.i("mov rax, rsi");
            self.i(format!("{instr} rax, rcx"));
            self.i(format!("jo {slow}"));
            self.i("mov rdx, rax");
            self.i("mov eax, 1");
            self.i(format!("jmp {done}"));
            self.put(&slow);
            self.at(p);
            self.i(format!("call {}", bin(op)));
            self.put(&done);
        } else {
            self.at(p);
            self.i(format!("call {}", bin(op)));
        }
        Ok(())
    }
    fn program(&mut self) -> Result<(), Diag> {
        for (name, (id, params, body)) in self.funcs.clone() {
            self.sym = format!("fn {name}");
            self.locals.clear();
            let mut names = BTreeSet::new();
            collect(&body, &mut names);
            names.extend(params.iter().map(|p| p.name.clone()));
            self.locals = names.into_iter().enumerate().map(|(i, n)| (n, i)).collect();
            self.slots = self.locals.len();
            self.body.clear();
            self.ret = self.label("return");
            self.depth_guard(body.first().map(|s| s.pos).unwrap_or_default());
            self.block(&body)?;
            self.i("xor eax, eax");
            self.i("xor edx, edx");
            let ret = self.ret.clone();
            self.put(&ret);
            self.i("dec QWORD PTR [rip + p_depth]");
            self.i("leave");
            self.i("ret");
            let body = std::mem::take(&mut self.body);
            let scalar = params.len() == 1
                && scalar_block(&self.funcs[&name].2, &name, &params[0].name)
                && matches!(
                    self.funcs[&name].2.last().map(|s| &s.kind),
                    Some(StmtKind::Return(Some(_)))
                );
            let mut guard = String::new();
            if scalar {
                let old = std::mem::take(&mut self.body);
                self.ret = self.label("int_return");
                self.depth_guard(
                    self.funcs[&name]
                        .2
                        .first()
                        .map(|s| s.pos)
                        .unwrap_or_default(),
                );
                self.scalar_block(&self.funcs[&name].2.clone(), &name, &params[0].name, id);
                let ret = self.ret.clone();
                self.put(&ret);
                self.i("dec QWORD PTR [rip + p_depth]");
                self.i("leave");
                self.i("ret");
                let _ = writeln!(self.code, ".section .text.pysi{id},\"ax\",@progbits\npysi{id}:\n    push rbp\n    mov rbp, rsp\n    sub rsp, 16\n    mov QWORD PTR [rbp - 8], rdi\n{}", self.body);
                self.body = old;
                guard = format!("    cmp QWORD PTR [rdi], 1\n    jne .Ly_full{id}\n    mov rdi, QWORD PTR [rdi + 8]\n    sub rsp, 8\n    call pysi{id}\n    add rsp, 8\n    mov rdx, rax\n    mov eax, 1\n    ret\n.Ly_full{id}:\n");
            }
            let _=writeln!(self.code,".section .text.pyf{id},\"ax\",@progbits\npyf{id}:\n{guard}    push rbp\n    mov rbp, rsp\n    sub rsp, {}",self.slots*16);
            for (k, p) in params.iter().enumerate() {
                let s = self.locals[&p.name];
                let _=writeln!(self.code,"    mov rax, QWORD PTR [rdi + {}]\n    mov {}, rax\n    mov rax, QWORD PTR [rdi + {}]\n    mov {}, rax",k*16,Self::q(s,0),k*16+8,Self::q(s,1));
            }
            let _ = writeln!(self.code, "{body}");
        }
        self.sym = "<module>".into();
        self.locals.clear();
        self.slots = 0;
        self.body.clear();
        self.block(&self.program.body)?;
        self.i("leave");
        self.i("ret");
        let _=writeln!(self.code,".section .text.potato_main,\"ax\",@progbits\n.globl potato_main\npotato_main:\n    push rbp\n    mov rbp, rsp\n    sub rsp, {}\n{}",self.slots*16,self.body);
        let _ = writeln!(
            self.data,
            ".section .bss.p_globals,\"aw\",@nobits\n.balign 16\np_globals:\n.zero {}",
            self.globals.len().max(1) * 16
        );
        self.lambda_functions()?;
        let legacy_program = crate::ast::Program::default();
        let mut legacy = super::Gen::new(&legacy_program, None);
        legacy.uses_case = self.source.contains(".upper")
            || self.source.contains(".lower")
            || self.source.contains(".title")
            || self.source.contains(".capitalize");
        self.data.push_str(
            &legacy
                .data_section()
                .replace("p_globals:", "p_legacy_globals:"),
        );
        Ok(())
    }
    fn depth_guard(&mut self, pos: Pos) {
        let slow = self.label("depth_error");
        let previous = std::mem::take(&mut self.body);
        self.at(pos);
        self.i("jmp p_y_depth");
        let failure = std::mem::take(&mut self.body);
        self.body = previous;
        let _ = writeln!(
            self.code,
            ".section .text.{slow},\"ax\",@progbits\n{slow}:\n{failure}"
        );
        self.i("inc QWORD PTR [rip + p_depth]");
        self.i("cmp QWORD PTR [rip + p_depth], 1000");
        self.i(format!("ja {slow}"));
    }
    // Closed integer expressions admit an unboxed recursive body. The public entry checks
    // every argument tag; other dynamic inputs retain the full tagged implementation.
    fn scalar_expr(&mut self, e: &Expr, name: &str, param: &str, id: usize) {
        match &e.kind {
            ExprKind::Int(n) => self.i(format!("mov rax, {n}")),
            ExprKind::Name(n) if n == param => self.i("mov rax, QWORD PTR [rbp - 8]"),
            ExprKind::Call { args, .. } => {
                self.scalar_expr(&args[0], name, param, id);
                self.i("mov rdi, rax");
                self.i(format!("call pysi{id}"));
            }
            ExprKind::Binary { op, left, right } => {
                self.scalar_expr(left, name, param, id);
                if let ExprKind::Int(n) = right.kind {
                    if i32::try_from(n).is_ok() {
                        self.i(format!(
                            "{} rax, {n}",
                            match op {
                                BinOp::Add => "add",
                                BinOp::Sub => "sub",
                                _ => "imul",
                            }
                        ));
                    } else {
                        self.i("sub rsp, 16");
                        self.i("mov QWORD PTR [rsp], rax");
                        self.scalar_expr(right, name, param, id);
                        self.i("mov rcx, rax");
                        self.i("mov rax, QWORD PTR [rsp]");
                        self.i("add rsp, 16");
                        self.i(format!(
                            "{} rax, rcx",
                            match op {
                                BinOp::Add => "add",
                                BinOp::Sub => "sub",
                                _ => "imul",
                            }
                        ));
                    }
                } else {
                    self.i("sub rsp, 16");
                    self.i("mov QWORD PTR [rsp], rax");
                    self.scalar_expr(right, name, param, id);
                    self.i("mov rcx, rax");
                    self.i("mov rax, QWORD PTR [rsp]");
                    self.i("add rsp, 16");
                    self.i(format!(
                        "{} rax, rcx",
                        match op {
                            BinOp::Add => "add",
                            BinOp::Sub => "sub",
                            _ => "imul",
                        }
                    ));
                }
                let good = self.label("int_checked");
                self.i(format!("jno {good}"));
                self.at(e.pos);
                self.i("jmp p_y_range");
                self.put(&good);
            }
            _ => unreachable!("scalar eligibility checked"),
        }
    }
    fn scalar_block(&mut self, b: &[Stmt], name: &str, param: &str, id: usize) {
        for s in b {
            match &s.kind {
                StmtKind::Return(Some(e)) => {
                    self.scalar_expr(e, name, param, id);
                    self.i(format!("jmp {}", self.ret));
                }
                StmtKind::If { arms, otherwise } => {
                    let done = self.label("int_if_done");
                    for arm in arms {
                        let next = self.label("int_if_next");
                        let ExprKind::Compare { first, ops, rest } = &arm.cond.kind else {
                            unreachable!()
                        };
                        self.scalar_expr(first, name, param, id);
                        self.i("sub rsp, 16");
                        self.i("mov QWORD PTR [rsp], rax");
                        self.scalar_expr(&rest[0], name, param, id);
                        self.i("mov rcx, QWORD PTR [rsp]");
                        self.i("add rsp, 16");
                        self.i("cmp rcx, rax");
                        self.i(format!(
                            "{} {next}",
                            match ops[0] {
                                CmpOp::Lt => "jge",
                                CmpOp::Le => "jg",
                                CmpOp::Gt => "jle",
                                CmpOp::Ge => "jl",
                                CmpOp::Eq => "jne",
                                _ => "je",
                            }
                        ));
                        self.scalar_block(&arm.body, name, param, id);
                        self.i(format!("jmp {done}"));
                        self.put(&next);
                    }
                    if let Some(other) = otherwise {
                        self.scalar_block(other, name, param, id);
                    }
                    self.put(&done);
                }
                _ => unreachable!("scalar eligibility checked"),
            }
        }
    }
    fn block(&mut self, b: &[Stmt]) -> Result<(), Diag> {
        for s in b {
            self.stmt(s)?;
        }
        Ok(())
    }
    fn target(&mut self, t: &Target) -> Result<(), Diag> {
        match t {
            Target::Name(n, p) => self.store(n, *p),
            Target::Tuple(ts, p) => {
                let v = self.temp();
                self.save(v);
                for (i, t) in ts.iter().enumerate() {
                    self.get(v);
                    self.i("mov rdi, rax");
                    self.i("mov rsi, rdx");
                    self.i("mov edx, 1");
                    self.i(format!("mov ecx, {i}"));
                    self.i("call p_y_index");
                    self.target(t)?;
                }
                let _ = p;
                Ok(())
            }
        }
    }
    fn stmt(&mut self, s: &Stmt) -> Result<(), Diag> {
        if matches!(
            s.kind,
            StmtKind::Fn { .. } | StmtKind::Test { .. } | StmtKind::Record { .. }
        ) {
            return Ok(());
        }
        if !matches!(
            s.kind,
            StmtKind::Return(_)
                | StmtKind::If { .. }
                | StmtKind::Expr(_)
                | StmtKind::Bind { .. }
                | StmtKind::While { .. }
        ) {
            self.at(s.pos);
        }
        match &s.kind {
            StmtKind::Bind { target, value, .. } => {
                self.expr(value)?;
                self.share();
                self.target(target)?;
            }
            StmtKind::Assign { target, value } => {
                self.expr(value)?;
                self.share();
                let v = self.temp();
                self.save(v);
                self.assign(target, v)?;
            }
            StmtKind::AugAssign { target, op, value } => {
                self.expr(target)?;
                self.push();
                self.expr(value)?;
                self.pair();
                self.i(format!("call {}", bin(*op)));
                let v = self.temp();
                self.save(v);
                self.assign(target, v)?;
            }
            StmtKind::Expr(e) => self.expr(e)?,
            StmtKind::Return(e) => {
                if let Some(e) = e {
                    self.expr(e)?;
                } else {
                    self.i("xor eax, eax");
                    self.i("xor edx, edx");
                }
                self.i(format!("jmp {}", self.ret));
            }
            StmtKind::If { arms, otherwise } => {
                let done = self.label("if_done");
                for a in arms {
                    let next = self.label("if_next");
                    self.cond(&a.cond)?;
                    self.i(format!("jz {next}"));
                    self.block(&a.body)?;
                    self.i(format!("jmp {done}"));
                    self.put(&next);
                }
                if let Some(b) = otherwise {
                    self.block(b)?;
                }
                self.put(&done);
            }
            StmtKind::While { cond, body } => {
                let top = self.label("while");
                let done = self.label("while_done");
                self.put(&top);
                self.cond(cond)?;
                self.i(format!("jz {done}"));
                self.loops.push((top.clone(), done.clone()));
                self.block(body)?;
                self.loops.pop();
                self.i(format!("jmp {top}"));
                self.put(&done);
            }
            StmtKind::For { target, iter, body } => self.for_loop(target, iter, body)?,
            StmtKind::Break => self.i(format!("jmp {}", self.loops.last().unwrap().1)),
            StmtKind::Continue => self.i(format!("jmp {}", self.loops.last().unwrap().0)),
            StmtKind::Pass => {}
            StmtKind::DrawPotato => {
                self.i("lea rdi, [rip + p_spud_art]");
                self.i("call p_write_text");
            }
            StmtKind::Fail(e) => {
                self.expr(e)?;
                self.unary("p_to_text");
                self.i("mov rsi, rax");
                self.i("lea rdi, [rip + p_y_R216]");
                self.i("call p_y_fault");
            }
            StmtKind::Assert { cond, message } => {
                let ok = self.label("assert_ok");
                self.cond(cond)?;
                self.i(format!("jnz {ok}"));
                if let Some(e) = message {
                    self.expr(e)?;
                    self.unary("p_to_text");
                    self.i("mov rsi, rax");
                } else {
                    self.i("lea rsi, [rip + p_y_assert_msg]");
                }
                self.i("lea rdi, [rip + p_y_R209]");
                self.i("call p_y_fault");
                self.put(&ok);
            }
            StmtKind::Del(e) => match &e.kind {
                ExprKind::Index { obj, index } => {
                    self.unique(obj)?;
                    self.push();
                    self.expr(index)?;
                    self.pair();
                    self.i("call p_y_delete");
                }
                _ => return Err(self.unsupported("del target", s.pos)),
            },
            StmtKind::Import { .. } => return Err(self.unsupported("sibling imports", s.pos)),
            _ => return Err(self.unsupported("statement", s.pos)),
        }
        Ok(())
    }
    fn cond(&mut self, e: &Expr) -> Result<(), Diag> {
        self.expr(e)?;
        if matches!(
            e.kind,
            ExprKind::Compare { .. }
                | ExprKind::Bool(_)
                | ExprKind::BoolOp { .. }
                | ExprKind::Unary {
                    op: UnaryOp::Not,
                    ..
                }
        ) {
            self.i("test edx, edx");
            return Ok(());
        }
        let good = self.label("bool_guard");
        self.i("cmp rax, 4");
        self.i(format!("je {good}"));
        self.i("mov rdi, rax");
        self.i("mov rsi, rdx");
        self.at(e.pos);
        self.i("call p_y_truth");
        self.put(&good);
        self.i("test edx, edx");
        Ok(())
    }
    fn for_loop(&mut self, t: &Target, e: &Expr, b: &Block) -> Result<(), Diag> {
        self.expr(e)?;
        self.unary("p_y_items");
        let seq = self.temp();
        self.save(seq);
        let n = self.temp();
        self.i("xor eax, eax");
        self.i("xor edx, edx");
        self.save(n);
        let top = self.label("for");
        let next = self.label("for_next");
        let done = self.label("for_done");
        self.put(&top);
        self.get(seq);
        self.i(format!("mov rcx, {}", Self::q(n, 1)));
        self.i("cmp rcx, QWORD PTR [rdx]");
        self.i(format!("jae {done}"));
        self.i("mov rdx, QWORD PTR [rdx + 16]");
        self.i("shl rcx, 4");
        self.i("mov rax, QWORD PTR [rdx + rcx]");
        self.i("mov rdx, QWORD PTR [rdx + rcx + 8]");
        self.share();
        self.target(t)?;
        self.loops.push((next.clone(), done.clone()));
        self.block(b)?;
        self.loops.pop();
        self.put(&next);
        self.i(format!("inc {}", Self::q(n, 1)));
        self.i(format!("jmp {top}"));
        self.put(&done);
        Ok(())
    }
    fn assign(&mut self, t: &Expr, v: usize) -> Result<(), Diag> {
        match &t.kind {
            ExprKind::Name(n) => {
                self.get(v);
                self.store(n, t.pos)?;
            }
            ExprKind::Tuple(ts) | ExprKind::List(ts) => {
                for (i, t) in ts.iter().enumerate() {
                    self.get(v);
                    self.i("mov rdi, rax");
                    self.i("mov rsi, rdx");
                    self.i("mov edx, 1");
                    self.i(format!("mov ecx, {i}"));
                    self.i("call p_y_index");
                    let x = self.temp();
                    self.save(x);
                    self.assign(t, x)?;
                }
            }
            ExprKind::Index { obj, index } => {
                self.unique(obj)?;
                self.push();
                self.expr(index)?;
                self.pair();
                self.i(format!("mov r8, {}", Self::q(v, 0)));
                self.i(format!("mov r9, {}", Self::q(v, 1)));
                self.i("call p_y_set_index");
            }
            ExprKind::Attr { obj, name, .. } => {
                self.unique(obj)?;
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("mov edx, 3");
                let name = self.text(name);
                self.i(format!("lea rcx, [rip + {name}]"));
                self.i(format!("mov r8, {}", Self::q(v, 0)));
                self.i(format!("mov r9, {}", Self::q(v, 1)));
                self.i("call p_y_set_index");
            }
            _ => return Err(self.unsupported("assignment target", t.pos)),
        }
        Ok(())
    }
    /// Copy only the shared ancestors along the mutation path. Evaluate each index once.
    fn unique(&mut self, t: &Expr) -> Result<(), Diag> {
        match &t.kind {
            ExprKind::Name(n) => {
                self.load(n, t.pos)?;
                self.unary("p_y_unique");
                self.store(n, t.pos)?;
            }
            ExprKind::Index { obj, index } => {
                self.unique(obj)?;
                let parent = self.temp();
                self.save(parent);
                self.expr(index)?;
                let idx = self.temp();
                self.save(idx);
                self.get(parent);
                self.push();
                self.get(idx);
                self.pair();
                self.at(t.pos);
                self.i("call p_y_index");
                self.unary("p_y_unique");
                let child = self.temp();
                self.save(child);
                self.get(parent);
                self.push();
                self.get(idx);
                self.pair();
                self.i(format!("mov r8, {}", Self::q(child, 0)));
                self.i(format!("mov r9, {}", Self::q(child, 1)));
                self.i("call p_y_set_index");
                self.get(child);
            }
            ExprKind::Attr { obj, name, .. } => {
                let idx = Expr::new(
                    ExprKind::Str {
                        value: name.clone(),
                        quote: Quote::Double,
                    },
                    t.pos,
                );
                let t = Expr::new(
                    ExprKind::Index {
                        obj: obj.clone(),
                        index: Box::new(idx),
                    },
                    t.pos,
                );
                self.unique(&t)?;
            }
            _ => return Err(self.unsupported("mutable temporary", t.pos)),
        }
        Ok(())
    }
    fn array(&mut self, es: &[Expr]) -> Result<(), Diag> {
        if !es.is_empty() {
            self.i(format!("sub rsp, {}", es.len() * 16));
        }
        for (i, e) in es.iter().enumerate() {
            self.expr(e)?;
            self.share();
            self.i(format!("mov QWORD PTR [rsp + {}], rax", i * 16));
            self.i(format!("mov QWORD PTR [rsp + {}], rdx", i * 16 + 8));
        }
        Ok(())
    }
    fn drop(&mut self, n: usize) {
        if n > 0 {
            self.i(format!("add rsp, {}", n * 16));
        }
    }
    fn expr(&mut self, e: &Expr) -> Result<(), Diag> {
        match &e.kind {
            ExprKind::Int(n) => {
                self.i("mov eax, 1");
                self.i(format!("movabs rdx, {n}"));
            }
            ExprKind::Float(f) => {
                self.i("mov eax, 2");
                self.i(format!("movabs rdx, {}", f.to_bits()));
            }
            ExprKind::Bool(b) => {
                self.i("mov eax, 4");
                self.i(format!("mov edx, {}", *b as u8));
            }
            ExprKind::None => {
                self.i("xor eax, eax");
                self.i("xor edx, edx");
            }
            ExprKind::Str { value, .. } => {
                let s = self.text(value);
                self.i("mov eax, 3");
                self.i(format!("lea rdx, [rip + {s}]"));
            }
            ExprKind::Name(n) => {
                if let Some((id, params, _)) = self.funcs.get(n).cloned() {
                    let label = format!(".Lyfn{id}");
                    if !self.data.contains(&format!("{label}:")) {
                        let _=writeln!(self.data,".section .rodata.y_funcs,\"a\",@progbits\n.balign 8\n{label}:\n.quad pyf{id}, {}, 0, 0",params.len());
                    }
                    self.i("mov eax, 11");
                    self.i(format!("lea rdx, [rip + {label}]"));
                } else if let Some(symbol) = builtin(n, false) {
                    let label = format!(".Lybi_{}", n.replace('.', "_"));
                    if !self.data.contains(&format!("{label}:")) {
                        let text = self.text(n);
                        let adapter = format!("{label}_code");
                        let _=writeln!(self.data,".section .rodata.y_funcs,\"a\",@progbits\n.balign 8\n{label}:\n.quad {adapter}, 99, 0, 0");
                        let _=writeln!(self.code,".section .text.{adapter},\"ax\",@progbits\n{adapter}:\n    lea rdx, [rip + {text}]\n    jmp {symbol}");
                    }
                    self.i("mov eax, 11");
                    self.i(format!("lea rdx, [rip + {label}]"));
                } else {
                    self.load(n, e.pos)?;
                }
            }
            ExprKind::Lambda { params, body } => {
                let mut used = BTreeSet::new();
                expr_names(body, &mut used);
                for p in params {
                    used.remove(&p.name);
                    if let Some(default) = &p.default {
                        expr_names(default, &mut used);
                    }
                }
                let captures = used
                    .into_iter()
                    .filter(|n| self.mem(n, 0).is_some())
                    .collect::<Vec<_>>();
                let label = self.label("lambda");
                let es = captures
                    .iter()
                    .map(|n| Expr::new(ExprKind::Name(n.clone()), e.pos))
                    .collect::<Vec<_>>();
                self.array(&es)?;
                self.i(format!("lea rdi, [rip + {label}]"));
                self.i(format!("mov esi, {}", params.len()));
                self.i("mov rdx, rsp");
                self.i(format!("mov ecx, {}", es.len()));
                self.i("call p_y_closure_from");
                self.drop(es.len());
                self.lambdas
                    .push((label, params.clone(), *body.clone(), captures));
            }
            ExprKind::Unary { op, operand } => {
                self.expr(operand)?;
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.at(e.pos);
                self.i(format!(
                    "call {}",
                    match op {
                        UnaryOp::Neg => "p_y_neg",
                        UnaryOp::Not => "p_y_not",
                        UnaryOp::Invert => "p_y_invert",
                        UnaryOp::Pos => "p_y_pos",
                    }
                ));
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinOp::MatMul {
                    return Err(self.unsupported("tensor matmul", e.pos));
                }
                self.operation(*op, left, right, e.pos)?;
            }
            ExprKind::BoolOp { op, values } => {
                let done = self.label("logic");
                for (i, v) in values.iter().enumerate() {
                    self.cond(v)?;
                    if i + 1 < values.len() {
                        self.i(format!(
                            "{} {done}",
                            if *op == BoolOp::And { "jz" } else { "jnz" }
                        ));
                    }
                }
                self.put(&done);
                self.i("mov eax, 4");
            }
            ExprKind::Compare { first, ops, rest } => {
                if ops.len() == 1 {
                    if let ExprKind::Int(n) = rest[0].kind {
                        if i32::try_from(n).is_ok() {
                            if let Some(cc) = match ops[0] {
                                CmpOp::Lt => Some("setl"),
                                CmpOp::Le => Some("setle"),
                                CmpOp::Gt => Some("setg"),
                                CmpOp::Ge => Some("setge"),
                                CmpOp::Eq => Some("sete"),
                                CmpOp::Ne => Some("setne"),
                                _ => None,
                            } {
                                self.expr(first)?;
                                let slow = self.label("cmp_slow");
                                let done = self.label("cmp_done");
                                self.i("cmp rax, 1");
                                self.i(format!("jne {slow}"));
                                self.i("xor ecx, ecx");
                                self.i(format!("cmp rdx, {n}"));
                                self.i(format!("{cc} cl"));
                                self.i("mov edx, ecx");
                                self.i("mov eax, 4");
                                self.i(format!("jmp {done}"));
                                self.put(&slow);
                                self.i("mov rdi, rax");
                                self.i("mov rsi, rdx");
                                self.i("mov edx, 1");
                                self.i(format!("mov rcx, {n}"));
                                self.at(e.pos);
                                self.i(format!("call {}", cmp(ops[0])));
                                self.put(&done);
                                return Ok(());
                            }
                        }
                    }
                }
                let prev = self.temp();
                self.expr(first)?;
                self.save(prev);
                let no = self.label("cmp_no");
                let done = self.label("cmp_done");
                for (op, r) in ops.iter().zip(rest) {
                    self.expr(r)?;
                    let next = self.temp();
                    self.save(next);
                    self.get(prev);
                    self.push();
                    self.get(next);
                    self.pair();
                    self.i(format!("call {}", cmp(*op)));
                    self.i("test edx, edx");
                    self.i(format!("jz {no}"));
                    self.get(next);
                    self.save(prev);
                }
                self.i("mov edx, 1");
                self.i(format!("jmp {done}"));
                self.put(&no);
                self.i("xor edx, edx");
                self.put(&done);
                self.i("mov eax, 4");
            }
            ExprKind::IfExp { cond, then, other } => {
                let no = self.label("ternary_no");
                let done = self.label("ternary_done");
                self.cond(cond)?;
                self.i(format!("jz {no}"));
                self.expr(then)?;
                self.i(format!("jmp {done}"));
                self.put(&no);
                self.expr(other)?;
                self.put(&done);
            }
            ExprKind::List(es) | ExprKind::Tuple(es) | ExprKind::Set(es) => {
                self.array(es)?;
                self.i("mov rdi, rsp");
                self.i(format!("mov esi, {}", es.len()));
                self.i("call p_list_from");
                self.drop(es.len());
                if matches!(e.kind, ExprKind::Tuple(_)) {
                    self.i("mov eax, 7");
                }
                if matches!(e.kind, ExprKind::Set(_)) {
                    self.unary("p_y_set_from");
                }
            }
            ExprKind::Dict(es) => {
                if es.iter().any(|i| matches!(i, DictItem::Spread(_))) {
                    return Err(self.unsupported("dict spread", e.pos));
                }
                let es = es
                    .iter()
                    .flat_map(|i| match i {
                        DictItem::Pair(k, v) => vec![k.clone(), v.clone()],
                        _ => vec![],
                    })
                    .collect::<Vec<_>>();
                self.array(&es)?;
                self.i("mov rdi, rsp");
                self.i(format!("mov esi, {}", es.len()));
                self.i("call p_y_dict_from");
                self.drop(es.len());
            }
            ExprKind::Index { obj, index } => {
                self.expr(obj)?;
                self.push();
                self.expr(index)?;
                self.pair();
                self.at(e.pos);
                self.i("call p_y_index");
            }
            ExprKind::Attr { obj, name, .. } => {
                if let ExprKind::Name(module) = &obj.kind {
                    if module == "math" && matches!(name.as_str(), "pi" | "inf") {
                        self.expr(&Expr::new(
                            ExprKind::Float(if name == "pi" {
                                std::f64::consts::PI
                            } else {
                                f64::INFINITY
                            }),
                            e.pos,
                        ))?;
                        return Ok(());
                    }
                }
                self.expr(obj)?;
                self.i("mov rdi, rax");
                self.i("mov rsi, rdx");
                self.i("mov edx, 3");
                let s = self.text(name);
                self.i(format!("lea rcx, [rip + {s}]"));
                self.i("call p_y_index");
            }
            ExprKind::Slice { lo, hi, step } => {
                let es = [lo, hi, step]
                    .iter()
                    .map(|x| {
                        x.as_deref()
                            .cloned()
                            .unwrap_or_else(|| Expr::new(ExprKind::None, e.pos))
                    })
                    .collect::<Vec<_>>();
                self.array(&es)?;
                self.i("mov rdi, rsp");
                self.i("mov esi, 3");
                self.i("call p_list_from");
                self.drop(3);
                self.i("mov eax, 12");
            }
            ExprKind::Call { func, args, kwargs } => self.call(func, args, kwargs, e.pos)?,
            ExprKind::FStr { parts, .. } => {
                let builder = self.temp();
                self.i("call sb_new");
                self.i("mov rdx, rax");
                self.save(builder);
                for part in parts {
                    match part {
                        FPart::Lit(s) => {
                            let text = self.text(s);
                            self.i(format!("mov rdi, {}", Self::q(builder, 1)));
                            self.i(format!("lea rsi, [rip + {text}]"));
                            self.i("call sb_text");
                        }
                        FPart::Field(f) => {
                            if let Some(debug) = &f.debug {
                                let text = self.text(debug);
                                self.i(format!("mov rdi, {}", Self::q(builder, 1)));
                                self.i(format!("lea rsi, [rip + {text}]"));
                                self.i("call sb_text");
                            }
                            self.expr(&f.expr)?;
                            if f.conv == Some('s') {
                                self.unary("p_to_text");
                                self.i("mov rdx, rax");
                                self.i("mov eax, 3");
                            } else if f.conv == Some('a') {
                                self.unary("p_y_ascii");
                            } else if f.conv == Some('r') {
                                self.unary("p_y_repr");
                            }
                            let field = self.temp();
                            self.save(field);
                            let dynamic = if let Some(FSpec::Dynamic(parts)) = &f.spec {
                                self.expr(&Expr::new(
                                    ExprKind::FStr {
                                        parts: parts.clone(),
                                        quote: Quote::Double,
                                    },
                                    e.pos,
                                ))?;
                                let spec = self.temp();
                                self.save(spec);
                                Some(spec)
                            } else {
                                None
                            };
                            self.get(field);
                            self.i("mov rsi, rax");
                            self.at(f.expr.pos);
                            if let Some(spec) = dynamic {
                                self.i(format!("mov rcx, {}", Self::q(spec, 1)));
                            } else {
                                let spec = match &f.spec {
                                    Some(FSpec::Static(s)) => s.text(),
                                    _ => String::new(),
                                };
                                let text = self.text(&spec);
                                self.i(format!("lea rcx, [rip + {text}]"));
                            }
                            self.i(format!("mov rdi, {}", Self::q(builder, 1)));
                            self.i(format!(
                                "mov r8d, {}",
                                (f.debug.is_some() && f.conv.is_none() && f.spec.is_none()) as u8
                            ));
                            self.i("call p_y_format");
                        }
                    }
                }
                self.i(format!("mov rdi, {}", Self::q(builder, 1)));
                self.i("call sb_finish");
                self.i("mov rdx, rax");
                self.i("mov eax, 3");
            }
            ExprKind::Comp { kind, elt, gens } => {
                let seq = self.temp();
                self.i("xor edi, edi");
                self.i("call p_list_new");
                self.i("mov rdx, rax");
                self.i("mov eax, 5");
                self.save(seq);
                self.comp(gens, elt, None, seq)?;
                self.get(seq);
                if *kind == CompKind::Set {
                    self.unary("p_y_set_from");
                }
            }
            ExprKind::DictComp { key, value, gens } => {
                let seq = self.temp();
                self.i("xor edi, edi");
                self.i("call p_list_new");
                self.i("mov rdx, rax");
                self.i("mov eax, 8");
                self.save(seq);
                self.comp(gens, key, Some(value), seq)?;
                self.get(seq);
            }
            _ => return Err(self.unsupported("expression", e.pos)),
        }
        Ok(())
    }
    fn comp(
        &mut self,
        gens: &[CompFor],
        elt: &Expr,
        value: Option<&Expr>,
        seq: usize,
    ) -> Result<(), Diag> {
        if gens.is_empty() {
            if let Some(v) = value {
                self.get(seq);
                self.push();
                self.expr(elt)?;
                let key = self.temp();
                self.save(key);
                self.expr(v)?;
                self.i("mov r8, rax");
                self.i("mov r9, rdx");
                self.get(key);
                self.pair();
                self.i("call p_y_set_index");
            } else {
                self.expr(elt)?;
                self.i("mov rsi, rax");
                self.i(format!("mov rdi, {}", Self::q(seq, 1)));
                self.i("call p_list_push");
            }
            return Ok(());
        }
        let g = &gens[0];
        let outer = self.locals.clone();
        let mut names = vec![];
        target_names(&g.target, &mut names);
        for name in names {
            let slot = self.temp();
            self.locals.insert(name, slot);
        }
        self.expr(&g.iter)?;
        self.unary("p_y_items");
        let it = self.temp();
        self.save(it);
        let n = self.temp();
        self.i("xor eax, eax");
        self.i("xor edx, edx");
        self.save(n);
        let top = self.label("comp");
        let next = self.label("comp_next");
        let done = self.label("comp_done");
        self.put(&top);
        self.get(it);
        self.i(format!("mov rcx, {}", Self::q(n, 1)));
        self.i("cmp rcx, QWORD PTR [rdx]");
        self.i(format!("jae {done}"));
        self.i("mov rdx, QWORD PTR [rdx + 16]");
        self.i("shl rcx, 4");
        self.i("mov rax, QWORD PTR [rdx + rcx]");
        self.i("mov rdx, QWORD PTR [rdx + rcx + 8]");
        self.share();
        self.target(&g.target)?;
        for c in &g.conds {
            self.cond(c)?;
            self.i(format!("jz {next}"));
        }
        self.comp(&gens[1..], elt, value, seq)?;
        self.put(&next);
        self.i(format!("inc {}", Self::q(n, 1)));
        self.i(format!("jmp {top}"));
        self.put(&done);
        self.locals = outer;
        Ok(())
    }
    fn lambda_functions(&mut self) -> Result<(), Diag> {
        let mut next = 0;
        while next < self.lambdas.len() {
            let (label, params, expr, captures) = self.lambdas[next].clone();
            next += 1;
            self.sym = "<lambda>".into();
            self.locals.clear();
            self.slots = 0;
            self.body.clear();
            for n in captures.iter().chain(params.iter().map(|p| &p.name)) {
                let slot = self.temp();
                self.locals.insert(n.clone(), slot);
            }
            let args = self.temp();
            let count = self.temp();
            self.i(format!("mov {}, rdi", Self::q(args, 1)));
            self.i(format!("mov {}, rsi", Self::q(count, 1)));
            for (i, n) in captures.iter().enumerate() {
                self.i("mov rcx, QWORD PTR [rdx + 24]");
                self.i(format!("mov rax, QWORD PTR [rcx + {}]", 16 * i));
                self.i(format!("mov r8, QWORD PTR [rcx + {}]", 16 * i + 8));
                self.i(format!("mov {}, rax", self.mem(n, 0).unwrap()));
                self.i(format!("mov {}, r8", self.mem(n, 1).unwrap()));
            }
            for (i, param) in params.iter().enumerate() {
                let def = self.label("lambda_default");
                let done = self.label("lambda_param");
                self.i(format!("cmp {}, {i}", Self::q(count, 1)));
                self.i(format!("jbe {def}"));
                self.i(format!("mov rcx, {}", Self::q(args, 1)));
                self.i(format!("mov rax, QWORD PTR [rcx + {}]", i * 16));
                self.i(format!("mov rdx, QWORD PTR [rcx + {}]", i * 16 + 8));
                self.i(format!("jmp {done}"));
                self.put(&def);
                if let Some(e) = &param.default {
                    self.expr(e)?;
                } else {
                    self.i("jmp p_y_type");
                }
                self.put(&done);
                self.store(&param.name, param.pos)?;
            }
            self.expr(&expr)?;
            self.i("leave");
            self.i("ret");
            let _=writeln!(self.code,".section .text.{label},\"ax\",@progbits\n{label}:\n    push rbp\n    mov rbp, rsp\n    sub rsp, {}\n{}",self.slots*16,self.body);
        }
        Ok(())
    }

    fn call(&mut self, func: &Expr, args: &[Expr], kwargs: &[Keyword], p: Pos) -> Result<(), Diag> {
        let (name, receiver) = match &func.kind {
            ExprKind::Name(n) => (n.clone(), None),
            ExprKind::Attr { obj, name, .. } => {
                if let Some(dotted) = battery_path(func) {
                    (dotted, None)
                } else if let ExprKind::Name(m) = &obj.kind {
                    if matches!(m.as_str(), "math" | "random" | "json" | "time") {
                        (format!("{m}.{name}"), None)
                    } else {
                        (name.clone(), Some(obj.as_ref()))
                    }
                } else {
                    (name.clone(), Some(obj.as_ref()))
                }
            }
            _ => {
                if !kwargs.is_empty() {
                    return Err(self.unsupported("indirect keyword call", p));
                }
                self.expr(func)?;
                let callable = self.temp();
                self.save(callable);
                self.array(args)?;
                self.i("mov rdi, rsp");
                self.i(format!("mov esi, {}", args.len()));
                self.i(format!("mov rdx, {}", Self::q(callable, 1)));
                self.i("call p_y_call");
                self.drop(args.len());
                return Ok(());
            }
        };
        if let Some((id, params, _)) = self.funcs.get(&name).cloned() {
            if kwargs.is_empty() && args.len() == params.len() {
                self.array(args)?;
                self.at(p);
                self.i("mov rdi, rsp");
                self.i(format!("call pyf{id}"));
                self.drop(args.len());
                return Ok(());
            }
            let mut values = args.to_vec();
            values.extend(kwargs.iter().map(|k| k.value.clone()));
            self.array(&values)?;
            let n = values.len();
            self.i(format!("sub rsp, {}", params.len() * 16));
            for (i, param) in params.iter().enumerate() {
                let index = if i < args.len() {
                    Some(i)
                } else {
                    kwargs
                        .iter()
                        .position(|k| k.name.as_deref() == Some(&param.name))
                        .map(|j| args.len() + j)
                };
                if let Some(j) = index {
                    self.i(format!(
                        "mov rax, QWORD PTR [rsp + {}]",
                        params.len() * 16 + j * 16
                    ));
                    self.i(format!(
                        "mov rdx, QWORD PTR [rsp + {}]",
                        params.len() * 16 + j * 16 + 8
                    ));
                } else if let Some(default) = &param.default {
                    self.expr(default)?;
                } else {
                    return Err(self.unsupported("missing function argument", p));
                }
                self.share();
                self.i(format!("mov QWORD PTR [rsp + {}], rax", i * 16));
                self.i(format!("mov QWORD PTR [rsp + {}], rdx", i * 16 + 8));
            }
            self.i("mov rdi, rsp");
            self.i(format!("call pyf{id}"));
            self.drop(n + params.len());
            self.push();
            self.at(p);
            self.i("pop rax");
            self.i("pop rdx");
            return Ok(());
        }
        if let Some(fields) = self.records.get(&name).cloned() {
            let mut es = vec![];
            for (i, f) in fields.iter().enumerate() {
                es.push(Expr::new(
                    ExprKind::Str {
                        value: f.name.clone(),
                        quote: Quote::Double,
                    },
                    p,
                ));
                es.push(
                    args.get(i)
                        .cloned()
                        .or_else(|| {
                            kwargs
                                .iter()
                                .find(|k| k.name.as_deref() == Some(&f.name))
                                .map(|k| k.value.clone())
                        })
                        .or_else(|| f.default.clone())
                        .ok_or_else(|| self.unsupported("missing record field", p))?,
                );
            }
            self.array(&es)?;
            self.i("mov rdi, rsp");
            self.i(format!("mov esi, {}", es.len()));
            let name = self.text(&name);
            self.i(format!("lea rdx, [rip + {name}]"));
            self.i("call p_y_record_from");
            self.drop(es.len());
            return Ok(());
        }
        if receiver.is_none() && builtin(&name, false).is_none() && name != "print" {
            self.expr(func)?;
            let callable = self.temp();
            self.save(callable);
            self.array(args)?;
            self.i("mov rdi, rsp");
            self.i(format!("mov esi, {}", args.len()));
            self.i(format!("mov rdx, {}", Self::q(callable, 1)));
            self.i("call p_y_call");
            self.drop(args.len());
            return Ok(());
        }
        let mut values = args.to_vec();
        let pow_indices = if name == "pow" && receiver.is_none() && !kwargs.is_empty() {
            values.extend(kwargs.iter().map(|k| k.value.clone()));
            Some(
                ["base", "exp", "mod"]
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        (i < args.len()).then_some(i).or_else(|| {
                            kwargs
                                .iter()
                                .position(|k| k.name.as_deref() == Some(name))
                                .map(|j| args.len() + j)
                        })
                    })
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };
        if matches!(name.as_str(), "min" | "max") {
            values = vec![
                if args.len() == 1 {
                    args[0].clone()
                } else {
                    Expr::new(ExprKind::List(args.to_vec()), p)
                },
                kwargs
                    .iter()
                    .find(|k| k.name.as_deref() == Some("key"))
                    .map(|k| k.value.clone())
                    .unwrap_or_else(|| Expr::new(ExprKind::None, p)),
                kwargs
                    .iter()
                    .find(|k| k.name.as_deref() == Some("default"))
                    .map(|k| k.value.clone())
                    .unwrap_or_else(|| Expr::new(ExprKind::None, p)),
                Expr::new(
                    ExprKind::Bool(kwargs.iter().any(|k| k.name.as_deref() == Some("default"))),
                    p,
                ),
            ];
        }
        if name == "int" && values.len() == 1 {
            if let Some(k) = kwargs.iter().find(|k| k.name.as_deref() == Some("base")) {
                values.push(k.value.clone());
            }
        }
        if name == "sum" && values.len() == 1 {
            if let Some(k) = kwargs.iter().find(|k| k.name.as_deref() == Some("start")) {
                values.push(k.value.clone());
            }
        }
        if matches!(name.as_str(), "sorted" | "sort") {
            values.push(
                kwargs
                    .iter()
                    .find(|k| k.name.as_deref() == Some("key"))
                    .map(|k| k.value.clone())
                    .unwrap_or_else(|| Expr::new(ExprKind::None, p)),
            );
            values.push(
                kwargs
                    .iter()
                    .find(|k| k.name.as_deref() == Some("reverse"))
                    .map(|k| k.value.clone())
                    .unwrap_or_else(|| Expr::new(ExprKind::Bool(false), p)),
            );
        }
        let mut mutable = None;
        if let Some(obj) = receiver {
            if matches!(
                name.as_str(),
                "append"
                    | "extend"
                    | "insert"
                    | "pop"
                    | "remove"
                    | "sort"
                    | "reverse"
                    | "clear"
                    | "add"
                    | "discard"
                    | "setdefault"
                    | "update"
            ) {
                self.unique(obj)?;
                let s = self.temp();
                self.save(s);
                mutable = Some(s);
            } else {
                values.insert(0, obj.clone());
            }
        }
        if let Some(s) = mutable {
            self.i(format!("sub rsp, {}", (values.len() + 1) * 16));
            self.get(s);
            self.i("mov QWORD PTR [rsp], rax");
            self.i("mov QWORD PTR [rsp + 8], rdx");
            for (i, e) in values.iter().enumerate() {
                self.expr(e)?;
                self.share();
                self.i(format!("mov QWORD PTR [rsp + {}], rax", (i + 1) * 16));
                self.i(format!("mov QWORD PTR [rsp + {}], rdx", (i + 1) * 16 + 8));
            }
        } else {
            self.array(&values)?;
            if let Some(indices) = &pow_indices {
                // Evaluate arguments in source order, then bind them to the signature.
                self.i("sub rsp, 48");
                for (i, index) in indices.iter().enumerate() {
                    if let Some(j) = index {
                        self.i(format!("mov rax, QWORD PTR [rsp + {}]", 48 + 16 * j));
                        self.i(format!("mov rdx, QWORD PTR [rsp + {}]", 56 + 16 * j));
                    } else {
                        self.i("xor eax, eax");
                        self.i("xor edx, edx");
                    }
                    self.i(format!("mov QWORD PTR [rsp + {}], rax", 16 * i));
                    self.i(format!("mov QWORD PTR [rsp + {}], rdx", 16 * i + 8));
                }
            }
        }
        let n = if pow_indices.is_some() {
            3
        } else {
            values.len() + usize::from(mutable.is_some())
        };
        let frame = if pow_indices.is_some() {
            values.len() + 3
        } else {
            n
        };
        if name == "print" {
            let sep = kwargs
                .iter()
                .find(|k| k.name.as_deref() == Some("sep"))
                .map(|k| k.value.clone())
                .unwrap_or_else(|| {
                    Expr::new(
                        ExprKind::Str {
                            value: " ".into(),
                            quote: Quote::Double,
                        },
                        p,
                    )
                });
            let end = kwargs
                .iter()
                .find(|k| k.name.as_deref() == Some("end"))
                .map(|k| k.value.clone())
                .unwrap_or_else(|| {
                    Expr::new(
                        ExprKind::Str {
                            value: "\n".into(),
                            quote: Quote::Double,
                        },
                        p,
                    )
                });
            let sepval = self.temp();
            let endval = self.temp();
            for (expr, default, slot) in [(&sep, " ", sepval), (&end, "\n", endval)] {
                self.expr(expr)?;
                let present = self.label("print_present");
                self.i("test rax, rax");
                self.i(format!("jnz {present}"));
                self.expr(&Expr::new(
                    ExprKind::Str {
                        value: default.into(),
                        quote: Quote::Double,
                    },
                    p,
                ))?;
                self.put(&present);
                let okay = self.label("print_text");
                self.i("cmp rax, 3");
                self.i(format!("je {okay}"));
                self.at(p);
                self.i("jmp p_y_type");
                self.put(&okay);
                self.save(slot);
            }
            self.at(p);
            self.i("mov rdi, rsp");
            self.i(format!("mov esi, {n}"));
            self.i(format!("mov rdx, {}", Self::q(sepval, 1)));
            self.i(format!("mov rcx, {}", Self::q(endval, 1)));
            self.i("call p_y_print");
        } else {
            if !kwargs.is_empty()
                && !matches!(
                    name.as_str(),
                    "sorted" | "sort" | "sum" | "int" | "min" | "max" | "pow"
                )
            {
                return Err(self.unsupported(&format!("{name} keyword arguments"), p));
            }
            let symbol = builtin(&name, receiver.is_some())
                .ok_or_else(|| self.unsupported(&format!("builtin {name}"), p))?;
            self.at(p);
            self.i("mov rdi, rsp");
            self.i(format!("mov esi, {n}"));
            let text = self.text(&name);
            self.i(format!("lea rdx, [rip + {text}]"));
            self.i(format!("call {symbol}"));
        }
        self.drop(frame);
        Ok(())
    }
}
fn collect(b: &[Stmt], out: &mut BTreeSet<String>) {
    fn t(target: &Target, out: &mut BTreeSet<String>) {
        match target {
            Target::Name(n, _) => {
                out.insert(n.clone());
            }
            Target::Tuple(ts, _) => {
                for x in ts {
                    t(x, out)
                }
            }
        }
    }
    for s in b {
        match &s.kind {
            StmtKind::Bind { target, .. } | StmtKind::For { target, .. } => {
                t(target, out);
                if let StmtKind::For { body, .. } = &s.kind {
                    collect(body, out);
                }
            }
            StmtKind::While { body, .. } => collect(body, out),
            StmtKind::If { arms, otherwise } => {
                for a in arms {
                    collect(&a.body, out);
                }
                if let Some(b) = otherwise {
                    collect(b, out);
                }
            }
            _ => {}
        }
    }
}
fn bin(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "p_y_add",
        BinOp::Sub => "p_y_sub",
        BinOp::Mul => "p_y_mul",
        BinOp::Div => "p_y_div",
        BinOp::FloorDiv => "p_y_floor_div",
        BinOp::Mod => "p_y_mod",
        BinOp::Pow => "p_y_pow",
        BinOp::BitAnd => "p_y_and",
        BinOp::BitOr => "p_y_or",
        BinOp::BitXor => "p_y_xor",
        BinOp::Shl => "p_y_shl",
        BinOp::Shr => "p_y_shr",
        BinOp::MatMul => "p_y_matmul",
    }
}
fn cmp(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Eq | CmpOp::Is => "p_y_eq",
        CmpOp::Ne | CmpOp::IsNot => "p_y_ne",
        CmpOp::Lt => "p_y_lt",
        CmpOp::Le => "p_y_le",
        CmpOp::Gt => "p_y_gt",
        CmpOp::Ge => "p_y_ge",
        CmpOp::In => "p_y_in",
        CmpOp::NotIn => "p_y_not_in",
    }
}
fn builtin(n: &str, method: bool) -> Option<&'static str> {
    Some(match n {
        "len" => "bi_y_len",
        "range" => "bi_y_range",
        "ord" => "bi_y_ord",
        "chr" => "bi_y_chr",
        "str" => "bi_y_str",
        "repr" => "bi_y_repr",
        "int" => "bi_y_int",
        "float" => "bi_y_float",
        "round" => "bi_y_round",
        "abs" => "bi_abs",
        "pow" => "bi_y_pow",
        "divmod" => "bi_y_divmod",
        "map" => "bi_y_map",
        "filter" => "bi_y_filter",
        "bool" => "bi_y_bool",
        "any" => "bi_y_any",
        "all" => "bi_y_all",
        "list" => "bi_y_list",
        "tuple" => "bi_y_tuple",
        "set" => "bi_y_set",
        "dict" => "bi_y_dict",
        "sorted" => "bi_y_sorted",
        "sum" => "bi_y_sum",
        "min" => "bi_y_min",
        "max" => "bi_y_max",
        "reversed" => "bi_reverse",
        "enumerate" => "bi_y_enumerate",
        "zip" => "bi_y_zip",
        "math.sqrt" => "bi_sqrt",
        "math.floor" => "bi_floor",
        "math.ceil" => "bi_ceil",
        "input" => "bi_y_input",
        "parse_int" => "bi_y_parse_int",
        "parse_float" => "bi_y_parse_float",
        "exit" => "bi_y_exit",
        "upper" if method => "bi_upper",
        "lower" if method => "bi_lower",
        "strip" if method => "bi_trim",
        "split" if method => "bi_split",
        "join" if method => "bi_y_join",
        "replace" if method => "bi_replace",
        "startswith" if method => "bi_starts_with",
        "endswith" if method => "bi_ends_with",
        "find" if method => "bi_y_find",
        "rfind" if method => "bi_y_rfind",
        "rindex" if method => "bi_y_rindex",
        "union" if method => "bi_y_union",
        "intersection" if method => "bi_y_intersection",
        "difference" if method => "bi_y_difference",
        "symmetric_difference" if method => "bi_y_symmetric_difference",
        "copy" if method => "bi_y_copy",
        "append" if method => "bi_y_append",
        "insert" if method => "bi_y_insert",
        "index" if method => "bi_y_index",
        "count" if method => "bi_y_count",
        "setdefault" if method => "bi_y_setdefault",
        "update" if method => "bi_y_update",
        "extend" if method => "bi_y_extend",
        "pop" if method => "bi_y_pop",
        "clear" if method => "bi_y_clear",
        "reverse" if method => "bi_y_reverse",
        "remove" if method => "bi_y_remove",
        "sort" if method => "bi_y_sort",
        "get" if method => "bi_y_get",
        "keys" if method => "bi_y_keys",
        "values" if method => "bi_y_values",
        "items" if method => "bi_y_items",
        "add" if method => "bi_y_add",
        "discard" if method => "bi_y_discard",
        "potato" => "bi_potato",
        "potato_fact" => "bi_potato_fact",
        "spud" => "bi_spud",
        _ => return None,
    })
}

fn expr_names(e: &Expr, names: &mut BTreeSet<String>) {
    match &e.kind {
        ExprKind::Name(n) => {
            names.insert(n.clone());
        }
        ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) => expr_names(operand, names),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            obj: left,
            index: right,
        } => {
            expr_names(left, names);
            expr_names(right, names);
        }
        ExprKind::Attr { obj, .. } => expr_names(obj, names),
        ExprKind::Call { func, args, kwargs } => {
            expr_names(func, names);
            for a in args {
                expr_names(a, names);
            }
            for k in kwargs {
                expr_names(&k.value, names);
            }
        }
        ExprKind::List(es)
        | ExprKind::Tuple(es)
        | ExprKind::Set(es)
        | ExprKind::BoolOp { values: es, .. } => {
            for e in es {
                expr_names(e, names);
            }
        }
        ExprKind::Compare { first, rest, .. } => {
            expr_names(first, names);
            for e in rest {
                expr_names(e, names);
            }
        }
        ExprKind::IfExp { cond, then, other } => {
            expr_names(cond, names);
            expr_names(then, names);
            expr_names(other, names);
        }
        ExprKind::Lambda { params, body } => {
            let mut inner = BTreeSet::new();
            expr_names(body, &mut inner);
            for p in params {
                inner.remove(&p.name);
            }
            names.extend(inner);
        }
        _ => {}
    }
}

fn target_names(t: &Target, out: &mut Vec<String>) {
    match t {
        Target::Name(n, _) => out.push(n.clone()),
        Target::Tuple(ts, _) => {
            for t in ts {
                target_names(t, out)
            }
        }
    }
}

fn scalar_expr(e: &Expr, name: &str, param: &str) -> bool {
    match &e.kind {
        ExprKind::Int(_) => true,
        ExprKind::Name(n) => n == param,
        ExprKind::Binary { op, left, right } => {
            matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul)
                && scalar_expr(left, name, param)
                && scalar_expr(right, name, param)
        }
        ExprKind::Call { func, args, kwargs } => {
            matches!(&func.kind,ExprKind::Name(n) if n == name)
                && kwargs.is_empty()
                && args.len() == 1
                && scalar_expr(&args[0], name, param)
        }
        _ => false,
    }
}
fn scalar_block(b: &[Stmt], name: &str, param: &str) -> bool {
    !b.is_empty() && b.iter().all(|s| match &s.kind {
        StmtKind::Return(Some(e)) => scalar_expr(e,name,param),
        StmtKind::If{arms,otherwise} => arms.iter().all(|a|matches!(&a.cond.kind, ExprKind::Compare{first,ops,rest} if ops.len()==1 && matches!(ops[0],CmpOp::Lt|CmpOp::Le|CmpOp::Gt|CmpOp::Ge|CmpOp::Eq|CmpOp::Ne) && scalar_expr(first,name,param) && scalar_expr(&rest[0],name,param)) && scalar_block(&a.body,name,param)) && otherwise.as_ref().map_or(true,|b|scalar_block(b,name,param)),
        _=>false,
    })
}

/// B1 batteries (`os.path.join`, `re.sub`, ...): the dotted runtime name, when the root is a battery module.
fn battery_path(e: &Expr) -> Option<String> {
    fn go(e: &Expr, root: bool) -> Option<String> {
        match &e.kind {
            ExprKind::Name(n) if root => ["csv", "re", "os", "glob", "sys", "requests", "subprocess", "datetime", "plot", "hashlib", "base64", "uuid", "logging", "shutil", "tempfile", "collections", "itertools", "statistics", "functools", "heapq", "bisect", "operator"].contains(&n.as_str()).then(|| n.clone()),
            ExprKind::Attr { obj, name, .. } => Some(format!("{}.{name}", go(obj, true)?)),
            _ => None,
        }
    }
    go(e, false)
}
