//! `potato fmt`: print a program in its one canonical form, without changing what it means.
//!
//! Yukon uses the F3/F4 AST, desire-path rewrites and Python precedence. Four spaces, double
//! quotes, comments kept, at most one blank line. The phase-1 adapter stays for legacy tools.

use crate::error::PResult;
use crate::lexer::{is_comment_line, lex_line, Tok, Token};
use crate::parser::{parse_program, KEYWORDS};

/// How a line affects indentation.
pub enum LineShape {
    Plain,
    Opens,
    Closes,
    /// `elif` / `else`.
    Middle,
}

pub fn line_shape(toks: &[Token]) -> LineShape {
    let Some(w0) = toks.first().and_then(|t| t.word()) else { return LineShape::Plain };
    match w0 {
        "end" => LineShape::Closes,
        "elif" | "else" => LineShape::Middle,
        "if" | "while" | "for" | "repeat" | "fn" | "test" => LineShape::Opens,
        _ => LineShape::Plain,
    }
}

/// Does this token end a value (so a following `(` is a call and `[` is an index)?
fn ends_value(t: &Token) -> bool {
    match &t.tok {
        Tok::Ident(w) => !KEYWORDS.contains(&w.as_str()) || matches!(w.as_str(), "true" | "false" | "nothing"),
        Tok::Int(_) | Tok::Float(_) | Tok::Str(_) => true,
        Tok::Sym(s) => matches!(*s, ")" | "]"),
    }
}

/// The canonical text of one line of tokens. `raw` is the original line (strings are copied
/// from it exactly as written).
pub fn render_tokens(toks: &[Token], raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut prev: Option<&Token> = None;
    let mut prev_unary_minus = false;
    for t in toks {
        let text: String = match &t.tok {
            Tok::Sym(s) => s.to_string(),
            Tok::Ident(w) => w.clone(),
            _ => chars[t.col - 1..t.col - 1 + t.len].iter().collect(),
        };
        let space = match prev {
            None => false,
            Some(p) => {
                if prev_unary_minus || p.is_sym("(") || p.is_sym("[") || p.is_sym("..") {
                    false
                } else if t.is_sym(")") || t.is_sym("]") || t.is_sym(",") || t.is_sym("..") {
                    false
                } else if (t.is_sym("(") || t.is_sym("[")) && ends_value(p) {
                    false
                } else {
                    true
                }
            }
        };
        if space {
            out.push(' ');
        }
        // A minus is unary when it does not follow a value.
        prev_unary_minus = t.is_sym("-") && !prev.map(ends_value).unwrap_or(false);
        out.push_str(&text);
        prev = Some(t);
    }
    out
}

/// The comment at the end of a line of code (from '#', outside text), if any.
fn trailing_comment(raw: &str, toks: &[Token]) -> Option<String> {
    let last = toks.last()?;
    let rest: String = raw.chars().skip(last.end() - 1).collect();
    let i = rest.find('#')?;
    Some(rest[i..].trim_end().to_string())
}

