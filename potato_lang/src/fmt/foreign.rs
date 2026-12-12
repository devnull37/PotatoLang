//! F5 desire paths. Rewrite policy lives here; R2's builtin registry supplies known names.
//! Accepted forms are parsed through an in-memory canonical copy. Rejected forms remain errors.
use super::printer;
use crate::error::diag::{apply_edits, sort_diags, Diag, Edit, Fix, Span};
use crate::yukon::ast::*;
use crate::yukon::lexer::{lex, FTokPart, Kw, Op, Tok, Token};
use crate::yukon::parser;
use std::collections::{BTreeMap, BTreeSet};

pub const KEYWORD_ALIASES: &[(&str, &str)] = &[("dim", "axis"), ("keepdim", "keepdims")];
pub const TYPE_ALIASES: &[(&str, &str)] = &[("float32", "f32"), ("float64", "f64"), ("int32", "i32"), ("int64", "i64")];
/// NumPy methods keep method form; the remaining tensor primitives use function form.
pub const TENSOR_METHODS: &[&str] = &["sum", "mean", "max", "min", "argmax", "argmin", "prod", "std", "var", "reshape", "transpose", "squeeze", "astype"];
const MODULES: &[&str] = &["math", "random", "json", "time", "numpy", "torch", "sys", "typing", "torch.nn.functional"];
/// Whether `n` is a registered builtin name (`name = "..."` in builtins.toml; signatures and
/// docs are not rewrite policy). The names are read once.
pub(crate) fn builtin(n: &str) -> bool {
    builtin_keywords().contains_key(n)
}
/// Every builtin name in builtins.toml with the `keywords = ` lines of its entries.
fn builtin_keywords() -> &'static std::collections::HashMap<&'static str, Vec<&'static str>> {
    static TABLE: std::sync::OnceLock<std::collections::HashMap<&'static str, Vec<&'static str>>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let toml: &'static str = include_str!("../../../builtins.toml");
        let mut table: std::collections::HashMap<&'static str, Vec<&'static str>> = std::collections::HashMap::new();
        for entry in toml.split("[[builtin]]") {
            let keywords: Vec<&'static str> = entry.lines().filter(|l| l.starts_with("keywords = ")).collect();
            for name in entry.lines().filter_map(|l| l.strip_prefix("name = \"").and_then(|s| s.strip_suffix('"'))) {
                table.entry(name).or_default().extend(keywords.iter().copied());
            }
        }
        table
    })
}
fn word(t: &Token) -> Option<&str> { match &t.tok { Tok::Name(n) => Some(n), Tok::Kw(k) => Some(k.text()), _ => None } }
fn op(t: &Token, o: Op) -> bool { t.tok == Tok::Op(o) }
fn offset(src: &str, line: u32, col: u32) -> usize {
    let start = src.split_inclusive('\n').take(line.saturating_sub(1) as usize).map(str::len).sum::<usize>();
    start + src.get(start..).unwrap_or("").char_indices().nth(col.saturating_sub(1) as usize).map(|(i, _)| i).unwrap_or(src.len() - start)
}
fn slice(src: &str, p: Pos) -> &str { &src[offset(src, p.line, p.col)..offset(src, p.end_line, p.end_col)] }
fn range(a: &Token, b: &Token) -> Pos { a.pos.to(b.pos) }
fn call_keyword(ts: &[Token], i: usize, bound: &BTreeSet<String>, canonical: &str) -> bool {
    let mut stack = Vec::new();
    for (j, t) in ts[..i].iter().enumerate() {
        if matches!(t.tok, Tok::Op(Op::LParen | Op::LBrack | Op::LBrace)) { stack.push(j); }
        if matches!(t.tok, Tok::Op(Op::RParen | Op::RBrack | Op::RBrace)) { stack.pop(); }
    }
    let Some(&open) = stack.last() else { return false };
    let callee = if open > 0 { word(&ts[open - 1]).unwrap_or("") } else { "" };
    let method = open >= 2 && op(&ts[open - 2], Op::Dot);
    let quoted = format!("\"{canonical}\"");
    let registered = builtin_keywords().get(callee).is_some_and(|kws| kws.iter().any(|l| l.contains(&quoted)));
    registered && (method || !bound.contains(callee)) && open > 0 && op(&ts[open], Op::LParen)
        && matches!(ts[open - 1].tok, Tok::Name(_) | Tok::Op(Op::RParen | Op::RBrack))
        && !(open >= 2 && matches!(word(&ts[open - 2]), Some("fn" | "def" | "type")))
}
fn none_operand(ts: &[Token], mut i: usize) -> bool {
    let mut parens = 0;
    while ts.get(i).is_some_and(|t| op(t, Op::LParen)) { parens += 1; i += 1; }
    if !ts.get(i).is_some_and(|t| matches!(word(t), Some("None" | "none" | "nothing"))) { return false; }
    i += 1;
    for _ in 0..parens { if !ts.get(i).is_some_and(|t| op(t, Op::RParen)) { return false; } i += 1; }
    !ts.get(i).is_some_and(|t| matches!(t.tok, Tok::Op(Op::Plus | Op::Minus | Op::Star | Op::Slash | Op::DSlash | Op::DStar | Op::Percent | Op::At | Op::Amp | Op::Pipe | Op::Caret | Op::Shl | Op::Shr | Op::Dot | Op::LBrack | Op::LParen)))
}
fn matching(ts: &[Token], start: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, t) in ts.iter().enumerate().skip(start) {
        if matches!(t.tok, Tok::Op(Op::LParen | Op::LBrack | Op::LBrace)) { depth += 1; }
        if matches!(t.tok, Tok::Op(Op::RParen | Op::RBrack | Op::RBrace)) { depth -= 1; if depth == 0 { return Some(i); } }
    }
    None
}
#[derive(Default)]
struct Recognizer { edits: Vec<Edit>, diags: Vec<Diag> }
impl Recognizer {
    fn rewrite(&mut self, src: &str, file: &str, p: Pos, code: &str, new: String) {
        if slice(src, p) == new { return; }
        let at = p.span(file);
        if self.edits.iter().any(|e| (e.at.line, e.at.col) < (at.end_line, at.end_col) && (at.line, at.col) < (e.at.end_line, e.at.end_col)) { return; }
        self.edits.push(Edit { at: at.clone(), new: new.clone() });
        self.diags.push(Diag::new(code, format!("use {}", if new.is_empty() { "the builtin directly".into() } else { format!("`{}`", new) })).at(at.clone()).with_source(src)
            .fix(Fix::machine(format!("{}.canonical", code), "use the canonical Yukon spelling").edit(at, new)));
    }
    fn reject(&mut self, src: &str, file: &str, p: Pos, code: &str, hint: &str, new: Option<String>) {
        let at = p.span(file);
        let fix = match new { Some(n) => Fix::machine(format!("{}.canonical", code), hint).edit(at.clone(), n), None => Fix::placeholder(format!("{}.yukon", code), hint).edit(at.clone(), "⟨Yukon code: use type records and top-level functions; check conditions before operations⟩") };
        self.diags.push(Diag::new(code, "foreign form is not supported in Yukon").at(at).hint(hint).with_source(src).fix(fix));
    }
}

