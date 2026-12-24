//! The tokenizer: names, numbers, strings, f-strings, operators, and block layout.
use crate::bigint::BigInt;
use crate::sym::{Interner, Sym};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Name(Sym),
    Int(i64),
    Big(BigInt),
    Float(f64),
    Imag(f64),
    Str(String),
    Bytes(Vec<u8>),
    /// Raw pieces; the parser parses the expression parts.
    FStr(Vec<FTok>),
    Op(&'static str),
    Newline,
    Indent,
    Dedent,
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FTok {
    Lit(String),
    Expr { toks: Vec<Token>, conv: Option<char>, spec: Vec<FTok>, debug: Option<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub t: Tok,
    pub line: u32,
    pub col: u32,
}

/// A syntax error: the exception class (`SyntaxError`, `IndentationError`, `TabError`), text and place.
#[derive(Clone, Debug, PartialEq)]
pub struct SynErr {
    pub kind: &'static str,
    pub msg: String,
    pub line: u32,
    pub col: u32,
}


/// The longest operator at the start of `t`.
fn operator(t: &[u8]) -> Option<&'static str> {
    Some(match t {
        [b'*', b'*', b'=', ..] => "**=",
        [b'/', b'/', b'=', ..] => "//=",
        [b'>', b'>', b'=', ..] => ">>=",
        [b'<', b'<', b'=', ..] => "<<=",
        [b'.', b'.', b'.', ..] => "...",
        [b'*', b'*', ..] => "**",
        [b'/', b'/', ..] => "//",
        [b'>', b'>', ..] => ">>",
        [b'<', b'<', ..] => "<<",
        [b'<', b'=', ..] => "<=",
        [b'>', b'=', ..] => ">=",
        [b'=', b'=', ..] => "==",
        [b'!', b'=', ..] => "!=",
        [b'-', b'>', ..] => "->",
        [b'+', b'=', ..] => "+=",
        [b'-', b'=', ..] => "-=",
        [b'*', b'=', ..] => "*=",
        [b'/', b'=', ..] => "/=",
        [b'%', b'=', ..] => "%=",
        [b'&', b'=', ..] => "&=",
        [b'|', b'=', ..] => "|=",
        [b'^', b'=', ..] => "^=",
        [b'@', b'=', ..] => "@=",
        [b':', b'=', ..] => ":=",
        [b'+', ..] => "+",
        [b'-', ..] => "-",
        [b'*', ..] => "*",
        [b'/', ..] => "/",
        [b'%', ..] => "%",
        [b'@', ..] => "@",
        [b'&', ..] => "&",
        [b'|', ..] => "|",
        [b'^', ..] => "^",
        [b'~', ..] => "~",
        [b'<', ..] => "<",
        [b'>', ..] => ">",
        [b'(', ..] => "(",
        [b')', ..] => ")",
        [b'[', ..] => "[",
        [b']', ..] => "]",
        [b'{', ..] => "{",
        [b'}', ..] => "}",
        [b',', ..] => ",",
        [b':', ..] => ":",
        [b'.', ..] => ".",
        [b';', ..] => ";",
        [b'=', ..] => "=",
        [b'!', ..] => "!",
        _ => return None,
    })
}

pub struct Lexer<'a> {
    src: &'a str,
    b: &'a [u8],
    i: usize,
    end: usize,
    line: u32,
    line_start: usize,
    /// Columns count characters; a non-ASCII line is counted slowly.
    ascii: bool,
    parens: Vec<(u8, u32, u32)>,
    names: &'a mut Interner,
    fdepth: u32,
}

