//! Line-oriented, block-aware parser for PotatoLang 2.0 "Yukon".
//!
//! One statement per line. Blocks open with a keyword line (`if`, `while`, `for`, `repeat`,
//! `fn`, `test`) and close with `end`. After parsing, a checker makes sure every call goes to a
//! real function with the right number of arguments, and that `let` names never change.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;
use crate::builtins;
use crate::error::{codes, suggest, PResult, PotatoError};
use crate::lexer::{lex_line, StrPiece, Tok, Token};

/// Words that can never be used as a name.
pub const KEYWORDS: &[&str] = &[
    "let", "var", "fn", "ret", "if", "elif", "else", "end", "while", "for", "in", "repeat", "break", "continue", "test", "assert", "say", "write", "and",
    "or", "not", "true", "false", "nothing",
];

/// Deepest block nesting (`if` in `while` in `fn` ...) before E100.
pub const MAX_BLOCK_DEPTH: usize = 100;
/// Deepest expression nesting (brackets, unary chains, `^` chains) before E100.
pub const MAX_EXPR_DEPTH: usize = 256;

/// Calls that are statements, not values: they must sit on a line of their own.
pub const STATEMENT_CALLS: &[&str] = &["sleep", "exit", "clear", "remove"];

/// Words that can start a statement (used for "did you mean" hints).
pub const STATEMENT_WORDS: &[&str] = &[
    "let", "var", "fn", "ret", "if", "elif", "else", "end", "while", "for", "repeat", "break", "continue", "test", "assert", "say", "write", "sleep", "exit",
    "clear", "remove", "draw",
];

/// Names other languages (and PotatoLang 1.0) use for values: (name, PotatoLang's word).
const FOREIGN_VALUES: &[(&str, &str)] = &[("True", "true"), ("False", "false"), ("None", "nothing"), ("null", "nothing"), ("nil", "nothing"), ("yes", "true"), ("no", "false")];

struct Line {
    no: usize,
    toks: Vec<Token>,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Block {
    Top,
    If,
    Loop,
    Func,
    Test,
}

enum Closer {
    Eof,
    End,
    /// `elif cond`: the line and the tokens after `elif`.
    Elif(usize, Vec<Token>),
    /// `else`: the line.
    Else(usize),
}

/// What the program can already see: functions and globals from earlier REPL entries.
#[derive(Clone, Debug, Default)]
pub struct Known {
    /// name -> number of parameters.
    pub funcs: HashMap<String, usize>,
    /// name -> mutable (`var`)?
    pub globals: HashMap<String, bool>,
}

pub struct Parser {
    lines: Vec<Line>,
    pos: usize,
    loop_depth: usize,
    in_func: bool,
    in_test: bool,
    /// Calls to check once all functions are known: (name, arg count, line, col, len).
    calls: Vec<(String, usize, usize, usize, usize)>,
    funcs: Vec<Rc<FuncDef>>,
    tests: Vec<TestDef>,
    known: Known,
    /// Set when the last statement was a `fn` or `test` (kept apart, not in the block).
    skip_stmt: bool,
    /// line -> column of the declared name, for `let`/`var`/`for` lines (used by the checker).
    name_cols: HashMap<usize, usize>,
    total_lines: usize,
    last_line_len: usize,
    /// How many blocks are open around the current line.
    nesting: usize,
}

/// Parse a whole program.
pub fn parse_program(src: &str) -> PResult<Program> {
    parse_program_in(src, &Known::default())
}

/// Parse a program that may call functions defined earlier (used by the REPL).
pub fn parse_program_with(src: &str, known_funcs: &HashMap<String, usize>) -> PResult<Program> {
    parse_program_in(src, &Known { funcs: known_funcs.clone(), globals: HashMap::new() })
}

/// Parse a program that can see the functions and globals of earlier REPL entries.
pub fn parse_program_in(src: &str, known: &Known) -> PResult<Program> {
    let mut lines = Vec::new();
    let mut total_lines = 0;
    let mut last_line_len = 0;
    for (i, raw) in src.lines().enumerate() {
        let raw = raw.trim_end_matches('\r');
        total_lines = i + 1;
        last_line_len = raw.chars().count();
        let toks = lex_line(raw, i + 1, 0)?;
        if !toks.is_empty() {
            lines.push(Line { no: i + 1, toks, text: raw.to_string() });
        }
    }
    let mut p = Parser {
        lines,
        pos: 0,
        loop_depth: 0,
        in_func: false,
        in_test: false,
        calls: Vec::new(),
        funcs: Vec::new(),
        tests: Vec::new(),
        known: known.clone(),
        skip_stmt: false,
        name_cols: HashMap::new(),
        total_lines,
        last_line_len,
        nesting: 0,
    };
    let (stmts, _) = p.block(Block::Top, 0, "")?;

    let mut func_map = HashMap::new();
    for f in &p.funcs {
        func_map.insert(f.name.clone(), f.clone());
    }
    // Every call must go to a real function, with the right number of things.
    for (name, argc, line, col, len) in &p.calls {
        if let Some(f) = func_map.get(name) {
            if f.params.len() != *argc {
                return Err(PotatoError::syntax(*line, *col, *len, format!("'{}' wants {} but you gave it {}.", name, builtins::arity_text(f.params.len(), f.params.len()), argc))
                    .with_code(codes::ARITY)
                    .with_hint(format!("'{}' is defined on line {} with: {}", name, f.line, if f.params.is_empty() { "no parameters".into() } else { f.params.join(", ") })));
            }
        } else if let Some(n) = p.known.funcs.get(name) {
            if *n != *argc {
                return Err(PotatoError::syntax(*line, *col, *len, format!("'{}' wants {} but you gave it {}.", name, builtins::arity_text(*n, *n), argc)).with_code(codes::ARITY));
            }
        } else if let Some(b) = builtins::find(name) {
            if *argc < b.min || *argc > b.max {
                return Err(PotatoError::syntax(*line, *col, *len, format!("'{}' wants {} but you gave it {}.", name, builtins::arity_text(b.min, b.max), argc))
                    .with_code(codes::ARITY)
                    .with_hint(b.doc));
            }
        } else {
            let mut names: Vec<&str> = builtins::BUILTINS.iter().map(|b| b.name).collect();
            names.extend(func_map.keys().map(|s| s.as_str()));
            names.extend(p.known.funcs.keys().map(|s| s.as_str()));
            let mut err = PotatoError::syntax(*line, *col, *len, format!("There is no function called '{}'.", name)).with_code(codes::UNKNOWN_FUNCTION);
            if let Some(rename) = old_builtin(name) {
                err = err.with_hint(format!("In PotatoLang 2.0 this is called '{}'.", rename)).with_fix(*line, *col, *len, rename);
            } else if let Some(s) = suggest(name, names) {
                err = err.with_hint(format!("Did you mean '{}'?", s)).with_fix(*line, *col, *len, s);
            } else {
                err = err.with_hint(format!("Make one with:  fn {}(...) ... end", name));
            }
            return Err(err);
        }
    }

    let mut prog = Program { stmts, funcs: p.funcs, func_map, globals: Vec::new(), tests: p.tests };
    check_names(&prog, &p.known, &p.name_cols)?;

    let mut globals = Vec::new();
    declared_names(&prog.stmts, &mut globals);
    let mut assigned = Vec::new();
    assigned_names(&prog.stmts, &mut assigned);
    let bodies = prog.funcs.iter().cloned().chain(prog.tests.iter().map(|t| t.func.clone()));
    for f in bodies {
        let mut a = Vec::new();
        assigned_names(&f.body, &mut a);
        for n in a {
            if !f.locals.contains(&n) {
                assigned.push(n);
            }
        }
    }
    for n in assigned {
        if !globals.contains(&n) {
            globals.push(n);
        }
    }
    prog.globals = globals;
    Ok(prog)
}

/// 1.0 built-ins that have a different name in 2.0.
fn old_builtin(name: &str) -> Option<&'static str> {
    match name {
        "length" => Some("len"),
        "chips" => Some("chars"),
        "print" => Some("say"),
        _ => None,
    }
}

