//! `potato sandbox`: run one program in the deny-by-default capability sandbox and report its
//! receipt. [`PolicyArgs`] is the policy flag set it shares with `potato code-mode`.

use crate::sandbox::{Dialect, ExecutionReceipt, Sandbox, SandboxError, SandboxPolicy};
use ptl_rt::Value;
use std::io::Read;
use std::time::Duration;

pub const USAGE: &str = "\
potato sandbox: run Python 3 or PotatoLang in the deny-by-default capability sandbox

Usage: potato sandbox [FILE | -e CODE | -] [flags]

Source:
  FILE                  a .py (Python) or .ptl (Yukon) program
  -e, --eval CODE       inline source (Python unless --dialect says otherwise)
  -                     read the program from stdin (Python unless --dialect says otherwise)
  --dialect D           py | ptl | yukon | auto (default auto: by extension, else py)

Budgets (exceeding one stops the program with exit code 4):
  --fuel N              VM instructions + native loop ticks (default 1000000)     R223
  --memory-mb N         live heap (default 32)                                      R224
  --timeout-ms N        wall time (default 2000)                                    R225
  --output-kb N         captured stdout (default 64)                                R226

Capabilities (everything is denied by default; a denied effect is R222, exit code 1):
  --mount VPATH=HOST    copy a host file into the sandbox as a read-only virtual file
  --mount-rw VPATH=HOST copy a host file in as a writable virtual file (never written back)
  --allow-host DOMAIN   allow requests.* to DOMAIN (exact, or *.example.com); repeatable

Run:
  --input NAME=JSON     bind NAME to a JSON value before the program runs; repeatable
  --seed N              RNG seed (default 0)
  --no-deterministic    real clock and real sleeps (deterministic by default)
  --no-jit              run everything on the bytecode VM
  --json, --receipt     print the ptl.receipt/1 JSON receipt instead of the program output
  -h, --help            this help

Exit codes: 0 ok, 1 error or capability denied, 2 bad usage, 4 budget exceeded.
Example: potato sandbox -e 'import numpy as np; print(np.sum(np.ones((3, 3))))'
";

const MAX_MEMORY_MB: usize = 1 << 20;

/// A host file copied into the sandbox's virtual filesystem.
#[derive(Clone, Debug)]
pub struct Mount {
    pub path: String,
    pub bytes: Vec<u8>,
    pub writable: bool,
}

/// The sandbox policy as command-line flags (`potato sandbox`, `potato code-mode`).
#[derive(Clone, Debug)]
pub struct PolicyArgs {
    pub fuel: u64,
    pub memory_mb: usize,
    pub timeout_ms: u64,
    pub output_kb: usize,
    pub jit: bool,
    pub deterministic: bool,
    pub seed: u64,
    pub allow_hosts: Vec<String>,
    pub mounts: Vec<Mount>,
}

impl Default for PolicyArgs {
    /// The limits of [`SandboxPolicy::strict`].
    fn default() -> Self {
        PolicyArgs {
            fuel: 1_000_000,
            memory_mb: 32,
            timeout_ms: 2_000,
            output_kb: 64,
            jit: true,
            deterministic: true,
            seed: 0,
            allow_hosts: vec![],
            mounts: vec![],
        }
    }
}

/// Split `--flag=value`; otherwise take the next argument as the value.
pub(crate) fn flag_value<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Result<&'a str, String> {
    let arg = args[*i].as_str();
    if let Some(v) = arg.strip_prefix(flag).and_then(|r| r.strip_prefix('=')) {
        return Ok(v);
    }
    *i += 1;
    args.get(*i).map(String::as_str).ok_or_else(|| format!("{flag} needs a value"))
}

/// The flag name of `--flag` or `--flag=value`.
pub(crate) fn flag_name(arg: &str) -> &str {
    if arg.starts_with("--") { arg.split('=').next().unwrap_or(arg) } else { arg }
}

fn positive<T: std::str::FromStr + PartialOrd + Default>(flag: &str, v: &str) -> Result<T, String> {
    match v.parse::<T>() {
        Ok(n) if n > T::default() => Ok(n),
        _ => Err(format!("{flag} needs a positive whole number, got `{v}`")),
    }
}

fn mount(flag: &str, spec: &str, writable: bool) -> Result<Mount, String> {
    let (vpath, host) = spec.split_once('=').filter(|(v, h)| !v.is_empty() && !h.is_empty()).ok_or_else(|| {
        format!("{flag} needs VPATH=HOST_PATH, like {flag} data/sales.csv=./sales.csv")
    })?;
    let bytes = std::fs::read(host).map_err(|e| format!("{flag} {spec}: cannot read {host}: {e}"))?;
    Ok(Mount { path: ptl_rt::sandbox::normalize_path(vpath), bytes, writable })
}

