//! What each test of `potato verify` can reach, from the words of the files alone: the key under
//! which its result is saved, and the part of the source that a proof needs.
//!
//! A file is cut into its top-level statements. A statement needs every definition whose name it
//! has, also in a text (an annotation can be one). A statement that can change something else when
//! it runs always counts, and code that can find any name while it runs needs all files. So a key
//! can cover too much, and then a test runs again without need, but never too little.

use ptl_py::lex::{FTok, Lexer, Tok, Token};
use ptl_py::sym::Interner;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Calls that only make something of what they get, by the module of their name: they do not look into it.
const MAKERS: [(&str, &str); 8] = [
    ("builtins", " staticmethod classmethod property object "),
    ("functools", " total_ordering cache lru_cache wraps cached_property "),
    ("dataclasses", " dataclass field "),
    ("enum", " unique auto "),
    ("abc", " abstractmethod "),
    ("contextlib", " contextmanager "),
    ("typing", " TypeVar NewType NamedTuple TypedDict final override runtime_checkable overload "),
    ("ptl_verify", " requires ensures needs Between Len Where From "),
];
/// These can look into their arguments, so they count as quiet only with constants.
const LOOKS: [(&str, &str); 5] = [
    ("builtins", " list dict set tuple frozenset int str float bool bytes range len min max sum abs sorted "),
    ("collections", " namedtuple deque OrderedDict defaultdict Counter "),
    ("math", " isqrt gcd "),
    ("re", " compile "),
    ("logging", " getLogger "),
];
const TYPES: &str = " int str float bool bytes complex list dict set tuple frozenset object type bytearray range ";
const STANDARD: &str = " functools dataclasses enum abc typing ptl_verify collections collections.abc math contextlib numbers __future__ re logging ";
/// These change what they get, so they are quiet only as a decorator.
const MARKS: &str = " dataclass total_ordering unique final override runtime_checkable abstractmethod ";
/// With these a class can do something when another class, a type or an attribute is made or read.
const ODD: &str = " __init_subclass__ __set_name__ __class_getitem__ __prepare__ __mro_entries__ _generate_next_value_ __or__ __ror__ __get__ __del__ ";
/// Names, attributes and modules with which code can find what its words do not show.
const DYNAMIC: &str = " exec eval globals vars locals dir open compile __import__ __builtins__ __file__ ";
const HIDDEN: &str = " __subclasses__ __globals__ __code__ __closure__ __builtins__ __import__ f_globals f_locals f_back modules ";
const FINDERS: &str = " importlib inspect sys gc pickle copyreg runpy pkgutil builtins unittest linecache traceback doctest os pathlib \
    shelve marshal timeit codecs filecmp fileinput cProfile profile ";
/// Packages that get a new attribute when a module inside them is imported, in every file.
const PACKAGES: &str = " logging urllib xml concurrent json http email html importlib unittest asyncio multiprocessing ";
/// Statements that a line with this first word belongs to when it is not indented.
const MORE: &str = " elif else except finally ";
const COMPOUND: &str = " if while for try with match async def class ";
/// The longest text on its own line (documentation) whose words count as names.
const TEXT: usize = 200;

fn has(list: &str, word: &str) -> bool {
    list.split_ascii_whitespace().any(|w| w == word)
}

/// A name of a file (`None`: the statements that always count, `*`: all of them).
type Need = (usize, Option<String>);

/// A statement, or one name of an import statement.
struct Piece {
    digest: String,
    needs: Vec<Need>,
    /// Names of this file that it has.
    words: HashSet<String>,
    /// All its names, for a statement that is not in `File::binds`.
    binds: HashSet<String>,
    free: bool,
    lines: (u32, u32),
}

struct File {
    pieces: Vec<Piece>,
    binds: HashMap<String, Vec<usize>>,
    always: Vec<usize>,
    imports: Vec<usize>,
    /// Imports that give a library package a new attribute.
    packages: Vec<usize>,
    loads: Vec<usize>,
    /// Something in this file can see the statements of all files.
    odd: bool,
    star: bool,
}

/// Where a name of a file comes from.
#[derive(Default)]
struct Origins {
    /// Name here: (module, name there); more than one when it is bound again.
    imports: HashMap<String, Vec<(String, Option<String>)>>,
    other: HashSet<String>,
    classes: HashSet<String>,
    /// Names that something else than a definition or an assignment can bind.
    again: HashSet<String>,
    /// Those of `classes` that are surely no `Enum`.
    plain: HashSet<String>,
    /// `from m import *` of a module that is not in the list.
    unknown: bool,
    /// Names of modules that are files of the project.
    ours: HashSet<String>,
}

impl Origins {
    /// (module, name) for a dotted name of the standard library.
    fn of(&self, name: &str) -> Option<(String, String)> {
        let (root, rest) = name.split_once('.').map_or((name, None), |(a, b)| (a, Some(b)));
        if self.unknown || self.other.contains(root) {
            return None;
        }
        let Some(from) = self.imports.get(root) else { return rest.is_none().then(|| ("builtins".into(), root.into())) };
        let [(module, there)] = &from[..] else { return None };
        let full = match there {
            Some(there) => format!("{module}.{there}"),
            None => module.clone(),
        };
        let full = rest.map_or(full.clone(), |r| format!("{full}.{r}"));
        let (module, name) = full.rsplit_once('.')?;
        has(STANDARD, module).then(|| (module.into(), name.into()))
    }
    fn is(&self, table: &[(&str, &str)], name: &str) -> bool {
        self.of(name).is_some_and(|(module, name)| table.iter().any(|(m, names)| *m == module && has(names, &name)))
    }
    fn is_type(&self, name: &str) -> bool {
        self.of(name).is_some_and(|(module, name)| matches!(&*module, "typing" | "collections.abc") || module == "builtins" && has(TYPES, &name))
    }
    /// A module: to read a name of it has no effect.
    fn is_module(&self, name: &str) -> bool {
        !self.unknown && !self.other.contains(name) && self.imports.get(name).is_some_and(|from| from.iter().all(|(_, there)| there.is_none()))
    }
}

pub struct Project<'a> {
    texts: &'a [(&'a str, &'a str)],
    files: Vec<File>,
    /// Files that do something when they start, or that load one that does.
    active: HashSet<usize>,
}