fn err_at(line: usize, t: &Token, msg: impl Into<String>) -> PotatoError {
    PotatoError::syntax(line, t.col, t.len, msg)
}

/// The span from the first to the last token, as (col, len).
fn span_of(toks: &[Token]) -> (usize, usize) {
    match (toks.first(), toks.last()) {
        (Some(a), Some(b)) => (a.col, b.end() - a.col),
        _ => (0, 0),
    }
}

impl Parser {
    fn line_text(&self, line: usize) -> &str {
        self.lines.iter().find(|l| l.no == line).map(|l| l.text.as_str()).unwrap_or("")
    }

    /// The source text covered by some tokens of a line.
    fn source_of(&self, line: usize, toks: &[Token]) -> String {
        let (col, len) = span_of(toks);
        self.line_text(line).chars().skip(col.saturating_sub(1)).take(len).collect()
    }

    fn block(&mut self, kind: Block, open_line: usize, open_word: &str) -> PResult<(Vec<Stmt>, Closer)> {
        if kind == Block::Top {
            return self.block_inner(kind, open_line, open_word);
        }
        if self.nesting >= MAX_BLOCK_DEPTH {
            return Err(PotatoError::syntax(open_line, 1, 1, format!("Blocks are nested more than {MAX_BLOCK_DEPTH} levels deep here."))
                .with_code(codes::SYNTAX)
                .with_hint("Move the inner blocks into a function."));
        }
        self.nesting += 1;
        let r = self.block_inner(kind, open_line, open_word);
        self.nesting -= 1;
        r
    }

    fn block_inner(&mut self, kind: Block, open_line: usize, open_word: &str) -> PResult<(Vec<Stmt>, Closer)> {
        let mut stmts = Vec::new();
        while self.pos < self.lines.len() {
            let idx = self.pos;
            let line_no = self.lines[idx].no;
            let toks = self.lines[idx].toks.clone();
            let first = &toks[0];

            if first.is_word("end") {
                self.pos += 1;
                if toks.len() > 1 {
                    let (c, l) = span_of(&toks[1..]);
                    return Err(PotatoError::syntax(line_no, c, l, "'end' stands alone on its line.").with_code(codes::UNEXPECTED).with_fix(line_no, first.end(), c + l - first.end(), ""));
                }
                if kind == Block::Top {
                    return Err(err_at(line_no, first, "This 'end' closes a block, but no block is open here.")
                        .with_code(codes::STRAY_CLOSER)
                        .with_hint("Every 'end' needs an if, while, for, repeat, fn or test above it. Is there one 'end' too many?"));
                }
                return Ok((stmts, Closer::End));
            }
            if first.is_word("elif") || first.is_word("else") {
                self.pos += 1;
                let w = first.word().unwrap();
                if kind != Block::If {
                    let hint = if kind == Block::Top {
                        "Is there an 'end' too early, closing the 'if' before it?".to_string()
                    } else {
                        format!("The block that is open here is the '{}' from line {}. Did you close the 'if' too early?", open_word, open_line)
                    };
                    return Err(err_at(line_no, first, format!("'{}' needs an 'if' right above it.", w)).with_code(codes::STRAY_CLOSER).with_hint(hint));
                }
                if w == "elif" {
                    return Ok((stmts, Closer::Elif(line_no, toks[1..].to_vec())));
                }
                if toks.len() > 1 {
                    if toks[1].is_word("if") {
                        return Err(PotatoError::syntax(line_no, first.col, toks[1].end() - first.col, "PotatoLang writes 'elif'.").with_code(codes::OLD_SYNTAX).with_fix(
                            line_no,
                            first.col,
                            toks[1].end() - first.col,
                            "elif",
                        ));
                    }
                    let (c, l) = span_of(&toks[1..]);
                    return Err(PotatoError::syntax(line_no, c, l, "Plain 'else' doesn't take a condition.").with_code(codes::UNEXPECTED).with_hint("Did you mean 'elif ...'?").with_fix(
                        line_no,
                        first.col,
                        first.len,
                        "elif",
                    ));
                }
                return Ok((stmts, Closer::Else(line_no)));
            }

            self.pos += 1;
            let stmt = self.statement(line_no, &toks)?;
            if self.skip_stmt {
                self.skip_stmt = false;
            } else {
                stmts.push(stmt);
            }
        }
        if kind != Block::Top {
            let what = match kind {
                Block::Func => "fn",
                _ => open_word,
            };
            return Err(PotatoError::syntax(open_line, 0, 0, format!("This '{}' never gets its 'end'. I read to the end of the file looking for it.", what))
                .with_code(codes::UNCLOSED)
                .with_hint(format!("Add 'end' after the last line that belongs inside the '{}'.", what))
                .with_fix(self.total_lines.max(1), self.last_line_len + 1, 0, "\nend"));
        }
        Ok((stmts, Closer::Eof))
    }

    fn body(&mut self, kind: Block, line: usize, word: &str) -> PResult<Vec<Stmt>> {
        let is_loop = kind == Block::Loop;
        if is_loop {
            self.loop_depth += 1;
        }
        let r = self.block(kind, line, word);
        if is_loop {
            self.loop_depth -= 1;
        }
        Ok(r?.0)
    }

    fn statement(&mut self, line: usize, toks: &[Token]) -> PResult<Stmt> {
        let kind = self.statement_kind(line, toks)?;
        Ok(Stmt { kind, line, col: toks[0].col })
    }

    fn expr_all(&mut self, line: usize, toks: &[Token], what: &str) -> PResult<Expr> {
        if toks.is_empty() {
            let (col, len) = self.after_line(line);
            return Err(PotatoError::syntax(line, col, len, format!("I expected {} here, but the line ends.", what)).with_code(codes::UNEXPECTED));
        }
        let mut ep = ExprParser { toks, i: 0, line, calls: &mut self.calls, depth: 0 };
        let e = ep.expr()?;
        if ep.i < toks.len() {
            let t = &toks[ep.i];
            let mut err = err_at(line, t, format!("I didn't expect {} here.", t.describe())).with_code(codes::UNEXPECTED);
            if t.is_sym("=") {
                err = err.with_code(codes::SINGLE_EQUALS).with_hint("Use '==' to compare things. A single '=' only changes a variable.").with_fix(line, t.col, 1, "==");
            } else if t.is_sym("..") {
                err = err.with_hint("Ranges (a..b) only go in for loops, like:  for i in 0..10   For a list, use range(a, b).");
            } else if t.is_word("of") {
                err = err.with_code(codes::OLD_SYNTAX).with_hint("PotatoLang 2.0 calls functions with brackets, like:  len(xs)");
            } else if let Tok::Ident(_) = t.tok {
                err = err.with_hint("If this is text, wrap it in quotes: \"like this\". Values are joined with ',' or an operator.");
            }
            return Err(err);
        }
        Ok(e)
    }

    /// (col, len) just past the end of a line, for "the line ends" problems.
    fn after_line(&self, line: usize) -> (usize, usize) {
        let n = self.line_text(line).trim_end().chars().count();
        (n + 1, 1)
    }

