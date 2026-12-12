//! Reverse-mode autodiff on a tape (Wengert list).
//!
//! While a [`GradTape`] is active on the current thread, every differentiable
//! op whose inputs are tracked appends one node: input node ids plus a VJP
//! closure that owns exactly the values it needs. [`GradTape::gradient`] walks
//! the nodes backwards, accumulating gradients, and frees each closure (and
//! its saved tensors) as soon as it has run.
//!
//! The high-level entry point is [`grad`]:
//!
//! ```
//! use ptl_tensor::{grad, Tensor};
//! let w = Tensor::from_vec(vec![1.0f32, 2.0, 3.0], &[3]).unwrap();
//! let (loss, g) = grad(|p| p[0].mul(&p[0])?.sum(), &[&w]).unwrap();
//! assert_eq!(loss.item().unwrap(), 14.0);
//! assert_eq!(g[0].to_vec::<f32>().unwrap(), vec![2.0, 4.0, 6.0]);
//! ```

use crate::dtype::DType;
use crate::error::{bail, Result};
use crate::tensor::Tensor;
use std::cell::{Cell, RefCell};
use std::alloc::{alloc, dealloc, handle_alloc_error, Layout};
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Link from a tensor to its node on a specific tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeRef {
    tape: u64,
    idx: usize,
}

/// VJP: given the output gradient and which inputs need a gradient, return
/// one optional gradient per input (same shape and dtype as that input).
type VjpResult = Result<Vec<Option<Tensor>>>;

/// Type-erased closure in the tape's bump arena. Each closure is consumed or
/// dropped exactly once, before the arena's pages are released.
struct Vjp {
    ptr: Option<NonNull<u8>>,
    call: unsafe fn(NonNull<u8>, &Tensor, &[bool]) -> VjpResult,
    drop: unsafe fn(NonNull<u8>),
}
impl Vjp {
    fn run(mut self, g: &Tensor, need: &[bool]) -> VjpResult {
        // SAFETY: allocation contains the F used to install this call function;
        // taking the pointer prevents Drop from destroying a consumed closure.
        unsafe { (self.call)(self.ptr.take().unwrap(), g, need) }
    }
}
impl Drop for Vjp {
    fn drop(&mut self) {
        if let Some(ptr) = self.ptr.take() {
            // SAFETY: the owning Tape drops nodes before its arena pages.
            unsafe { (self.drop)(ptr) }
        }
    }
}
struct Page { ptr: NonNull<u8>, layout: Layout, used: usize }
#[derive(Default)]
struct Arena { pages: Vec<Page> }
impl Arena {
    fn save<F>(&mut self, f: F) -> Vjp
    where F: FnOnce(&Tensor, &[bool]) -> VjpResult + 'static {
        let layout = Layout::new::<F>();
        let fits = self.pages.last().is_some_and(|p| {
            p.layout.align() >= layout.align()
                && p.used.next_multiple_of(layout.align()) + layout.size().max(1) <= p.layout.size()
        });
        if !fits {
            let page_layout = Layout::from_size_align(16384.max(layout.size()), 64.max(layout.align())).unwrap();
            // SAFETY: page_layout is nonzero and valid; freed with this layout.
            let ptr = NonNull::new(unsafe { alloc(page_layout) }).unwrap_or_else(|| handle_alloc_error(page_layout));
            self.pages.push(Page { ptr, layout: page_layout, used: 0 });
        }
        let page = self.pages.last_mut().unwrap();
        let offset = page.used.next_multiple_of(layout.align());
        page.used = offset + layout.size().max(1);
        // SAFETY: aligned, non-overlapping slot inside a live page, large
        // enough for F. All pages have stable addresses as the Vec grows.
        let ptr = unsafe { NonNull::new_unchecked(page.ptr.as_ptr().add(offset)) };
        unsafe { ptr.cast::<F>().as_ptr().write(f) };
        unsafe fn call<F: FnOnce(&Tensor, &[bool]) -> VjpResult>(ptr: NonNull<u8>, g: &Tensor, need: &[bool]) -> VjpResult {
            // SAFETY: caller installed F in this slot and consumes it once.
            let f = unsafe { ptr.cast::<F>().as_ptr().read() };
            f(g, need)
        }
        unsafe fn drop_f<F>(ptr: NonNull<u8>) {
            // SAFETY: caller installed F and has not consumed it.
            unsafe { ptr.cast::<F>().as_ptr().drop_in_place() };
        }
        Vjp { ptr: Some(ptr), call: call::<F>, drop: drop_f::<F> }
    }
}
impl Drop for Arena {
    fn drop(&mut self) {
        for page in &self.pages {
            // SAFETY: all saved closures have been consumed/dropped by now.
            unsafe { dealloc(page.ptr.as_ptr(), page.layout) }
        }
    }
}

