//! Friendly-but-precise potato problems.
//!
//! `PotatoError` is the phase-1 error that the parser and runtimes raise today. Diagnostics v2
//! (`ptl.diag/2`, DESIGN-YUKON §3.1–3.4) lives in the submodules: `diag` (the `Diag` struct, span
//! strings, fixes), `render` (one-line, `--pretty`, JSON), `envelope` (check/run/test/fix/usage
//! documents and exit codes) and `registry` (`codes.toml`). `PotatoError::to_diag` bridges the two.

pub mod diag;
pub mod envelope;
pub mod registry;
pub mod render;

pub use diag::{App, Diag, Edit, Severity, SourceMap, Span};

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// Found while reading the program, before anything runs.
    Syntax,
    /// Found while the program was running.
    Runtime,
}

#[derive(Debug, Clone)]
pub struct PotatoError {
    pub kind: ErrorKind,
    /// 1-based line number. 0 means "no particular line".
    pub line: usize,
    /// 1-based column (in characters). 0 means "the whole line".
    pub col: usize,
    /// How many characters the caret should cover.
    pub len: usize,
    pub message: String,
    pub hint: Option<String>,
    /// A stable code for tools and agents, like "E107". See `codes` for the list.
    pub code: &'static str,
    /// A suggested patch: replace `len` characters at (`line`, `col`) with `replacement`.
    pub fix: Option<Fix>,
}

/// A machine-applicable suggestion: replace the span with `replacement` (an empty span inserts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub replacement: String,
}

impl Fix {
    /// The fixed line, when the fix is on one line ("line 3: var x = 1"), for people.
    pub fn describe(&self, source: &str) -> String {
        let text = source.lines().nth(self.line.wrapping_sub(1)).unwrap_or("").trim_end_matches('\r');
        let chars: Vec<char> = text.chars().collect();
        let a = (self.col.max(1) - 1).min(chars.len());
        let b = (a + self.len).min(chars.len());
        let fixed: String = chars[..a].iter().collect::<String>() + &self.replacement + &chars[b..].iter().collect::<String>();
        if self.replacement.starts_with('\n') && self.len == 0 {
            return format!("add a line after line {}: {}", self.line, self.replacement.trim());
        }
        format!("line {}: {}", self.line, fixed.trim())
    }
}

pub type PResult<T> = Result<T, PotatoError>;

impl PotatoError {
    pub fn syntax(line: usize, col: usize, len: usize, message: impl Into<String>) -> Self {
        PotatoError { kind: ErrorKind::Syntax, line, col, len, message: message.into(), hint: None, code: codes::SYNTAX, fix: None }
    }

    pub fn runtime(line: usize, col: usize, len: usize, message: impl Into<String>) -> Self {
        let message = message.into();
        let code = codes::runtime_code(&message);
        PotatoError { kind: ErrorKind::Runtime, line, col, len, message, hint: None, code, fix: None }
    }

    pub fn with_code(mut self, code: &'static str) -> Self {
        self.code = code;
        self
    }