    /// Split tokens at the first top-level symbol `s` (not inside brackets).
    fn split_at_sym<'t>(toks: &'t [Token], s: &str) -> Option<(&'t [Token], &'t [Token], &'t Token)> {
        let mut depth = 0i32;
        for (i, t) in toks.iter().enumerate() {
            if t.is_sym("(") || t.is_sym("[") {
                depth += 1;
            } else if t.is_sym(")") || t.is_sym("]") {
                depth -= 1;
            } else if depth == 0 && t.is_sym(s) {
                return Some((&toks[..i], &toks[i + 1..], t));
            }
        }
        None
    }

    fn name_at(&self, line: usize, toks: &[Token], i: usize, what: &str) -> PResult<String> {
        match toks.get(i) {
            Some(t) => match &t.tok {
                Tok::Ident(n) => {
                    if KEYWORDS.contains(&n.as_str()) {
                        Err(err_at(line, t, format!("'{}' is a keyword, so it can't be used as {}.", n, what)).with_code(codes::RESERVED).with_hint(format!("Pick another name, like '{}_'.", n)))
                    } else {
                        Ok(n.clone())
                    }
                }
                _ => Err(err_at(line, t, format!("I expected {} here, but found {}.", what, t.describe())).with_code(codes::UNEXPECTED)),
            },
            None => {
                let (col, len) = self.after_line(line);
                Err(PotatoError::syntax(line, col, len, format!("I expected {} here, but the line ends.", what)).with_code(codes::UNEXPECTED))
            }
        }
    }

    fn target(&mut self, line: usize, toks: &[Token]) -> PResult<Target> {
        let name = self.name_at(line, toks, 0, "a variable name")?;
        let mut indexes = Vec::new();
        let mut i = 1;
        while i < toks.len() && toks[i].is_sym("[") {
            let mut depth = 0;
            let start = i + 1;
            let mut j = i;
            while j < toks.len() {
                if toks[j].is_sym("[") {
                    depth += 1;
                } else if toks[j].is_sym("]") {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                j += 1;
            }
            if j >= toks.len() {
                return Err(err_at(line, &toks[i], "This '[' never gets its ']'.").with_code(codes::UNEXPECTED));
            }
            indexes.push(self.expr_all(line, &toks[start..j], "a position")?);
            i = j + 1;
        }
        if i < toks.len() {
            return Err(err_at(line, &toks[i], format!("I expected a variable here, but found {} after it.", toks[i].describe())).with_code(codes::UNEXPECTED));
        }
        let last = toks.last().unwrap();
        Ok(Target { name, indexes, col: toks[0].col, len: last.end() - toks[0].col })
    }

    /// Find a top-level assignment operator, if this line is an assignment.
    fn assignment_split(toks: &[Token]) -> Option<usize> {
        if toks.len() < 2 || toks[0].word().is_none() {
            return None;
        }
        let mut depth = 0i32;
        for (i, t) in toks.iter().enumerate().skip(1) {
            if t.is_sym("[") {
                depth += 1;
            } else if t.is_sym("]") {
                depth -= 1;
            } else if depth == 0 {
                if t.is_sym("=") || t.is_sym("+=") || t.is_sym("-=") || t.is_sym("*=") || t.is_sym("/=") {
                    return Some(i);
                }
                // Only `name[...]` can come before the operator.
                if i == 1 || !toks[i - 1].is_sym("]") {
                    return None;
                }
            }
        }
        None
    }

    fn no_more(&self, line: usize, toks: &[Token], after: &str) -> PResult<()> {
        if toks.is_empty() {
            return Ok(());
        }
        let (c, l) = span_of(toks);
        Err(PotatoError::syntax(line, c, l, format!("Nothing else goes on the line after '{}'.", after)).with_code(codes::UNEXPECTED))
    }

    fn statement_kind(&mut self, line: usize, toks: &[Token]) -> PResult<StmtKind> {
        let first = &toks[0];
        let w = first.word().unwrap_or("");
        let rest = &toks[1..];

        // Assignment: x = 5, xs[0] = 1, score += 10.
        if !KEYWORDS.contains(&w) {
            if let Some(op_i) = Self::assignment_split(toks) {
                let target = self.target(line, &toks[..op_i])?;
                let value = self.expr_all(line, &toks[op_i + 1..], "a value")?;
                let op = match &toks[op_i].tok {
                    Tok::Sym("=") => return Ok(StmtKind::Assign { target, value }),
                    Tok::Sym("+=") => CompoundOp::AddTo,
                    Tok::Sym("-=") => CompoundOp::Sub,
                    Tok::Sym("*=") => CompoundOp::Mul,
                    _ => CompoundOp::Div,
                };
                return Ok(StmtKind::Compound { target, op, value });
            }
        }

        match w {
            "let" | "var" => {
                let name = self.name_at(line, toks, 1, "a variable name")?;
                self.name_cols.insert(line, toks[1].col);
                match toks.get(2) {
                    Some(t) if t.is_sym("=") => {}
                    Some(t) => {
                        return Err(err_at(line, t, format!("I expected '=' after '{} {}', but found {}.", w, name, t.describe())).with_code(codes::UNEXPECTED).with_hint(format!("Write it like:  {} {} = 10", w, name)))
                    }
                    None => {
                        let (col, len) = self.after_line(line);
                        return Err(PotatoError::syntax(line, col, len, format!("'{} {}' needs a starting value.", w, name))
                            .with_code(codes::UNEXPECTED)
                            .with_hint(format!("Write it like:  {} {} = nothing", w, name))
                            .with_fix(line, col, 0, " = nothing"));
                    }
                }
                let value = self.expr_all(line, &toks[3..], "a starting value")?;
                Ok(StmtKind::NewVar { name, value, mutable: w == "var" })
            }
            "say" | "write" => {
                let style = if w == "say" { PrintStyle::Normal } else { PrintStyle::NoNewline };
                let mut args = Vec::new();
                for piece in split_commas(rest) {
                    if piece.is_empty() {
                        return Err(err_at(line, first, "There is an empty spot between commas here.").with_code(codes::UNEXPECTED));
                    }
                    match self.expr_all(line, piece, "something to print") {
                        Ok(e) => args.push(e),
                        Err(e) => {
                            // Bare words: the classic `say hello world` mistake.
                            if piece.iter().all(|t| t.word().is_some()) && piece.len() > 1 {
                                let (c, l) = span_of(piece);
                                let words = piece.iter().map(|t| t.word().unwrap()).collect::<Vec<_>>().join(" ");
                                return Err(PotatoError::syntax(line, c, l, "I can't print these words because they aren't in quotes.")
                                    .with_code(codes::UNEXPECTED)
                                    .with_hint(format!("Wrap text in quotes: {} \"{}\"", w, words))
                                    .with_fix(line, c, l, crate::lexer::quote_text(&words)));
                            }
                            return Err(e);
                        }
                    }
                }
                Ok(StmtKind::Print { args, style })
            }
            "if" => {
                let cond = self.expr_all(line, rest, "a condition")?;
                let mut branches = Vec::new();
                let mut otherwise = None;
                let (body, mut closer) = self.block(Block::If, line, "if")?;
                branches.push((cond, body));
                loop {
                    match closer {
                        Closer::Elif(eline, after) => {
                            let c = self.expr_all(eline, &after, "a condition")?;
                            let (b, cl) = self.block(Block::If, eline, "elif")?;
                            branches.push((c, b));
                            closer = cl;
                        }
                        Closer::Else(eline) => {
                            let (b, cl) = self.block(Block::If, eline, "else")?;
                            match cl {
                                Closer::Elif(l2, _) | Closer::Else(l2) => {
                                    return Err(PotatoError::syntax(l2, 0, 0, "This comes after a plain 'else', so it can never run.")
                                        .with_code(codes::STRAY_CLOSER)
                                        .with_hint("Put the 'elif' branches before the final 'else'."));
                                }
                                _ => {}
                            }
                            otherwise = Some(b);
                            break;
                        }
                        _ => break,
                    }
                }
                Ok(StmtKind::If { branches, otherwise })
            }
            "while" => {
                let cond = self.expr_all(line, rest, "a condition")?;
                let body = self.body(Block::Loop, line, "while")?;
                Ok(StmtKind::While { cond, body })
            }
            "for" => {
                let var = self.name_at(line, toks, 1, "a name for the loop variable")?;
                self.name_cols.insert(line, toks[1].col);
                match toks.get(2) {
                    Some(t) if t.is_word("in") => {}
                    Some(t) if t.is_word("from") || t.is_word("each") => {
                        return Err(err_at(line, t, "PotatoLang 2.0 writes loops like:  for i in 0..10   or  for x in xs").with_code(codes::OLD_SYNTAX));
                    }
                    _ => return Err(err_at(line, first, "Write it like:  for i in 0..10   or  for x in xs").with_code(codes::UNEXPECTED)),
                }
                let r = &toks[3..];
                if let Some((a, b, dots)) = Self::split_at_sym(r, "..") {
                    if a.is_empty() || b.is_empty() {
                        return Err(err_at(line, dots, "A range needs a start and an end, like:  0..10").with_code(codes::UNEXPECTED));
                    }
                    let from = self.expr_all(line, a, "where the range starts")?;
                    let to = self.expr_all(line, b, "where the range ends")?;
                    let body = self.body(Block::Loop, line, "for")?;
                    return Ok(StmtKind::Count { var, from, to, body });
                }
                let iter = self.expr_all(line, r, "a list, text or range")?;
                let body = self.body(Block::Loop, line, "for")?;
                Ok(StmtKind::ForEach { var, iter, body })
            }
            "repeat" => {
                if rest.len() >= 2 && rest.last().map(|t| t.is_word("times")).unwrap_or(false) {
                    let t = rest.last().unwrap();
                    return Err(err_at(line, t, "PotatoLang 2.0 writes just:  repeat 3").with_code(codes::OLD_SYNTAX).with_fix(line, toks[toks.len() - 2].end(), t.end() - toks[toks.len() - 2].end(), ""));
                }
                let times = self.expr_all(line, rest, "how many times")?;
                let body = self.body(Block::Loop, line, "repeat")?;
                Ok(StmtKind::Repeat { times, body })
            }
            "break" | "continue" => {
                self.no_more(line, rest, w)?;
                if self.loop_depth == 0 {
                    return Err(err_at(line, first, format!("'{}' only works inside a loop, and this line isn't inside one.", w)).with_code(codes::OUTSIDE_LOOP));
                }
                Ok(if w == "break" { StmtKind::Break } else { StmtKind::Continue })
            }
            "fn" => self.function(line, toks),
            "ret" => {
                if !self.in_func {
                    let mut e = err_at(line, first, "'ret' only works inside a fn.").with_code(codes::OUTSIDE_FN);
                    e = e.with_hint(if self.in_test { "A test ends at its 'end'. To stop it early, put the rest in an 'if'." } else { "To stop the whole program, use exit()." });
                    return Err(e);
                }
                if rest.is_empty() {
                    Ok(StmtKind::Return(None))
                } else {
                    Ok(StmtKind::Return(Some(self.expr_all(line, rest, "a value to give back")?)))
                }
            }
            "test" => self.test_block(line, toks),
            "assert" => {
                let cond = self.expr_all(line, rest, "a condition")?;
                let src = self.source_of(line, rest);
                Ok(StmtKind::Assert { cond, src })
            }
            "draw" if rest.len() == 1 && rest[0].is_word("potato") => Ok(StmtKind::DrawPotato),
            _ if STATEMENT_CALLS.contains(&w) && rest.first().map(|t| t.is_sym("(")).unwrap_or(false) => self.statement_call(line, toks),
            _ => {
                if let Some(e) = self.old_syntax(line, toks) {
                    return Err(e);
                }
                if KEYWORDS.contains(&w) {
                    return Err(err_at(line, first, format!("'{}' can't start a line.", w)).with_code(codes::NOT_A_STATEMENT));
                }
                self.call_statement(line, toks)
            }
        }
    }

    fn function(&mut self, line: usize, toks: &[Token]) -> PResult<StmtKind> {
        let first = &toks[0];
        if self.nesting > 0 {
            return Err(err_at(line, first, "Functions have to be made at the top level, not inside another block.").with_code(codes::FUNCTION_DEF));
        }
        let name = self.name_at(line, toks, 1, "a function name")?;
        if builtins::find(&name).is_some() || STATEMENT_CALLS.contains(&name.as_str()) {
            return Err(err_at(line, &toks[1], format!("'{}' is a built-in, so a fn can't take its name.", name)).with_code(codes::FUNCTION_DEF).with_hint("Pick another name."));
        }
        if let Some(prev) = self.funcs.iter().find(|f| f.name == name) {
            return Err(err_at(line, &toks[1], format!("There is already a function called '{}' (line {}).", name, prev.line)).with_code(codes::FUNCTION_DEF));
        }
        let shape = || "Write it like:  fn greet(name, times)";
        match toks.get(2) {
            Some(t) if t.is_sym("(") => {}
            Some(t) => return Err(err_at(line, t, format!("I expected '(' after the function name, but found {}.", t.describe())).with_code(codes::UNEXPECTED).with_hint(shape())),
            None => {
                let (col, len) = self.after_line(line);
                return Err(PotatoError::syntax(line, col, len, "A fn needs brackets after its name, even with no parameters.").with_code(codes::UNEXPECTED).with_hint(shape()).with_fix(line, col, 0, "()"));
            }
        }
        let mut params: Vec<String> = Vec::new();
        let mut i = 3;
        let mut want_name = true;
        loop {
            let Some(t) = toks.get(i) else {
                let (col, len) = self.after_line(line);
                return Err(PotatoError::syntax(line, col, len, "This '(' never gets its ')'.").with_code(codes::UNEXPECTED).with_hint(shape()));
            };
            if t.is_sym(")") && (want_name && params.is_empty() || !want_name) {
                i += 1;
                break;
            }
            if want_name {
                let p = self.name_at(line, toks, i, "a parameter name")?;
                if params.contains(&p) {
                    return Err(err_at(line, t, format!("The parameter '{}' is listed twice.", p)).with_code(codes::DUPLICATE));
                }
                params.push(p);
                want_name = false;
            } else if t.is_sym(",") {
                want_name = true;
            } else if t.is_sym(":") {
                return Err(err_at(line, t, "Parameters don't have types yet.").with_code(codes::UNEXPECTED));
            } else {
                return Err(err_at(line, t, format!("I expected ',' or ')' here, but found {}.", t.describe())).with_code(codes::UNEXPECTED).with_hint(shape()));
            }
            i += 1;
        }
        self.no_more(line, &toks[i..], ")")?;
        self.in_func = true;
        let r = self.block(Block::Func, line, "fn");
        self.in_func = false;
        let (body, _) = r?;
        let mut locals = params.clone();
        declared_names(&body, &mut locals);
        self.funcs.push(Rc::new(FuncDef { name, params, body, locals, line }));
        // Functions are hoisted, so the definition itself is not kept as a statement.
        self.skip_stmt = true;
        Ok(StmtKind::Break)
    }

    fn test_block(&mut self, line: usize, toks: &[Token]) -> PResult<StmtKind> {
        let first = &toks[0];
        if self.nesting > 0 {
            return Err(err_at(line, first, "Tests have to be made at the top level, not inside another block.").with_code(codes::TEST_DEF));
        }
        let name = match toks.get(1).map(|t| &t.tok) {
            Some(Tok::Str(pieces)) if pieces.len() == 1 && matches!(pieces[0], StrPiece::Lit(_)) => match &pieces[0] {
                StrPiece::Lit(s) => s.clone(),
                _ => unreachable!(),
            },
            _ => return Err(err_at(line, first, "A test needs a name in plain text, like:  test \"adding works\"").with_code(codes::TEST_DEF)),
        };
        self.no_more(line, &toks[2..], "the test name")?;
        if let Some(prev) = self.tests.iter().find(|t| t.name == name) {
            return Err(err_at(line, &toks[1], format!("There is already a test called \"{}\" (line {}).", name, prev.line)).with_code(codes::TEST_DEF));
        }
        self.in_test = true;
        let r = self.block(Block::Test, line, "test");
        self.in_test = false;
        let (body, _) = r?;
        let mut locals = Vec::new();
        declared_names(&body, &mut locals);
        let func = Rc::new(FuncDef { name: format!("test \"{}\"", name), params: Vec::new(), body, locals, line });
        self.tests.push(TestDef { name, func, line });
        self.skip_stmt = true;
        Ok(StmtKind::Break)
    }

    /// `sleep(ms)`, `exit()`, `exit(code)`, `clear()`, `remove(xs, v)`.
    fn statement_call(&mut self, line: usize, toks: &[Token]) -> PResult<StmtKind> {
        let first = &toks[0];
        let w = first.word().unwrap();
        // The call must be the whole line.
        let mut depth = 0;
        let mut close = None;
        for (i, t) in toks.iter().enumerate().skip(1) {
            if t.is_sym("(") || t.is_sym("[") {
                depth += 1;
            } else if t.is_sym(")") || t.is_sym("]") {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
        }
        let Some(close) = close else {
            let (col, len) = self.after_line(line);
            return Err(PotatoError::syntax(line, col, len, "This '(' never gets its ')'.").with_code(codes::UNEXPECTED).with_fix(line, col, 0, ")"));
        };
        self.no_more(line, &toks[close + 1..], ")")?;
        let pieces = if close == 2 { Vec::new() } else { split_commas(&toks[2..close]) };
        let (min, max, shape) = match w {
            "sleep" => (1, 1, "sleep(ms)"),
            "exit" => (0, 1, "exit() or exit(code)"),
            "clear" => (0, 0, "clear()"),
            _ => (2, 2, "remove(xs, item)"),
        };
        if pieces.len() < min || pieces.len() > max {
            return Err(err_at(line, first, format!("'{}' wants {} but you gave it {}.", w, builtins::arity_text(min, max), pieces.len())).with_code(codes::ARITY).with_hint(format!("Write it like:  {}", shape)));
        }
        let mut args = Vec::new();
        for p in &pieces {
            args.push(self.expr_all(line, p, "a value")?);
        }
        Ok(match w {
            "sleep" => StmtKind::Sleep { amount: args.pop().unwrap() },
            "exit" => StmtKind::Exit(args.pop()),
            "clear" => StmtKind::ClearScreen,
            _ => {
                let value = args.pop().unwrap();
                let target = self.target(line, pieces[0]).map_err(|_| {
                    let (c, l) = span_of(pieces[0]);
                    PotatoError::syntax(line, c, l, "remove() needs a list variable first, like:  remove(sack, \"Russet\")").with_code(codes::UNEXPECTED)
                })?;
                StmtKind::Remove { value, target }
            }
        })
    }

    /// PotatoLang 1.0 habits (and other languages' habits) at the start of a line, with the
    /// 2.0 way to write them.
    fn old_syntax(&self, line: usize, toks: &[Token]) -> Option<PotatoError> {
        let first = &toks[0];
        let w = first.word()?;
        // `name(...)` is a call to a function of that name, unless it is another language's print.
        if is2_sym(toks, "(") && !matches!(w, "print" | "echo" | "puts" | "println") {
            return None;
        }
        let second = toks.get(1);
        let is2 = |s: &str| second.map(|t| t.is_word(s)).unwrap_or(false);
        let old = |msg: &str| PotatoError::syntax(line, first.col, first.len, msg.to_string()).with_code(codes::OLD_SYNTAX);
        let replace_first = |msg: &str, rep: &str| old(msg).with_fix(line, first.col, first.len, rep);
        let replace_two = |msg: &str, rep: &str| {
            let end = second.map(|t| t.end()).unwrap_or(first.end());
            PotatoError::syntax(line, first.col, end - first.col, msg.to_string()).with_code(codes::OLD_SYNTAX).with_fix(line, first.col, end - first.col, rep)
        };
        Some(match w {
            "new" if is2("var") => replace_two("PotatoLang 2.0 makes variables with 'let' (never changes) or 'var' (can change).", "var"),
            "print" if is2("to") && toks.get(2).map(|t| t.is_word("terminal")).unwrap_or(false) => {
                let end = toks[2].end();
                PotatoError::syntax(line, first.col, end - first.col, "PotatoLang 2.0 prints with 'say'.").with_code(codes::OLD_SYNTAX).with_fix(line, first.col, end - first.col, "say")
            }
            "print" | "echo" | "puts" | "println" | "console" => replace_first("PotatoLang prints with 'say'.", "say"),
            "yell" | "whisper" => old("PotatoLang 2.0 has one way to print: say. For capitals, write:  say upper(\"...\")"),
            "otherwise" if is2("if") => replace_two("PotatoLang 2.0 writes 'elif'.", "elif"),
            "otherwise" => replace_first("PotatoLang 2.0 writes 'else'.", "else"),
            "func" | "def" | "function" | "fun" => replace_first("PotatoLang 2.0 makes functions with 'fn'.", "fn"),
            "give" if is2("back") => replace_two("PotatoLang 2.0 writes 'ret'.", "ret"),
            "return" => replace_first("PotatoLang 2.0 writes 'ret'.", "ret"),
            "endfunc" | "endif" | "endwhile" | "endfor" | "endloop" | "endrepeat" | "endcount" | "done" | "fi" => replace_first("Every block closes with 'end'.", "end"),
            "stop" | "quit_loop" if toks.len() == 1 => replace_first("PotatoLang 2.0 writes 'break'.", "break"),
            "skip" if toks.len() == 1 => replace_first("PotatoLang 2.0 writes 'continue'.", "continue"),
            "loop" => {
                let end = toks.last().unwrap().end();
                PotatoError::syntax(line, first.col, end - first.col, "PotatoLang 2.0 writes a forever loop as 'while true'.").with_code(codes::OLD_SYNTAX).with_fix(line, first.col, end - first.col, "while true")
            }
            "count" if toks.get(2).map(|t| t.is_word("from")).unwrap_or(false) => old("PotatoLang 2.0 counts with:  for i in 1..11   (the end is not included)"),
            "set" => old("PotatoLang 2.0 changes variables with:  x = 5"),
            "add" => old("PotatoLang 2.0 adds with:  total += 1   (on a list, += puts the item on the end)"),
            "subtract" => old("PotatoLang 2.0 subtracts with:  total -= 1"),
            "call" => old("PotatoLang 2.0 calls functions with brackets:  greet(\"Spud\", 3)"),
            "ask" if !is2_sym(toks, "(") => old("PotatoLang 2.0 asks with:  let name = ask(\"Your name? \")   or ask_num(...) for a number"),
            "in" if is2("con") || is2("console") => old("PotatoLang 2.0 reads input with:  let x = ask(\"\")"),
            "sleep" | "nap" => old("PotatoLang 2.0 sleeps with:  sleep(1000)   (milliseconds)"),
            "exit" | "goodbye" if toks.len() == 1 => replace_first("PotatoLang 2.0 writes exit() or exit(code).", "exit()"),
            "exit" | "goodbye" => old("PotatoLang 2.0 writes exit() or exit(code)."),
            "clear" if is2("screen") => replace_two("PotatoLang 2.0 writes clear().", "clear()"),
            "const" => replace_first("PotatoLang makes a name that never changes with 'let'.", "let"),
            "elseif" | "elsif" => replace_first("PotatoLang 2.0 writes 'elif'.", "elif"),
            "foreach" => replace_first("PotatoLang 2.0 writes:  for x in xs", "for"),
            _ => return None,
        })
    }

    fn call_statement(&mut self, line: usize, toks: &[Token]) -> PResult<StmtKind> {
        let first = &toks[0];
        let word_hint = || -> Option<String> {
            let w = first.word()?;
            suggest(w, STATEMENT_WORDS.iter().copied()).map(|s| format!("Did you mean '{}'?", s))
        };
        let e = match self.expr_all(line, toks, "a statement") {
            Ok(e) => e,
            Err(err) => {
                if let Some(w) = first.word() {
                    if toks.len() > 1 && !toks[1].is_sym("(") && !toks[1].is_sym("[") && !matches!(toks[1].tok, Tok::Sym(_)) && err.code != codes::OLD_SYNTAX {
                        return Err(err_at(line, first, format!("I don't know a statement called '{}'.", w)).with_code(codes::NOT_A_STATEMENT).maybe_hint(word_hint()));
                    }
                }
                return Err(err);
            }
        };
        match &e.kind {
            ExprKind::Call(..) => Ok(StmtKind::Call(e)),
            _ => {
                let mut err = PotatoError::syntax(line, e.col, e.len, "This line works something out but doesn't do anything with it.").with_code(codes::NOT_A_STATEMENT);
                err = match word_hint() {
                    Some(h) if toks.len() == 1 => err.with_hint(h),
                    _ => err.with_hint("To show it, put 'say' in front. To keep it, use 'let name = ...'.").with_fix(line, e.col, 0, "say "),
                };
                Err(err)
            }
        }
    }
}

fn is2_sym(toks: &[Token], s: &str) -> bool {
    toks.get(1).map(|t| t.is_sym(s)).unwrap_or(false)
}

/// Split tokens on top-level commas.
fn split_commas(toks: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    if toks.is_empty() {
        return out;
    }
    let mut depth = 0i32;
    let mut start = 0;
    for (i, t) in toks.iter().enumerate() {
        if t.is_sym("(") || t.is_sym("[") {
            depth += 1;
        } else if t.is_sym(")") || t.is_sym("]") {
            depth -= 1;
        } else if depth == 0 && t.is_sym(",") {
            out.push(&toks[start..i]);
            start = i + 1;
        }
    }
    out.push(&toks[start..]);
    out
}

// ---------------------------------------------------------------------------------------------
// The name checker: `let` never changes, names are made once per scope, and you can only
// change a variable that exists.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DeclKind {
    Let,
    Var,
    Param,
    Loop,
}

