//! The 1.0 "Russet" lexer, kept only for `potato migrate`.

use crate::error::{PResult, PotatoError};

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

const TWO_CHAR: &[&str] = &["==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "&&", "||"];
const ONE_CHAR: &[&str] = &["+", "-", "*", "/", "%", "^", "(", ")", "[", "]", ",", "=", "<", ">", "!", "{", "}"];

/// Is this line a comment (or blank)? `btw` only counts as a comment at the start of a line.
pub fn is_comment_line(line: &str) -> bool {
    let t = line.trim();
    t.is_empty()
        || t.starts_with('#')
        || t.starts_with("//")
        || t == "btw"
        || t.starts_with("btw ")
        || t.starts_with("btw\t")
}

/// Lex a single line. `line_no` is used for error positions. `col_offset` is added to every column
/// (used when lexing the code inside a string interpolation).
pub fn lex_line(line: &str, line_no: usize, col_offset: usize) -> PResult<Vec<Token>> {
    let mut toks = Vec::new();
    if col_offset == 0 && is_comment_line(line) {
        return Ok(toks);
    }
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let col = |i: usize| i + 1 + col_offset;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() || c == '\u{feff}' {
            i += 1;
            continue;
        }
        // Trailing comments.
        if c == '#' || (c == '/' && chars.get(i + 1) == Some(&'/')) {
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
                return Err(PotatoError::syntax(line_no, col(start), j - start, format!("'{}' isn't a number or a name.", word))
                    .with_hint("Names have to start with a letter, like 'spud2' instead of '2spud'."));
            }
            let text: String = chars[start..i].iter().filter(|c| **c != '_').collect();
            let tok = if is_float {
                match text.parse::<f64>() {
                    Ok(f) => Tok::Float(f),
                    Err(_) => return Err(PotatoError::syntax(line_no, col(start), i - start, "I can't read this number.")),
                }
            } else {
                match text.parse::<i64>() {
                    Ok(n) => Tok::Int(n),
                    Err(_) => {
                        return Err(PotatoError::syntax(line_no, col(start), i - start, "This number is too big for a potato.")
                            .with_hint("Whole numbers can go up to 9223372036854775807."))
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
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != '\'' {
                s.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return Err(PotatoError::syntax(line_no, col(start), 1, "This text starts with ' but never ends.")
                    .with_hint("Add a ' at the end of the text."));
            }
            i += 1;
            toks.push(Token { tok: Tok::Str(vec![StrPiece::Lit(s)]), col: col(start), len: i - start });
            continue;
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
                if ch == '\\' && i + 1 < chars.len() {
                    let e = chars[i + 1];
                    match e {
                        'n' => lit.push('\n'),
                        't' => lit.push('\t'),
                        'r' => lit.push('\r'),
                        '0' => lit.push('\0'),
                        '"' => lit.push('"'),
                        '\\' => lit.push('\\'),
                        '{' => lit.push('{'),
                        '}' => lit.push('}'),
                        '\'' => lit.push('\''),
                        other => {
                            lit.push('\\');
                            lit.push(other);
                        }
                    }
                    i += 2;
                    continue;
                }
                if ch == '{' && chars.get(i + 1) == Some(&'{') {
                    lit.push('{');
                    i += 2;
                    continue;
                }
                if ch == '}' && chars.get(i + 1) == Some(&'}') {
                    lit.push('}');
                    i += 2;
                    continue;
                }
                if ch == '{' {
                    // Find the matching close brace, skipping over nested strings.
                    let code_start = i + 1;
                    let mut j = code_start;
                    let mut depth = 1;
                    let mut in_str = false;
                    // A nested string inside the braces may be written "like this" or \"like this\".
                    let mut escaped_quotes = false;
                    while j < chars.len() {
                        let cj = chars[j];
                        let next_is_quote = chars.get(j + 1) == Some(&'"');
                        if in_str {
                            if escaped_quotes {
                                if cj == '\\' && next_is_quote {
                                    in_str = false;
                                    j += 1;
                                }
                            } else if cj == '\\' {
                                j += 1;
                            } else if cj == '"' {
                                in_str = false;
                            }
                        } else if cj == '\\' && next_is_quote {
                            in_str = true;
                            escaped_quotes = true;
                            j += 1;
                        } else if cj == '"' {
                            in_str = true;
                            escaped_quotes = false;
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
                        return Err(PotatoError::syntax(line_no, col(i), 1, "This '{' inside the text never gets its '}'.")
                            .with_hint("To show a real brace in text, write \\{ or {{."));
                    }
                    let code: String = chars[code_start..j].iter().collect::<String>().replace("\\\"", "\"");
                    if code.trim().is_empty() {
                        return Err(PotatoError::syntax(line_no, col(i), j - i + 1, "These braces are empty.")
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
                return Err(PotatoError::syntax(line_no, col(start), 1, "This text starts with \" but never ends.")
                    .with_hint("Add a \" at the end of the text."));
            }
            if !lit.is_empty() || pieces.is_empty() {
                pieces.push(StrPiece::Lit(lit));
            }
            toks.push(Token { tok: Tok::Str(pieces), col: col(start), len: i - start });
            continue;
        }
        if i + 1 < chars.len() {
            let two: String = chars[i..i + 2].iter().collect();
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
        let hint = match c {
            '“' | '”' => Some("That's a curly quote. PotatoLang wants plain straight quotes: \"like this\"."),
            ';' => Some("PotatoLang doesn't need semicolons. One statement per line is enough."),
            '.' => Some("Decimal numbers need a digit on both sides of the dot, like 0.5."),
            _ => None,
        };
        let mut e = PotatoError::syntax(line_no, col(i), 1, format!("I don't know what to do with '{}' here.", c));
        if let Some(h) = hint {
            e = e.with_hint(h);
        }
        return Err(e);
    }
    Ok(toks)
}
