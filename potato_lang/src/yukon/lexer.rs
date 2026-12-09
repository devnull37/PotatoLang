//! The Yukon lexer (work package F3, DESIGN-YUKON §2.1).
//!
//! It reads the whole file at once and gives a flat token list:
//! - Python literal grammar: `1_000`, `0xff`, `0b1010`, `0o17`, `1e5`, `2.5`, `.5`, `5.`;
//!   `"..."`, `'...'`, `"""..."""`, `'''...'''` with Python escapes; `r`/`u` prefixes;
//!   f-strings (`f"{x:>8.2f}"`, `{x!r}`, `{x=}`, nested `{x:{w}}`, `{{`/`}}`), lexed into fields
//!   that hold their own tokens.
//! - Implicit line joining: inside `( [ {` newlines are spaces. Outside, one `Newline` token ends
//!   each logical line (blank and comment-only lines give none). No `\` continuation.
//! - Keywords are `Kw` tokens, except `end` inside brackets (so `print(x, end="")` works).
//! - Foreign tokens (`&&`, `||`, `!`, `===`, `!==`, `;`, `?`, `:=`) are real tokens, so the
//!   parser can name them and offer fixes.
//!
//! The lexer never stops at an error: it reports a `Diag` and goes on. Columns count Unicode
//! scalars.

use super::ast::{Pos, Quote};
use crate::error::diag::{clip, Diag, Fix, Span, MAX_QUOTE};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kw {
    Fn,
    Let,
    Var,
    If,
    Elif,
    Else,
    For,
    In,
    While,
    Break,
    Continue,
    Return,
    End,
    Test,
    Assert,
    Type,
    And,
    Or,
    Not,
    Is,
    Lambda,
    None,
    True,
    False,
    Del,
    Import,
    Pass,
}

/// Every keyword, in the order of DESIGN-YUKON §2.1.
pub const KEYWORDS: &[(&str, Kw)] = &[
    ("fn", Kw::Fn),
    ("let", Kw::Let),
    ("var", Kw::Var),
    ("if", Kw::If),
    ("elif", Kw::Elif),
    ("else", Kw::Else),
    ("for", Kw::For),
    ("in", Kw::In),
    ("while", Kw::While),
    ("break", Kw::Break),
    ("continue", Kw::Continue),
    ("return", Kw::Return),
    ("end", Kw::End),
    ("test", Kw::Test),
    ("assert", Kw::Assert),
    ("type", Kw::Type),
    ("and", Kw::And),
    ("or", Kw::Or),
    ("not", Kw::Not),
    ("is", Kw::Is),
    ("lambda", Kw::Lambda),
    ("None", Kw::None),
    ("True", Kw::True),
    ("False", Kw::False),
    ("del", Kw::Del),
    ("import", Kw::Import),
    ("pass", Kw::Pass),
];