pub(crate) struct Normalized { pub source: String, pub diags: Vec<Diag>, maps: Vec<(String, String, Vec<Edit>)> }
pub(crate) fn normalize(src: &str, file: &str) -> Normalized { normalize_at(src, file, 0) }
fn normalize_at(src: &str, file: &str, depth: usize) -> Normalized {
    if depth >= 100 { return Normalized { source: src.into(), diags: Vec::new(), maps: Vec::new() }; }
    let bangs = fstring_bangs(src, file);
    if !bangs.is_empty() {
        let pre = apply_edits(src, file, &bangs).unwrap();
        let mut n = normalize_at(&pre, file, depth + 1);
        let map = SourceMap::new(src, &pre, &bangs);
        for d in &mut n.diags { remap_diag(d, &map); *d = d.clone().with_source(src); }
        for e in &bangs {
            n.diags.push(Diag::new("W522", "use `not` in the f-string field").at(e.at.clone()).with_source(src)
                .fix(Fix::machine("W522.fstring-not", "use not").edit(e.at.clone(), &e.new)));
        }
        n.maps.insert(0, (src.into(), pre, bangs));
        return n;
    }
    let ts = lex(src, file).tokens;
    let mut r = Recognizer::default();
    // Braced statement blocks suppress lexer newlines. Match physical token lines instead,
    // and publish one atomic rewrite for all delimiters (never mistake dict/set braces for blocks).
    let mut braces = Vec::new();
    let mut open = 0usize;
    let mut p = 0;
    while p < ts.len() {
        let end = ts[p..].iter().position(|t| t.pos.line != ts[p].pos.line).map(|n| p + n).unwrap_or(ts.len());
        let line: Vec<_> = ts[p..end].iter().filter(|t| !matches!(t.tok, Tok::Newline | Tok::Eof)).collect();
        if let (Some(first), Some(last)) = (line.first(), line.last()) {
            if matches!(word(first), Some("if" | "elif" | "else" | "while" | "for" | "fn" | "def" | "test")) && op(last, Op::LBrace) {
                braces.push(Edit { at: last.pos.span(file), new: String::new() }); open += 1;
            } else if line.len() == 1 && op(first, Op::RBrace) && open > 0 {
                braces.push(Edit { at: first.pos.span(file), new: "end".into() }); open -= 1;
            }
        }
        p = end;
    }
    if !braces.is_empty() && open == 0 {
        let mut fix = Fix::machine("E112.blocks", "close blocks with end");
        let at = braces[0].at.clone();
        fix.edits = braces;
        r.diags.push(Diag::new("E112", "braced blocks are not supported").at(at).with_source(src).fix(fix));
    }

    let mut aliases: BTreeMap<String, String> = [("np", "numpy"), ("numpy", "numpy"), ("torch", "torch"), ("F", "torch.nn.functional"), ("sys", "sys"), ("typing", "typing")].into_iter().map(|(a, b)| (a.into(), b.into())).collect();
    let mut imported: BTreeMap<String, String> = BTreeMap::new();
    let mut bound = BTreeSet::new();
    for (i, t) in ts.iter().enumerate() {
        if matches!(t.tok, Tok::Kw(Kw::Let | Kw::Var | Kw::For | Kw::Fn | Kw::Type)) {
            if let Some(n) = ts.get(i + 1).and_then(word) { bound.insert(n.to_string()); }
        }
        // I1: `import py "numpy" as np` binds `np` as a Python module, not a foreign alias.
        if matches!(t.tok, Tok::Kw(Kw::Import)) && ts.get(i + 1).and_then(word) == Some("py") {
            if let Some(Tok::Str(module, _)) = ts.get(i + 2).map(|t| &t.tok) {
                let alias = if ts.get(i + 3).and_then(word) == Some("as") { ts.get(i + 4).and_then(word).map(str::to_string) } else { module.rsplit('.').next().map(str::to_string) };
                if let Some(alias) = alias { bound.insert(alias); }
            }
        }
    }
    // A parameter named np/F/sys denotes a user value. Conservatively leave that spelling
    // alone throughout this file; resolution can decide finer scope boundaries later.
    for (i, t) in ts.iter().enumerate() {
        if matches!(word(t), Some("fn" | "def")) && ts.get(i + 2).is_some_and(|t| op(t, Op::LParen)) {
            if let Some(end) = matching(&ts, i + 2) {
                for j in i + 3..end {
                    if (j == i + 3 || op(&ts[j - 1], Op::Comma) || word(&ts[j - 1]) == Some("var")) && word(&ts[j]).is_some_and(|n| aliases.contains_key(n)) { bound.insert(word(&ts[j]).unwrap().into()); }
                }
            }
        }
    }
    // Recognize complete import/header lines first so token rewrites cannot overlap them.
    let mut start = 0;
    while start < ts.len() {
        let end = ts[start..].iter().position(|t| matches!(t.tok, Tok::Newline | Tok::Eof)).map(|n| start + n).unwrap_or(ts.len());
        if start == end { start += 1; continue; }
        let line = &ts[start..end];
        let first = word(&line[0]).unwrap_or("");
        if first == "import" || first == "from" {
            let mut j = 1; let mut module = String::new();
            while j < line.len() && word(&line[j]) != Some("as") && word(&line[j]) != Some("import") && !op(&line[j], Op::Comma) {
                module.push_str(if op(&line[j], Op::Dot) { "." } else { word(&line[j]).unwrap_or("") }); j += 1;
            }
            if MODULES.contains(&module.as_str()) {
                if first == "import" {
                    let alias = if line.get(j).and_then(word) == Some("as") { line.get(j + 1).and_then(word).unwrap_or(&module) } else { &module };
                    aliases.insert(alias.into(), module.clone());
                } else {
                    j += 1;
                    while j < line.len() {
                        let Some(n) = word(&line[j]) else { j += 1; continue };
                        let canonical = canonical_member(&module, n).unwrap_or_else(|| format!("{}.{}", module, n));
                        let alias = if line.get(j + 1).and_then(word) == Some("as") { let a = line.get(j + 2).and_then(word).unwrap_or(n); j += 2; a } else { n };
                        imported.insert(alias.into(), canonical); j += 1;
                    }
                }
                r.rewrite(src, file, range(&line[0], line.last().unwrap()), "W515", String::new());
            }
        } else if first == "global" {
            r.rewrite(src, file, range(&line[0], line.last().unwrap()), "W518", String::new());
        } else {
            let block = matches!(first, "if" | "elif" | "else" | "for" | "while" | "fn" | "def" | "test");
            if block && op(line.last().unwrap(), Op::Colon) { r.rewrite(src, file, line.last().unwrap().pos, "W510", String::new()); }
            if first == "def" { r.rewrite(src, file, line[0].pos, "W511", "fn".into()); }
            if first == "else" && line.get(1).and_then(word) == Some("if") { r.rewrite(src, file, range(&line[0], &line[1]), "W521", "elif".into()); }
            if first == "raise" && line.get(2).map(|t| op(t, Op::LParen)) == Some(true) && op(line.last().unwrap(), Op::RParen) {
                let arg = if line.len() > 4 { slice(src, range(&line[3], &line[line.len() - 2])) } else { "\"\"" };
                r.rewrite(src, file, range(&line[0], line.last().unwrap()), "W520", format!("fail({})", arg));
            }
            if matches!(first, "class" | "try" | "except" | "with" | "yield" | "async") || first == "if" && line.iter().any(|t| word(t) == Some("__name__")) || op(&line[0], Op::At) {
                r.reject(src, file, range(&line[0], line.last().unwrap()), "E126", "use type records, top-level functions, or check the condition first", None);
            }
            if first == "for" && matches!(line.get(1).and_then(word), Some("let" | "var")) { r.reject(src, file, line[1].pos, "E112", "drop let/var from the loop target", Some(String::new())); }
            if block && matches!(line.last().and_then(word), Some("then" | "do")) { r.reject(src, file, line.last().unwrap().pos, "E112", "drop then/do from the block header", Some(String::new())); }
            if block && op(line.last().unwrap(), Op::LBrace) { r.reject(src, file, line.last().unwrap().pos, "E112", "close blocks with end", Some(String::new())); }
            if line.len() == 1 && op(&line[0], Op::RBrace) { r.reject(src, file, line[0].pos, "E112", "close blocks with end", Some("end".into())); }
        }
        start = end + 1;
    }
    let mut i = 0;
    while i < ts.len() {
        let t = &ts[i];
        if r.edits.iter().any(|e| (t.pos.line as usize, t.pos.col as usize) >= (e.at.line, e.at.col) && (t.pos.line as usize, t.pos.col as usize) < (e.at.end_line, e.at.end_col)) { i += 1; continue; }
        let prev_dot = i > 0 && op(&ts[i - 1], Op::Dot);
        let n = word(t).unwrap_or("");
        if !prev_dot && matches!(n, "true" | "false" | "none" | "nothing") {
            r.rewrite(src, file, t.pos, "W513", match n { "true" => "True", "false" => "False", _ => "None" }.into());
        } else if matches!(t.tok, Tok::Str(_, Quote::Single | Quote::TripleSingle)) {
            if let Tok::Str(v, _) = &t.tok { r.rewrite(src, file, t.pos, "W512", printer::string(v)); }
        } else if let Tok::FStr(parts, quote) = &t.tok {
            if let Some((parts, mut codes)) = canonical_fparts(parts, src, file, depth + 1) {
                if matches!(quote, Quote::Single | Quote::TripleSingle) { codes.insert("W512".into()); }
                if !codes.is_empty() {
                    let new = printer::expr(&Expr::new(ExprKind::FStr { parts, quote: Quote::Double }, t.pos));
                    // Each code has an atomic fix for the complete literal, preserving debug labels.
                    let at = t.pos.span(file);
                    r.edits.push(Edit { at: at.clone(), new: new.clone() });
                    for code in codes { r.diags.push(Diag::new(&code, "use canonical spelling in the f-string").at(at.clone()).with_source(src)
                        .fix(Fix::machine(format!("{}.fstring", code), "canonicalize the f-string").edit(at.clone(), &new))); }
                }
            }
        } else if !prev_dot && n == "Optional" && ts.get(i + 1).map(|t| op(t, Op::LBrack)) == Some(true) {
            if let Some(end) = matching(&ts, i + 1).filter(|end| *end > i + 2) {
                let inner = slice(src, range(&ts[i + 2], &ts[end - 1]));
                r.rewrite(src, file, range(t, &ts[end]), "W516", format!("{} | None", normalize_at(inner, file, depth + 1).source)); i = end;
            }
        } else if !prev_dot && n == "Callable" && ts.get(i + 1).map(|t| op(t, Op::LBrack)) == Some(true) {
            if let Some(end) = matching(&ts, i + 1) { if ts.get(i + 2).map(|t| op(t, Op::LBrack)) == Some(true) {
                if let Some(params_end) = matching(&ts, i + 2) {
                    if params_end + 2 < end {
                        let args = if params_end > i + 3 { slice(src, range(&ts[i + 3], &ts[params_end - 1])) } else { "" };
                        let ret = slice(src, range(&ts[params_end + 2], &ts[end - 1]));
                        r.rewrite(src, file, range(t, &ts[end]), "W516", format!("fn({}) -> {}", normalize_at(args, file, depth + 1).source, normalize_at(ret, file, depth + 1).source)); i = end;
                    }
                }
            } }
        } else if op(t, Op::Question) && i > 0 {
            r.rewrite(src, file, t.pos, "W516", " | None".into());
        } else if !prev_dot && !bound.contains(n) && TYPE_ALIASES.iter().any(|(a, _)| *a == n) {
            r.rewrite(src, file, t.pos, "W516", TYPE_ALIASES.iter().find(|(a, _)| *a == n).unwrap().1.into());
        } else if ts.get(i + 1).map(|t| op(t, Op::Assign)) == Some(true) && KEYWORD_ALIASES.iter().any(|(a, _)| *a == n) && call_keyword(&ts, i, &bound, KEYWORD_ALIASES.iter().find(|(a, _)| *a == n).unwrap().1) {
            r.rewrite(src, file, t.pos, "W516", KEYWORD_ALIASES.iter().find(|(a, _)| *a == n).unwrap().1.into());
        } else if matches!(t.tok, Tok::Op(Op::EqEq | Op::Ne)) && none_operand(&ts, i + 1) {
            r.rewrite(src, file, t.pos, "W517", if op(t, Op::EqEq) { "is" } else { "is not" }.into());
        } else if matches!(t.tok, Tok::Op(Op::AndAnd | Op::OrOr | Op::Bang)) {
            r.rewrite(src, file, t.pos, "W522", match t.tok { Tok::Op(Op::AndAnd) => " and ", Tok::Op(Op::OrOr) => " or ", _ => "not " }.into());
        } else if matches!(t.tok, Tok::Op(Op::Semi | Op::EqEqEq | Op::NotEqEq)) {
            r.reject(src, file, t.pos, "E112", "use Yukon statement/comparison spelling", Some(match t.tok { Tok::Op(Op::Semi) => { if ts.get(i + 1).is_some_and(|n| n.pos.line == t.pos.line && !matches!(n.tok, Tok::Newline | Tok::Eof)) { format!("\n{}", " ".repeat(src.lines().nth(t.pos.line as usize - 1).unwrap_or("").chars().take_while(|c| *c == ' ').count())) } else { String::new() } }, Tok::Op(Op::EqEqEq) => "==".into(), _ => "!=".into() }));
        } else if !prev_dot && !bound.contains(n) && aliases.contains_key(n) && ts.get(i + 1).map(|t| op(t, Op::Dot)) == Some(true) {
            if let Some(member) = ts.get(i + 2).and_then(word) {
                if let Some(new) = canonical_member(&aliases[n], member) { r.rewrite(src, file, range(t, &ts[i + 2]), "W514", new); i += 2; }
            }
        } else if !prev_dot && !bound.contains(n) && imported.contains_key(n) { r.rewrite(src, file, t.pos, "W515", imported[n].clone()); }
        // ++ is not two unary pluses when it follows a value, nor a valid statement suffix.
        if op(t, Op::Plus) && ts.get(i + 1).is_some_and(|n| op(n, Op::Plus) && (t.pos.end_line, t.pos.end_col) == (n.pos.line, n.pos.col)) && i > 0 && matches!(ts[i - 1].tok, Tok::Name(_)) && ts.get(i + 2).is_some_and(|n| matches!(n.tok, Tok::Newline | Tok::Eof)) {
            let name = word(&ts[i - 1]).unwrap();
            r.reject(src, file, range(&ts[i - 1], &ts[i + 1]), "E112", "increment a var with += 1", Some(format!("{} += 1", name))); i += 1;
        }
        i += 1;
    }
    // Literal .format calls are accepted only when each argument is evaluated once, in order.
    for i in 0..ts.len().saturating_sub(4) {
        if let Tok::Str(template, _) = &ts[i].tok {
            if op(&ts[i + 1], Op::Dot) && word(&ts[i + 2]) == Some("format") && op(&ts[i + 3], Op::LParen) {
                if let Some(end) = matching(&ts, i + 3) {
                    let text = slice(src, range(&ts[i], &ts[end]));
                    let (call, ds) = parser::parse_expr(text, file);
                    if !ds.iter().any(Diag::is_error) { if let Some(Expr { kind: ExprKind::Call { args, kwargs, .. }, .. }) = call {
                        if kwargs.is_empty() { if let Some(new) = format_call(template, &args) {
                            let p = range(&ts[i], &ts[end]);
                            // The larger .format rewrite replaces any quote-only rewrite.
                            r.edits.retain(|e| !(e.at.line == p.line as usize && e.at.col == p.col as usize));
                            r.diags.retain(|d| !(d.code == "W512" && d.at.as_ref().map(|a| (a.line, a.col)) == Some((p.line as usize, p.col as usize))));
                            r.rewrite(src, file, p, "W519", new);
                        } }
                    } }
                }
            }
        }
    }
    // Removing an aliased/from import also rewrites its uses, atomically. A standalone
    // deletion would introduce unknown names when F7 verifies the fix.
    let mut uses: Vec<_> = r.diags.iter().filter(|d| matches!(d.code.as_str(), "W514" | "W515")).flat_map(|d| d.fixes.iter()).flat_map(|f| f.edits.iter()).filter(|e| !e.new.is_empty()).cloned().collect();
    uses.sort_by_key(|e| (e.at.line, e.at.col, e.at.end_line, e.at.end_col));
    uses.dedup_by(|a, b| a.at == b.at);
    for d in &mut r.diags {
        if d.code == "W515" && d.fixes.first().is_some_and(|f| f.edits[0].new.is_empty()) {
            d.fixes[0].edits.extend(uses.iter().cloned());
        }
    }
    // Pass stays in the AST for F4; the printer deletes it and F7 owns its W518 check.
    let source = apply_edits(src, file, &r.edits).unwrap_or_else(|_| src.into());
    let maps = if r.edits.is_empty() { Vec::new() } else { vec![(src.into(), source.clone(), r.edits)] };
    Normalized { source, diags: r.diags, maps }
}
fn canonical_fparts(ps: &[FTokPart], src: &str, file: &str, depth: usize) -> Option<(Vec<FPart>, BTreeSet<String>)> {
    if depth >= 100 { return None; }
    let mut out = Vec::new(); let mut codes = BTreeSet::new();
    for p in ps {
        match p {
            FTokPart::Lit(s) => out.push(FPart::Lit(s.clone())),
            FTokPart::Field(f) => {
                let tokens: Vec<_> = f.tokens.iter().filter(|t| !matches!(t.tok, Tok::Eof | Tok::Newline)).collect();
                let raw = slice(src, range(tokens.first()?, tokens.last()?));
                let normalized = normalize_at(raw, file, depth + 1);
                if normalized.diags.iter().any(Diag::is_error) { return None; }
                let changed = !normalized.diags.is_empty();
                codes.extend(normalized.diags.iter().map(|d| d.code.clone()));
                let (e, ds) = parser::parse_expr(&normalized.source, file);
                if ds.iter().any(Diag::is_error) { return None; }
                let spec = if let Some(ps) = &f.spec {
                    if ps.iter().all(|p| matches!(p, FTokPart::Lit(_))) {
                        let text = ps.iter().map(|p| if let FTokPart::Lit(s) = p { s.as_str() } else { "" }).collect::<String>();
                        Some(FSpec::Static(parser::parse_format_spec(&text).ok()?))
                    } else { let (parts, cs) = canonical_fparts(ps, src, file, depth + 1)?; codes.extend(cs); Some(FSpec::Dynamic(parts)) }
                } else { None };
                let mut debug = f.debug.clone(); let mut conv = f.conv;
                if changed { if let Some(label) = debug.take() { out.push(FPart::Lit(label)); if conv.is_none() && spec.is_none() { conv = Some('r'); } } }
                out.push(FPart::Field(Box::new(FField { expr: e?.into(), debug, conv, spec, pos: f.pos })));
            }
        }
    }
    Some((out, codes))
}