struct Node {
    inputs: Vec<Option<usize>>,
    vjp: Option<Vjp>,
    shape: Vec<usize>,
    dtype: DType,
}

struct Tape {
    id: u64,
    nodes: Vec<Node>,
    // Field drop order matters: nodes own destructors for arena closures.
    arena: Arena,
}

thread_local! {
    static TAPE: RefCell<Option<Tape>> = const { RefCell::new(None) };
    static NO_GRAD: Cell<u32> = const { Cell::new(0) };
}

static NEXT_TAPE: AtomicU64 = AtomicU64::new(1);

fn active_tape_id() -> Option<u64> {
    TAPE.with(|t| t.borrow().as_ref().map(|t| t.id))
}

/// True when ops on this thread are being recorded.
pub fn is_grad_enabled() -> bool {
    NO_GRAD.with(|c| c.get()) == 0 && active_tape_id().is_some()
}

pub(crate) fn is_tracked(t: &Tensor) -> bool {
    match (t.node, active_tape_id()) {
        (Some(n), Some(id)) => n.tape == id,
        _ => false,
    }
}

/// True if recording is on and any of `inputs` is tracked.
#[inline]
pub(crate) fn needs_record(inputs: &[&Tensor]) -> bool {
    if inputs.iter().all(|t| t.node.is_none()) {
        return false;
    }
    needs_record_slow(inputs)
}

#[inline(never)]
fn needs_record_slow(inputs: &[&Tensor]) -> bool {
    if NO_GRAD.with(|c| c.get()) != 0 {
        return false;
    }
    match active_tape_id() {
        Some(id) => inputs.iter().any(|t| t.dtype().is_float() && t.node.map(|n| n.tape == id).unwrap_or(false)),
        None => false,
    }
}

/// Attach a node to `out` if recording is on and an input is tracked.
#[inline]
pub(crate) fn record<F>(mut out: Tensor, inputs: &[&Tensor], vjp: F) -> Tensor
where
    F: FnOnce(&Tensor, &[bool]) -> Result<Vec<Option<Tensor>>> + 'static,
{
    out.node = None;
    if inputs.iter().all(|t| t.node.is_none()) || !out.dtype().is_float() {
        return out;
    }
    record_slow(out, inputs, vjp)
}

#[inline(never)]
fn record_slow<F>(mut out: Tensor, inputs: &[&Tensor], vjp: F) -> Tensor
where
    F: FnOnce(&Tensor, &[bool]) -> Result<Vec<Option<Tensor>>> + 'static,
{
    if NO_GRAD.with(|c| c.get()) != 0 {
        return out;
    }
    TAPE.with(|cell| {
        let mut b = cell.borrow_mut();
        let Some(tape) = b.as_mut() else { return out };
        let ins: Vec<Option<usize>> = inputs
            .iter()
            .map(|t| if t.dtype().is_float() { t.node.filter(|n| n.tape == tape.id).map(|n| n.idx) } else { None })
            .collect();
        if ins.iter().all(|x| x.is_none()) {
            return out;
        }
        let idx = tape.nodes.len();
        let vjp = tape.arena.save(vjp);
        tape.nodes.push(Node { inputs: ins, vjp: Some(vjp), shape: out.shape.to_vec(), dtype: out.dtype() });
        out.node = Some(NodeRef { tape: tape.id, idx });
        out
    })
}

/// RAII guard that turns recording off until dropped.
pub struct NoGradGuard {
    _private: (),
}

impl NoGradGuard {
    #[allow(clippy::new_without_default)]
    pub fn new() -> NoGradGuard {
        NO_GRAD.with(|c| c.set(c.get() + 1));
        NoGradGuard { _private: () }
    }
}

impl Drop for NoGradGuard {
    fn drop(&mut self) {
        NO_GRAD.with(|c| c.set(c.get() - 1));
    }
}