impl Kw {
    pub fn text(self) -> &'static str {
        KEYWORDS.iter().find(|(_, k)| *k == self).map(|(s, _)| *s).unwrap_or("?")
    }
    pub fn from_word(w: &str) -> Option<Kw> {
        Some(match w {
            "fn" => Kw::Fn,
            "let" => Kw::Let,
            "var" => Kw::Var,
            "if" => Kw::If,
            "elif" => Kw::Elif,
            "else" => Kw::Else,
            "for" => Kw::For,
            "in" => Kw::In,
            "while" => Kw::While,
            "break" => Kw::Break,
            "continue" => Kw::Continue,
            "return" => Kw::Return,
            "end" => Kw::End,
            "test" => Kw::Test,
            "assert" => Kw::Assert,
            "type" => Kw::Type,
            "and" => Kw::And,
            "or" => Kw::Or,
            "not" => Kw::Not,
            "is" => Kw::Is,
            "lambda" => Kw::Lambda,
            "None" => Kw::None,
            "True" => Kw::True,
            "False" => Kw::False,
            "del" => Kw::Del,
            "import" => Kw::Import,
            "pass" => Kw::Pass,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
    Plus,
    Minus,
    Star,
    Slash,
    DSlash,
    Percent,
    DStar,
    At,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Shl,
    Shr,
    Lt,
    Gt,
    Le,
    Ge,
    EqEq,
    Ne,
    Assign,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    DSlashEq,
    PercentEq,
    DStarEq,
    AtEq,
    AmpEq,
    PipeEq,
    CaretEq,
    ShlEq,
    ShrEq,
    Arrow,
    Colon,
    Comma,
    Dot,
    Ellipsis,
    LParen,
    RParen,
    LBrack,
    RBrack,
    LBrace,
    RBrace,
    // Foreign forms: real tokens so the parser can name them and offer a fix.
    Semi,
    Bang,
    AndAnd,
    OrOr,
    EqEqEq,
    NotEqEq,
    Question,
    Walrus,
}

/// Longest first: three-, two-, then one-character operators.
const OPS: &[(&str, Op)] = &[
    ("**=", Op::DStarEq),
    ("//=", Op::DSlashEq),
    ("<<=", Op::ShlEq),
    (">>=", Op::ShrEq),
    ("...", Op::Ellipsis),
    ("===", Op::EqEqEq),
    ("!==", Op::NotEqEq),
    ("**", Op::DStar),
    ("//", Op::DSlash),
    ("<<", Op::Shl),
    (">>", Op::Shr),
    ("<=", Op::Le),
    (">=", Op::Ge),
    ("==", Op::EqEq),
    ("!=", Op::Ne),
    ("->", Op::Arrow),
    ("+=", Op::PlusEq),
    ("-=", Op::MinusEq),
    ("*=", Op::StarEq),
    ("/=", Op::SlashEq),
    ("%=", Op::PercentEq),
    ("@=", Op::AtEq),
    ("&=", Op::AmpEq),
    ("|=", Op::PipeEq),
    ("^=", Op::CaretEq),
    (":=", Op::Walrus),
    ("&&", Op::AndAnd),
    ("||", Op::OrOr),
    ("+", Op::Plus),
    ("-", Op::Minus),
    ("*", Op::Star),
    ("/", Op::Slash),
    ("%", Op::Percent),
    ("@", Op::At),
    ("&", Op::Amp),
    ("|", Op::Pipe),
    ("^", Op::Caret),
    ("~", Op::Tilde),
    ("<", Op::Lt),
    (">", Op::Gt),
    ("=", Op::Assign),
    ("(", Op::LParen),
    (")", Op::RParen),
    ("[", Op::LBrack),
    ("]", Op::RBrack),
    ("{", Op::LBrace),
    ("}", Op::RBrace),
    (",", Op::Comma),
    (":", Op::Colon),
    (".", Op::Dot),
    (";", Op::Semi),
    ("!", Op::Bang),
    ("?", Op::Question),
];

impl Op {
    pub fn text(self) -> &'static str {
        OPS.iter().find(|(_, o)| *o == self).map(|(s, _)| *s).unwrap_or("?")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    /// The literal's value. Above `i64::MAX` only `9223372036854775808` is kept (for
    /// `-9223372036854775808`); the parser reports the rest.
    Int(u64),
    Float(f64),
    Str(String, Quote),
    FStr(Vec<FTokPart>, Quote),
    Name(String),
    Kw(Kw),
    Op(Op),
    /// End of a logical line (outside brackets).
    Newline,
    Eof,
}

impl Tok {
    /// For messages: "`+`", "the name `x`", "a number".
    pub fn describe(&self) -> String {
        match self {
            Tok::Int(_) | Tok::Float(_) => "a number".into(),
            Tok::Str(..) => "a text literal".into(),
            Tok::FStr(..) => "an f-string".into(),
            Tok::Name(n) => format!("the name `{}`", n),
            Tok::Kw(k) => format!("`{}`", k.text()),
            Tok::Op(o) => format!("`{}`", o.text()),
            Tok::Newline => "the end of the line".into(),
            Tok::Eof => "the end of the file".into(),
        }
    }
}

/// A piece of an f-string token.
#[derive(Debug, Clone, PartialEq)]
pub enum FTokPart {
    Lit(String),
    Field(Box<FTokField>),
}

/// `{expr=!c:spec}`: the expression's own tokens (ending in `Eof`), and the spec's pieces.
#[derive(Debug, Clone, PartialEq)]
pub struct FTokField {
    pub tokens: Vec<Token>,
    pub debug: Option<String>,
    pub conv: Option<char>,
    pub spec: Option<Vec<FTokPart>>,
    pub spec_pos: Pos,
    /// The field, braces included.
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub pos: Pos,
    /// The first token on its physical line, outside brackets (its `pos.col - 1` is the indent).
    pub line_start: bool,
    /// White space (or a line break) comes right before this token.
    pub space_before: bool,
}

/// The lexer's result.
#[derive(Debug, Clone, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub diags: Vec<Diag>,
    /// Lines whose indentation holds a tab (F4 reports them as E122).
    pub tab_indent_lines: Vec<u32>,
}

/// Lex a whole file. The last token is always `Eof`, with a `Newline` before it when the last
/// line has tokens.
pub fn lex(src: &str, file: &str) -> Lexed {
    let mut lx = Lexer::new(src, file);
    lx.run_top();
    let mut diags = lx.diags;
    attach_source(&mut diags, src);
    Lexed { tokens: lx.tokens, diags, tab_indent_lines: lx.tab_lines }
}

/// Fill each diagnostic's `src` (the quoted line) with one pass over `src`. (`Diag::with_source`
/// rescans the file per diagnostic, which is quadratic on big files with many problems.)
pub fn attach_source(diags: &mut [Diag], src: &str) {
    if diags.iter().all(|d| d.src.is_some() || d.at.is_none()) {
        return;
    }
    let lines: Vec<&str> = src.split('\n').collect();
    for d in diags.iter_mut() {
        if d.src.is_some() {
            continue;
        }
        if let Some(t) = d.at.as_ref().and_then(|at| lines.get(at.line.wrapping_sub(1))) {
            d.src = Some(clip(t.strip_suffix('\r').unwrap_or(t), MAX_QUOTE));
        }
    }
}

struct Lexer<'a> {
    src: &'a [u8],
    text: &'a str,
    file: &'a str,
    i: usize,
    line: u32,
    col: u32,
    depth: u32,
    tokens: Vec<Token>,
    diags: Vec<Diag>,
    tab_lines: Vec<u32>,
    at_line_start: bool,
    line_has_tok: bool,
}

