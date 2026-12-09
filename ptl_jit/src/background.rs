//! One process-wide compiler worker, with a bounded nonblocking queue.
//! Compilation reads IR and address metadata; it never reads pointed-to values,
//! runs generated code, or accesses an embedder's RC values/runtime/tier table.
use crate::{CompiledModule, Jit, JitError, Module};
use std::sync::{mpsc::{self, Receiver, SyncSender, TryRecvError}, OnceLock};

struct Transfer(Result<CompiledModule, JitError>);
// SAFETY: a completed module owns finalized executable memory. The worker
// relinquishes that ownership through a channel and never calls the code. Its
// Types retain only IR and function-address metadata, not thread-local values.
// JITModule's default memory provider permits ownership transfer; its !Send
// trait-object bound also allows custom providers, which this Jit API never uses.
unsafe impl Send for Transfer {}
struct Job { jit: Jit, module: Module, result: SyncSender<Transfer> }
static WORKER: OnceLock<Option<SyncSender<Job>>> = OnceLock::new();

pub struct Pending { result: Receiver<Transfer> }
impl Pending {
    pub fn poll(&self) -> Option<Result<CompiledModule, JitError>> {
        match self.result.try_recv() {
            Ok(r) => Some(r.0),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(JitError::Codegen("background compiler stopped".into()))),
        }
    }
}
/// Defaults to one extra thread. A value of zero uses synchronous tier-up.
/// Larger values are clamped to one on the shared-host runtime.
pub fn enabled() -> bool {
    std::env::var("PTL_JIT_THREADS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(1) != 0
}
pub fn submit(jit: Jit, module: Module) -> Option<Pending> {
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(8);
        std::thread::Builder::new().name("ptl-compile".into()).spawn(move || {
            while let Ok(job) = rx.recv() {
                // A failed compiler job must not kill the sole worker or unwind
                // through a native execution callback.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.jit.compile(&job.module)))
                    .unwrap_or_else(|_| Err(JitError::Codegen("background compiler panicked".into())));
                let _ = job.result.send(Transfer(result));
            }
        }).ok().map(|_| tx)
    }).as_ref()?;
    let (tx, rx) = mpsc::sync_channel(1);
    worker.try_send(Job { jit, module, result: tx }).ok()?;
    Some(Pending { result: rx })
}