fn canonical_member(module: &str, n: &str) -> Option<String> {
    match module {
        "numpy" | "torch" | "torch.nn.functional" => {
            let new = if n == "array" { "tensor" } else { TYPE_ALIASES.iter().find(|(a, _)| *a == n).map(|(_, b)| *b).unwrap_or(n) };
            (builtin(new) || TYPE_ALIASES.iter().any(|(_, b)| *b == new)).then(|| new.into())
        },
        "sys" if n == "exit" => Some("exit".into()),
        "typing" if matches!(n, "Optional" | "Callable" | "Any") => Some(n.into()),
        "math" | "random" | "json" | "time" => Some(format!("{}.{}", module, n)),
        _ => None,
    }
}
fn format_call(template: &str, args: &[Expr]) -> Option<String> {
    let mut chars = template.chars().peekable(); let mut out = String::new(); let mut next = 0;
    while let Some(c) = chars.next() {
        if c == '{' {
            if chars.peek() == Some(&'{') { chars.next(); out.push_str("{{"); continue; }
            let mut field = String::new(); let mut closed = false;
            for c in chars.by_ref() { if c == '}' { closed = true; break; } field.push(c); }
            if !closed { return None; }
            let split = field.find([':', '!']).unwrap_or(field.len());
            if !field[..split].is_empty() && field[..split].parse::<usize>().ok() != Some(next) { return None; }
            let arg = args.get(next)?; out.push('{'); out.push_str(&printer::expr(arg)); out.push_str(&field[split..]); out.push('}'); next += 1;
        } else if c == '}' {
            if chars.next() != Some('}') { return None; } out.push_str("}}");
        } else { out.push(c); }
    }
    if next != args.len() { return None; }
    let text = format!("f{}", printer::string(&out));
    (!parser::parse_expr(&text, "format.ptl").1.iter().any(Diag::is_error)).then_some(text)
}

