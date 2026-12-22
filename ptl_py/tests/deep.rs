//! Values nested thousands of levels deep, of every kind, through every kind of use, on a small
//! stack: each program ends (often with RecursionError), and none may crash the process.
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[global_allocator]
static METER: sandbox::TrackingAllocator = sandbox::TrackingAllocator;

/// Run `src` and give the fault code ("" for success).
fn run(src: &str, fuel: u64) -> String {
    let mut cfg = SandboxConfig::default();
    cfg.limits.fuel = Some(fuel);
    let mut host = SandboxHost::new(&cfg, VirtualFs::new());
    let _guard = sandbox::enter(cfg);
    let p = ptl_py::compile(src).unwrap_or_else(|e| panic!("{}: {src}", e.message));
    let o = ptl_py::run(&p, &mut host, &[], 1);
    o.failure.map_or(String::new(), |f| f.code.to_string())
}

const SETUP: &str = r#"import functools, itertools, collections, operator, copy, json, pickle, types
def deep(n, f, x):
    for _ in range(n): x = f(x)
    return x
N = 2500
class O:
    def __init__(self, v=None): self.v = v
def mk(x):
    e = ValueError(1); e.__cause__ = x if isinstance(x, Exception) else None; e.__context__ = e.__cause__; return e
def cellof(x):
    def f(): return x
    return f.__closure__[0]
def wr(x):
    def f(): pass
    f.__wrapped__ = x; return f
"#;
/// How one more level is put around `x`.
const LEVELS: &[&str] = &[
    r#"[x]"#,
    r#"(x,)"#,
    r#"{'a': x}"#,
    r#"frozenset([x])"#,
    r#"O(x)"#,
    r#"functools.partial(x)"#,
    r#"functools.partial(print, x)"#,
    r#"map(str, x)"#,
    r#"zip(x)"#,
    r#"reversed([x])"#,
    r#"enumerate(x)"#,
    r#"filter(None, x)"#,
    r#"(y for y in x)"#,
    r#"itertools.chain(x)"#,
    r#"itertools.islice(x, 5)"#,
    r#"itertools.tee(x)[0]"#,
    r#"itertools.cycle(x)"#,
    r#"itertools.starmap(print, x)"#,
    r#"itertools.groupby(x)"#,
    r#"itertools.accumulate(x)"#,
    r#"iter([x])"#,
    r#"list[x]"#,
    r#"staticmethod(x)"#,
    r#"classmethod(x)"#,
    r#"property(x)"#,
    r#"(lambda: x)"#,
    r#"(lambda y=x: y)"#,
    r#"functools.lru_cache(x) if callable(x) else x"#,
    r#"collections.deque([x])"#,
    r#"collections.defaultdict(None, a=x)"#,
    r#"slice(x)"#,
    r#"types.MethodType(print, x)"#,
    r#"ValueError(x)"#,
    r#"mk(x)"#,
    r#"types.SimpleNamespace(a=x)"#,
    r#"collections.OrderedDict(a=x)"#,
    r#"operator.itemgetter(x)"#,
    r#"operator.methodcaller("a", x)"#,
    r#"type("C", (), {"a": x})"#,
    r#"type("C", (x,), {}) if isinstance(x, type) else object"#,
    r#"types.MappingProxyType({"a": x})"#,
    r#"{"a": x}.items()"#,
    r#"(list[x] | None)"#,
    r#"ExceptionGroup("a", [x]) if isinstance(x, Exception) else ValueError(1)"#,
    r#"cellof(x)"#,
    r#"wr(x)"#,
    r#"map(x, [1]) if callable(x) else (lambda q: q)"#,
];
const USES: &[&str] = &[
    r#"x = None"#,
    r#"repr(x)"#,
    r#"str(x)"#,
    r#"hash(x)"#,
    r#"next(x)"#,
    r#"list(x)"#,
    r#"x()"#,
    r#"copy.deepcopy(x)"#,
    r#"copy.copy(x)"#,
    r#"json.dumps(x)"#,
    r#"pickle.dumps(x)"#,
    r#"bool(x)"#,
    r#"len(x)"#,
    r#"x.zzz"#,
    r#"x.zzz = 1"#,
    r#"x.__name__"#,
    r#"x.__doc__"#,
    r#"isinstance(1, x)"#,
    r#"isinstance(1, (x, int))"#,
    r#"issubclass(int, x)"#,
    r#"raise x"#,
    r#"x < x"#,
    r#"sorted([x, x])"#,
    r#"f"{x!r} {x!s} {x}""#,
    r#"dir(x)"#,
    r#"x"#,
    r#"x | x"#,
    r#"x[0]"#,
    r#"__import__("inspect").signature(x)"#,
    r#"__import__("pprint").pformat(x)"#,
    r#"vars(x)"#,
    r#"
try:
    1/0
except x: pass"#,
    r#"x.send(None)"#,
    r#"
with x: pass"#,
    r#"
for q in x: pass"#,
    r#"getattr(x, "__isabstractmethod__")"#,
    r#"__import__("inspect").unwrap(x)"#,
    r#"__import__("typing").get_type_hints(x)"#,
];