/// Run `f` without recording any ops (like a `no_grad` block).
pub fn no_grad<R>(f: impl FnOnce() -> R) -> R {
    let _g = NoGradGuard::new();
    f()
}

/// An active gradient tape on the current thread. One tape per thread at a
/// time; it is cleared when the `GradTape` is dropped or consumed.
///
/// ```
/// use ptl_tensor::{GradTape, Tensor};
/// let tape = GradTape::start().unwrap();
/// let x = tape.watch(&Tensor::from_vec(vec![3.0f32], &[1]).unwrap()).unwrap();
/// let y = x.mul(&x).unwrap().sum().unwrap();
/// let g = tape.gradient(&y, &[&x]).unwrap();
/// assert_eq!(g[0].to_vec::<f32>().unwrap(), vec![6.0]);
/// ```
pub struct GradTape {
    id: u64,
    // TLS ownership: a tape cannot be moved to another thread.
    _thread: PhantomData<Rc<()>>,
}

impl GradTape {
    /// Start recording. Fails if a tape is already active on this thread.
    pub fn start() -> Result<GradTape> {
        TAPE.with(|c| {
            let mut b = c.borrow_mut();
            if b.is_some() {
                bail!(Autograd, "a gradient tape is already active on this thread (nested grad is not supported)")
            }
            let id = NEXT_TAPE.fetch_add(1, Ordering::Relaxed);
            *b = Some(Tape { id, nodes: Vec::new(), arena: Arena::default() });
            Ok(GradTape { id, _thread: PhantomData })
        })
    }

    /// Return a tracked handle to `t` (a new leaf). Use the returned tensor in
    /// the computation and pass it to [`GradTape::gradient`].
    pub fn watch(&self, t: &Tensor) -> Result<Tensor> {
        if !t.dtype().is_float() {
            bail!(Autograd, "can only take gradients w.r.t. float tensors, got {}", t.dtype())
        }
        TAPE.with(|c| {
            let mut b = c.borrow_mut();
            let Some(tape) = b.as_mut().filter(|tp| tp.id == self.id) else {
                bail!(Autograd, "gradient tape is no longer active")
            };
            let idx = tape.nodes.len();
            tape.nodes.push(Node { inputs: vec![], vjp: None, shape: t.shape.to_vec(), dtype: t.dtype() });
            let mut w = t.clone();
            w.node = Some(NodeRef { tape: self.id, idx });
            Ok(w)
        })
    }

    /// Reverse pass: d(loss)/d(each of `wrt`). `loss` must be rank zero.
    /// Tensors that do not influence the loss get zero gradients.
    pub fn gradient(self, loss: &Tensor, wrt: &[&Tensor]) -> Result<Vec<Tensor>> {
        let tape = TAPE.with(|c| {
            let mut b = c.borrow_mut();
            if b.as_ref().is_some_and(|t| t.id == self.id) { b.take() } else { None }
        });
        let Some(mut tape) = tape else {
            bail!(Autograd, "gradient tape is no longer active")
        };
        if loss.ndim() != 0 {
            bail!(Autograd, "grad needs a scalar loss, got shape {:?}", loss.shape())
        }
        if !loss.dtype().is_float() {
            bail!(DType, "grad needs a float loss, got {}", loss.dtype())
        }
        let node_of = |t: &Tensor| t.node.filter(|n| n.tape == self.id).map(|n| n.idx);
        let nodes = &mut tape.nodes;
        let mut wanted = vec![false; nodes.len()];
        for t in wrt {
            if let Some(i) = node_of(t) {
                wanted[i] = true;
            }
        }
        let mut grads: Vec<Option<Tensor>> = (0..nodes.len()).map(|_| None).collect();
        let mut kept: Vec<Option<Tensor>> = (0..nodes.len()).map(|_| None).collect();
        let _ng = NoGradGuard::new();
        if let Some(root) = node_of(loss) {
            grads[root] = Some(Tensor::ones_dtype(loss.shape(), loss.dtype()));
            for i in (0..=root).rev() {
                let Some(g) = grads[i].take() else { continue };
                if wanted[i] {
                    kept[i] = Some(g.clone());
                }
                let (inputs, vjp) = {
                    let node = &mut nodes[i];
                    let Some(vjp) = node.vjp.take() else { continue };
                    (node.inputs.clone(), vjp)
                };
                let need: Vec<bool> = inputs.iter().map(|x| x.is_some()).collect();
                let gs = vjp.run(&g, &need)?;
                if gs.len() != inputs.len() {
                    bail!(Autograd, "internal: VJP returned {} gradients for {} inputs", gs.len(), inputs.len())
                }
                drop(g);
                for (inp, gi) in inputs.iter().zip(gs) {
                    let (Some(j), Some(gi)) = (inp, gi) else { continue };
                    let (want_shape, want_dt) = (&nodes[*j].shape, nodes[*j].dtype);
                    if gi.shape() != want_shape.as_slice() {
                        bail!(Autograd, "internal: VJP produced shape {:?}, expected {:?}", gi.shape(), want_shape)
                    }
                    let gi = if gi.dtype() != want_dt { gi.cast(want_dt)? } else { gi.detach() };
                    grads[*j] = Some(match grads[*j].take() {
                        Some(prev) => prev.add(&gi)?,
                        None => gi,
                    });
                }
            }
        }
        Ok(wrt
            .iter()
            .map(|t| match node_of(t).and_then(|i| kept[i].clone()) {
                Some(g) => g.contiguous().detach(),
                None => t.zeros_like(),
            })
            .collect())
    }
}

