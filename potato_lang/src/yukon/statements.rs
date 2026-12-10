//! F4: statement, block and annotation parsing on F3's token/expression interface.
use super::*;
use crate::error::diag::sort_diags;
#[path="../ffi/parser.rs"]
mod ffi;

/// Parse a whole Yukon file, recovering at logical lines and block boundaries. Valid independent
/// statements survive errors; invalid statements become `Error`. Check diagnostics before execution.
/// Fixes are verified against this whole-program parser before publication.
pub fn parse_program(src: &str, file: &str) -> (Program, Vec<Diag>) {
    let (program, mut diags) = parse_unchecked(src, file);
    verify_fixes(&mut diags, src, file, |s| parse_unchecked(s, file).1);
    (program, diags)
}

/// [`parse_program`] without fix verification: the same program and diagnostics, but fixes are
/// not re-parsed. Front ends that drop fixes (the sandbox) use it, and so does fix
/// verification itself, so a re-parse never verifies its own fixes again.
pub fn parse_program_unverified(src: &str, file: &str) -> (Program, Vec<Diag>) {
    parse_unchecked(src, file)
}

fn parse_unchecked(src: &str, file: &str) -> (Program, Vec<Diag>) {
    let lexed = lex(src, file);
    let lines: Vec<_> = src.split('\n').map(|s| s.strip_suffix('\r').unwrap_or(s)).collect();
    let mut tabs = lexed.tab_indent_lines;
    // Implicitly joined lines also forbid indentation tabs. A tab *inside* a multiline string
    // is literal data, however, and must not be rewritten as source indentation.
    for (i, text) in lines.iter().enumerate() {
        let line = i as u32 + 1;
        let prefix = text.chars().take_while(|c| matches!(c, ' ' | '\t' | '\x0c'));
        if prefix.clone().any(|c| c == '\t') && !tabs.contains(&line)
            && !lexed.tokens.iter().any(|t| matches!(t.tok, Tok::Str(..) | Tok::FStr(..)) && t.pos.line < line && t.pos.end_line >= line) {
            tabs.push(line);
        }
    }
    let mut f = Front {
        p: Parser::new(lexed.tokens, file),
        lines,
        tabs,
        frames: Vec::new(),
        symbol: None,
        hoisted: Vec::new(),
    };
    let (body, _) = f.suite(0, None, false);
    // Blank/comment-only tab-indented lines have no tokens, but still need E122.
    for line in f.tabs.clone() {
        if !f.p.diags.iter().any(|d| d.code == "E122" && d.at.as_ref().map(|a| a.line) == Some(line as usize)) {
            let text = f.lines.get(line as usize - 1).copied().unwrap_or("");
            let prefix: String = text.chars().take_while(|c| matches!(c, ' ' | '\t' | '\x0c')).collect();
            let at = Span::on_line(file, line as usize, 1, prefix.chars().count() + 1);
            f.report(Diag::new("E122", "tabs are not allowed in indentation").at(at.clone())
                .fix(Fix::machine("E122.spaces", "use spaces for indentation").edit(at, prefix.replace('\t', "    "))));
        }
    }
    let mut diags = lexed.diags;
    for d in f.p.diags {
        if d.code != "E122" && d.is_error() && diags.iter().any(|l| l.is_error() && l.at.as_ref().map(|a| a.line) == d.at.as_ref().map(|a| a.line)) { continue; }
        diags.push(d);
    }
    attach_source(&mut diags, src);
    sort_diags(&mut diags);
    (Program { body }, diags)
}

struct Front<'s, 'f> {
    p: Parser<'f>,
    lines: Vec<&'s str>,
    tabs: Vec<u32>,
    /// Canonical header indentation. Actual whitespace never determines scope by itself.
    frames: Vec<u32>,
    symbol: Option<String>,
    /// W-THREAD: `par_for` bodies become top-level functions placed before the statement.
    hoisted: Vec<Stmt>,
}