#[derive(Clone, Copy, Debug)]
struct Decl {
    kind: DeclKind,
    line: usize,
    /// Column of the `let`/`var`/`for` keyword.
    col: usize,
}

type Scope = HashMap<String, Decl>;

fn collect_decls(stmts: &[Stmt], scope: &mut Scope, name_cols: &HashMap<usize, usize>) -> PResult<()> {
    for s in stmts {
        match &s.kind {
            StmtKind::NewVar { name, mutable, .. } => {
                let kind = if *mutable { DeclKind::Var } else { DeclKind::Let };
                match scope.get(name).copied() {
                    None => {
                        scope.insert(name.clone(), Decl { kind, line: s.line, col: s.col });
                    }
                    Some(d) if d.kind == DeclKind::Loop && kind == DeclKind::Var => {
                        scope.insert(name.clone(), Decl { kind, line: s.line, col: s.col });
                    }
                    Some(d) => {
                        let name_col = name_cols.get(&s.line).copied().unwrap_or(s.col + 4);
                        let what = match d.kind {
                            DeclKind::Param => "a parameter".to_string(),
                            DeclKind::Loop => format!("the loop variable on line {}", d.line),
                            _ => format!("made on line {}", d.line),
                        };
                        let mut e = PotatoError::syntax(s.line, name_col, name.chars().count(), format!("'{}' is already {}. A name is made once in each fn (or at the top level).", name, what))
                            .with_code(codes::DUPLICATE);
                        if d.kind == DeclKind::Var || d.kind == DeclKind::Param {
                            e = e.with_hint(format!("To change it, write:  {} = ...", name)).with_fix(s.line, s.col, name_col - s.col, "");
                        } else if d.kind == DeclKind::Let {
                            e = e.with_hint(format!("Make the first one a 'var' (line {}), and change it here with:  {} = ...", d.line, name));
                        } else {
                            e = e.with_hint("Pick another name.");
                        }
                        return Err(e);
                    }
                }
            }
            StmtKind::Count { var, body, .. } | StmtKind::ForEach { var, body, .. } => {
                match scope.get(var).copied() {
                    None => {
                        scope.insert(var.clone(), Decl { kind: DeclKind::Loop, line: s.line, col: s.col });
                    }
                    Some(d) if d.kind == DeclKind::Let => {
                        let name_col = name_cols.get(&s.line).copied().unwrap_or(s.col + 4);
                        return Err(PotatoError::syntax(s.line, name_col, var.chars().count(), format!("'{}' was made with 'let' on line {}, so a loop can't change it.", var, d.line))
                            .with_code(codes::ASSIGN_LET)
                            .with_hint("Give the loop variable its own name.")
                            .with_fix(d.line, d.col, 3, "var"));
                    }
                    Some(_) => {}
                }
                collect_decls(body, scope, name_cols)?;
            }
            StmtKind::If { branches, otherwise } => {
                for (_, b) in branches {
                    collect_decls(b, scope, name_cols)?;
                }
                if let Some(b) = otherwise {
                    collect_decls(b, scope, name_cols)?;
                }
            }
            StmtKind::While { body, .. } | StmtKind::Repeat { body, .. } => collect_decls(body, scope, name_cols)?,
            _ => {}
        }
    }
    Ok(())
}

