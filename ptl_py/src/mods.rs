//! Imports and the native parts of the standard library.
use crate::ast::{BinOp, CmpOp};
use crate::bigint::BigInt;
use crate::builtins::{float_to_int, native_func};
use crate::digest;
use crate::ops::*;
use crate::sym::{s, Interner, Sym};
use crate::val::*;
use crate::vm::*;
use ptl_rt::builtins::host::Host;
use ptl_rt::sandbox::{self, outside, Capability};
use ptl_rt::{RtResult, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

type F = fn(&mut Vm, &[Val], Kw) -> R<Val>;

include!(concat!(env!("OUT_DIR"), "/pylib.rs"));

/// Names a native module takes from an embedded Python file when they are first used.
const LAZY: &[(&str, &str, &[&str])] = &[
    ("time", "_timefmt", &["struct_time", "gmtime", "localtime", "strftime", "strptime", "mktime", "asctime", "ctime", "tzname", "timezone", "altzone", "daylight", "get_clock_info"]),
    ("functools", "_functools_py", &["wraps", "update_wrapper", "total_ordering", "cached_property", "singledispatch", "singledispatchmethod", "partialmethod", "cmp_to_key", "_CacheInfo", "WRAPPER_ASSIGNMENTS", "WRAPPER_UPDATES"]),
    ("collections", "_collections_py", &["namedtuple", "Counter", "OrderedDict"]),
    ("collections", "_collections_user", &["ChainMap", "UserDict", "UserList", "UserString"]),
    ("json", "_json_py", &["JSONEncoder", "JSONDecoder", "JSONDecodeError"]),
    ("re", "_re_py", &["error", "PatternError", "RegexFlag"]),
    ("os", "_os_py", &["walk", "scandir", "fspath", "fsdecode", "fsencode", "PathLike", "makedirs", "getenv", "putenv", "stat", "access", "get_terminal_size", "uname", "error", "removedirs", "DirEntry", "stat_result", "terminal_size", "fdopen", "close", "write", "_new_fd", "strerror", "SEEK_SET", "SEEK_CUR", "SEEK_END"]),
    ("http", "_http", &["HTTPStatus", "HTTPMethod"]),
    ("hashlib", "_hashlib_py", &["file_digest"]),
    ("sys", "_sys_py", &["version_info", "float_info", "int_info", "hash_info", "implementation", "flags", "thread_info"]),
    ("_thread", "threading", &["get_ident", "get_native_id"]),
    ("heapq", "_heapq_py", &["merge", "nlargest", "nsmallest", "_heapify_max"]),
    ("binascii", "_binascii_py", &["Error", "Incomplete"]),
    ("base64", "_base64_py", &["b85encode", "b85decode", "a85encode", "a85decode"]),
    ("copy", "_copy_py", &["Error", "error", "replace"]),
    ("itertools", "_itertools_py", &["groupby", "batched"]),
    ("io", "_io_py", &["IOBase", "RawIOBase", "BufferedIOBase", "TextIOBase", "TextIOWrapper", "UnsupportedOperation", "SEEK_SET", "SEEK_CUR", "SEEK_END", "DEFAULT_BUFFER_SIZE"]),
];
/// Modules without an embedded file: their functions are in the table below.
const NATIVE: &[&str] = &["math", "time", "sys", "operator", "functools", "collections", "itertools", "json", "re", "os", "os.path", "heapq", "bisect", "copy", "hashlib", "base64", "binascii", "io", "_random", "_legacy", "_traceback", "gc", "builtins", "_abc", "_ast", "_csv", "_datetime", "errno", "keyword", "urllib", "xml", "concurrent", "__future__", "importlib", "email", "http", "_thread", "_np"];
/// Modules that would need real authority over the host.
const DENIED: &[(&str, Capability)] = &[
    ("ctypes", Capability::Native), ("cffi", Capability::Native), ("mmap", Capability::Native), ("_ctypes", Capability::Native), ("socket", Capability::Network), ("ssl", Capability::Network), ("http.client", Capability::Network), ("http.server", Capability::Network),
    ("socketserver", Capability::Network), ("ftplib", Capability::Network), ("smtplib", Capability::Network), ("telnetlib", Capability::Network), ("multiprocessing", Capability::Subprocess), ("pty", Capability::Subprocess),
    ("fcntl", Capability::Native), ("resource", Capability::Native), ("pwd", Capability::Filesystem), ("sqlite3", Capability::Filesystem),
];

pub fn all_modules() -> Vec<String> {
    let mut v: Vec<String> = NATIVE.iter().map(|n| n.to_string()).chain(PYLIB.iter().flat_map(|p| [p.0.to_string(), p.0.trim_start_matches('_').replace('_', ".")])).collect();
    v.sort();
    v.dedup();
    v
}
/// Top-level modules a program can import.
pub fn library() -> impl Iterator<Item = &'static str> { NATIVE.iter().copied().chain(PYLIB.iter().map(|p| p.0)).filter(|n| !n.contains(['_', '.']) || *n == "__future__") }
pub fn public_name(name: &str) -> &str { LAZY.iter().find(|l| l.1 == name).map_or(name, |l| l.0) }

pub struct LibUnit { unit: crate::comp::Unit, names: Vec<Arc<str>> }
fn lib_unit(name: &str, src: &str) -> Result<Arc<LibUnit>, crate::lex::SynErr> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<LibUnit>>>> = OnceLock::new();
    outside(|| {
        let c = CACHE.get_or_init(Default::default);
        let hit = c.lock().unwrap_or_else(|e| e.into_inner()).get(name).cloned();
        if let Some(u) = hit { return Ok(u) }
        let mut names = Interner::default();
        let body = crate::parse::parse_module(src, &mut names)?;
        let mut unit = crate::comp::compile(&body, &mut names, vec![], crate::comp::Opts { capture: false, ..Default::default() })?;
        unit.finalize = false;
        let u = Arc::new(LibUnit { unit, names: names.own_names().to_vec() });
        c.lock().unwrap_or_else(|e| e.into_inner()).insert(name.to_string(), u.clone());
        Ok(u)
    })
}

impl Vm<'_> {
    /// Compiled library code with names renumbered for this VM.
    fn bind_lib(&mut self, u: &LibUnit) -> crate::comp::Unit {
        let map: Vec<Sym> = u.names.iter().map(|n| self.st.names.sym(n)).collect();
        let base = crate::sym::STATIC_COUNT;
        let mut unit = u.unit.clone();
        unit.rename(&|n| if n < base { n } else { map[(n - base) as usize] });
        unit
    }
    fn import_error<T>(&mut self, t: Sym, msg: String, name: &str) -> R<T> {
        let e = self.exc(t, vec![Val::string(msg)]);
        if let Val::Inst(i) = &e { self.set_own(i, s::name, Val::str(name)) }
        Err(Box::new(Er::Exc(e)))
    }
    /// Load one module by its full name.
    pub fn load(&mut self, name: &str) -> R<u32> {
        if let Some(m) = self.st.modmap.get(name) { return Ok(*m) }
        self.tick(50)?;
        if name == "__main__" { return Ok(0) }
        if name == "posixpath" { let m = self.load("os.path")?; self.st.modmap.insert(name.into(), m); return Ok(m) }
        if let Some(d) = DENIED.iter().find(|d| d.0 == name) {
            if let Err(f) = sandbox::require(d.1, &format!("import {name}")) { return self.fault(f, None) }
            return self.import_error(s::ModuleNotFoundError, format!("No module named '{name}'"), name);
        }
        let file = name.replace('.', "_");
        // library developers can try edited files without a new build
        #[cfg(debug_assertions)]
        if let Ok(dir) = std::env::var("PTL_PYLIB") {
            if let Ok(src) = std::fs::read_to_string(format!("{dir}/{file}.py")) {
                let u = match lib_unit(&file, &src) { Ok(u) => u, Err(e) => return self.err(s::SystemError, format!("library module {name}: line {}: {}", e.line, e.msg)) };
                let m = self.new_module(name);
                self.st.modmap.insert(name.into(), m);
                let unit = self.bind_lib(&u);
                let code = self.bind_unit(Arc::new(unit), m);
                let r = self.nested(|vm| vm.exec_unit(code, None));
                if let Err(e) = r { self.st.modmap.remove(name); return Err(e) }
                return Ok(m);
            }
        }
        if NATIVE.contains(&name) { let m = self.new_module(name); self.st.modmap.insert(name.into(), m); self.st.mods[m as usize].native = true; self.fill(m, name)?; return Ok(m) }
        if let Some((_, src)) = PYLIB.iter().find(|p| p.0 == file && (!name.contains('.') || !p.0.starts_with('_'))) {
            let u = match lib_unit(&file, src) { Ok(u) => u, Err(e) => return self.err(s::SystemError, format!("library module {name}: line {}: {}", e.line, e.msg)) };
            let m = self.new_module(name);
            self.st.modmap.insert(name.into(), m);
            let unit = self.bind_lib(&u);
            let code = self.bind_unit(Arc::new(unit), m);
            let r = self.nested(|vm| vm.exec_unit(code, None));
            if let Err(e) = r { self.st.modmap.remove(name); return Err(e) }
            return Ok(m);
        }
        if let Some((path, text)) = self.user_module(name)? {
            self.tick(200 + text.len() as u64 * 4)?;
            let r = crate::parse::parse_module(&text, &mut self.st.names).and_then(|b| crate::comp::compile(&b, &mut self.st.names, vec![s::__file__, s::__package__], crate::comp::Opts { capture: false, ..Default::default() }));
            let unit = match r { Ok(u) => u, Err(e) => return Err(crate::builtins::syntax_error(self, e, &text)) };
            let m = self.new_module(name);
            self.st.modmap.insert(name.into(), m);
            let parent = if path.ends_with("__init__.py") { name } else { name.rsplit_once('.').map_or("", |p| p.0) };
            let parent = Val::str(parent);
            self.st.mods[m as usize].set(s::__file__, Val::string(path));
            self.st.mods[m as usize].set(s::__package__, parent);
            let code = self.bind_unit(Arc::new(unit), m);
            let r = self.nested(|vm| vm.exec_unit(code, None));
            if let Err(e) = r { self.st.modmap.remove(name); return Err(e) }
            return Ok(m);
        }
        if let Some((p, _)) = name.rsplit_once('.') { if self.st.modmap.get(p).is_some_and(|m| *m != 0 && !self.has_submodules(p)) { return self.import_error(s::ModuleNotFoundError, format!("No module named '{name}'; '{p}' is not a package"), name) } }
        self.import_error(s::ModuleNotFoundError, format!("No module named '{name}'"), name)
    }
    fn has_submodules(&self, p: &str) -> bool { let q = format!("{}_", p.replace('.', "_")); matches!(p, "os" | "urllib" | "collections" | "xml" | "concurrent") || PYLIB.iter().any(|x| x.0.starts_with(&q)) }
    /// A module among the program's own files.
    fn user_module(&mut self, name: &str) -> R<Option<(String, String)>> {
        if name.starts_with('.') || name.is_empty() { return Ok(None) }
        let stem = name.replace('.', "/");
        settle_files(self)?;
        let files = self.host.virtual_files();
        let open = sandbox::policy().is_none_or(|p| p.filesystem);
        // a program on disk imports the files next to it
        let base = if files.is_none() { self.st.argv.first().and_then(|p| p.rsplit_once('/')).map_or(String::new(), |p| format!("{}/", p.0)) } else { String::new() };
        let mut dirs = vec![];
        if let Some(m) = self.st.modmap.get("sys").copied() { if let Some(Val::List(l)) = self.st.mods[m as usize].get(s::path) { dirs.extend(l.v.borrow().iter().take(64).filter_map(|d| d.as_str().map(|t| t.s.clone()))) } }
        if dirs.is_empty() { dirs.push(String::new()) }
        let mut places = vec![];
        for d in dirs {
            let d = if d.is_empty() { base.clone() } else { let d = local(self, &d); if d.is_empty() { d } else { format!("{}/", d.trim_end_matches('/')) } };
            places.extend([format!("{d}{stem}.py"), format!("{d}{stem}/__init__.py")]);
        }
        for path in places {
            let known = files.as_ref().is_some_and(|f| f.contains(&path));
            if !known && !open { continue }
            match self.host.read_file(&path) { Ok(t) => return Ok(Some((path, t))), Err(f) if known || sandbox::is_limit_code(f.code) => return self.fault(f, None), Err(_) => {} }
        }
        Ok(None)
    }
    /// `import a.b.c`: the first module (`top`) or the last one.
    pub fn import(&mut self, name: &str, level: u32, top: bool, module: u32) -> R<Val> {
        let full = if level > 0 {
            let me = self.st.mods[module as usize].name.clone();
            let is_pkg = matches!(self.st.mods[module as usize].get(s::__file__), Some(Val::Str(f)) if f.s.ends_with("__init__.py"));
            let mut parts: Vec<&str> = if module == 0 { vec![] } else { me.split('.').collect() };
            for _ in 0..level - is_pkg.then_some(1).unwrap_or(0) { if parts.pop().is_none() { return self.err(s::ImportError, "attempted relative import with no known parent package") } }
            if !name.is_empty() { parts.push(name) }
            if parts.is_empty() { return self.err(s::ImportError, "attempted relative import with no known parent package") }
            parts.join(".")
        } else { name.to_string() };
        if let Some(v) = self.injected(&full) { return Ok(v) }
        let mut first = None;
        let mut last = 0;
        let mut at = 0;
        loop {
            let end = full[at..].find('.').map(|i| at + i);
            let part = &full[..end.unwrap_or(full.len())];
            let m = self.load(part)?;
            if let (Some(_), Some((_, leaf))) = (first, part.rsplit_once('.')) { let n = self.sym(leaf); self.st.mods[last as usize].set(n, Val::Module(m as u64)) }
            first.get_or_insert(m);
            last = m;
            match end { Some(e) => at = e + 1, None => break }
        }
        Ok(Val::Module(if top { (first.unwrap_or(last)) as u64 } else { last as u64 }))
    }
    /// What the program itself put into `sys.modules`.
    fn injected(&mut self, name: &str) -> Option<Val> {
        if self.st.modmap.contains_key(name) { return None }
        let d = self.st.sys_modules.as_ref()?;
        let found = d.d.borrow().get_str(name).cloned();
        found
    }
    pub fn import_from(&mut self, o: &Val, n: Sym) -> R<Val> {
        let r = self.getattr(o, n);
        if let Some(v) = self.catch(r, s::AttributeError)? { return Ok(v) }
        let Val::Module(m) = o else { let t = format!("cannot import name '{}'", self.nm(n)); return self.err(s::ImportError, t) };
        let (me, leaf) = (self.st.mods[*m as usize].name.clone(), self.nm(n).to_string());
        let sub = format!("{me}.{leaf}");
        let r = self.load(&sub);
        if let Some(x) = self.catch(r, s::ModuleNotFoundError)? { self.st.mods[*m as usize].set(n, Val::Module(x as u64)); return Ok(Val::Module(x as u64)) }
        self.import_error(s::ImportError, format!("cannot import name '{leaf}' from '{me}' (unknown location)"), &me)
    }
    /// Constants of a native module.
    fn fill(&mut self, m: u32, name: &str) -> R<()> {
        let put = |vm: &mut Self, n: &str, v: Val| { let n = vm.sym(n); vm.st.mods[m as usize].set(n, v) };
        match name {
            "math" => for (n, v) in [("pi", std::f64::consts::PI), ("e", std::f64::consts::E), ("tau", std::f64::consts::TAU), ("inf", f64::INFINITY), ("nan", f64::NAN)] { put(self, n, Val::float(v)) },
            "sys" => {
                self.st.sys_mod = Some(m);
                let argv = Val::list(self.st.argv.iter().map(|t| Val::str(t)).collect());
                put(self, "argv", argv);
                for (i, n) in ["stdin", "stdout", "stderr"].into_iter().enumerate() { let v = Val::other(Other::Stream(i as u8)); put(self, n, v.clone()); put(self, &format!("__{n}__"), v) }
                for (n, v) in [("version", "3.13.5 (PotatoLang sandbox)"), ("platform", "linux"), ("byteorder", "little"), ("executable", ""), ("prefix", "/usr"), ("base_prefix", "/usr"), ("exec_prefix", "/usr"), ("ps1", ">>> "), ("copyright", "")] { put(self, n, Val::str(v)) }
                put(self, "maxsize", Val::Int(i64::MAX));
                put(self, "maxunicode", Val::Int(0x10ffff));
                put(self, "path", Val::list(vec![Val::str("")]));
                put(self, "api_version", Val::Int(1013));
                put(self, "hexversion", Val::Int(0x030d_05f0));
                put(self, "dont_write_bytecode", Val::Bool(Flag::T));
                let names = NATIVE.iter().chain(&["string", "datetime", "random", "typing"]).map(|n| Val::str(n)).collect();
                put(self, "builtin_module_names", Val::tuple(names));
            }
            "os" => {
                for (n, v) in [("sep", "/"), ("linesep", "\n"), ("name", "posix"), ("pathsep", ":"), ("curdir", "."), ("pardir", ".."), ("extsep", "."), ("devnull", "/dev/null")] { put(self, n, Val::str(v)) }
                for (n, v) in [("R_OK", 4), ("W_OK", 2), ("X_OK", 1), ("F_OK", 0)] { put(self, n, Val::Int(v)) }
                put(self, "altsep", Val::None);
                let p = self.load("os.path")?;
                put(self, "path", Val::Module(p as u64));
            }
            "os.path" => {
                let p = self.load("_os_path")?;
                let list: Vec<(Sym, Val)> = { let md = &self.st.mods[p as usize]; md.names.iter().copied().zip(md.g.iter().cloned()).filter(|x| !x.1.unbound() && !self.nm(x.0).starts_with('_')).collect() };
                for (n, v) in list { self.st.mods[m as usize].set(n, v) }
                for (n, v) in [("sep", "/"), ("curdir", "."), ("pardir", ".."), ("pathsep", ":"), ("__name__", "posixpath")] { put(self, n, Val::str(v)) }
            }
            "re" => for (n, v) in [("I", 2), ("IGNORECASE", 2), ("L", 4), ("LOCALE", 4), ("M", 8), ("MULTILINE", 8), ("S", 16), ("DOTALL", 16), ("U", 32), ("UNICODE", 32), ("X", 64), ("VERBOSE", 64), ("A", 256), ("ASCII", 256), ("NOFLAG", 0)] { put(self, n, Val::Int(v)) },
            "hashlib" => { let v = Val::tuple(HASHES.iter().map(|t| Val::str(t)).collect()); let set = crate::obj::builtin_class(s::set); let v = self.construct(&set, &[v], NO_KW)?; put(self, "algorithms_available", v.clone()); put(self, "algorithms_guaranteed", v) }
            "errno" => {
                let codes = DictObj::new(Table::default());
                for (n, v) in [("EPERM", 1), ("ENOENT", 2), ("ESRCH", 3), ("EINTR", 4), ("EIO", 5), ("ENXIO", 6), ("E2BIG", 7), ("ENOEXEC", 8), ("EBADF", 9), ("ECHILD", 10), ("EAGAIN", 11), ("ENOMEM", 12), ("EACCES", 13), ("EFAULT", 14), ("ENOTBLK", 15), ("EBUSY", 16), ("EEXIST", 17), ("EXDEV", 18), ("ENODEV", 19), ("ENOTDIR", 20), ("EISDIR", 21), ("EINVAL", 22), ("ENFILE", 23), ("EMFILE", 24), ("ENOTTY", 25), ("ETXTBSY", 26), ("EFBIG", 27), ("ENOSPC", 28), ("ESPIPE", 29), ("EROFS", 30), ("EMLINK", 31), ("EPIPE", 32), ("EDOM", 33), ("ERANGE", 34), ("EDEADLK", 35), ("ENAMETOOLONG", 36), ("ENOSYS", 38), ("ENOTEMPTY", 39), ("ELOOP", 40), ("EADDRINUSE", 98), ("ECONNABORTED", 103), ("ECONNRESET", 104), ("ENOTCONN", 107), ("ETIMEDOUT", 110), ("ECONNREFUSED", 111), ("EHOSTUNREACH", 113), ("EINPROGRESS", 115)] { put(self, n, Val::Int(v)); self.dict_set(&codes, Val::Int(v), Val::str(n))? }
                put(self, "errorcode", Val::Dict(codes))
            }
            "keyword" => { let v = Val::list(["False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield"].iter().map(|t| Val::str(t)).collect()); put(self, "kwlist", v); let v = Val::list(["_", "case", "match", "type"].iter().map(|t| Val::str(t)).collect()); put(self, "softkwlist", v) }
            "__future__" => for n in ["annotations", "division", "print_function", "absolute_import", "unicode_literals", "generators", "nested_scopes", "with_statement", "generator_stop"] { put(self, n, Val::Bool(Flag::T)) },
            "builtins" => for n in crate::builtins::builtin_names() { let k = self.sym(&n); let v = match n.as_str() { "None" => Val::None, "True" => Val::Bool(Flag::T), "False" => Val::Bool(Flag::F), _ => crate::builtins::builtin(k) }; if !v.unbound() { put(self, &n, v) } },
            _ => {}
        }
        let bt = |t: Bt| Val::Class(crate::obj::bt_class(t));
        for (md, n, t) in [("collections", "deque", Bt::Deque), ("collections", "defaultdict", Bt::DefaultDict), ("functools", "partial", Bt::Partial), ("operator", "itemgetter", Bt::ItemGetter), ("operator", "attrgetter", Bt::AttrGetter), ("io", "StringIO", Bt::StringIO), ("io", "BytesIO", Bt::BytesIO), ("_random", "Random", Bt::Rng), ("re", "Pattern", Bt::Pattern), ("re", "Match", Bt::Match)] { if md == name { put(self, n, bt(t)) } }
        Ok(())
    }
    /// Resolve every lazy name (for `from m import *` and `dir`).
    pub fn force_lazy(&mut self, m: u32) -> R<()> {
        let md = &self.st.mods[m as usize];
        if !md.native { return Ok(()) }
        let name = md.name.clone();
        for (n, v) in crate::builtins::module_funcs(&name) { if !n.starts_with('_') { let k = self.sym(n); if self.st.mods[m as usize].get(k).is_none() { self.st.mods[m as usize].set(k, v) } } }
        for l in LAZY.iter().filter(|l| l.0 == name) { for n in l.2 { let k = self.sym(n); self.getattr(&Val::Module(m as u64), k)?; } }
        Ok(())
    }
}

