//! Diagnostics v2: the `ptl.diag/2` record, span strings and fixes (DESIGN-YUKON §3.2–3.3).
//!
//! A `Diag` is one root cause. Build it with the chained setters, then render it with
//! `render` (text) or `to_json` (JSON):
//!
//! ```
//! use potatolang::error::diag::{Diag, Fix, Span};
//! let d = Diag::new("E107", "`total` is a let, it cannot change")
//!     .at(Span::on_line("src/main.ptl", 12, 5, 10))
//!     .sym("fn tally")
//!     .hint("make it a var")
//!     .fix(Fix::machine("E107.use-var", "change `let total` to `var total`")
//!         .edit(Span::on_line("src/main.ptl", 11, 5, 8), "var"));
//! assert_eq!(d.one_line(), "src/main.ptl:12:5-10 E107 `total` is a let, it cannot change; fix(machine) 11:5-8 => var");
//! ```

use super::PotatoError;

/// Longest `src`, `left` and `right` text kept in a diagnostic, in characters.
pub const MAX_QUOTE: usize = 200;
/// Longest value preview in `locals`, in characters.
pub const MAX_LOCAL: usize = 80;

// ---------------------------------------------------------------------------------------------
// Spans

/// A source range. Lines and columns are 1-based, columns count Unicode scalars, and the end is
/// exclusive. `line == 0` means "the whole file" (no particular place).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
}

impl Span {
    pub fn new(file: impl Into<String>, line: usize, col: usize, end_line: usize, end_col: usize) -> Span {
        Span { file: file.into(), line, col, end_line, end_col }
    }

    /// A range on one line: columns `col` up to (not including) `end_col`.
    pub fn on_line(file: impl Into<String>, line: usize, col: usize, end_col: usize) -> Span {
        Span::new(file, line, col, line, end_col)
    }

    /// A zero-length span: an insertion point.
    pub fn point(file: impl Into<String>, line: usize, col: usize) -> Span {
        Span::new(file, line, col, line, col)
    }

    /// The whole of line `line` in `source`, without its leading indentation.
    pub fn whole_line(file: impl Into<String>, source: &str, line: usize) -> Span {
        let text = line_text(source, line).unwrap_or("");
        let indent = text.chars().take_while(|c| c.is_whitespace()).count();
        Span::on_line(file, line, indent + 1, text.chars().count() + 1)
    }

    pub fn is_point(&self) -> bool {
        self.line == self.end_line && self.col == self.end_col
    }

    /// `PATH:L:C-C2` (one line) or `PATH:L:C-L2:C2`.
    pub fn render(&self) -> String {
        format!("{}:{}", self.file, self.rel())
    }

    /// Like `render`, but without the path when the span is in `base_file` (used inside fixes).
    pub fn render_in(&self, base_file: &str) -> String {
        if self.file == base_file {
            self.rel()
        } else {
            self.render()
        }
    }

    fn rel(&self) -> String {
        if self.end_line == self.line {
            format!("{}:{}-{}", self.line, self.col, self.end_col)
        } else {
            format!("{}:{}-{}:{}", self.line, self.col, self.end_line, self.end_col)
        }
    }

    /// Parse a span string. The path may contain `:` and `-`.
    /// `^(?<file>.+):(?<l>\d+):(?<c>\d+)-(?:(?<l2>\d+):)?(?<c2>\d+)$`
    pub fn parse(s: &str) -> Option<Span> {
        let sp = Span::parse_in(s, "")?;
        if sp.file.is_empty() {
            None
        } else {
            Some(sp)
        }
    }