    pub fn with_fix(mut self, line: usize, col: usize, len: usize, replacement: impl Into<String>) -> Self {
        self.fix = Some(Fix { line, col, len, replacement: replacement.into() });
        self
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn maybe_hint(mut self, hint: Option<String>) -> Self {
        if hint.is_some() {
            self.hint = hint;
        }
        self
    }

    /// Exit code the CLI uses for this kind of problem.
    pub fn exit_code(&self) -> i32 {
        match self.kind {
            ErrorKind::Syntax => 2,
            ErrorKind::Runtime => 1,
        }
    }

    /// Render the error with a source excerpt and a caret.
    ///
    /// ```text
    /// 🥔 Potato problem in farm.ptl, line 9 (while running)
    ///    |
    ///  9 | say "Harvest: " + harvets
    ///    |                   ^^^^^^^ There is no variable called 'harvets'.
    ///    = hint: Did you mean 'harvest'?
    /// ```
    pub fn render(&self, file: &str, source: &str, color: bool) -> String {
        let (bold, red, cyan, dim, reset) = if color {
            ("\x1b[1;33m", "\x1b[1;31m", "\x1b[36m", "\x1b[2m", "\x1b[0m")
        } else {
            ("", "", "", "", "")
        };
        let mut out = String::new();
        let when = match self.kind {
            ErrorKind::Syntax => "",
            ErrorKind::Runtime => " (while running)",
        };
        if self.line > 0 {
            out.push_str(&format!("{bold}🥔 Potato problem in {file}, line {}{when}{reset}\n", self.line));
        } else {
            out.push_str(&format!("{bold}🥔 Potato problem in {file}{when}{reset}\n"));
        }
        let src_line = if self.line > 0 { source.lines().nth(self.line - 1) } else { None };
        match src_line {
            Some(text) => {
                let num = self.line.to_string();
                let pad = " ".repeat(num.len());
                let text = text.trim_end_matches('\r');
                // Expand tabs so the caret lines up.
                let mut shown = String::new();
                let mut caret_start = 0;
                let mut caret_len = 0;
                for (i, ch) in text.chars().enumerate() {
                    let here = shown.chars().count();
                    if self.col > 0 && i + 1 == self.col {
                        caret_start = here;
                    }
                    if ch == '\t' {
                        shown.push_str("    ");
                    } else {
                        shown.push(ch);
                    }
                    if self.col > 0 && i + 1 >= self.col && i + 1 < self.col + self.len.max(1) {
                        caret_len += if ch == '\t' { 4 } else { 1 };
                    }
                }
                if self.col > 0 && self.col > text.chars().count() {
                    caret_start = shown.chars().count();
                    caret_len = 1;
                }
                out.push_str(&format!(" {pad} {dim}|{reset}\n"));
                out.push_str(&format!(" {dim}{num} |{reset} {shown}\n"));
                if self.col > 0 {
                    out.push_str(&format!(
                        " {pad} {dim}|{reset} {}{red}{}{reset} {}\n",
                        " ".repeat(caret_start),
                        "^".repeat(caret_len.max(1)),
                        self.message
                    ));
                } else {
                    out.push_str(&format!(" {pad} {dim}|{reset} {}\n", self.message));
                }
                if let Some(h) = &self.hint {
                    out.push_str(&format!(" {pad} {cyan}= hint:{reset} {h}\n"));
                }
                if let Some(f) = &self.fix {
                    out.push_str(&format!(" {pad} {cyan}= fix:{reset} {}\n", f.describe(source)));
                }
            }
            None => {
                out.push_str(&format!("   {}\n", self.message));
                if let Some(h) = &self.hint {
                    out.push_str(&format!("   {cyan}= hint:{reset} {h}\n"));
                }
            }
        }
        out
    }
}

impl fmt::Display for PotatoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line > 0 {
            write!(f, "line {}: {}", self.line, self.message)
        } else {
            write!(f, "{}", self.message)
        }
    }
}

/// Classic edit distance, used for "did you mean" hints.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Pick the closest candidate, if it is close enough to be a plausible typo. Ties go to the
/// alphabetically first name, so the hint never depends on the order of the candidates
/// (the interpreter's variables live in a HashMap, and every baker must agree with it).
pub fn suggest<'a, I: IntoIterator<Item = &'a str>>(word: &str, candidates: I) -> Option<String> {
    let limit = (word.chars().count() / 3).max(1);
    let mut best: Option<(usize, &str)> = None;
    for c in candidates {
        if c == word {
            continue;
        }
        let d = edit_distance(&word.to_lowercase(), &c.to_lowercase());
        if d <= limit && best.map(|(bd, bc)| d < bd || (d == bd && c < bc)).unwrap_or(true) {
            best = Some((d, c));
        }
    }
    best.map(|(_, c)| c.to_string())
}