/// The tokens of a statement, with the text of names at hand.
#[derive(Clone, Copy)]
struct Words<'a> {
    names: &'a Interner,
    t: &'a [Token],
}

impl<'a> Words<'a> {
    fn name(&self, at: usize) -> &'a str {
        match self.t.get(at).map(|t| &t.t) {
            Some(Tok::Name(s)) => self.names.name(*s),
            _ => "",
        }
    }
    fn op(&self, at: usize) -> &'static str {
        match self.t.get(at).map(|t| &t.t) {
            Some(Tok::Op(o)) => o,
            _ => "",
        }
    }
    /// The first token after `at` that is `op` outside of brackets, or that closes a bracket around it.
    fn find(&self, at: usize, op: &str) -> usize {
        let mut depth = 0;
        for i in at..self.t.len() {
            match self.op(i) {
                o if depth == 0 && o == op => return i,
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" if depth == 0 => return i,
                ")" | "]" | "}" => depth -= 1,
                _ => {}
            }
        }
        self.t.len()
    }
    /// Whether a statement starts at `at`.
    fn starts(&self, at: usize) -> bool {
        at == 0 || matches!(self.t[at - 1].t, Tok::Newline | Tok::Indent | Tok::Dedent | Tok::Op(":" | ";"))
    }
    fn dotted(&self, at: &mut usize) -> String {
        let mut out = String::new();
        while matches!(self.op(*at), "." | "...") {
            *at += 1;
        }
        while !self.name(*at).is_empty() && self.name(*at) != "import" {
            out += self.name(*at);
            *at += 1;
            if self.op(*at) != "." {
                break;
            }
            out.push('.');
            *at += 1;
        }
        out
    }
    /// The import statement at `at`: (module, name there or none, name here).
    fn import(&self, mut at: usize) -> Vec<(String, Option<String>, String)> {
        let mut out = vec![];
        let from = self.name(at) == "from";
        at += 1;
        let home = if from { self.dotted(&mut at) } else { String::new() };
        if from {
            at += 1; // `import`
        }
        loop {
            while matches!(self.op(at), "(" | ",") {
                at += 1;
            }
            let name = if self.op(at) == "*" { at += 1; "*".into() } else { self.dotted(&mut at) };
            if name.is_empty() {
                return out;
            }
            let mut here = if from { name.clone() } else { name.split('.').next().unwrap_or_default().into() };
            if self.name(at) == "as" {
                here = self.name(at + 1).into();
                at += 2;
            }
            out.push(if from { (home.clone(), Some(name), here) } else { (name, None, here) });
        }
    }
    /// The bracket that closes the one at `at`.
    fn close(&self, at: usize) -> usize {
        let mut depth = 0;
        for i in at..self.t.len() {
            match self.op(i) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return i;
            }
        }
        self.t.len()
    }
    /// Only constants, types and quiet calls with such arguments.
    fn fixed(&self, from: usize, to: usize, o: &Origins) -> bool {
        let mut i = from;
        while i < to {
            match &self.t[i].t {
                Tok::Name(_) if matches!(self.name(i), "None" | "True" | "False" | "__name__") => {}
                Tok::Name(_) if self.op(i + 1) == "." && self.op(i + 3) == "(" && o.of(&format!("{}.{}", self.name(i), self.name(i + 2))).is_some_and(|(m, n)| LOOKS.iter().any(|(k, names)| *k == m && has(names, &n))) => i += 2,
                Tok::Name(_) if self.op(i + 1) == "=" && i > from && matches!(self.op(i - 1), "(" | ",") => {} // `dict(a=1)`
                Tok::Name(_) if self.op(i + 1) != "." && (o.is_type(self.name(i)) || self.op(i + 1) == "(" && (o.is(&LOOKS, self.name(i)) || o.is(&MAKERS, self.name(i)))) => {}
                Tok::Name(_) => return false,
                Tok::Str(_) if self.op(i + 1) == "." && self.op(i + 3) == "(" => i += 2, // 'a b'.split()
                Tok::FStr(_) => return false,
                Tok::Op("(") if i > from && matches!(self.op(i - 1), ")" | "]" | "}") => return false,
                Tok::Op("." | ":=" | "@" | "*" | "**") if !matches!(self.t[i - usize::from(i > from)].t, Tok::Int(_) | Tok::Float(_) | Tok::Str(_) | Tok::Op("]" | ")")) => return false,
                _ => {}
            }
            i += 1;
        }
        true
    }
    /// Whether nothing sees that the value between two places was made. `kinds`: it is an annotation.
    fn quiet(&self, from: usize, to: usize, kinds: bool, o: &Origins) -> bool {
        if self.fixed(from, to, o) {
            return true;
        }
        let mut i = from;
        while i < to {
            match &self.t[i].t {
                Tok::Name(s) if ptl_py::sym::is_keyword(*s) => match self.name(i) {
                    "None" | "True" | "False" => {}
                    "lambda" => {
                        let colon = self.find(i, ":");
                        i += 1;
                        while i < colon {
                            // the default values run at once
                            let next = self.find(i, ",").min(colon);
                            let value = self.find(i, "=").min(next);
                            if value < next && !self.quiet(value + 1, next, false, o) {
                                return false;
                            }
                            i = next + 1;
                        }
                        i = self.find(colon + 1, ",").min(to);
                        continue;
                    }
                    _ => return false,
                },
                Tok::Name(_) => {
                    let first = i;
                    let name = self.dotted(&mut i);
                    let root = self.name(first);
                    if self.op(i) == "(" {
                        let end = self.close(i);
                        let mark = o.of(&name).is_some_and(|(_, name)| has(MARKS, &name)) && end > i + 1 && self.op(i + 2) != "=";
                        let good = if o.is(&MAKERS, &name) { !mark && self.quiet(i + 1, end, false, o) } else { o.is(&LOOKS, &name) && self.fixed(i + 1, end, o) };
                        if !good || matches!(self.op(end + 1), "(" | "[" | ".") {
                            return false;
                        }
                        i = end + 1;
                    } else if name.contains('.') && !(o.is_module(root) && (name.matches('.').count() == 1 || !o.ours.contains(root))) && o.of(&name).is_none() && !(name.matches('.').count() == 1 && o.classes.contains(root)) || self.op(i) == "[" && !o.is_type(&name) && !o.classes.contains(&name) {
                        return false;
                    }
                    continue;
                }
                Tok::FStr(_) => return false,
                Tok::Op("{") => {
                    // the keys are constants
                    let end = self.close(i);
                    let mut at = i + 1;
                    while at < end {
                        let next = self.find(at, ",").min(end);
                        let colon = self.find(at, ":").min(next);
                        if colon == next || !self.fixed(at, colon, o) || !self.quiet(colon + 1, next, false, o) {
                            return false;
                        }
                        at = next + 1;
                    }
                    i = end;
                }
                Tok::Op("(" | "[") if i > from && matches!(self.op(i - 1), ")" | "]" | "}") => return false,
                Tok::Op("(" | ")" | "[" | "]" | "," | "=" | "..." | ":") => {}
                Tok::Op("|") => {
                    let sure = |at: usize| self.name(at) == "None" || self.op(at) == "]" || o.is_type(self.name(at));
                    if !kinds && !(sure(i - 1) || sure(i + 1)) {
                        return false;
                    }
                }
                Tok::Op("-") if matches!(self.t.get(i + 1).map(|t| &t.t), Some(Tok::Int(_) | Tok::Float(_))) && !matches!(self.t[i - usize::from(i > from)].t, Tok::Name(_) | Tok::Op(")" | "]")) => {}
                Tok::Op("+" | "*" | "-" | "/" | "//" | "%" | "**" | "<<") if i > from && self.literal(i - 1) | (self.op(i - 1) == "]") && self.literal(i + 1) => {}
                Tok::Op(_) => return false,
                Tok::Str(_) if self.op(i + 1) == "." && self.op(i + 3) == "(" => {
                    let end = self.close(i + 3); // 'a b'.split()
                    if !self.fixed(i + 4, end, o) || matches!(self.op(end + 1), "(" | "[" | ".") {
                        return false;
                    }
                    i = end;
                }
                _ => {}
            }
            i += 1;
        }
        true
    }
    fn literal(&self, at: usize) -> bool {
        matches!(self.t.get(at).map(|t| &t.t), Some(Tok::Int(_) | Tok::Float(_) | Tok::Str(_) | Tok::Big(_)))
    }
    /// `NAME = value`, `NAME: T = value`: whether it does more than bind its names.
    fn sets_acts(&self, o: &Origins) -> bool {
        let end = self.t.iter().rposition(|t| !matches!(t.t, Tok::Newline | Tok::Op(";") | Tok::Dedent)).map_or(0, |i| i + 1);
        if self.op(1) == ":" {
            let value = self.find(2, "=").min(end);
            return !(self.quiet(2, value, true, o) && (value == end || self.quiet(value + 1, end, false, o)));
        }
        let (mut at, mut many) = (0, false);
        loop {
            let next = self.find(at, "=");
            if next >= end {
                return !if many { self.fixed(at, end, o) } else { self.quiet(at, end, false, o) };
            }
            many |= next > at + 1;
            at = next + 1;
        }
    }
    /// Whether a definition can do more than bind its name. `methods`: the names with a decorator
    /// before it in its class.
    fn acts(&self, o: &Origins, methods: &HashSet<&str>) -> bool {
        let (mut at, mut data) = (0, false);
        while self.op(at) == "@" {
            let end = (at..self.t.len()).find(|i| self.t[*i].t == Tok::Newline).unwrap_or(self.t.len());
            let mut stop = at + 1;
            let name = self.dotted(&mut stop);
            let part = name.split_once('.').is_some_and(|(root, rest)| methods.contains(root) && matches!(rest, "setter" | "getter" | "deleter"));
            if !(stop == end && part || o.is(&MAKERS, &name) && (stop == end || self.op(stop) == "(" && self.close(stop) + 1 == end && self.quiet(stop + 1, end - 1, false, o))) {
                return true;
            }
            data |= o.of(&name).is_some_and(|(_, name)| name == "dataclass");
            at = end + 1;
        }
        at += usize::from(self.name(at) == "async");
        let head = at + 2 + if self.op(at + 2) == "[" { self.close(at + 2) - at - 1 } else { 0 }; // type parameters wait
        let close = if self.op(head) == "(" { self.close(head) } else { head };
        let body = self.find(head, ":");
        if self.name(at) == "def" {
            let mut i = head + 1;
            while i < close {
                let next = self.find(i, ",").min(close);
                i += usize::from(matches!(self.op(i), "*" | "**" | "/"));
                let value = self.find(i, "=").min(next);
                if i < next && !(self.quiet(i + 2, value.max(i + 2), true, o) && (value == next || self.quiet(value + 1, next, false, o))) && value > i {
                    return true;
                }
                i = next + 1;
            }
            return self.op(close + 1) == "->" && !self.quiet(close + 2, body, true, o);
        }
        // the bases of a class
        let (mut own, mut values, mut i) = (false, false, head + 1);
        let bases = i < close;
        while i < close {
            let next = self.find(i, ",").min(close);
            let mut stop = i;
            let name = self.dotted(&mut stop);
            if self.op(stop) != "=" {
                let known = self.op(stop) == "(" && self.fixed(i, next, o);
                if !known && !(self.op(stop) != "(" && self.quiet(i, next, true, o)) {
                    return true;
                }
                own |= !known && o.of(&name).is_none() && !o.plain.contains(&name);
                values |= o.of(&name).is_some_and(|(module, _)| module == "enum");
            } else if !self.quiet(stop + 1, next, false, o) {
                return true;
            }
            i = next + 1;
        }
        let (mut members, mut makes) = (false, false);
        let (mut seen, mut names) = (HashSet::new(), HashSet::new());
        i = body + 1;
        while i < self.t.len() {
            if matches!(self.t[i].t, Tok::Newline | Tok::Indent | Tok::Dedent | Tok::Op(";")) {
                i += 1;
                continue;
            }
            let end = self.end(i);
            let w = Words { names: self.names, t: &self.t[i..end] };
            let mut first = 0;
            while w.op(first) == "@" {
                first = (first..w.t.len()).find(|i| w.t[*i].t == Tok::Newline).unwrap_or(w.t.len()) + 1;
            }
            let decorated = first > 0;
            first += usize::from(w.name(first) == "async");
            let is_def = matches!(w.name(first), "def" | "class");
            let looks = if is_def { first } else { w.t.len() };
            if (0..looks).any(|i| names.contains(w.name(i)) && (o.is(&MAKERS, w.name(i)) || o.is(&LOOKS, w.name(i)))) {
                return true; // `cache` is a name of the class itself here
            }
            if is_def {
                if w.acts(o, &seen) {
                    return true;
                }
                makes |= matches!(w.name(first + 1), "__init__" | "__new__");
                names.insert(w.name(first + 1));
                if decorated {
                    seen.insert(w.name(first + 1));
                }
            } else if w.sets().is_some() {
                members |= w.op(1) != ":" || !data && w.find(2, "=") < w.t.len();
                // an Enum compares the values of its members
                let end = (0..w.t.len()).rev().find(|i| !matches!(w.t[*i].t, Tok::Newline | Tok::Op(";") | Tok::Dedent)).map_or(0, |i| i + 1);
                let value = w.find(0, "=") + 1;
                if w.sets_acts(o) || values && value < end && !w.fixed(value, end, o) {
                    return true;
                }
                makes |= (0..w.t.len()).any(|i| matches!(w.name(i), "__init__" | "__new__"));
                names.extend((0..w.t.len()).map(|i| w.name(i)).filter(|n| !n.is_empty()));
            } else if !(w.name(0) == "pass" || w.op(0) == "..." && w.t.len() <= 2 || matches!(w.t[0].t, Tok::Str(_)) && !matches!(w.t.get(1).map(|t| &t.t), Some(Tok::Op(o)) if *o != ";")) {
                return true;
            }
            i = end;
        }
        members && (own || makes && bases) // the members of an Enum run its `__init__`
    }
    /// Whether no base of a class can be an `Enum`.
    fn is_plain(&self, o: &Origins) -> bool {
        let mut at = 0;
        while self.op(at) == "@" {
            at = (at..self.t.len()).find(|i| self.t[*i].t == Tok::Newline).unwrap_or(self.t.len()) + 1;
        }
        let end = self.find(at, ":");
        (at + 2..end).all(|i| match self.name(i) {
            "" => matches!(self.op(i), "(" | ")" | "," | "."),
            _ if self.op(i - 1) == "." => true,
            _ => {
                let name = self.dotted(&mut i.clone());
                o.plain.contains(&name) || o.of(&name).is_some_and(|(module, name)| module != "enum" && (module != "builtins" || name == "object" || name == "Exception" || name.ends_with("Error")))
            }
        })
    }
    /// Whether a definition lets something see when other classes are made or names are read.
    fn odd(&self, top: usize) -> bool {
        (top..self.t.len()).any(|i| match self.name(i) {
            "def" => i == top && matches!(self.name(i + 1), "__getattr__" | "__dir__"),
            "class" if self.starts(i) => {
                let end = self.find(i, ":");
                (i + 2..end).any(|k| match self.name(k) {
                    "metaclass" => !(self.name(k + 2) == "ABCMeta" || self.name(k + 2) == "abc" && self.name(k + 4) == "ABCMeta"),
                    "type" | "EnumMeta" | "EnumType" => true,
                    "ABCMeta" => self.op(k - 1) != "=" && !(self.op(k - 1) == "." && self.op(k - 3) == "="),
                    _ => self.op(k) == "**",
                })
            }
            _ => false,
        })
    }
    /// The end of the statement at `at`, with its block and what follows an `if` or a `try`.
    fn end(&self, mut at: usize) -> usize {
        loop {
            let head = self.name(at).to_string();
            let decorator = self.op(at) == "@";
            let mut depth = 0;
            while at < self.t.len() {
                at += 1;
                match self.t[at - 1].t {
                    Tok::Indent => depth += 1,
                    Tok::Dedent => depth -= 1,
                    Tok::Newline => {}
                    Tok::Op(";") if depth == 0 && !decorator && !has(COMPOUND, &head) => return at,
                    _ => continue,
                }
                if depth <= 0 && !matches!(self.t.get(at).map(|t| &t.t), Some(Tok::Indent)) {
                    break;
                }
            }
            if at >= self.t.len() || !(decorator || has(MORE, self.name(at)) && has(COMPOUND, &head) || has(MORE, self.name(at)) && has(MORE, &head)) {
                return at;
            }
        }
    }
    /// The names that `a = b = value` or `a: T = value` sets; none for another statement.
    fn sets(&self) -> Option<Vec<String>> {
        if !self.name(0).is_empty() && self.op(1) == ":" {
            return (!has(COMPOUND, self.name(0)) && !ptl_py::sym::is_keyword(self.sym(0)?)).then(|| vec![self.name(0).into()]);
        }
        let (mut at, mut out) = (0, vec![]);
        loop {
            let end = self.find(at, "=");
            if end == self.t.len() {
                return (!out.is_empty()).then_some(out);
            }
            for i in at..end {
                match &self.t[i].t {
                    Tok::Name(s) if !ptl_py::sym::is_keyword(*s) && (i == at || !matches!(self.t[i - 1].t, Tok::Name(_))) => out.push(self.name(i).into()),
                    Tok::Op("(" | ")" | "," | "[" | "]") if !(self.op(i) != "," && i > at && matches!(self.t[i - 1].t, Tok::Name(_)) && matches!(self.op(i), "(" | "[")) && !(i > at && matches!(self.op(i - 1), ")" | "]") && matches!(self.op(i), "(" | "[")) => {}
                    _ => return None,
                }
            }
            at = end + 1;
        }
    }
    fn sym(&self, at: usize) -> Option<ptl_py::sym::Sym> {
        match self.t.get(at)?.t { Tok::Name(s) => Some(s), _ => None }
    }
}