#[test]
fn deep_values_never_overflow_the_stack() {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..3 {
            // (2 MB is what Rust gives its threads)
            std::thread::Builder::new().stack_size(2 << 20).spawn_scoped(s, || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(level) = LEVELS.get(i / USES.len()) else { return };
                run(&format!("{SETUP}x = deep(N, lambda x: {level}, [1])\n{}\n", USES[i % USES.len()]), 200_000);
            }).unwrap();
        }
    });
}

#[test]
fn every_endless_loop_stops_on_the_budget() {
    let endless = "class G:\n    def __iter__(self): return self\n    def __next__(self): return self\n    def __getitem__(self, i): return i\nclass I:\n    def __getitem__(self, i): return i\ng = G()\nimport itertools as it, functools, collections\nn = 0\n";
    let mut bad = vec![];
    for tail in [
        "while True: pass", "while 1:\n    if n: break", "while True:\n    continue", "while True:\n    try: continue\n    finally: n = 0", "while True:\n    try: 1/0\n    except ZeroDivisionError: continue",
        "for x in g: pass", "for x in g:\n    if n: break\n    else: continue", "[x for x in g if n]", "{x for x in g if n}", "{x: 1 for x in g if n}", "list(x for x in g if n)", "[y for x in g for y in ()]", "[y for x in g if n for y in g if n]", "next(x for x in g if n)",
        "any(n for x in g)", "all(True for x in g)", "sum(0 for x in g)", "5 in g", "-5 in I()", "-5 in it.count()", "for x in it.count(): pass", "for x in it.repeat(1): pass", "for x in it.cycle([1]): pass", "next(filter(None, it.repeat(0)))", "next(it.dropwhile(lambda x: True, it.count()))", "next(it.filterfalse(None, it.repeat(1)))", "next(it.compress(it.count(), it.repeat(0)))", "next(it.chain.from_iterable(it.repeat(())))",
        "collections.deque(g, maxlen=0)", "min(it.repeat(1))", "''.join(it.repeat(''))", "dict(it.repeat((1, 1)))", "set(it.repeat(1))", "functools.reduce(lambda a, b: 0, it.count())", "a, *b = it.repeat(1)", "print(*it.repeat(1))", "g2 = (x for x in g if n)\nfor y in g2: pass", "iter(int, 1).__next__()\nfor x in iter(int, 1): pass", "for x in zip(g, g): pass", "for x in map(id, g): pass", "for x in enumerate(g): pass", "def f():\n    yield from g\nfor x in f(): pass", "x, y = it.tee(g)\nfor z in x: pass", "it.islice(g, 10**18, None).__next__()", "def f(): return f()\nwhile True:\n    try: f()\n    except RecursionError: pass", "match 1:\n    case _:\n        while True: pass", "import re\nre.match(r'(a*)*b', 'a' * 5000)", "10 ** 10 ** 10", "x = 7\nwhile True: x = x * x", "sorted(range(10**7), key=lambda x: 0)", "list(range(10**12))", "'a' * 10**12", "[0] * 10**12", "sum(range(10**12))", "max(range(10**12))",
        // the in-place and typed paths of the built-ins look at the budget too
        "it.islice(it.count(), 10**12, None).__next__()", "for x in it.islice(range(10**18), 10**12, 10**13): pass", "sum(it.cycle([1]))", "sum(it.count())", "for x in it.permutations(range(100)): pass", "for x in it.product(range(100), repeat=10): pass", "for x in it.combinations_with_replacement(range(100), 50): pass", "for x in it.chain.from_iterable(it.repeat(range(10**6))): pass", "a = 'x' * 10**6\nwhile True: [a, 'y' + a[1:]].count('z' + a[1:])", "a = 'x' * 10**6\nwhile True: max(a, a)\n", "s = '1' * 10**6\nwhile True:\n    try: float(s)\n    except OverflowError: pass", "[*range(10**12)]", "bytes(10**12)", "' '.center(10**12)", "'%1000000000000d' % 1", "f'{1:1000000000000}'", "1 << 10**12", "str(1 << 10**6)", "int('1' * 10**6)", "'a,' * 10**6 .__add__(1) if 0 else ('a' * 10**6).replace('a', 'b' * 10**6)",
    ] {
        let src = format!("{endless}{tail}\n");
        let t = Instant::now();
        let mut cfg = SandboxConfig::default();
        cfg.limits.fuel = Some(100_000);
        cfg.limits.memory_bytes = Some(64 << 20);
        let mut host = SandboxHost::new(&cfg, VirtualFs::new());
        let guard = sandbox::enter(cfg);
        let p = ptl_py::compile(&src).unwrap_or_else(|e| panic!("{}: {tail}", e.message));
        let o = ptl_py::run(&p, &mut host, &[], 1);
        drop(guard);
        if t.elapsed() > Duration::from_secs(4) { bad.push(format!("{tail}: {:?}", t.elapsed())) }
        match o.failure {
            None => bad.push(format!("{tail}: it ended")),
            Some(f) if matches!(&f.code[..], "R223" | "R224" | "R217" | "R202") => {}
            Some(f) => bad.push(format!("{tail}: {} {}", f.code, f.message)),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
