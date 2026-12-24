//! Renderers for `Diag`: the one-line agent format (default), the `--pretty` human view with
//! Spud's voice, and JSON (`--json`, compact; `--format detailed` adds context). Output is a
//! pure function of the input, so the same diagnostics always give the same bytes.

use super::diag::{apply_edits, enclosing_symbol, line_text, Diag, Fix, Severity, SourceMap, Span};
use super::json_str;

/// JSON detail level (`--format concise|detailed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    #[default]
    Concise,
    Detailed,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s {
            "concise" => Some(Format::Concise),
            "detailed" => Some(Format::Detailed),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// A tiny JSON writer: keys come out in the order they are written.

#[derive(Clone)]
pub(crate) struct Obj {
    out: String,
    first: bool,
}

impl Obj {
    pub(crate) fn new() -> Obj {
        Obj { out: String::from("{"), first: true }
    }
    fn key(&mut self, k: &str) {
        if !self.first {
            self.out.push(',');
        }
        self.first = false;
        self.out.push_str(&json_str(k));
        self.out.push(':');
    }
    pub(crate) fn raw(mut self, k: &str, v: &str) -> Obj {
        self.key(k);
        self.out.push_str(v);
        self
    }
    pub(crate) fn str(self, k: &str, v: &str) -> Obj {
        let v = json_str(v);
        self.raw(k, &v)
    }
    pub(crate) fn opt_str(self, k: &str, v: Option<&str>) -> Obj {
        match v {
            Some(v) => self.str(k, v),
            None => self,
        }
    }
    pub(crate) fn num(self, k: &str, v: impl std::fmt::Display) -> Obj {
        let v = v.to_string();
        self.raw(k, &v)
    }
    pub(crate) fn bool(self, k: &str, v: bool) -> Obj {
        self.raw(k, if v { "true" } else { "false" })
    }
    pub(crate) fn finish(mut self) -> String {
        self.out.push('}');
        self.out
    }
}

pub(crate) fn json_list<I: IntoIterator<Item = String>>(items: I) -> String {
    let v: Vec<String> = items.into_iter().collect();
    format!("[{}]", v.join(","))
}

pub(crate) fn fix_json(f: &Fix) -> String {
    let edits = json_list(f.edits.iter().map(|e| Obj::new().str("at", &e.at.render()).str("new", &e.new).finish()));
    Obj::new().str("id", &f.id).str("app", f.app.as_str()).str("title", &f.title).raw("edits", &edits).finish()
}

// ---------------------------------------------------------------------------------------------
// JSON

impl Diag {
    /// Compact `ptl.diag/2` JSON (`--json`).
    pub fn to_json(&self) -> String {
        self.json_with(Format::Concise, &SourceMap::new(), &[])
    }

    /// `ptl.diag/2` JSON with the `--format detailed` fields (`snippet`, `related`, `docs`,
    /// `stack`, `locals`). `sources` supplies the text for `snippet`.
    pub fn to_json_detailed(&self, sources: &SourceMap) -> String {
        self.json_with(Format::Detailed, sources, &[])
    }

    pub fn to_json_format(&self, format: Format, sources: &SourceMap) -> String {
        self.json_with(format, sources, &[])
    }

    /// JSON with extra string fields at the end (the test runner adds `output`).
    pub fn json_with(&self, format: Format, sources: &SourceMap, extra: &[(&str, &str)]) -> String {
        let mut o = Obj::new().str("code", &self.code).str("sev", self.sev.as_str());
        if let Some(at) = &self.at {
            o = o.str("at", &at.render());
        }
        o = o
            .opt_str("sym", self.sym.as_deref())
            .str("msg", &self.msg)
            .opt_str("hint", self.hint.as_deref())
            .opt_str("expected", self.expected.as_deref())
            .opt_str("found", self.found.as_deref())
            .opt_str("src", self.src.as_deref())
            .opt_str("left", self.left.as_deref())
            .opt_str("right", self.right.as_deref());
        if let Some((l, r)) = &self.shapes {
            o = o.raw("shapes", &Obj::new().str("left", l).str("right", r).finish());
        }
        o = o.raw("fixes", &json_list(self.fixes.iter().map(fix_json)));
        if format == Format::Detailed {
            if let Some(snippet) = self.snippet(sources) {
                o = o.str("snippet", &snippet);
            }
            if !self.related.is_empty() {
                o = o.raw("related", &json_list(self.related.iter().map(|r| Obj::new().str("at", &r.at.render()).str("msg", &r.msg).finish())));
            }
            o = o.str("docs", &format!("potato explain {}", self.code));
            if !self.stack.is_empty() {
                o = o.raw("stack", &json_list(self.stack.iter().map(|f| Obj::new().str("sym", &f.sym).str("at", &f.at.render()).finish())));
            }
            if !self.locals.is_empty() {
                let mut l = Obj::new();
                for (k, v) in &self.locals {
                    l = l.str(k, v);
                }
                o = o.raw("locals", &l.finish());
            }
        }
        for (k, v) in extra {
            o = o.str(k, v);
        }
        o.finish()
    }

    /// The caret view used by `--format detailed`: the enclosing header (when there is one),
    /// then the line with carets under the span. No colour.
    ///
    /// ```text
    /// 11 | fn tally(xs)
    /// 12 |     total += x
    ///    |     ^^^^^
    /// ```
    pub fn snippet(&self, sources: &SourceMap) -> Option<String> {
        let at = self.at.as_ref()?;
        if at.line == 0 {
            return None;
        }
        let text = sources.get(&at.file).and_then(|s| line_text(s, at.line)).map(str::to_string).or_else(|| self.src.clone())?;
        let header = sources.get(&at.file).and_then(|s| enclosing_symbol(s, at.line).filter(|(l, _)| *l != at.line).map(|(l, _)| (l, line_text(s, l).unwrap_or("").to_string())));
        let width = at.line.to_string().len();
        let mut out = String::new();
        if let Some((l, h)) = &header {
            out.push_str(&format!("{:>width$} | {}\n", l, expand_tabs(h)));
            if *l + 1 < at.line {
                out.push_str(&format!("{:width$} | ...\n", ""));
            }
        }
        let (shown, start, len) = caret_layout(&text, at);
        out.push_str(&format!("{:>width$} | {}\n", at.line, shown));
        out.push_str(&format!("{:>width$} | {}{}", "", " ".repeat(start), "^".repeat(len.max(1))));
        Some(out)
    }
}

fn expand_tabs(s: &str) -> String {
    s.replace('\t', "    ")
}

/// The line with tabs expanded, and the caret's start and width in that shown text. A span that
/// runs onto later lines is underlined to the end of its first line.
fn caret_layout(text: &str, at: &Span) -> (String, usize, usize) {
    let mut shown = String::new();
    let (mut start, mut end) = (None, None);
    let last_col = if at.end_line > at.line { usize::MAX } else { at.end_col };
    for (i, ch) in text.chars().enumerate() {
        let col = i + 1;
        if col == at.col {
            start = Some(shown.chars().count());
        }
        if col == last_col {
            end = Some(shown.chars().count());
        }
        if ch == '\t' {
            shown.push_str("    ");
        } else {
            shown.push(ch);
        }
    }
    let total = shown.chars().count();
    let start = start.unwrap_or(total);
    let end = end.unwrap_or(total).max(start);
    (shown, start, end - start)
}

// ---------------------------------------------------------------------------------------------
// One-line text (the default)

/// How the replacement text of an edit is shown in the one-line format: bare when it is plain,
/// JSON-quoted when it is empty, has edge spaces, quotes, `;` or control characters.
fn show_new(new: &str) -> String {
    let plain = !new.is_empty()
        && !new.starts_with(char::is_whitespace)
        && !new.ends_with(char::is_whitespace)
        && !new.starts_with('"')
        && !new.contains(';')
        && !new.chars().any(|c| c.is_control());
    if plain {
        new.to_string()
    } else {
        json_str(new)
    }
}

/// Longest replacement text shown inline in the one-line format, in characters.
const MAX_INLINE_NEW: usize = 24;

fn one_line_text(s: &str) -> String {
    s.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

impl Diag {
    /// `src/main.ptl:12:5-10 E107 msg; fix(machine) 11:5-8 => var` — the best fix only (as
    /// `; fix(machine): title` when its text is long or spans lines). With no
    /// fix, a failed assert shows `; left: A; right: B`, anything else its hint.
    pub fn one_line(&self) -> String {
        let mut s = String::new();
        if let Some(at) = &self.at {
            s.push_str(&at.render());
            s.push(' ');
        }
        s.push_str(&self.code);
        s.push(' ');
        s.push_str(&one_line_text(&self.msg));
        if let Some(f) = self.fixes.first() {
            s.push_str(&format!("; fix({}) ", f.app.as_str()));
            // Long or multi-line replacement text would blow the line budget: show the title
            // then (the JSON and `potato fix` carry the edits).
            let compact = f.edits.iter().all(|e| e.new.chars().count() <= MAX_INLINE_NEW && !e.new.trim_matches('\n').contains('\n'));
            if f.edits.is_empty() || !compact {
                s.truncate(s.len() - 1);
                s.push_str(": ");
                s.push_str(&one_line_text(&f.title));
            } else {
                let base = self.file();
                let edits: Vec<String> = f.edits.iter().map(|e| format!("{} => {}", e.at.render_in(base), show_new(&e.new))).collect();
                s.push_str(&edits.join(", "));
            }
        } else if let (Some(l), Some(r)) = (&self.left, &self.right) {
            s.push_str(&format!("; left: {}; right: {}", one_line_text(l), one_line_text(r)));
        } else if let Some(h) = &self.hint {
            s.push_str("; hint: ");
            s.push_str(&one_line_text(h));
        }
        s
    }
}

// ---------------------------------------------------------------------------------------------
// --pretty (the human view)

pub(crate) struct Style {
    pub bold: &'static str,
    pub red: &'static str,
    pub yellow: &'static str,
    pub cyan: &'static str,
    pub dim: &'static str,
    pub reset: &'static str,
}

impl Style {
    pub(crate) fn new(color: bool) -> Style {
        if color {
            Style { bold: "\x1b[1m", red: "\x1b[1;31m", yellow: "\x1b[1;33m", cyan: "\x1b[36m", dim: "\x1b[2m", reset: "\x1b[0m" }
        } else {
            Style { bold: "", red: "", yellow: "", cyan: "", dim: "", reset: "" }
        }
    }
}

/// Spud's opening words for a code.
fn spud_says(code: &str) -> &'static str {
    match code.as_bytes().first() {
        Some(b'E') => "Spud found a problem",
        Some(b'T') => "Spud found a type problem",
        Some(b'X') => "Spud found a shape problem",
        Some(b'R') => "Spud tripped while running",
        Some(b'W') => "Spud has a suggestion",
        Some(b'P') => "Spud has a speed tip",
        Some(b'A') => "Spud could not make that edit",
        Some(b'I') if code == "I799" => "Spud broke something inside potato (not your fault)",
        Some(b'I') => "Spud hit a limit",
        _ => "Spud has something to say",
    }
}

impl Diag {
    /// The Elm-style human view: header, quoted line with carets, then `=` notes.
    ///
    /// ```text
    /// 🥔 Spud found a problem: E107 in src/main.ptl, line 12, in fn tally
    ///    |
    /// 12 |     total += x
    ///    |     ^^^^^ `total` is a let, it cannot change
    ///    = hint: make it a var
    ///    = fix (machine): change `let total` to `var total`
    ///          11 |     var total = 0
    ///    = more: potato explain E107
    /// ```
    pub fn render_pretty(&self, sources: &SourceMap, color: bool) -> String {
        let st = Style::new(color);
        let accent = match self.sev {
            Severity::Error => st.red,
            Severity::Warning => st.yellow,
            Severity::Info => st.cyan,
        };
        let mut out = String::new();
        let place = match &self.at {
            Some(at) if at.line > 0 => format!(" in {}, line {}", at.file, at.line),
            Some(at) => format!(" in {}", at.file),
            None => String::new(),
        };
        let sym = self.sym.as_ref().map(|s| format!(", in {s}")).unwrap_or_default();
        out.push_str(&format!("{}🥔 {}: {}{}{}{}{}\n", st.bold, spud_says(&self.code), accent, self.code, st.bold, place, sym));
        out.push_str(st.reset);
        let source = self.at.as_ref().and_then(|a| sources.get(&a.file));
        let line_src = self.at.as_ref().and_then(|a| source.and_then(|s| line_text(s, a.line)).map(str::to_string).or_else(|| self.src.clone()));
        let num = self.at.as_ref().map(|a| a.line.to_string()).unwrap_or_default();
        let pad = " ".repeat(num.len());
        match (&self.at, line_src) {
            (Some(at), Some(text)) if at.line > 0 => {
                let (shown, start, len) = caret_layout(&text, at);
                out.push_str(&format!("{pad} {}|{}\n", st.dim, st.reset));
                out.push_str(&format!("{}{num} |{} {shown}\n", st.dim, st.reset));
                out.push_str(&format!("{pad} {}|{} {}{accent}{}{} {}\n", st.dim, st.reset, " ".repeat(start), "^".repeat(len.max(1)), st.reset, self.msg));
            }
            _ => out.push_str(&format!("{pad} {}\n", self.msg)),
        }
        let note = |out: &mut String, label: &str, text: &str| {
            out.push_str(&format!("{pad} {}= {label}:{} {text}\n", st.cyan, st.reset));
        };
        if let Some(e) = &self.expected {
            note(&mut out, "expected", e);
        }
        if let Some(f) = &self.found {
            note(&mut out, "found", f);
        }
        if let Some(l) = &self.left {
            note(&mut out, "left", l);
        }
        if let Some(r) = &self.right {
            note(&mut out, "right", r);
        }
        if let Some((l, r)) = &self.shapes {
            note(&mut out, "shapes", &format!("{l} vs {r}"));
        }
        for r in &self.related {
            note(&mut out, "see", &format!("{} ({})", r.msg, r.at.render()));
        }
        for f in &self.stack {
            note(&mut out, "called from", &format!("{} at {}", f.sym, f.at.render()));
        }
        if let Some(h) = &self.hint {
            note(&mut out, "hint", h);
        }
        for f in &self.fixes {
            note(&mut out, &format!("fix ({})", f.app.as_str()), &f.title);
            for (l, text) in fix_preview(f, sources) {
                let w = l.to_string();
                out.push_str(&format!("{pad}   {}{w} |{} {}\n", st.dim, st.reset, expand_tabs(&text)));
            }
        }
        note(&mut out, "more", &format!("potato explain {}", self.code));
        out
    }

    /// Interactive TTY view: bold severity/code, clickable cyan `file:line:col`, blue gutter
    /// and line numbers, caret underline, and green hints/fixes. Never changes `one_line` or
    /// `render_pretty` goldens.
    pub fn render_tty(&self, sources: &SourceMap, color: bool) -> String {
        let (bold, accent, blue, cyan, green, dim, reset) = if color {
            let accent = match self.sev {
                Severity::Error => "\x1b[1;31m",
                Severity::Warning => "\x1b[1;33m",
                Severity::Info => "\x1b[1;36m",
            };
            ("\x1b[1m", accent, "\x1b[34m", "\x1b[36m", "\x1b[32m", "\x1b[2m", "\x1b[0m")
        } else {
            ("", "", "", "", "", "", "")
        };
        let label = match self.sev {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "note",
        };
        let mut out = String::new();
        out.push_str(&format!("{accent}{label}[{}]{reset}{bold}: {}{reset}\n", self.code, self.msg));
        let source = self.at.as_ref().and_then(|a| sources.get(&a.file));
        let line_src = self.at.as_ref().and_then(|a| source.and_then(|s| line_text(s, a.line)).map(str::to_string).or_else(|| self.src.clone()));
        let num = self.at.as_ref().filter(|a| a.line > 0).map(|a| a.line.to_string()).unwrap_or_default();
        let pad = " ".repeat(num.len().max(1));
        if let Some(at) = &self.at {
            let loc = if at.line > 0 {
                format!("{}:{}:{}", at.file, at.line, at.col.max(1))
            } else {
                at.file.clone()
            };
            let sym = self.sym.as_ref().map(|s| format!(" {dim}(in {s}){reset}")).unwrap_or_default();
            out.push_str(&format!("{pad}{blue}-->{reset} {cyan}{loc}{reset}{sym}\n"));
        }
        if let (Some(at), Some(text)) = (&self.at, line_src) {
            if at.line > 0 {
                let (shown, start, len) = caret_layout(&text, at);
                out.push_str(&format!("{pad} {blue}|{reset}\n"));
                out.push_str(&format!("{blue}{num:>width$} |{reset} {shown}\n", width = pad.len()));
                out.push_str(&format!("{pad} {blue}|{reset} {}{accent}{}{reset}\n", " ".repeat(start), "^".repeat(len.max(1))));
            }
        }
        let note = |out: &mut String, color_code: &str, key: &str, text: &str| {
            out.push_str(&format!("{pad} {color_code}= {key}:{reset} {text}\n"));
        };
        if let Some(e) = &self.expected {
            note(&mut out, cyan, "expected", e);
        }
        if let Some(f) = &self.found {
            note(&mut out, cyan, "found", f);
        }
        if let Some(l) = &self.left {
            note(&mut out, cyan, "left", l);
        }
        if let Some(r) = &self.right {
            note(&mut out, cyan, "right", r);
        }
        if let Some((l, r)) = &self.shapes {
            note(&mut out, cyan, "shapes", &format!("{l} vs {r}"));
        }
        for r in &self.related {
            note(&mut out, cyan, "see", &format!("{} ({})", r.msg, r.at.render()));
        }
        for f in &self.stack {
            note(&mut out, dim, "called from", &format!("{} at {}", f.sym, f.at.render()));
        }
        if let Some(h) = &self.hint {
            note(&mut out, green, "hint", h);
        } else if let Some(hint) = synthesized_fix_hint(&self.fixes) {
            note(&mut out, green, "hint", &hint);
        }
        for f in &self.fixes {
            note(&mut out, green, &format!("fix ({})", f.app.as_str()), &f.title);
            for (l, text) in fix_preview(f, sources) {
                out.push_str(&format!("{pad}   {blue}{l} |{reset} {green}{}{reset}\n", expand_tabs(&text)));
            }
        }
        note(&mut out, dim, "more", &format!("potato explain {}", self.code));
        out
    }

    /// Render for stderr: interactive TTYs get colored `render_tty`, explicit `--pretty` on
    /// pipes keeps exact `render_pretty`, and default pipes keep exact `one_line`.
    pub fn render_for_stderr(&self, sources: &SourceMap, pretty: bool, no_color: bool) -> String {
        let tty = stderr_is_tty();
        if tty {
            self.render_tty(sources, color_enabled(no_color))
        } else if pretty {
            self.render_pretty(sources, false)
        } else {
            format!("{}\n", self.one_line())
        }
    }
}

/// Whether stderr is connected to an interactive terminal.
pub fn stderr_is_tty() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::IsTerminal;
        std::io::stderr().is_terminal()
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
}