/// Attributes native modules make on first use.
pub fn lazy_attr(vm: &mut Vm, m: u32, n: Sym) -> R<Option<Val>> {
    let md = &vm.st.mods[m as usize];
    if !md.native { return Ok(None) }
    let name = md.name.clone();
    let key = vm.nm(n).to_string();
    if let Some(l) = LAZY.iter().find(|l| l.0 == name && l.2.contains(&key.as_str())) {
        let p = vm.load(l.1)?;
        let v = vm.st.mods[p as usize].get(n).cloned();
        if let Some(v) = &v { vm.st.mods[m as usize].set(n, v.clone()) }
        return Ok(v);
    }
    let v = match (name.as_str(), key.as_str()) {
        ("sys", "modules") => {
            let d = vm.st.sys_modules.get_or_insert_with(|| DictObj::new(Table::default())).clone();
            let mut list: Vec<(String, u32)> = vm.st.modmap.iter().map(|x| (x.0.clone(), *x.1)).collect();
            list.sort_by_key(|x| x.1);
            list.insert(0, ("__main__".into(), 0));
            for (k, v) in list { if d.d.borrow().get_str(&k).is_none() { d.d.borrow_mut().set_str(&k, Val::Module(v as u64)) } }
            return Ok(Some(Val::Dict(d)));
        }
        ("os", "environ") => {
            if let Err(f) = sandbox::check_builtin("os.environ", &[]) { return vm.fault(f, None) }
            let mut t = Table::default();
            if sandbox::policy().is_none_or(|p| p.env) { let mut e: Vec<(String, String)> = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect(); e.sort(); for (k, v) in e { t.set_str(&k, Val::string(v)) } }
            Some(Val::dict(t))
        }
        ("collections", "abc") => Some(Val::Module((vm.load("collections.abc")?) as u64)),
        ("json", "decoder" | "encoder") => Some(Val::Module(m as u64)),
        ("importlib", "util") => None,
        _ => native_func(&name, &key),
    };
    if let Some(v) = &v { vm.st.mods[m as usize].set(n, v.clone()) }
    Ok(v)
}
/// Attributes of native functions.
pub fn func_attr(vm: &mut Vm, name: &str, n: Sym) -> Option<Val> {
    let key = vm.nm(n).to_string();
    match name {
        "tools" if !key.starts_with('_') => Some(Val::Bound(Rc::new(BoundObj { f: native_func("_legacy", "tool")?, me: Val::string(key) }))),
        "chain" if key == "from_iterable" => native_func("itertools", "_chain_from"),
        _ => None,
    }
}
pub fn import_name(vm: &mut Vm, module: &str, name: &str) -> R<Val> { let m = vm.load(module)?; let n = vm.sym(name); vm.getattr(&Val::Module(m as u64), n) }

// ------------------------------------------------------------------------------------------- math

pub fn floor_ceil(vm: &mut Vm, v: &Val, up: bool) -> R<Val> {
    match v { Val::Int(_) | Val::Big(_) => return Ok(v.clone()), Val::Float(f) => return float_to_int(vm, if up { f.get().ceil() } else { f.get().floor() }), Val::Inst(_) => if let Some(r) = vm.call_dunder(v, if up { s::__ceil__ } else { s::__floor__ }, &[])? { return Ok(r) }, _ => {} }
    let f = vm.to_f64(v)?;
    float_to_int(vm, if up { f.ceil() } else { f.floor() })
}
fn f1(vm: &mut Vm, a: &[Val], kw: Kw, name: &str, f: fn(f64) -> f64) -> R<Val> {
    vm.arity(name, a, 1, 1, kw, &[])?;
    let x = vm.to_f64(&a[0])?;
    let r = f(x);
    if r.is_nan() && !x.is_nan() { return vm.value_err("math domain error") }
    if r.is_infinite() && x.is_finite() { return if matches!(name, "log" | "log2" | "log10" | "log1p" | "atanh") { vm.value_err("math domain error") } else { vm.err(s::OverflowError, "math range error") } }
    Ok(Val::float(r))
}
macro_rules! m1 { ($($n:literal => $f:expr),* $(,)?) => { &[$(("math", $n, |vm, a, k| f1(vm, a, k, $n, $f))),*] }; }
const MATH1: &[(&str, &str, F)] = m1! {
    "sqrt" => f64::sqrt, "sin" => f64::sin, "cos" => f64::cos, "tan" => f64::tan, "asin" => f64::asin, "acos" => f64::acos, "atan" => f64::atan, "sinh" => f64::sinh, "cosh" => f64::cosh, "tanh" => f64::tanh,
    "asinh" => f64::asinh, "acosh" => f64::acosh, "atanh" => f64::atanh, "exp" => f64::exp, "exp2" => f64::exp2, "expm1" => f64::exp_m1, "log1p" => f64::ln_1p, "fabs" => f64::abs, "cbrt" => f64::cbrt,
    "degrees" => |x| x * (180.0 / std::f64::consts::PI), "radians" => |x| x * (std::f64::consts::PI / 180.0), "erf" => libm::erf, "erfc" => libm::erfc,
};
fn log(vm: &mut Vm, v: &Val, f: fn(f64) -> f64, two: f64) -> R<f64> {
    if let Some(Num::B(b)) = v.num() {
        // big integers: scale into the float range first
        if b.is_negative() { return vm.value_err("math domain error") }
        let e = b.bit_length() - 60;
        let m = b.shr(e).to_f64().unwrap_or(1.0);
        return Ok(f(m) + e as f64 * two);
    }
    let x = vm.to_f64(v)?;
    if x.is_nan() { return Ok(x) }
    if x <= 0.0 { return vm.value_err("math domain error") }
    Ok(f(x))
}
fn ints(vm: &mut Vm, a: &[Val]) -> R<Vec<BigInt>> { let mut v = vec![]; for x in a { if matches!(x.num(), Some(Num::F(_))) { let t = vm.type_name(x); return vm.type_err(format!("'{t}' object cannot be interpreted as an integer")) } v.push(vm.int_value(x)?) } Ok(v) }
fn floats(vm: &mut Vm, v: &Val) -> R<Vec<f64>> { let xs = vm.collect(v)?; vm.tick(xs.len() as u64 / 2)?; let mut o = Vec::with_capacity(xs.len()); for x in &xs { o.push(vm.to_f64(x)?) } Ok(o) }
fn perm(vm: &mut Vm, a: &[Val], comb: bool) -> R<Val> {
    let v = ints(vm, a)?;
    let (n, mut k) = (v[0].clone(), if v.len() > 1 { v[1].clone() } else { v[0].clone() });
    if n.is_negative() { return vm.value_err("n must be a non-negative integer") }
    if k.is_negative() { return vm.value_err("k must be a non-negative integer") }
    if k.cmp(&n).is_gt() { return Ok(Val::Int(0)) }
    if comb { let o = n.sub(&k); if o.cmp(&k).is_lt() { k = o } }
    let Some(k) = k.to_i64().filter(|k| *k < 1 << 24) else { return vm.err(s::OverflowError, "k is too large") };
    let mut r = BigInt::from_i64(1);
    for i in 0..k {
        let (p, q) = (r.size_bytes() as u64 / 8 + 1, n.size_bytes() as u64 / 8 + 1);
        vm.tick(1 + p / 2 + crate::ops::mul_cost(p, q))?;
        r = r.mul(&n.sub(&BigInt::from_i64(i)));
        if comb { r = r.divmod_floor(&BigInt::from_i64(i + 1)).map_or(r, |x| x.0) }
    }
    Ok(Val::big(r))
}
fn factorial(vm: &mut Vm, n: i64) -> R<Val> {
    if n < 0 { return vm.value_err("factorial() not defined for negative values") }
    if n > 1 << 20 { return vm.err(s::OverflowError, "factorial() argument is too large for the sandbox") }
    // a balanced product keeps the operands of each multiplication alike
    fn go(vm: &mut Vm, a: i64, b: i64) -> R<BigInt> {
        if a > b { return Ok(BigInt::from_i64(1)) }
        if b - a < 8 { let mut r = BigInt::from_i64(a); for i in a + 1..=b { r = r.mul(&BigInt::from_i64(i)) } return Ok(r) }
        let m = (a + b) / 2;
        let (x, y) = (go(vm, a, m)?, go(vm, m + 1, b)?);
        vm.tick(4 + (x.size_bytes() as u64 / 8) * (y.size_bytes() as u64 / 8) / 16)?;
        Ok(x.mul(&y))
    }
    Ok(Val::big(go(vm, 1, n)?))
}
/// Exact float sum (Shewchuk partials, rounded half to even).
fn fsum(vm: &mut Vm, xs: &[f64]) -> R<f64> {
    let mut p: Vec<f64> = vec![];
    let (mut special, mut inf) = (0.0f64, false);
    for &x0 in xs {
        if !x0.is_finite() { special += x0; inf = true; continue }
        let mut x = x0;
        let mut i = 0;
        for j in 0..p.len() {
            let mut y = p[j];
            if x.abs() < y.abs() { std::mem::swap(&mut x, &mut y) }
            let hi = x + y;
            let lo = y - (hi - x);
            if lo != 0.0 { p[i] = lo; i += 1 }
            x = hi;
        }
        p.truncate(i);
        if x.is_infinite() { return vm.err(s::OverflowError, "intermediate overflow in fsum") }
        p.push(x);
    }
    if inf { if special.is_nan() && !xs.iter().any(|x| x.is_nan()) { return vm.value_err("-inf + inf in fsum") } return Ok(special) }
    let Some(mut hi) = p.pop() else { return Ok(0.0) };
    let mut lo = 0.0;
    while let Some(y) = p.pop() { let x = hi; hi = x + y; lo = y - (hi - x); if lo != 0.0 { break } }
    if let Some(l) = p.last() { if (lo < 0.0 && *l < 0.0) || (lo > 0.0 && *l > 0.0) { let y = lo * 2.0; let x = hi + y; if y == x - hi { hi = x } } }
    Ok(hi)
}
fn hypot(xs: &[f64]) -> f64 {
    if xs.iter().any(|x| x.is_infinite()) { return f64::INFINITY }
    if let [a, b] = xs { return a.hypot(*b) }
    let m = xs.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    if m == 0.0 || m.is_nan() || xs.iter().any(|x| x.is_nan()) { return if xs.iter().any(|x| x.is_nan()) { f64::NAN } else { m } }
    let (mut sum, mut c) = (0.0, 0.0);
    for x in xs { let r = x / m; let y = r * r - c; let t: f64 = sum + y; c = (t - sum) - y; sum = t }
    m * sum.sqrt()
}
pub fn float_hex(f: f64) -> String {
    if f.is_nan() { return "nan".into() }
    if f.is_infinite() { return if f > 0.0 { "inf" } else { "-inf" }.into() }
    let sg = if f.is_sign_negative() { "-" } else { "" };
    let b = f.to_bits();
    let (e, m) = ((b >> 52 & 0x7ff) as i64, b & ((1 << 52) - 1));
    if e == 0 && m == 0 { return format!("{sg}0x0.0p+0") }
    let (lead, e) = if e == 0 { (0, -1022) } else { (1, e - 1023) };
    format!("{sg}0x{lead}.{m:013x}p{e:+}")
}
pub fn float_fromhex(t: &str) -> Option<f64> {
    let t = t.trim().to_ascii_lowercase();
    let (neg, t) = match t.strip_prefix('-') { Some(r) => (true, r), None => (false, t.strip_prefix('+').unwrap_or(&t)) };
    let v = match t {
        "inf" | "infinity" => f64::INFINITY, "nan" => f64::NAN,
        _ => {
            let t = t.strip_prefix("0x").unwrap_or(t);
            let (m, e) = match t.split_once('p') { Some((m, e)) => (m, e.parse::<i64>().ok()?), None => (t, 0) };
            let (a, b) = m.split_once('.').unwrap_or((m, ""));
            if a.is_empty() && b.is_empty() { return None }
            // more digits than any double needs: only their count matters
            if a.trim_start_matches('0').len() > 300 || b.len() > 5000 { return None }
            let mut n = BigInt::from_i64(0);
            for c in a.trim_start_matches('0').chars().chain(b.chars()) { n = n.shl(4).add(&BigInt::from_i64(c.to_digit(16)? as i64)) }
            let e = e.clamp(-20000, 20000) - 4 * b.len() as i64;
            if n.is_zero() { 0.0 } else if e >= 0 { if e > 2000 { return None } n.shl(e as u64).to_f64()? } else { n.true_div(&BigInt::from_i64(1).shl((-e) as u64))? }
        }
    };
    if v.is_infinite() && !t.starts_with("inf") { return None }
    Some(if neg { -v } else { v })
}
fn is_close(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let (a, kw) = vm.lead("isclose", a, kw, &[s::a, s::b])?;
    let (a, kw) = (&a[..], &kw[..]);
    vm.arity("isclose", a, 2, 2, kw, &[s::rel_tol, s::abs_tol])?;
    let (x, y) = (vm.to_f64(&a[0])?, vm.to_f64(&a[1])?);
    let rel = match kw_get(kw, s::rel_tol) { Some(v) => vm.to_f64(v)?, None => 1e-9 };
    let abs = match kw_get(kw, s::abs_tol) { Some(v) => vm.to_f64(v)?, None => 0.0 };
    if rel < 0.0 || abs < 0.0 { return vm.value_err("tolerances must be non-negative") }
    if x == y { return Ok(Val::Bool(Flag::T)) }
    if x.is_infinite() || y.is_infinite() { return Ok(Val::Bool(Flag::F)) }
    let d = (y - x).abs();
    Ok(Val::bool(d <= (rel * y).abs() || d <= (rel * x).abs() || d <= abs))
}
fn ldexp(m: f64, e: i64) -> f64 {
    let mut e = e.clamp(-5000, 5000) as i32;
    let mut x = m;
    while e > 1000 { x *= 2f64.powi(1000); e -= 1000 }
    // go down in one rounding step where possible
    while e < -1000 { x *= 2f64.powi(-900); e += 900 }
    x * 2f64.powi(e)
}
fn frexp(x: f64) -> (f64, i64) {
    if x == 0.0 || !x.is_finite() { return (x, 0) }
    let (x, k) = if x.abs() < f64::MIN_POSITIVE { (x * 2f64.powi(54), -54) } else { (x, 0) };
    let b = x.to_bits();
    let e = (b >> 52 & 0x7ff) as i64 - 1022;
    (f64::from_bits(b & !(0x7ff << 52) | 1022 << 52), e + k)
}
fn next_after(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() { return f64::NAN }
    if x == y { return y }
    if x == 0.0 { return if y > 0.0 { f64::from_bits(1) } else { -f64::from_bits(1) } }
    let b = x.to_bits();
    f64::from_bits(if (y > x) == (x > 0.0) { b + 1 } else { b - 1 })
}
fn two(vm: &mut Vm, a: &[Val], kw: Kw, name: &str) -> R<(f64, f64)> { vm.arity(name, a, 2, 2, kw, &[])?; Ok((vm.to_f64(&a[0])?, vm.to_f64(&a[1])?)) }

// --------------------------------------------------------------------------------------- hashing

const HASHES: &[&str] = &["md5", "sha1", "sha224", "sha256", "sha384", "sha512", "sha3_224", "sha3_256", "sha3_384", "sha3_512", "blake2b"];
pub fn digest_size(alg: &str) -> usize { match alg { "md5" => 16, "sha1" => 20, "sha224" | "sha3_224" => 28, "sha256" | "sha3_256" => 32, "sha384" | "sha3_384" => 48, a => a.split(':').nth(1).and_then(|n| n.parse().ok()).unwrap_or(64) } }
pub fn block_size(alg: &str) -> usize { match alg { "sha384" | "sha512" => 128, "sha3_224" => 144, "sha3_256" => 136, "sha3_384" => 104, "sha3_512" => 72, a if a.starts_with("blake2b") => 128, _ => 64 } }
/// `pbkdf2_hmac(hash_name, password, salt, iterations, dklen=None)` (RFC 8018).
fn pbkdf2(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let (a, _) = vm.lead("pbkdf2_hmac", a, kw, &[s::hash_name, s::password, s::salt, s::iterations, s::dklen])?;
    if !(4..=5).contains(&a.len()) { return vm.type_err("pbkdf2_hmac() takes from 4 to 5 arguments") }
    let alg = vm.want_str(&a[0], "hash_name")?.s.to_lowercase();
    if !HASHES.contains(&alg.as_str()) || alg == "blake2b" { return vm.value_err("unsupported hash type") }
    let (Some(key), Some(salt)) = (vm.bytes_of(&a[1]), vm.bytes_of(&a[2])) else { return vm.type_err("a bytes-like object is required") };
    let rounds = vm.index(&a[3])?;
    if rounds < 1 { return vm.value_err("iteration value must be greater than 0.") }
    let len = match a.get(4) { Some(v) if !v.is_none() => vm.index(v)?, _ => digest_size(&alg) as i64 };
    if len < 1 { return vm.value_err("key length must be greater than 0.") }
    let len = crate::val::us(len);
    vm.room(len)?;
    let block = block_size(&alg);
    let mut key = if key.len() > block { digest::digest(&alg, &key) } else { key };
    key.resize(block, 0);
    let inner: Vec<u8> = key.iter().map(|b| b ^ 0x36).collect();
    let outer: Vec<u8> = key.iter().map(|b| b ^ 0x5c).collect();
    vm.tick((salt.len() + inner.len()) as u64 / 8)?;
    let mac = |m: &[u8]| { let mut x = inner.clone(); x.extend_from_slice(m); let h = digest::digest(&alg, &x); let mut y = outer.clone(); y.extend(h); digest::digest(&alg, &y) };
    let mut out = vec![];
    let mut index = 1u32;
    while out.len() < len {
        vm.tick((salt.len() + 256) as u64 / 8)?;
        let mut first = salt.clone();
        first.extend(index.to_be_bytes());
        let mut u = mac(&first);
        let mut t = u.clone();
        for _ in 1..rounds { vm.tick(4)?; u = mac(&u); for (x, y) in t.iter_mut().zip(&u) { *x ^= y } }
        out.extend(t);
        index = index.wrapping_add(1);
    }
    out.truncate(len);
    Ok(Val::bytes(out))
}
/// `blake2b(data=b'', *, digest_size=64, key=b'')`.
fn blake2b(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let size = match kw_get(kw, s::digest_size) { Some(v) => vm.index(v)?, None => 64 };
    if !(1..=64).contains(&size) { return vm.value_err("digest_size for blake2b must be between 1 and 64 bytes, here it is out of range") }
    let key = match kw_get(kw, s::key) { Some(v) => match vm.bytes_of(v) { Some(k) => k, None => return vm.type_err("a bytes-like object is required") }, None => vec![] };
    if key.len() > 64 { return vm.value_err("maximum key length is 64 bytes") }
    let mut data = vec![];
    if !key.is_empty() { data = key.clone(); data.resize(128, 0) }
    if let Some(v) = a.first() { match vm.bytes_of(v) { Some(b) => data.extend(b), None => return vm.type_err("Strings must be encoded before hashing") } }
    Ok(Val::other(Other::Hash { alg: format!("blake2b:{size}:{}", key.len()), data: RefCell::new(data) }))
}
pub fn digest(alg: &str, d: &[u8], _len: Option<i64>) -> Vec<u8> { digest::digest(alg, d) }
fn new_hash(vm: &mut Vm, alg: &str, a: &[Val]) -> R<Val> {
    let b = match a.first() { Some(v) => match vm.bytes_of(v) { Some(b) => b, None => return vm.type_err("Strings must be encoded before hashing") }, None => vec![] };
    Ok(Val::other(Other::Hash { alg: alg.into(), data: RefCell::new(b) }))
}
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
fn b64_encode(b: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { o.push(if i <= c.len() { B64[(n >> (18 - 6 * i) & 63) as usize] } else { b'=' }) }
    }
    o
}
fn b64_decode(vm: &mut Vm, b: &[u8]) -> R<Vec<u8>> {
    let (mut o, mut n, mut k, mut pads, mut chars) = (Vec::with_capacity(b.len() * 3 / 4), 0u32, 0, 0, 0);
    for c in b {
        if *c == b'=' { pads += 1; if k >= 2 && k + pads >= 4 { break } continue }
        let Some(v) = B64.iter().position(|x| x == c) else { continue };
        pads = 0;
        chars += 1;
        n = n << 6 | v as u32;
        k += 1;
        if k == 4 { o.extend([(n >> 16) as u8, (n >> 8) as u8, n as u8]); n = 0; k = 0 }
    }
    let bad = |vm: &mut Vm, m: String| { let c = import_name(vm, "binascii", "Error")?; let e = vm.call(&c, &[Val::string(m)], NO_KW)?; Err(Box::new(Er::Exc(e))) };
    match k { 0 => {} 1 => return bad(vm, format!("Invalid base64-encoded string: number of data characters ({chars}) cannot be 1 more than a multiple of 4")), _ if k + pads < 4 => return bad(vm, "Incorrect padding".into()), 2 => o.push((n >> 4) as u8), _ => o.extend([(n >> 10) as u8, (n >> 2) as u8]) }
    Ok(o)
}
fn hexlify(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let kws = [vm.sym("sep"), vm.sym("bytes_per_sep")];
    vm.arity("hexlify", a, 1, 3, kw, &kws)?;
    let b = raw(vm, a.first())?;
    let mut opt: Vec<Val> = a.iter().skip(1).cloned().collect();
    for (k, v) in kw { if vm.nm(*k) == "sep" { opt.insert(0, v.clone()) } else if vm.nm(*k) == "bytes_per_sep" { if opt.is_empty() { opt.push(Val::None) } opt.push(v.clone()) } }
    Ok(Val::bytes(crate::types::hex_text(vm, &b, &opt)?.into_bytes()))
}
fn unhexlify(vm: &mut Vm, a: &[Val]) -> R<Val> {
    let b = raw_or_ascii(vm, a.first())?;
    vm.tick(b.len() as u64 / 4)?;
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let pairs: Option<Vec<u8>> = b.chunks_exact(2).map(|p| Some(digit(p[0])? << 4 | digit(p[1])?)).collect();
    let why = if b.len() % 2 == 1 { "Odd-length string" } else if let Some(o) = pairs { return Ok(Val::bytes(o)) } else { "Non-hexadecimal digit found" };
    let c = import_name(vm, "binascii", "Error")?;
    let e = vm.call(&c, &[Val::str(why)], NO_KW)?;
    Err(Box::new(Er::Exc(e)))
}
fn raw(vm: &mut Vm, v: Option<&Val>) -> R<Vec<u8>> {
    let v = v.cloned().unwrap_or(Val::None);
    if let Some(b) = vm.bytes_of(&v) { vm.room(b.len() * 2)?; vm.tick(b.len() as u64 / 16)?; return Ok(b) }
    let t = vm.type_name(&v);
    vm.type_err(format!("a bytes-like object is required, not '{t}'"))
}
fn raw_or_ascii(vm: &mut Vm, v: Option<&Val>) -> R<Vec<u8>> { if let Some(t) = v.and_then(|v| v.as_str()) { vm.room(t.s.len() * 2)?; vm.tick(t.s.len() as u64 / 16)?; return Ok(t.s.as_bytes().to_vec()) } raw(vm, v) }