fn block_start(tok: &Tok) -> bool {
    matches!(tok, Tok::Kw(Kw::Fn | Kw::If | Kw::While | Kw::For | Kw::Test)) || matches!(tok, Tok::Name(n) if matches!(n.as_str(), "par_for" | "extern" | "export"))
}

fn assignment_target(e: &Expr, destructure: bool) -> bool {
    match &e.kind {
        ExprKind::Name(_) | ExprKind::Attr { .. } | ExprKind::Index { .. } => true,
        ExprKind::Tuple(xs) | ExprKind::List(xs) if destructure => !xs.is_empty() && xs.iter().all(|x| assignment_target(x, true)),
        _ => false,
    }
}

fn augmented(op: Op) -> Option<BinOp> {
    Some(match op {
        Op::PlusEq => BinOp::Add, Op::MinusEq => BinOp::Sub, Op::StarEq => BinOp::Mul,
        Op::SlashEq => BinOp::Div, Op::DSlashEq => BinOp::FloorDiv, Op::PercentEq => BinOp::Mod,
        Op::DStarEq => BinOp::Pow, Op::AtEq => BinOp::MatMul, Op::AmpEq => BinOp::BitAnd,
        Op::PipeEq => BinOp::BitOr, Op::CaretEq => BinOp::BitXor, Op::ShlEq => BinOp::Shl, Op::ShrEq => BinOp::Shr,
        _ => return None,
    })
}

impl Front<'_, '_> {
    fn report(&mut self, mut d: Diag) {
        if d.sym.is_none() { d.sym = self.symbol.clone(); }
        self.p.report(d);
    }
    fn line_end(&mut self) -> PResult<()> {
        if matches!(self.p.peek(), Tok::Newline) { self.p.advance(); Ok(()) }
        else if matches!(self.p.peek(), Tok::Eof) { Ok(()) }
        else { self.p.unexpected("the end of the line (one statement per line)") }
    }
    fn statement_end(&self) -> Pos {
        let mut i = self.p.i;
        while i > 0 && matches!(self.p.toks[i - 1].tok, Tok::Newline) { i -= 1; }
        if i > 0 { self.p.toks[i - 1].pos.end() } else { self.p.pos().start() }
    }
    fn name(&mut self) -> PResult<(String, Pos)> {
        if let Tok::Name(_) = self.p.peek() {
            let name = self.p.take_name();
            let pos = self.p.advance();
            Ok((name, pos))
        } else { self.p.unexpected("a name") }
    }
    fn expect_op(&mut self, op: Op) -> PResult<()> {
        if self.p.eat_op(op) { Ok(()) } else { self.p.unexpected(&format!("`{}`", op.text())) }
    }
    fn indent(&mut self, expected: u32) {
        let pos = self.p.pos();
        let text = self.lines.get(pos.line as usize - 1).copied().unwrap_or("");
        let prefix: String = text.chars().take_while(|c| matches!(c, ' ' | '\t' | '\x0c')).collect();
        if prefix == " ".repeat(expected as usize) { return; }
        let at = Span::on_line(self.p.file, pos.line as usize, 1, prefix.chars().count() + 1);
        self.report(Diag::new("E122", format!("indentation must be {} spaces here", expected)).at(at.clone())
            .expected(format!("{} spaces", expected)).found(format!("{}", prefix.escape_debug()))
            .fix(Fix::machine("E122.indent", "make indentation agree with `end`").edit(at, " ".repeat(expected as usize))));
    }