fn check_assigns(stmts: &[Stmt], local: &Scope, global: Option<&Scope>, known: &Known) -> PResult<()> {
    for s in stmts {
        match &s.kind {
            StmtKind::Assign { target, .. } | StmtKind::Compound { target, .. } if target.indexes.is_empty() => {
                let name = &target.name;
                let decl = local.get(name).copied().or_else(|| global.and_then(|g| g.get(name).copied()));
                match decl {
                    Some(d) if d.kind == DeclKind::Let => {
                        return Err(PotatoError::syntax(s.line, target.col, target.len, format!("'{}' was made with 'let' (line {}), so it can't change.", name, d.line))
                            .with_code(codes::ASSIGN_LET)
                            .with_hint(format!("If it should change, make it with 'var' on line {}.", d.line))
                            .with_fix(d.line, d.col, 3, "var"));
                    }
                    Some(d) if d.kind == DeclKind::Loop => {
                        return Err(PotatoError::syntax(s.line, target.col, target.len, format!("'{}' is the loop variable from line {}, so it can't change.", name, d.line))
                            .with_code(codes::ASSIGN_LOOP_VAR)
                            .with_hint(format!("Copy it first:  var my_{} = {}", name, name)));
                    }
                    Some(_) => {}
                    None => match known.globals.get(name) {
                        Some(true) => {}
                        Some(false) => {
                            return Err(PotatoError::syntax(s.line, target.col, target.len, format!("'{}' was made with 'let', so it can't change.", name)).with_code(codes::ASSIGN_LET));
                        }
                        None => {
                            let mut e = PotatoError::syntax(s.line, target.col, target.len, format!("There is no variable called '{}' to change.", name)).with_code(codes::UNDECLARED);
                            let mut names: Vec<&str> = local.keys().map(|s| s.as_str()).collect();
                            if let Some(g) = global {
                                names.extend(g.keys().map(|s| s.as_str()));
                            }
                            names.extend(known.globals.keys().map(|s| s.as_str()));
                            if let Some(sug) = suggest(name, names) {
                                e = e.with_hint(format!("Did you mean '{}'?", sug)).with_fix(s.line, target.col, target.len, sug);
                            } else if matches!(s.kind, StmtKind::Assign { .. }) {
                                e = e.with_hint(format!("Make it first with:  var {} = ...", name)).with_fix(s.line, s.col, 0, "var ");
                            } else {
                                e = e.with_hint(format!("Make it first with:  var {} = 0", name));
                            }
                            return Err(e);
                        }
                    },
                }
            }
            StmtKind::Count { body, .. } | StmtKind::ForEach { body, .. } | StmtKind::While { body, .. } | StmtKind::Repeat { body, .. } => check_assigns(body, local, global, known)?,
            StmtKind::If { branches, otherwise } => {
                for (_, b) in branches {
                    check_assigns(b, local, global, known)?;
                }
                if let Some(b) = otherwise {
                    check_assigns(b, local, global, known)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Problems are reported in source order, whichever scope they are in.
fn check_names(prog: &Program, known: &Known, name_cols: &HashMap<usize, usize>) -> PResult<()> {
    let mut errors: Vec<PotatoError> = Vec::new();
    let mut top = Scope::new();
    if let Err(e) = collect_decls(&prog.stmts, &mut top, name_cols) {
        errors.push(e);
    }
    let mut scopes: Vec<(Scope, &Rc<FuncDef>)> = Vec::new();
    for f in prog.funcs.iter().chain(prog.tests.iter().map(|t| &t.func)) {
        let mut sc = Scope::new();
        for p in &f.params {
            sc.insert(p.clone(), Decl { kind: DeclKind::Param, line: f.line, col: 0 });
        }
        match collect_decls(&f.body, &mut sc, name_cols) {
            Ok(()) => scopes.push((sc, f)),
            Err(e) => errors.push(e),
        }
    }
    if errors.is_empty() {
        if let Err(e) = check_assigns(&prog.stmts, &top, None, known) {
            errors.push(e);
        }
        for (sc, f) in &scopes {
            if let Err(e) = check_assigns(&f.body, sc, Some(&top), known) {
                errors.push(e);
            }
        }
    }
    match errors.into_iter().min_by_key(|e| (e.line, e.col)) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

// ---------------------------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------------------------

/// Pratt-style expression parser over the tokens of one line.
pub struct ExprParser<'t, 'c> {
    toks: &'t [Token],
    i: usize,
    line: usize,
    calls: &'c mut Vec<(String, usize, usize, usize, usize)>,
    /// Open nested expressions (E100 past [`MAX_EXPR_DEPTH`]).
    depth: usize,
}

impl<'t, 'c> ExprParser<'t, 'c> {
    fn peek(&self) -> Option<&'t Token> {
        self.toks.get(self.i)
    }
    fn peek_at(&self, n: usize) -> Option<&'t Token> {
        self.toks.get(self.i + n)
    }
    fn mk(&self, kind: ExprKind, start_i: usize) -> Expr {
        let st = &self.toks[start_i.min(self.toks.len() - 1)];
        let end = &self.toks[(self.i.max(1) - 1).min(self.toks.len() - 1)];
        let len = (end.col + end.len).saturating_sub(st.col).max(1);
        Expr { kind, line: self.line, col: st.col, len }
    }
    fn eof_err(&self, what: &str) -> PotatoError {
        let (col, len) = match self.toks.last() {
            Some(t) => (t.col + t.len, 1),
            None => (0, 0),
        };
        let e = PotatoError::syntax(self.line, col, len, format!("I expected {} here, but the line ends.", what)).with_code(codes::UNEXPECTED);
        match self.toks.last() {
            Some(t) if t.is_sym("[") || t.is_sym("(") || t.is_sym(",") => {
                e.with_hint("Every statement has to fit on one line, so lists and calls can't continue on the next line. Build a long list with += instead.")
            }
            _ => e,
        }
    }

    pub fn expr(&mut self) -> PResult<Expr> {
        self.nested(Self::or)
    }

    /// Run `f` one nesting level deeper (E100 past [`MAX_EXPR_DEPTH`]).
    fn nested(&mut self, f: impl FnOnce(&mut Self) -> PResult<Expr>) -> PResult<Expr> {
        if self.depth >= MAX_EXPR_DEPTH {
            let col = self.peek().map_or(1, |t| t.col);
            return Err(PotatoError::syntax(self.line, col, 1, format!("This expression is nested more than {MAX_EXPR_DEPTH} levels deep."))
                .with_code(codes::SYNTAX)
                .with_hint("Split it into steps with 'let' names."));
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    fn or(&mut self) -> PResult<Expr> {
        let start = self.i;
        let mut left = self.and()?;
        while let Some(t) = self.peek() {
            if t.is_word("or") {
                self.i += 1;
                let right = self.and()?;
                left = self.mk(ExprKind::Or(Box::new(left), Box::new(right)), start);
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn and(&mut self) -> PResult<Expr> {
        let start = self.i;
        let mut left = self.not()?;
        while let Some(t) = self.peek() {
            if t.is_word("and") {
                self.i += 1;
                let right = self.not()?;
                left = self.mk(ExprKind::And(Box::new(left), Box::new(right)), start);
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn not(&mut self) -> PResult<Expr> {
        let start = self.i;
        if let Some(t) = self.peek() {
            if t.is_word("not") {
                self.i += 1;
                let inner = self.not()?;
                return Ok(self.mk(ExprKind::Not(Box::new(inner)), start));
            }
        }
        self.cmp()
    }

    fn cmp_op(&mut self) -> PResult<Option<BinOp>> {
        let Some(t) = self.peek() else { return Ok(None) };
        let op = match &t.tok {
            Tok::Sym("==") => BinOp::Eq,
            Tok::Sym("!=") => BinOp::Ne,
            Tok::Sym("<") => BinOp::Lt,
            Tok::Sym(">") => BinOp::Gt,
            Tok::Sym("<=") => BinOp::Le,
            Tok::Sym(">=") => BinOp::Ge,
            Tok::Ident(w) if w == "in" => BinOp::In,
            Tok::Ident(w) if w == "not" && self.peek_at(1).map(|t| t.is_word("in")).unwrap_or(false) => {
                self.i += 2;
                return Ok(Some(BinOp::NotIn));
            }
            Tok::Ident(w) if w == "is" => {
                let (len, rep) = if self.peek_at(1).map(|t| t.is_word("not")).unwrap_or(false) { (self.toks[self.i + 1].end() - t.col, "!=") } else { (t.len, "==") };
                return Err(PotatoError::syntax(self.line, t.col, len, format!("PotatoLang 2.0 compares with '{}'.", rep)).with_code(codes::OLD_SYNTAX).with_fix(self.line, t.col, len, rep));
            }
            _ => return Ok(None),
        };
        self.i += 1;
        Ok(Some(op))
    }

    fn cmp(&mut self) -> PResult<Expr> {
        let start = self.i;
        let left = self.add()?;
        if let Some(op) = self.cmp_op()? {
            let right = self.add()?;
            let e = self.mk(ExprKind::Binary(op, Box::new(left), Box::new(right)), start);
            let save = self.i;
            if let Some(op2) = self.cmp_op()? {
                let t = &self.toks[save];
                return Err(PotatoError::syntax(self.line, t.col, t.len, format!("Comparisons can't be chained like this ('{}' after '{}').", op2.symbol(), op.symbol()))
                    .with_code(codes::CHAINED)
                    .with_hint("Join them with 'and', like:  1 < x and x < 10"));
            }
            if let Some(t) = self.peek() {
                if t.is_sym("=") {
                    return Err(PotatoError::syntax(self.line, t.col, t.len, "A single '=' can't go here.").with_code(codes::SINGLE_EQUALS).with_hint("Use '==' to compare.").with_fix(self.line, t.col, 1, "=="));
                }
            }
            return Ok(e);
        }
        if let Some(t) = self.peek() {
            if t.is_sym("=") {
                return Err(PotatoError::syntax(self.line, t.col, t.len, "A single '=' can't go here.")
                    .with_code(codes::SINGLE_EQUALS)
                    .with_hint("Use '==' to compare. '=' only changes a variable.")
                    .with_fix(self.line, t.col, 1, "=="));
            }
        }
        Ok(left)
    }

    fn add(&mut self) -> PResult<Expr> {
        let start = self.i;
        let mut left = self.mul()?;
        while let Some(t) = self.peek() {
            let op = if t.is_sym("+") {
                BinOp::Add
            } else if t.is_sym("-") {
                BinOp::Sub
            } else {
                break;
            };
            self.i += 1;
            let right = self.mul()?;
            left = self.mk(ExprKind::Binary(op, Box::new(left), Box::new(right)), start);
        }
        Ok(left)
    }

    fn mul(&mut self) -> PResult<Expr> {
        let start = self.i;
        let mut left = self.unary()?;
        while let Some(t) = self.peek() {
            let op = if t.is_sym("*") {
                BinOp::Mul
            } else if t.is_sym("/") {
                BinOp::Div
            } else if t.is_sym("%") {
                BinOp::Mod
            } else {
                break;
            };
            self.i += 1;
            let right = self.unary()?;
            left = self.mk(ExprKind::Binary(op, Box::new(left), Box::new(right)), start);
        }
        Ok(left)
    }

    fn unary(&mut self) -> PResult<Expr> {
        self.nested(Self::unary_inner)
    }

    fn unary_inner(&mut self) -> PResult<Expr> {
        let start = self.i;
        if let Some(t) = self.peek() {
            if t.is_sym("-") {
                self.i += 1;
                let inner = self.unary()?;
                // Fold literal negatives so -9223372036854775808 style values and -5 stay simple.
                return Ok(match inner.kind {
                    ExprKind::Int(n) => self.mk(ExprKind::Int(-n), start),
                    ExprKind::Float(f) => self.mk(ExprKind::Float(-f), start),
                    _ => self.mk(ExprKind::Neg(Box::new(inner)), start),
                });
            }
            if t.is_sym("+") {
                return Err(err_at(self.line, t, "A '+' can't go in front of a value.").with_code(codes::UNEXPECTED).with_fix(self.line, t.col, 1, ""));
            }
        }
        self.pow()
    }

    fn pow(&mut self) -> PResult<Expr> {
        let start = self.i;
        let base = self.postfix()?;
        if let Some(t) = self.peek() {
            if t.is_sym("^") {
                self.i += 1;
                let exp = self.unary()?;
                return Ok(self.mk(ExprKind::Binary(BinOp::Pow, Box::new(base), Box::new(exp)), start));
            }
        }
        Ok(base)
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let start = self.i;
        let mut e = self.primary()?;
        while let Some(t) = self.peek() {
            if t.is_sym("[") {
                self.i += 1;
                let idx = self.expr()?;
                match self.peek() {
                    Some(t) if t.is_sym("]") => self.i += 1,
                    Some(t) => return Err(err_at(self.line, t, format!("I expected ']' here, but found {}.", t.describe())).with_code(codes::UNEXPECTED)),
                    None => return Err(self.eof_err("']'")),
                }
                e = self.mk(ExprKind::Index(Box::new(e), Box::new(idx)), start);
            } else {
                break;
            }
        }
        Ok(e)
    }

    fn args(&mut self, close: &str) -> PResult<Vec<Expr>> {
        let mut args = Vec::new();
        if let Some(t) = self.peek() {
            if t.is_sym(close) {
                self.i += 1;
                return Ok(args);
            }
        }
        loop {
            args.push(self.expr()?);
            match self.peek() {
                Some(t) if t.is_sym(",") => {
                    self.i += 1;
                    if let Some(t) = self.peek() {
                        if t.is_sym(close) {
                            return Err(err_at(self.line, t, "There is a comma with nothing after it.").with_code(codes::UNEXPECTED).with_fix(self.line, self.toks[self.i - 1].col, 1, ""));
                        }
                    }
                }
                Some(t) if t.is_sym(close) => {
                    self.i += 1;
                    return Ok(args);
                }
                Some(t) => return Err(err_at(self.line, t, format!("I expected ',' or '{}' here, but found {}.", close, t.describe())).with_code(codes::UNEXPECTED)),
                None => return Err(self.eof_err(&format!("'{}'", close))),
            }
        }
    }

    fn primary(&mut self) -> PResult<Expr> {
        let start = self.i;
        let t = match self.peek() {
            Some(t) => t,
            None => return Err(self.eof_err("a value")),
        };
        self.i += 1;
        let kind = match &t.tok {
            Tok::Int(n) => ExprKind::Int(*n),
            Tok::Float(f) => ExprKind::Float(*f),
            Tok::Str(pieces) => {
                if pieces.len() == 1 {
                    if let StrPiece::Lit(s) = &pieces[0] {
                        return Ok(self.mk(ExprKind::Text(s.clone()), start));
                    }
                }
                let mut parts = Vec::new();
                for p in pieces {
                    match p {
                        StrPiece::Lit(s) => parts.push(Expr { kind: ExprKind::Text(s.clone()), line: self.line, col: t.col, len: t.len }),
                        StrPiece::Code(code, col) => {
                            let toks = lex_line(code, self.line, col - 1)?;
                            if toks.is_empty() {
                                return Err(PotatoError::syntax(self.line, *col, 1, "These braces are empty.").with_code(codes::TEXT));
                            }
                            let mut sub = ExprParser { toks: &toks, i: 0, line: self.line, calls: self.calls, depth: self.depth };
                            let e = sub.expr()?;
                            if sub.i < toks.len() {
                                let bad = &toks[sub.i];
                                return Err(err_at(self.line, bad, format!("I didn't expect {} inside these braces.", bad.describe())).with_code(codes::UNEXPECTED));
                            }
                            parts.push(e);
                        }
                    }
                }
                ExprKind::Interp(parts)
            }
            Tok::Sym("(") => {
                let inner = self.expr()?;
                match self.peek() {
                    Some(t) if t.is_sym(")") => self.i += 1,
                    Some(t) => return Err(err_at(self.line, t, format!("I expected ')' here, but found {}.", t.describe())).with_code(codes::UNEXPECTED)),
                    None => return Err(self.eof_err("')'")),
                }
                return Ok(Expr { col: self.toks[start].col, len: self.mk(ExprKind::Nothing, start).len, ..inner });
            }
            Tok::Sym("[") => ExprKind::List(self.args("]")?),
            Tok::Ident(w) => match w.as_str() {
                "true" => ExprKind::Bool(true),
                "false" => ExprKind::Bool(false),
                "nothing" => ExprKind::Nothing,
                _ if KEYWORDS.contains(&w.as_str()) => {
                    return Err(err_at(self.line, t, format!("'{}' is a keyword and can't be used as a value here.", w)).with_code(codes::RESERVED));
                }
                _ => {
                    let is_call = self.peek().map(|n| n.is_sym("(")).unwrap_or(false);
                    if let Some((_, good)) = FOREIGN_VALUES.iter().find(|(bad, _)| bad == w) {
                        if !is_call && !matches!(w.as_str(), "yes" | "no") {
                            return Err(err_at(self.line, t, format!("PotatoLang writes '{}'.", good)).with_code(codes::OLD_SYNTAX).with_fix(self.line, t.col, t.len, *good));
                        }
                    }
                    if is_call {
                        if STATEMENT_CALLS.contains(&w.as_str()) {
                            return Err(err_at(self.line, t, format!("'{}()' is a statement, so it has to be on a line of its own.", w)).with_code(codes::STATEMENT_CALL));
                        }
                        self.i += 1;
                        let args = self.args(")")?;
                        self.calls.push((w.clone(), args.len(), self.line, t.col, t.len));
                        ExprKind::Call(w.clone(), args)
                    } else {
                        ExprKind::Var(w.clone())
                    }
                }
            },
            Tok::Sym(s) => return Err(err_at(self.line, t, format!("I expected a value here, but found '{}'.", s)).with_code(codes::UNEXPECTED)),
        };
        Ok(self.mk(kind, start))
    }
}
