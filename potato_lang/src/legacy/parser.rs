//! The 1.0 "Russet" parser, kept only for `potato migrate`.

use std::collections::HashMap;
use std::rc::Rc;

use super::ast::*;
use super::builtins;
use crate::error::{suggest, PResult, PotatoError};
use super::lexer::{lex_line, StrPiece, Tok, Token};

/// Words that can never be used as a variable name.
pub const RESERVED: &[&str] = &["true", "false", "yes", "no", "nothing", "and", "or", "not", "is", "in", "of", "to", "from", "by", "with", "into", "as"];

/// Words that can start a statement (used for "did you mean" hints).
pub const STATEMENT_WORDS: &[&str] = &[
    "print", "say", "yell", "whisper", "write", "new", "set", "add", "subtract", "remove", "if", "otherwise", "else", "while", "loop", "repeat", "count",
    "for", "stop", "break", "quit_loop", "skip", "continue", "func", "endfunc", "end", "give", "return", "call", "in", "ask", "sleep", "nap", "clear",
    "draw", "exit", "goodbye",
];

struct Line {
    no: usize,
    toks: Vec<Token>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Block {
    Top,
    If,
    LegacyLoop,
    Loop,
    Func,
}

enum Closer {
    Eof,
    End,
    /// `otherwise` / `else` / `otherwise if ...`, carrying the line's tokens after the word.
    Otherwise(usize, Vec<Token>),
}

pub struct Parser {
    lines: Vec<Line>,
    pos: usize,
    loop_depth: usize,
    in_func: bool,
    /// Calls to check once all functions are known: (name, arg count, line, col, len).
    calls: Vec<(String, usize, usize, usize, usize)>,
    funcs: Vec<Rc<FuncDef>>,
    /// Functions that already exist (REPL sessions): name -> param count.
    known_funcs: HashMap<String, usize>,
    /// Set when the last statement was a `func` definition (it is hoisted, not kept in the block).
    skip_stmt: bool,
    /// How many blocks are open around the current line.
    nesting: usize,
}

/// Parse a whole program.
pub fn parse_program(src: &str) -> PResult<Program> {
    parse_program_with(src, &HashMap::new())
}

/// Parse a program that may call functions defined earlier (used by the REPL).
pub fn parse_program_with(src: &str, known_funcs: &HashMap<String, usize>) -> PResult<Program> {
    let mut lines = Vec::new();
    for (i, raw) in src.lines().enumerate() {
        let toks = lex_line(raw.trim_end_matches('\r'), i + 1, 0)?;
        if !toks.is_empty() {
            lines.push(Line { no: i + 1, toks });
        }
    }
    let mut p = Parser { lines, pos: 0, loop_depth: 0, in_func: false, calls: Vec::new(), funcs: Vec::new(), known_funcs: known_funcs.clone(), skip_stmt: false, nesting: 0 };
    let (stmts, _) = p.block(Block::Top, 0, "")?;

    let mut func_map = HashMap::new();
    for f in &p.funcs {
        func_map.insert(f.name.clone(), f.clone());
    }
    // Every call must go to a real function, with the right number of things.
    for (name, argc, line, col, len) in &p.calls {
        if let Some(f) = func_map.get(name) {
            if f.params.len() != *argc {
                return Err(PotatoError::syntax(
                    *line,
                    *col,
                    *len,
                    format!("'{}' wants {} but you gave it {}.", name, builtins::arity_text(f.params.len(), f.params.len()), argc),
                )
                .with_hint(format!("'{}' is defined on line {} with: {}", name, f.line, if f.params.is_empty() { "no parameters".into() } else { f.params.join(", ") })));
            }
        } else if let Some(n) = p.known_funcs.get(name) {
            if *n != *argc {
                return Err(PotatoError::syntax(*line, *col, *len, format!("'{}' wants {} but you gave it {}.", name, builtins::arity_text(*n, *n), argc)));
            }
        } else if let Some(b) = builtins::find(name) {
            if *argc < b.min || *argc > b.max {
                return Err(PotatoError::syntax(*line, *col, *len, format!("'{}' wants {} but you gave it {}.", name, builtins::arity_text(b.min, b.max), argc))
                    .with_hint(b.doc));
            }
        } else {
            let mut names: Vec<&str> = builtins::BUILTINS.iter().map(|b| b.name).collect();
            names.extend(func_map.keys().map(|s| s.as_str()));
            names.extend(p.known_funcs.keys().map(|s| s.as_str()));
            let hint = match suggest(name, names) {
                Some(s) => format!("Did you mean '{}'?", s),
                None => format!("Make one with:  func {} ...  end", name),
            };
            return Err(PotatoError::syntax(*line, *col, *len, format!("There is no function called '{}'.", name)).with_hint(hint));
        }
    }

    let mut globals = Vec::new();
    declared_names(&stmts, &mut globals);
    let mut assigned = Vec::new();
    assigned_names(&stmts, &mut assigned);
    for f in &p.funcs {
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
    Ok(Program { stmts, funcs: p.funcs, func_map, globals })
}

fn err_at(line: usize, t: &Token, msg: impl Into<String>) -> PotatoError {
    PotatoError::syntax(line, t.col, t.len, msg)
}

/// Strip an optional trailing `then`, `do` or `{` from a block-opening line.
fn strip_opener(toks: &[Token]) -> &[Token] {
    if let Some(last) = toks.last() {
        if last.is_word("then") || last.is_word("do") || last.is_sym("{") {
            return &toks[..toks.len() - 1];
        }
    }
    toks
}

fn is_closer(toks: &[Token]) -> bool {
    let first = &toks[0];
    if first.is_sym("}") {
        return toks.len() == 1;
    }
    if let Some(w) = first.word() {
        if w == "end" {
            return toks.len() == 1 || (toks.len() == 2 && toks[1].word().is_some());
        }
        if toks.len() == 1 && matches!(w, "endfunc" | "endif" | "endwhile" | "endloop" | "endrepeat" | "endfor" | "endcount") {
            return true;
        }
    }
    false
}

impl Parser {
    fn block(&mut self, kind: Block, open_line: usize, open_word: &str) -> PResult<(Vec<Stmt>, Closer)> {
        if kind == Block::Top {
            return self.block_inner(kind, open_line, open_word);
        }
        if self.nesting >= crate::parser::MAX_BLOCK_DEPTH {
            return Err(PotatoError::syntax(open_line, 1, 1, format!("Blocks are nested more than {} levels deep here.", crate::parser::MAX_BLOCK_DEPTH))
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

            // Closers.
            if is_closer(&toks) {
                self.pos += 1;
                if kind == Block::Top {
                    return Err(err_at(line_no, first, "This closes a block, but no block is open here.")
                        .with_hint("Every '}' or 'end' needs an if, while, loop, repeat, count, for each or func above it."));
                }
                if first.is_word("endfunc") && kind != Block::Func {
                    return Err(err_at(line_no, first, format!("'endfunc' closes a func, but the open block is the '{}' from line {}.", open_word, open_line))
                        .with_hint(format!("Close the '{}' first with 'end' or '}}'.", open_word)));
                }
                return Ok((stmts, Closer::End));
            }
            // `} otherwise` / `} else` (people coming from curly-brace languages).
            if first.is_sym("}") && toks.len() > 1 && (toks[1].is_word("otherwise") || toks[1].is_word("else")) {
                self.pos += 1;
                if kind != Block::If {
                    return Err(err_at(line_no, &toks[1], "'otherwise' needs an 'if' right above it."));
                }
                return Ok((stmts, Closer::Otherwise(line_no, toks[2..].to_vec())));
            }
            if first.is_word("otherwise") || first.is_word("else") {
                self.pos += 1;
                if kind != Block::If {
                    let hint = if kind == Block::Top {
                        "Is there an 'end' or '}' too early, closing the 'if' before its 'otherwise'?".to_string()
                    } else {
                        format!("The block that is open here is the '{}' from line {}. Did you close the 'if' too early?", open_word, open_line)
                    };
                    return Err(err_at(line_no, first, "'otherwise' needs an 'if' right above it.").with_hint(hint));
                }
                return Ok((stmts, Closer::Otherwise(line_no, toks[1..].to_vec())));
            }
            // The v0.2 rule: a quit_loop sitting directly in a `loop do` closes it.
            if kind == Block::LegacyLoop && first.is_word("quit_loop") && toks.len() == 1 {
                self.pos += 1;
                return Ok((stmts, Closer::End));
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
            let closer = if kind == Block::LegacyLoop { "'quit_loop', 'end' or '}'" } else if kind == Block::Func { "'end', '}' or 'endfunc'" } else { "'end' or '}'" };
            return Err(PotatoError::syntax(open_line, 0, 0, format!("This '{}' never gets closed. I read to the end of the file looking for its {}.", open_word, closer))
                .with_hint(format!("Add {} after the last line that belongs inside the '{}'.", closer, open_word)));
        }
        Ok((stmts, Closer::Eof))
    }

    fn body(&mut self, kind: Block, line: usize, word: &str) -> PResult<Vec<Stmt>> {
        let is_loop = matches!(kind, Block::Loop | Block::LegacyLoop);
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
        Ok(Stmt { kind, line })
    }

    fn expr_all(&mut self, line: usize, toks: &[Token], what: &str) -> PResult<Expr> {
        if toks.is_empty() {
            return Err(PotatoError::syntax(line, 0, 0, format!("I expected {} here, but the line ends.", what)));
        }
        let mut ep = ExprParser { toks, i: 0, line, calls: &mut self.calls, depth: 0 };
        let e = ep.expr()?;
        if ep.i < toks.len() {
            let t = &toks[ep.i];
            let mut err = err_at(line, t, format!("I didn't expect {} here.", t.describe()));
            if t.is_sym("=") {
                err = err.with_hint("Use '==' (or 'is') to compare things. A single '=' is only for setting variables.");
            } else if let Tok::Ident(_) = t.tok {
                err = err.with_hint("If this is text, wrap it in quotes: \"like this\".");
            }
            return Err(err);
        }
        Ok(e)
    }

    /// Split tokens at the first top-level word `w` (not inside brackets).
    fn split_at_word<'t>(toks: &'t [Token], w: &str) -> Option<(&'t [Token], &'t [Token])> {
        let mut depth = 0i32;
        for (i, t) in toks.iter().enumerate() {
            if t.is_sym("(") || t.is_sym("[") {
                depth += 1;
            } else if t.is_sym(")") || t.is_sym("]") {
                depth -= 1;
            } else if depth == 0 && t.is_word(w) {
                return Some((&toks[..i], &toks[i + 1..]));
            }
        }
        None
    }

    fn name_at(&self, line: usize, toks: &[Token], i: usize, what: &str) -> PResult<String> {
        match toks.get(i) {
            Some(t) => match &t.tok {
                Tok::Ident(n) => {
                    if RESERVED.contains(&n.as_str()) {
                        Err(err_at(line, t, format!("'{}' is a special word, so it can't be used as {}.", n, what)))
                    } else {
                        Ok(n.clone())
                    }
                }
                _ => Err(err_at(line, t, format!("I expected {} here, but found {}.", what, t.describe()))),
            },
            None => Err(PotatoError::syntax(line, 0, 0, format!("I expected {} here, but the line ends.", what))),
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
                return Err(err_at(line, &toks[i], "This '[' never gets its ']'."));
            }
            indexes.push(self.expr_all(line, &toks[start..j], "a position")?);
            i = j + 1;
        }
        if i < toks.len() {
            return Err(err_at(line, &toks[i], format!("I expected a variable here, but found {} after it.", toks[i].describe())));
        }
        let last = toks.last().unwrap();
        Ok(Target { name, indexes, col: toks[0].col, len: last.col + last.len - toks[0].col })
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

    fn statement_kind(&mut self, line: usize, toks: &[Token]) -> PResult<StmtKind> {
        // `set x = 5` is the same as `x = 5`.
        let toks = if toks[0].is_word("set") && Self::assignment_split(&toks[1..]).is_some() { &toks[1..] } else { toks };
        let first = &toks[0];
        let w = first.word().unwrap_or("");
        let rest = &toks[1..];

        // Assignment: x = 5, xs[0] = 1, score += 10.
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

        match w {
            "print" | "say" | "yell" | "whisper" | "write" => {
                let style = match w {
                    "yell" => PrintStyle::Yell,
                    "whisper" => PrintStyle::Whisper,
                    "write" => PrintStyle::NoNewline,
                    _ => PrintStyle::Normal,
                };
                let mut args_toks = rest;
                if args_toks.len() >= 2 && args_toks[0].is_word("to") && args_toks[1].is_word("terminal") {
                    args_toks = &args_toks[2..];
                }
                let mut args = Vec::new();
                for piece in split_commas(args_toks) {
                    match self.expr_all(line, piece, "something to print") {
                        Ok(e) => args.push(e),
                        Err(e) => {
                            // Bare words: the classic `print to terminal hello world` mistake.
                            if piece.iter().all(|t| t.word().is_some()) && piece.len() > 1 {
                                return Err(PotatoError::syntax(line, piece[0].col, piece.last().unwrap().col + piece.last().unwrap().len - piece[0].col, "I can't print these words because they aren't in quotes.")
                                    .with_hint(format!("Wrap text in quotes: {} \"{}\"", w, piece.iter().map(|t| t.word().unwrap()).collect::<Vec<_>>().join(" "))));
                            }
                            return Err(e);
                        }
                    }
                }
                Ok(StmtKind::Print { args, style })
            }
            "new" if rest.first().map(|t| t.is_word("var")).unwrap_or(false) => {
                let name = self.name_at(line, toks, 2, "a variable name")?;
                match toks.get(3) {
                    Some(t) if t.is_sym("=") => {}
                    Some(t) => return Err(err_at(line, t, format!("I expected '=' after 'new var {}', but found {}.", name, t.describe())).with_hint(format!("Write it like: new var {} = 10", name))),
                    None => return Err(PotatoError::syntax(line, 0, 0, format!("'new var {}' needs a starting value.", name)).with_hint(format!("Write it like: new var {} = 0", name))),
                }
                let value = self.expr_all(line, &toks[4..], "a starting value")?;
                Ok(StmtKind::NewVar { name, value })
            }
            "set" if Self::split_at_word(rest, "to").is_some() => {
                let (t, v) = Self::split_at_word(rest, "to").unwrap();
                let target = self.target(line, t)?;
                let value = self.expr_all(line, v, "a value")?;
                Ok(StmtKind::Assign { target, value })
            }
            "add" | "subtract" | "remove" => {
                let joiner = if w == "add" { "to" } else { "from" };
                if let Some((e, t)) = Self::split_at_word(rest, joiner) {
                    let value = self.expr_all(line, e, "a value")?;
                    let target = self.target(line, t)?;
                    return Ok(match w {
                        "add" => StmtKind::Compound { target, op: CompoundOp::AddTo, value },
                        "subtract" => StmtKind::Compound { target, op: CompoundOp::Sub, value },
                        _ => StmtKind::Remove { value, target },
                    });
                }
                if rest.first().map(|t| t.is_sym("(")).unwrap_or(false) {
                    return self.call_statement(line, toks);
                }
                Err(err_at(line, first, format!("'{}' needs '{}', like:  {} 1 {} score", w, joiner, w, joiner)))
            }
            "if" => {
                let cond = self.expr_all(line, strip_opener(rest), "a condition")?;
                let mut branches = Vec::new();
                let mut otherwise = None;
                let (body, mut closer) = self.block(Block::If, line, "if")?;
                branches.push((cond, body));
                loop {
                    match closer {
                        Closer::Otherwise(oline, after) => {
                            if !after.is_empty() && after[0].is_word("if") {
                                let c = self.expr_all(oline, strip_opener(&after[1..]), "a condition")?;
                                let (b, cl) = self.block(Block::If, oline, "otherwise if")?;
                                branches.push((c, b));
                                closer = cl;
                            } else {
                                let after = strip_opener(&after);
                                if !after.is_empty() {
                                    return Err(err_at(oline, &after[0], "Plain 'otherwise' doesn't take a condition.").with_hint("Did you mean 'otherwise if ...'?"));
                                }
                                let (b, cl) = self.block(Block::If, oline, "otherwise")?;
                                if let Closer::Otherwise(l2, a2) = &cl {
                                    let t = a2.first().cloned();
                                    let mut e = PotatoError::syntax(*l2, 0, 0, "This 'otherwise' comes after a plain 'otherwise', so it can never run.");
                                    if let Some(t) = t {
                                        e.col = t.col;
                                    }
                                    return Err(e.with_hint("Put the 'otherwise if' branches before the final 'otherwise'."));
                                }
                                otherwise = Some(b);
                                break;
                            }
                        }
                        _ => break,
                    }
                }
                Ok(StmtKind::If { branches, otherwise })
            }
            "while" => {
                let cond = self.expr_all(line, strip_opener(rest), "a condition")?;
                let body = self.body(Block::Loop, line, "while")?;
                Ok(StmtKind::While { cond, body })
            }
            "loop" => {
                if rest.len() == 1 && rest[0].is_word("do") {
                    let body = self.body(Block::LegacyLoop, line, "loop do")?;
                    return Ok(StmtKind::Loop { body });
                }
                let r = strip_opener(rest);
                if r.is_empty() || (r.len() == 1 && r[0].is_word("forever")) {
                    let body = self.body(Block::Loop, line, "loop")?;
                    return Ok(StmtKind::Loop { body });
                }
                Err(err_at(line, &r[0], "I expected 'loop do' or 'loop forever'."))
            }
            "repeat" => {
                let r = strip_opener(rest);
                if r.is_empty() || !r.last().unwrap().is_word("times") {
                    return Err(err_at(line, first, "'repeat' needs a number and the word 'times', like:  repeat 3 times"));
                }
                let times = self.expr_all(line, &r[..r.len() - 1], "how many times")?;
                let body = self.body(Block::Loop, line, "repeat")?;
                Ok(StmtKind::Repeat { times, body })
            }
            "count" | "for" if rest.len() >= 2 && rest[0].word().is_some() && rest[1].is_word("from") => {
                let var = self.name_at(line, toks, 1, "a counter name")?;
                let r = strip_opener(&rest[2..]);
                let (from_t, after) = Self::split_at_word(r, "to").ok_or_else(|| err_at(line, first, format!("'{}' needs 'to', like:  count i from 1 to 10", w)))?;
                let (to_t, step_t) = match Self::split_at_word(after, "by") {
                    Some((a, b)) => (a, Some(b)),
                    None => (after, None),
                };
                let from = self.expr_all(line, from_t, "a starting number")?;
                let to = self.expr_all(line, to_t, "an ending number")?;
                let step = match step_t {
                    Some(s) => Some(self.expr_all(line, s, "a step")?),
                    None => None,
                };
                let body = self.body(Block::Loop, line, w)?;
                Ok(StmtKind::Count { var, from, to, step, body })
            }
            "for" => {
                let mut i = 1;
                if toks.get(1).map(|t| t.is_word("each")).unwrap_or(false) {
                    i = 2;
                }
                let var = self.name_at(line, toks, i, "a name for each item")?;
                match toks.get(i + 1) {
                    Some(t) if t.is_word("in") => {}
                    _ => return Err(err_at(line, first, "Write it like:  for each spud in sack")),
                }
                let iter = self.expr_all(line, strip_opener(&toks[i + 2..]), "a list or text")?;
                let body = self.body(Block::Loop, line, "for each")?;
                Ok(StmtKind::ForEach { var, iter, body })
            }
            "stop" | "break" | "quit_loop" if rest.is_empty() => {
                if self.loop_depth == 0 {
                    return Err(err_at(line, first, format!("'{}' only makes sense inside a loop, and this line isn't inside one.", w)));
                }
                Ok(StmtKind::Break)
            }
            "skip" | "continue" if rest.is_empty() => {
                if self.loop_depth == 0 {
                    return Err(err_at(line, first, format!("'{}' only makes sense inside a loop, and this line isn't inside one.", w)));
                }
                Ok(StmtKind::Continue)
            }
            "func" => {
                if self.in_func || self.loop_depth > 0 {
                    return Err(err_at(line, first, "Functions have to be made at the top level, not inside another block."));
                }
                let name = self.name_at(line, toks, 1, "a function name")?;
                if builtins::find(&name).is_some() {
                    // Allowed: user functions win. But a heads-up would be noisy; keep quiet.
                }
                if self.funcs.iter().any(|f| f.name == name) {
                    let prev = self.funcs.iter().find(|f| f.name == name).unwrap().line;
                    return Err(err_at(line, &toks[1], format!("There is already a function called '{}' (line {}).", name, prev)));
                }
                let mut params: Vec<String> = Vec::new();
                for t in strip_opener(&toks[2..]) {
                    if t.is_sym(",") || t.is_sym("(") || t.is_sym(")") {
                        continue;
                    }
                    match &t.tok {
                        Tok::Ident(p) if !RESERVED.contains(&p.as_str()) => {
                            if params.contains(p) {
                                return Err(err_at(line, t, format!("The parameter '{}' is listed twice.", p)));
                            }
                            params.push(p.clone())
                        }
                        _ => return Err(err_at(line, t, format!("I expected a parameter name, but found {}.", t.describe())).with_hint("Write it like:  func greet name, times")),
                    }
                }
                self.in_func = true;
                let saved = self.loop_depth;
                self.loop_depth = 0;
                let r = self.block(Block::Func, line, "func");
                self.in_func = false;
                self.loop_depth = saved;
                let (body, _) = r?;
                let mut locals = params.clone();
                declared_names(&body, &mut locals);
                self.funcs.push(Rc::new(FuncDef { name, params, body, locals, line }));
                // Functions are hoisted, so the definition itself is not kept as a statement.
                self.skip_stmt = true;
                Ok(StmtKind::Break)
            }
            "give" if rest.first().map(|t| t.is_word("back")).unwrap_or(false) => self.return_stmt(line, first, &toks[2..]),
            "return" => self.return_stmt(line, first, rest),
            "call" => {
                let name = self.name_at(line, toks, 1, "a function name")?;
                let name_tok = &toks[1];
                let args_toks = &toks[2..];
                let args = if args_toks.is_empty() {
                    vec![]
                } else if args_toks[0].is_word("with") {
                    self.arg_list(line, &args_toks[1..])?
                } else if args_toks[0].is_sym("(") && args_toks.last().unwrap().is_sym(")") {
                    self.arg_list(line, &args_toks[1..args_toks.len() - 1])?
                } else {
                    return Err(err_at(line, &args_toks[0], "To give a function some values, use 'with', like:  call greet with \"Spud\", 3"));
                };
                self.calls.push((name.clone(), args.len(), line, name_tok.col, name_tok.len));
                let e = Expr { kind: ExprKind::Call(name, args), line, col: first.col, len: name_tok.col + name_tok.len - first.col };
                Ok(StmtKind::Call(e))
            }
            "in" if rest.first().map(|t| t.is_word("con") || t.is_word("console")).unwrap_or(false) => {
                let var = self.name_at(line, toks, 2, "a variable name")?;
                let kind = match toks.get(3).and_then(|t| t.word()) {
                    None => InputKind::Text,
                    Some("int") => InputKind::Int,
                    Some("float") => InputKind::Float,
                    Some("number") => InputKind::Number,
                    Some(_) => InputKind::Text,
                };
                Ok(StmtKind::Input { var, kind, prompt: None })
            }
            "ask" if Self::split_at_word(rest, "into").is_some() => {
                let (p, after) = Self::split_at_word(rest, "into").unwrap();
                let prompt = self.expr_all(line, p, "a question")?;
                let var = self.name_at(line, after, 0, "a variable name")?;
                let kind = if after.len() == 1 {
                    InputKind::Text
                } else if after.len() == 3 && after[1].is_word("as") {
                    match after[2].word().unwrap_or("") {
                        "number" | "int" | "float" => InputKind::Number,
                        "text" | "str" => InputKind::Text,
                        _ => return Err(err_at(line, &after[2], "I can only ask 'as number' or 'as text'.")),
                    }
                } else {
                    return Err(err_at(line, &after[1], "Write it like:  ask \"Your age? \" into age as number"));
                };
                Ok(StmtKind::Input { var, kind, prompt: Some(prompt) })
            }
            "sleep" | "nap" if !rest.is_empty() && !rest[0].is_sym("(") => {
                let mut amount_toks = rest;
                let mut ms_per_unit = 1;
                if let Some(u) = rest.last().and_then(|t| t.word()) {
                    let unit = match u {
                        "second" | "seconds" | "sec" | "secs" => Some(1000),
                        "ms" | "millisecond" | "milliseconds" => Some(1),
                        "minute" | "minutes" => Some(60_000),
                        _ => None,
                    };
                    if let Some(m) = unit {
                        ms_per_unit = m;
                        amount_toks = &rest[..rest.len() - 1];
                    }
                }
                let amount = self.expr_all(line, amount_toks, "how long to sleep")?;
                Ok(StmtKind::Sleep { amount, ms_per_unit })
            }
            "clear" if rest.len() == 1 && rest[0].is_word("screen") => Ok(StmtKind::ClearScreen),
            "draw" if rest.len() == 1 && rest[0].is_word("potato") => Ok(StmtKind::DrawPotato),
            "exit" | "goodbye" if !rest.first().map(|t| t.is_sym("(")).unwrap_or(false) => {
                if rest.is_empty() {
                    Ok(StmtKind::Exit(None))
                } else {
                    Ok(StmtKind::Exit(Some(self.expr_all(line, rest, "an exit code")?)))
                }
            }
            _ => self.call_statement(line, toks),
        }
    }

    fn return_stmt(&mut self, line: usize, first: &Token, rest: &[Token]) -> PResult<StmtKind> {
        if !self.in_func {
            return Err(err_at(line, first, "'give back' only works inside a func.").with_hint("To stop the whole program, use 'exit'."));
        }
        if rest.is_empty() {
            Ok(StmtKind::Return(None))
        } else {
            Ok(StmtKind::Return(Some(self.expr_all(line, rest, "a value to give back")?)))
        }
    }

    fn arg_list(&mut self, line: usize, toks: &[Token]) -> PResult<Vec<Expr>> {
        let mut args = Vec::new();
        if toks.is_empty() {
            return Ok(args);
        }
        for piece in split_commas(toks) {
            args.push(self.expr_all(line, piece, "a value")?);
        }
        Ok(args)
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
                    if toks.len() > 1 && !toks[1].is_sym("(") && !toks[1].is_sym("[") && !matches!(toks[1].tok, Tok::Sym(_)) {
                        return Err(err_at(line, first, format!("I don't know a statement called '{}'.", w)).maybe_hint(word_hint()));
                    }
                }
                return Err(err);
            }
        };
        match &e.kind {
            ExprKind::Call(..) => Ok(StmtKind::Call(e)),
            _ => {
                let mut err = PotatoError::syntax(line, e.col, e.len, "This line works something out but doesn't do anything with it.");
                err = match word_hint() {
                    Some(h) if toks.len() == 1 => err.with_hint(h),
                    _ => err.with_hint("To show it, put 'say' in front. To keep it, use 'new var name = ...'."),
                };
                Err(err)
            }
        }
    }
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

/// Pratt-style expression parser over the tokens of one line.
pub struct ExprParser<'t, 'c> {
    toks: &'t [Token],
    i: usize,
    line: usize,
    calls: &'c mut Vec<(String, usize, usize, usize, usize)>,
    /// Open nested expressions (an error past `crate::parser::MAX_EXPR_DEPTH`).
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
        let e = PotatoError::syntax(self.line, col, len, format!("I expected {} here, but the line ends.", what));
        match self.toks.last() {
            Some(t) if t.is_sym("[") || t.is_sym("(") || t.is_sym(",") => {
                e.with_hint("Every statement has to fit on one line, so lists and calls can't continue on the next line. Build a long list with 'add ... to' instead.")
            }
            _ => e,
        }
    }