    /// Parse a span string whose path may be left out (`11:5-8`); then the path is `base_file`.
    pub fn parse_in(s: &str, base_file: &str) -> Option<Span> {
        let (left, right) = s.rsplit_once('-')?;
        let num = |t: &str| -> Option<usize> {
            if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
                None
            } else {
                t.parse().ok()
            }
        };
        let mut parts = left.rsplitn(3, ':');
        let col = num(parts.next()?)?;
        let line = num(parts.next()?)?;
        let file = match parts.next() {
            Some(f) if !f.is_empty() => f.to_string(),
            Some(_) => return None,
            None => base_file.to_string(),
        };
        let (end_line, end_col) = match right.split_once(':') {
            Some((l2, c2)) => (num(l2)?, num(c2)?),
            None => (line, num(right)?),
        };
        if (end_line, end_col) < (line, col) {
            return None;
        }
        Some(Span { file, line, col, end_line, end_col })
    }
}

// ---------------------------------------------------------------------------------------------
// Fixes

/// How safe a fix is to apply (`app` in JSON).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum App {
    /// Keeps the intent, parses and checks; `potato fix` applies it.
    Machine,
    /// Parses, but the meaning may differ.
    Maybe,
    /// Contains `⟨…⟩` holes; never applied automatically.
    Placeholder,
}

impl App {
    pub fn as_str(self) -> &'static str {
        match self {
            App::Machine => "machine",
            App::Maybe => "maybe",
            App::Placeholder => "placeholder",
        }
    }

    pub fn parse(s: &str) -> Option<App> {
        match s {
            "machine" => Some(App::Machine),
            "maybe" => Some(App::Maybe),
            "placeholder" => Some(App::Placeholder),
            _ => None,
        }
    }
}

/// Replace the text at `at` with `new` (an empty `at` inserts, an empty `new` deletes).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Edit {
    pub at: Span,
    pub new: String,
}

/// One suggested repair. The edits are atomic and may span files.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fix {
    /// Stable id like `E107.use-var`.
    pub id: String,
    pub app: App,
    pub title: String,
    pub edits: Vec<Edit>,
}

impl Fix {
    pub fn new(id: impl Into<String>, app: App, title: impl Into<String>) -> Fix {
        Fix { id: id.into(), app, title: title.into(), edits: Vec::new() }
    }
    pub fn machine(id: impl Into<String>, title: impl Into<String>) -> Fix {
        Fix::new(id, App::Machine, title)
    }
    pub fn maybe(id: impl Into<String>, title: impl Into<String>) -> Fix {
        Fix::new(id, App::Maybe, title)
    }
    pub fn placeholder(id: impl Into<String>, title: impl Into<String>) -> Fix {
        Fix::new(id, App::Placeholder, title)
    }
    pub fn edit(mut self, at: Span, new: impl Into<String>) -> Fix {
        self.edits.push(Edit { at, new: new.into() });
        self
    }