/// Format `src`. Fails (without changing anything) if the program has a syntax error.
fn format_legacy(src: &str) -> PResult<String> {
    parse_program(src)?;
    let mut out = String::new();
    let mut depth: usize = 0;
    let mut blank_run = 0;
    for (i, raw) in src.lines().enumerate() {
        let raw = raw.trim_end_matches('\r');
        let line = raw.trim();
        if line.is_empty() {
            blank_run += 1;
            if blank_run == 1 && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        blank_run = 0;
        if is_comment_line(line) {
            out.push_str(&"    ".repeat(depth));
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let toks = lex_line(raw, i + 1, 0)?;
        let here = match line_shape(&toks) {
            LineShape::Closes => {
                depth = depth.saturating_sub(1);
                depth
            }
            LineShape::Middle => depth.saturating_sub(1),
            LineShape::Opens => {
                depth += 1;
                depth - 1
            }
            LineShape::Plain => depth,
        };
        out.push_str(&"    ".repeat(here));
        out.push_str(&render_tokens(&toks, raw));
        if let Some(c) = trailing_comment(raw, &toks) {
            out.push(' ');
            out.push_str(&c);
        }
        out.push('\n');
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    Ok(out)
}

/// For the REPL: how many blocks are still open after these lines?
pub fn open_blocks(src: &str) -> usize {
    let mut depth: usize = 0;
    for (i, raw) in src.lines().enumerate() {
        let toks = match lex_line(raw, i + 1, 0) {
            Ok(t) => t,
            Err(_) => return 0,
        };
        match line_shape(&toks) {
            LineShape::Closes => depth = depth.saturating_sub(1),
            LineShape::Opens => depth += 1,
            _ => {}
        }
    }
    depth
}


pub mod foreign;
mod printer;
mod canonical;
mod walk;

/// Format Yukon, rejecting unsupported foreign forms without changing the file.
/// Unlike the phase-1 adapter, this API retains all v2 diagnostics.
pub fn format_yukon(src: &str, file: &str) -> Result<String, Vec<crate::error::Diag>> {
    if file.ends_with(".py") {
        return Err(vec![crate::error::Diag::new(
            "E126",
            "potato fmt formats .ptl files; Python (.py) files are left unchanged",
        )
        .at(crate::error::Span::point(file, 1, 1))]);
    }
    let normalized = foreign::normalize(src, file);
    if normalized.diags.iter().any(|d| d.is_error()) { return Err(foreign::parse_program(src, file).1); }
    let source = reindent(&normalized.source, file);
    let (mut program, diags) = crate::yukon::parser::parse_program(&source, file);
    if diags.iter().any(|d| d.is_error()) { return Err(foreign::parse_program(src, file).1); }
    canonical::program(&mut program);
    let out = printer::program(&program, &source);
    let (_, after) = crate::yukon::parser::parse_program(&out, file);
    if after.iter().any(|d| d.is_error()) { return Err(after); }
    Ok(out)
}

/// CLI/phase-1 adapter. The old grammar remains available to the legacy runtime and examples.
pub fn format_source(src: &str) -> PResult<String> {
    let legacy = crate::yukon::lexer::lex(src, "fmt.ptl").tokens.iter().any(|t| {
        matches!(&t.tok, crate::yukon::lexer::Tok::Name(n) if matches!(n.as_str(), "say" | "ret" | "repeat" | "write"))

    });
    if legacy && crate::parser::parse_program(src).is_ok() { return format_legacy(src); }
    format_yukon(src, "fmt.ptl").map_err(|diags| {
        let d = diags.iter().find(|d| d.is_error()).unwrap();
        let a = d.at.as_ref();
        crate::error::PotatoError::syntax(a.map(|a| a.line).unwrap_or(0), a.map(|a| a.col).unwrap_or(0), a.map(|a| a.end_col.saturating_sub(a.col)).unwrap_or(0), &d.msg)
            .with_code(crate::error::registry::lookup(&d.code).map(|c| c.code.as_str()).unwrap_or("E112")).maybe_hint(d.hint.clone())
    })
}


// Explicit ends determine whitespace. Never insert/delete an end or infer scope from indentation.
fn reindent(src: &str, file: &str) -> String {
    use crate::yukon::lexer::{lex, Kw, Tok};
    use crate::error::{Edit, Span};
    let mut depth = 0usize;
    let mut edits = Vec::new();
    let lines: Vec<_> = src.lines().collect();
    for t in lex(src, file).tokens.iter().filter(|t| t.line_start && !matches!(t.tok, Tok::Eof | Tok::Newline)) {
        let middle = matches!(t.tok, Tok::Kw(Kw::Elif | Kw::Else));
        if matches!(t.tok, Tok::Kw(Kw::End)) { depth = depth.saturating_sub(1); }
        let here = if middle { depth.saturating_sub(1) } else { depth };
        let raw = lines.get(t.pos.line as usize - 1).copied().unwrap_or("");
        let len = raw.chars().take_while(|c| matches!(c, ' ' | '\t' | '\x0c')).count();
        edits.push(Edit { at: Span::on_line(file, t.pos.line as usize, 1, len + 1), new: "    ".repeat(here) });
        if matches!(t.tok, Tok::Kw(Kw::Fn | Kw::If | Kw::For | Kw::While | Kw::Test)) || matches!(&t.tok, Tok::Name(n) if matches!(n.as_str(), "extern" | "export")) { depth += 1; }
    }
    crate::error::diag::apply_edits(src, file, &edits).unwrap_or_else(|_| src.into())
}