impl PolicyArgs {
    /// Consume `args[*i]` (and its value) when it is a policy flag. `Ok(false)`: not one.
    pub fn take(&mut self, args: &[String], i: &mut usize) -> Result<bool, String> {
        let flag = flag_name(&args[*i]);
        match flag {
            "--fuel" => self.fuel = positive(flag, flag_value(args, i, flag)?)?,
            "--memory-mb" => {
                self.memory_mb = positive(flag, flag_value(args, i, flag)?)?;
                if self.memory_mb > MAX_MEMORY_MB {
                    return Err(format!("{flag} is at most {MAX_MEMORY_MB}"));
                }
            }
            "--timeout-ms" => self.timeout_ms = positive(flag, flag_value(args, i, flag)?)?,
            "--output-kb" => {
                self.output_kb = positive(flag, flag_value(args, i, flag)?)?;
                if self.output_kb > MAX_MEMORY_MB {
                    return Err(format!("{flag} is at most {MAX_MEMORY_MB}"));
                }
            }
            "--seed" => {
                let v = flag_value(args, i, flag)?;
                self.seed = v.parse().map_err(|_| format!("--seed needs a whole number, got `{v}`"))?;
            }
            "--no-jit" if args[*i] == flag => self.jit = false,
            "--no-deterministic" if args[*i] == flag => self.deterministic = false,
            "--allow-host" => {
                let host = flag_value(args, i, flag)?.trim().to_ascii_lowercase();
                let bare = host.strip_prefix("*.").unwrap_or(&host);
                if bare.is_empty() || bare.contains(['/', ':', '@', '*', ' ', '?', '#']) {
                    return Err(format!("--allow-host needs a domain like api.example.com or *.example.com, got `{host}`"));
                }
                self.allow_hosts.push(host);
            }
            "--mount" | "--mount-rw" => {
                let m = mount(flag, flag_value(args, i, flag)?, flag == "--mount-rw")?;
                self.mounts.retain(|x| x.path != m.path);
                self.mounts.push(m);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The sandbox policy these flags describe (all capabilities denied except listed hosts).
    pub fn policy(&self, dialect: Dialect) -> SandboxPolicy {
        let mut p = SandboxPolicy::strict()
            .with_dialect(dialect)
            .with_fuel(Some(self.fuel))
            .with_memory(Some(self.memory_mb << 20))
            .with_timeout(Some(Duration::from_millis(self.timeout_ms)))
            .with_output(Some(self.output_kb << 10))
            .with_jit(self.jit)
            .with_deterministic(self.deterministic)
            .with_seed(self.seed);
        p.capabilities.allowed_http_hosts = self.allow_hosts.clone();
        p
    }

    /// A sandbox with this policy and the mounted files.
    pub fn sandbox(&self, dialect: Dialect) -> Sandbox {
        self.mounts.iter().fold(Sandbox::new(self.policy(dialect)), |sb, m| {
            if m.writable { sb.with_virtual_file(&m.path, m.bytes.clone()) } else { sb.with_read_only_file(&m.path, m.bytes.clone()) }
        })
    }

    /// The mounts as a virtual filesystem (for checker imports).
    pub fn virtual_fs(&self) -> ptl_rt::sandbox::VirtualFs {
        let mut fs = ptl_rt::sandbox::VirtualFs::new();
        for m in &self.mounts {
            fs.insert(&m.path, m.bytes.clone(), !m.writable);
        }
        fs
    }

    /// The limits as JSON (`{"fuel":..,"memory_mb":..,"timeout_ms":..,"output_kb":..}`).
    pub fn limits_json(&self) -> String {
        format!(
            "{{\"fuel\":{},\"memory_mb\":{},\"timeout_ms\":{},\"output_kb\":{}}}",
            self.fuel, self.memory_mb, self.timeout_ms, self.output_kb
        )
    }
}

/// A JSON value as sandbox data (`--input`, MCP `inputs`).
pub fn json_value(text: &str) -> Result<Value, String> {
    ptl_rt::builtins::json::loads(text).map_err(|f| f.msg)
}

/// `potato sandbox ...`; `None` for other commands.
pub fn dispatch(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("sandbox") {
        return None;
    }
    Some(match run(&args[1..]) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("potato sandbox: {msg}\nTry: potato sandbox --help");
            2
        }
    })
}

enum Source {
    File(String),
    Eval(String),
    Stdin,
}

fn run(args: &[String]) -> Result<i32, String> {
    let mut policy = PolicyArgs::default();
    let mut source: Option<Source> = None;
    let mut dialect: Option<Dialect> = None;
    let mut inputs: Vec<(String, Value)> = vec![];
    let mut json = false;
    let mut no_color = false;
    let set_source = |s: Source, source: &mut Option<Source>| {
        if source.is_some() {
            return Err("give one program: a FILE, -e CODE or -".to_string());
        }
        *source = Some(s);
        Ok(())
    };
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match flag_name(arg) {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(0);
            }
            "--json" | "--receipt" if !arg.contains('=') => json = true,
            "--no-color" if !arg.contains('=') => no_color = true,
            "-e" | "--eval" => {
                let code = flag_value(args, &mut i, flag_name(arg))?.to_string();
                set_source(Source::Eval(code), &mut source)?;
            }
            "--dialect" => {
                let d = flag_value(args, &mut i, "--dialect")?;
                dialect = match d {
                    "auto" => None,
                    _ => Some(Dialect::parse(d).ok_or_else(|| format!("--dialect needs py, ptl, yukon or auto, got `{d}`"))?),
                };
            }
            "--input" => {
                let spec = flag_value(args, &mut i, "--input")?;
                let (name, value) = spec.split_once('=').ok_or("--input needs NAME=JSON, like --input ids='[1, 2, 3]'")?;
                let value = json_value(value).map_err(|e| {
                    format!("--input {name}: the value is not JSON ({e}); quote text as JSON: --input {name}='\"text\"'")
                })?;
                inputs.push((name.to_string(), value));
            }
            "-" => set_source(Source::Stdin, &mut source)?,
            _ if policy.take(args, &mut i)? => {}
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}")),
            _ => set_source(Source::File(arg.to_string()), &mut source)?,
        }
        i += 1;
    }
    let (label, text, dialect) = match source {
        None => return Err("give a program: potato sandbox FILE, -e CODE, or - for stdin".into()),
        Some(Source::File(path)) => {
            let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
            let d = dialect.unwrap_or_else(|| Dialect::for_path(&path));
            (path, text, d)
        }
        Some(Source::Eval(code)) => ("<eval>".to_string(), code, dialect.unwrap_or(Dialect::Python)),
        Some(Source::Stdin) => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).map_err(|e| format!("cannot read stdin: {e}"))?;
            ("<stdin>".to_string(), text, dialect.unwrap_or(Dialect::Python))
        }
    };
    // The sandbox checks and runs the program on its own large-stack worker thread.
    let mut sandbox = inputs.into_iter().fold(policy.sandbox(dialect), |sb, (name, value)| sb.with_input(&name, value));
    let receipt = sandbox.eval(&text);
    if json {
        println!("{}", receipt.to_json());
    } else {
        report(&label, &text, &receipt, no_color);
    }
    Ok(receipt.exit_code)
}

