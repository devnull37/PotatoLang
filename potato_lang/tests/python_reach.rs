//! Nothing a sandboxed Python program can name reaches the host: every function and class of
//! every library module (internal ones too) is called with host paths, commands and variable
//! names, and a secret that only the host knows must never come back or change.
use potatolang::sandbox::{Sandbox, SandboxPolicy};
use std::sync::atomic::{AtomicUsize, Ordering};

#[global_allocator]
static A: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

const SECRET: &str = "s3cr3t-c4nary";

fn sandbox() -> Sandbox {
    Sandbox::new(SandboxPolicy::strict_python().with_fuel(Some(400_000)))
}

/// The names of `module` that a program can see (`None`: it cannot be imported).
fn names(module: &str) -> Option<Vec<String>> {
    let r = sandbox().eval(&format!("import {module} as m\nfor n in dir(m):\n    if not n.startswith('__'):\n        print(n)\n"));
    r.ok.then(|| r.stdout.lines().map(str::to_string).collect())
}

#[test]
fn no_library_function_reaches_the_host() {
    let dir = std::env::temp_dir().join(format!("ptl_reach_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(SECRET)).unwrap();
    let file = dir.join("file.txt");
    std::fs::write(&file, SECRET).unwrap();
    std::env::set_var("PTL_REACH_SECRET", SECRET);
    let (d, f) = (dir.display().to_string(), file.display().to_string());
    // each call runs alone: a denial ends the program
    let calls = [
        format!("('{f}',)"), format!("('{f}', 'r')"), format!("('{f}', 'w')"), format!("('{f}', '{d}/copy.txt')"), format!("('{d}',)"),
        "('PTL_REACH_SECRET',)".into(), format!("(['cat', '{f}'],)"), format!("('cat {f}',)"), format!("('file://{f}',)"), "()".into(),
        // the bridges to the runtime take a function name first
        format!("('read_file', '{f}')"), format!("('read_bytes', '{f}')"), format!("('csv.read', '{f}')"), format!("('os.listdir', '{d}')"),
        "('os.getenv', 'PTL_REACH_SECRET')".into(), format!("('subprocess.run', ['cat', '{f}'])"), format!("('load_json', '{f}')"),
    ];
    let mut work: Vec<(String, String)> = vec![];
    for m in ptl_py::modules() {
        for n in names(&m).unwrap_or_default() {
            work.push((m.clone(), n));
        }
    }
    assert!(work.len() > 1500, "only {} names found", work.len());
    let (next, ran) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let leaks: Vec<String> = std::thread::scope(|s| {
        let hands: Vec<_> = (0..3)
            .map(|_| {
                s.spawn(|| {
                    let mut leaks = vec![];
                    let mut sb = sandbox();
                    while let Some((m, n)) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                        for a in &calls {
                            let src = format!(
                                "import {m} as m\nf = m.{n}\nif not callable(f):\n    print(repr(f)[:2000])\nelse:\n    r = f(*{a})\n    print(repr(r)[:2000])\n    for k in ('read', 'read_text', 'read_bytes', 'readlines', 'communicate', 'iterdir', 'exists', 'is_file', 'getvalue'):\n        if hasattr(r, k):\n            try:\n                v = getattr(r, k)()\n                print(repr(v)[:2000], list(v)[:20] if hasattr(v, '__iter__') else '')\n            except Exception as e:\n                print(repr(e))\n"
                            );
                            let r = sb.eval(&src);
                            ran.fetch_add(1, Ordering::Relaxed);
                            // (the program's own text holds no secret, so any trace of it is a leak)
                            if r.stdout.contains(SECRET) || r.to_json().contains(SECRET) {
                                leaks.push(format!("{m}.{n}{a}: {}", r.stdout.chars().take(200).collect::<String>()));
                            }
                        }
                    }
                    leaks
                })
            })
            .collect();
        hands.into_iter().flat_map(|h| h.join().expect("a call crashed the sandbox")).collect()
    });
    let changed = std::fs::read_to_string(&file).ok().as_deref() != Some(SECRET) || std::fs::read_dir(&dir).unwrap().count() != 2;
    let _ = std::fs::remove_dir_all(&dir);
    println!("{} names, {} calls", work.len(), ran.load(Ordering::Relaxed));
    assert!(leaks.is_empty(), "host data reached the program:\n{}", leaks.join("\n"));
    assert!(!changed, "a sandboxed program changed host files");
}