    /// Distinguish a dedented body line from missing `end`. A new sibling block/symbol is a
    /// recovery boundary; its closer cannot be borrowed by the current suite.
    fn closer_ahead(&self, indent: u32) -> bool {
        let mut depth = 0usize;
        for t in &self.p.toks[self.p.i..] {
            if !t.line_start { continue; }
            if matches!(t.tok, Tok::Kw(Kw::End)) {
                if depth == 0 { return t.pos.col - 1 == indent; }
                depth -= 1;
            } else if block_start(&t.tok) {
                if depth == 0 && t.pos.col - 1 <= indent { return false; }
                depth += 1;
            } else if depth == 0 && matches!(t.tok, Tok::Kw(Kw::Type | Kw::Elif | Kw::Else)) && t.pos.col - 1 <= indent { return false; }
        }
        false
    }
    /// Consecutive closers disambiguate a dedented end from a missing inner end.
    fn spare_closer(&self) -> bool {
        let mut ends = 0usize;
        for t in &self.p.toks[self.p.i..] {
            if !t.line_start { continue; }
            if !matches!(t.tok, Tok::Kw(Kw::End)) { break; }
            ends += 1;
        }
        ends >= self.frames.len()
    }
    /// An early/duplicate end cannot close this suite when a second boundary for the same suite
    /// follows without an intervening sibling. Remove the surplus line and keep its body in scope.
    fn later_boundary(&self, indent: u32, branches: bool) -> bool {
        let mut depth = 0usize;
        let mut next_line = false;
        for t in &self.p.toks[self.p.i..] {
            if matches!(t.tok, Tok::Newline) { next_line = true; }
            if !next_line || !t.line_start { continue; }
            let col = t.pos.col - 1;
            if matches!(t.tok, Tok::Kw(Kw::End)) {
                if depth == 0 { return col == indent; }
                depth -= 1;
            } else if depth == 0 && matches!(t.tok, Tok::Kw(Kw::Elif | Kw::Else)) {
                return branches && col == indent;
            } else if block_start(&t.tok) {
                if depth == 0 && col <= indent { return false; }
                depth += 1;
            } else if depth == 0 && col <= indent { return false; }
        }
        false
    }
    fn stray_closer(&mut self, pos: Pos, end: bool) {
        self.p.skip_line();
        let next = self.p.pos();
        let to = if next.line > pos.line { Pos::new(next.line, 1, next.line, 1) } else { next.start() };
        let from = Pos::new(pos.line, 1, pos.line, 1);
        self.report(Diag::new("E104", if end { "`end` has no matching block" } else { "branch has no open `if`" })
            .at(self.p.span(pos))
            .fix(Fix::machine("E104.remove", "remove the unmatched closing line").edit(self.p.span(from.to(to)), "")));
    }
    fn missing_end(&mut self, header: Pos, indent: u32) {
        let pos = self.p.pos();
        let eof = matches!(self.p.peek(), Tok::Eof);
        let at = if eof { pos.start() } else { Pos::new(pos.line, 1, pos.line, 1) };
        let code = if eof { "E103" } else { "E122" };
        let new = format!("{}{}end\n", if eof && pos.col != 1 { "\n" } else { "" }, " ".repeat(indent as usize));
        self.report(Diag::new(code, "block is missing `end`").at(self.p.span(header))
            .related(self.p.span(pos), "close the block before this line")
            .fix(Fix::machine(format!("{}.end", code), "insert the missing `end`").edit(self.p.span(at), new)));
    }