/// Human output: the program's stdout (or its result), then any error on stderr.
fn report(label: &str, source: &str, r: &ExecutionReceipt, no_color: bool) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(r.stdout.as_bytes());
    if r.stdout.is_empty() {
        if let Some(v) = r.result.as_ref().filter(|v| !v.is_none()) {
            let _ = writeln!(out, "{}", ptl_rt::fmt::repr(v));
        }
    }
    let _ = out.flush();
    if let Some(e) = &r.error {
        if crate::error::render::stderr_is_tty() {
            eprint!("{}", render_error_tty(label, source, e, crate::error::render::color_enabled(no_color)));
        } else {
            eprintln!("{}", render_error(label, e));
        }
    }
}

/// `file:line:col: CODE message` plus the hint, in the submitted source's coordinates.
pub fn render_error(label: &str, e: &SandboxError) -> String {
    let at = if e.line > 0 { format!("{label}:{}:{}: ", e.line, e.col) } else { format!("{label}: ") };
    let mut s = format!("{at}{} {}", e.code, e.message);
    if let Some(h) = &e.hint {
        s.push_str(&format!("\n  hint: {h}"));
    }
    s
}

/// Interactive TTY rendering of a `SandboxError` with source snippet, caret, and colors.
pub fn render_error_tty(label: &str, source: &str, e: &SandboxError, color: bool) -> String {
    let mut d = crate::error::Diag::new(&e.code, &e.message);
    if e.line > 0 {
        let col = e.col.max(1);
        d = d.at(crate::error::Span::on_line(label, e.line, col, col + 1));
    }
    if let Some(h) = &e.hint {
        d = d.hint(h);
    }
    if let Some(sym) = &e.symbol {
        d = d.sym(sym);
    }
    let sources = crate::error::SourceMap::single(label, source);
    d.render_tty(&sources, color)
}