// -------------------------------------------------------------------------------------- operators

fn op2(vm: &mut Vm, a: &[Val], kw: Kw, op: BinOp, inplace: bool) -> R<Val> { vm.arity(op_text(op), a, 2, 2, kw, &[])?; vm.binop(op, &a[0], &a[1], inplace) }
fn cmp2(vm: &mut Vm, a: &[Val], kw: Kw, op: CmpOp) -> R<Val> { vm.arity("compare", a, 2, 2, kw, &[])?; vm.compare(op, &a[0], &a[1]) }
macro_rules! ops { ($($n:literal $m:literal $i:literal $o:ident),* $(,)?) => { &[$(("operator", $n, |vm, a, k| op2(vm, a, k, BinOp::$o, false)), ("operator", $m, |vm, a, k| op2(vm, a, k, BinOp::$o, false)), ("operator", $i, |vm, a, k| op2(vm, a, k, BinOp::$o, true))),*] }; }
const OPS: &[(&str, &str, F)] = ops! {
    "add" "__add__" "iadd" Add, "sub" "__sub__" "isub" Sub, "mul" "__mul__" "imul" Mul, "truediv" "__truediv__" "itruediv" Div, "floordiv" "__floordiv__" "ifloordiv" FloorDiv, "mod" "__mod__" "imod" Mod, "pow" "__pow__" "ipow" Pow,
    "matmul" "__matmul__" "imatmul" MatMul, "and_" "__and__" "iand" And, "or_" "__or__" "ior" Or, "xor" "__xor__" "ixor" Xor, "lshift" "__lshift__" "ilshift" Shl, "rshift" "__rshift__" "irshift" Shr,
};

// ------------------------------------------------------------------------------------------ heaps

fn heap(vm: &mut Vm, v: &Val) -> R<Rc<ListObj>> { match v.base() { Val::List(l) => Ok(l.clone()), _ => { let t = vm.type_name(v); vm.type_err(format!("heap argument must be a list, not {t}")) } } }
/// Move the item at `p` towards the root of the heap that starts at `start`.
fn sift_down(vm: &mut Vm, h: &mut [Val], start: usize, mut p: usize) -> R<()> { while p > start { let q = (p - 1) / 2; if !vm.lt(&h[p], &h[q])? { break } h.swap(p, q); p = q } Ok(()) }
fn sift_up(vm: &mut Vm, h: &mut [Val], start: usize) -> R<()> {
    let (n, mut p) = (h.len(), start);
    vm.tick(1)?;
    loop { let mut c = 2 * p + 1; if c >= n { break } if c + 1 < n && !vm.lt(&h[c], &h[c + 1])? { c += 1 } h.swap(p, c); p = c }
    sift_down(vm, h, start, p)
}
fn with_heap<T>(vm: &mut Vm, l: &Rc<ListObj>, f: impl FnOnce(&mut Vm, &mut Vec<Val>) -> R<T>) -> R<T> {
    // comparisons may run user code, so the list is not borrowed meanwhile
    let mut h = std::mem::take(&mut *l.v.borrow_mut());
    let r = f(vm, &mut h);
    *l.v.borrow_mut() = h;
    r
}
fn heap_pop(vm: &mut Vm, l: &Rc<ListObj>) -> R<Val> {
    if l.v.borrow().is_empty() { return vm.err(s::IndexError, "index out of range") }
    with_heap(vm, l, |vm, h| { let last = h.pop().unwrap_or_default(); if h.is_empty() { return Ok(last) } let top = std::mem::replace(&mut h[0], last); sift_up(vm, h, 0)?; Ok(top) })
}
fn bisect(vm: &mut Vm, a: &[Val], kw: Kw, right: bool, insert: bool) -> R<Val> {
    let (a, kw) = vm.lead("bisect", a, kw, &[s::a, s::x, s::lo, s::hi])?;
    let (a, kw) = (&a[..], &kw[..]);
    vm.arity("bisect", a, 2, 5, kw, &[s::lo, s::hi, s::key])?;
    let n = vm.len(&a[0])? as i64;
    let mut lo = match a.get(2).or_else(|| kw_get(kw, s::lo)) { Some(v) => vm.index(v)?, None => 0 };
    if lo < 0 { return vm.value_err("lo must be non-negative") }
    let mut hi = match a.get(3).or_else(|| kw_get(kw, s::hi)) { Some(v) if !v.is_none() => vm.index(v)?, _ => n };
    let key = kw_get(kw, s::key).filter(|k| !k.is_none()).cloned();
    let x = match (&key, insert) { (Some(k), true) => vm.call1(k, &a[1])?, _ => a[1].clone() };
    while lo < hi {
        let m = (lo + hi) / 2;
        vm.tick(1)?;
        let mut v = vm.getitem(&a[0], &Val::Int(m))?;
        if let Some(k) = &key { v = vm.call1(k, &v)? }
        if right { if vm.lt(&x, &v)? { hi = m } else { lo = m + 1 } } else if vm.lt(&v, &x)? { lo = m + 1 } else { hi = m }
    }
    if insert { vm.method(&a[0], s::insert, &[Val::Int(lo), a[1].clone()])?; return Ok(Val::None) }
    Ok(Val::Int(lo))
}

// ------------------------------------------------------------------------------------------- copy

fn copy(vm: &mut Vm, v: &Val) -> R<Val> {
    Ok(match v {
        Val::List(l) => { let x = l.v.borrow().clone(); vm.room(x.len() * 16)?; Val::list(x) }
        Val::Dict(_) | Val::Set(_) => return vm.call_native_method(v, s::copy, &[], NO_KW),
        Val::Other(o) if matches!(o.o, Other::Deque(..) | Other::ByteArray(_) | Other::Hash { .. }) => return vm.call_native_method(v, s::copy, &[], NO_KW),
        Val::Other(o) if matches!(o.o, Other::Nd(_)) => return vm.method(v, s::copy, &[]),
        Val::Inst(i) => {
            if let Some(r) = vm.call_dunder(v, s::__copy__, &[])? { return Ok(r) }
            if says_how(vm, i) { return by_state(vm, v, Val::None) }
            let load = match &i.load { Load::None => Load::None, Load::Val(b) => Load::Val(copy(vm, b)?), Load::Exc(d) => { let d = d.borrow(); Load::Exc(RefCell::new(ExcData { args: d.args.clone(), cause: d.cause.clone(), context: d.context.clone(), suppress: d.suppress, tb: vec![] })) } };
            let o = InstObj::new(i.cls(), load);
            for (k, x) in own_attrs(vm, i) { vm.set_own(&o, k, x) }
            Val::Inst(o)
        }
        v => v.clone(),
    })
}
/// A program class that controls its own copy.
fn says_how(vm: &mut Vm, i: &Rc<InstObj>) -> bool {
    let c = i.cls();
    [s::__getstate__, s::__setstate__, s::__reduce__, s::__reduce_ex__].into_iter().any(|n| matches!(vm.class_get(&c, n), Some(Val::Func(_))))
}
fn by_state(vm: &mut Vm, v: &Val, memo: Val) -> R<Val> {
    let p = vm.load("_copy_py")?;
    let k = vm.sym("_by_state");
    let Some(f) = vm.st.mods[p as usize].get(k).cloned() else { return Ok(v.clone()) };
    vm.nested(|vm| vm.call(&f, &[v.clone(), memo], NO_KW))
}
pub fn own_attrs(vm: &mut Vm, i: &Rc<InstObj>) -> Vec<(Sym, Val)> {
    let d = match &*i.attrs.borrow() { Attrs::Vec(v) => return v.clone(), Attrs::Dict(d) => d.clone() };
    let es: Vec<(Val, Val)> = d.d.borrow().iter().map(|e| (e.k.clone(), e.v.clone())).collect();
    es.into_iter().filter_map(|(k, v)| k.as_str().map(|t| (vm.st.names.sym(&t.s), v.clone()))).collect()
}
fn deepcopy(vm: &mut Vm, v: &Val, memo: &Val) -> R<Val> {
    vm.tick(1)?;
    if !v.nests() || matches!(v, Val::Func(_) | Val::Class(_)) { return Ok(v.clone()) }
    let Val::Dict(md) = memo else { return Ok(v.clone()) };
    let key = Val::Int(vm.id_of(v));
    if let Some(x) = vm.dict_get(md, &key)? { return Ok(x) }
    vm.tick(4)?;
    // the memo keeps the originals alive too: ids stay unique while the copy runs
    let done = |vm: &mut Vm, x: Val| -> R<Val> { vm.dict_set(md, key.clone(), x.clone())?; let l = vm.dict_get(md, &Val::Int(0))?; match l { Some(Val::List(l)) => l.v.borrow_mut().push(v.clone()), _ => vm.dict_set(md, Val::Int(0), Val::list(vec![v.clone()]))? } Ok(x) };
    vm.nested(|vm| Ok(match v {
        Val::List(l) => { let o = ListObj::new(vec![]); done(vm, Val::List(o.clone()))?; let xs = l.v.borrow().clone(); for x in &xs { let y = deepcopy(vm, x, memo)?; o.note(&y); o.v.borrow_mut().push(y) } Val::List(o) }
        Val::Tuple(t) => {
            let mut o = Vec::with_capacity(t.len());
            for x in t.iter() { o.push(deepcopy(vm, x, memo)?) }
            if let Some(x) = vm.dict_get(md, &key)? { return Ok(x) }
            if o.iter().zip(t.iter()).all(|(a, b)| a.is(b)) { return Ok(v.clone()) }
            done(vm, Val::tuple(o))?
        }
        Val::Dict(d) => {
            let o = if d.isdefault { DictObj::with_factory(Table::default(), d.factory.borrow().clone()) } else { DictObj::new(Table::default()) };
            done(vm, Val::Dict(o.clone()))?;
            let es: Vec<(Val, Val)> = d.d.borrow().iter().map(|e| (e.k.clone(), e.v.clone())).collect();
            for (k, x) in es { let (k, x) = (deepcopy(vm, &k, memo)?, deepcopy(vm, &x, memo)?); vm.dict_set(&o, k, x)? }
            Val::Dict(o)
        }
        Val::Set(x) => { let o = SetObj::new(SetTable::default(), x.frozen); let es: Vec<Val> = x.t.borrow().iter().map(|e| e.1.clone()).collect(); for e in es { let e = deepcopy(vm, &e, memo)?; vm.set_add(&o, e)?; } done(vm, Val::Set(o))? }
        Val::Inst(i) => {
            if let Some(r) = vm.call_dunder(v, s::__deepcopy__, &[memo.clone()])? { return done(vm, r) }
            if says_how(vm, i) { let r = by_state(vm, v, memo.clone())?; return done(vm, r) }
            let load = match &i.load { Load::None => Load::None, Load::Val(b) => Load::Val(deepcopy(vm, b, memo)?), Load::Exc(d) => { let a = Val::tuple(d.borrow().args.clone()); let a = deepcopy(vm, &a, memo)?; let args = vm.collect(&a)?; Load::Exc(RefCell::new(ExcData { args, ..Default::default() })) } };
            let o = InstObj::new(i.cls(), load);
            done(vm, Val::Inst(o.clone()))?;
            for (k, x) in own_attrs(vm, i) { let y = deepcopy(vm, &x, memo)?; vm.set_own(&o, k, y) }
            Val::Inst(o)
        }
        Val::Other(o) => match &o.o {
            Other::Deque(d, max) => { let n = OtherObj::new(Other::Deque(Default::default(), *max)); done(vm, Val::Other(n.clone()))?; let xs: Vec<Val> = d.borrow().iter().cloned().collect(); for x in xs { let y = deepcopy(vm, &x, memo)?; crate::types::deque_push(&n, y, false) } Val::Other(n) }
            Other::ByteArray(_) | Other::Hash { .. } | Other::Nd(_) => { let c = copy(vm, v)?; done(vm, c)? }
            Other::Partial { f, args, kw, .. } => { let args = deepcopy(vm, &Val::tuple(args.clone()), memo)?; let args = vm.collect(&args)?; done(vm, Val::other(Other::Partial { f: f.clone(), args, kw: kw.clone(), attrs: RefCell::default() }))? }
            _ => v.clone(),
        },
        Val::Bound(b) => { let me = deepcopy(vm, &b.me, memo)?; done(vm, Val::Bound(Rc::new(BoundObj { f: b.f.clone(), me })))? }
        Val::Gen(_) | Val::Iter(_) if matches!(v, Val::Gen(_)) => { let t = vm.type_name(v); return vm.type_err(format!("cannot pickle '{t}' object")) }
        v => v.clone(),
    }))
}

// ------------------------------------------------------------------------------------------ files

fn path_of(vm: &mut Vm, v: &Val) -> R<String> {
    if let Some(t) = v.as_str() { return Ok(t.s.clone()) }
    if let Some(r) = vm.call_dunder(v, s::__fspath__, &[])? { return path_of(vm, &r) }
    if let Some(b) = vm.bytes_of(v) { return Ok(String::from_utf8_lossy(&b).into_owned()) }
    let t = vm.type_name(v);
    vm.type_err(format!("expected str, bytes or os.PathLike object, not {t}"))
}
/// The directory that holds the virtual files, as `os.getcwd()` shows it.
pub const ROOT: &str = "/work";
/// Where `path` is: relative to the virtual files when it is in `ROOT` (also as an absolute path,
/// or after `os.chdir`), else as it is. A program with the real file system keeps its own paths.
fn local(vm: &mut Vm, path: &str) -> String {
    if path.is_empty() || vm.host.virtual_files().is_none() || sandbox::policy().is_none_or(|p| p.filesystem) { return path.to_string() }
    let relative = !path.starts_with('/');
    if relative && vm.st.cwd == ROOT { return sandbox::normalize_path(path) }
    let full = sandbox::normalize_path(&if relative { format!("{}/{path}", vm.st.cwd) } else { path.to_string() });
    match full.strip_prefix(ROOT) { Some("") => String::new(), Some(r) if r.starts_with('/') => r[1..].to_string(), _ => full }
}
/// `os.chdir`: only inside the virtual files.
fn chdir(vm: &mut Vm, a: &[Val]) -> R<Val> {
    need(vm, a, 1, "chdir")?;
    let path = path_of(vm, &a[0])?;
    if vm.host.virtual_files().is_none() || sandbox::policy().is_none_or(|p| p.filesystem) { return Err(vm.os_error(s::PermissionError, 1, "Operation not permitted", &path)) }
    let (file, dir, _) = stat(vm, "os.chdir", &path)?;
    if file { return Err(vm.os_error(s::NotADirectoryError, 20, "Not a directory", &path)) }
    if !dir { return Err(vm.os_error(s::FileNotFoundError, 2, "No such file or directory", &path)) }
    let p = local(vm, &path);
    vm.st.cwd = if p.is_empty() { ROOT.into() } else { format!("{ROOT}/{p}") };
    Ok(Val::None)
}
/// A relative path (see `local`) of a sandbox that has virtual files only.
fn in_workspace(vm: &mut Vm, path: &str) -> bool {
    let p = sandbox::normalize_path(path);
    vm.host.virtual_files().is_some() && sandbox::policy().is_some_and(|x| !x.filesystem) && !p.starts_with('/') && !p.starts_with("..") && path.as_bytes().get(1) != Some(&b':')
}
pub fn open(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let (a, kw) = vm.lead("open", a, kw, &[s::file, s::mode, s::buffering, s::encoding, s::errors, s::newline, s::closefd, s::opener])?;
    let (a, kw) = (&a[..], &kw[..]);
    vm.arity("open", a, 1, 8, kw, &[s::mode, s::encoding, s::errors, s::newline, s::buffering, s::closefd, s::file, s::opener])?;
    let path = path_of(vm, &a[0])?;
    let mode = match a.get(1).or_else(|| kw_get(kw, s::mode)) { Some(m) => vm.want_str(m, "open() argument 'mode'")?.s.clone(), None => "r".into() };
    let kinds = mode.chars().filter(|c| "rwax".contains(*c)).count();
    if kinds != 1 || mode.chars().any(|c| !"rwaxbt+".contains(c)) { return if mode.chars().any(|c| !"rwaxbt+".contains(c)) { vm.value_err(format!("invalid mode: '{mode}'")) } else { vm.value_err("must have exactly one of create/read/write/append mode") } }
    let has = |c: char| mode.contains(c);
    let binary = has('b');
    if binary && has('t') { return vm.value_err("can't have text and binary mode at once") }
    if binary && (kw_get(kw, s::encoding).is_some_and(|v| !v.is_none())) { return vm.value_err("binary mode doesn't take an encoding argument") }
    settle_files(vm)?;
    let at = local(vm, &path);
    let exists = |vm: &mut Vm| vm.host.virtual_files().is_some_and(|f| f.iter().any(|x| *x == sandbox::normalize_path(&at)));
    if has('x') && exists(vm) { return Err(vm.os_error(s::FileExistsError, 17, "File exists", &path)) }
    if !path.is_empty() && !exists(vm) && in_workspace(vm, &at) {
        let q = sandbox::normalize_path(&at);
        let dir = format!("{q}/");
        if matches!(q.as_str(), "" | ".") || vm.st.dirs.contains(&q) || vm.host.virtual_files().is_some_and(|f| f.iter().any(|x| x.starts_with(&dir))) { return Err(vm.os_error(s::IsADirectoryError, 21, "Is a directory", &path)) }
    }
    if (has('r') || path.is_empty()) && !exists(vm) && in_workspace(vm, &at) { return Err(vm.os_error(s::FileNotFoundError, 2, "No such file or directory", &path)) }
    let data = if has('w') || has('x') { vec![] } else {
        let present = !has('a') || exists(vm) || sandbox::policy().is_none_or(|p| p.filesystem);
        if !present { vec![] } else { match vm.host.read_bytes(&at) { Ok(b) => b, Err(f) if has('a') && !sandbox::is_limit_code(f.code) => { if f.code == "R222" { return vm.fault(f, Some(&path)) } vec![] } Err(f) => return vm.fault(f, Some(&path)) } }
    };
    vm.room(data.len())?;
    let mut data = data;
    let encoding = match a.get(3).or_else(|| kw_get(kw, s::encoding)).filter(|v| !v.is_none()) {
        Some(v) => {
            let enc = vm.want_str(v, "open() argument 'encoding'")?.s.clone();
            let errs = match a.get(4).or_else(|| kw_get(kw, s::errors)).filter(|v| !v.is_none()) { Some(v) => vm.want_str(v, "open() argument 'errors'")?.s.clone(), None => "strict".into() };
            let same = matches!(enc.to_ascii_lowercase().replace('_', "-").as_str(), "utf-8" | "utf8" | "locale");
            if !same {
                // an unknown name fails here, also for an empty file
                let text = crate::types::decode(vm, &data, &enc, &errs)?;
                data = text.as_str().map(|t| t.s.clone().into_bytes()).unwrap_or_default();
            }
            (!same).then(|| Rc::new((enc, errs)))
        }
        None => None,
    };
    let writable = !has('r') || has('+');
    let nl = a.get(5).or_else(|| kw_get(kw, s::newline)).filter(|v| !v.is_none()).cloned();
    let any_newline = match nl { Some(v) => { let t = vm.want_str(&v, "open() argument 'newline'")?.s.clone(); if !matches!(&*t, "" | "\n" | "\r" | "\r\n") { let r = repr_str(&t); return vm.value_err(format!("illegal newline value: {r}")) } t.is_empty() } None => false };
    let translate = !binary && !writable && !any_newline && data.contains(&b'\r');
    let data = if translate { String::from_utf8(data).map_or_else(|e| e.into_bytes(), |t| t.replace("\r\n", "\n").replace('\r', "\n").into_bytes()) } else { data };
    let pos = if has('a') { data.len() } else { 0 };
    let (readable, append, dirty) = (has('r') || has('+'), has('a'), writable && !has('r'));
    let f = FileObj { path, at, mode, binary, data, pos, writable, readable, append, closed: false, dirty, any_newline, encoding };
    let o = OtherObj::new(Other::File(RefCell::new(f)));
    if writable { flush_file(vm, &o)?; vm.st.files.push(o.clone()) }
    Ok(Val::Other(o))
}
fn flush_file(vm: &mut Vm, o: &Rc<OtherObj>) -> R<()> {
    let Other::File(f) = &o.o else { return Ok(()) };
    if !std::mem::take(&mut f.borrow_mut().dirty) { return Ok(()) }
    vm.st.writes += 1;
    let (path, mut data, encoding) = { let f = f.borrow(); (f.at.clone(), f.data.clone(), f.encoding.clone()) };
    vm.tick(data.len() as u64 / 64)?;
    if let Some(e) = encoding {
        let text = Val::string(String::from_utf8_lossy(&data).into_owned());
        let r = vm.call_native_method(&text, s::encode, &[Val::str(&e.0), Val::str(&e.1)], NO_KW)?;
        data = vm.bytes_of(&r).unwrap_or_default();
    }
    match vm.host.write_bytes(&path, &data) { Ok(()) => Ok(()), Err(e) => vm.fault(e, Some(&path)) }
}
/// Write the files nothing refers to any more: `open(p, 'w').write(x)` is on disk after its statement.
fn settle_files(vm: &mut Vm) -> R<()> {
    let mut i = 0;
    while i < vm.st.files.len() {
        if Rc::strong_count(&vm.st.files[i]) > 1 { i += 1; continue }
        let o = vm.st.files.remove(i);
        flush_file(vm, &o)?;
    }
    Ok(())
}
/// Write every open file at the end of a run.
pub fn close_files(vm: &mut Vm) -> R<()> {
    // the end of a program that runs once
    if vm.st.turn == 0 { at_exit(vm)? }
    for o in std::mem::take(&mut vm.st.files) { flush_file(vm, &o)? }
    Ok(())
}
/// `atexit` handlers, then the finalizers of everything the module's globals still hold.
pub fn at_exit(vm: &mut Vm) -> R<()> {
    if let Some(&m) = vm.st.modmap.get("atexit") {
        let n = vm.st.names.sym("_run_exitfuncs");
        if let Ok(f) = vm.getattr(&Val::Module(m as u64), n) { vm.call(&f, &[], NO_KW)?; }
    }
    if !vm.st.fin { return Ok(()) }
    vm.finalize()?;
    // by level: what the globals name first, then what that holds
    let md = &vm.st.mods[0];
    let mut level: Vec<Val> = md.names.iter().zip(&md.g).filter(|(n, v)| !v.unbound() && !vm.st.names.name(**n).starts_with("__")).map(|x| x.1.clone()).collect();
    let mut seen = std::collections::HashSet::new();
    while !level.is_empty() {
        let mut next = vec![];
        for v in level {
            vm.tick(1)?;
            match &v {
                Val::Inst(i) => if seen.insert(Rc::as_ptr(i) as *const u8 as usize) {
                    if i.cls().del.get() && !i.fin.replace(true) { vm.finalize_one(v.clone())? }
                    next.extend(own_attrs(vm, i).into_iter().map(|x| x.1));
                    if let Load::Val(x) = &i.load { next.push(x.clone()) }
                },
                Val::Gen(g) => if g.state.get() == GenState::Suspended && !g.fin.replace(true) { vm.finalize_one(v.clone())? },
                Val::List(l) => if seen.insert(Rc::as_ptr(l) as *const u8 as usize) { next.extend(l.v.borrow().iter().cloned()) },
                Val::Tuple(t) => if seen.insert(Rc::as_ptr(t) as *const u8 as usize) { next.extend(t.iter().cloned()) },
                Val::Dict(d) => if seen.insert(Rc::as_ptr(d) as *const u8 as usize) { next.extend(d.d.borrow().iter().flat_map(|e| [e.k.clone(), e.v.clone()])) },
                Val::Set(x) => if seen.insert(Rc::as_ptr(x) as *const u8 as usize) { next.extend(x.t.borrow().t.iter().map(|e| e.1.clone())) },
                Val::Other(o) => if let Other::Deque(d, _) = &o.o { if seen.insert(Rc::as_ptr(o) as *const u8 as usize) { next.extend(d.borrow().iter().cloned()) } },
                _ => {}
            }
            vm.finalize()?;
        }
        level = next;
    }
    Ok(())
}