    /// Every file this fix touches, sorted, without repeats.
    pub fn files(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.edits.iter().map(|e| e.at.file.as_str()).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Apply this fix's edits for `file` to `source` (see `apply_edits`).
    pub fn apply(&self, file: &str, source: &str) -> Result<String, String> {
        apply_edits(source, file, &self.edits)
    }
}

/// Apply the edits that target `file` to `source`, bottom-up. Overlapping edits (two edits that
/// share a character, or two insertions at the same point) are refused, as is a span outside
/// the text. Edits for other files are ignored.
pub fn apply_edits(source: &str, file: &str, edits: &[Edit]) -> Result<String, String> {
    let starts = line_starts(source);
    let mut ranges: Vec<(usize, usize, &str)> = Vec::new();
    for e in edits.iter().filter(|e| e.at.file == file) {
        let a = offset(source, &starts, e.at.line, e.at.col).ok_or_else(|| format!("edit at {} is outside the text", e.at.render()))?;
        let b = offset(source, &starts, e.at.end_line, e.at.end_col).ok_or_else(|| format!("edit at {} is outside the text", e.at.render()))?;
        if b < a {
            return Err(format!("edit at {} ends before it starts", e.at.render()));
        }
        ranges.push((a, b, e.new.as_str()));
    }
    ranges.sort_by(|x, y| (x.0, x.1).cmp(&(y.0, y.1)));
    for w in ranges.windows(2) {
        let (a0, b0, _) = w[0];
        let (a1, _, _) = w[1];
        if a1 < b0 || (a0 == a1 && a0 == b0) {
            return Err("two edits overlap".to_string());
        }
    }
    let mut out = source.to_string();
    for (a, b, new) in ranges.into_iter().rev() {
        out.replace_range(a..b, new);
    }
    Ok(out)
}

fn line_starts(source: &str) -> Vec<usize> {
    let mut v = vec![0];
    for (i, b) in source.bytes().enumerate() {
        if b == b'\n' {
            v.push(i + 1);
        }
    }
    v
}

/// Byte offset of (line, col). Column `len + 1` (end of line) is allowed; so is the point just
/// after the last line, for appending.
fn offset(source: &str, starts: &[usize], line: usize, col: usize) -> Option<usize> {
    if line == 0 || col == 0 {
        return None;
    }
    if line == starts.len() + 1 && col == 1 && !source.ends_with('\n') {
        return None;
    }
    let start = *starts.get(line - 1)?;
    let end = source[start..].find('\n').map(|i| start + i).unwrap_or(source.len());
    let text = &source[start..end];
    let text = text.strip_suffix('\r').unwrap_or(text);
    let mut it = text.char_indices();
    for _ in 1..col {
        it.next()?;
    }
    Some(start + it.next().map(|(i, _)| i).unwrap_or(text.len()))
}

// ---------------------------------------------------------------------------------------------
// The diagnostic

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }

    /// The severity a code has by its letter: `W` warns, `P` informs, the rest are errors.
    pub fn of_code(code: &str) -> Severity {
        match code.as_bytes().first() {
            Some(b'W') => Severity::Warning,
            // P800-P899 are profile notes; P900+ are Python interop faults (I1).
            Some(b'P') if code.as_bytes().get(1) == Some(&b'9') => Severity::Error,
            Some(b'P') => Severity::Info,
            _ => Severity::Error,
        }
    }
}

/// Another place that explains this diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Related {
    pub at: Span,
    pub msg: String,
}

/// One frame of a runtime stack (innermost first in `Diag::stack`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Frame {
    pub sym: String,
    pub at: Span,
}

/// One root cause (`ptl.diag/2`). Empty `Option`s and lists are left out of the JSON.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Diag {
    pub code: String,
    pub sev: Severity,
    pub at: Option<Span>,
    /// The enclosing symbol, like `fn tally`, `test "sums"` or `type Point`.
    pub sym: Option<String>,
    pub msg: String,
    pub hint: Option<String>,
    pub expected: Option<String>,
    pub found: Option<String>,
    /// The source line at `at`, as written.
    pub src: Option<String>,
    /// Best first.
    pub fixes: Vec<Fix>,
    /// The two sides of a failed `assert a == b` (always shown).
    pub left: Option<String>,
    pub right: Option<String>,
    /// Tensor operand shapes `(left, right)` (always shown).
    pub shapes: Option<(String, String)>,
    // `--format detailed` only:
    pub related: Vec<Related>,
    pub stack: Vec<Frame>,
    /// The innermost frame's locals, in order.
    pub locals: Vec<(String, String)>,
}

impl Diag {
    /// A diagnostic with the severity its code implies.
    pub fn new(code: impl Into<String>, msg: impl Into<String>) -> Diag {
        let code = code.into();
        Diag {
            sev: Severity::of_code(&code),
            code,
            at: None,
            sym: None,
            msg: msg.into(),
            hint: None,
            expected: None,
            found: None,
            src: None,
            fixes: Vec::new(),
            left: None,
            right: None,
            shapes: None,
            related: Vec::new(),
            stack: Vec::new(),
            locals: Vec::new(),
        }
    }