/// Public F5 front end. The strict F4 parser remains available as `yukon::parser::parse_program`.
pub fn parse_program(src: &str, file: &str) -> (Program, Vec<Diag>) {
    let (program, mut diags) = parse_unverified(src, file, true);
    // Verification only reads the codes and counts of the re-parse, so the re-parse skips
    // verifying its own fixes (nested verification grew with the cube of the error count).
    parser::verify_fixes(&mut diags, src, file, |s| parse_unverified(s, file, false).1);
    (program, diags)
}
/// [`parse_program`] without fix verification: the same program and diagnostics (fixes
/// unchecked). For front ends that drop fixes, such as the sandbox.
pub fn parse_program_unverified(src: &str, file: &str) -> (Program, Vec<Diag>) {
    parse_unverified(src, file, false)
}
fn parse_unverified(src: &str, file: &str, verify_inner: bool) -> (Program, Vec<Diag>) {
    let n = normalize(src, file);
    let (mut program, ds) = if verify_inner { parser::parse_program(&n.source, file) } else { parser::parse_program_unverified(&n.source, file) };
    let maps: Vec<_> = n.maps.iter().map(|(original, canonical, edits)| SourceMap::new(original, canonical, edits)).collect();
    for map in maps.iter().rev() { super::walk::program(&mut program, &mut |p| *p = map.pos(*p)); }
    let mut diags = n.diags;
    for mut d in ds {
        if d.at.as_ref().map(|a| diags.iter().any(|x| x.is_error() && x.at.as_ref().map(|x| x.line) == Some(a.line))).unwrap_or(false) { continue; }
        for map in maps.iter().rev() { remap_diag(&mut d, map); }
        if d.code == "E126" && d.fixes.is_empty() {
            if let Some(at) = &d.at { d.fixes.push(Fix::placeholder("E126.yukon", "use a top-level function, lambda, or explicit condition").edit(at.clone(), "⟨Yukon form: top-level fn, lambda, or if condition⟩")); }
        }
        d = d.with_source(src); diags.push(d);
    }
    sort_diags(&mut diags); (program, diags)
}
fn remap_diag(d: &mut Diag, map: &SourceMap<'_>) {
    if let Some(a) = &mut d.at { *a = map.span(a); }
    for r in &mut d.related { r.at = map.span(&r.at); }
    for f in &mut d.fixes { for e in &mut f.edits { e.at = map.span(&e.at); } }
}