enum Buf<'a> { Text(&'a mut String, &'a mut usize), Bytes(&'a mut Vec<u8>, &'a mut usize) }
fn unsupported<T>(vm: &mut Vm, m: &str) -> R<T> { let c = import_name(vm, "io", "UnsupportedOperation")?; let e = vm.call(&c, &[Val::str(m)], NO_KW)?; Err(Box::new(Er::Exc(e))) }

/// Methods of files, `StringIO`, `BytesIO` and the standard streams.
pub fn io_method(vm: &mut Vm, me: &Val, o: &Rc<OtherObj>, n: Sym, a: &[Val], kw: Kw) -> R<Option<Val>> {
    let _ = kw;
    if let Other::Stream(k @ 3..) = &o.o {
        // the binary layer: the same stream with bytes in and out
        let (text, k) = (Val::other(Other::Stream(*k % 3)), *k % 3);
        let Val::Other(t) = &text else { return Ok(None) };
        return Ok(match n {
            s::write if k > 0 => { let b = raw(vm, a.first())?; io_method(vm, &text, t, n, &[Val::string(String::from_utf8_lossy(&b).into_owned())], kw)?; Some(Val::Int(b.len() as i64)) }
            s::read | s::readline | s::__next__ if k == 0 => io_method(vm, &text, t, n, a, kw)?.map(|v| Val::bytes(v.as_str().map_or(vec![], |x| x.s.as_bytes().to_vec()))),
            s::readlines if k == 0 => { let all = io_method(vm, &text, t, s::read, &[], kw)?.unwrap_or(Val::None); Some(Val::list(all.as_str().map_or(vec![], |x| x.s.as_bytes().split_inclusive(|c| *c == b'\n').map(|l| Val::bytes(l.to_vec())).collect()))) }
            s::__iter__ => Some(me.clone()),
            s::__enter__ => Some(me.clone()),
            _ => io_method(vm, &text, t, n, a, kw)?,
        });
    }
    if let Other::Stream(k) = &o.o {
        return Ok(Some(match (n, k) {
            (s::write, 1 | 2) => { let t = vm.want_str(a.first().unwrap_or(&Val::None), "write() argument")?; if *k == 1 { vm.write_out(&t.s)? } else { vm.write_err(&t.s)? } Val::Int(t.len() as i64) }
            (s::writelines, 1 | 2) => { for x in vm.collect(&a[0])? { io_method(vm, me, o, s::write, &[x], NO_KW)?; } Val::None }
            (s::read | s::readlines, 0) => { let r = vm.host.read_all(); let t = match r { Ok(t) => t, Err(f) => return vm.fault(f, None) }; if n == s::read { Val::string(t) } else { Val::list(t.split_inclusive('\n').map(Val::str).collect()) } }
            (s::readline, 0) => { let r = vm.host.read_line(); match r { Ok(t) => Val::string(t.unwrap_or_default()), Err(f) => return vm.fault(f, None) } }
            (s::flush | s::close | s::__exit__, _) => Val::None, (s::isatty, _) => Val::Bool(Flag::F), (s::fileno, k) => Val::Int(*k as i64),
            (s::readable, k) => Val::bool(*k == 0), (s::writable, k) => Val::bool(*k != 0), (s::seekable, _) => Val::Bool(Flag::F), (s::__enter__ | s::__iter__, _) => me.clone(),
            (s::__next__, 0) => { let r = vm.host.read_line(); match r { Ok(Some(t)) => Val::string(t), Ok(None) => return Err(vm.stop_iteration(Val::None)), Err(f) => return vm.fault(f, None) } }
            (s::read | s::readline | s::readlines, _) => return unsupported(vm, "not readable"),
            (s::write | s::writelines, _) => return unsupported(vm, "not writable"),
            _ => return Ok(None),
        }));
    }
    let closed = match &o.o { Other::StringIO(b) => b.borrow().2, Other::BytesIO(b) => b.borrow().2, Other::File(f) => f.borrow().closed, _ => false };
    match n {
        s::close | s::__exit__ => {
            if !closed {
                if let Other::File(_) = &o.o { flush_file(vm, o)?; vm.st.files.retain(|f| !Rc::ptr_eq(f, o)) }
                match &o.o { Other::StringIO(b) => b.borrow_mut().2 = true, Other::BytesIO(b) => b.borrow_mut().2 = true, Other::File(f) => f.borrow_mut().closed = true, _ => {} }
            }
            return Ok(Some(Val::None));
        }
        _ if closed => return vm.value_err(if matches!(o.o, Other::StringIO(_)) { "I/O operation on closed file" } else { "I/O operation on closed file." }),
        s::__enter__ | s::__iter__ => return Ok(Some(me.clone())),
        s::__next__ => { let r = io_method(vm, me, o, s::readline, &[], NO_KW)?.unwrap_or(Val::None); return if vm.truth(&r)? { Ok(Some(r)) } else { Err(vm.stop_iteration(Val::None)) } }
        s::flush => { flush_file(vm, o)?; return Ok(Some(Val::None)) }
        s::isatty => return Ok(Some(Val::Bool(Flag::F))), s::seekable => return Ok(Some(Val::Bool(Flag::T))), s::fileno => return unsupported(vm, "fileno"),
        s::readable | s::writable => { let r = if let Other::File(f) = &o.o { let f = f.borrow(); if n == s::readable { f.readable } else { f.writable } } else { true }; return Ok(Some(Val::bool(r))) }
        s::writelines => { for x in vm.collect(&a[0])? { io_method(vm, me, o, s::write, &[x], NO_KW)?; } return Ok(Some(Val::None)) }
        s::readlines => { let mut v = vec![]; loop { vm.tick(1)?; let l = io_method(vm, me, o, s::readline, &[], NO_KW)?.unwrap_or(Val::None); if !vm.truth(&l)? { break } v.push(l) } return Ok(Some(Val::list(v))) }
        _ => {}
    }
    // arguments are evaluated before the buffer is borrowed
    let bin = match &o.o { Other::BytesIO(_) => true, Other::File(f) => f.borrow().binary, _ => false };
    let size = |vm: &mut Vm| -> R<Option<usize>> { match a.first() { Some(v) if !v.is_none() => { let n = vm.index(v)?; Ok(if n < 0 { None } else { Some(n as usize) }) } _ => Ok(None) } };
    let any = match &o.o { Other::StringIO(b) => b.borrow().3 == 1, Other::File(f) => f.borrow().any_newline, _ => false };
    enum Do { Read(Option<usize>), Line(Option<usize>), Write(Vec<u8>, i64), Seek(i64, i64), Tell, Trunc(Option<usize>), All }
    if let Other::File(f) = &o.o { let (r, w) = { let f = f.borrow(); (f.readable, f.writable) }; if matches!(n, s::read | s::readline) && !r { return unsupported(vm, "not readable") } if n == s::write && !w { return unsupported(vm, "not writable") } }
    if n == s::readinto {
        let buf = a.first().cloned().unwrap_or(Val::None);
        let want = vm.len(&buf)?;
        let data = io_method(vm, me, o, s::read, &[Val::Int(want as i64)], NO_KW)?.unwrap_or(Val::None);
        let Some(data) = vm.bytes_of(&data) else { return unsupported(vm, "readinto") };
        let n = data.len() as i64;
        let part = Val::Slice(Rc::new(SliceObj { a: Val::None, b: Val::Int(n), c: Val::None }));
        vm.setitem(&buf, &part, Val::bytes(data))?;
        return Ok(Some(Val::Int(n)));
    }
    let act = match n {
        s::read | s::read1 if bin || n == s::read => Do::Read(size(vm)?), s::readline => Do::Line(size(vm)?), s::tell => Do::Tell, s::getvalue | s::getbuffer => Do::All, s::truncate => Do::Trunc(size(vm)?),
        s::seek => { let p = vm.index(&a[0])?; let w = match a.get(1) { Some(w) => vm.index(w)?, None => 0 }; Do::Seek(p, w) }
        s::write => {
            let v = a.first().cloned().unwrap_or(Val::None);
            if bin { let b = raw(vm, Some(&v))?; vm.room(b.len())?; let n = b.len() as i64; Do::Write(b, n) } else {
                let Some(t) = v.as_str() else { let (t, sio) = (vm.type_name(&v), matches!(o.o, Other::StringIO(_))); return vm.type_err(if sio { format!("string argument expected, got '{t}'") } else { format!("write() argument must be str, not {t}") }) };
                vm.tick(t.s.len() as u64 / 32)?;
                Do::Write(t.s.as_bytes().to_vec(), t.len() as i64)
            }
        }
        _ => return Ok(None),
    };
    let mut file;
    let mut sio;
    let mut bio;
    let mut dirty = false;
    let buf = match &o.o {
        Other::StringIO(b) => { sio = b.borrow_mut(); let (t, p, _, _) = &mut *sio; Buf::Text(t, p) }
        Other::BytesIO(b) => { bio = b.borrow_mut(); let (t, p, _) = &mut *bio; Buf::Bytes(t, p) }
        Other::File(f) => { file = f.borrow_mut(); let f = &mut *file; if f.append && matches!(act, Do::Write(..)) { f.pos = f.data.len() } if matches!(act, Do::Write(..) | Do::Trunc(_)) { f.dirty = true; dirty = true } Buf::Bytes(&mut f.data, &mut f.pos) }
        _ => return Ok(None),
    };
    let _ = dirty;
    // both kinds as bytes; text positions are byte offsets on character boundaries
    let (len, pos) = match &buf { Buf::Text(t, p) => (t.len(), **p), Buf::Bytes(b, p) => (b.len(), **p) };
    let view = |r: std::ops::Range<usize>| -> Vec<u8> { match &buf { Buf::Text(t, _) => t.as_bytes()[r].to_vec(), Buf::Bytes(b, _) => b[r].to_vec() } };
    let from = pos.min(len);
    let chars_end = |k: usize| -> usize { let b: &[u8] = match &buf { Buf::Text(t, _) => t.as_bytes(), Buf::Bytes(b, _) => b }; if bin { return from.saturating_add(k).min(len) } let (mut i, mut c) = (from, 0); while i < len && c < k { i += 1; while i < len && b[i] & 0xc0 == 0x80 { i += 1 } c += 1 } i };
    let (out, np) = match act {
        Do::Read(k) => { let e = match k { Some(k) => chars_end(k), None => len }; (Some(view(from..e)), e) }
        Do::Line(k) => { let lim = match k { Some(k) => chars_end(k), None => len }; let b: &[u8] = match &buf { Buf::Text(t, _) => t.as_bytes(), Buf::Bytes(b, _) => b }; let e = b[from..lim].iter().position(|c| *c == b'\n' || any && *c == b'\r').map_or(lim, |i| from + i + 1); let e = if e < lim && b[e - 1] == b'\r' && b[e] == b'\n' { e + 1 } else { e }; (Some(view(from..e)), e) }
        Do::All => (Some(view(0..len)), pos),
        Do::Tell => { return Ok(Some(Val::Int(pos as i64))) }
        Do::Seek(p, w) => { let p = match w { 0 => p, 1 => (pos as i64).saturating_add(p), _ => (len as i64).saturating_add(p) }; if p < 0 { drop(buf); return vm.value_err(format!("negative seek value {p}")) } let mut p = p as usize; if let Buf::Text(t, _) = &buf { p = p.min(len); while !t.is_char_boundary(p) { p += 1 } } match buf { Buf::Text(_, q) | Buf::Bytes(_, q) => *q = p } return Ok(Some(Val::Int(p as i64))) }
        Do::Trunc(k) => { let k = k.unwrap_or(pos).min(len); match buf { Buf::Text(t, _) => { if t.is_char_boundary(k) { t.truncate(k) } } Buf::Bytes(b, _) => b.truncate(k) } return Ok(Some(Val::Int(k as i64))) }
        Do::Write(w, n) => {
            match buf {
                Buf::Text(t, p) => {
                    let w = String::from_utf8(w).unwrap_or_default();
                    if *p >= t.len() { t.push_str(&w); *p = t.len() } else { let mut e = (*p + w.len()).min(t.len()); while !t.is_char_boundary(e) { e += 1 } t.replace_range(*p..e, &w); *p += w.len() }
                }
                Buf::Bytes(b, p) => { if *p > b.len() { vm.room(*p - b.len())?; b.resize(*p, 0) } let e = (*p + w.len()).min(b.len()); let k = w.len(); b.splice(*p..e, w); *p += k }
            }
            return Ok(Some(Val::Int(n)));
        }
    };
    match buf { Buf::Text(_, p) | Buf::Bytes(_, p) => *p = np }
    let b = out.unwrap_or_default();
    vm.tick(b.len() as u64 / 64)?;
    // a view of a copy: writes through it do not reach the buffer
    if n == s::getbuffer { let len = b.len(); return Ok(Some(Val::other(Other::Memory(crate::val::MemView { base: Val::bytes(b), start: 0, len, step: 1, released: Default::default() })))) }
    Ok(Some(if bin { Val::bytes(b) } else {
        match String::from_utf8(b) { Ok(t) => { Val::string(t) } Err(e) => { let b = e.into_bytes(); crate::types::decode(vm, &b, "utf-8", "strict")? } }
    }))
}

/// What the program may see of a path: a file, a directory or nothing.
/// Start profiling, or stop and give `(file, line, name, primitive calls, calls, own, total)` rows.
fn profile(vm: &mut Vm, on: bool) -> R<Val> {
    if on {
        if vm.st.prof.is_some() { return vm.value_err("Another profiling tool is already active") }
        vm.st.prof = Some(Box::new(crate::prof::Prof::new(vm.st.fuel)));
        return Ok(Val::None);
    }
    let fuel = vm.st.fuel;
    let Some(mut p) = vm.st.prof.take() else { return Ok(Val::list(vec![])) };
    p.finish(fuel);
    let rows = p.rows.into_iter().map(|r| {
        let file = match vm.st.mods[r.module as usize].get(s::__file__) { Some(Val::Str(f)) if r.module != 0 => f.s.clone(), _ if r.name == "<module>" => "<string>".into(), _ => "main.py".into() };
        let time = |t: i64| Val::float(t as f64 / crate::prof::PER_SECOND);
        Val::tuple(vec![Val::string(file), Val::Int(r.line.into()), Val::string(r.name), Val::Int(r.primitive as i64), Val::Int(r.calls as i64), time(r.own), time(r.total)])
    }).collect();
    Ok(Val::list(rows))
}
fn stat(vm: &mut Vm, name: &'static str, path: &str) -> R<(bool, bool, u64)> {
    settle_files(vm)?;
    let at = local(vm, path);
    let p = sandbox::normalize_path(&at);
    if let Some(files) = vm.host.virtual_files() {
        if files.contains(&p) { let n = match vm.host.read_bytes(&at) { Ok(b) => b.len() as u64, Err(f) => return vm.fault(f, Some(path)) }; return Ok((true, false, n)) }
        let dir = if p.is_empty() || p == "." { String::new() } else { format!("{p}/") };
        if dir.is_empty() || files.iter().any(|f| f.starts_with(&dir)) || vm.st.dirs.contains(&p) { return Ok((false, true, 0)) }
        if sandbox::policy().is_some_and(|x| !x.filesystem) && !p.starts_with('/') && !p.starts_with("..") { return Ok((false, false, 0)) }
    }
    if let Err(f) = sandbox::require(Capability::Filesystem, &format!("{name} {path}")) { return vm.fault(f, None) }
    Ok(std::fs::metadata(path).map_or((false, false, 0), |m| (m.is_file(), m.is_dir(), m.len())))
}
/// The program's own host for a runtime builtin: it has no more authority than the program.
struct SameHost<'a>(&'a mut dyn Host);
impl Host for SameHost<'_> {
    fn write(&mut self, text: &str) -> RtResult<()> { self.0.write(text) }
    fn read_line(&mut self) -> RtResult<Option<String>> { self.0.read_line() }
    fn read_all(&mut self) -> RtResult<String> { self.0.read_all() }
    fn read_file(&mut self, path: &str) -> RtResult<String> { self.0.read_file(path) }
    fn write_file(&mut self, path: &str, text: &str) -> RtResult<()> { self.0.write_file(path, text) }
    fn append_file(&mut self, path: &str, text: &str) -> RtResult<()> { self.0.append_file(path, text) }
    fn read_bytes(&mut self, path: &str) -> RtResult<Vec<u8>> { self.0.read_bytes(path) }
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> RtResult<()> { self.0.write_bytes(path, bytes) }
    fn virtual_files(&mut self) -> Option<Vec<String>> { self.0.virtual_files() }
    fn remove_virtual(&mut self, path: &str) -> RtResult<()> { self.0.remove_virtual(path) }
    fn time(&mut self) -> RtResult<f64> { self.0.time() }
    fn perf_counter(&mut self) -> RtResult<f64> { self.0.perf_counter() }
    fn tool_call(&mut self, name: &str, args: &[Value], kw: &ptl_rt::builtins::Keywords) -> RtResult<Value> { self.0.tool_call(name, args, kw) }
    fn sleep(&mut self, seconds: f64) -> RtResult<()> { self.0.sleep(seconds) }
}
/// Runtime builtins the library may use. Each checks its capability first.
const BRIDGE: &[&str] = &["csv.loads", "csv.loads_dicts", "csv.read", "csv.read_dicts", "subprocess.run", "requests.get", "requests.head", "requests.delete", "requests.post", "requests.put", "requests.patch", "os.listdir", "os.getcwd", "os.remove", "os.rename", "os.makedirs"];
fn legacy(vm: &mut Vm, name: &str, args: &[Value], kw: &[(String, Value)]) -> R<Val> {
    if !BRIDGE.contains(&name) { return vm.value_err(format!("no runtime function '{name}'")) }
    let mut args = args.to_vec();
    if matches!(name, "csv.read" | "csv.read_dicts") { if let Some(Value::Str(p)) = args.first() { let p = local(vm, &p.to_string()); args[0] = Value::str(&p) } }
    let args = &args[..];
    settle_files(vm)?;
    let mut rt = ptl_rt::builtins::Runtime::new(SameHost(&mut *vm.host), 0);
    vm.st.writes += 1;
    match rt.call(name, args, kw) { Ok(ptl_rt::builtins::CallResult::Value(v)) => crate::conv::from_value(vm, &v), Ok(_) => Ok(Val::None), Err(f) => { if f.code == "R218" { return vm.err(s::OSError, f.msg) } vm.fault(f, None) } }
}
fn fs_change(vm: &mut Vm, name: &str, a: &[Val]) -> R<Val> {
    let mut v = vec![];
    for x in a { v.push(path_of(vm, x)?) }
    settle_files(vm)?;
    let shown = v.clone();
    for x in &mut v { *x = local(vm, x) }
    let p = sandbox::normalize_path(&v[0]);
    let files = vm.host.virtual_files();
    if let Some(files) = files {
        match name {
            "os.remove" if files.contains(&p) => { vm.st.writes += 1; return match vm.host.remove_virtual(&p) { Ok(()) => Ok(Val::None), Err(f) => vm.fault(f, Some(&shown[0])) } }
            "os.rename" if files.contains(&p) && sandbox::normalize_path(&v[1]) == p => return Ok(Val::None),
            "os.rmdir" if { let q = format!("{p}/"); files.iter().chain(&vm.st.dirs).any(|f| f.starts_with(&q)) } => return Err(vm.os_error(s::OSError, 39, "Directory not empty", &shown[0])),
            "os.rename" if files.contains(&p) => { vm.st.writes += 1; let r = vm.host.read_bytes(&p).and_then(|b| vm.host.write_bytes(&v[1], &b)).and_then(|()| vm.host.remove_virtual(&p)); return match r { Ok(()) => Ok(Val::None), Err(f) => vm.fault(f, Some(&shown[0])) } }
            "os.makedirs" if sandbox::policy().is_some_and(|x| !x.filesystem) && !p.starts_with('/') && !p.starts_with("..") => { let parts = p.split('/').count(); if vm.st.dirs.len() + parts > 10_000 || p.len() > 4096 { return Err(vm.os_error(s::OSError, 36, "File name too long", &shown[0])) } vm.tick((parts * (vm.st.dirs.len() + parts) / 4) as u64)?; let mut q = String::new(); for part in p.split('/') { if !q.is_empty() { q.push('/') } q.push_str(part); if !vm.st.dirs.contains(&q) { vm.st.dirs.push(q.clone()) } } return Ok(Val::None) }
            "os.rmdir" if vm.st.dirs.contains(&p) => { vm.st.dirs.retain(|d| *d != p); return Ok(Val::None) }
            "os.remove" | "os.rename" | "os.rmdir" if sandbox::policy().is_some_and(|x| !x.filesystem) && !p.starts_with('/') && !p.starts_with("..") => return Err(vm.os_error(s::FileNotFoundError, 2, "No such file or directory", &shown[0])),
            _ => {}
        }
    }
    let args: Vec<Value> = v.iter().map(|t| Value::str(t)).collect();
    if name == "os.rmdir" { if let Err(f) = sandbox::check_builtin("os.remove", &args) { return vm.fault(f, None) } return match std::fs::remove_dir(&v[0]) { Ok(()) => Ok(Val::None), Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => Err(vm.os_error(s::OSError, 39, "Directory not empty", &shown[0])), Err(e) => vm.err(s::OSError, e.to_string()) } }
    legacy(vm, name, &args, &[])
}
fn listdir(vm: &mut Vm, a: &[Val]) -> R<Val> {
    let path = match a.first() { Some(v) if !v.is_none() => path_of(vm, v)?, _ => ".".into() };
    settle_files(vm)?;
    let p = sandbox::normalize_path(&local(vm, &path));
    if let Some(files) = vm.host.virtual_files() {
        let dir = if p.is_empty() || p == "." { String::new() } else { format!("{p}/") };
        let mut out: Vec<String> = files.iter().chain(&vm.st.dirs).filter_map(|f| f.strip_prefix(&dir).filter(|r| !r.is_empty()).map(|r| r.split('/').next().unwrap_or(r).to_string())).collect();
        out.sort();
        out.dedup();
        let known = dir.is_empty() || !out.is_empty() || vm.st.dirs.contains(&p);
        let open = sandbox::policy().is_none_or(|x| x.filesystem);
        if !open && known { return Ok(Val::list(out.into_iter().map(Val::string).collect())) }
        if !open && !p.starts_with('/') && !p.starts_with("..") { return Err(vm.os_error(s::FileNotFoundError, 2, "No such file or directory", &path)) }
    }
    legacy(vm, "os.listdir", &[Value::str(&path)], &[])
}