static GLOBAL_NO_COLOR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Record `--no-color` from the top-level CLI so all subcommands respect it.
pub fn set_no_color(off: bool) {
    GLOBAL_NO_COLOR.store(off, std::sync::atomic::Ordering::Relaxed);
}

/// Whether ANSI color should be emitted to stderr (respects `--no-color`, `NO_COLOR`, `CLICOLOR=0`).
pub fn color_enabled(no_color_flag: bool) -> bool {
    if no_color_flag || GLOBAL_NO_COLOR.load(std::sync::atomic::Ordering::Relaxed) || !stderr_is_tty() {
        return false;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if std::env::var_os("NO_COLOR").is_some() {
            return false;
        }
        if std::env::var("CLICOLOR").ok().as_deref() == Some("0") {
            return false;
        }
        true
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
}

/// Synthesize a readable "did you mean ..." hint from a machine/maybe fix when `hint` is absent.
fn synthesized_fix_hint(fixes: &[Fix]) -> Option<String> {
    let f = fixes.first()?;
    if let Some(rest) = f.title.strip_prefix("use `").and_then(|s| s.strip_suffix('`')) {
        if !rest.is_empty() && !rest.contains('\n') {
            return Some(format!("did you mean `{rest}`?"));
        }
    }
    if f.id.contains("did-you-mean") || f.id.contains("typo") {
        if let Some(edit) = f.edits.first() {
            if !edit.new.is_empty() {
                return Some(format!("did you mean `{}`?", edit.new.trim()));
            }
        }
    }
    None
}

/// The lines a fix produces (first edit's file, up to 3 lines from the first edit), when the
/// source is known and the fix applies.
fn fix_preview(f: &Fix, sources: &SourceMap) -> Vec<(usize, String)> {
    let Some(first) = f.edits.first() else { return Vec::new() };
    let Some(src) = sources.get(&first.at.file) else { return Vec::new() };
    let Ok(fixed) = apply_edits(src, &first.at.file, &f.edits) else { return Vec::new() };
    let first_line = f.edits.iter().filter(|e| e.at.file == first.at.file).map(|e| e.at.line).min().unwrap_or(first.at.line);
    let count = (1 + first.new.matches('\n').count() - usize::from(first.new.ends_with('\n'))).clamp(1, 3);
    (first_line..first_line + count).filter_map(|l| line_text(&fixed, l).map(|t| (l, t.to_string()))).collect()
}