/// The names and the bytes of tokens; places and comments do not count.
struct Seen<'a> {
    names: &'a Interner,
    bytes: Vec<u8>,
    words: HashSet<String>,
    free: bool,
    /// It has the word `verify`: that runs all tests of a module.
    verify: bool,
    modules: &'a [(&'a str, &'a str)],
}

impl Seen<'_> {
    fn part(&mut self, kind: u8, text: &[u8]) {
        self.bytes.push(kind);
        self.bytes.extend((text.len() as u32).to_le_bytes());
        self.bytes.extend(text);
    }
    fn text(&mut self, text: &str, prose: bool) {
        self.part(b's', text.as_bytes());
        // `open("shop.py")` in any form
        self.free |= has(HIDDEN, text) || text.strip_suffix(".py").is_some_and(|t| self.modules.iter().any(|(name, _)| t.ends_with(name)));
        for word in text.split(|c: char| c != '_' && !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
            if text.len() < TEXT || !prose {
                self.words.insert(word.into());
            }
        }
    }
    fn tokens(&mut self, tokens: &[Token]) {
        for (i, t) in tokens.iter().enumerate() {
            match &t.t {
                Tok::Name(s) => {
                    let name = self.names.name(*s);
                    self.part(b'n', name.as_bytes());
                    self.verify |= name == "verify";
                    if i > 0 && tokens[i - 1].t == Tok::Op(".") {
                        self.free |= has(HIDDEN, name);
                    } else {
                        self.words.insert(name.into());
                    }
                }
                Tok::Str(text) => {
                    let alone = |t: Option<&Token>| t.is_none_or(|t| matches!(t.t, Tok::Newline | Tok::Indent | Tok::Dedent | Tok::Op(";" | ":")));
                    self.text(text, alone(i.checked_sub(1).map(|i| &tokens[i])) && alone(tokens.get(i + 1)) && tokens.get(i + 1).is_none_or(|t| t.t != Tok::Op(":")));
                }
                Tok::Bytes(b) => self.part(b'b', b),
                Tok::FStr(parts) => self.format(parts),
                Tok::Op(o) => self.part(b'o', o.as_bytes()),
                other => self.part(b'x', format!("{other:?}").as_bytes()),
            }
        }
    }
    fn format(&mut self, parts: &[FTok]) {
        self.part(b'f', &[]);
        for p in parts {
            match p {
                FTok::Lit(text) => self.text(text, false),
                FTok::Expr { toks, conv, spec, debug } => {
                    self.part(b'e', format!("{conv:?} {debug:?}").as_bytes());
                    self.tokens(toks);
                    self.format(spec);
                }
            }
        }
        self.part(b'g', &[]);
    }
}

