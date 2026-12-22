//! Threads that compile while the program goes on in the interpreter.
//!
//! There are a few of them for the whole process. They start with the first job, sleep when there
//! is none, and never touch a program: they get IR and give back bytes.
use super::{compile, Part};
use cranelift_codegen::ir::Function;
use cranelift_codegen::isa::OwnedTargetIsa;
use cranelift_module::FuncId;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};

struct Task { isa: OwnedTargetIsa, id: FuncId, f: Function, to: Sender<Result<Part, String>>, dead: Arc<AtomicBool> }
/// `pid`: a child made by `fork` has no threads but its own.
struct Pool { pid: u32, tx: Mutex<Sender<Task>>, waiting: Arc<AtomicUsize>, size: usize }
static POOL: OnceLock<Option<Pool>> = OnceLock::new();

fn pool() -> Option<&'static Pool> {
    let p = POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        if cores < 2 { return None }
        let (tx, rx) = channel::<Task>();
        let (rx, waiting) = (Arc::new(Mutex::new(rx)), Arc::new(AtomicUsize::new(0)));
        let mut size = 0;
        for _ in 0..(cores / 2).clamp(1, 3) {
            let (rx, waiting) = (rx.clone(), waiting.clone());
            size += std::thread::Builder::new().name("ptl-compile".into()).stack_size(4 << 20).spawn(move || work(&rx, &waiting)).is_ok() as usize;
        }
        (size > 0).then(|| Pool { pid: std::process::id(), tx: Mutex::new(tx), waiting, size })
    });
    p.as_ref().filter(|p| p.pid == std::process::id())
}
fn work(rx: &Mutex<Receiver<Task>>, waiting: &AtomicUsize) {
    loop {
        let t = match rx.lock() { Ok(r) => r.recv(), Err(_) => return };
        let Ok(t) = t else { return };
        waiting.fetch_sub(1, Relaxed);
        if t.dead.load(Relaxed) { continue }
        let Task { isa, id, f, to, .. } = t;
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compile(&isa, id, f))).unwrap_or_else(|_| Err("the compiler failed".into()));
        let _ = to.send(r);
    }
}
/// Code on its way.
pub struct Wait { rx: Receiver<Result<Part, String>>, dead: Arc<AtomicBool>, left: usize, got: Vec<Part> }
impl Wait {
    /// The code, when all of it is there.
    pub fn ready(&mut self) -> Option<Result<Vec<Part>, String>> {
        while self.left > 0 {
            match self.rx.try_recv() {
                Ok(Ok(p)) => { self.got.push(p); self.left -= 1 }
                Ok(Err(e)) => return Some(Err(e)),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => return Some(Err("the compiler is gone".into())),
            }
        }
        Some(Ok(std::mem::take(&mut self.got)))
    }
}
impl Drop for Wait { fn drop(&mut self) { self.dead.store(true, Relaxed) } }

pub fn start(isa: &OwnedTargetIsa, queue: &mut Vec<(FuncId, Function)>) -> Option<Wait> {
    let p = pool()?;
    // many programs at once: each one compiles for itself
    if p.waiting.load(Relaxed) > 4 * p.size { return None }
    let tx = p.tx.lock().ok()?;
    let (to, rx) = channel();
    let (dead, left) = (Arc::new(AtomicBool::new(false)), queue.len());
    // (the large ones first)
    queue.sort_by_key(|x| std::cmp::Reverse(x.1.dfg.num_insts()));
    for (id, f) in queue.drain(..) {
        p.waiting.fetch_add(1, Relaxed);
        tx.send(Task { isa: isa.clone(), id, f, to: to.clone(), dead: dead.clone() }).ok()?;
    }
    Some(Wait { rx, dead, left, got: vec![] })
}