// ------------------------------------------------------------------------------------ random, time

pub fn new_rng(vm: &mut Vm, a: &[Val]) -> R<Val> { let m = rng_seed(vm, a.first())?; Ok(Val::other(Other::Rng(Box::new(RefCell::new(m))))) }
fn rng_seed(vm: &mut Vm, v: Option<&Val>) -> R<crate::mt::Mt> {
    let n = match v {
        None | Some(Val::None) => BigInt::from_u64(if sandbox::deterministic() { vm.st.seed } else { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) }),
        Some(v) => match v.num() { Some(Num::F(f)) => BigInt::from_u64(crate::numfmt::float_hash(f) as u64), Some(x) => to_big(&x).abs(), None => match v.base() { Val::Str(t) => crate::mt::seed_bytes(t.s.as_bytes()), b => match vm.bytes_of(b) { Some(b) => crate::mt::seed_bytes(&b), None => return vm.type_err("The only supported seed types are:\nNone, int, float, str, bytes, and bytearray.") } } },
    };
    Ok(crate::mt::Mt::seed_int(&n))
}
pub fn rng_method(vm: &mut Vm, r: &RefCell<crate::mt::Mt>, n: Sym, a: &[Val]) -> R<Option<Val>> {
    Ok(Some(match n {
        s::random => Val::float(r.borrow_mut().random()),
        s::getrandbits => { let k = vm.index(&a[0])?; if k < 0 { return vm.value_err("number of bits must be non-negative") } vm.room(crate::val::us(k / 8))?; if k <= 63 { Val::Int(if k == 0 { 0 } else { r.borrow_mut().getrandbits64(k as u32) as i64 }) } else { Val::big(r.borrow_mut().getrandbits(k.min(1 << 28) as u32)) } }
        s::seed => { let m = rng_seed(vm, a.first())?; *r.borrow_mut() = m; Val::None }
        s::getstate => { let r = r.borrow(); let (w, i) = r.state(); let mut v: Vec<Val> = w.iter().map(|x| Val::Int(*x as i64)).collect(); v.push(Val::Int(i as i64)); Val::tuple(v) }
        s::setstate => { let v = vm.collect(&a[0])?; let mut w = vec![]; for x in &v { w.push(vm.index(x)?) } let i = w.pop().unwrap_or(0); let w: Vec<u32> = w.into_iter().map(|x| x as u32).collect(); match crate::mt::Mt::from_state(&w, i.max(0) as usize) { Some(m) => { *r.borrow_mut() = m; Val::None } None => return vm.value_err("state vector is invalid") } }
        _ => return Ok(None),
    }))
}
fn clock(vm: &mut Vm, wall: bool) -> R<f64> { let r = if wall { vm.host.time() } else { vm.host.perf_counter() }; match r { Ok(t) => Ok(t), Err(f) => vm.fault(f, None) } }

/// Standard modules a program can use without an import.
const READY: &[&str] = &["math", "random", "json", "time", "csv", "os", "re", "requests", "subprocess", "hashlib", "base64", "uuid", "logging", "shutil", "tempfile", "glob", "collections", "itertools", "statistics", "functools", "heapq", "bisect", "operator"];
/// What the sandbox adds to Python's builtins for the program's own code.
pub fn provided(vm: &mut Vm, module: u32, n: Sym) -> R<Option<Val>> {
    let k = vm.nm(n).to_string();
    let main = module == 0 || vm.st.mods[module as usize].get(s::__file__).is_some();
    if !main { return Ok(None) }
    // a name the program added with `builtins.name = ...`
    if let Some(&b) = vm.st.modmap.get("builtins") { if let Some(v) = vm.st.mods[b as usize].get(n).filter(|v| !v.unbound()).cloned() { return Ok(Some(v)) } }
    if matches!(&*k, "read_file" | "write_file" | "append_file") { return import_name(vm, "_ptl", &k).map(Some) }
    if READY.contains(&&*k) { let m = vm.load(&k)?; return Ok(Some(Val::Module(m as u64))) }
    Ok(None)
}

/// `tools.name(...)`: arguments given by keyword only go to the tool as one object.
fn tool_named(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    if kw.is_empty() { return tool_call(vm, a, kw) }
    let d = DictObj::new(Table::default());
    for (k, v) in kw { let k = Val::string(vm.nm(*k).to_string()); vm.dict_set(&d, k, v.clone())? }
    let mut a = a.to_vec();
    a.push(Val::Dict(d));
    tool_call(vm, &a, NO_KW)
}
fn tool_call(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let Some((n, rest)) = a.split_first() else { return vm.type_err("tool_call() missing the tool name") };
    let n = vm.want_str(n, "tool name")?;
    let mut args = vec![];
    for x in rest { args.push(crate::conv::to_value(vm, x)?) }
    let mut kws = vec![];
    for (k, x) in kw { kws.push((vm.nm(*k).to_string(), crate::conv::to_value(vm, x)?)) }
    vm.st.tool_calls += 1;
    // fuel already taken from the sandbox stays with this VM; the host accounts its own time
    settle_files(vm)?;
    match vm.host.tool_call(&n.s, &args, &kws) { Ok(v) => crate::conv::from_value(vm, &v), Err(f) if f.code == "R222" || sandbox::is_limit_code(f.code) => vm.fault(f, None), Err(f) => { let e = vm.error(s::RuntimeError, &f.msg); if let Er::Exc(Val::Inst(i)) = &*e { let k = vm.sym("_fault"); vm.set_own(i, k, Val::str(f.code)); if let Some(h) = &f.hint { let k = vm.sym("_hint"); vm.set_own(i, k, Val::str(h)) } } Err(e) } }
}

fn iter_arg(vm: &mut Vm, a: &[Val], i: usize) -> R<Val> { let v = a.get(i).cloned().unwrap_or(Val::None); vm.iter(&v) }
fn re_call(vm: &mut Vm, a: &[Val], kw: Kw, n: Sym) -> R<Val> {
    // re.f(pattern, ..., flags): the pattern comes first
    let ps = kw_get(kw, s::pattern);
    let (p, rest) = match (a.split_first(), ps) { (_, Some(p)) => (p.clone(), a), (Some((p, r)), None) => (p.clone(), r), _ => { let t = format!("{}() missing 1 required positional argument: 'pattern'", vm.nm(n)); return vm.type_err(t) } };
    let max = match n { s::sub | s::subn => 3, s::split => 2, _ => 1 };
    let fl = rest.get(max).or_else(|| kw_get(kw, s::flags)).cloned();
    let fl = match fl { Some(f) => vm.index(&f)?, None => 0 };
    let re = vm.cached_regex(&p, fl)?;
    let kws: Vec<(Sym, Val)> = kw.iter().filter(|k| k.0 != s::flags && k.0 != s::pattern).cloned().collect();
    vm.call_native_method(&Val::Other(re), n, &rest[..rest.len().min(max)], &kws)
}
impl Vm<'_> {
    fn cached_regex(&mut self, p: &Val, flags: i64) -> R<Rc<OtherObj>> {
        if let Some(t) = p.as_str() { if let Some(i) = self.st.regexes.iter().position(|r| r.0 == flags && r.1.s == t.s) { let r = self.st.regexes[i].2.clone(); return Ok(r) } }
        let r = crate::types::re_compile(self, p, flags)?;
        if let Some(t) = p.as_str() { if self.st.regexes.len() >= 32 { self.st.regexes.remove(0); } let t = t.clone(); self.st.regexes.push((flags, t, r.clone())) }
        Ok(r)
    }
}
fn getsizeof(vm: &mut Vm, v: &Val) -> R<i64> { Ok(match v { Val::Str(t) => if t.ascii() { 41 + t.s.len() as i64 } else { 58 + 2 * t.len() as i64 }, Val::Bytes(b) => 33 + b.len() as i64, Val::List(l) => 56 + 8 * l.v.borrow().len() as i64, Val::Tuple(t) => 40 + 8 * t.len() as i64, Val::Dict(d) => { let n = d.d.borrow().live as i64; if n == 0 { 64 } else { 184 + (n.max(5) as u64).next_power_of_two() as i64 * 11 } } Val::Set(x) => { let n = x.t.borrow().t.len() as i64; if n <= 8 { 216 } else { 216 + n * 16 } } Val::Int(n) => if *n == 0 { 28 } else { 28 + (63 - n.unsigned_abs().leading_zeros() as i64) / 30 * 4 }, Val::Big(b) => 24 + (b.bit_length() as i64 + 29) / 30 * 4, Val::Float(_) => 24, Val::None => 16, Val::Bool(_) => 28, _ => { let _ = vm; 48 } }) }

fn literal(vm: &mut Vm, e: &crate::ast::E) -> R<Val> {
    use crate::ast::{Ek, UnOp};
    let bad = |vm: &mut Vm, l: u32| vm.value_err(format!("malformed node or string on line {l}"));
    vm.tick(1)?;
    vm.nested(|vm| Ok(match &e.k {
        Ek::Const(k) => const_val(k),
        Ek::Tuple(xs) | Ek::List(xs) | Ek::Set(xs) => { let mut v = vec![]; for x in xs { v.push(literal(vm, x)?) } match &e.k { Ek::Tuple(_) => Val::tuple(v), Ek::List(_) => Val::list(v), _ => { let c = crate::obj::builtin_class(s::set); return vm.construct(&c, &[Val::list(v)], NO_KW) } } }
        Ek::Dict(ps) => { let d = DictObj::new(Table::default()); for (k, v) in ps { let Some(k) = k else { return bad(vm, e.line) }; let (k, v) = (literal(vm, k)?, literal(vm, v)?); vm.dict_set(&d, k, v)? } Val::Dict(d) }
        // a real and an imaginary constant make a complex one
        Ek::Bin(op @ (crate::ast::BinOp::Add | crate::ast::BinOp::Sub), a, b) if matches!(b.k, Ek::Const(crate::ast::K::Imag(_))) && matches!(&a.k, Ek::Const(crate::ast::K::Int(_) | crate::ast::K::Big(_) | crate::ast::K::Float(_)) | Ek::Un(UnOp::Neg | UnOp::Pos, _)) => { let (a, b) = (literal(vm, a)?, literal(vm, b)?); return vm.binop(*op, &a, &b, false) }
        Ek::Un(op @ (UnOp::Neg | UnOp::Pos), x) => { let v = literal(vm, x)?; if v.num().is_none() { return bad(vm, e.line) } return vm.unary(*op, &v) }
        _ => return bad(vm, e.line),
    }))
}

fn count_arg(vm: &mut Vm, v: Option<&Val>, d: i64) -> R<i64> { match v { Some(v) if !v.is_none() => vm.index(v), _ => Ok(d) } }
fn pool(vm: &mut Vm, a: &[Val]) -> R<Rc<TupObj>> { let v = a.first().cloned().unwrap_or(Val::None); Ok(Rc::new(TupObj { v: vm.collect(&v)? })) }