/// Stable diagnostic codes. Syntax and check problems are `E1xx`, problems found while running
/// are `R2xx`. Codes never change meaning; new problems get new numbers.
pub mod codes {
    /// Any other syntax problem.
    pub const SYNTAX: &str = "E100";
    /// A token that can't go here.
    pub const UNEXPECTED: &str = "E101";
    /// Text that never ends, or a bad escape in text.
    pub const TEXT: &str = "E102";
    /// A block (if, while, for, repeat, fn, test) that never gets its `end`.
    pub const UNCLOSED: &str = "E103";
    /// An `end`, `elif` or `else` with no matching block.
    pub const STRAY_CLOSER: &str = "E104";
    /// A call to a function that does not exist.
    pub const UNKNOWN_FUNCTION: &str = "E105";
    /// A call with the wrong number of arguments.
    pub const ARITY: &str = "E106";
    /// Changing a variable made with `let`.
    pub const ASSIGN_LET: &str = "E107";
    /// Making the same variable twice in one scope.
    pub const DUPLICATE: &str = "E108";
    /// Changing a variable that was never made.
    pub const UNDECLARED: &str = "E109";
    /// `break` or `continue` outside a loop.
    pub const OUTSIDE_LOOP: &str = "E110";
    /// `ret` outside a function.
    pub const OUTSIDE_FN: &str = "E111";
    /// PotatoLang 1.0 syntax (or another language's habit) that 2.0 writes differently.
    pub const OLD_SYNTAX: &str = "E112";
    /// A line that is not a statement (a bare value, or an unknown word).
    pub const NOT_A_STATEMENT: &str = "E113";
    /// A keyword used as a name.
    pub const RESERVED: &str = "E114";
    /// A number that can't be read (too big, or a name that starts with a digit).
    pub const NUMBER: &str = "E115";
    /// A single `=` where a comparison was meant.
    pub const SINGLE_EQUALS: &str = "E116";
    /// `a < b < c`.
    pub const CHAINED: &str = "E117";
    /// A function defined twice, or not at the top level.
    pub const FUNCTION_DEF: &str = "E118";
    /// A `test` block that is not at the top level, or has no name.
    pub const TEST_DEF: &str = "E119";
    /// Changing a loop variable.
    pub const ASSIGN_LOOP_VAR: &str = "E120";
    /// A statement-only call (sleep, exit, clear, remove) used inside an expression.
    pub const STATEMENT_CALL: &str = "E121";

    /// Any other problem while running.
    pub const RUNTIME: &str = "R200";
    pub const DIV_ZERO: &str = "R201";
    pub const TOO_BIG: &str = "R202";
    pub const NO_VARIABLE: &str = "R203";
    pub const USED_BEFORE: &str = "R204";
    pub const POSITION: &str = "R205";
    pub const WRONG_TYPE: &str = "R206";
    pub const NOT_TRUTH: &str = "R207";
    pub const TOO_DEEP: &str = "R208";
    pub const ASSERT: &str = "R209";
    pub const NO_INPUT: &str = "R210";
    pub const NOT_FOUND: &str = "R211";
    pub const EMPTY: &str = "R212";
    pub const MATH: &str = "R213";

    /// Every code with a one-line meaning (for `potato spec` and the docs).
    pub const ALL: &[(&str, &str)] = &[
        (SYNTAX, "other syntax problem"),
        (UNEXPECTED, "unexpected token"),
        (TEXT, "unterminated text or bad escape"),
        (UNCLOSED, "block never closed with end"),
        (STRAY_CLOSER, "end/elif/else without a block"),
        (UNKNOWN_FUNCTION, "unknown function"),
        (ARITY, "wrong number of arguments"),
        (ASSIGN_LET, "assigning to a let"),
        (DUPLICATE, "name declared twice in one scope"),
        (UNDECLARED, "assigning to a name never declared"),
        (OUTSIDE_LOOP, "break/continue outside a loop"),
        (OUTSIDE_FN, "ret outside fn"),
        (OLD_SYNTAX, "1.0 or foreign syntax (fix has the 2.0 form)"),
        (NOT_A_STATEMENT, "line is not a statement"),
        (RESERVED, "keyword used as a name"),
        (NUMBER, "bad number literal"),
        (SINGLE_EQUALS, "= where == was meant"),
        (CHAINED, "chained comparison"),
        (FUNCTION_DEF, "fn defined twice or not at top level"),
        (TEST_DEF, "test not at top level"),
        (ASSIGN_LOOP_VAR, "assigning to a loop variable"),
        (STATEMENT_CALL, "sleep/exit/clear/remove used as a value"),
        (RUNTIME, "other runtime problem"),
        (DIV_ZERO, "division or remainder by zero"),
        (TOO_BIG, "int overflow or float out of range"),
        (NO_VARIABLE, "no such variable"),
        (USED_BEFORE, "local read before its let/var ran"),
        (POSITION, "index out of range or not an int"),
        (WRONG_TYPE, "wrong type for an operation or built-in"),
        (NOT_TRUTH, "condition is not true/false"),
        (TOO_DEEP, "recursion deeper than 3000 calls"),
        (ASSERT, "assert failed"),
        (NO_INPUT, "input ran out"),
        (NOT_FOUND, "remove: item not in list"),
        (EMPTY, "empty list where items are needed"),
        (MATH, "no real answer (sqrt of negative, bad power, step 0)"),
    ];

