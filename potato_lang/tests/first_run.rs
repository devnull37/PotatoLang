//! The first run of a program in a process gives the same receipt as the runs after it. This is
//! the only test of its program, so no other test can fill the tables of the process before it.
use potatolang::sandbox::{Dialect, Sandbox, SandboxPolicy};

#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

#[test]
fn the_first_run_of_a_process_has_the_receipt_of_every_other_run() {
    let classic = [
        "let a = random.random()\nlet u = uuid.uuid4()\nprint(a, u, datetime.now())\nvar xs = []\nfor i in range(1000)\n    xs.append(random.random())\nend\nsum(xs)\n",
        "print(re.findall(\"[a-z]+\", \"one two 3 four\"))\nprint(re.sub(\"[0-9]+\", \"#\", \"a1b22\"))\n",
        "let t = tensor([[1.0, 2.0], [3.0, 4.0]])\nprint(t.sum(), json.dumps([1, 2, 3]))\n",
    ];
    let python = [
        "import re, json, hashlib\nprint(re.findall(r'[a-z]+', 'one two 3 four'), json.dumps({'a': [1, 2]}), hashlib.sha256(b'x').hexdigest())\n",
        "from collections import Counter\nclass A:\n    def __init__(self, n): self.n = n\nprint(Counter('banana').most_common(1), [A(i).n for i in range(50)][-1])\n",
    ];
    for (dialect, sources) in [(Dialect::Yukon, &classic[..]), (Dialect::Python, &python[..])] {
        for src in sources {
            let run = || {
                let mut r = Sandbox::new(SandboxPolicy::strict().with_dialect(dialect)).eval(src);
                assert!(r.ok, "{}", r.to_json());
                r.elapsed_ms = 0.0;
                r.to_json()
            };
            let first = run();
            for _ in 0..3 { assert_eq!(first, run(), "{src}") }
        }
    }
}