/// `_csv.parse(line, (delimiter, quotechar, escapechar, doublequote, strict, skipinitialspace), limit)`.
/// The states are those of the Python reader (see `csv.py`).
fn csv_parse(vm: &mut Vm, a: &[Val]) -> R<Val> {
    let [Val::Str(line), Val::Tuple(spec), Val::Int(limit)] = a else { return Ok(Val::None) };
    let [Val::Str(d), Val::Str(q), Val::Str(e), Val::Bool(dq), Val::Bool(strict), Val::Bool(skip)] = &spec.v[..] else { return Ok(Val::None) };
    let one = |t: &Rc<PStr>| -> Option<Option<u8>> { match t.s.as_bytes() { [] => Some(None), [c] if c.is_ascii() => Some(Some(*c)), _ => None } };
    let (Some(Some(d)), Some(q), Some(e)) = (one(d), one(q), one(e)) else { return Ok(Val::None) };
    let (dq, strict, skip) = (dq.get(), strict.get(), skip.get());
    let text: &str = &line.s;
    let b = text.as_bytes();
    let n = b.len();
    let limit = (*limit).max(0) as usize;
    const SF: u8 = 0; const IF: u8 = 1; const IQ: u8 = 2; const QQ: u8 = 3; const EC: u8 = 4; const EQ: u8 = 5; const EAT: u8 = 6;
    let special = |c: u8| c == d || c == b'\n' || c == b'\r' || Some(c) == e;
    let mut row: Vec<Val> = Vec::with_capacity(8);
    let mut acc = String::new();
    let (mut i, mut fs, mut st) = (0usize, 0usize, SF);
    // the text of a field: what was gathered plus the plain run `text[fs..j]`
    macro_rules! field { ($j:expr) => {{
        let plain = &text[fs..$j];
        let t = if acc.is_empty() { match plain.as_bytes() { [c] => vm.chr(*c as char), _ => Val::str(plain) }
        } else { acc.push_str(plain); Val::string(std::mem::take(&mut acc)) };
        if let Val::Str(x) = &t { if x.s.len() > limit { return Ok(Val::None) } }
        row.push(t);
    }}; }
    if n == 0 { return Ok(Val::list(vec![])) }
    if b[0] == b'\n' || b[0] == b'\r' { st = EAT; i = 1 }
    while i < n {
        let c = b[i];
        match st {
            SF => {
                if c == b'\n' || c == b'\r' { fs = i; field!(i); st = EAT; i += 1 }
                else if Some(c) == q { st = IQ; i += 1; fs = i }
                else if Some(c) == e { st = EC; i += 1; fs = i }
                else if c == b' ' && skip { i += 1 }
                else if c == d { fs = i; field!(i); i += 1 }
                else { st = IF; fs = i; i += 1 }
            }
            IF => {
                let mut j = i;
                while j < n && !special(b[j]) { j += 1 }
                if j == n { field!(n); st = EAT; break }
                let c = b[j];
                if c == b'\n' || c == b'\r' { field!(j); st = EAT }
                else if Some(c) == e { acc.push_str(&text[fs..j]); st = EC }
                else { field!(j); st = SF }
                i = j + 1; fs = i;
            }
            IQ => {
                let mut j = i;
                while j < n && Some(b[j]) != q && Some(b[j]) != e { j += 1 }
                if j == n { return Ok(Val::None) }
                acc.push_str(&text[fs..j]);
                st = if Some(b[j]) == q { if dq { QQ } else { IF } } else { EQ };
                i = j + 1; fs = i;
            }
            QQ => {
                if Some(c) == q { acc.push(c as char); st = IQ; i += 1; fs = i }
                else if c == d { fs = i; field!(i); st = SF; i += 1 }
                else if c == b'\n' || c == b'\r' { fs = i; field!(i); st = EAT; i += 1 }
                else if !strict { st = IF; fs = i; i += text[i..].chars().next().map_or(1, |c| c.len_utf8()) }
                else { return Ok(Val::None) }
            }
            EC | EQ => {
                if c == b'\n' || c == b'\r' { return Ok(Val::None) }
                let ch = text[i..].chars().next().unwrap_or(' ');
                acc.push(ch);
                i += ch.len_utf8(); fs = i;
                st = if st == EC { IF } else { IQ };
            }
            _ => { if c != b'\n' && c != b'\r' { return Ok(Val::None) } i += 1 }
        }
    }
    match st {
        SF => { fs = n; field!(n) }
        IF => { field!(n) }
        QQ => { fs = n; field!(n) }
        EAT => {}
        _ => return Ok(Val::None),
    }
    vm.room(n + row.len() * 64)?;
    vm.tick(row.len() as u64 + n as u64 / 32)?;
    Ok(Val::list(row))
}
/// The next record of a reader. `st` is `[lines, spec, limit cell, line count cell, slow]`.
fn csv_record(vm: &mut Vm, st: &Val) -> R<Option<Val>> {
    let Val::List(sl) = st else { return vm.type_err("bad csv reader state") };
    let (lines, spec, limit, cnt, slow) = {
        let b = sl.v.borrow();
        let [lines, spec, limit, cnt, slow] = &b[..] else { drop(b); return vm.type_err("bad csv reader state") };
        (lines.clone(), spec.clone(), limit.clone(), cnt.clone(), slow.clone())
    };
    vm.st.retval = Val::None;
    let Some(line) = vm.next(&lines)? else { return Ok(None) };
    if let Val::List(c) = &cnt { if let Some(Val::Int(n)) = c.v.borrow_mut().get_mut(0) { *n += 1 } }
    if let Val::Str(_) = &line {
        let lim = match &limit { Val::List(l) => l.v.borrow().first().cloned().unwrap_or(Val::Int(131072)), v => v.clone() };
        let r = csv_parse(vm, &[line.clone(), spec, lim])?;
        if !r.is_none() { return Ok(Some(r)) }
    }
    Ok(Some(vm.nested(|vm| vm.call(&slow, std::slice::from_ref(&line), NO_KW))?))
}
/// The next row of a DictReader. `st` is `[names, restkey, restval, line_num, reader state, first, rest]`.
fn csv_next_dict(vm: &mut Vm, st: &Val) -> R<Val> {
    let Val::List(sl) = st else { return vm.type_err("bad csv reader state") };
    let (names, restkey, restval, started, rs, first, rest) = {
        let b = sl.v.borrow();
        let [names, restkey, restval, ln, rs, first, rest] = &b[..] else { drop(b); return vm.type_err("bad csv reader state") };
        (names.clone(), restkey.clone(), restval.clone(), matches!(ln, Val::Int(n) if *n != 0), rs.clone(), first.clone(), rest.clone())
    };
    // the header and odd cases are the Python code's
    if !started || rs.is_none() || !matches!(names, Val::List(_) | Val::Tuple(_)) { return vm.nested(|vm| vm.call(&first, &[], NO_KW)) }
    let Some(row) = csv_record(vm, &rs)? else { return Ok(Val::None) };
    // DictReader.line_num = reader.line_num
    if let Val::List(r) = &rs { let n = r.v.borrow().get(3).cloned(); if let Some(Val::List(c)) = n { let n = c.v.borrow().first().cloned(); if let Some(n) = n { if let Some(x) = sl.v.borrow_mut().get_mut(3) { *x = n } } } }
    let d = csv_dict_row(vm, &[names, row.clone(), restkey, restval])?;
    if d.is_none() { return vm.nested(|vm| vm.call(&rest, std::slice::from_ref(&row), NO_KW)) }
    Ok(d)
}
/// `_csv.dict_row(names, row, restkey, restval)`
fn csv_dict_row(vm: &mut Vm, a: &[Val]) -> R<Val> {
    let [names, Val::List(row), restkey, restval] = a else { return Ok(Val::None) };
    let names: Vec<Val> = match names { Val::List(l) => l.v.borrow().clone(), Val::Tuple(t) => t.v.clone(), _ => return Ok(Val::None) };
    let row: Vec<Val> = row.v.borrow().clone();
    if row.is_empty() { return Ok(Val::None) }
    // names that are different strings go in without a lookup
    let hs: Vec<i64> = names.iter().filter_map(|k| if let Val::Str(s) = k { Some(s.hash()) } else { None }).collect();
    let distinct = hs.len() == names.len() && if hs.len() <= 16 { hs.iter().enumerate().all(|(i, h)| !hs[..i].contains(h)) } else { let mut seen = std::collections::HashSet::with_capacity(hs.len()); hs.iter().all(|h| seen.insert(*h)) };
    let d = Val::dict(Table::default());
    let Val::Dict(dd) = &d else { return Ok(Val::None) };
    if distinct {
        let mut t = Table::default();
        for ((k, v), h) in names.iter().zip(row.iter()).zip(hs.iter()) { dd.note(v); t.push(*h, k.clone(), v.clone()) }
        *dd.d.borrow_mut() = t;
    } else {
        for (k, v) in names.iter().zip(row.iter()) { vm.dict_set(dd, k.clone(), v.clone())? }
    }
    if names.len() < row.len() { vm.dict_set(dd, restkey.clone(), Val::list(row[names.len()..].to_vec()))? }
    else { for k in &names[row.len()..] { vm.dict_set(dd, k.clone(), restval.clone())? } }
    vm.tick((names.len() + row.len()) as u64 + 2)?;
    Ok(d)
}
fn need(vm: &mut Vm, a: &[Val], n: usize, name: &str) -> R<()> { if a.len() >= n { return Ok(()) } vm.type_err(if n == 1 { format!("{name}() takes exactly one argument ({} given)", a.len()) } else { format!("{name} expected {n} arguments, got {}", a.len()) }) }
pub const FUNCS: &[(&str, &str, F)] = &[
    ("builtins", "tool_call", tool_call), ("_legacy", "tool", tool_named), ("builtins", "tools", |vm, _, _| vm.type_err("'tools' is not callable; call tools.<name>(...)")),
    // math
    ("math", "sqrt", |vm, a, k| f1(vm, a, k, "sqrt", f64::sqrt)), ("math", "sin", MATH1[1].2), ("math", "cos", MATH1[2].2), ("math", "tan", MATH1[3].2), ("math", "asin", MATH1[4].2), ("math", "acos", MATH1[5].2), ("math", "atan", MATH1[6].2),
    ("math", "sinh", MATH1[7].2), ("math", "cosh", MATH1[8].2), ("math", "tanh", MATH1[9].2), ("math", "asinh", MATH1[10].2), ("math", "acosh", MATH1[11].2), ("math", "atanh", MATH1[12].2), ("math", "exp", MATH1[13].2), ("math", "exp2", MATH1[14].2),
    ("math", "expm1", MATH1[15].2), ("math", "log1p", MATH1[16].2), ("math", "fabs", MATH1[17].2), ("math", "cbrt", MATH1[18].2), ("math", "degrees", MATH1[19].2), ("math", "radians", MATH1[20].2), ("math", "erf", MATH1[21].2), ("math", "erfc", MATH1[22].2),
    ("math", "log", |vm, a, k| { vm.arity("log", a, 1, 2, k, &[])?; let x = log(vm, &a[0], f64::ln, std::f64::consts::LN_2)?; match a.get(1) { None => Ok(Val::float(x)), Some(b) => { let y = log(vm, b, f64::ln, std::f64::consts::LN_2)?; if y == 0.0 { return vm.err(s::ZeroDivisionError, "division by zero") } Ok(Val::float(x / y)) } } }),
    ("math", "log2", |vm, a, k| { vm.arity("log2", a, 1, 1, k, &[])?; Ok(Val::float(log(vm, &a[0], f64::log2, 1.0)?)) }),
    ("math", "log10", |vm, a, k| { vm.arity("log10", a, 1, 1, k, &[])?; Ok(Val::float(log(vm, &a[0], f64::log10, std::f64::consts::LOG10_2)?)) }),
    ("math", "floor", |vm, a, k| { vm.arity("floor", a, 1, 1, k, &[])?; floor_ceil(vm, &a[0], false) }), ("math", "ceil", |vm, a, k| { vm.arity("ceil", a, 1, 1, k, &[])?; floor_ceil(vm, &a[0], true) }),
    ("math", "trunc", |vm, a, k| { vm.arity("trunc", a, 1, 1, k, &[])?; if let Some(r) = vm.call_dunder(&a[0], s::__trunc__, &[])? { return Ok(r) } match a[0].num() { Some(Num::F(f)) => float_to_int(vm, f), Some(_) => Ok(a[0].clone()), None => { let t = vm.type_name(&a[0]); vm.type_err(format!("type {t} doesn't define __trunc__ method")) } } }),
    ("math", "pow", |vm, a, k| { let (x, y) = two(vm, a, k, "pow")?; let r = x.powf(y); if r.is_nan() && !x.is_nan() && !y.is_nan() { return vm.value_err("math domain error") } if r.is_infinite() && x.is_finite() && y.is_finite() { return if x == 0.0 { vm.value_err("math domain error") } else { vm.err(s::OverflowError, "math range error") } } Ok(Val::float(r)) }),
    ("math", "atan2", |vm, a, k| { let (x, y) = two(vm, a, k, "atan2")?; Ok(Val::float(x.atan2(y))) }), ("math", "copysign", |vm, a, k| { let (x, y) = two(vm, a, k, "copysign")?; Ok(Val::float(x.copysign(y))) }),
    ("math", "fmod", |vm, a, k| { let (x, y) = two(vm, a, k, "fmod")?; if y == 0.0 || x.is_infinite() { return vm.value_err("math domain error") } Ok(Val::float(x % y)) }),
    ("math", "remainder", |vm, a, k| { let (x, y) = two(vm, a, k, "remainder")?; if y == 0.0 || x.is_infinite() { return vm.value_err("math domain error") } if y.is_infinite() { return Ok(Val::float(x)) } let (ax, ay) = (x.abs(), y.abs()); let m = ax % ay; let c = ay - m; let r = if m < c { m } else if m > c { -c } else { m - 2.0 * ((0.5 * (ax - m)) % ay) }; Ok(Val::float(1f64.copysign(x) * r)) }),
    ("math", "hypot", |vm, a, _| { let mut v = vec![]; for x in a { v.push(vm.to_f64(x)?) } Ok(Val::float(hypot(&v))) }),
    ("math", "dist", |vm, a, k| { vm.arity("dist", a, 2, 2, k, &[])?; let (p, q) = (floats(vm, &a[0])?, floats(vm, &a[1])?); if p.len() != q.len() { return vm.value_err("both points must have the same number of dimensions") } let d: Vec<f64> = p.iter().zip(&q).map(|(a, b)| a - b).collect(); Ok(Val::float(hypot(&d))) }),
    ("math", "fsum", |vm, a, k| { vm.arity("fsum", a, 1, 1, k, &[])?; let v = floats(vm, &a[0])?; Ok(Val::float(fsum(vm, &v)?)) }),
    ("math", "prod", |vm, a, k| { vm.arity("prod", a, 1, 1, k, &[s::start])?; let mut r = kw_get(k, s::start).cloned().unwrap_or(Val::Int(1)); let it = vm.iter(&a[0])?; while let Some(x) = vm.next(&it)? { vm.tick(1)?; r = vm.binop(BinOp::Mul, &r, &x, false)? } Ok(r) }),
    ("math", "sumprod", |vm, a, k| { vm.arity("sumprod", a, 2, 2, k, &[])?; let (p, q) = (vm.collect(&a[0])?, vm.collect(&a[1])?); if p.len() != q.len() { return vm.value_err("Inputs are not the same length") } if p.iter().chain(&q).any(|v| matches!(v, Val::Float(_))) { let mut v = vec![]; for (x, y) in p.iter().zip(&q) { let (x, y) = (vm.to_f64(x)?, vm.to_f64(y)?); let z = x * y; v.push(z); v.push(x.mul_add(y, -z)) } return Ok(Val::float(fsum(vm, &v)?)) } let mut r = Val::Int(0); for (x, y) in p.iter().zip(&q) { vm.tick(1)?; let z = vm.binop(BinOp::Mul, x, y, false)?; r = vm.binop(BinOp::Add, &r, &z, false)? } Ok(r) }),
    ("math", "gcd", |vm, a, _| { let mut r = BigInt::from_i64(0); for x in ints(vm, a)? { vm.tick(1 + x.size_bytes() as u64 / 8)?; r = r.gcd(&x) } Ok(Val::big(r)) }),
    ("math", "lcm", |vm, a, _| { let mut r = BigInt::from_i64(1); for x in ints(vm, a)? { vm.tick(1 + x.size_bytes() as u64 / 8)?; if x.is_zero() { return Ok(Val::Int(0)) } let g = r.gcd(&x); r = r.divmod_floor(&g).map_or(r, |d| d.0).mul(&x).abs() } Ok(Val::big(r)) }),
    ("math", "isqrt", |vm, a, k| { vm.arity("isqrt", a, 1, 1, k, &[])?; let v = ints(vm, a)?; vm.tick(1 + (v[0].size_bytes() as u64 / 8).pow(2) / 8)?; match v[0].isqrt() { Some(r) => Ok(Val::big(r)), None => vm.value_err("isqrt() argument must be nonnegative") } }),
    ("math", "factorial", |vm, a, k| { vm.arity("factorial", a, 1, 1, k, &[])?; let n = vm.index(&a[0])?; factorial(vm, n) }),
    ("math", "comb", |vm, a, k| { vm.arity("comb", a, 2, 2, k, &[])?; perm(vm, a, true) }), ("math", "perm", |vm, a, k| { vm.arity("perm", a, 1, 2, k, &[])?; perm(vm, if a.len() == 2 && a[1].is_none() { &a[..1] } else { a }, false) }),
    ("math", "modf", |vm, a, _| { need(vm, a, 1, "modf")?; { let x = vm.to_f64(&a[0])?; if x.is_infinite() { return Ok(Val::tuple(vec![Val::float(0f64.copysign(x)), Val::float(x)])) } let t = x.trunc(); Ok(Val::tuple(vec![Val::float((x - t).copysign(x)), Val::float(t)])) } }),
    ("math", "frexp", |vm, a, _| { need(vm, a, 1, "frexp")?; { let x = vm.to_f64(&a[0])?; let (m, e) = frexp(x); Ok(Val::tuple(vec![Val::float(m), Val::Int(e)])) } }),
    ("math", "ldexp", |vm, a, _| { need(vm, a, 2, "ldexp")?; { let (x, e) = (vm.to_f64(&a[0])?, vm.index(&a[1])?); let r = ldexp(x, e); if r.is_infinite() && x.is_finite() { return vm.err(s::OverflowError, "math range error") } Ok(Val::float(r)) } }),
    ("math", "isnan", |vm, a, _| { need(vm, a, 1, "isnan")?; Ok(Val::bool(vm.to_f64(&a[0])?.is_nan())) }), ("math", "isinf", |vm, a, _| { need(vm, a, 1, "isinf")?; Ok(Val::bool(vm.to_f64(&a[0])?.is_infinite())) }), ("math", "isfinite", |vm, a, _| { need(vm, a, 1, "isfinite")?; Ok(Val::bool(vm.to_f64(&a[0])?.is_finite())) }), ("math", "isclose", is_close),
    ("math", "gamma", |vm, a, _| { need(vm, a, 1, "gamma")?; { let x = vm.to_f64(&a[0])?; if x == f64::NEG_INFINITY || (x <= 0.0 && x.fract() == 0.0) { return vm.value_err("math domain error") } let r = digest::gamma(x); if r.is_infinite() && x.is_finite() { return vm.err(s::OverflowError, "math range error") } Ok(Val::float(r)) } }),
    ("math", "lgamma", |vm, a, _| { need(vm, a, 1, "lgamma")?; { let x = vm.to_f64(&a[0])?; if x <= 0.0 && x.fract() == 0.0 && x.is_finite() { return vm.value_err("math domain error") } Ok(Val::float(digest::lgamma(x))) } }),
    ("math", "nextafter", |vm, a, k| { vm.arity("nextafter", a, 2, 2, k, &[s::steps])?; let (mut x, y) = (vm.to_f64(&a[0])?, vm.to_f64(&a[1])?); let n = count_arg(vm, kw_get(k, s::steps), 1)?; for _ in 0..n { vm.tick(1)?; x = next_after(x, y) } Ok(Val::float(x)) }),
    ("math", "ulp", |vm, a, _| { need(vm, a, 1, "ulp")?; { let x = vm.to_f64(&a[0])?.abs(); if !x.is_finite() { return Ok(Val::float(x)) } let n = next_after(x, f64::INFINITY); Ok(Val::Float(if n.is_infinite() { Real::new(x - next_after(x, 0.0)) } else { Real::new(n - x) })) } }),
    ("math", "fma", |vm, a, k| { vm.arity("fma", a, 3, 3, k, &[])?; let (x, y, z) = (vm.to_f64(&a[0])?, vm.to_f64(&a[1])?, vm.to_f64(&a[2])?); Ok(Val::float(x.mul_add(y, z))) }),
    // operator (the arithmetic is in OPS)
    ("operator", "lt", |vm, a, k| cmp2(vm, a, k, CmpOp::Lt)), ("operator", "le", |vm, a, k| cmp2(vm, a, k, CmpOp::Le)), ("operator", "gt", |vm, a, k| cmp2(vm, a, k, CmpOp::Gt)), ("operator", "ge", |vm, a, k| cmp2(vm, a, k, CmpOp::Ge)),
    ("operator", "eq", |vm, a, k| cmp2(vm, a, k, CmpOp::Eq)), ("operator", "ne", |vm, a, k| cmp2(vm, a, k, CmpOp::Ne)), ("operator", "is_", |vm, a, _| { need(vm, a, 2, "is_")?; Ok(Val::bool(a[0].is(&a[1]))) }), ("operator", "is_not", |vm, a, _| { need(vm, a, 2, "is_not")?; Ok(Val::bool(!a[0].is(&a[1]))) }),
    ("operator", "neg", |vm, a, _| { need(vm, a, 1, "neg")?; vm.unary(crate::ast::UnOp::Neg, &a[0]) }), ("operator", "pos", |vm, a, _| { need(vm, a, 1, "pos")?; vm.unary(crate::ast::UnOp::Pos, &a[0]) }), ("operator", "inv", |vm, a, _| { need(vm, a, 1, "inv")?; vm.unary(crate::ast::UnOp::Inv, &a[0]) }), ("operator", "invert", |vm, a, _| { need(vm, a, 1, "invert")?; vm.unary(crate::ast::UnOp::Inv, &a[0]) }),
    ("operator", "not_", |vm, a, _| { need(vm, a, 1, "not_")?; Ok(Val::bool(!Flag::new(vm.truth(&a[0])?).get())) }), ("operator", "truth", |vm, a, _| { need(vm, a, 1, "truth")?; Ok(Val::bool(vm.truth(&a[0])?)) }), ("operator", "abs", crate::builtins::abs), ("operator", "index", |vm, a, _| { need(vm, a, 1, "index")?; match a[0].num() { Some(Num::B(_)) => Ok(a[0].base().clone()), _ => Ok(Val::Int(vm.index(&a[0])?)) } }),
    ("operator", "iconcat", |vm, a, k| {
        if let Some(x) = a.first() { if !matches!(x.base(), Val::Str(_) | Val::List(_) | Val::Tuple(_) | Val::Bytes(_)) && vm.bytes_of(x).is_none() && vm.dunder(x, s::__getitem__).is_none() { let t = vm.type_name(x); return vm.type_err(format!("'{t}' object can't be concatenated")) } }
        op2(vm, a, k, BinOp::Add, true)
    }), ("operator", "concat", |vm, a, k| {
        if let Some(x) = a.first() { if !matches!(x.base(), Val::Str(_) | Val::List(_) | Val::Tuple(_) | Val::Bytes(_)) && vm.bytes_of(x).is_none() && vm.dunder(x, s::__getitem__).is_none() { let t = vm.type_name(x); return vm.type_err(format!("'{t}' object can't be concatenated")) } }
        op2(vm, a, k, BinOp::Add, false)
    }), ("operator", "contains", |vm, a, k| { vm.arity("contains", a, 2, 2, k, &[])?; Ok(Val::bool(vm.contains(&a[0], &a[1])?)) }),
    ("operator", "getitem", |vm, a, k| { vm.arity("getitem", a, 2, 2, k, &[])?; vm.getitem(&a[0], &a[1]) }), ("operator", "setitem", |vm, a, k| { vm.arity("setitem", a, 3, 3, k, &[])?; vm.setitem(&a[0], &a[1], a[2].clone())?; Ok(Val::None) }), ("operator", "delitem", |vm, a, k| { vm.arity("delitem", a, 2, 2, k, &[])?; vm.delitem(&a[0], &a[1])?; Ok(Val::None) }),
    ("operator", "countOf", |vm, a, _| { need(vm, a, 2, "countOf")?; { let mut n = 0; for x in vm.collect(&a[0])? { if vm.eq(&x, &a[1])? { n += 1 } } Ok(Val::Int(n)) } }), ("operator", "indexOf", |vm, a, _| { need(vm, a, 2, "indexOf")?; { for (i, x) in vm.collect(&a[0])?.iter().enumerate() { if vm.eq(x, &a[1])? { return Ok(Val::Int(i as i64)) } } vm.value_err("sequence.index(x): x not in sequence") } }),
    ("operator", "length_hint", |vm, a, _| { need(vm, a, 1, "length_hint")?; length_hint(vm, &a[0], a.get(1)) }), ("operator", "call", |vm, a, k| { let Some((f, r)) = a.split_first() else { return vm.type_err("call() needs a callable") }; vm.call(f, r, k) }),
    ("operator", "methodcaller", |vm, a, k| { let Some((n, r)) = a.split_first() else { return vm.type_err("methodcaller needs at least one argument, the method name") }; let n = vm.want_str(n, "method name")?; let n = vm.st.names.sym(&n.s); Ok(Val::other(Other::MethodCaller(n, r.to_vec(), k.to_vec()))) }), ("operator", "_same", |vm, a, _| { need(vm, a, 1, "_same")?; Ok(a[0].clone()) }),
    // functools
    ("functools", "reduce", |vm, a, k| { vm.arity("reduce", a, 2, 3, k, &[s::initial])?; let it = vm.iter(&a[1])?; let mut acc = match a.get(2).or_else(|| kw_get(k, s::initial)) { Some(v) => v.clone(), None => match vm.next(&it)? { Some(v) => v, None => return vm.type_err("reduce() of empty iterable with no initial value") } }; while let Some(x) = vm.next(&it)? { vm.tick(1)?; acc = vm.call(&a[0], &[acc, x], NO_KW)? } Ok(acc) }),
    ("functools", "lru_cache", |vm, a, k| {
        vm.arity("lru_cache", a, 0, 2, k, &[s::maxsize, s::typed])?;
        let m = a.first().or_else(|| kw_get(k, s::maxsize)).cloned();
        let typed = match a.get(1).or_else(|| kw_get(k, s::typed)) { Some(v) => vm.truth(v)?, None => false };
        let max = match &m { None => Some(128), Some(Val::None) => None, Some(v) if v.num().is_some() => Some(vm.index(v)?.max(0) as usize), Some(f) => { if !crate::builtins::callable(vm, f) { return vm.type_err("Expected first argument to be an integer, a callable, or None") } return Ok(crate::builtins::lru(f.clone(), Some(128), false)) } };
        Ok(Val::other(Other::Partial { f: native_func("functools", "_lru").unwrap_or(Val::None), args: vec![max.map_or(Val::None, |m| Val::Int(m as i64)), Val::bool(typed)], kw: vec![], attrs: RefCell::default() }))
    }),
    ("functools", "_lru", |vm, a, k| { vm.arity("lru_cache", a, 3, 3, k, &[])?; Ok(crate::builtins::lru(a[2].clone(), a[0].small().map(|m| m as usize), matches!(a[1], Val::Bool(Flag::T)))) }),
    ("functools", "cache", |vm, a, k| { vm.arity("cache", a, 1, 1, k, &[])?; Ok(crate::builtins::lru(a[0].clone(), None, false)) }),
    ("collections", "_count_elements", |vm, a, k| {
        vm.arity("_count_elements", a, 2, 2, k, &[])?;
        let Val::Dict(d) = a[0].base() else { return vm.type_err("a dict is needed") };
        let it = vm.iter(&a[1])?;
        while let Some(x) = vm.next(&it)? {
            vm.tick(2)?;
            let h = vm.hash(&x)?;
            match vm.dict_pos(d, h, &x)? {
                Some(i) => { let old = d.d.borrow().e[i].v.clone(); let new = match old { Val::Int(n) => Val::Int(n + 1), v => vm.binop(BinOp::Add, &v, &Val::Int(1), false)? }; d.d.borrow_mut().e[i].v = new }
                None => { d.note(&x); d.d.borrow_mut().push(h, x, Val::Int(1)) }
            }
        }
        Ok(Val::None)
    }),
    // (`OrderedDict` calls these)
    ("collections", "_move_to_end", |vm, a, _| { let Val::Dict(d) = a[0].base() else { return vm.type_err("a dict is needed") }; crate::types::dict_method(vm, &a[0], &d.clone(), s::move_to_end, &a[1..], NO_KW).map(Option::unwrap_or_default) }),
    ("collections", "_popitem", |vm, a, _| { let Val::Dict(d) = a[0].base() else { return vm.type_err("a dict is needed") }; crate::types::dict_method(vm, &a[0], &d.clone(), s::popitem, &a[1..], NO_KW).map(Option::unwrap_or_default) }),
    // itertools
    ("itertools", "count", |vm, a, k| { vm.arity("count", a, 0, 2, k, &[s::start, s::step])?; let g = |i: usize, n: Sym, d: i64| a.get(i).or_else(|| kw_get(k, n)).cloned().unwrap_or(Val::Int(d)); let (x, y) = (g(0, s::start, 0), g(1, s::step, 1)); if (x.num().is_none() && !matches!(x, Val::Inst(_))) || (y.num().is_none() && !matches!(y, Val::Inst(_))) { return vm.type_err("a number is required") } Ok(Val::iter(It::Count(x, y))) }),
    ("itertools", "cycle", |vm, a, k| { vm.arity("cycle", a, 1, 1, k, &[])?; let it = iter_arg(vm, a, 0)?; Ok(Val::iter(It::Cycle(it, vec![], 0))) }),
    ("itertools", "repeat", |vm, a, k| { let (a, k) = vm.lead("repeat", a, k, &[s::object, s::times])?; let (a, k) = (&a[..], &k[..]); vm.arity("repeat", a, 1, 2, k, &[s::times])?; let n = match a.get(1).or_else(|| kw_get(k, s::times)) { Some(v) => vm.index(v)?.max(0), None => -1 }; Ok(Val::iter(It::Repeat(a[0].clone(), n))) }),
    ("itertools", "chain", |_, a, _| Ok(Val::iter(It::Chain(Val::vals(a.to_vec()), None)))), ("itertools", "_chain_from", |vm, a, k| { vm.arity("from_iterable", a, 1, 1, k, &[])?; let it = iter_arg(vm, a, 0)?; Ok(Val::iter(It::Chain(it, None))) }),
    ("itertools", "islice", |vm, a, k| {
        vm.arity("islice", a, 2, 4, k, &[])?;
        let mut own = a.to_vec();
        for v in &mut own[1..] { if matches!(v, Val::Inst(_)) && vm.dunder(v, s::__index__).is_some() { *v = Val::Int(vm.index(v)?) } }
        let a = &own[..];
        let bad = |v: &Val| !v.is_none() && v.small().is_none_or(|n| n < 0);
        let (st, end, step) = if a.len() == 2 { (0, a[1].clone(), 1) } else { if bad(&a[1]) { return vm.value_err("Indices for islice() must be None or an integer: 0 <= x <= sys.maxsize.") } (a[1].small().unwrap_or(0), a[2].clone(), match a.get(3) { Some(v) if !v.is_none() => v.small().unwrap_or(0), _ => 1 }) };
        if bad(&end) { return vm.value_err("Stop argument for islice() must be None or an integer: 0 <= x <= sys.maxsize.") }
        if step < 1 { return vm.value_err("Step for islice() must be a positive integer or None.") }
        let it = iter_arg(vm, a, 0)?;
        Ok(Val::iter(It::ISlice(it, 0, st, end.small().unwrap_or(-1), step)))
    }),
    ("itertools", "takewhile", |vm, a, k| { vm.arity("takewhile", a, 2, 2, k, &[])?; let it = iter_arg(vm, a, 1)?; Ok(Val::iter(It::TakeWhile(a[0].clone(), it, true))) }), ("itertools", "dropwhile", |vm, a, k| { vm.arity("dropwhile", a, 2, 2, k, &[])?; let it = iter_arg(vm, a, 1)?; Ok(Val::iter(It::DropWhile(a[0].clone(), it, false))) }),
    ("itertools", "accumulate", |vm, a, k| { let (a, k) = vm.lead("accumulate", a, k, &[s::iterable, s::func])?; let (a, k) = (&a[..], &k[..]); vm.arity("accumulate", a, 1, 2, k, &[s::func, s::initial])?; let it = iter_arg(vm, a, 0)?; let f = a.get(1).or_else(|| kw_get(k, s::func)).cloned().unwrap_or(Val::None); let i = match kw_get(k, s::initial) { Some(v) if !v.is_none() => Val::tuple(vec![v.clone()]), _ => Val::Unbound }; Ok(Val::iter(It::Accumulate(f, it, i))) }),
    ("itertools", "pairwise", |vm, a, k| { vm.arity("pairwise", a, 1, 1, k, &[])?; let it = iter_arg(vm, a, 0)?; Ok(Val::iter(It::Pairwise(it, Val::Unbound))) }), ("itertools", "starmap", |vm, a, k| { vm.arity("starmap", a, 2, 2, k, &[])?; let it = iter_arg(vm, a, 1)?; Ok(Val::iter(It::StarMap(a[0].clone(), it))) }),
    ("itertools", "filterfalse", |vm, a, k| { vm.arity("filterfalse", a, 2, 2, k, &[])?; let it = iter_arg(vm, a, 1)?; Ok(Val::iter(It::FilterFalse(a[0].clone(), it))) }), ("itertools", "compress", |vm, a, k| { let (a, k) = vm.lead("compress", a, k, &[s::data, s::selectors])?; let (a, k) = (&a[..], &k[..]); vm.arity("compress", a, 2, 2, k, &[])?; let (x, y) = (iter_arg(vm, a, 0)?, iter_arg(vm, a, 1)?); Ok(Val::iter(It::Compress(x, y))) }),
    ("itertools", "zip_longest", |vm, a, k| { let mut v = vec![]; for i in 0..a.len() { v.push(iter_arg(vm, a, i)?) } let f = kw_get(k, s::fillvalue).cloned().unwrap_or(Val::None); Ok(Val::iter(It::ZipLongest(v, f))) }),
    ("itertools", "product", |vm, a, k| { let n = count_arg(vm, kw_get(k, s::repeat), 1)?; if n < 0 { return vm.value_err("repeat argument cannot be negative") } let mut p = vec![]; for x in a { p.push(pool(vm, std::slice::from_ref(x))?) } vm.room(p.len().saturating_mul(crate::val::us(n)).saturating_mul(16))?; let mut all = vec![]; if !p.is_empty() { for _ in 0..n { all.extend(p.iter().cloned()) } } let z = vec![0; all.len()]; Ok(Val::iter(It::Product(all, z, 0))) }),
    ("itertools", "permutations", |vm, a, k| { let (a, k) = vm.lead("permutations", a, k, &[s::iterable, s::r])?; let (a, k) = (&a[..], &k[..]); vm.arity("permutations", a, 1, 2, k, &[s::r])?; let p = pool(vm, a)?; let n = p.len(); let r = count_arg(vm, a.get(1).or_else(|| kw_get(k, s::r)), n as i64)?; if r < 0 { return vm.value_err("r must be non-negative") } let r = r as usize; vm.room(r.saturating_mul(8))?; let cyc = (0..r).map(|i| n.saturating_sub(i)).collect(); Ok(Val::iter(It::Perms(p, (0..n).collect(), cyc, r, 0))) }),
    ("itertools", "combinations", |vm, a, k| { let (a, k) = vm.lead("combinations", a, k, &[s::iterable, s::r])?; let (a, k) = (&a[..], &k[..]); vm.arity("combinations", a, 2, 2, k, &[s::r])?; let p = pool(vm, a)?; let r = count_arg(vm, a.get(1).or_else(|| kw_get(k, s::r)), 0)?; if r < 0 { return vm.value_err("r must be non-negative") } vm.room(crate::val::us(r).saturating_mul(8))?; Ok(Val::iter(It::Combs(p, (0..r as usize).collect(), 0, false))) }),
    ("itertools", "combinations_with_replacement", |vm, a, k| { let (a, k) = vm.lead("combinations_with_replacement", a, k, &[s::iterable, s::r])?; let (a, k) = (&a[..], &k[..]); vm.arity("combinations_with_replacement", a, 2, 2, k, &[s::r])?; let p = pool(vm, a)?; let r = count_arg(vm, a.get(1).or_else(|| kw_get(k, s::r)), 0)?; if r < 0 { return vm.value_err("r must be non-negative") } vm.room(crate::val::us(r).saturating_mul(8))?; Ok(Val::iter(It::Combs(p, vec![0; r as usize], 0, true))) }),
    ("itertools", "tee", |vm, a, k| { vm.arity("tee", a, 1, 2, k, &[s::n])?; let n = count_arg(vm, a.get(1), 2)?; if n < 0 { return vm.value_err("n must be >= 0") } vm.room(crate::val::us(n).saturating_mul(64))?; let it = iter_arg(vm, a, 0)?; let t = Rc::new(TeeObj { it, buf: Default::default(), base: Default::default() }); Ok(Val::tuple((0..n).map(|_| Val::iter(It::Tee(t.clone(), 0))).collect())) }),
    // heapq, bisect, copy
    ("heapq", "heappush", |vm, a, k| { vm.arity("heappush", a, 2, 2, k, &[])?; let l = heap(vm, &a[0])?; l.note(&a[1]); with_heap(vm, &l, |vm, h| { h.push(a[1].clone()); let n = h.len(); sift_down(vm, h, 0, n - 1) })?; Ok(Val::None) }),
    ("heapq", "heappop", |vm, a, k| { vm.arity("heappop", a, 1, 1, k, &[])?; let l = heap(vm, &a[0])?; heap_pop(vm, &l) }),
    ("heapq", "heapify", |vm, a, k| { vm.arity("heapify", a, 1, 1, k, &[])?; let l = heap(vm, &a[0])?; with_heap(vm, &l, |vm, h| { for i in (0..h.len() / 2).rev() { sift_up(vm, h, i)? } Ok(()) })?; Ok(Val::None) }),
    ("heapq", "heapreplace", |vm, a, k| { vm.arity("heapreplace", a, 2, 2, k, &[])?; let l = heap(vm, &a[0])?; if l.v.borrow().is_empty() { return vm.err(s::IndexError, "index out of range") } l.note(&a[1]); with_heap(vm, &l, |vm, h| { let t = std::mem::replace(&mut h[0], a[1].clone()); sift_up(vm, h, 0)?; Ok(t) }) }),
    ("heapq", "heappushpop", |vm, a, k| { vm.arity("heappushpop", a, 2, 2, k, &[])?; let l = heap(vm, &a[0])?; let top = l.v.borrow().first().cloned(); match top { Some(t) if vm.lt(&t, &a[1])? => { l.note(&a[1]); with_heap(vm, &l, |vm, h| { let t = std::mem::replace(&mut h[0], a[1].clone()); sift_up(vm, h, 0)?; Ok(t) }) } _ => Ok(a[1].clone()) } }),
    ("bisect", "bisect_left", |vm, a, k| bisect(vm, a, k, false, false)), ("bisect", "bisect_right", |vm, a, k| bisect(vm, a, k, true, false)), ("bisect", "bisect", |vm, a, k| bisect(vm, a, k, true, false)),
    ("bisect", "insort_left", |vm, a, k| bisect(vm, a, k, false, true)), ("bisect", "insort_right", |vm, a, k| bisect(vm, a, k, true, true)), ("bisect", "insort", |vm, a, k| bisect(vm, a, k, true, true)),
    ("copy", "copy", |vm, a, k| { vm.arity("copy", a, 1, 1, k, &[])?; copy(vm, &a[0]) }),
    ("copy", "deepcopy", |vm, a, k| { let (a, k) = vm.lead("deepcopy", a, k, &[s::x, s::memo])?; let (a, k) = (&a[..], &k[..]); vm.arity("deepcopy", a, 1, 2, k, &[s::memo])?; let m = match a.get(1).or_else(|| kw_get(k, s::memo)) { Some(m @ Val::Dict(_)) => m.clone(), _ => Val::dict(Table::default()) }; deepcopy(vm, &a[0], &m) }),
    // hashes and encodings
    ("hashlib", "md5", |vm, a, _| new_hash(vm, "md5", a)), ("hashlib", "sha1", |vm, a, _| new_hash(vm, "sha1", a)), ("hashlib", "sha224", |vm, a, _| new_hash(vm, "sha224", a)), ("hashlib", "sha256", |vm, a, _| new_hash(vm, "sha256", a)),
    ("hashlib", "sha384", |vm, a, _| new_hash(vm, "sha384", a)), ("hashlib", "sha512", |vm, a, _| new_hash(vm, "sha512", a)),
    ("hashlib", "sha3_224", |vm, a, _| new_hash(vm, "sha3_224", a)), ("hashlib", "sha3_256", |vm, a, _| new_hash(vm, "sha3_256", a)), ("hashlib", "sha3_384", |vm, a, _| new_hash(vm, "sha3_384", a)), ("hashlib", "sha3_512", |vm, a, _| new_hash(vm, "sha3_512", a)),
    ("hashlib", "blake2b", blake2b), ("hashlib", "pbkdf2_hmac", pbkdf2),
    ("hashlib", "new", |vm, a, _| { need(vm, a, 1, "new")?; { let n = vm.want_str(&a[0], "name")?.s.to_lowercase().replace('-', ""); if n.starts_with("sha3_") || n == "blake2b" { let n = vm.want_str(&a[0], "name")?.s.to_lowercase(); if HASHES.contains(&n.as_str()) { return new_hash(vm, &n, &a[1..]) } } else if !HASHES.contains(&n.as_str()) { return vm.value_err(format!("unsupported hash type {n}")) } new_hash(vm, &n, &a[1..]) } }),
    ("base64", "b64encode", |vm, a, _| { let b = raw(vm, a.first())?; vm.room(b.len() * 4 / 3)?; let mut o = b64_encode(&b); if let Some(x) = a.get(1).and_then(|v| vm.bytes_of(v)) { for c in &mut o { if *c == b'+' { *c = x[0] } else if *c == b'/' { *c = x[1] } } } Ok(Val::bytes(o)) }), ("base64", "standard_b64encode", |vm, a, _| { let b = raw(vm, a.first())?; Ok(Val::bytes(b64_encode(&b))) }),
    ("base64", "urlsafe_b64encode", |vm, a, _| { let b = raw(vm, a.first())?; Ok(Val::bytes(b64_encode(&b).into_iter().map(|c| match c { b'+' => b'-', b'/' => b'_', c => c }).collect())) }), ("base64", "encodebytes", |vm, a, _| { let b = raw(vm, a.first())?; let mut o = vec![]; for c in b.chunks(57) { o.extend(b64_encode(c)); o.push(b'\n') } Ok(Val::bytes(o)) }),
    ("base64", "b64decode", |vm, a, k| { let b = raw_or_ascii(vm, a.first())?; let strict = match kw_get(k, s::validate) { Some(v) => vm.truth(v)?, None => false }; if strict && b.iter().any(|c| !B64.contains(c) && *c != b'=') { let c = import_name(vm, "binascii", "Error")?; let e = vm.call(&c, &[Val::str("Only base64 data is allowed")], NO_KW)?; return Err(Box::new(Er::Exc(e))) } b64_decode(vm, &b).map(Val::bytes) }), ("base64", "standard_b64decode", |vm, a, _| { let b = raw_or_ascii(vm, a.first())?; b64_decode(vm, &b).map(Val::bytes) }),
    ("base64", "urlsafe_b64decode", |vm, a, _| { let b: Vec<u8> = raw_or_ascii(vm, a.first())?.into_iter().map(|c| match c { b'-' => b'+', b'_' => b'/', c => c }).collect(); b64_decode(vm, &b).map(Val::bytes) }), ("base64", "decodebytes", |vm, a, _| { let b = raw(vm, a.first())?; b64_decode(vm, &b).map(Val::bytes) }),
    ("base64", "b16encode", |vm, a, _| { let b = raw(vm, a.first())?; Ok(Val::bytes(b.iter().flat_map(|c| format!("{c:02X}").into_bytes()).collect())) }),
    ("base64", "b16decode", |vm, a, _| { let b = raw_or_ascii(vm, a.first())?; let t = String::from_utf8_lossy(&b).into_owned(); let c = Val::Class(crate::obj::builtin_class(s::bytes)); vm.method(&c, s::fromhex, &[Val::string(t)]) }),
    ("base64", "b32encode", |vm, a, _| { let b = raw(vm, a.first())?; let al = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"; let mut o = vec![]; for c in b.chunks(5) { let mut n = 0u64; for i in 0..5 { n = n << 8 | *c.get(i).unwrap_or(&0) as u64 } let k = (c.len() * 8).div_ceil(5); for i in 0..8 { o.push(if i < k { al[(n >> (35 - 5 * i) & 31) as usize] } else { b'=' }) } } Ok(Val::bytes(o)) }),
    ("base64", "b32decode", |vm, a, _| { let b = raw_or_ascii(vm, a.first())?; let (mut o, mut n, mut k) = (vec![], 0u64, 0); for c in b.iter().filter(|c| **c != b'=') { let v = match c { b'A'..=b'Z' => c - b'A', b'2'..=b'7' => c - b'2' + 26, _ => { let c = import_name(vm, "binascii", "Error")?; let e = vm.call(&c, &[Val::str("Non-base32 digit found")], NO_KW)?; return Err(Box::new(Er::Exc(e))) } }; n = n << 5 | v as u64; k += 5; if k >= 8 { k -= 8; o.push((n >> k) as u8); n &= (1 << k) - 1 } } Ok(Val::bytes(o)) }),
    ("binascii", "hexlify", |vm, a, kw| hexlify(vm, a, kw)), ("binascii", "b2a_hex", |vm, a, kw| hexlify(vm, a, kw)),
    ("binascii", "unhexlify", |vm, a, _| unhexlify(vm, a)), ("binascii", "a2b_hex", |vm, a, _| unhexlify(vm, a)),
    ("binascii", "crc32", |vm, a, _| { let b = raw(vm, a.first())?; vm.tick(b.len() as u64 / 4)?; let st = count_arg(vm, a.get(1), 0)?; Ok(Val::Int(digest::crc32(st as u32, &b) as i64)) }), ("binascii", "b2a_base64", |vm, a, _| { let b = raw(vm, a.first())?; let mut o = b64_encode(&b); o.push(b'\n'); Ok(Val::bytes(o)) }), ("binascii", "a2b_base64", |vm, a, _| { let b = raw_or_ascii(vm, a.first())?; b64_decode(vm, &b).map(Val::bytes) }),
    // time
    ("time", "time", |vm, _, _| Ok(Val::float(clock(vm, true)?))), ("time", "time_ns", |vm, _, _| Ok(Val::Int((clock(vm, true)? * 1e9) as i64))), ("time", "perf_counter", |vm, _, _| Ok(Val::float(clock(vm, false)?))), ("time", "perf_counter_ns", |vm, _, _| Ok(Val::Int((clock(vm, false)? * 1e9) as i64))),
    ("time", "monotonic", |vm, _, _| Ok(Val::float(clock(vm, false)?))), ("time", "monotonic_ns", |vm, _, _| Ok(Val::Int((clock(vm, false)? * 1e9) as i64))), ("time", "process_time", |vm, _, _| Ok(Val::float(clock(vm, false)?))), ("time", "process_time_ns", |vm, _, _| Ok(Val::Int((clock(vm, false)? * 1e9) as i64))), ("time", "thread_time", |vm, _, _| Ok(Val::float(clock(vm, false)?))),
    ("time", "sleep", |vm, a, k| { vm.arity("sleep", a, 1, 1, k, &[])?; let t = vm.to_f64(&a[0])?; if t < 0.0 { return vm.value_err("sleep length must be non-negative") } match vm.host.sleep(t) { Ok(()) => Ok(Val::None), Err(f) => vm.fault(f, None) } }),
    // re
    ("re", "compile", |vm, a, k| { let (a, k) = vm.lead("compile", a, k, &[s::pattern, s::flags])?; let (a, k) = (&a[..], &k[..]); vm.arity("compile", a, 1, 2, k, &[s::flags])?; let f = count_arg(vm, a.get(1).or_else(|| kw_get(k, s::flags)), 0)?; if f != 0 && matches!(&a[0], Val::Other(_)) { return vm.value_err("cannot process flags argument with a compiled pattern") } Ok(Val::Other(vm.cached_regex(&a[0], f)?)) }),
    ("re", "search", |vm, a, k| re_call(vm, a, k, s::search)), ("re", "match", |vm, a, k| re_call(vm, a, k, s::match_)), ("re", "fullmatch", |vm, a, k| re_call(vm, a, k, s::fullmatch)), ("re", "findall", |vm, a, k| re_call(vm, a, k, s::findall)), ("re", "finditer", |vm, a, k| re_call(vm, a, k, s::finditer)),
    ("re", "sub", |vm, a, k| re_call(vm, a, k, s::sub)), ("re", "subn", |vm, a, k| re_call(vm, a, k, s::subn)), ("re", "split", |vm, a, k| re_call(vm, a, k, s::split)), ("re", "purge", |vm, _, _| { vm.st.regexes.clear(); Ok(Val::None) }),
    ("re", "escape", |vm, a, k| { vm.arity("escape", a, 1, 1, k, &[])?; let (t, bytes) = match a[0].as_str() { Some(t) => (t.s.clone(), false), None => match vm.bytes_of(&a[0]) { Some(b) => (b.iter().map(|c| *c as char).collect(), true), None => return vm.type_err("expected str or bytes-like object") } }; vm.room(t.len() * 2)?; let mut o = String::with_capacity(t.len() + 8); for c in t.chars() { if "()[]{}?*+-|^$\\.&~# \t\n\r\x0b\x0c".contains(c) { o.push('\\') } o.push(c) } Ok(crate::types::re_value(&o, bytes)) }),
    // sys and os
    ("sys", "exit", |vm, a, _| Err(crate::builtins::system_exit(vm, a))), ("sys", "getrecursionlimit", |vm, _, _| Ok(Val::Int(vm.st.limit as i64))),
    ("sys", "setrecursionlimit", |vm, a, _| { need(vm, a, 1, "setrecursionlimit")?; { let n = vm.index(&a[0])?; if n < 1 { return vm.value_err("recursion limit must be greater or equal than 1") } vm.st.limit = n.min(1_000_000) as usize; Ok(Val::None) } }), ("sys", "getsizeof", |vm, a, _| { need(vm, a, 1, "getsizeof")?; Ok(Val::Int(getsizeof(vm, &a[0])?)) }),
    // (the text of the program, for proofs of its own functions; nothing when earlier turns belong to it)
    ("sys", "intern", |vm, a, _| { need(vm, a, 1, "intern")?; Ok(a[0].clone()) }), ("sys", "getdefaultencoding", |_, _, _| Ok(Val::str("utf-8"))), ("sys", "getfilesystemencoding", |_, _, _| Ok(Val::str("utf-8"))), ("sys", "getrefcount", |_, _, _| Ok(Val::Int(2))), ("sys", "_source", |vm, _, _| { let t = if vm.st.sources.len() > 1 { String::new() } else { vm.st.source.clone() }; Ok(Val::string(t)) }), ("sys", "set_int_max_str_digits", |vm, a, k| { let v = match a.first().or_else(|| kw_get(k, s::maxdigits)) { Some(v) => vm.index(v)?, None => return vm.type_err("set_int_max_str_digits() missing required argument 'maxdigits'") }; if v != 0 && !(640..=i32::MAX as i64).contains(&v) { return vm.value_err("maxdigits must be 0 or larger than 640") } vm.st.max_digits = v as usize; Ok(Val::None) }), ("sys", "get_int_max_str_digits", |vm, _, _| Ok(Val::Int(vm.st.max_digits as i64))),
    ("sys", "settrace", |_, _, _| Ok(Val::None)), ("sys", "gettrace", |_, _, _| Ok(Val::None)), ("sys", "is_finalizing", |_, _, _| Ok(Val::Bool(Flag::F))), ("sys", "getswitchinterval", |_, _, _| Ok(Val::float(0.005))),
    ("os", "getcwd", |vm, _, _| if sandbox::policy().is_some_and(|p| !p.filesystem) { Ok(Val::str(&vm.st.cwd.clone())) } else { legacy(vm, "os.getcwd", &[], &[]) }), ("os", "listdir", |vm, a, _| listdir(vm, a)), ("os", "chdir", |vm, a, _| chdir(vm, a)), ("os", "getpid", |_, _, _| Ok(Val::Int(1))), ("os", "cpu_count", |_, _, _| Ok(Val::Int(1))),
    ("os", "urandom", |vm, a, _| { need(vm, a, 1, "urandom")?; { let n = crate::val::us(vm.index(&a[0])?.max(0)); vm.room(n)?; vm.st.urandom = vm.st.urandom.wrapping_add(1); let mut m = if sandbox::deterministic() { crate::mt::Mt::seed_int(&BigInt::from_u64(vm.st.seed ^ vm.st.urandom.wrapping_mul(0x9e37_79b9_7f4a_7c15))) } else { rng_seed(vm, None)? }; Ok(Val::bytes((0..n).map(|_| m.next_u32() as u8).collect())) } }),
    ("os", "remove", |vm, a, _| { need(vm, a, 1, "remove")?; fs_change(vm, "os.remove", &a[..1]) }), ("os", "unlink", |vm, a, _| { need(vm, a, 1, "unlink")?; fs_change(vm, "os.remove", &a[..1]) }), ("os", "rename", |vm, a, _| { need(vm, a, 2, "rename")?; fs_change(vm, "os.rename", &a[..2]) }), ("os", "replace", |vm, a, _| { need(vm, a, 2, "replace")?; fs_change(vm, "os.rename", &a[..2]) }), ("os", "_mkdir", |vm, a, _| { need(vm, a, 1, "_mkdir")?; fs_change(vm, "os.makedirs", &a[..1]) }), ("os", "rmdir", |vm, a, _| { need(vm, a, 1, "rmdir")?; fs_change(vm, "os.rmdir", &a[..1]) }),
    ("os", "mkdir", |vm, a, _| { need(vm, a, 1, "mkdir")?; { let p = path_of(vm, &a[0])?; let (f, d, _) = stat(vm, "os.path.exists", &p)?; if f || d { return Err(vm.os_error(s::FileExistsError, 17, "File exists", &p)) } fs_change(vm, "os.makedirs", &a[..1]) } }),
    ("os", "system", |vm, a, _| { need(vm, a, 1, "system")?; { let c = vm.want_str(&a[0], "command")?; if let Err(f) = sandbox::require(Capability::Subprocess, &format!("os.system {}", c.s)) { return vm.fault(f, None) } vm.err(s::NotImplementedError, "os.system is not available; use subprocess.run") } }), ("os", "popen", |vm, a, _| { need(vm, a, 1, "popen")?; { let c = vm.want_str(&a[0], "command")?; if let Err(f) = sandbox::require(Capability::Subprocess, &format!("os.popen {}", c.s)) { return vm.fault(f, None) } vm.err(s::NotImplementedError, "os.popen is not available; use subprocess.run") } }),
    // library code asks for a variable this way: no fault when the program may not read the environment
    ("os", "_env", |vm, a, _| { need(vm, a, 1, "_env")?; let k = vm.want_str(&a[0], "key")?; let v = if sandbox::policy().is_none_or(|p| p.env) && !k.s.contains(['=', '\0']) { std::env::var(&k.s).ok() } else { None }; Ok(v.map_or(Val::None, Val::string)) }),
    ("os", "_exit", |vm, a, _| { let e = vm.exc(s::SystemExit, a.to_vec()); Err(Box::new(Er::Exc(e))) }),
    ("os", "_stat", |vm, a, _| { need(vm, a, 2, "_stat")?; { let n = vm.want_str(&a[0], "name")?; let p = path_of(vm, &a[1])?; let name = match n.s.as_str() { "os.path.isfile" => "os.path.isfile", "os.path.isdir" => "os.path.isdir", "os.path.getsize" => "os.path.getsize", _ => "os.path.exists" }; let (f, d, z) = stat(vm, name, &p)?; Ok(Val::tuple(vec![Val::bool(f), Val::bool(d), Val::Int(z as i64)])) } }), ("os", "_path", |vm, a, _| { need(vm, a, 1, "_path")?; Ok(Val::string(path_of(vm, &a[0])?)) }),
    ("_legacy", "call", |vm, a, k| { need(vm, a, 1, "call")?; { let n = vm.want_str(&a[0], "name")?; let mut args = vec![]; for x in &a[1..] { args.push(crate::conv::to_value(vm, x)?) } let mut kws = vec![]; for (k, x) in k { kws.push((vm.nm(*k).to_string(), crate::conv::to_value(vm, x)?)) } legacy(vm, &n.s, &args, &kws) } }),
    ("_legacy", "require", |vm, a, _| { need(vm, a, 2, "require")?; { let n = vm.want_str(&a[0], "name")?; let w = vm.want_str(&a[1], "what")?; let c = match n.s.as_str() { "filesystem" => Capability::Filesystem, "env" => Capability::Env, "subprocess" => Capability::Subprocess, "network" => Capability::Network, "threads" => Capability::Threads, _ => Capability::Native }; match sandbox::require(c, &w.s) { Ok(()) => Ok(Val::None), Err(f) => vm.fault(f, None) } } }),
    ("_traceback", "entries", |vm, a, _| { let (e, at) = match a.first() { Some(Val::Other(o)) => match &o.o { Other::Traceback(e, at) => (Some(e), *at), _ => (None, 0) }, e => (e, 0) }; let Some(Val::Inst(i)) = e else { return Ok(Val::list(vec![])) }; let Load::Exc(d) = &i.load else { return Ok(Val::list(vec![])) }; let tb = d.borrow().tb.clone(); Ok(Val::list(tb.into_iter().rev().skip(at).map(|(n, l, m)| { let f = vm.st.file_of(m); Val::tuple(vec![Val::string(f), Val::Int(l as i64), Val::Str(n)]) }).collect())) }),
    ("_traceback", "source_line", |vm, a, _| { need(vm, a, 1, "source_line")?; { let n = vm.index(&a[0])?; let f = a.get(1).and_then(|f| f.as_str()).map_or("main.py".to_string(), |f| f.s.clone()); let t = vm.st.line_of(&f, n.max(0) as usize).to_string(); Ok(Val::string(t)) } }),
    ("_traceback", "source", |vm, a, _| { need(vm, a, 1, "source")?; let f = vm.want_str(&a[0], "filename")?; let t = vm.st.source_of(&f.s).to_string(); vm.tick(t.len() as u64 / 64)?; Ok(Val::string(t)) }),
    // the function and line of the closest frame outside `logging`
    ("_traceback", "caller", |vm, a, _| {
        // `caller(skip="logging", depth=1)`: the line in the depth-th frame outside the module `skip`
        let skip = match a.first().and_then(|v| v.as_str()) { Some(t) => t.s.clone(), None => "logging".to_string() };
        let depth = count_arg(vm, a.get(1), 1)?.max(1) as usize;
        let found = vm.frames.iter().rev().filter(|f| vm.st.mods.get(f.code.module as usize).is_some_and(|m| m.name != skip)).nth(depth - 1).map(|f| {
            let c = f.code.code();
            let name = if f.code.idx == f.code.unit.main { "<module>".to_string() } else { c.name_text(&vm.st.names).to_string() };
            (name, c.lines.get(f.pc.saturating_sub(1)).map_or(0, |l| l.0))
        });
        let (name, line) = found.unwrap_or_else(|| ("<module>".to_string(), 0));
        Ok(Val::tuple(vec![Val::string(name), Val::Int(line as i64)]))
    }),
    ("gc", "_memory", |_, _, _| { let peak = sandbox::current().map_or(0, |c| c.usage().memory_peak_bytes); Ok(Val::tuple(vec![Val::Int(sandbox::live_bytes() as i64), Val::Int(peak as i64)])) }),
    ("sys", "_profile", |vm, a, _| { need(vm, a, 1, "_profile")?; let on = vm.truth(&a[0])?; profile(vm, on) }),
    ("gc", "collect", |vm, _, _| { vm.finalize()?; Ok(Val::Int(0)) }), ("gc", "disable", |_, _, _| Ok(Val::None)), ("gc", "enable", |_, _, _| Ok(Val::None)), ("gc", "isenabled", |_, _, _| Ok(Val::Bool(Flag::T))), ("gc", "get_objects", |_, _, _| Ok(Val::list(vec![]))),
    ("keyword", "issoftkeyword", |_, a, _| Ok(Val::bool(a.first().and_then(|v| v.as_str()).is_some_and(|t| matches!(t.s.as_str(), "_" | "case" | "match" | "type"))))),
    ("keyword", "iskeyword", |_, a, _| Ok(Val::bool(a.first().and_then(|v| v.as_str()).and_then(|t| crate::sym::known(&t.s)).is_some_and(crate::sym::is_keyword)))),
    ("importlib", "import_module", |vm, a, _| { need(vm, a, 1, "import_module")?; { let n = vm.want_str(&a[0], "name")?; vm.import(&n.s, 0, false, 0) } }), ("importlib", "reload", |vm, a, _| { need(vm, a, 1, "reload")?; Ok(a[0].clone()) }),
    // rows without quotes or escapes; None: the Python code does it
    ("_csv", "split", |vm, a, _| {
        let [Val::Str(line), Val::Str(by)] = a else { return Ok(Val::None) };
        let t = line.s.strip_suffix("\r\n").or_else(|| line.s.strip_suffix(['\n', '\r'])).unwrap_or(&line.s);
        if t.contains(['\n', '\r']) || by.s.is_empty() { return Ok(Val::None) }
        if t.is_empty() { return Ok(Val::list(vec![])) }
        let mut v = vec![];
        for x in t.split(&*by.s) { vm.room(x.len() + 64)?; v.push(Val::str(x)) }
        vm.tick(v.len() as u64 + t.len() as u64 / 32)?;
        Ok(Val::list(v))
    }),
    // one record of a line of a reader; None: the Python code does it (several lines, errors, other modes)
    ("_csv", "parse", |vm, a, _| csv_parse(vm, a)),
    // the next record of a reader (None at the end); the state is a list made by csv.py
    ("_csv", "next_row", |vm, a, _| { let [st] = a else { return Ok(Val::None) }; Ok(csv_record(vm, st)?.unwrap_or(Val::None)) }),
    // the next row of a DictReader (None at the end)
    ("_csv", "next_dict", |vm, a, _| { let [st] = a else { return Ok(Val::None) }; csv_next_dict(vm, st) }),
    // a row of a DictReader; None: the Python code does it (empty row)
    ("_csv", "dict_row", |vm, a, _| csv_dict_row(vm, a)),
    ("_csv", "join", |vm, a, _| {
        let [row, Val::Str(by), Val::Str(q), Val::Str(end)] = a else { return Ok(Val::None) };
        let held;
        let vals: &[Val] = match row { Val::List(l) => { held = l.v.borrow().clone(); &held }, Val::Tuple(t) => &t.v, _ => return Ok(Val::None) };
        let mut o = String::new();
        for (i, v) in vals.iter().enumerate() {
            if i > 0 { o.push_str(&by.s) }
            let at = o.len();
            match v {
                Val::Str(t) => {
                    vm.room(o.len() + t.s.len())?;
                    if t.s.contains(&*q.s) { return Ok(Val::None) }
                    let quote = t.s.contains(&*by.s) || t.s.contains(['\r', '\n']) || t.s.contains(|c| end.s.contains(c));
                    if quote { o.push_str(&q.s) }
                    o.push_str(&t.s);
                    if quote { o.push_str(&q.s) }
                    vm.tick(t.s.len() as u64 / 16)?;
                }
                Val::Int(n) => crate::vm::push_int(&mut o, *n),
                Val::Float(x) => o.push_str(&crate::numfmt::float_repr(x.get())),
                Val::None => {}
                _ => return Ok(Val::None),
            }
            // a number that holds the delimiter or the quote
            if !matches!(v, Val::Str(_) | Val::None) && (o[at..].contains(&*by.s) || o[at..].contains(&*q.s) || o[at..].contains(|c| end.s.contains(c))) { return Ok(Val::None) }
        }
        vm.tick(vals.len() as u64 * 2)?;
        if vals.len() == 1 && o.is_empty() { o = format!("{0}{0}", q.s) }
        o.push_str(&end.s);
        Ok(Val::string(o))
    }),
    ("_abc", "init", |vm, a, _| { let [Val::Class(c)] = a else { return Ok(Val::None) }; vm.abc_init(c)?; Ok(Val::None) }),
    ("_abc", "names", |vm, a, _| { let [Val::Class(c)] = a else { return Ok(Val::None) }; vm.abstract_names(c) }),
    ("_abc", "check", |vm, a, _| match a {
        [Val::Class(c), Val::Class(k)] => Ok(Val::bool(vm.nested(|vm| vm.abc_check(c, k))?)),
        _ => vm.type_err("issubclass() arg 1 must be a class"),
    }),
    // calendar arithmetic of `datetime`; None: the Python code does it (and gives the error)
    ("_datetime", "ymd2ord", |_, a, _| Ok(match dt_ints::<3>(a) { Some([y, m, d]) if (0..=10_000).contains(&y) && (1..=12).contains(&m) => Val::Int(ymd2ord(y, m, d)), _ => Val::None })),
    ("_datetime", "ord2ymd", |_, a, _| Ok(match dt_ints::<1>(a) { Some([n]) if (-4_000_000..=8_000_000).contains(&n) => dt_tuple(&ord2ymd(n)), _ => Val::None })),
    ("_datetime", "valid", |_, a, _| Ok(Val::bool(dt_ints::<7>(a).is_some_and(|f| dt_valid(&f))))),
    // `delta(cls, days, seconds, ..)`: a new `timedelta`
    ("_datetime", "delta", |vm, a, _| {
        const F: [i64; 7] = [86_400_000_000, 1_000_000, 1, 1_000, 60_000_000, 3_600_000_000, 604_800_000_000];
        let Some((Val::Class(c), Some(v))) = a.split_first().map(|(c, a)| (c, dt_ints::<7>(a))) else { return Ok(Val::None) };
        let Some(us) = v.iter().zip(F).try_fold(0i64, |t, (x, f)| t.checked_add(x.checked_mul(f)?)) else { return Ok(Val::None) };
        Ok(dt_span(vm, c, us))
    }),
    ("_datetime", "span", |vm, a, _| Ok(match a { [Val::Class(c), Val::Int(us)] => dt_span(vm, c, *us), _ => Val::None })),
    ("_datetime", "micros", |_, a, _| Ok(match dt_ints::<7>(a) { Some(f) if dt_valid(&f) => Val::Int(dt_micros(&f)), _ => Val::None })),
    ("_datetime", "split", |_, a, _| Ok(dt_ints::<1>(a).and_then(|[us]| dt_split(us)).map_or(Val::None, |f| dt_tuple(&f)))),
    // `shift(datetime, us)`: the same kind of object, `us` later
    ("_datetime", "shift", |_, a, _| {
        let [Val::Inst(o), Val::Int(us)] = a else { return Ok(Val::None) };
        let attrs = o.attrs.borrow();
        let Attrs::Vec(old) = &*attrs else { return Ok(Val::None) };
        if old.len() != 9 { return Ok(Val::None) }
        let mut f = [0; 7];
        for (f, (_, v)) in f.iter_mut().zip(old) { let Val::Int(n) = v else { return Ok(Val::None) }; *f = *n }
        let Some(new) = dt_valid(&f).then(|| dt_micros(&f)).and_then(|t| dt_split(t.checked_add(*us)?)) else { return Ok(Val::None) };
        let mut out: Vec<_> = old.iter().zip(new).map(|((n, _), v)| (*n, Val::Int(v))).collect();
        out.extend([(old[7].0, old[7].1.clone()), (old[8].0, Val::Int(0))]);
        let new = InstObj::with(o.cls(), Attrs::Vec(out), Load::None);
        new.shape.set(o.shape.get());
        new.note(&old[7].1);
        Ok(Val::Inst(new))
    }),
    ("_datetime", "text", |_, a, _| {
        let (Some(f), Some(Val::Str(sep))) = (a.get(..7).and_then(dt_ints::<7>), a.get(7)) else { return Ok(Val::None) };
        if !dt_valid(&f) { return Ok(Val::None) }
        let mut o = String::with_capacity(32);
        for (n, w) in [(f[0], 4), (f[1], 2), (f[2], 2)] { if !o.is_empty() { o.push('-') } dt_digits(&mut o, n, w) }
        o.push_str(&sep.s);
        for (i, n) in f[3..6].iter().enumerate() { if i > 0 { o.push(':') } dt_digits(&mut o, *n, 2) }
        if f[6] != 0 { o.push('.'); dt_digits(&mut o, f[6], 6) }
        Ok(Val::string(o))
    }),
    // the usual forms: YYYY-MM-DD, and one character with HH:MM, HH:MM:SS or HH:MM:SS.ffffff after it
    ("_datetime", "parse", |_, a, _| Ok(match a { [Val::Str(t)] => dt_parse(t.s.as_bytes()).map_or(Val::None, |f| dt_tuple(&f)), _ => Val::None })),
    ("_ast", "parse_tree", |vm, a, k| {
        vm.arity("parse_tree", a, 2, 2, k, &[])?;
        let (t, mode) = (vm.want_str(&a[0], "parse() source")?, vm.want_str(&a[1], "parse() mode")?);
        vm.tick(t.s.len() as u64 * 8)?; vm.room(crate::val::us(t.s.len().saturating_mul(200) as u64))?;
        let src = t.s.to_string();
        let expression = &*mode.s == "eval";
        let parsed = if expression { crate::parse::parse_expression(&src, &mut vm.st.names).map(Err) } else { crate::parse::parse_tree(&src, &mut vm.st.names).map(Ok) };
        let parsed = match parsed { Ok(p) => p, Err(e) => return Err(crate::builtins::syntax_error(vm, e, &src)) };
        let mut tree = crate::parse::pyast::Tree { names: &vm.st.names, nodes: 0 };
        let out = match &parsed { Ok(body) => tree.body(body), Err(e) => tree.expr(e) };
        let nodes = tree.nodes;
        vm.tick(nodes * 4)?;
        Ok(out)
    }),
    ("_ast", "literal_eval", |vm, a, k| { vm.arity("literal_eval", a, 1, 1, k, &[])?; let t = vm.want_str(&a[0], "literal_eval() argument")?; vm.tick(t.s.len() as u64 * 4)?; let src = t.s.trim_matches([' ', '\t', '\n']).to_string(); let e = match crate::parse::parse_expression(&src, &mut vm.st.names) { Ok(e) => e, Err(e) => return Err(crate::builtins::syntax_error(vm, e, &src)) }; literal(vm, &e) }),
];
pub const MORE: &[&[(&str, &str, F)]] = &[OPS, crate::nd::FUNCS];

fn dt_ints<const N: usize>(a: &[Val]) -> Option<[i64; N]> {
    let mut o = [0; N];
    if a.len() != N { return None }
    for (o, v) in o.iter_mut().zip(a) { let Val::Int(n) = v else { return None }; *o = *n }
    Some(o)
}
fn dt_tuple(v: &[i64]) -> Val { Val::tuple(v.iter().map(|n| Val::Int(*n)).collect()) }
/// A `timedelta` of `us` microseconds, or None when it is out of range.
fn dt_span(vm: &mut Vm, c: &Rc<ClassObj>, us: i64) -> Val {
    if !(-999_999_999..=999_999_999).contains(&us.div_euclid(86_400_000_000)) || vm.flags(c).abstract_ || c.native != Bt::Object { return Val::None }
    let o = InstObj::new(c.clone(), Load::None);
    let n = vm.st.names.sym("_us");
    vm.set_own(&o, n, Val::Int(us));
    Val::Inst(o)
}
/// Microseconds from 0001-01-01 00:00 to a valid time, and back.
fn dt_micros(f: &[i64; 7]) -> i64 { ((ymd2ord(f[0], f[1], f[2]) - 1) * 86_400 + f[3] * 3600 + f[4] * 60 + f[5]) * 1_000_000 + f[6] }
fn dt_split(us: i64) -> Option<[i64; 7]> {
    let (days, rest) = (us.div_euclid(86_400_000_000), us.rem_euclid(86_400_000_000));
    if !(0..3_652_059).contains(&days) { return None }
    let [y, m, d] = ord2ymd(days + 1);
    let s = rest / 1_000_000;
    Some([y, m, d, s / 3600, s / 60 % 60, s % 60, rest % 1_000_000])
}
fn dt_leap(y: i64) -> bool { y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) }
/// Days before each month of a year without a leap day.
const DT_BEFORE: [i64; 13] = [0, 0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
fn dt_before_year(y: i64) -> i64 { let y = y - 1; y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) }
/// Day number of a date; 0001-01-01 is day 1.
fn ymd2ord(y: i64, m: i64, d: i64) -> i64 { dt_before_year(y) + DT_BEFORE[m as usize] + (m > 2 && dt_leap(y)) as i64 + d }
fn ord2ymd(n: i64) -> [i64; 3] {
    let mut y = ((n - 1) * 400).div_euclid(146_097) + 1;
    while dt_before_year(y + 1) < n { y += 1 }
    while dt_before_year(y) >= n { y -= 1 }
    let (rest, leap) = (n - dt_before_year(y), dt_leap(y));
    let before = |m: usize| DT_BEFORE[m] + (leap && m > 2) as i64;
    let mut m = 12;
    while before(m) >= rest { m -= 1 }
    [y, m as i64, rest - before(m)]
}
/// Year, month, day, hour, minute, second and microsecond of a possible time.
fn dt_valid(&[y, m, d, h, mi, s, us]: &[i64; 7]) -> bool {
    (1..=9999).contains(&y) && (1..=12).contains(&m)
        && d >= 1 && d <= match m { 2 => 28 + dt_leap(y) as i64, 4 | 6 | 9 | 11 => 30, _ => 31 }
        && (0..24).contains(&h) && (0..60).contains(&mi) && (0..60).contains(&s) && (0..1_000_000).contains(&us)
}
fn dt_digits(o: &mut String, n: i64, width: u32) {
    for i in (0..width).rev() { o.push((b'0' + (n / 10i64.pow(i) % 10) as u8) as char) }
}
fn dt_parse(t: &[u8]) -> Option<[i64; 7]> {
    let num = |at: usize, len: usize| t.get(at..at + len)?.iter().try_fold(0i64, |n, c| c.is_ascii_digit().then(|| n * 10 + (c - b'0') as i64));
    let is = |at: usize, c: u8| t.get(at) == Some(&c);
    if !is(4, b'-') || !is(7, b'-') { return None }
    let mut f = [num(0, 4)?, num(5, 2)?, num(8, 2)?, 0, 0, 0, 0];
    if t.len() > 10 {
        if !t[10].is_ascii() || !is(13, b':') { return None }
        f[3] = num(11, 2)?;
        f[4] = num(14, 2)?;
        if t.len() > 16 { if !is(16, b':') { return None } f[5] = num(17, 2)?; }
        if t.len() > 19 {
            let n = t.len() - 20;
            if !is(19, b'.') || !(1..=6).contains(&n) { return None }
            f[6] = num(20, n)? * 10i64.pow(6 - n as u32);
        }
    }
    dt_valid(&f).then_some(f)
}

/// `operator.length_hint`: the length, or what the object expects it to be.
fn length_hint(vm: &mut Vm, v: &Val, other: Option<&Val>) -> R<Val> {
    let r = vm.len(v);
    if let Some(n) = vm.catch(r, s::TypeError)? { return Ok(Val::Int(n as i64)) }
    let other = other.cloned().unwrap_or(Val::Int(0));
    let h = match v {
        Val::Iter(i) => match &*i.k.borrow() {
            It::List(l, i) => Val::Int(l.v.borrow().len().saturating_sub(*i) as i64),
            It::Tuple(t, i) => Val::Int(t.len().saturating_sub(*i) as i64),
            It::Range(_, _, n) => Val::Int(*n),
            It::Str(t, i) => Val::Int(t.s[(*i).min(t.s.len())..].chars().count() as i64),
            It::Bytes(b, i) => Val::Int(b.len().saturating_sub(*i) as i64),
            It::ListRev(_, i) => Val::Int(*i as i64),
            It::Set(x, i, _) => Val::Int({ let t = x.t.borrow(); let (mut n, mut at) = (0, *i); while let Some(j) = t.next(at) { n += 1; at = j + 1 } n }),
            It::Dict(d, i, ..) => Val::Int(d.d.borrow().e.iter().skip(*i).filter(|e| !e.k.unbound()).count() as i64),
            _ => return Ok(other),
        },
        _ => { let r = vm.call_dunder(v, s::__length_hint__, &[]); match vm.catch(r, s::TypeError)?.flatten() { None | Some(Val::NotImpl) => return Ok(other), Some(h) => h } }
    };
    match h.num() {
        Some(Num::I(n)) if n >= 0 => Ok(Val::Int(n)),
        Some(Num::I(_)) => vm.value_err("__length_hint__() should return >= 0"),
        Some(Num::B(_)) => vm.err(s::OverflowError, "Python int too large to convert to C ssize_t"),
        _ => { let t = vm.type_name(&h); vm.type_err(format!("__length_hint__ must be an integer, not {t}")) }
    }
}
