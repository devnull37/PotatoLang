//! W-THREAD: the VM tier's thread runner. Bytecode holds `Rc`s and lazy compile closures over
//! the `Rc` syntax tree, so it cannot be shared between threads. Instead every pool worker
//! builds the program from source once and keeps its `ptl_vm::Vm` warm in a thread-local; later
//! spawns and `par_map` items on that worker only restore the globals. `PTL_THREADS_COLD=1`
//! turns the cache off (every start rebuilds, as before) for measurements.
//!
//! JIT workers share finalized code, but own their VM, tier counters, host context and values.
use ptl_rt::builtins::{host::{Host, SystemHost}, Runtime};
use ptl_rt::RtResult;
use ptl_rt::thread::{Globals, Isolate, Runner, ThreadFault};
use ptl_rt::Value;
use std::sync::Arc;

/// A thread prints into a buffer; the parent writes it out when it joins.
#[derive(Default)]
struct ThreadHost {
    system: SystemHost,
    out: String,
}
impl Host for ThreadHost {
    fn write(&mut self, text: &str) -> RtResult<()> {
        self.out.push_str(text);
        Ok(())
    }
    fn read_line(&mut self) -> RtResult<Option<String>> {
        Ok(None)
    }
    fn read_all(&mut self) -> RtResult<String> {
        Ok(String::new())
    }
    fn perf_counter(&mut self) -> RtResult<f64> {
        self.system.perf_counter()
    }
}

struct VmRunner {
    id: u64,
    source: String,
    file: String,
    #[cfg(feature = "jit")]
    code: std::sync::OnceLock<Arc<CodeCache>>,
}

/// A worker's warm VM. `vm` borrows `program` (boxed, so its address is stable) and is
/// declared first so it drops first.
struct Warm {
    id: u64,
    vm: ptl_vm::Vm<'static>,
    _program: Box<ptl_vm::Program>,
    _hir: Box<crate::yukon::hir::Hir>,
    #[cfg(feature = "jit")]
    stats: Option<crate::jit::tier::SharedStats>,
}

thread_local! {
    static WARM: std::cell::RefCell<Option<Warm>> = const { std::cell::RefCell::new(None) };
}

fn cold() -> bool {
    static COLD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *COLD.get_or_init(|| std::env::var("PTL_THREADS_COLD").is_ok_and(|v| v == "1"))
}

struct VmIsolate<'p, 'r> {
    vm: &'r mut ptl_vm::Vm<'p>,
    runtime: &'r mut Runtime<ThreadHost>,
    source: &'r str,
    globals: Vec<Value>,
    live: Vec<bool>,
}

impl Isolate for VmIsolate<'_, '_> {
    fn take_output(&mut self) -> String {
        std::mem::take(&mut self.runtime.host.out)
    }
    fn call(&mut self, f: &Value, args: &[Value]) -> Result<Value, ThreadFault> {
        // Every call starts from the globals the thread was born with, so results never
        // depend on which items a worker handled before.
        if !self.globals.is_empty() {
            self.vm.restore_globals(&self.globals, &self.live);
        }
        match self.vm.call_value(f, args, self.runtime) {
            Ok(ptl_vm::Outcome::Value(v)) => Ok(v),
            Ok(ptl_vm::Outcome::Exit(c)) => Err(ThreadFault::plain("R221", &format!("exit({c}) inside a thread"))),
            Err(e) => {
                let d = super::yukon::diagnostic(e, self.source);
                Err(ThreadFault { code: d.code.clone(), msg: d.msg.clone(), json: d.to_json() })
            }
        }
    }
}

struct Failed(ThreadFault);
impl Isolate for Failed {
    fn take_output(&mut self) -> String {
        String::new()
    }
    fn call(&mut self, _: &Value, _: &[Value]) -> Result<Value, ThreadFault> {
        Err(self.0.clone())
    }
}

