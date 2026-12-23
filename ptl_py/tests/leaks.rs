//! Repeated runs in one process leave nothing behind: every reference cycle a program (or a
//! library module) makes is freed when its run ends.
#![cfg(target_os = "linux")]
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};

/// Memory of the process that is not a file, in bytes: also what the system moved to swap (it comes
/// back at any time, and is no leak then).
fn resident() -> usize {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let of = |name: &str| s.lines().find_map(|l| l.strip_prefix(name)?.trim().strip_suffix(" kB")?.trim().parse::<usize>().ok()).unwrap_or(0);
    (of("RssAnon:") + of("VmSwap:")) << 10
}
fn run(src: &str) {
    let mut cfg = SandboxConfig::default();
    cfg.limits.fuel = Some(300_000);
    let mut host = SandboxHost::new(&cfg, VirtualFs::new());
    let _guard = sandbox::enter(cfg);
    let p = ptl_py::compile(src).unwrap_or_else(|e| panic!("{}: {src}", e.message));
    let o = ptl_py::run(&p, &mut host, &[], 1);
    // (a denial or an uncaught exception must not leak either)
    drop(o);
}

#[test]
fn nothing_stays_behind_after_a_run() {
    let cycles = [
        "import enum\nclass A(enum.IntEnum):\n    X = 1\ny = A.X\nfor i in A: pass\n",
        "class A:\n    def f(self): return super().__init__()\n    p = property(lambda s: A)\na = A(); a.me = a; a.g = a.f; A.k = a; a.f(); a.p\n",
        "class L(list): pass\nclass D(dict): pass\nx = L(); x.append(x); x.y = x\nd = D(); d['a'] = d\ns = slice(x, 1); x.append(s); x.append(x.append)\n",
        "import functools\ndef f(a=[]): pass\nf.__defaults__[0].append(f)\nx = functools.partial(f, []); x.args[0].append(x)\n@functools.cache\ndef g(n): return g\ng(1)\n",
        "def g():\n    me = yield\n    try:\n        yield me\n    finally:\n        pass\nx = g(); next(x); x.send(x)\nl = []; it = iter(l); l.append(it)\n",
        "class E(Exception): pass\ne = E(); e.args = (e,); e.__cause__ = e; e.x = e\ndef f():\n    try: 1/0\n    except Exception as e:\n        k = e\n        return lambda: k\nh = f()\nraise e\n",
        "from collections import deque, defaultdict\nd = deque(); d.append(d)\nq = defaultdict(lambda: q); q[1]\nglobals()['z'] = globals()\n",
        "import os\nos.listdir('/')\n",
    ];
    let mut programs: Vec<String> = cycles.iter().map(|s| s.to_string()).collect();
    programs.extend(ptl_py::library().into_iter().map(|m| format!("import {m}\nkeep = [{m}] * 2\n")));
    for p in &programs { run(p) }
    for p in &programs { run(p) }
    let before = resident();
    const ROUNDS: usize = 6;
    for _ in 0..ROUNDS { for p in &programs { run(p) } }
    let each = resident().saturating_sub(before) / (ROUNDS * programs.len());
    assert!(each < 3 << 10, "each run leaves about {each} bytes behind");
}