type L<T> = Result<T, SynErr>;

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str, names: &'a mut Interner) -> Self {
        Lexer { src, b: src.as_bytes(), i: 0, end: src.len(), line: 1, line_start: 0, ascii: src.is_ascii(), parens: vec![], names, fdepth: 0 }
    }
    fn col(&self, at: usize) -> u32 {
        if self.ascii {
            (at - self.line_start.min(at)) as u32 + 1
        } else {
            self.src.get(self.line_start..at).map_or(0, |s| s.chars().count()) as u32 + 1
        }
    }
    fn err<T>(&self, msg: impl Into<String>, at: usize) -> L<T> {
        Err(SynErr { kind: "SyntaxError", msg: msg.into(), line: self.line, col: self.col(at) })
    }
    fn peek(&self, o: usize) -> u8 {
        if self.i + o < self.end { self.b[self.i + o] } else { 0 }
    }

    pub fn run(mut self) -> L<Vec<Token>> {
        let mut out: Vec<Token> = Vec::with_capacity(self.src.len() / 4 + 8);
        let mut indents: Vec<(usize, usize)> = vec![(0, 0)];
        let mut bol = true;
        if self.src.starts_with('\u{feff}') {
            self.i = 3;
            self.line_start = 3;
        }
        loop {
            if bol && self.parens.is_empty() {
                // layout
                let start = self.i;
                let (mut col, mut alt) = (0usize, 0usize);
                loop {
                    match self.peek(0) {
                        b' ' => { col += 1; alt += 1 }
                        b'\t' => { col = (col / 8 + 1) * 8; alt += 1 }
                        0x0c => { col = 0; alt = 0 }
                        _ => break,
                    }
                    self.i += 1;
                }
                let c = self.peek(0);
                if c == b'#' {
                    while self.i < self.end && self.b[self.i] != b'\n' { self.i += 1 }
                }
                if self.i >= self.end {
                    bol = false;
                    continue;
                }
                if self.peek(0) == b'\n' || (self.peek(0) == b'\r' && self.peek(1) == b'\n') || self.peek(0) == b'\r' {
                    self.newline();
                    continue;
                }
                let _ = start;
                bol = false;
                let (top, top_alt) = *indents.last().unwrap_or(&(0, 0));
                let (line, cl) = (self.line, self.col(self.i));
                if col > top {
                    if alt <= top_alt {
                        return Err(SynErr { kind: "TabError", msg: "inconsistent use of tabs and spaces in indentation".into(), line, col: cl });
                    }
                    if indents.len() >= 100 {
                        return Err(SynErr { kind: "IndentationError", msg: "too many levels of indentation".into(), line, col: cl });
                    }
                    indents.push((col, alt));
                    out.push(Token { t: Tok::Indent, line, col: cl });
                } else {
                    while col < indents.last().map_or(0, |x| x.0) {
                        indents.pop();
                        out.push(Token { t: Tok::Dedent, line, col: cl });
                    }
                    if col != indents.last().map_or(0, |x| x.0) {
                        return Err(SynErr { kind: "IndentationError", msg: "unindent does not match any outer indentation level".into(), line, col: cl });
                    }
                }
            }
            let c = self.peek(0);
            if self.i >= self.end {
                if let Some((p, l, co)) = self.parens.last() {
                    return Err(SynErr { kind: "SyntaxError", msg: format!("'{}' was never closed", *p as char), line: *l, col: *co });
                }
                let (line, col) = (self.line, self.col(self.i));
                if !matches!(out.last().map(|t| &t.t), None | Some(Tok::Newline | Tok::Dedent)) {
                    out.push(Token { t: Tok::Newline, line, col });
                }
                for _ in 1..indents.len() {
                    out.push(Token { t: Tok::Dedent, line, col });
                }
                out.push(Token { t: Tok::End, line, col });
                return Ok(out);
            }
            match c {
                b' ' | b'\t' | 0x0c => self.i += 1,
                b'\r' | b'\n' => {
                    if self.parens.is_empty() {
                        out.push(Token { t: Tok::Newline, line: self.line, col: self.col(self.i) });
                        bol = true;
                    }
                    self.newline();
                }
                b'#' => while self.i < self.end && self.b[self.i] != b'\n' { self.i += 1 },
                b'\\' => {
                    self.i += 1;
                    if self.peek(0) == b'\r' || self.peek(0) == b'\n' {
                        self.newline();
                        if self.i >= self.end { return self.err("unexpected EOF while parsing", self.i) }
                    } else {
                        return self.err("unexpected character after line continuation character", self.i);
                    }
                }
                _ => {
                    let t = self.token()?;
                    out.push(t);
                }
            }
        }
    }

    fn newline(&mut self) {
        if self.peek(0) == b'\r' && self.peek(1) == b'\n' { self.i += 1 }
        self.i += 1;
        self.line += 1;
        self.line_start = self.i;
    }

    fn token(&mut self) -> L<Token> {
        let at = self.i;
        let (line, col) = (self.line, self.col(at));
        let c = self.b[at];
        let t = if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 {
            self.word()?
        } else if c.is_ascii_digit() || (c == b'.' && self.peek(1).is_ascii_digit()) {
            self.number()?
        } else if c == b'"' || c == b'\'' {
            self.string("")?
        } else {
            self.op()?
        };
        Ok(Token { t, line, col })
    }

    fn op(&mut self) -> L<Tok> {
        let rest = &self.b[self.i..self.end];
        if let Some(o) = operator(rest) {
            match rest[0] {
                c @ (b'(' | b'[' | b'{') => {
                    if self.parens.len() >= 200 { return self.err("too many nested parentheses", self.i) }
                    self.parens.push((c, self.line, self.col(self.i)));
                }
                c @ (b')' | b']' | b'}') => match self.parens.pop() {
                    None => return self.err(format!("unmatched '{}'", c as char), self.i),
                    Some((p, l, _)) => {
                        if !matches!((p, c), (b'(', b')') | (b'[', b']') | (b'{', b'}')) {
                            let tail = if l != self.line { format!(" on line {l}") } else { String::new() };
                            return self.err(format!("closing parenthesis '{}' does not match opening parenthesis '{}'{tail}", c as char, p as char), self.i);
                        }
                    }
                },
                _ => {}
            }
            self.i += o.len();
            return Ok(Tok::Op(o));
        }
        let ch = self.src[self.i..].chars().next().unwrap_or('?');
        if ch == '$' || ch == '?' || ch == '`' {
            return self.err("invalid syntax", self.i);
        }
        self.err(format!("invalid non-printable character U+{:04X}", ch as u32), self.i)
    }

    fn word(&mut self) -> L<Tok> {
        let at = self.i;
        while self.i < self.end && (self.b[self.i].is_ascii_alphanumeric() || self.b[self.i] == b'_') { self.i += 1 }
        if self.i < self.end && self.b[self.i] >= 0x80 {
            for ch in self.src[self.i..self.end].chars() {
                if ch.is_alphanumeric() || ch == '_' || (ch as u32 >= 0x300 && ch as u32 <= 0x36f) {
                    self.i += ch.len_utf8();
                } else {
                    if self.i == at {
                        return self.err(format!("invalid character '{ch}' (U+{:04X})", ch as u32), at);
                    }
                    break;
                }
            }
        }
        let w = &self.src[at..self.i];
        let q = self.peek(0);
        if (q == b'"' || q == b'\'') && w.len() <= 2 {
            let p = w.to_ascii_lowercase();
            if matches!(p.as_str(), "r" | "b" | "f" | "u" | "br" | "rb" | "fr" | "rf") {
                return self.string(&p);
            }
        }
        Ok(Tok::Name(self.names.sym(w)))
    }

    fn number(&mut self) -> L<Tok> {
        let at = self.i;
        let c1 = self.peek(1) | 32;
        if self.b[at] == b'0' && matches!(c1, b'x' | b'o' | b'b') {
            let radix = match c1 { b'x' => 16, b'o' => 8, _ => 2 };
            self.i += 2;
            let mut d = String::new();
            while self.i < self.end && (self.b[self.i].is_ascii_alphanumeric() || self.b[self.i] == b'_') {
                let c = self.b[self.i];
                if c != b'_' {
                    if !(c as char).is_digit(radix) {
                        let k = match radix { 16 => "hexadecimal", 8 => "octal", _ => "binary" };
                        return self.err(if c.is_ascii_digit() { format!("invalid digit '{}' in {k} literal", c as char) } else { format!("invalid {k} literal") }, self.i);
                    }
                    d.push(c as char);
                }
                self.i += 1;
            }
            return match i64::from_str_radix(&d, radix) {
                Ok(n) => Ok(Tok::Int(n)),
                Err(_) => BigInt::parse(&d, radix).map(Tok::Big).map_or_else(|| self.err("invalid number literal", at), Ok),
            };
        }
        let mut float = false;
        let digits = |s: &mut Self| {
            while s.i < s.end && (s.b[s.i].is_ascii_digit() || (s.b[s.i] == b'_' && s.i > at && s.peek(1).is_ascii_digit() && s.b[s.i - 1].is_ascii_digit())) { s.i += 1 }
        };
        digits(self);
        if self.peek(0) == b'.' {
            float = true;
            self.i += 1;
            digits(self);
        }
        if self.peek(0) | 32 == b'e' {
            let sign = matches!(self.peek(1), b'+' | b'-') as usize;
            if self.peek(1 + sign).is_ascii_digit() {
                float = true;
                self.i += 1 + sign;
                digits(self);
            }
        }
        let raw: String = self.src[at..self.i].chars().filter(|c| *c != '_').collect();
        let next = self.peek(0);
        if next | 32 == b'j' {
            self.i += 1;
            return raw.parse::<f64>().map(Tok::Imag).or_else(|_| self.err("invalid imaginary literal", at));
        }
        if next.is_ascii_alphabetic() || next == b'_' || next >= 0x80 {
            // `1if x else y` is legal; `1abc` is not
            let rest = &self.src[self.i..self.end];
            if !["if", "else", "and", "or", "in", "is", "for", "not"].iter().any(|k| rest.starts_with(k)) {
                return self.err("invalid decimal literal", at);
            }
        }
        if float {
            return raw.parse::<f64>().map(Tok::Float).or_else(|_| self.err("invalid decimal literal", at));
        }
        if raw.len() > 1 && raw.starts_with('0') && raw.bytes().any(|c| c != b'0') {
            return self.err("leading zeros in decimal integer literals are not permitted; use an 0o prefix for octal integers", at);
        }
        match raw.parse::<i64>() {
            Ok(n) => Ok(Tok::Int(n)),
            Err(_) => {
                if raw.len() > 4300 {
                    return self.err("Exceeds the limit (4300 digits) for integer string conversion", at);
                }
                BigInt::parse(&raw, 10).map(Tok::Big).map_or_else(|| self.err("invalid decimal literal", at), Ok)
            }
        }
    }

    /// A string at the opening quote (`self.i`), with its lower-case prefix.
    fn string(&mut self, prefix: &str) -> L<Tok> {
        let raw = prefix.contains('r');
        let bytes = prefix.contains('b');
        let q = self.b[self.i];
        let triple = self.peek(1) == q && self.peek(2) == q;
        let open = (self.line, self.col(self.i));
        self.i += if triple { 3 } else { 1 };
        if prefix.contains('f') {
            if self.fdepth >= 8 { return self.err("f-string: expressions nested too deeply", self.i) }
            self.fdepth += 1;
            let parts = self.fstring(q, triple, raw, open, false)?;
            self.fdepth -= 1;
            self.i += if triple { 3 } else { 1 };
            return Ok(Tok::FStr(parts));
        }
        let mut s = String::new();
        let mut bs: Vec<u8> = Vec::new();
        loop {
            if self.i >= self.end { return self.unterminated(triple, open, "") }
            let c = self.b[self.i];
            if c == q && (!triple || (self.peek(1) == q && self.peek(2) == q)) {
                self.i += if triple { 3 } else { 1 };
                break;
            }
            if c == b'\n' || c == b'\r' {
                if !triple { return self.unterminated(false, open, "") }
                self.newline();
                if bytes { bs.push(b'\n') } else { s.push('\n') }
                continue;
            }
            if c == b'\\' {
                if raw {
                    // keep the backslash; the next character never ends the string
                    let n = self.src[self.i + 1..self.end].chars().next();
                    let push = |t: &str, s: &mut String, bs: &mut Vec<u8>| if bytes { bs.extend_from_slice(t.as_bytes()) } else { s.push_str(t) };
                    push("\\", &mut s, &mut bs);
                    self.i += 1;
                    match n {
                        Some('\n') | Some('\r') => { self.newline(); push("\n", &mut s, &mut bs) }
                        Some(ch) => { push(ch.encode_utf8(&mut [0; 4]), &mut s, &mut bs); self.i += ch.len_utf8() }
                        None => {}
                    }
                } else if bytes {
                    self.escape(&mut String::new(), Some(&mut bs))?;
                } else {
                    self.escape(&mut s, None)?;
                }
                continue;
            }
            let ch = self.src[self.i..self.end].chars().next().unwrap_or('\u{fffd}');
            if bytes {
                if !ch.is_ascii() { return self.err("bytes can only contain ASCII literal characters", self.i) }
                bs.push(c);
            } else {
                s.push(ch);
            }
            self.i += ch.len_utf8();
        }
        Ok(if bytes { Tok::Bytes(bs) } else { Tok::Str(s) })
    }

    fn unterminated<T>(&self, triple: bool, open: (u32, u32), pre: &str) -> L<T> {
        let msg = if triple {
            format!("unterminated triple-quoted {pre}string literal (detected at line {})", self.line)
        } else {
            format!("unterminated {pre}string literal (detected at line {})", open.0)
        };
        Err(SynErr { kind: "SyntaxError", msg, line: open.0, col: open.1 })
    }

    /// One escape at a backslash.
    fn escape(&mut self, s: &mut String, bytes: Option<&mut Vec<u8>>) -> L<()> {
        let at = self.i;
        self.i += 1;
        if self.i >= self.end { return Ok(()) }
        let c = self.b[self.i];
        let is_bytes = bytes.is_some();
        let hex = |n: usize, me: &mut Self| -> L<u32> {
            let t = me.src.get(me.i + 1..me.i + 1 + n).filter(|t| t.bytes().all(|c| c.is_ascii_hexdigit()));
            match t.and_then(|t| u32::from_str_radix(t, 16).ok()) {
                Some(v) if me.i + 1 + n <= me.end => { me.i += 1 + n; Ok(v) }
                _ if is_bytes => me.err(format!("(value error) invalid \\x escape at position {}", at - me.line_start), at),
                _ => {
                    let k = match n { 2 => "\\xXX", 4 => "\\uXXXX", _ => "\\UXXXXXXXX" };
                    me.err(format!("(unicode error) 'unicodeescape' codec can't decode bytes in position 0-1: truncated {k} escape"), at)
                }
            }
        };
        let v: u32 = match c {
            b'\n' | b'\r' => { self.newline(); return Ok(()) }
            b'\\' => { self.i += 1; 92 }
            b'\'' => { self.i += 1; 39 }
            b'"' => { self.i += 1; 34 }
            b'a' => { self.i += 1; 7 }
            b'b' => { self.i += 1; 8 }
            b'f' => { self.i += 1; 12 }
            b'n' => { self.i += 1; 10 }
            b'r' => { self.i += 1; 13 }
            b't' => { self.i += 1; 9 }
            b'v' => { self.i += 1; 11 }
            b'0'..=b'7' => {
                let mut v = 0u32;
                let mut n = 0;
                while n < 3 && self.i < self.end && (b'0'..=b'7').contains(&self.b[self.i]) {
                    v = v * 8 + (self.b[self.i] - b'0') as u32;
                    self.i += 1;
                    n += 1;
                }
                v
            }
            b'x' => hex(2, self)?,
            b'u' if !is_bytes => hex(4, self)?,
            b'U' if !is_bytes => hex(8, self)?,
            b'N' if !is_bytes && self.peek(1) == b'{' => {
                let end = self.src[self.i..self.end].find('}').map(|e| e + self.i);
                let Some(e) = end else { return self.err("(unicode error) malformed \\N character escape", at) };
                let name = self.src[self.i + 2..e].to_ascii_uppercase();
                self.i = e + 1;
                match char_by_name(&name) {
                    Some(c) => c as u32,
                    None => return self.err("(unicode error) unknown Unicode character name", at),
                }
            }
            _ => {
                // unknown escapes stay as written
                match bytes {
                    Some(b) => b.push(b'\\'),
                    None => s.push('\\'),
                }
                return Ok(());
            }
        };
        match bytes {
            Some(b) => b.push(v as u8),
            None => {
                // a surrogate pair written as two escapes becomes one character
                if (0xd800..0xdc00).contains(&v) && self.peek(0) == b'\\' && self.peek(1) == b'u' {
                    if let Some(lo) = self.src.get(self.i + 2..self.i + 6).and_then(|t| u32::from_str_radix(t, 16).ok()) {
                        if (0xdc00..0xe000).contains(&lo) {
                            self.i += 6;
                            s.push(char::from_u32(0x10000 + ((v - 0xd800) << 10) + (lo - 0xdc00)).unwrap_or('\u{fffd}'));
                            return Ok(());
                        }
                    }
                }
                s.push(char::from_u32(v).unwrap_or('\u{fffd}'))
            }
        }
        Ok(())
    }

    /// The pieces of an f-string body up to its closing quote (`spec`: up to `}`).
    fn fstring(&mut self, q: u8, triple: bool, raw: bool, open: (u32, u32), spec: bool) -> L<Vec<FTok>> {
        let mut out = vec![];
        let mut lit = String::new();
        loop {
            if self.i >= self.end { return self.unterminated(triple, open, "f-") }
            let c = self.b[self.i];
            if c == q && (!triple || (self.peek(1) == q && self.peek(2) == q)) {
                if spec { return self.err("f-string: expecting '}'", self.i) }
                break;
            }
            match c {
                b'\n' | b'\r' => {
                    if !triple { return self.unterminated(false, open, "f-") }
                    self.newline();
                    lit.push('\n');
                }
                b'\\' => {
                    if raw {
                        lit.push('\\');
                        self.i += 1;
                        if self.peek(0) == q { lit.push(q as char); self.i += 1 }
                    } else {
                        self.escape(&mut lit, None)?;
                    }
                }
                b'}' if spec => break,
                b'}' => {
                    if self.peek(1) != b'}' { return self.err("f-string: single '}' is not allowed", self.i) }
                    lit.push('}');
                    self.i += 2;
                }
                b'{' if self.peek(1) == b'{' && !spec => { lit.push('{'); self.i += 2 }
                b'{' => {
                    if !lit.is_empty() { out.push(FTok::Lit(std::mem::take(&mut lit))) }
                    out.push(self.freplacement(q, triple, raw, open)?);
                }
                _ => {
                    let ch = self.src[self.i..self.end].chars().next().unwrap_or('\u{fffd}');
                    lit.push(ch);
                    self.i += ch.len_utf8();
                }
            }
        }
        if !lit.is_empty() { out.push(FTok::Lit(lit)) }
        Ok(out)
    }

    /// `{expr[=][!conv][:spec]}` at the `{`.
    fn freplacement(&mut self, q: u8, triple: bool, raw: bool, open: (u32, u32)) -> L<FTok> {
        let brace = (self.line, self.col(self.i));
        self.i += 1;
        let from = self.i;
        let saved = std::mem::take(&mut self.parens);
        let mut toks: Vec<Token> = vec![];
        let mut debug = None;
        loop {
            if self.i >= self.end {
                return Err(SynErr { kind: "SyntaxError", msg: "'{' was never closed".into(), line: brace.0, col: brace.1 });
            }
            let c = self.b[self.i];
            if self.parens.is_empty() {
                if c == b'}' || c == b':' || (c == b'!' && self.peek(1) != b'=') { break }
                if c == b'=' && self.peek(1) != b'=' && !toks.is_empty() {
                    let mut j = self.i + 1;
                    while j < self.end && (self.b[j] == b' ') { j += 1 }
                    if j < self.end && matches!(self.b[j], b'}' | b':' | b'!') {
                        debug = Some(self.src[from..j].to_string());
                        self.i = j;
                        break;
                    }
                }
                // (a string with the same quotes may start here)
                if c == q && !triple && toks.is_empty() && !self.b[self.i + 1..self.end].iter().take_while(|b| **b != b'\n').any(|b| *b == q) { return self.err("f-string: expecting '}'", self.i) }
            }
            match c {
                b' ' | b'\t' => self.i += 1,
                b'\n' | b'\r' => self.newline(),
                b'#' => while self.i < self.end && self.b[self.i] != b'\n' { self.i += 1 },
                _ => {
                    let t = self.token()?;
                    toks.push(t);
                }
            }
        }
        if toks.is_empty() {
            let c = self.b[self.i] as char;
            return self.err(format!("f-string: valid expression required before '{c}'"), self.i);
        }
        let (line, col) = (self.line, self.col(self.i));
        toks.push(Token { t: Tok::Newline, line, col });
        toks.push(Token { t: Tok::End, line, col });
        self.parens = saved;
        let mut conv = None;
        if self.peek(0) == b'!' {
            let c = self.peek(1) as char;
            if !matches!(c, 'r' | 's' | 'a') {
                return self.err(format!("f-string: invalid conversion character '{c}': expected 's', 'r', or 'a'"), self.i);
            }
            conv = Some(c);
            self.i += 2;
        }
        let mut spec = vec![];
        if self.peek(0) == b':' {
            self.i += 1;
            if self.fdepth >= 8 { return self.err("f-string: expressions nested too deeply", self.i) }
            self.fdepth += 1;
            spec = self.fstring(q, triple, raw, open, true)?;
            self.fdepth -= 1;
        }
        if self.peek(0) != b'}' { return self.err("f-string: expecting '}'", self.i) }
        self.i += 1;
        if debug.is_some() && conv.is_none() && spec.is_empty() { conv = Some('r') }
        Ok(FTok::Expr { toks, conv, spec, debug })
    }
}

fn char_by_name(n: &str) -> Option<char> {
    Some(match n {
        "BULLET" => '\u{2022}', "CHECK MARK" => '\u{2713}', "HEAVY CHECK MARK" => '\u{2714}', "BALLOT X" => '\u{2717}',
        "CROSS MARK" => '\u{274c}', "WHITE HEAVY CHECK MARK" => '\u{2705}', "DEGREE SIGN" => '\u{b0}', "EM DASH" => '\u{2014}',
        "EN DASH" => '\u{2013}', "RIGHTWARDS ARROW" => '\u{2192}', "LEFTWARDS ARROW" => '\u{2190}', "SNOWMAN" => '\u{2603}',
        "NO-BREAK SPACE" => '\u{a0}', "SPACE" => ' ', "EURO SIGN" => '\u{20ac}', "POUND SIGN" => '\u{a3}',
        "GREEK SMALL LETTER ALPHA" => '\u{3b1}', "GREEK SMALL LETTER PI" => '\u{3c0}', "GREEK SMALL LETTER MU" => '\u{3bc}',
        "INFINITY" => '\u{221e}', "BLACK HEART SUIT" => '\u{2665}', "HORIZONTAL ELLIPSIS" => '\u{2026}',
        _ => return None,
    })
}