impl Drop for GradTape {
    fn drop(&mut self) {
        TAPE.with(|c| {
            let mut b = c.borrow_mut();
            if b.as_ref().map(|t| t.id == self.id).unwrap_or(false) {
                *b = None;
            }
        });
    }
}

/// Evaluate `f(params)` and the gradient of its scalar result w.r.t. each
/// parameter. Returns `(loss, grads)`; `loss` is detached.
pub fn grad<F>(f: F, params: &[&Tensor]) -> Result<(Tensor, Vec<Tensor>)>
where
    F: FnOnce(&[Tensor]) -> Result<Tensor>,
{
    let tape = GradTape::start()?;
    let watched: Vec<Tensor> = params.iter().map(|p| tape.watch(p)).collect::<Result<_>>()?;
    let loss = f(&watched)?;
    let refs: Vec<&Tensor> = watched.iter().collect();
    let grads = tape.gradient(&loss, &refs)?;
    Ok((loss.detach(), grads))
}

/// Explicit name for the frozen Rust API, which returns both loss and gradients.
pub fn value_and_grad<F>(f: F, params: &[&Tensor]) -> Result<(Tensor, Vec<Tensor>)>
where F: FnOnce(&[Tensor]) -> Result<Tensor> {
    grad(f, params)
}

/// Central-difference settings. f64 checks honor these tolerances exactly;
/// f32 checks also allow the rounding error of the two sampled losses.
#[derive(Clone, Copy, Debug)]
pub struct GradCheckOptions {
    pub rtol: f64,
    pub atol: f64,
}
impl Default for GradCheckOptions {
    fn default() -> Self { Self { rtol: 1e-6, atol: 1e-8 } }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct GradCheckReport {
    pub elements: usize,
    pub max_abs_error: f64,
    pub max_relative_error: f64,
}

/// Check every floating parameter element against central finite differences.
/// The callback must be deterministic and must return a scalar float tensor.
/// Inputs (including views) are never mutated. No tape survives this call,
/// including callback errors, failed assertions and unwinding.
pub fn assert_grad_close<F>(f: F, params: &[&Tensor], options: GradCheckOptions) -> Result<GradCheckReport>
where F: FnMut(&[Tensor]) -> Result<Tensor> {
    // Shared implementation also lets ptl_rt preserve a callback's own Fault.
    check_gradients(f, params, options)
}

fn check_gradients<F>(mut f: F, params: &[&Tensor], options: GradCheckOptions) -> Result<GradCheckReport>
where F: FnMut(&[Tensor]) -> Result<Tensor> {
    if !options.rtol.is_finite() || options.rtol < 0.0 || !options.atol.is_finite() || options.atol < 0.0 {
        bail!(Value, "gradient tolerances must be finite and nonnegative")
    }
    let (_, analytic) = grad(|p| f(p), params)?;
    let mut report = GradCheckReport::default();
    let mut trial: Vec<Tensor> = params.iter().map(|p| p.detach()).collect();
    for (pi, p) in params.iter().enumerate() {
        let base = p.to_f64_vec();
        let actual = analytic[pi].to_f64_vec();
        let precision = if p.dtype() == DType::F64 { f64::EPSILON } else { f32::EPSILON as f64 };
        for (i, (&x, &a)) in base.iter().zip(&actual).enumerate() {
            let h = precision.cbrt() * x.abs().max(1.0);
            let mut sample = |sign: f64| -> Result<(f64, f64, DType)> {
                let mut values = base.clone();
                values[i] = x + sign * h;
                trial[pi] = Tensor::from_f64s(&values, p.shape(), p.dtype())?;
                // Use the actual rounded perturbation for f32 parameters.
                let point = trial[pi].to_f64_vec()[i];
                let loss = no_grad(|| f(&trial))?;
                if loss.ndim() != 0 || !loss.dtype().is_float() {
                    bail!(Autograd, "assert_grad_close needs a scalar float loss")
                }
                Ok((loss.item()?, point, loss.dtype()))
            };
            let (plus, xp, dp) = sample(1.0)?;
            let (minus, xm, dm) = sample(-1.0)?;
            let numeric = (plus - minus) / (xp - xm);
            let err = (numeric - a).abs();
            let scale = numeric.abs().max(a.abs());
            let rounding = if dp == DType::F32 || dm == DType::F32 {
                2.0 * f32::EPSILON as f64 * (plus.abs() + minus.abs()) / (xp - xm).abs()
            } else { 0.0 };
            if !numeric.is_finite() || !a.is_finite() || err > options.atol + options.rtol * scale + rounding {
                bail!(Autograd, "gradient mismatch: parameter {pi}, element {i}: analytic {a}, finite difference {numeric}, absolute error {err}")
            }
            report.elements += 1;
            report.max_abs_error = report.max_abs_error.max(err);
            report.max_relative_error = report.max_relative_error.max(if scale > 0.0 { err / scale } else { 0.0 });
        }
        trial[pi] = p.detach();
    }
    Ok(report)
}

#[cfg(test)]
mod arena_tests {
    use super::*;
    struct Probe(Rc<Cell<usize>>);
    impl Drop for Probe { fn drop(&mut self) { self.0.set(self.0.get() + 1); } }
    #[test]
    fn closure_destructors_run_on_consumption_error_and_unreachable_nodes() {
        let drops = Rc::new(Cell::new(0));
        let mut arena = Arena::default();
        let mut pending = Vec::new();
        for _ in 0..3000 {
            let probe = Probe(drops.clone());
            let payload = [0u8; 32];
            pending.push(arena.save(move |_, _| {
                std::hint::black_box(payload);
                drop(probe);
                Ok(vec![])
            }));
        }
        assert!(arena.pages.len() > 1);
        for closure in pending.drain(..1500) { closure.run(&Tensor::scalar(0.0), &[]).unwrap(); }
        assert_eq!(drops.get(), 1500);
        drop(pending);
        assert_eq!(drops.get(), 3000);
        drop(arena);
        let tape = GradTape::start().unwrap();
        let x = tape.watch(&Tensor::scalar(2.0)).unwrap();
        let probe = Probe(drops.clone());
        let _unreachable = record(x.detach(), &[&x], move |_, _| {
            drop(probe);
            Ok(vec![None])
        });
        tape.gradient(&x, &[&x]).unwrap();
        assert_eq!(drops.get(), 3001);
        let tape = GradTape::start().unwrap();
        let x = tape.watch(&Tensor::scalar(2.0)).unwrap();
        let probe = Probe(drops.clone());
        let fail = record(x.detach(), &[&x], move |_, _| {
            drop(probe);
            bail!(Autograd, "test VJP error")
        });
        assert!(tape.gradient(&fail, &[&x]).is_err());
        assert_eq!(drops.get(), 3002);
        assert!(!is_grad_enabled());
    }
    #[test]
    fn arena_handles_overaligned_and_large_closures() {
        #[repr(align(256))]
        struct Aligned([u8; 20000]);
        let payload = Aligned([42; 20000]);
        let mut arena = Arena::default();
        let vjp = arena.save(move |_, _| {
            std::hint::black_box(&payload);
            assert_eq!(payload.0[19999], 42);
            Ok(vec![])
        });
        assert!(arena.pages[0].layout.align() >= 256);
        vjp.run(&Tensor::scalar(0.0), &[]).unwrap();
    }
}