    pub fn at(mut self, at: Span) -> Diag {
        self.at = Some(at);
        self
    }
    pub fn sev(mut self, sev: Severity) -> Diag {
        self.sev = sev;
        self
    }
    pub fn sym(mut self, sym: impl Into<String>) -> Diag {
        self.sym = Some(sym.into());
        self
    }
    pub fn hint(mut self, hint: impl Into<String>) -> Diag {
        self.hint = Some(hint.into());
        self
    }
    pub fn expected(mut self, expected: impl Into<String>) -> Diag {
        self.expected = Some(expected.into());
        self
    }
    pub fn found(mut self, found: impl Into<String>) -> Diag {
        self.found = Some(found.into());
        self
    }
    pub fn src(mut self, src: impl Into<String>) -> Diag {
        self.src = Some(clip(&src.into(), MAX_QUOTE));
        self
    }
    pub fn fix(mut self, fix: Fix) -> Diag {
        self.fixes.push(fix);
        self
    }
    pub fn sides(mut self, left: impl Into<String>, right: impl Into<String>) -> Diag {
        self.left = Some(clip(&left.into(), MAX_QUOTE));
        self.right = Some(clip(&right.into(), MAX_QUOTE));
        self
    }
    pub fn shapes(mut self, left: impl Into<String>, right: impl Into<String>) -> Diag {
        self.shapes = Some((left.into(), right.into()));
        self
    }
    pub fn related(mut self, at: Span, msg: impl Into<String>) -> Diag {
        self.related.push(Related { at, msg: msg.into() });
        self
    }
    pub fn frame(mut self, sym: impl Into<String>, at: Span) -> Diag {
        self.stack.push(Frame { sym: sym.into(), at });
        self
    }
    pub fn local(mut self, name: impl Into<String>, value: impl Into<String>) -> Diag {
        self.locals.push((name.into(), clip(&value.into(), MAX_LOCAL)));
        self
    }

    /// Fill `src` and `sym` from the source text when they are not set yet.
    pub fn with_source(mut self, source: &str) -> Diag {
        if let Some(at) = &self.at {
            if self.src.is_none() {
                if let Some(t) = line_text(source, at.line) {
                    self.src = Some(clip(t, MAX_QUOTE));
                }
            }
            if self.sym.is_none() {
                self.sym = enclosing_symbol(source, at.line).map(|(_, s)| s);
            }
        }
        self
    }

    /// Keep only the fixes that `parses` accepts after they are applied to `source` (the file
    /// `file`). This is the publication invariant: no fix is shown that does not parse.
    pub fn retain_parsing_fixes(&mut self, file: &str, source: &str, parses: impl Fn(&str) -> bool) {
        self.fixes.retain(|f| f.files() == [file] && f.apply(file, source).map(|s| parses(&s)).unwrap_or(false));
    }

    pub fn is_error(&self) -> bool {
        self.sev == Severity::Error
    }

    /// The file this diagnostic is in ("" when it has no place).
    pub fn file(&self) -> &str {
        self.at.as_ref().map(|a| a.file.as_str()).unwrap_or("")
    }

    /// Sort key: file, line, col, code (then the rest, so the order is total).
    pub fn sort_key(&self) -> (&str, usize, usize, &str, usize, usize, &str) {
        match &self.at {
            Some(a) => (a.file.as_str(), a.line, a.col, self.code.as_str(), a.end_line, a.end_col, self.msg.as_str()),
            None => ("", 0, 0, self.code.as_str(), 0, 0, self.msg.as_str()),
        }
    }
}

/// Sort diagnostics by file, line, col, code and drop exact duplicates.
pub fn sort_diags(diags: &mut Vec<Diag>) {
    diags.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    diags.dedup();
}

// ---------------------------------------------------------------------------------------------
// Sources

/// File texts by path, for renderers that quote source (`--pretty`, `--format detailed`).
#[derive(Debug, Clone, Default)]
pub struct SourceMap {
    files: Vec<(String, String)>,
}