impl<'a> Project<'a> {
    /// The files by module name, in any order. `None` when one is no Python.
    pub fn new(texts: &'a [(&'a str, &'a str)]) -> Option<Project<'a>> {
        let mut files = texts.iter().map(|(name, text)| File::new(name, text, texts)).collect::<Option<Vec<_>>>()?;
        if files.iter().any(|f| f.odd) {
            for f in &mut files {
                f.always = (0..f.pieces.len()).collect();
            }
        }
        let mut active: HashSet<usize> = (0..files.len()).filter(|f| files[*f].always.iter().any(|p| !files[*f].imports.contains(p))).collect();
        // in a circle of imports, the file that starts first decides what the others get
        for f in 0..files.len() {
            let (mut todo, mut seen) = (files[f].loads.clone(), HashSet::new());
            while let Some(m) = todo.pop() {
                if seen.insert(m) {
                    todo.extend(&files[m].loads);
                }
            }
            if seen.contains(&f) {
                active.insert(f);
            }
        }
        while let Some(f) = (0..files.len()).find(|f| !active.contains(f) && files[*f].loads.iter().any(|m| active.contains(m))) {
            active.insert(f);
        }
        Some(Project { texts, files, active })
    }

    fn at(&self, module: &str) -> Option<usize> {
        self.texts.iter().position(|(name, _)| *name == module)
    }

    /// The pieces that a test needs, in the order of the files. `None` when it can need all.
    fn reach(&self, module: &str, test: &str) -> Option<Vec<(usize, usize)>> {
        self.start(module, test).map(|(found, _)| found)
    }

    /// The same, and which files start.
    fn start(&self, module: &str, test: &str) -> Option<(Vec<(usize, usize)>, Vec<bool>)> {
        let home = self.at(module)?;
        let root = test.split('.').next()?;
        self.files[home].binds.get(root)?;
        let mut todo: Vec<Need> = vec![(home, Some(root.into()))];
        let (mut seen, mut found) = (HashSet::new(), HashSet::new());
        let mut started = vec![false; self.files.len()];
        while let Some(need) = todo.pop() {
            if !seen.insert(need.clone()) {
                continue;
            }
            let (at, name) = need;
            let file = &self.files[at];
            let mut some: Vec<usize> = match name.as_deref() {
                None => vec![],
                Some("*") => (0..file.pieces.len()).collect(),
                Some(name) => match file.binds.get(name) {
                    Some(some) => some.clone(),
                    None if file.star || file.always.iter().any(|p| file.pieces[*p].binds.contains(name)) => vec![],
                    None => (0..file.pieces.len()).collect(), // nobody knows where it comes from
                },
            };
            if !std::mem::replace(&mut started[at], true) {
                some.extend(&file.always);
                todo.extend(file.loads.iter().map(|m| (*m, None)));
            }
            for p in some {
                if !found.insert((at, p)) {
                    continue;
                }
                let piece = &file.pieces[p];
                if piece.free {
                    return None;
                }
                todo.extend(piece.needs.iter().cloned());
                todo.extend(piece.words.iter().map(|w| (at, Some(w.clone()))));
            }
        }
        let mut found: Vec<_> = found.into_iter().collect();
        found.sort_by_key(|(at, p)| (self.texts[*at].0, *p));
        Some((found, started))
    }

    /// A digest of all that the result of a test depends on, except the flags.
    pub fn key(&self, module: &str, test: &str) -> String {
        let mut text = format!("{module} {test}\n");
        if let Some((found, started)) = self.start(module, test) {
            // the order in which files do something counts too, so their import statements belong to it
            let mut all: BTreeSet<_> = found.iter().map(|(at, p)| (self.texts[*at].0, *p, *at)).collect();
            for at in (0..self.files.len()).filter(|at| started[*at]) {
                let file = &self.files[at];
                all.extend(file.packages.iter().map(|p| (self.texts[at].0, *p, at)));
                all.extend(file.imports.iter().filter(|p| file.pieces[**p].needs.iter().any(|n| self.active.contains(&n.0))).map(|p| (self.texts[at].0, *p, at)));
            }
            for (name, p, at) in all {
                text += &format!("{name} {}\n", self.files[at].pieces[p].digest);
            }
        } else {
            let mut all: Vec<_> = self.texts.iter().collect();
            all.sort();
            text += &format!("all {all:?}");
        }
        ptl_rt::sandbox::sha256_hex(text.as_bytes())
    }

    /// The names of the file of a test that it cannot reach.
    pub fn unused(&self, module: &str, test: &str) -> Vec<&str> {
        let (Some(home), Some(found)) = (self.at(module), self.reach(module, test)) else { return vec![] };
        let found: HashSet<usize> = found.into_iter().filter(|f| f.0 == home).map(|f| f.1).collect();
        let mut out: Vec<&str> = self.files[home].binds.iter().filter(|(_, some)| !some.iter().any(|p| found.contains(p))).map(|(name, _)| &**name).collect();
        out.sort_unstable();
        out
    }

    /// The files with only the lines that a test needs; the other lines are empty, so that each
    /// line keeps its number.
    pub fn slice(&self, module: &str, test: &str) -> Vec<(&'a str, String)> {
        let Some(found) = self.reach(module, test) else { return self.texts.iter().map(|(name, text)| (*name, text.to_string())).collect() };
        let mut out = vec![];
        for (at, (name, text)) in self.texts.iter().enumerate() {
            let file = &self.files[at];
            let mut keep: Vec<(u32, u32)> = found.iter().filter(|f| f.0 == at).map(|f| file.pieces[f.1].lines).collect();
            keep.extend(file.imports.iter().map(|p| file.pieces[*p].lines));
            let mut lines = vec![false; text.lines().count() + 1];
            for (from, to) in keep {
                for line in from..to.min(lines.len() as u32) {
                    lines[line as usize] = true;
                }
            }
            out.push((*name, text.lines().enumerate().map(|(i, l)| if lines[i + 1] { format!("{l}\n") } else { "\n".into() }).collect()));
        }
        out
    }
}

impl File {
    fn new(name: &str, text: &str, all: &[(&str, &str)]) -> Option<File> {
        let mut names = Interner::default();
        let tokens = Lexer::new(text, &mut names).run().ok()?;
        let whole = Words { names: &names, t: &tokens };
        let module = |m: &str| all.iter().position(|(name, _)| *name == m);
        let mut f = File { pieces: vec![], binds: HashMap::new(), always: vec![], imports: vec![], packages: vec![], loads: vec![], odd: false, star: false };
        f.binds.insert("__doc__".into(), vec![]);
        let mut from = Origins::default();
        let mut defined = HashSet::new();
        let (mut tools, mut runs) = (false, vec![]); // it imports `ptl_verify`; statements with the word `verify`
        // `global name` and `name := value` can give a name another value
        for i in 0..tokens.len() {
            let name = |i: usize| whole.name(i).to_string();
            if whole.op(i + 1) == ":=" {
                from.again.insert(name(i));
            } else if whole.name(i) == "global" {
                let mut k = i + 1;
                while !whole.name(k).is_empty() {
                    from.again.insert(name(k));
                    k += 1 + usize::from(whole.op(k + 1) == ",");
                }
            }
        }
        from.other.clone_from(&from.again);
        let mut later = vec![]; // definitions and assignments: what they do depends on all imports
        f.odd = tokens.iter().any(|t| match &t.t {
            Tok::Name(s) => has(ODD, names.name(*s)),
            Tok::Str(text) => has(ODD, text),
            _ => false,
        });
        let (mut at, mut first_one) = (0, true);
        while at < tokens.len() && tokens[at].t != Tok::End {
            let end = whole.end(at);
            let w = Words { names: &names, t: &tokens[at..end] };
            // up to the line where the next statement starts: a text can have many lines
            let next = tokens.get(end).filter(|t| t.t != Tok::End).map_or(u32::MAX, |t| t.line);
            let lines = (tokens[at].line, if tokens[end - 1].t == Tok::Op(";") { next + 1 } else { next });
            at = end;
            if matches!(w.t[0].t, Tok::Newline | Tok::Op(";") | Tok::Dedent) {
                continue;
            }
            let first_one = std::mem::replace(&mut first_one, false);
            let main = matches!(w.t, [_, _, Token { t: Tok::Op("=="), .. }, Token { t: Tok::Str(s), .. }, Token { t: Tok::Op(":"), .. }, ..] if s == "__main__");
            if main && w.name(0) == "if" && w.name(1) == "__name__" && !(5..w.t.len()).any(|i| has(MORE, w.name(i)) && matches!(w.t[i - 1].t, Tok::Dedent | Tok::Newline)) {
                continue;
            }
            let p = f.pieces.len();
            if matches!(w.name(0), "import" | "from") {
                for (home, there, here) in w.import(0) {
                    let p = f.pieces.len();
                    let known = module(&home);
                    let star = there.as_deref() == Some("*");
                    f.loads.extend(known);
                    f.imports.push(p);
                    f.star |= star;
                    from.unknown |= star && !has(STANDARD, &home);
                    if star || home == "__future__" {
                        f.always.push(p);
                    }
                    if star {
                        for (_, list) in MAKERS.iter().chain(&LOOKS).filter(|(m, _)| *m == home) {
                            for name in list.split_ascii_whitespace() {
                                from.imports.entry(name.into()).or_default().push((home.clone(), Some(name.into())));
                            }
                        }
                    }
                    let alias = w.t.iter().any(|t| matches!(t.t, Tok::Name(s) if names.name(s) == "as"));
                    // `import collections.abc` binds `collections`
                    if known.is_some() && there.is_none() {
                        from.ours.insert(here.clone());
                    }
                    let made = if there.is_none() && !alias { here.clone() } else { home.clone() };
                    from.imports.entry(here.clone()).or_default().push((made, there.clone()));
                    if known.is_none() && has(PACKAGES, home.split('.').next().unwrap_or_default()) && (home.contains('.') || there.as_ref().is_some_and(|t| !t.starts_with(char::is_uppercase))) {
                        f.packages.push(p);
                    }
                    f.odd |= matches!(&*here, "__getattr__" | "__dir__");
                    let verify = home == "ptl_verify" && there.as_deref() == Some("verify");
                    tools |= home == "ptl_verify";
                    f.pieces.push(Piece {
                        digest: format!("import {home} {there:?} {here} {alias}"),
                        needs: known.map(|m| (m, Some(there.unwrap_or_else(|| "*".into())))).into_iter().collect(),
                        words: HashSet::new(),
                        binds: HashSet::new(),
                        free: verify || home == "logging.config" || has(FINDERS, home.split('.').next().unwrap_or_default()),
                        lines,
                    });
                    f.binds.entry(here).or_default().push(p);
                }
                continue;
            }
            let mut seen = Seen { names: &names, bytes: name.as_bytes().to_vec(), words: HashSet::new(), free: false, verify: false, modules: all };
            seen.tokens(w.t.strip_suffix(&w.t[w.t.len() - usize::from(w.op(w.t.len() - 1) == ";" || w.t[w.t.len() - 1].t == Tok::Newline)..]).unwrap_or(w.t));
            let mut piece = Piece { digest: ptl_rt::sandbox::sha256_hex(&seen.bytes), needs: vec![], words: seen.words, binds: HashSet::new(), free: seen.free, lines };
            for i in (0..w.t.len()).filter(|i| matches!(w.name(*i), "import" | "from") && w.starts(*i)) {
                for (home, there, _) in w.import(i) {
                    tools |= home == "ptl_verify";
                    from.unknown |= there.as_deref() == Some("*");
                    piece.free |= home == "logging.config" || home == "ptl_verify" && there.as_deref() == Some("verify") || has(FINDERS, home.split('.').next().unwrap_or_default());
                    piece.needs.extend(module(&home).map(|m| (m, Some(there.unwrap_or_else(|| "*".into())))));
                }
            }
            if seen.verify {
                runs.push(p);
            }
            let mut first = 0;
            let mut known = true; // all its decorators
            while w.op(first) == "@" {
                known = false;
                first = (first..w.t.len()).find(|i| w.t[*i].t == Tok::Newline)? + 1;
            }
            first += usize::from(w.name(first) == "async" && w.name(first + 1) == "def");
            let mut bound = vec![];
            if matches!(w.name(first), "def" | "class") {
                bound.push(w.name(first + 1).to_string());
                defined.insert(p);
                f.odd |= w.odd(first);
                if w.name(first) == "class" {
                    f.loads.extend(piece.needs.iter().map(|n| n.0));
                    if known && !from.other.contains(&bound[0]) && !from.imports.contains_key(&bound[0]) {
                        from.classes.insert(bound[0].clone());
                    }
                }
                later.push((p, w, true));
            } else if w.name(0) == "type" && !w.name(1).is_empty() {
                bound.push(w.name(1).into()); // nothing runs before somebody asks for the value
            } else if let Some(names) = w.sets() {
                f.odd |= names.iter().any(|n| matches!(&**n, "__getattr__" | "__dir__"));
                bound = names;
                later.push((p, w, false));
            } else if matches!(w.t, [Token { t: Tok::Str(_), .. }] | [Token { t: Tok::Str(_), .. }, Token { t: Tok::Newline | Tok::Op(";"), .. }]) {
                // only the first statement is the text of the file; another one does nothing
                if first_one {
                    bound.push("__doc__".into());
                }
            } else {
                f.always.push(p);
                f.loads.extend(piece.needs.iter().map(|n| n.0));
                piece.binds.clone_from(&piece.words);
                from.again.extend(piece.words.iter().cloned());
                from.other.extend(piece.words.iter().cloned());
                f.odd |= piece.words.contains("__getattr__") || piece.words.contains("__dir__");
            }
            for name in bound {
                if !(w.name(first) == "class" && first < w.t.len()) {
                    from.classes.remove(&name);
                }
                from.other.insert(name.clone());
                // inside a class `K`, `__name` stands for `_K__name`
                if name.starts_with('_') && !name.ends_with("__") {
                    for (at, _) in name.match_indices("__").filter(|(at, _)| *at > 0) {
                        f.binds.entry(name[at..].into()).or_default().push(p);
                    }
                }
                f.binds.entry(name).or_default().push(p);
            }
            f.pieces.push(piece);
        }
        from.classes.retain(|c| !from.again.contains(c) && !from.imports.contains_key(c) && f.binds.get(c).is_some_and(|b| b.len() == 1));
        // code that gives a library module another function, such as `dataclasses.dataclass = mine`
        f.odd |= (0..tokens.len()).any(|i| {
            let root = if whole.name(i) == "setattr" && whole.op(i + 1) == "(" { i + 2 } else { i };
            let set = root > i || whole.starts(i) && whole.op(i + 1) == "." && (whole.op(i + 3) == "=" || whole.op(i + 3) == "." && whole.op(i + 5) == "=");
            set && from.imports.get(whole.name(root)).is_some_and(|some| some.iter().any(|(home, there)| has(STANDARD, home) && (there.is_none() || root > i)))
        });
        for (p, w, definition) in later {
            if definition && w.is_plain(&from) {
                let first = (0..w.t.len()).find(|i| w.name(*i) == "class" && w.starts(*i));
                from.plain.extend(first.map(|i| w.name(i + 1).to_string()).filter(|c| from.classes.contains(c)));
            }
            if if definition { w.acts(&from, &HashSet::new()) } else { w.sets_acts(&from) } {
                f.always.push(p);
            }
        }
        for p in runs {
            f.pieces[p].free |= tools;
        }
        let binds = &f.binds;
        // `open = open` is still the usual one
        let own = |w: &str| binds.get(w).is_some_and(|b| b.iter().all(|p| defined.contains(p)));
        for p in &mut f.pieces {
            p.free |= DYNAMIC.split_ascii_whitespace().any(|w| p.words.contains(w) && !own(w));
            p.words.retain(|w| binds.contains_key(w));
        }
        Some(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "'''What it is for.'''\nimport b\nfrom b import x, y as z\nimport os.path as p2\nimport setup_things\nLIMIT = 3\nTABLE = {}\n\
        def helper(n): return n + LIMIT\ndef test_one(): assert helper(1) == 4\ndef test_x(): assert x() == 1\ndef test_z(): assert z() == 1\n\
        def test_b(): assert b.x() == 1\ndef test_table(): assert TABLE == {}\ndef test_eval(): assert eval('1') == 1\ndef test_text(): 'helper'\n\
        def test_inside():\n    from b import y\n    y()\nclass Box:\n    side: int = 2\n    @property\n    def area(self):\n        return helper(self.side)\n\
        def test_box():\n    assert f'{Box().area}' == '5'\nif __name__ == '__main__':\n    test_box()\n";
    const B: &str = "def x(): return 1\ndef y(): return w()\ndef w(): return 1\nclass Base:\n    pass\n";
    const S: &str = "READY = 1\n";
    const TESTS: [&str; 9] = ["one", "x", "z", "b", "table", "eval", "text", "inside", "box"];

    fn changed(file: usize, old: &str, new: &str) -> String {
        let keys = |texts: [&str; 3]| {
            let texts: Vec<(&str, &str)> = ["a", "b", "setup_things"].into_iter().zip(texts).collect();
            let p = Project::new(&texts).unwrap();
            TESTS.map(|t| p.key("a", &format!("test_{t}")))
        };
        let mut texts = [A, B, S];
        assert!(texts[file].contains(old), "{old}");
        let edited = texts[file].replacen(old, new, 1);
        let before = keys(texts);
        texts[file] = &edited;
        let after = keys(texts);
        (0..9).filter(|i| before[*i] != after[*i]).map(|i| TESTS[i]).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_key_changes_with_the_code_that_a_test_reaches() {
        let all = TESTS.join(" ");
        assert_eq!(changed(0, "LIMIT = 3", "LIMIT = 4"), "one eval text box");
        assert_eq!(changed(1, "def w(): return 1", "def w(): return 2"), "z b eval inside");
        assert_eq!(changed(1, "def x(): return 1", "def x():  # why\n    return 1"), "x b eval inside");
        assert_eq!(changed(1, "def x(): return 1", "def x(): return 2"), "x b eval inside"); // `inside` has the word `b`
        assert_eq!(changed(1, "def w()", "# why\n\ndef w()"), "eval");
        assert_eq!(changed(2, "READY = 1", "import b\nb.x = 5"), all);
        assert_eq!(changed(0, "import setup_things\n", ""), "eval");
        assert_eq!(changed(0, "TABLE = {}", "TABLE = {}\nTABLE[1] = 2"), all);
        assert_eq!(changed(0, "TABLE = {}", "TABLE = {}; TABLE = {1: 2}"), "table eval");
        assert_eq!(changed(0, "LIMIT = 3", "LIMIT = 3\nOTHER = 5"), "eval");
        assert_eq!(changed(0, "LIMIT = 3", "LIMIT = OTHER = 3"), "one eval text box");
        assert_eq!(changed(0, "y as z", "x as z"), "z eval");
        assert_eq!(changed(0, "side: int = 2", "side: int = 3"), "eval box");
        assert_eq!(changed(0, "side: int = 2", "side: int = make()"), all);
        assert_eq!(changed(0, "    @property", "    @trace"), all);
        assert_eq!(changed(1, "class Base:\n    pass", "class Base:\n    def __init_subclass__(cls): seen.append(cls)"), all);
        assert_eq!(changed(0, "'''What it is for.'''", "'''Another text.'''"), "eval");
        assert_eq!(changed(0, "TABLE = {}", "TABLE = {}; ONE = TABLE[1]"), all);
        assert_eq!(changed(0, "TABLE = {}", "TABLE = {}; TWO = LIMIT + 2"), all);
        assert_eq!(changed(0, "TABLE = {}", "TABLE = {}; TWO = 60 * 2, [1] * 3, 'a b'.split(), {1: helper}, set(), list[int] | None"), "eval");
        assert_eq!(changed(0, "TABLE = {}", "TABLE = {}; TWO = sorted([1], key=helper)"), all);
        assert_eq!(changed(1, "def y(): return w()\ndef w(): return 1", "def w(): return 1\ndef y(): return w()"), "z b eval inside");
        assert_eq!(changed(1, "class Base:\n    pass", "class Base:\n    a: int\n    def f(self, n: int = 2) -> list[str]: return [n]\n    x = 3"), "b eval inside");
        assert_eq!(changed(1, "class Base:\n    pass", "class Base:\n    x[1] = 3"), all);
        assert_eq!(changed(1, "class Base:\n    pass", "class Base(w()):\n    pass"), all);
        assert_eq!(changed(1, "class Base:\n    pass", "def __getattr__(name): return 1"), all);
        // two files that change the same thing: their order counts, but only when they do something
        assert_eq!(changed(0, "import b\nfrom b import x, y as z\nimport os.path as p2\nimport setup_things", "import setup_things\nimport b\nfrom b import x, y as z\nimport os.path as p2"), "eval");
        let keys = |a: &str| Project::new(&[("a", a), ("s", "V = []\n"), ("x", "from s import V\nV.append(1)\n"), ("y", "'Two.'\nimport x\n"), ("z", "from s import V\nV.append(2)\n")]).unwrap().key("a", "test");
        assert_ne!(keys("import y\nimport z\ndef test(): pass\n"), keys("import z\nimport y\ndef test(): pass\n"));
        assert_ne!(keys("import y\nfrom s import V\nV.append(3)\ndef test(): pass\n"), keys("from s import V\nV.append(3)\nimport y\ndef test(): pass\n"));
        assert_ne!(keys("def test(): assert not __doc__\n"), keys("'What it is for.'\ndef test(): assert not __doc__\n"));
        let keys = |m: &str| Project::new(&[("a", "import m\nfrom s import V\ndef test(): pass\n"), ("m", m), ("s", "V = []\n"), ("x", "from s import V\nV.append(1)\n"), ("y", "from s import V\nV.append(2)\n")]).unwrap().key("a", "test");
        assert_ne!(keys("import x\nimport y\n"), keys("import y\nimport x\n"));
        assert_eq!(changed(0, "== '__main__':\n    test_box()", "!= '__main__':\n    LIMIT = 9"), all);
        assert_eq!(changed(0, "    test_box()\n", "    pass\nelse:\n    LIMIT = 9\n"), all);
    }

    #[test]
    fn a_slice_keeps_the_lines() {
        let texts = [("a", A), ("b", B)];
        let p = Project::new(&texts).unwrap();
        let s = p.slice("a", "test_z");
        assert_eq!(s[0].1.lines().count(), A.lines().count());
        assert_eq!(s[0].1.lines().filter(|l| !l.is_empty()).collect::<Vec<_>>(), [
            "import b", "from b import x, y as z", "import os.path as p2", "import setup_things", "def test_z(): assert z() == 1",
        ]);
        assert_eq!(s[1].1.trim(), "def y(): return w()\ndef w(): return 1");
        assert_eq!(p.slice("a", "test_eval")[0].1, A);
    }
}
