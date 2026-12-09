//! Turns one line of PotatoLang into tokens.

use crate::error::{codes, PResult, PotatoError};

#[derive(Debug, Clone, PartialEq)]
pub enum StrPiece {
    Lit(String),
    /// Interpolated code inside `{ }`, with the 1-based column where the code starts.
    Code(String, usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    Float(f64),
    /// A double-quoted string, possibly with `{interpolation}`.
    Str(Vec<StrPiece>),
    Sym(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    /// 1-based column (in characters).
    pub col: usize,
    /// Length in characters.
    pub len: usize,
}

impl Token {
    pub fn is_word(&self, w: &str) -> bool {
        matches!(&self.tok, Tok::Ident(s) if s == w)
    }
    pub fn is_sym(&self, s: &str) -> bool {
        matches!(&self.tok, Tok::Sym(x) if *x == s)
    }
    pub fn word(&self) -> Option<&str> {
        match &self.tok {
            Tok::Ident(s) => Some(s.as_str()),
            _ => None,
        }
    }
    pub fn end(&self) -> usize {
        self.col + self.len
    }
    pub fn describe(&self) -> String {
        match &self.tok {
            Tok::Ident(s) => format!("'{}'", s),
            Tok::Int(n) => format!("the number {}", n),
            Tok::Float(n) => format!("the number {}", n),
            Tok::Str(_) => "some text".to_string(),
            Tok::Sym(s) => format!("'{}'", s),
        }
    }
}

const TWO_CHAR: &[&str] = &["==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", ".."];
const ONE_CHAR: &[&str] = &["+", "-", "*", "/", "%", "^", "(", ")", "[", "]", ",", "=", "<", ">"];

/// Habits from other languages (and from PotatoLang 1.0): (what was written, message, replacement).
const FOREIGN_SYMBOLS: &[(&str, &str, &str)] = &[
    ("**", "PotatoLang writes powers with '^'.", "^"),
    ("&&", "PotatoLang writes 'and'.", "and"),
    ("||", "PotatoLang writes 'or'.", "or"),
    ("//", "Comments start with '#'.", "#"),
];

/// Is this line blank or only a comment?
pub fn is_comment_line(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || t.starts_with('#')
}

fn syntax(line: usize, col: usize, len: usize, msg: impl Into<String>) -> PotatoError {
    PotatoError::syntax(line, col, len, msg)
}

/// Lex a single line. `line_no` is used for error positions. `col_offset` is added to every column
/// (used when lexing the code inside a string interpolation).
pub fn lex_line(line: &str, line_no: usize, col_offset: usize) -> PResult<Vec<Token>> {
    let mut toks = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let col = |i: usize| i + 1 + col_offset;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() || c == '\u{feff}' {
            i += 1;
            continue;
        }
        // Comments run to the end of the line.
        if c == '#' {
            break;
        }
        let start = i;
        if c.is_ascii_digit() {
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                i += 1;
            }
            let mut is_float = false;
            if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
                is_float = true;
                i += 1;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                    i += 1;
                }
            }
            if i < chars.len() && (chars[i].is_alphabetic() || chars[i] == '_') {
                let mut j = i;
                while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                let word: String = chars[start..j].iter().collect();
                return Err(syntax(line_no, col(start), j - start, format!("'{}' isn't a number or a name.", word))
                    .with_code(codes::NUMBER)
                    .with_hint("Names have to start with a letter, like 'spud2' instead of '2spud'."));
            }
            let text: String = chars[start..i].iter().filter(|c| **c != '_').collect();
            let tok = if is_float {
                match text.parse::<f64>() {
                    Ok(f) => Tok::Float(f),
                    Err(_) => return Err(syntax(line_no, col(start), i - start, "I can't read this number.").with_code(codes::NUMBER)),
                }
            } else {
                match text.parse::<i64>() {
                    Ok(n) => Tok::Int(n),
                    Err(_) => {
                        return Err(syntax(line_no, col(start), i - start, "This number is too big for a potato.")
                            .with_code(codes::NUMBER)
                            .with_hint("Whole numbers can go up to 9223372036854775807. Use a float (like 1.0) for bigger, rougher numbers."))
                    }
                }
            };
            toks.push(Token { tok, col: col(start), len: i - start });
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            toks.push(Token { tok: Tok::Ident(word), col: col(start), len: i - start });
            continue;
        }
        if c == '\'' {
            // 1.0 allowed 'single quotes'. 2.0 has one kind of text.
            let mut j = i + 1;
            while j < chars.len() && chars[j] != '\'' {
                j += 1;
            }
            let mut e = syntax(line_no, col(start), (j + 1).min(chars.len()) - start, "Text uses double quotes in PotatoLang.").with_code(codes::OLD_SYNTAX);
            if j < chars.len() {
                let inner: String = chars[i + 1..j].iter().collect();
                e = e.with_fix(line_no, col(start), j + 1 - start, quote_text(&inner));
            }
            return Err(e);
        }
        if c == '"' {
            i += 1;
            let mut pieces = Vec::new();
            let mut lit = String::new();
            let mut closed = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch == '"' {
                    closed = true;
                    i += 1;
                    break;
                }
                if ch == '\\' {
                    let e = chars.get(i + 1).copied();
                    let real = match e {
                        Some('n') => '\n',
                        Some('t') => '\t',
                        Some('r') => '\r',
                        Some('0') => '\0',
                        Some('"') => '"',
                        Some('\\') => '\\',
                        Some('{') => '{',
                        Some('}') => '}',
                        _ => {
                            let shown = e.map(|c| format!("\\{}", c)).unwrap_or_else(|| "\\".into());
                            return Err(syntax(line_no, col(i), if e.is_some() { 2 } else { 1 }, format!("'{}' isn't an escape I know.", shown))
                                .with_code(codes::TEXT)
                                .with_hint("The escapes are \\n \\t \\r \\0 \\\" \\\\ \\{ \\}. For a real backslash, write \\\\.")
                                .with_fix(line_no, col(i), 1, "\\\\"));
                        }
                    };
                    lit.push(real);
                    i += 2;
                    continue;
                }
                if ch == '}' {
                    return Err(syntax(line_no, col(i), 1, "This '}' in the text has no '{' before it.")
                        .with_code(codes::TEXT)
                        .with_hint("To show a real brace in text, write \\}.")
                        .with_fix(line_no, col(i), 1, "\\}"));
                }
                if ch == '{' {
                    // Find the matching close brace, skipping over nested strings.
                    let code_start = i + 1;
                    let mut j = code_start;
                    let mut depth = 1;
                    let mut in_str = false;
                    while j < chars.len() {
                        let cj = chars[j];
                        if in_str {
                            if cj == '\\' {
                                j += 1;
                            } else if cj == '"' {
                                in_str = false;
                            }
                        } else if cj == '"' {
                            in_str = true;
                        } else if cj == '{' {
                            depth += 1;
                        } else if cj == '}' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        j += 1;
                    }
                    if j >= chars.len() {
                        return Err(syntax(line_no, col(i), 1, "This '{' inside the text never gets its '}'.")
                            .with_code(codes::TEXT)
                            .with_hint("To show a real brace in text, write \\{.")
                            .with_fix(line_no, col(i), 1, "\\{"));
                    }
                    let code: String = chars[code_start..j].iter().collect();
                    if code.trim().is_empty() {
                        return Err(syntax(line_no, col(i), j - i + 1, "These braces are empty.")
                            .with_code(codes::TEXT)
                            .with_hint("Put a value inside, like \"Hi {name}\", or write \\{ for a real brace."));
                    }
                    if !lit.is_empty() {
                        pieces.push(StrPiece::Lit(std::mem::take(&mut lit)));
                    }
                    pieces.push(StrPiece::Code(code, col(code_start)));
                    i = j + 1;
                    continue;
                }
                lit.push(ch);
                i += 1;
            }
            if !closed {
                return Err(syntax(line_no, col(start), 1, "This text starts with \" but never ends.")
                    .with_code(codes::TEXT)
                    .with_hint("Add a \" at the end of the text. Text can't go over more than one line; use \\n for a line break.")
                    .with_fix(line_no, col(chars.len()), 0, "\""));
            }
            if !lit.is_empty() || pieces.is_empty() {
                pieces.push(StrPiece::Lit(lit));
            }
            toks.push(Token { tok: Tok::Str(pieces), col: col(start), len: i - start });
            continue;
        }
        if i + 1 < chars.len() {
            let two: String = chars[i..i + 2].iter().collect();
            if let Some((_, msg, rep)) = FOREIGN_SYMBOLS.iter().find(|(s, _, _)| *s == two) {
                return Err(syntax(line_no, col(i), 2, format!("'{}' isn't PotatoLang. {}", two, msg)).with_code(codes::OLD_SYNTAX).with_fix(line_no, col(i), 2, *rep));
            }
            if let Some(s) = TWO_CHAR.iter().find(|s| **s == two) {
                toks.push(Token { tok: Tok::Sym(s), col: col(i), len: 2 });
                i += 2;
                continue;
            }
        }
        let one = c.to_string();
        if let Some(s) = ONE_CHAR.iter().find(|s| **s == one) {
            toks.push(Token { tok: Tok::Sym(s), col: col(i), len: 1 });
            i += 1;
            continue;
        }
        let mut e = syntax(line_no, col(i), 1, format!("I don't know what to do with '{}' here.", c)).with_code(codes::UNEXPECTED);
        match c {
            '“' | '”' => e = e.with_hint("That's a curly quote. PotatoLang wants plain straight quotes: \"like this\".").with_fix(line_no, col(i), 1, "\""),
            ';' => e = e.with_code(codes::OLD_SYNTAX).with_hint("PotatoLang doesn't need semicolons. One statement per line.").with_fix(line_no, col(i), 1, ""),
            ':' => {
                e = e.with_code(codes::OLD_SYNTAX).with_hint("Blocks don't need ':'. The block runs until its 'end'.");
                if chars[i + 1..].iter().all(|c| c.is_whitespace()) {
                    e = e.with_fix(line_no, col(i), 1, "");
                }
            }
            '!' => e = e.with_code(codes::OLD_SYNTAX).with_hint("PotatoLang writes 'not'.").with_fix(line_no, col(i), 1, "not "),
            '{' | '}' => e = e.with_code(codes::OLD_SYNTAX).with_hint("Blocks start with their keyword line and close with 'end'. Braces only appear inside text, like \"Hi {name}\"."),
            '.' => e = e.with_hint("Decimal numbers need a digit on both sides of the dot, like 0.5. Ranges are written a..b."),
            _ => {}
        }
        return Err(e);
    }
    Ok(toks)
}

/// A PotatoLang text literal (with quotes) that means exactly `s`.
pub fn quote_text(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