impl SourceMap {
    pub fn new() -> SourceMap {
        SourceMap::default()
    }
    pub fn single(file: impl Into<String>, text: impl Into<String>) -> SourceMap {
        let mut m = SourceMap::new();
        m.add(file, text);
        m
    }
    pub fn add(&mut self, file: impl Into<String>, text: impl Into<String>) {
        let file = file.into();
        let text = text.into();
        match self.files.iter_mut().find(|(f, _)| *f == file) {
            Some(slot) => slot.1 = text,
            None => self.files.push((file, text)),
        }
    }
    pub fn get(&self, file: &str) -> Option<&str> {
        self.files.iter().find(|(f, _)| f == file).map(|(_, t)| t.as_str())
    }
}

/// Line `line` (1-based) of `source`, without its line ending.
pub fn line_text(source: &str, line: usize) -> Option<&str> {
    if line == 0 {
        return None;
    }
    source.split('\n').nth(line - 1).map(|t| t.strip_suffix('\r').unwrap_or(t))
}

/// The top-level `fn`/`test`/`type` that contains `line`: (header line, symbol). A column-1
/// `end` between the header and `line` closes it, so top-level code has no symbol.
pub fn enclosing_symbol(source: &str, line: usize) -> Option<(usize, String)> {
    // Split once: walking back with `line_text` re-split the source for every line (quadratic
    // per diagnostic, cubic for a file full of errors).
    let lines: Vec<&str> = source.split('\n').take(line).map(|t| t.strip_suffix('\r').unwrap_or(t)).collect();
    if line == 0 || lines.len() < line {
        return None;
    }
    let mut l = line;
    while l > 0 {
        let text = lines[l - 1];
        if let Some(sym) = header_symbol(text) {
            return Some((l, sym));
        }
        if l != line && (text == "end" || text.starts_with("end ") || text.starts_with("end#")) {
            return None;
        }
        l -= 1;
    }
    None
}

/// `fn name(...)` → `fn name`; `test "x"` → `test "x"`; `type P(...)` → `type P`; also `def`.
fn header_symbol(text: &str) -> Option<String> {
    for kw in ["fn ", "def ", "type "] {
        if let Some(rest) = text.strip_prefix(kw) {
            let name: String = rest.trim_start().chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if name.is_empty() {
                return None;
            }
            let kw = if kw == "def " { "fn" } else { kw.trim_end() };
            return Some(format!("{kw} {name}"));
        }
    }
    let rest = text.strip_prefix("test ")?.trim_start();
    let q = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let body = &rest[1..];
    let end = body.find(q)?;
    Some(format!("test \"{}\"", &body[..end]))
}

/// Cut `s` to at most `max` characters, ending with `…` when cut.
pub fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

// ---------------------------------------------------------------------------------------------
// Bridge from phase-1 errors

impl PotatoError {
    /// This error as a v2 diagnostic in `file`. The old single fix becomes a `machine` fix only
    /// if the fixed source parses (the publication invariant); otherwise it is dropped.
    pub fn to_diag(&self, file: &str, source: &str) -> Diag {
        let mut d = Diag::new(self.code, self.message.clone());
        if let Some(h) = &self.hint {
            d = d.hint(h.clone());
        }
        let (line, col, len) = self.span(source);
        if line > 0 {
            d = d.at(Span::on_line(file, line, col, col + len));
        }
        if let Some(f) = &self.fix {
            let fix = Fix::machine(format!("{}.fix", self.code), f.describe(source)).edit(Span::on_line(file, f.line, f.col, f.col + f.len), f.replacement.clone());
            let parses = fix.apply(file, source).map(|fixed| crate::parser::parse_program(&fixed).is_ok()).unwrap_or(false);
            if parses {
                d = d.fix(fix);
            }
        }
        d.with_source(source)
    }
}