    /// The code for a runtime message. Runtime problems are raised in many places (and by
    /// every baked runtime), so the code is worked out from the message, which is stable.
    pub fn runtime_code(msg: &str) -> &'static str {
        let has = |s: &str| msg.contains(s);
        if has("divided by zero") || has("dividing by zero") {
            DIV_ZERO
        } else if has("too big") || has("would fill the whole potato field") {
            TOO_BIG
        } else if msg.starts_with("There is no variable") {
            NO_VARIABLE
        } else if has("is used before it gets a value") {
            USED_BEFORE
        } else if has("nothing at position") || msg.starts_with("Positions have to be") {
            POSITION
        } else if msg.starts_with("This needs to be true or false") {
            NOT_TRUTH
        } else if has("calls deep") {
            TOO_DEEP
        } else if msg.starts_with("This assert failed") {
            ASSERT
        } else if has("but there is no more") {
            NO_INPUT
        } else if has("because it isn't in the list") {
            NOT_FOUND
        } else if has("empty list") || has("the list is empty") {
            EMPTY
        } else if has("real square root") || has("real answer") || has("step can't be 0") || has("is backwards") {
            MATH
        } else if msg.starts_with("I can't") || has(" wants ") || has(" works on ") || has(" needs ") || msg.starts_with("I can only") || msg.starts_with("Text can't") || msg.starts_with("You typed") {
            WRONG_TYPE
        } else {
            RUNTIME
        }
    }
}

/// JSON string escaping (enough for diagnostics).
pub fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl PotatoError {
    /// The span as (line, col, len), with "the whole line" (col 0) turned into a real span.
    pub fn span(&self, source: &str) -> (usize, usize, usize) {
        if self.line == 0 {
            return (0, 0, 0);
        }
        if self.col == 0 {
            let text = source.lines().nth(self.line - 1).unwrap_or("").trim_end_matches('\r');
            let indent = text.chars().take_while(|c| c.is_whitespace()).count();
            return (self.line, indent + 1, text.chars().count() - indent);
        }
        (self.line, self.col, self.len)
    }

    /// One diagnostic as a JSON object:
    /// `{code, severity, file, span:{line,col,len}, message, hint, fix:{span,replacement}|null}`.
    pub fn to_json(&self, file: &str, source: &str) -> String {
        let (line, col, len) = self.span(source);
        let hint = match &self.hint {
            Some(h) => json_str(h),
            None => "null".to_string(),
        };
        let fix = match &self.fix {
            Some(f) => format!("{{\"span\":{{\"line\":{},\"col\":{},\"len\":{}}},\"replacement\":{}}}", f.line, f.col, f.len, json_str(&f.replacement)),
            None => "null".to_string(),
        };
        format!(
            "{{\"code\":{},\"severity\":\"error\",\"file\":{},\"span\":{{\"line\":{},\"col\":{},\"len\":{}}},\"message\":{},\"hint\":{},\"fix\":{}}}",
            json_str(self.code),
            json_str(file),
            line,
            col,
            len,
            json_str(&self.message),
            hint,
            fix
        )
    }
}