// The F3 lexer reserves ! at field depth zero for !r/!s/!a. Repair foreign unary !
// before lexing. Skip ordinary literals, field literals, comments and doubled braces.
fn fstring_bangs(src: &str, file: &str) -> Vec<Edit> {
    if !src.contains('!') {
        return Vec::new();
    }
    let cs: Vec<_> = src.chars().collect(); let mut i = 0; let mut out = Vec::new();
    let mut line = 1; let mut col = 1;
    while i < cs.len() {
        if cs[i] == '#' { while i < cs.len() && cs[i] != '\n' { i += 1; col += 1; } continue; }
        let f = matches!(cs[i], 'f' | 'F') && cs.get(i + 1).is_some_and(|c| matches!(c, '\'' | '"')) && (i == 0 || !(cs[i - 1].is_alphanumeric() || cs[i - 1] == '_'));
        let qstart = i + usize::from(f);
        if cs.get(qstart).is_some_and(|c| matches!(c, '\'' | '"')) {
            let q = cs[qstart]; let triple = cs.get(qstart + 1) == Some(&q) && cs.get(qstart + 2) == Some(&q);
            let size = if triple { 3 } else { 1 }; let start = i; i = qstart + size; col += i - start;
            let mut braces = 0usize; let mut inner_quote = None;
            let mut fields: Vec<(bool, bool)> = Vec::new(); let mut parens = 0usize;
            while i < cs.len() {
                let c = cs[i];
                if c == '\\' { let end = (i + 2).min(cs.len()); while i < end { if cs[i] == '\n' { line += 1; col = 1; } else { col += 1; } i += 1; } continue; }
                if let Some(q) = inner_quote { if c == q { inner_quote = None; } }
                else if braces > 0 && matches!(c, '\'' | '"') { inner_quote = Some(c); }
                else if braces == 0 && c == q && (!triple || cs.get(i + 1) == Some(&q) && cs.get(i + 2) == Some(&q)) { i += size; col += size; break; }
                else if f && c == '{' {
                    if braces == 0 && cs.get(i + 1) == Some(&'{') { i += 2; col += 2; continue; }
                    let is_field = fields.last().is_none_or(|(_, spec)| *spec);
                    fields.push((is_field, false)); braces += 1;
                } else if f && c == '}' { if braces == 0 && cs.get(i + 1) == Some(&'}') { i += 2; col += 2; continue; } braces = braces.saturating_sub(1); fields.pop(); }
                else if f && braces > 0 && c == ':' && parens == 0 && fields.last().is_some_and(|(field, _)| *field) { fields.last_mut().unwrap().1 = true; }
                else if f && braces > 0 && matches!(c, '(' | '[') { parens += 1; }
                else if f && braces > 0 && matches!(c, ')' | ']') { parens = parens.saturating_sub(1); }
                else if f && braces > 0 && parens == 0 && fields.last().is_some_and(|(field, spec)| *field && !*spec) && c == '!' && cs.get(i + 1) != Some(&'=') {
                    let conversion = cs.get(i + 1).is_some_and(|c| matches!(c, 'r' | 's' | 'a')) && cs.get(i + 2).is_some_and(|c| matches!(c, '}' | ':'));
                    if !conversion { out.push(Edit { at: Span::on_line(file, line, col, col + 1), new: "not ".into() }); }
                }
                if c == '\n' { line += 1; col = 1; } else { col += 1; } i += 1;
            }
        } else { if cs[i] == '\n' { line += 1; col = 1; } else { col += 1; } i += 1; }
    }
    out
}