/// `hint` on a diagnostic that is already in the list.
trait SetHint {
    fn set_hint(&mut self, hint: impl Into<String>) -> &mut Self;
}

impl SetHint for Diag {
    fn set_hint(&mut self, hint: impl Into<String>) -> &mut Self {
        self.hint = Some(hint.into());
        self
    }
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident_char(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

impl<'a> Lexer<'a> {
    fn new(text: &'a str, file: &'a str) -> Lexer<'a> {
        Lexer {
            src: text.as_bytes(),
            text,
            file,
            i: 0,
            line: 1,
            col: 1,
            depth: 0,
            tokens: Vec::with_capacity(text.len() / 2 + 4),
            diags: Vec::new(),
            tab_lines: Vec::new(),
            at_line_start: true,
            line_has_tok: false,
        }
    }

    // ---- characters ---------------------------------------------------------------------

    fn peek_byte(&self) -> Option<u8> {
        self.src.get(self.i).copied()
    }
    fn byte_at(&self, k: usize) -> Option<u8> {
        self.src.get(self.i + k).copied()
    }
    fn peek_char(&self) -> Option<char> {
        let b = self.peek_byte()?;
        if b < 0x80 {
            Some(b as char)
        } else {
            self.text[self.i..].chars().next()
        }
    }
    /// Move past a `\r`. Like `apply_edits` and `line_text`, a `\r` before a line break (or at
    /// the end) is part of the line ending and takes no column; any other `\r` takes one.
    fn cr(&mut self) {
        self.i += 1;
        if !matches!(self.peek_byte(), Some(b'\n') | None) {
            self.col += 1;
        }
    }
    /// Move past one character (not a line break).
    fn bump(&mut self) {
        if let Some(b) = self.peek_byte() {
            if b == b'\r' {
                self.cr();
                return;
            }
            let n = if b < 0x80 {
                1
            } else if b >= 0xf0 {
                4
            } else if b >= 0xe0 {
                3
            } else {
                2
            };
            self.i += n;
            self.col += 1;
        }
    }
    fn newline(&mut self) {
        self.i += 1;
        self.line += 1;
        self.col = 1;
    }
    fn here(&self) -> (u32, u32) {
        (self.line, self.col)
    }
    fn pos_from(&self, start: (u32, u32)) -> Pos {
        Pos::new(start.0, start.1, self.line, self.col)
    }
    fn span(&self, pos: Pos) -> Span {
        pos.span(self.file)
    }
    fn err(&mut self, code: &str, pos: Pos, msg: impl Into<String>) -> &mut Diag {
        let d = Diag::new(code, msg).at(self.span(pos));
        self.diags.push(d);
        self.diags.last_mut().unwrap()
    }

    // ---- driving ------------------------------------------------------------------------

    fn run_top(&mut self) {
        while let Some(t) = self.next_token() {
            self.push(t);
        }
        let end = Pos::new(self.line, self.col, self.line, self.col);
        if self.line_has_tok {
            self.tokens.push(Token { tok: Tok::Newline, pos: end, line_start: false, space_before: false });
        }
        self.tokens.push(Token { tok: Tok::Eof, pos: end, line_start: false, space_before: true });
    }

    fn push(&mut self, t: Token) {
        self.line_has_tok = !matches!(t.tok, Tok::Newline);
        self.tokens.push(t);
    }

    /// Skip spaces, comments and (inside brackets) line breaks. At depth 0 a line break after a
    /// token gives a `Newline` token. Returns whether anything was skipped.
    fn skip_space(&mut self) -> (bool, Option<Token>) {
        let mut skipped = false;
        while let Some(b) = self.peek_byte() {
            match b {
                b' ' | b'\x0c' => {
                    self.i += 1;
                    self.col += 1;
                }
                b'\r' => self.cr(),
                b'\t' => {
                    if self.at_line_start && self.depth == 0 && self.tab_lines.last() != Some(&self.line) {
                        self.tab_lines.push(self.line);
                    }
                    self.i += 1;
                    self.col += 1;
                }
                b'#' => {
                    while let Some(b) = self.peek_byte() {
                        if b == b'\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                b'\n' => {
                    if self.depth == 0 && self.line_has_tok {
                        let pos = Pos::new(self.line, self.col, self.line, self.col + 1);
                        self.newline();
                        self.at_line_start = true;
                        return (true, Some(Token { tok: Tok::Newline, pos, line_start: false, space_before: skipped }));
                    }
                    self.newline();
                    if self.depth == 0 {
                        self.at_line_start = true;
                    }
                }
                b'\\' if self.byte_at(1) == Some(b'\n') || (self.byte_at(1) == Some(b'\r') && self.byte_at(2) == Some(b'\n')) => {
                    let start = self.here();
                    self.bump();
                    let pos = self.pos_from(start);
                    self.err("E100", pos, "no `\\` line continuation").set_hint("wrap the expression in ( ) to span lines");
                    if self.peek_byte() == Some(b'\r') {
                        self.cr();
                    }
                    if self.peek_byte() == Some(b'\n') {
                        self.newline();
                    }
                }
                _ => break,
            }
            skipped = true;
        }
        (skipped, None)
    }

    /// One token, or `None` at the end of the input.
    fn next_token(&mut self) -> Option<Token> {
        loop {
            let (space, nl) = self.skip_space();
            if let Some(t) = nl {
                return Some(t);
            }
            let c = self.peek_char()?;
            let line_start = self.at_line_start && self.depth == 0;
            let start = self.here();
            let tok = match self.lex_one(c) {
                Some(t) => t,
                None => continue,
            };
            self.at_line_start = false;
            let pos = self.pos_from(start);
            return Some(Token { tok, pos, line_start, space_before: space || line_start });
        }
    }

    /// Lex one token starting with `c`. `None` means the character was bad (and reported).
    fn lex_one(&mut self, c: char) -> Option<Tok> {
        if c.is_ascii_digit() || (c == '.' && self.byte_at(1).is_some_and(|b| b.is_ascii_digit())) {
            return Some(self.lex_number());
        }
        if c == '"' || c == '\'' {
            return Some(self.lex_string(false, false));
        }
        if is_ident_start(c) {
            return self.lex_word();
        }
        if let Some((op, n)) = self.op_here() {
            self.i += n;
            self.col += n as u32;
            match op {
                Op::LParen | Op::LBrack | Op::LBrace => self.depth += 1,
                Op::RParen | Op::RBrack | Op::RBrace => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
            return Some(Tok::Op(op));
        }
        // A bad character: report it and skip it.
        let start = self.here();
        self.bump();
        let pos = self.pos_from(start);
        let span = self.span(pos);
        match c {
            '\u{201c}' | '\u{201d}' | '\u{2018}' | '\u{2019}' => {
                // Text in curly quotes: read it as text up to the closing curly quote on this
                // line, and offer one fix that straightens both quotes.
                let single = matches!(c, '\u{2018}' | '\u{2019}');
                let straight = if single { "'" } else { "\"" };
                let closers: &[char] = if single { &['\u{2018}', '\u{2019}'] } else { &['\u{201c}', '\u{201d}'] };
                let rest = &self.text[self.i..];
                let line_end = rest.find('\n').unwrap_or(rest.len());
                let close = rest[..line_end].find(closers);
                let Some(off) = close else {
                    self.err("E101", pos, format!("curly quote `{}` is not a quote", c)).set_hint(format!("write {}", straight));
                    return None;
                };
                let body = rest[..off].to_string();
                if body.contains(['"', '\'', '\\']) {
                    self.err("E101", pos, format!("curly quote `{}` is not a quote", c)).set_hint(format!("write {}", straight));
                    return None;
                }
                let close_col = pos.end_col + body.chars().count() as u32;
                self.i += off;
                self.col = close_col;
                self.bump();
                let whole = self.pos_from((pos.line, pos.col));
                let close_span = Span::on_line(self.file, pos.line as usize, close_col as usize, close_col as usize + 1);
                let d = self.err("E101", whole, "curly quotes are not quotes");
                d.fixes.push(Fix::machine("E101.straight-quote", format!("use {}", straight)).edit(span, straight).edit(close_span, straight));
                return Some(Tok::Str(body, if single { Quote::Single } else { Quote::Double }));
            }
            '\\' => {
                self.err("E101", pos, "unexpected `\\`").set_hint("`\\` only starts escapes inside text");
            }
            _ => {
                self.err("E101", pos, format!("unexpected character `{}`", c.escape_debug()));
            }
        }
        None
    }

    /// The operator at the input (longest match) and its length in bytes.
    fn op_here(&self) -> Option<(Op, usize)> {
        let b1 = self.byte_at(1).unwrap_or(0);
        let b2 = self.byte_at(2).unwrap_or(0);
        let pick = |eq: Op, plain: Op| if b1 == b'=' { (eq, 2) } else { (plain, 1) };
        Some(match self.peek_byte()? {
            b'(' => (Op::LParen, 1),
            b')' => (Op::RParen, 1),
            b'[' => (Op::LBrack, 1),
            b']' => (Op::RBrack, 1),
            b'{' => (Op::LBrace, 1),
            b'}' => (Op::RBrace, 1),
            b',' => (Op::Comma, 1),
            b'.' if b1 == b'.' && b2 == b'.' => (Op::Ellipsis, 3),
            b'.' => (Op::Dot, 1),
            b':' => pick(Op::Walrus, Op::Colon),
            b'+' => pick(Op::PlusEq, Op::Plus),
            b'-' if b1 == b'>' => (Op::Arrow, 2),
            b'-' => pick(Op::MinusEq, Op::Minus),
            b'*' if b1 == b'*' => if b2 == b'=' { (Op::DStarEq, 3) } else { (Op::DStar, 2) },
            b'*' => pick(Op::StarEq, Op::Star),
            b'/' if b1 == b'/' => if b2 == b'=' { (Op::DSlashEq, 3) } else { (Op::DSlash, 2) },
            b'/' => pick(Op::SlashEq, Op::Slash),
            b'%' => pick(Op::PercentEq, Op::Percent),
            b'@' => pick(Op::AtEq, Op::At),
            b'&' if b1 == b'&' => (Op::AndAnd, 2),
            b'&' => pick(Op::AmpEq, Op::Amp),
            b'|' if b1 == b'|' => (Op::OrOr, 2),
            b'|' => pick(Op::PipeEq, Op::Pipe),
            b'^' => pick(Op::CaretEq, Op::Caret),
            b'~' => (Op::Tilde, 1),
            b'<' if b1 == b'<' => if b2 == b'=' { (Op::ShlEq, 3) } else { (Op::Shl, 2) },
            b'<' => pick(Op::Le, Op::Lt),
            b'>' if b1 == b'>' => if b2 == b'=' { (Op::ShrEq, 3) } else { (Op::Shr, 2) },
            b'>' => pick(Op::Ge, Op::Gt),
            b'=' if b1 == b'=' => if b2 == b'=' { (Op::EqEqEq, 3) } else { (Op::EqEq, 2) },
            b'=' => (Op::Assign, 1),
            b'!' if b1 == b'=' => if b2 == b'=' { (Op::NotEqEq, 3) } else { (Op::Ne, 2) },
            b'!' => (Op::Bang, 1),
            b';' => (Op::Semi, 1),
            b'?' => (Op::Question, 1),
            _ => return None,
        })
    }

    fn lex_word(&mut self) -> Option<Tok> {
        let a = self.i;
        // ASCII fast path, then any Unicode letters and digits.
        while let Some(b) = self.peek_byte() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.i += 1;
                self.col += 1;
            } else if b >= 0x80 && self.peek_char().is_some_and(is_ident_char) {
                self.bump();
            } else {
                break;
            }
        }
        let word = &self.text[a..self.i];
        // String prefixes: f, r, u, rf/fr (any case). `b` (bytes) is not supported.
        if matches!(self.peek_byte(), Some(b'"') | Some(b'\'')) && word.len() <= 2 {
            let lower = word.to_ascii_lowercase();
            match lower.as_str() {
                "f" => return Some(self.lex_string(true, false)),
                "r" => return Some(self.lex_string(false, true)),
                "u" => return Some(self.lex_string(false, false)),
                "rf" | "fr" => return Some(self.lex_string(true, true)),
                "b" | "br" | "rb" => {
                    let start = (self.line, self.col - word.chars().count() as u32);
                    let t = self.lex_string(false, lower != "b");
                    let pos = self.pos_from(start);
                    self.err("E126", pos, "bytes literals are not supported").set_hint("use a str");
                    return Some(t);
                }
                _ => {}
            }
        }
        if let Some(kw) = Kw::from_word(word) {
            if !(kw == Kw::End && self.depth > 0) {
                return Some(Tok::Kw(kw));
            }
        }
        Some(Tok::Name(word.to_string()))
    }

    // ---- numbers ------------------------------------------------------------------------

    fn take_digits(&mut self, ok: impl Fn(u8) -> bool) -> (usize, bool) {
        // Returns (start, underscores well placed).
        let a = self.i;
        let mut good = true;
        let mut prev_us = true; // a leading `_` is bad
        let mut any = false;
        while let Some(b) = self.peek_byte() {
            if b == b'_' {
                if prev_us {
                    good = false;
                }
                prev_us = true;
            } else if ok(b) {
                prev_us = false;
                any = true;
            } else {
                break;
            }
            self.i += 1;
            self.col += 1;
        }
        if any && prev_us {
            good = false;
        }
        (a, good)
    }

    fn lex_number(&mut self) -> Tok {
        let start = self.here();
        let a = self.i;
        let mut good = true;
        let mut is_float = false;
        let mut radix = 10;
        if self.peek_byte() == Some(b'0') && matches!(self.byte_at(1), Some(b'x' | b'X' | b'o' | b'O' | b'b' | b'B')) {
            radix = match self.byte_at(1).unwrap().to_ascii_lowercase() {
                b'x' => 16,
                b'o' => 8,
                _ => 2,
            };
            self.i += 2;
            self.col += 2;
            // Python allows `0x_ff`.
            if self.peek_byte() == Some(b'_') {
                self.i += 1;
                self.col += 1;
            }
            let (d, g) = self.take_digits(|b| (b as char).is_digit(radix));
            good &= g;
            if self.i == d && !self.peek_char().is_some_and(is_ident_char) {
                let pos = self.pos_from(start);
                self.err("E115", pos, format!("`{}` has no digits", &self.text[a..self.i]));
                return Tok::Int(0);
            }
        } else {
            let (_, g) = self.take_digits(|b| b.is_ascii_digit());
            good &= g;
            if self.peek_byte() == Some(b'.') && self.byte_at(1) != Some(b'.') {
                is_float = true;
                self.i += 1;
                self.col += 1;
                if self.peek_byte().is_some_and(|b| b.is_ascii_digit()) {
                    let (_, g) = self.take_digits(|b| b.is_ascii_digit());
                    good &= g;
                } else if self.peek_byte() == Some(b'_') {
                    good = false;
                    self.take_digits(|b| b.is_ascii_digit());
                }
            }
            if matches!(self.peek_byte(), Some(b'e' | b'E'))
                && (self.byte_at(1).is_some_and(|b| b.is_ascii_digit())
                    || (matches!(self.byte_at(1), Some(b'+' | b'-')) && self.byte_at(2).is_some_and(|b| b.is_ascii_digit())))
            {
                is_float = true;
                self.i += 1;
                self.col += 1;
                if matches!(self.peek_byte(), Some(b'+' | b'-')) {
                    self.i += 1;
                    self.col += 1;
                }
                let (_, g) = self.take_digits(|b| b.is_ascii_digit());
                good &= g;
            }
        }
        // A letter or digit glued on (`1abc`, `1j`, `0b12`) is part of the bad literal.
        let mut glued = false;
        while let Some(c) = self.peek_char() {
            if !is_ident_char(c) {
                break;
            }
            glued = true;
            self.bump();
        }
        let raw = &self.text[a..self.i];
        let pos = self.pos_from(start);
        // Fast path: plain decimal digits (no `_`, no leading zero).
        if !is_float && !glued && radix == 10 && good && raw.len() <= 18 && (raw.len() == 1 || !raw.starts_with('0')) && raw.bytes().all(|b| b.is_ascii_digit()) {
            return Tok::Int(raw.bytes().fold(0u64, |v, b| v * 10 + (b - b'0') as u64));
        }
        let clean: String = raw.chars().filter(|&c| c != '_').collect();
        if glued {
            let d = self.err("E115", pos, format!("bad number literal `{}`", raw));
            if raw.ends_with(['j', 'J']) {
                d.hint = Some("complex numbers are not supported".into());
            }
            return Tok::Int(0);
        }
        if !good {
            let span = self.span(pos);
            let d = self.err("E115", pos, format!("bad `_` in number literal `{}`", raw)).set_hint("put `_` only between digits");
            d.fixes.push(Fix::machine("E115.underscores", "remove the `_`").edit(span, clean.clone()));
        }
        if is_float {
            return Tok::Float(clean.parse::<f64>().unwrap_or(0.0));
        }
        if radix != 10 {
            return match u64::from_str_radix(&clean[2..], radix) {
                Ok(v) if v <= i64::MAX as u64 + 1 => Tok::Int(v),
                _ => {
                    self.err("E115", pos, format!("`{}` is too big for an int (64-bit)", raw)).set_hint("ptl ints are 64-bit; there are no big ints");
                    Tok::Int(0)
                }
            };
        }
        if clean.len() > 1 && clean.starts_with('0') && clean.bytes().any(|b| b != b'0') {
            let span = self.span(pos);
            let trimmed = clean.trim_start_matches('0').to_string();
            let d = self.err("E115", pos, format!("leading zeros in `{}`", raw)).set_hint("write `0o` for an octal number");
            d.fixes.push(Fix::maybe("E115.leading-zero", "remove the leading zeros").edit(span, trimmed.clone()));
            return Tok::Int(trimmed.parse().unwrap_or(0));
        }
        match clean.parse::<u64>() {
            Ok(v) if v <= i64::MAX as u64 + 1 => Tok::Int(v),
            _ => {
                self.err("E115", pos, format!("`{}` is too big for an int (64-bit)", raw)).set_hint("ptl ints are 64-bit; there are no big ints");
                Tok::Int(0)
            }
        }
    }

    // ---- strings ------------------------------------------------------------------------

    /// At the opening quote. `start` of the token is before any prefix.
    fn lex_string(&mut self, f: bool, raw: bool) -> Tok {
        let q = self.peek_byte().unwrap();
        let triple = self.byte_at(1) == Some(q) && self.byte_at(2) == Some(q);
        let quote = match (q, triple) {
            (b'"', false) => Quote::Double,
            (b'"', true) => Quote::TripleDouble,
            (_, false) => Quote::Single,
            (_, true) => Quote::TripleSingle,
        };
        let open = self.here();
        let n = if triple { 3 } else { 1 };
        self.i += n;
        self.col += n as u32;
        let parts = self.string_body(q, triple, f, raw, open, false);
        if f {
            Tok::FStr(parts, quote)
        } else {
            let mut s = String::new();
            for p in parts {
                if let FTokPart::Lit(t) = p {
                    s.push_str(&t);
                }
            }
            Tok::Str(s, quote)
        }
    }

    /// Is the input at the closing quote?
    fn at_close(&self, q: u8, triple: bool) -> bool {
        self.peek_byte() == Some(q) && (!triple || (self.byte_at(1) == Some(q) && self.byte_at(2) == Some(q)))
    }

    /// The text after the opening quote, up to and over the closing quote. In `spec` mode (an
    /// f-string format spec) it stops before the `}` that closes the field.
    fn string_body(&mut self, q: u8, triple: bool, f: bool, raw: bool, open: (u32, u32), spec: bool) -> Vec<FTokPart> {
        let mut parts = Vec::new();
        let mut lit = String::new();
        loop {
            let Some(b) = self.peek_byte() else {
                self.unterminated(q, triple, open);
                break;
            };
            if self.at_close(q, triple) {
                if spec {
                    break; // the caller reports the missing `}`
                }
                let n = if triple { 3 } else { 1 };
                self.i += n;
                self.col += n as u32;
                break;
            }
            match b {
                b'\n' if !triple => {
                    self.unterminated(q, triple, open);
                    break;
                }
                b'\n' => {
                    lit.push('\n');
                    self.newline();
                }
                b'\r' => self.cr(),
                b'\\' => {
                    if raw {
                        lit.push('\\');
                        self.bump();
                        match self.peek_byte() {
                            Some(b'\n') => {
                                lit.push('\n');
                                self.newline();
                            }
                            Some(_) => {
                                lit.push(self.peek_char().unwrap());
                                self.bump();
                            }
                            None => {}
                        }
                    } else {
                        self.escape(&mut lit);
                    }
                }
                b'{' if f => {
                    if self.byte_at(1) == Some(b'{') && !spec {
                        lit.push('{');
                        self.i += 2;
                        self.col += 2;
                    } else {
                        if !lit.is_empty() {
                            parts.push(FTokPart::Lit(std::mem::take(&mut lit)));
                        }
                        let field = self.fstring_field(q, triple, raw);
                        parts.push(FTokPart::Field(Box::new(field)));
                    }
                }
                b'}' if f => {
                    if spec {
                        break;
                    }
                    if self.byte_at(1) == Some(b'}') {
                        lit.push('}');
                        self.i += 2;
                        self.col += 2;
                    } else {
                        let start = self.here();
                        self.bump();
                        let pos = self.pos_from(start);
                        let span = self.span(pos);
                        let d = self.err("E102", pos, "single `}` in an f-string").set_hint("write `}}` for a literal brace");
                        d.fixes.push(Fix::machine("E102.double-brace", "double the brace").edit(span, "}}"));
                        lit.push('}');
                    }
                }
                _ => {
                    // Copy a run of plain characters at once.
                    let a = self.i;
                    self.bump(); // at least one: a lone quote inside a triple-quoted text
                    while let Some(b) = self.peek_byte() {
                        if b == q || b == b'\\' || b == b'\n' || b == b'\r' || (f && (b == b'{' || b == b'}')) {
                            break;
                        }
                        self.bump();
                    }
                    lit.push_str(&self.text[a..self.i]);
                }
            }
        }
        if !lit.is_empty() || parts.is_empty() {
            parts.push(FTokPart::Lit(lit));
        }
        parts
    }

    fn unterminated(&mut self, q: u8, triple: bool, open: (u32, u32)) {
        let pos = Pos::new(open.0, open.1, open.0, open.1 + if triple { 3 } else { 1 });
        let close = if triple { if q == b'"' { "\"\"\"" } else { "'''" } } else if q == b'"' { "\"" } else { "'" };
        let at = Span::point(self.file, self.line as usize, self.col as usize);
        let d = self.err("E102", pos, "text never ends").set_hint(format!("close it with {}", close));
        d.fixes.push(Fix::machine("E102.close-text", format!("add the closing {}", close)).edit(at, close));
    }

    /// At a `\` inside a (non-raw) text literal.
    fn escape(&mut self, out: &mut String) {
        let start = self.here();
        self.bump();
        let Some(c) = self.peek_char() else {
            return;
        };
        let simple = match c {
            '\\' => Some('\\'),
            '\'' => Some('\''),
            '"' => Some('"'),
            'a' => Some('\x07'),
            'b' => Some('\x08'),
            'f' => Some('\x0c'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            'v' => Some('\x0b'),
            _ => None,
        };
        if let Some(s) = simple {
            out.push(s);
            self.bump();
            return;
        }
        if c == '\r' {
            self.cr();
            if self.peek_byte() == Some(b'\n') {
                self.newline();
            }
            return;
        }
        if c == '\n' {
            self.newline(); // backslash + line break: both vanish
            return;
        }
        if ('0'..='7').contains(&c) {
            let mut v = 0u32;
            for _ in 0..3 {
                match self.peek_byte() {
                    Some(b @ b'0'..=b'7') => {
                        v = v * 8 + (b - b'0') as u32;
                        self.i += 1;
                        self.col += 1;
                    }
                    _ => break,
                }
            }
            out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
            return;
        }
        let digits = match c {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => 0,
        };
        if digits > 0 {
            self.bump();
            let a = self.i;
            let mut n = 0;
            while n < digits && self.peek_byte().is_some_and(|b| b.is_ascii_hexdigit()) {
                self.i += 1;
                self.col += 1;
                n += 1;
            }
            let ch = if n == digits { u32::from_str_radix(&self.text[a..self.i], 16).ok().and_then(char::from_u32) } else { None };
            match ch {
                Some(ch) => out.push(ch),
                None => {
                    let pos = self.pos_from(start);
                    self.err("E102", pos, format!("bad `\\{}` escape", c)).set_hint(format!("`\\{}` takes exactly {} hex digits of a valid character", c, digits));
                }
            }
            return;
        }
        // Unknown escape (`\d`): Python keeps the backslash; ptl asks for `\\`.
        self.bump();
        let pos = self.pos_from(start);
        let fix_at = Span::on_line(self.file, start.0 as usize, start.1 as usize, start.1 as usize + 1);
        let d = self.err("E102", pos, format!("unknown escape `\\{}`", c)).set_hint("write `\\\\` for a backslash");
        d.fixes.push(Fix::machine("E102.escape-backslash", "escape the backslash").edit(fix_at, "\\\\"));
        out.push('\\');
        out.push(c);
    }

    /// Spaces inside an f-string field; line breaks only in a triple-quoted f-string.
    fn skip_field_space(&mut self, triple: bool) -> bool {
        let mut skipped = false;
        while let Some(b) = self.peek_byte() {
            match b {
                b' ' | b'\t' | b'\x0c' => {
                    self.i += 1;
                    self.col += 1;
                }
                b'\r' => self.cr(),
                b'\n' if triple => self.newline(),
                _ => break,
            }
            skipped = true;
        }
        skipped
    }

    /// At the `{` that opens an f-string field.
    fn fstring_field(&mut self, q: u8, triple: bool, raw: bool) -> FTokField {
        let open = self.here();
        self.i += 1;
        self.col += 1;
        let expr_start = self.i;
        // Lex the expression with its own token list, as if inside brackets.
        let saved_tokens = std::mem::take(&mut self.tokens);
        let saved_depth = self.depth;
        let saved_line_has = self.line_has_tok;
        self.depth = 1;
        let mut debug = None;
        let mut conv = None;
        let mut spec = None;
        let mut spec_pos = Pos::default();
        let mut closed = false;
        loop {
            let space = self.skip_field_space(triple);
            let Some(b) = self.peek_byte() else { break };
            if self.depth == 1 && b == q && !triple {
                // A quote like the f-string's own: Python 3.12 starts a nested text here
                // (`f"{", ".join(xs)}"`). With no partner quote later on the line, it is the
                // f-string's end instead, and the field lacks its `}`.
                let rest = &self.src[self.i + 1..];
                let line = &rest[..rest.iter().position(|&c| c == b'\n').unwrap_or(rest.len())];
                if !line.contains(&q) {
                    break;
                }
            }
            if self.depth == 1 {
                if triple && self.at_close(q, triple) {
                    break;
                }
                match b {
                    b'}' => break,
                    b':' => break,
                    b'!' if self.byte_at(1) != Some(b'=') => break,
                    b'=' if self.byte_at(1) != Some(b'=') => {
                        self.i += 1;
                        self.col += 1;
                        self.skip_field_space(triple);
                        debug = Some(self.text[expr_start..self.i].to_string());
                        break;
                    }
                    _ => {}
                }
            }
            if b == b'\n' && !triple {
                break;
            }
            let c = self.peek_char().unwrap();
            let start = self.here();
            if let Some(tok) = self.lex_one(c) {
                let pos = self.pos_from(start);
                self.tokens.push(Token { tok, pos, line_start: false, space_before: space });
            }
            if self.depth == 0 {
                // The `}` of the field was eaten as a closer: put the depth back and stop.
                self.tokens.pop();
                self.depth = 1;
                self.i -= 1;
                self.col -= 1;
                break;
            }
        }
        let end = Pos::new(self.line, self.col, self.line, self.col);
        let mut tokens = std::mem::replace(&mut self.tokens, saved_tokens);
        tokens.push(Token { tok: Tok::Eof, pos: end, line_start: false, space_before: false });
        self.depth = saved_depth;
        self.line_has_tok = saved_line_has;
        if self.peek_byte() == Some(b'!') {
            let start = self.here();
            self.bump();
            match self.peek_char() {
                Some(c @ ('r' | 's' | 'a')) => {
                    self.bump();
                    conv = Some(c);
                }
                _ => {
                    if let Some(c) = self.peek_char() {
                        if is_ident_char(c) {
                            self.bump();
                        }
                    }
                    let pos = self.pos_from(start);
                    self.err("E102", pos, "bad conversion in an f-string").set_hint("use `!r`, `!s` or `!a`");
                }
            }
        }
        if self.peek_byte() == Some(b':') {
            self.bump();
            let s = self.here();
            spec = Some(self.string_body(q, triple, true, raw, s, true));
            spec_pos = self.pos_from(s);
        }
        if self.peek_byte() == Some(b'}') {
            self.bump();
            closed = true;
        }
        let pos = self.pos_from(open);
        if !closed {
            let at = Span::point(self.file, self.line as usize, self.col as usize);
            let empty = tokens.len() == 1;
            let d = self.err("E102", pos, "f-string field never closes").set_hint("close the field with `}`, or write `{{` for a brace");
            if !empty {
                d.fixes.push(Fix::machine("E102.close-field", "add `}`").edit(at, "}"));
            }
        }
        FTokField { tokens, debug, conv, spec, spec_pos, pos }
    }
}