    /// Return (body, owns_boundary). False means an end was synthesized and the owner must leave
    /// the parent's next statement/closer untouched. True leaves an explicit end/branch unconsumed.
    fn suite(&mut self, indent: u32, header: Option<Pos>, branches: bool) -> (Block, bool) {
        let mut body = Vec::new();
        loop {
            while matches!(self.p.peek(), Tok::Newline) { self.p.advance(); }
            let pos = self.p.pos();
            match self.p.peek() {
                Tok::Eof => {
                    if let Some(h) = header { self.missing_end(h, indent - 4); }
                    return (body, false);
                }
                Tok::Kw(Kw::End | Kw::Elif | Kw::Else) if header.is_some() => {
                    let closer_indent = pos.col - 1;
                    let header_indent = indent - 4;
                    let branch = self.p.is_kw(Kw::Elif) || self.p.is_kw(Kw::Else);
                    if !branch && closer_indent >= header_indent && self.later_boundary(header_indent, branches) {
                        self.stray_closer(pos, true);
                        continue;
                    }
                    if closer_indent < header_indent && (branch || !self.spare_closer()) {
                        self.missing_end(header.unwrap(), header_indent);
                        return (body, false);
                    }
                    if branch && !branches {
                        self.report(Diag::new("E126", "only `if` blocks have `elif` or `else` arms").at(self.p.span(pos)));
                        self.p.skip_line();
                        continue;
                    }
                    self.indent(header_indent);
                    return (body, true);
                }
                Tok::Kw(Kw::End | Kw::Elif | Kw::Else) => {
                    let end = self.p.is_kw(Kw::End);
                    self.stray_closer(pos, end);
                    continue;
                }
                _ => {}
            }
            if let Some(h) = header {
                if pos.col - 1 < indent && !self.closer_ahead(indent - 4) {
                    self.missing_end(h, indent - 4);
                    return (body, false);
                }
            }
            self.indent(indent);
            let start_i = self.p.i;
            let header_end = self.p.toks[start_i..].iter().position(|t| matches!(t.tok, Tok::Newline)).map(|n| start_i + n).unwrap_or(self.p.toks.len() - 1);
            let was_block = block_start(self.p.peek());
            let diag_i = self.p.diags.len();
            match self.statement(indent) {
                Ok(stmt) => {
                    if self.frames.is_empty() { body.append(&mut self.hoisted); }
                    body.push(stmt)
                }
                Err(Stop) => {
                    self.hoisted.clear();
                    let failed_header = self.p.i <= header_end;
                    self.p.skip_line();
                    if was_block && failed_header && self.frames.len() < MAX_DEPTH as usize {
                        self.frames.push(indent);
                        let (_, mut owns) = self.suite(indent + 4, Some(pos), matches!(self.p.toks[start_i].tok, Tok::Kw(Kw::If)));
                        while owns && (self.p.is_kw(Kw::Elif) || self.p.is_kw(Kw::Else)) {
                            self.p.skip_line();
                            owns = self.suite(indent + 4, Some(pos), true).1;
                        }
                        if owns && self.p.is_kw(Kw::End) { self.p.skip_line(); }
                        self.frames.pop();
                    }
                    body.push(Stmt { kind: StmtKind::Error, pos: pos.to(self.statement_end()) });
                }
            }
            for d in &mut self.p.diags[diag_i..] {
                if d.sym.is_none() { d.sym = self.symbol.clone(); }
            }
            if self.p.i == start_i { self.p.skip_line(); }
        }
    }
    fn body(&mut self, indent: u32, header: Pos, branches: bool) -> PResult<(Block, bool)> {
        self.line_end()?;
        if self.frames.len() >= MAX_DEPTH as usize {
            self.report(Diag::new("E100", "blocks nested too deeply").at(self.p.span(header)));
            let mut depth = 1usize;
            while !matches!(self.p.peek(), Tok::Eof) {
                if self.p.tok().line_start {
                    if block_start(self.p.peek()) { depth += 1; }
                    if self.p.is_kw(Kw::End) {
                        depth -= 1;
                        if depth == 0 { self.p.skip_line(); break; }
                    }
                }
                self.p.advance();
            }
            return Ok((Vec::new(), false));
        }
        self.frames.push(indent);
        let body = self.suite(indent + 4, Some(header), branches);
        self.frames.pop();
        Ok(body)
    }
    fn end(&mut self, owns: bool) -> PResult<()> {
        if owns && self.p.eat_kw(Kw::End) { self.line_end()?; }
        Ok(())
    }
    fn arm_body(&mut self, indent: u32, header: Pos, branches: bool) -> (Block, bool) {
        match self.body(indent, header, branches) {
            Ok(body) => body,
            Err(Stop) => {
                // A malformed elif/else header still belongs to this if; keep its body and end
                // synchronized instead of handing indented statements to the parent suite.
                self.p.skip_line();
                self.frames.push(indent);
                let body = self.suite(indent + 4, Some(header), branches);
                self.frames.pop();
                body
            }
        }
    }