impl VmRunner {
    fn build(&self) -> Result<(Box<ptl_vm::Program>, Box<crate::yukon::hir::Hir>), ThreadFault> {
        let checked = crate::yukon::check_typed_program(&self.source, &self.file);
        let program = match checked.diags.iter().find(|d| d.is_error()).cloned() {
            Some(d) => Err(d),
            None => super::yukon::compile_hir_untracked(&checked.hir, &self.source, &self.file),
        };
        program
            .map(|p| (Box::new(p), Box::new(checked.hir)))
            .map_err(|d| ThreadFault { code: d.code.clone(), msg: d.msg.clone(), json: d.to_json() })
    }
}

impl Runner for VmRunner {
    #[cfg(feature = "jit")]
    fn enable_native(&self) {
        // Read once: every sandboxed run of a compiled program asks.
        static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*OFF.get_or_init(|| std::env::var("PTL_THREADS_JIT").is_ok_and(|v| v == "0")) {
            self.code.get_or_init(|| Arc::new(CodeCache::default()));
        }
    }
    fn start(&self, globals: Option<&Globals>, work: &mut dyn FnMut(&mut dyn Isolate)) {
        #[cfg(feature = "jit")]
        let _scope = CodeScope::enter(self.code.get().cloned());
        // Without a snapshot there is nothing to reset a reused VM to, so build a fresh one.
        let reuse = !cold() && globals.is_some();
        let mut warm = if reuse { WARM.with(|w| w.borrow_mut().take()).filter(|w| w.id == self.id) } else { None };
        if warm.is_none() {
            let (program, hir) = match self.build() {
                Ok(p) => p,
                Err(f) => {
                    work(&mut Failed(f));
                    return;
                }
            };
            // SAFETY: the program is boxed and kept next to the VM in `Warm`, which drops the VM
            // first; neither leaves this thread.
            let program_ref: &'static ptl_vm::Program = unsafe { &*(&*program as *const ptl_vm::Program) };
            let mut vm = ptl_vm::Vm::new(program_ref);
            vm.max_depth = 1000;
            // Preserve the existing worker VM's strict numeric mode and depth limit.
            warm = Some(Warm { id: self.id, vm, _program: program, _hir: hir,
                #[cfg(feature = "jit")] stats: None });
        }
        let mut w = warm.unwrap();
        #[cfg(feature = "jit")]
        // A sandboxed program's threads stay on the metered VM (native code there is unmetered).
        if self.code.get().is_some() && w.stats.is_none() && !ptl_rt::sandbox::active() {
            // Both boxes are stable and outlive the VM/native executor in Warm. This also
            // upgrades a reused VM when an embedded caller enables JIT after VM execution.
            let hir_ref = unsafe { &*(&*w._hir as *const crate::yukon::hir::Hir) };
            let tier = crate::jit::tier::Tiered::new(w.vm.program, hir_ref)
                .with_cache_dir(ptl_jit::cache::default_code_cache_dir());
            w.stats = Some(tier.stats.clone());
            w.vm.native = Some(Box::new(tier));
        }
        let (values, live) = match globals {
            Some(g) => (g.values.iter().cloned().map(ptl_rt::thread::unpack).collect(), g.live.clone()),
            None => (vec![], vec![]),
        };
        let mut runtime = Runtime::new(ThreadHost::default(), 0);
        {
            let mut iso = VmIsolate { vm: &mut w.vm, runtime: &mut runtime, source: &self.source, globals: values, live };
            work(&mut iso);
        }
        #[cfg(feature = "jit")]
        if std::env::var_os("PTL_JIT_STATS").is_some() {
            if let Some(stats) = &w.stats { eprintln!("THREAD JIT {:?} {:?}", std::thread::current().id(), stats.borrow()); }
        }
        if reuse {
            WARM.with(|c| *c.borrow_mut() = Some(w));
        }
    }
}

/// Make threads available to the program being compiled (called once per compile).
pub fn install(source: &str, file: &str) {
    install_runner(source, file, false);
}

#[cfg(feature = "jit")]
pub(crate) fn install_jit(source: &str, file: &str) {
    install_runner(source, file, true);
}

fn install_runner(source: &str, file: &str, jit: bool) {
    static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let runner = Arc::new(VmRunner { id, source: source.into(), file: file.into(),
        #[cfg(feature = "jit")]
        code: Default::default(),
    });
    if jit { runner.enable_native(); }
    ptl_rt::thread::install(runner);
}

#[cfg(feature = "jit")]
mod native {
    use super::*;
    use ptl_jit::{ir as i, CompiledModule, Jit, JitError, RtCtx};
    use std::{collections::HashMap, sync::{Mutex, OnceLock}, time::Duration};

    struct SharedCode(CompiledModule);
    // SAFETY: only finalized modules without Static operands enter this wrapper. Code and
    // conversion metadata are immutable (the name index is a OnceLock); executable memory
    // uses Jit's SystemMemoryProvider. Runtime allocations, Rc handles, RtCtx and TierState
    // are supplied/created separately on each calling thread. Arc keeps code live through
    // every call and OSR continuation. No custom memory provider is exposed by Jit.
    unsafe impl Send for SharedCode {}
    unsafe impl Sync for SharedCode {}

    pub(crate) struct Code {
        local: Option<CompiledModule>,
        shared: Option<Arc<SharedCode>>,
        reused: bool,
    }
    impl Code {
        pub(crate) fn local(code: CompiledModule) -> Self {
            Self { local: Some(code), shared: None, reused: false }
        }
        pub(crate) fn cache_hit(&self) -> bool { self.reused || self.deref().cache_hit() }
        pub(crate) fn compile_time(&self) -> Duration {
            if self.reused { Duration::ZERO } else { self.deref().compile_time() }
        }
    }
    use std::ops::Deref;
    impl Deref for Code {
        type Target = CompiledModule;
        fn deref(&self) -> &Self::Target {
            self.local.as_ref().unwrap_or_else(|| &self.shared.as_ref().unwrap().0)
        }
    }

    type Artifact = Result<(Arc<SharedCode>, bool), String>;
    type LiteralValues = (Arc<CodeCache>, HashMap<u32, std::rc::Rc<Value>>);
    #[derive(Default)]
    pub(super) struct CodeCache {
        // Per reachable group and tier: the OnceLock elects exactly one compiler/loader.
        entries: Mutex<HashMap<(bool, String), Arc<OnceLock<Artifact>>>>,
    }
    thread_local! {
        static ACTIVE: std::cell::RefCell<Option<Arc<CodeCache>>> = const { std::cell::RefCell::new(None) };
        // One program's literal handles per worker; Rc values never enter CodeCache.
        static LITERALS: std::cell::RefCell<Option<LiteralValues>> = const { std::cell::RefCell::new(None) };
    }
    pub(super) struct CodeScope(Option<Arc<CodeCache>>);
    impl CodeScope {
        pub(super) fn enter(cache: Option<Arc<CodeCache>>) -> Self {
            LITERALS.with(|v| {
                let mut v = v.borrow_mut();
                if !v.as_ref().zip(cache.as_ref()).is_some_and(|((old, _), new)| Arc::ptr_eq(old, new)) {
                    *v = None;
                }
            });
            Self(ACTIVE.with(|c| c.replace(cache)))
        }
    }
    impl Drop for CodeScope {
        fn drop(&mut self) { ACTIVE.with(|c| c.replace(self.0.take())); }
    }
    fn active() -> Option<Arc<CodeCache>> { ACTIVE.with(|c| c.borrow().clone()) }

    pub(crate) fn compile_cold(jit: &Jit, module: &i::Module) -> Result<(Code, bool), JitError> {
        compile(jit, module, false)
    }
    pub(crate) fn compile_speed(jit: &Jit, module: &i::Module) -> Result<Code, JitError> {
        compile(jit, module, true).map(|(c, _)| c)
    }
    fn compile(jit: &Jit, module: &i::Module, speed: bool) -> Result<(Code, bool), JitError> {
        let cache = active();
        let mut thread_jit = cache.as_ref().map(|_| jit.clone());
        // Literal imports replaced every Static operand; omit their unused Rc addresses
        // from both executable relocation data and the persistent cache's symbol table.
        if let Some(jit) = &mut thread_jit { jit.static_keys.clear(); }
        let jit = thread_jit.as_ref().unwrap_or(jit);
        let build = || if speed { jit.compile(module).map(|c| (c, true)) }
            else { jit.compile_with_cached_speed(module) };
        let Some(cache) = cache else { return build().map(|(c, s)| (Code::local(c), s)); };
        // Never allow machine code to reach a thread-local static allocation.
        let mut has_static = false;
        for f in &module.funcs {
            ptl_jit::cache::inspect_block(&f.body, &mut |e| {
                has_static |= matches!(e.kind, i::ExprKind::Static(..));
            });
        }
        if has_static { return Err(JitError::Codegen("thread code contains a static value".into())); }
        // Include the full address-free IR, not just names: differing type/host-ID layouts
        // must never share an ABI. This runs only on group entry/tier-up, never per hot call.
        let key = format!("{module:?}");
        let cell = {
            let mut entries = cache.entries.lock().unwrap_or_else(|e| e.into_inner());
            // A worker arriving after optimization enters the existing speed artifact directly.
            if !speed {
                if let Some(Ok((code, _))) = entries.get(&(true, key.clone())).and_then(|c| c.get()) {
                    return Ok((Code { local: None, shared: Some(code.clone()), reused: true }, true));
                }
            }
            entries.entry((speed, key)).or_default().clone()
        };
        let mut reused = true;
        let artifact = cell.get_or_init(|| {
            reused = false;
            build().map(|(c, s)| (Arc::new(SharedCode(c)), s)).map_err(|e| e.to_string())
        });
        match artifact {
            Ok((code, preferred)) => Ok((Code { local: None, shared: Some(code.clone()), reused }, *preferred)),
            Err(e) => Err(JitError::Codegen(e.clone())),
        }
    }

    /// Replace Rc string addresses with pure calls retaining the calling worker's literal.
    /// The literal text enters the import name, hence both in-memory and persistent keys.
    pub(crate) fn prepare_lower(lower: &mut crate::jit::Lowered) {
        let Some(cache) = active() else { return; };
        let mut literals = HashMap::new();
        let mut values = HashMap::new();
        for f in &mut lower.module.funcs {
            crate::jit::walk::visit_block(&mut f.body, &mut |e| {
                let i::ExprKind::Static(ty, pointer) = e.kind else { return; };
                let Some(text) = lower.constants.text(pointer) else { return; };
                let id = *literals.entry((ty, text.to_string())).or_insert_with(|| {
                    let id = i::HostId(lower.module.hosts.len() as u32);
                    let name = format!("$thread_constant:{text:?}");
                    lower.module.hosts.push(i::HostImport { name: name.clone(), params: vec![], ret: Some(ty) });
                    lower.hosts.push(crate::jit::HostBinding { id, operation: name, tensor: None });
                    // SAFETY: Constants::text recognized this worker's live Rc<Value>
                    // allocation. Retain it locally; executable/shared metadata gets only
                    // an import ID and text, never this pointer or its Rc count.
                    let pointer = pointer as *const Value;
                    let value = unsafe {
                        std::rc::Rc::increment_strong_count(pointer);
                        std::rc::Rc::from_raw(pointer)
                    };
                    values.insert(id.0, value);
                    id
                });
                e.kind = i::ExprKind::CallHost(id, vec![]);
            });
        }
        LITERALS.with(|v| *v.borrow_mut() = Some((cache, values)));
    }
    pub(crate) unsafe extern "C" fn constant(_: *mut RtCtx, id: u32, _: *const u64) -> u64 {
        LITERALS.with(|values| {
            let values = values.borrow();
            let value = &values.as_ref().expect("thread literal scope").1[&id];
            std::rc::Rc::into_raw(value.clone()) as u64
        })
    }
}
#[cfg(feature = "jit")]
pub(crate) use native::{Code, compile_cold, compile_speed, constant, prepare_lower};
#[cfg(feature = "jit")]
use native::{CodeCache, CodeScope};