struct SourceMap<'a> { original: &'a str, canonical: &'a str, original_lines: Vec<usize>, canonical_lines: Vec<usize>, segments: Vec<(usize, usize, usize, usize)> }
impl<'a> SourceMap<'a> {
    fn new(original: &'a str, canonical: &'a str, edits: &[Edit]) -> Self {
        let mut es: Vec<_> = edits.iter().map(|e| (offset(original, e.at.line as u32, e.at.col as u32), offset(original, e.at.end_line as u32, e.at.end_col as u32), e.new.len())).collect(); es.sort();
        let mut delta: isize = 0; let mut segments = Vec::new();
        for (a, b, len) in es { let start = (a as isize + delta) as usize; segments.push((start, start + len, a, b)); delta += len as isize - (b - a) as isize; }
        Self { original, canonical, original_lines: line_starts(original), canonical_lines: line_starts(canonical), segments }
    }
    fn point(&self, l: u32, c: u32, end: bool) -> (u32, u32) {
        let start = self.canonical_lines.get(l.saturating_sub(1) as usize).copied().unwrap_or(self.canonical.len());
        let byte = start + self.canonical[start..].char_indices().nth(c.saturating_sub(1) as usize).map(|(i, _)| i).unwrap_or(self.canonical.len() - start);
        let mut delta: isize = 0;
        for &(a, b, oa, ob) in &self.segments {
            if byte < a { break; }
            if byte < b { return self.locate(if end { ob } else { oa }); }
            delta = ob as isize - b as isize;
        }
        self.locate((byte as isize + delta).max(0) as usize)
    }
    fn locate(&self, byte: usize) -> (u32, u32) {
        let byte = byte.min(self.original.len());
        let line = self.original_lines.partition_point(|s| *s <= byte).saturating_sub(1);
        (line as u32 + 1, self.original[self.original_lines[line]..byte].chars().count() as u32 + 1)
    }
    fn pos(&self, p: Pos) -> Pos { let (l, c) = self.point(p.line, p.col, false); let (el, ec) = self.point(p.end_line, p.end_col, true); Pos::new(l, c, el, ec) }
    fn span(&self, s: &Span) -> Span { self.pos(Pos::new(s.line as u32, s.col as u32, s.end_line as u32, s.end_col as u32)).span(&s.file) }
}
fn line_starts(src: &str) -> Vec<usize> {
    std::iter::once(0).chain(src.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1)).collect()
}