    fn statement(&mut self, indent: u32) -> PResult<Stmt> {
        let start = self.p.pos();
        let kind = match self.p.peek().clone() {
            Tok::Kw(Kw::Let | Kw::Var) => {
                let mutable = self.p.is_kw(Kw::Var);
                self.p.advance();
                let target = self.p.target_list()?;
                let annotation = if self.p.eat_op(Op::Colon) { Some(self.annotation()?) } else { None };
                self.expect_op(Op::Assign)?;
                let value = self.p.expr_list()?;
                self.line_end()?;
                StmtKind::Bind { mutable, target, annotation, value }
            }
            Tok::Name(n) if n == "extern" => return self.foreign_function(indent, start),
            Tok::Name(n) if n == "export" => return self.exported_function(indent, start),
            Tok::Kw(Kw::Fn) => return self.function(indent, start),
            Tok::Kw(Kw::Type) => {
                if !self.frames.is_empty() {
                    self.report(Diag::new("E126", "records must be declared at top level").at(self.p.span(start)));
                    return Err(Stop);
                }
                self.p.advance();
                let (name, name_pos) = self.name()?;
                let previous = self.symbol.replace(format!("type {}", name));
                let result = self.params(false);
                for d in &mut self.p.diags {
                    if d.sym.is_none() && d.at.as_ref().is_some_and(|a| a.line >= start.line as usize) { d.sym = self.symbol.clone(); }
                }
                self.symbol = previous;
                let fields = result?;
                self.line_end()?;
                StmtKind::Record { name, name_pos, fields }
            }
            Tok::Kw(Kw::If) => return self.if_stmt(indent, start),
            Tok::Kw(Kw::While) => {
                self.p.advance();
                let cond = self.p.expr()?;
                let (body, owns) = self.body(indent, start, false)?;
                self.end(owns)?;
                StmtKind::While { cond, body }
            }
            // W-THREAD: `par_for i in xs` ... `end` is `par_map(body_fn, xs)` with the body hoisted
            // into a top-level function of `i`: each iteration is isolated and sees the globals.
            Tok::Name(ref n) if n == "par_for" && matches!(self.p.peek_at(1), Tok::Name(_)) && matches!(self.p.peek_at(2), Tok::Kw(Kw::In)) => {
                return self.par_for(indent, start);
            }
            Tok::Kw(Kw::For) => {
                self.p.advance();
                let target = self.p.target_list()?;
                if !self.p.eat_kw(Kw::In) { return self.p.unexpected("`in`"); }
                let iter = self.p.expr_list()?;
                let (body, owns) = self.body(indent, start, false)?;
                self.end(owns)?;
                StmtKind::For { target, iter, body }
            }
            Tok::Kw(Kw::Test) => {
                if !self.frames.is_empty() {
                    self.report(Diag::new("E126", "tests must be declared at top level").at(self.p.span(start)));
                    return Err(Stop);
                }
                self.p.advance();
                let name_pos = self.p.pos();
                let name = match self.p.peek() { Tok::Str(value, _) => value.clone(), _ => return self.p.unexpected("a string test name") };
                self.p.advance();
                let previous = self.symbol.replace(format!("test {:?}", name));
                let result = self.body(indent, start, false);
                self.symbol = previous;
                let (body, owns) = result?;
                self.end(owns)?;
                StmtKind::Test { name, name_pos, body }
            }
            Tok::Kw(Kw::Assert) => {
                self.p.advance();
                let cond = self.p.expr()?;
                let message = if self.p.eat_op(Op::Comma) { Some(self.p.expr()?) } else { None };
                self.line_end()?;
                StmtKind::Assert { cond, message }
            }
            Tok::Kw(Kw::Return) => {
                self.p.advance();
                let value = if matches!(self.p.peek(), Tok::Newline | Tok::Eof) { None } else { Some(self.p.expr_list()?) };
                self.line_end()?;
                StmtKind::Return(value)
            }
            Tok::Kw(Kw::Break | Kw::Continue | Kw::Pass) => {
                let tok = self.p.peek().clone();
                self.p.advance(); self.line_end()?;
                match tok { Tok::Kw(Kw::Break) => StmtKind::Break, Tok::Kw(Kw::Continue) => StmtKind::Continue, _ => StmtKind::Pass }
            }
            Tok::Kw(Kw::Del) => {
                self.p.advance();
                let target = self.p.expr_list()?;
                if !delete_target(&target) { return self.bad_target(&target, "`del` needs an index or slice target"); }
                self.line_end()?;
                StmtKind::Del(target)
            }
            // I1: `import py "numpy" as np` is `let np = py_import("numpy")`.
            Tok::Kw(Kw::Import) if matches!(self.p.peek_at(1), Tok::Name(n) if n == "py") && matches!(self.p.peek_at(2), Tok::Str(..)) => {
                self.p.advance();
                let py_pos = self.p.advance();
                let module = match self.p.peek().clone() { Tok::Str(v, _) => v, _ => unreachable!() };
                let str_pos = self.p.advance();
                let (alias, alias_pos) = if matches!(self.p.peek(), Tok::Name(n) if n == "as") {
                    self.p.advance();
                    self.name()?
                } else {
                    let base = module.rsplit('.').next().unwrap_or("").to_string();
                    (base, str_pos)
                };
                self.line_end()?;
                let whole = Pos::new(py_pos.line, py_pos.col, str_pos.end_line, str_pos.end_col);
                let func = Expr { kind: ExprKind::Name("py_import".into()), pos: py_pos };
                let arg = Expr { kind: ExprKind::Str { value: module, quote: Quote::Double }, pos: str_pos };
                let value = Expr { kind: ExprKind::Call { func: Box::new(func), args: vec![arg], kwargs: vec![] }, pos: whole };
                StmtKind::Bind { mutable: false, target: Target::Name(alias, alias_pos), annotation: None, value }
            }
            Tok::Kw(Kw::Import) => {
                self.p.advance();
                let (name, name_pos) = self.name()?;
                self.line_end()?;
                StmtKind::Import { name, name_pos }
            }
            Tok::Name(ref n) if n == "draw" && matches!(self.p.peek_at(1), Tok::Name(n) if n == "potato") => {
                self.p.advance(); self.p.advance(); self.line_end()?;
                StmtKind::DrawPotato
            }
            _ => {
                let target = self.p.expr_list()?;
                if self.p.eat_op(Op::Assign) {
                    if !assignment_target(&target, true) { return self.bad_target(&target, "invalid assignment target"); }
                    let value = self.p.expr_list()?;
                    self.line_end()?;
                    StmtKind::Assign { target, value }
                } else if let Tok::Op(op) = self.p.peek() {
                    if let Some(op) = augmented(*op) {
                        self.p.advance();
                        if !assignment_target(&target, false) { return self.bad_target(&target, "augmented assignment needs one name, field or index"); }
                        let value = self.p.expr_list()?;
                        self.line_end()?;
                        StmtKind::AugAssign { target, op, value }
                    } else { self.line_end()?; StmtKind::Expr(target) }
                } else {
                    self.line_end()?;
                    if let ExprKind::Call { func, args, kwargs } = &target.kind {
                        if matches!(&func.kind, ExprKind::Name(n) if n == "fail") && args.len() == 1 && kwargs.is_empty() { StmtKind::Fail(args[0].clone()) }
                        else { StmtKind::Expr(target) }
                    } else { StmtKind::Expr(target) }
                }
            }
        };
        Ok(Stmt { kind, pos: start.to(self.statement_end()) })
    }
    /// W-THREAD: `par_for i in xs` ... `end` is `par_map(body_fn, xs)` with the body hoisted
    /// into a top-level function of `i`: each iteration is isolated and sees the globals.
    #[inline(never)]
    fn par_for(&mut self, indent: u32, start: Pos) -> PResult<Stmt> {
        let kw = self.p.advance();
        let (var, var_pos) = self.name()?;
        self.p.advance();
        let iter = self.p.expr_list()?;
        let (body, owns) = self.body(indent, start, false)?;
        self.end(owns)?;
        let fname = format!("__par_for_{}_{}", start.line, start.col);
        let param = Param { name: var, name_pos: var_pos, mutable: false, annotation: None, default: None, pos: var_pos };
        let end = self.statement_end();
        self.hoisted.push(Stmt { kind: StmtKind::Fn { name: fname.clone(), name_pos: kw.to(iter.pos), params: vec![param], returns: None, body }, pos: start.to(end) });
        let callee = Expr::new(ExprKind::Name("par_map".into()), kw);
        let f = Expr::new(ExprKind::Name(fname), kw.to(var_pos));
        let call = Expr::new(ExprKind::Call { func: Box::new(callee), args: vec![f, iter], kwargs: vec![] }, start.to(end));
        Ok(Stmt { kind: StmtKind::Expr(call), pos: start.to(end) })
    }
    fn bad_target<T>(&mut self, target: &Expr, msg: &str) -> PResult<T> {
        self.report(Diag::new("E101", msg).at(self.p.span(target.pos))); Err(Stop)
    }
    fn function(&mut self, indent: u32, start: Pos) -> PResult<Stmt> {
        if !self.frames.is_empty() {
            self.report(Diag::new("E126", "named functions must be declared at top level").at(self.p.span(start)).hint("use a lambda for a local function"));
            return Err(Stop);
        }
        self.p.advance();
        let (name, name_pos) = self.name()?;
        let previous = self.symbol.replace(format!("fn {}", name));
        let result = (|| {
            let params = self.params(true)?;
            let returns = if self.p.eat_op(Op::Arrow) { Some(self.annotation()?) } else { None };
            let (body, owns) = self.body(indent, start, false)?;
            self.end(owns)?;
            Ok(Stmt { kind: StmtKind::Fn { name, name_pos, params, returns, body }, pos: start.to(self.statement_end()) })
        })();
        for d in &mut self.p.diags {
            if d.sym.is_none() && d.at.as_ref().is_some_and(|a| a.line >= start.line as usize) { d.sym = self.symbol.clone(); }
        }
        self.symbol = previous;
        result
    }
    fn if_stmt(&mut self, indent: u32, start: Pos) -> PResult<Stmt> {
        self.p.advance();
        let cond = self.p.expr()?;
        let pos = start.to(self.p.prev_end());
        let (body, mut owns) = self.body(indent, start, true)?;
        let mut arms = vec![IfArm { cond, body, pos }];
        while owns && self.p.eat_kw(Kw::Elif) {
            let arm_start = self.p.toks[self.p.i - 1].pos;
            let cond = match self.p.expr() {
                Ok(cond) => cond,
                Err(Stop) => {
                    self.p.skip_line();
                    self.frames.push(indent);
                    let (body, boundary) = self.suite(indent + 4, Some(start), true);
                    self.frames.pop();
                    owns = boundary;
                    arms.push(IfArm { cond: Expr::new(ExprKind::Error, arm_start), body, pos: arm_start });
                    continue;
                }
            };
            let pos = arm_start.to(self.p.prev_end());
            let (body, boundary) = self.arm_body(indent, start, true);
            owns = boundary;
            arms.push(IfArm { cond, body, pos });
        }
        let otherwise = if owns && self.p.eat_kw(Kw::Else) {
            let (body, boundary) = self.arm_body(indent, start, false);
            owns = boundary;
            Some(body)
        } else { None };
        self.end(owns)?;
        Ok(Stmt { kind: StmtKind::If { arms, otherwise }, pos: start.to(self.statement_end()) })
    }
    fn params(&mut self, mutable_allowed: bool) -> PResult<Vec<Param>> {
        let open = self.p.pos();
        self.expect_op(Op::LParen)?;
        let mut params: Vec<Param> = Vec::new();
        let mut saw_default = false;
        while !self.p.is_op(Op::RParen) {
            let start = self.p.pos();
            let mutable = mutable_allowed && self.p.eat_kw(Kw::Var);
            let (name, name_pos) = self.name()?;
            if params.iter().any(|p| p.name == name) {
                self.report(Diag::new("E129", format!("{} `{}` appears twice", if mutable_allowed { "parameter" } else { "field" }, name)).at(self.p.span(name_pos)));
            }
            let annotation = if self.p.eat_op(Op::Colon) { Some(self.annotation()?) } else { None };
            let default = if self.p.eat_op(Op::Assign) { Some(self.p.expr()?) } else { None };
            if default.is_none() && saw_default { self.report(Diag::new("E101", "a required parameter cannot follow a default parameter").at(self.p.span(name_pos))); }
            saw_default |= default.is_some();
            params.push(Param { name, name_pos, mutable, annotation, default, pos: start.to(self.p.prev_end()) });
            if !self.p.eat_op(Op::Comma) { break; }
        }
        self.p.close(Op::RParen, open)?;
        Ok(params)
    }
    fn annotation(&mut self) -> PResult<Type> {
        self.p.enter()?;
        let r = (|| {
            let first = self.type_atom()?;
            if !self.p.is_op(Op::Pipe) { return Ok(first); }
            let start = first.pos;
            let mut types = vec![first];
            while self.p.eat_op(Op::Pipe) { types.push(self.type_atom()?); }
            Ok(Type { kind: TypeKind::Union(types), pos: start.to(self.p.prev_end()) })
        })();
        self.p.leave(); r
    }
    fn type_atom(&mut self) -> PResult<Type> {
        let start = self.p.pos();
        let kind = if self.p.eat_kw(Kw::None) { TypeKind::None }
        else if self.p.eat_kw(Kw::Fn) {
            let open = self.p.pos();
            self.expect_op(Op::LParen)?;
            let mut params = Vec::new();
            while !self.p.is_op(Op::RParen) {
                params.push(self.annotation()?);
                if !self.p.eat_op(Op::Comma) { break; }
            }
            self.p.close(Op::RParen, open)?;
            self.expect_op(Op::Arrow)?;
            TypeKind::Fn { params, returns: Box::new(self.annotation()?) }
        } else if self.p.eat_op(Op::LParen) {
            let ty = self.annotation()?;
            self.p.close(Op::RParen, start)?;
            return Ok(Type { pos: start.to(self.p.prev_end()), ..ty });
        } else {
            let (name, _) = self.name()?;
            if name == "tensor" {
                let mut dtype = None;
                let mut shape = None;
                if self.p.eat_op(Op::LBrack) {
                    dtype = Some(Box::new(self.annotation()?));
                    if self.p.eat_op(Op::Comma) { shape = Some(self.shape()?); }
                    self.p.close(Op::RBrack, start)?;
                }
                TypeKind::Tensor { dtype, shape }
            } else if self.p.eat_op(Op::LBrack) {
                let mut args = Vec::new();
                while !self.p.is_op(Op::RBrack) {
                    args.push(self.annotation()?);
                    if !self.p.eat_op(Op::Comma) { break; }
                }
                self.p.close(Op::RBrack, start)?;
                TypeKind::Apply { name, args }
            } else { TypeKind::Name(name) }
        };
        Ok(Type { kind, pos: start.to(self.p.prev_end()) })
    }
    fn shape(&mut self) -> PResult<Vec<Dim>> {
        let open = self.p.pos();
        self.expect_op(Op::LParen)?;
        let mut dims = Vec::new();
        while !self.p.is_op(Op::RParen) {
            let pos = self.p.pos();
            let kind = match self.p.peek() {
                Tok::Int(n) if *n <= i64::MAX as u64 => DimKind::Fixed(*n as i64), Tok::Name(n) if n == "_" => DimKind::Any,
                Tok::Name(n) => DimKind::Name(n.clone()), Tok::Op(Op::Ellipsis) => DimKind::Ellipsis,
                _ => return self.p.unexpected("a fixed, named, `_` or `...` dimension"),
            };
            self.p.advance(); dims.push(Dim { kind, pos });
            if !self.p.eat_op(Op::Comma) { break; }
        }
        self.p.close(Op::RParen, open)?; Ok(dims)
    }
}

fn delete_target(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Index { .. } => true,
        ExprKind::Tuple(xs) if !xs.is_empty() => xs.iter().all(delete_target),
        _ => false,
    }
}
