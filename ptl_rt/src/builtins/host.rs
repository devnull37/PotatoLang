//! Effects are injected so interpreters, test capture, and wasm share builtin semantics.
use crate::{Fault, RtResult};
use std::io::{BufRead, Read, Write};
use crate::clock::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
pub trait Host {
    fn write(&mut self, text: &str) -> RtResult<()>;
    fn read_line(&mut self) -> RtResult<Option<String>>;
    fn read_all(&mut self) -> RtResult<String>;
    fn read_file(&mut self, path: &str) -> RtResult<String> {
        std::fs::read_to_string(path).map_err(io_fault)
    }
    /// Borrow a UTF-8 file's text without copying when the host already holds it in memory
    /// (e.g. `SandboxHost`'s virtual filesystem).
    fn with_file_str<R>(&mut self, path: &str, f: impl FnOnce(&str) -> RtResult<R>) -> RtResult<R>
    where
        Self: Sized,
    {
        let s = self.read_file(path)?;
        f(&s)
    }
    fn write_file(&mut self, path: &str, text: &str) -> RtResult<()> {
        std::fs::write(path, text).map_err(io_fault)
    }
    /// `append_file` / Python `open(path, "a")`: append text, creating the file if needed.
    fn append_file(&mut self, path: &str, text: &str) -> RtResult<()> {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(io_fault)?;
        f.write_all(text.as_bytes()).map_err(io_fault)
    }
    /// Binary data loaders/savers (npy); embedders may override file access.
    fn read_bytes(&mut self, path: &str) -> RtResult<Vec<u8>> {
        std::fs::read(path).map_err(io_fault)
    }
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> RtResult<()> {
        std::fs::write(path, bytes).map_err(io_fault)
    }
    /// Paths of the host's in-memory files, sorted; `None` when it has no virtual filesystem.
    fn virtual_files(&mut self) -> Option<Vec<String>> {
        None
    }
    /// Remove one in-memory file (a normalized path from [`Host::virtual_files`]).
    fn remove_virtual(&mut self, path: &str) -> RtResult<()> {
        Err(Fault::new("R218", format!("no such file: {path}")))
    }
    fn time(&mut self) -> RtResult<f64> {
        Ok(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io_fault)?
            .as_secs_f64())
    }
    fn perf_counter(&mut self) -> RtResult<f64>;
    /// `tool_call(name, *args, **kwargs)`: a callback into the embedding host. Only sandbox
    /// hosts provide tools; every other host denies it (R222).
    fn tool_call(&mut self, name: &str, _args: &[crate::Value], _kwargs: &super::Keywords) -> RtResult<crate::Value> {
        Err(Fault::new("R222", format!("capability denied: no host tool `{name}` is available"))
            .with_hint("tool_call works inside an embedder's Sandbox with registered tools"))
    }
    fn sleep(&mut self, seconds: f64) -> RtResult<()> {
        let duration = Duration::try_from_secs_f64(seconds)
            .map_err(|_| Fault::out_of_range("sleep length must be finite and nonnegative"))?;
        std::thread::sleep(duration);
        Ok(())
    }
}
pub fn io_fault(e: impl std::fmt::Display) -> Fault {
    Fault::new("R218", e.to_string())
}
pub struct SystemHost {
    start: Instant,
    pending: String,
}
impl Default for SystemHost {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            pending: String::new(),
        }
    }
}
impl Host for SystemHost {
    fn write(&mut self, s: &str) -> RtResult<()> {
        let mut out = std::io::stdout().lock();
        out.write_all(s.as_bytes())
            .and_then(|_| out.flush())
            .map_err(io_fault)
    }
    fn read_line(&mut self) -> RtResult<Option<String>> {
        if self.pending.is_empty() {
            let mut s = String::new();
            std::io::stdin()
                .lock()
                .read_line(&mut s)
                .map_err(io_fault)?;
            self.pending = s.replace("\r\n", "\n").replace('\r', "\n");
        }
        if self.pending.is_empty() {
            return Ok(None);
        }
        let end = self
            .pending
            .find('\n')
            .map(|i| i + 1)
            .unwrap_or(self.pending.len());
        Ok(Some(self.pending.drain(..end).collect()))
    }
    fn read_all(&mut self) -> RtResult<String> {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map_err(io_fault)?;
        Ok(std::mem::take(&mut self.pending) + &s.replace("\r\n", "\n").replace('\r', "\n"))
    }
    fn perf_counter(&mut self) -> RtResult<f64> {
        Ok(self.start.elapsed().as_secs_f64())
    }
}
#[derive(Default, Debug)]
pub struct MemoryHost {
    pub input: std::io::Cursor<Vec<u8>>,
    pub output: String,
    pub now: f64,
    pub elapsed: f64,
}
impl MemoryHost {
    pub fn new(input: &str) -> Self {
        Self {
            input: std::io::Cursor::new(input.as_bytes().to_vec()),
            ..Self::default()
        }
    }
}
impl Host for MemoryHost {
    fn write(&mut self, s: &str) -> RtResult<()> {
        self.output.push_str(s);
        Ok(())
    }
    fn read_line(&mut self) -> RtResult<Option<String>> {
        let mut s = String::new();
        let n = self.input.read_line(&mut s).map_err(io_fault)?;
        Ok((n != 0).then_some(s))
    }
    fn read_all(&mut self) -> RtResult<String> {
        let mut s = String::new();
        self.input.read_to_string(&mut s).map_err(io_fault)?;
        Ok(s)
    }
    fn time(&mut self) -> RtResult<f64> {
        Ok(self.now)
    }
    fn perf_counter(&mut self) -> RtResult<f64> {
        Ok(self.elapsed)
    }
    fn sleep(&mut self, seconds: f64) -> RtResult<()> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(Fault::out_of_range("invalid sleep length"));
        }
        self.elapsed += seconds;
        self.now += seconds;
        Ok(())
    }
}