    pub fn expr(&mut self) -> PResult<Expr> {
        self.nested(Self::or)
    }

    fn nested(&mut self, f: impl FnOnce(&mut Self) -> PResult<Expr>) -> PResult<Expr> {
        if self.depth >= crate::parser::MAX_EXPR_DEPTH {
            let col = self.peek().map_or(1, |t| t.col);
            return Err(PotatoError::syntax(self.line, col, 1, format!("This expression is nested more than {} levels deep.", crate::parser::MAX_EXPR_DEPTH)));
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
            if t.is_word("or") || t.is_sym("||") {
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
            if t.is_word("and") || t.is_sym("&&") {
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
            if t.is_word("not") || t.is_sym("!") {
                self.i += 1;
                let inner = self.not()?;
                return Ok(self.mk(ExprKind::Not(Box::new(inner)), start));
            }
        }
        self.cmp()
    }

    fn cmp_op(&mut self) -> Option<BinOp> {
        let t = self.peek()?;
        let op = match &t.tok {
            Tok::Sym("==") => BinOp::Eq,
            Tok::Sym("!=") => BinOp::Ne,
            Tok::Sym("<") => BinOp::Lt,
            Tok::Sym(">") => BinOp::Gt,
            Tok::Sym("<=") => BinOp::Le,
            Tok::Sym(">=") => BinOp::Ge,
            Tok::Ident(w) if w == "in" => BinOp::In,
            Tok::Ident(w) if w == "is" => {
                if self.peek_at(1).map(|t| t.is_word("not")).unwrap_or(false) {
                    if self.peek_at(2).map(|t| t.is_word("in")).unwrap_or(false) {
                        self.i += 3;
                        return Some(BinOp::NotIn);
                    }
                    self.i += 2;
                    return Some(BinOp::Ne);
                }
                if self.peek_at(1).map(|t| t.is_word("in")).unwrap_or(false) {
                    self.i += 2;
                    return Some(BinOp::In);
                }
                BinOp::Eq
            }
            Tok::Ident(w) if w == "not" && self.peek_at(1).map(|t| t.is_word("in")).unwrap_or(false) => {
                self.i += 2;
                return Some(BinOp::NotIn);
            }
            _ => return None,
        };
        self.i += 1;
        Some(op)
    }

    fn cmp(&mut self) -> PResult<Expr> {
        let start = self.i;
        let left = self.add()?;
        if let Some(op) = self.cmp_op() {
            let right = self.add()?;
            let e = self.mk(ExprKind::Binary(op, Box::new(left), Box::new(right)), start);
            let save = self.i;
            if let Some(op2) = self.cmp_op() {
                let t = &self.toks[save];
                return Err(PotatoError::syntax(self.line, t.col, t.len, format!("Comparisons can't be chained like this ('{}' after '{}').", op2.symbol(), op.symbol()))
                    .with_hint("Join them with 'and', like:  1 < x and x < 10"));
            }
            if let Some(t) = self.peek() {
                if t.is_sym("=") {
                    return Err(PotatoError::syntax(self.line, t.col, t.len, "A single '=' can't go here.").with_hint("Use '==' (or 'is') to compare."));
                }
            }
            return Ok(e);
        }
        if let Some(t) = self.peek() {
            if t.is_sym("=") {
                return Err(PotatoError::syntax(self.line, t.col, t.len, "A single '=' can't go here.").with_hint("Use '==' (or 'is') to compare. '=' is only for setting variables."));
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
                self.i += 1;
                return self.unary();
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
                    Some(t) => return Err(err_at(self.line, t, format!("I expected ']' here, but found {}.", t.describe()))),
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
                    // Allow a trailing comma.
                    if self.peek().map(|t| t.is_sym(close)).unwrap_or(false) {
                        self.i += 1;
                        return Ok(args);
                    }
                }
                Some(t) if t.is_sym(close) => {
                    self.i += 1;
                    return Ok(args);
                }
                Some(t) => return Err(err_at(self.line, t, format!("I expected ',' or '{}' here, but found {}.", close, t.describe()))),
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
                                return Err(PotatoError::syntax(self.line, *col, 1, "These braces are empty."));
                            }
                            let mut sub = ExprParser { toks: &toks, i: 0, line: self.line, calls: self.calls, depth: self.depth };
                            let e = sub.expr()?;
                            if sub.i < toks.len() {
                                let bad = &toks[sub.i];
                                return Err(err_at(self.line, bad, format!("I didn't expect {} inside these braces.", bad.describe())));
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
                    Some(t) => return Err(err_at(self.line, t, format!("I expected ')' here, but found {}.", t.describe()))),
                    None => return Err(self.eof_err("')'")),
                }
                return Ok(Expr { col: self.toks[start].col, len: self.mk(ExprKind::Nothing, start).len, ..inner });
            }
            Tok::Sym("[") => ExprKind::List(self.args("]")?),
            Tok::Ident(w) => match w.as_str() {
                "true" | "yes" => ExprKind::Bool(true),
                "false" | "no" => ExprKind::Bool(false),
                "nothing" => ExprKind::Nothing,
                "random" if self.peek().map(|t| t.is_word("from")).unwrap_or(false) => {
                    self.i += 1;
                    let a = self.add()?;
                    match self.peek() {
                        Some(t) if t.is_word("to") => self.i += 1,
                        _ => return Err(err_at(self.line, t, "Write it like:  random from 1 to 6")),
                    }
                    let b = self.add()?;
                    self.calls.push(("random".into(), 2, self.line, t.col, t.len));
                    ExprKind::Call("random".into(), vec![a, b])
                }
                _ if RESERVED.contains(&w.as_str()) => {
                    return Err(err_at(self.line, t, format!("'{}' is a special word and can't be used as a value here.", w)));
                }
                _ => {
                    if self.peek().map(|n| n.is_sym("(")).unwrap_or(false) {
                        self.i += 1;
                        let args = self.args(")")?;
                        self.calls.push((w.clone(), args.len(), self.line, t.col, t.len));
                        ExprKind::Call(w.clone(), args)
                    } else if self.peek().map(|n| n.is_word("of")).unwrap_or(false) {
                        self.i += 1;
                        let arg = self.unary()?;
                        self.calls.push((w.clone(), 1, self.line, t.col, t.len));
                        ExprKind::Call(w.clone(), vec![arg])
                    } else {
                        ExprKind::Var(w.clone())
                    }
                }
            },
            Tok::Sym(s) => return Err(err_at(self.line, t, format!("I expected a value here, but found '{}'.", s))),
        };
        Ok(self.mk(kind, start))
    }
}
