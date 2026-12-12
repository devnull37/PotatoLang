//! The memory ABI shared by generated code, the call boundary and the runtime helpers.
//!
//! # Values in registers ("slots")
//!
//! A value of any IR type is a fixed sequence of machine slots: `i64` and `f64` are one slot,
//! `bool` is one `i8` slot, a record is the concatenation of its fields' slots, `T | None` is an
//! `i8` tag (1 = present) followed by the slots of `T` (all zero when the tag is 0), and lists,
//! handles and tensors are one pointer slot. Functions take and return values as slots.
//!
//! # Memory layout of list elements
//!
//! Inside a list, an element stores its slots in order, each at its natural alignment (8 bytes
//! for `i64`/`f64`/pointers, 1 byte for `bool`/tags), and the element size is rounded up to the
//! largest alignment. So `list[float]` is a plain `f64` array, `list[bool]` a byte array and
//! `list[Point]` an array of 16-byte `{x, y}` structs.
//!
//! # Lists
//!
//! A list is a pointer to one heap block: a [`ListHdr`] followed by `cap` elements at offset
//! [`LIST_DATA`]. The reference count is non-atomic. A write to a list whose count is above 1
//! first copies it (copy-on-write); a unique list is updated in place.
//!
//! # Ownership
//!
//! Every list, handle and tensor slot owns one reference. Function arguments and return values
//! are owned (moved); host function arguments are borrowed and host results are owned. A null
//! pointer is allowed in slots that are never read (the inner slots of `None`, unassigned
//! locals) and is ignored by retain/release. When a runtime error unwinds compiled code, the
//! references held by the unwound frames are leaked (a fault aborts the program).
//!
//! # Tensors
//!
//! A tensor is a pointer to a [`TensorDesc`]. Generated code reads `rank`, `shape`, `strides`
//! and `data` directly, increments and decrements `rc` inline, and calls `drop` when `rc`
//! reaches 0. The embedder (the tensor runtime) creates descriptors.

use std::alloc::{alloc, alloc_zeroed, dealloc, realloc, Layout};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::offset_of;
use std::sync::Mutex;

use crate::error::ErrorKind;
use crate::runtime::RtCtx;

/// Header of a list block. Elements start at [`LIST_DATA`].
#[repr(C)]
pub struct ListHdr {
    pub rc: i64,
    pub len: i64,
    pub cap: i64,
    pub info: *const ElemInfo,
}

pub const LIST_RC: i32 = offset_of!(ListHdr, rc) as i32;
pub const LIST_LEN: i32 = offset_of!(ListHdr, len) as i32;
pub const LIST_CAP: i32 = offset_of!(ListHdr, cap) as i32;
/// Byte offset of element 0.
pub const LIST_DATA: i32 = 32;
const LIST_ALIGN: usize = 16;
/// Largest list allocation (bytes); above it allocation is a `Memory` error.
pub const MAX_LIST_BYTES: usize = 1 << 40;

/// Retain/release functions of a handle type (registered on the `Jit`).
pub type HandleFn = unsafe extern "C" fn(*mut c_void);

/// One slot of an element, at a byte offset inside the element.
#[derive(Clone, Copy, Debug)]
pub enum SlotKind {
    I64,
    F64,
    /// `bool` (one byte, 0 or 1).
    Bool,
    /// The tag of `T | None` (one byte).
    Tag,
    /// A list; its elements are described by the list block's own `info`.
    List,
    Handle { retain: HandleFn, release: HandleFn },
    Tensor,
}

impl SlotKind {
    pub fn size(self) -> usize {
        match self {
            SlotKind::Bool | SlotKind::Tag => 1,
            _ => 8,
        }
    }
    pub fn is_rc(self) -> bool {
        matches!(self, SlotKind::List | SlotKind::Handle { .. } | SlotKind::Tensor)
    }
}

/// Describes the elements of a list (size and slot layout). Interned for the life of the
/// process, so list blocks never outlive their descriptor.
#[derive(Debug)]
pub struct ElemInfo {
    pub size: usize,
    pub align: usize,
    pub slots: Vec<(usize, SlotKind)>,
    /// Elements contain at least one reference-counted slot.
    pub has_rc: bool,
}

static ELEM_INFOS: Mutex<Option<HashMap<Vec<(usize, SlotKindKey)>, &'static ElemInfo>>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SlotKindKey {
    I64,
    F64,
    Bool,
    Tag,
    List,
    Handle(usize, usize),
    Tensor,
}

impl From<SlotKind> for SlotKindKey {
    fn from(k: SlotKind) -> Self {
        match k {
            SlotKind::I64 => SlotKindKey::I64,
            SlotKind::F64 => SlotKindKey::F64,
            SlotKind::Bool => SlotKindKey::Bool,
            SlotKind::Tag => SlotKindKey::Tag,
            SlotKind::List => SlotKindKey::List,
            SlotKind::Handle { retain, release } => SlotKindKey::Handle(retain as usize, release as usize),
            SlotKind::Tensor => SlotKindKey::Tensor,
        }
    }
}

/// Lay out a sequence of slots as one element (natural alignment, size rounded up) and return
/// the interned descriptor.
pub fn elem_info(kinds: &[SlotKind]) -> &'static ElemInfo {
    let mut off = 0usize;
    let mut align = 1usize;
    let mut slots = Vec::with_capacity(kinds.len());
    for k in kinds {
        let s = k.size();
        off = off.next_multiple_of(s);
        slots.push((off, *k));
        off += s;
        align = align.max(s);
    }
    let size = off.next_multiple_of(align).max(1);
    let key: Vec<(usize, SlotKindKey)> = slots.iter().map(|(o, k)| (*o, SlotKindKey::from(*k))).collect();
    let mut g = ELEM_INFOS.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    if let Some(i) = map.get(&key) {
        return i;
    }
    let has_rc = slots.iter().any(|(_, k)| k.is_rc());
    let info: &'static ElemInfo = Box::leak(Box::new(ElemInfo { size, align, slots, has_rc }));
    map.insert(key, info);
    info
}

const LIST_POOL_SLOTS: usize = 4;
const LIST_POOL_MAX_BYTES: usize = 256 * 1024;

struct ListPool {
    entries: Vec<(*mut u8, Layout)>,
}

impl ListPool {
    const fn new() -> Self {
        Self { entries: Vec::new() }
    }
    fn clear(&mut self) {
        for (p, layout) in self.entries.drain(..) {
            unsafe { dealloc(p, layout); }
        }
    }
}

impl Drop for ListPool {
    fn drop(&mut self) {
        self.clear();
    }
}

thread_local! {
    static LIVE_LISTS: Cell<i64> = const { Cell::new(0) };
    static LIST_POOL_ENABLED: Cell<bool> = const { Cell::new(true) };
    static LIST_POOL: RefCell<ListPool> = const { RefCell::new(ListPool::new()) };
}

/// Enable or disable the thread-local list buffer recycle pool.
/// Disabling immediately drains any cached buffers so memory accounting (R224) stays exact.
pub fn set_list_pool_enabled(enabled: bool) -> bool {
    let prev = LIST_POOL_ENABLED.try_with(|c| c.replace(enabled)).unwrap_or(false);
    if !enabled {
        clear_list_pool();
    }
    prev
}

/// Immediately free all buffers held in the thread-local list recycle pool.
pub fn clear_list_pool() {
    let _ = LIST_POOL.try_with(|pool| pool.borrow_mut().clear());
}

/// Number of list blocks allocated and not yet freed on this thread (for leak tests).
pub fn live_lists() -> i64 {
    LIVE_LISTS.try_with(|c| c.get()).unwrap_or(0)
}

fn block_layout(cap: usize, size: usize) -> Option<Layout> {
    let bytes = cap.checked_mul(size)?.checked_add(LIST_DATA as usize)?;
    if bytes > MAX_LIST_BYTES {
        return None;
    }
    Layout::from_size_align(bytes, LIST_ALIGN).ok()
}

fn list_alloc_raw(info: &'static ElemInfo, len: usize, zeroed: bool) -> *mut ListHdr {
    let Some(layout) = block_layout(len, info.size) else {
        return std::ptr::null_mut();
    };
    let mut from_pool = false;
    let pool_enabled = LIST_POOL_ENABLED.try_with(|c| c.get()).unwrap_or(false);
    let raw = if layout.size() <= LIST_POOL_MAX_BYTES && pool_enabled {
        LIST_POOL
            .try_with(|pool| {
                let mut p = pool.borrow_mut();
                if let Some(pos) = p.entries.iter().rposition(|(_, l)| l.size() == layout.size() && l.align() == layout.align()) {
                    from_pool = true;
                    Some(p.entries.swap_remove(pos).0)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
    } else {
        None
    };
    let p = match raw {
        Some(ptr) => {
            if zeroed && len > 0 {
                unsafe { std::ptr::write_bytes(ptr.add(LIST_DATA as usize), 0, len * info.size); }
            }
            ptr as *mut ListHdr
        }
        None => {
            let ptr = unsafe { if zeroed { alloc_zeroed(layout) } else { alloc(layout) } };
            if ptr.is_null() {
                return std::ptr::null_mut();
            }
            ptr as *mut ListHdr
        }
    };
    unsafe {
        (*p).rc = 1;
        (*p).len = len as i64;
        (*p).cap = len as i64;
        (*p).info = info;
    }
    let _ = from_pool;
    let _ = LIVE_LISTS.try_with(|c| c.set(c.get() + 1));
    p
}

/// Allocate a list with `len` zeroed elements (`cap == len`), or null if too big.
pub fn list_alloc(info: &'static ElemInfo, len: usize) -> *mut ListHdr {
    list_alloc_raw(info, len, true)
}

/// Allocate a list with `len` uninitialized element slots (`cap == len`), for callers that
/// immediately initialize every slot.
fn list_alloc_uninit(info: &'static ElemInfo, len: usize) -> *mut ListHdr {
    list_alloc_raw(info, len, false)
}

/// Address of element `i`.
///
/// # Safety
/// `p` must be a live list block and `i <= cap`.
pub unsafe fn elem_ptr(p: *mut ListHdr, i: usize) -> *mut u8 {
    (p as *mut u8).add(LIST_DATA as usize + i * (*(*p).info).size)
}

/// Retain every reference-counted slot of the element at `e`.
///
/// # Safety
/// `e` must point at an element described by `info`.
pub unsafe fn retain_elem(info: &ElemInfo, e: *const u8) {
    for (off, k) in &info.slots {
        if k.is_rc() {
            retain_slot(*k, *(e.add(*off) as *const *mut c_void));
        }
    }
}

/// Release every reference-counted slot of the element at `e`.
///
/// # Safety
/// `e` must point at an element described by `info`.
pub unsafe fn release_elem(info: &ElemInfo, e: *const u8) {
    for (off, k) in &info.slots {
        if k.is_rc() {
            release_slot(*k, *(e.add(*off) as *const *mut c_void));
        }
    }
}

/// # Safety
/// `p` must be null or a live object of the slot's kind.
pub unsafe fn retain_slot(k: SlotKind, p: *mut c_void) {
    if p.is_null() {
        return;
    }
    match k {
        SlotKind::List => (*(p as *mut ListHdr)).rc += 1,
        SlotKind::Tensor => (*(p as *mut TensorDesc)).rc += 1,
        SlotKind::Handle { retain, .. } => retain(p),
        _ => {}
    }
}

/// # Safety
/// `p` must be null or a live object of the slot's kind owning the released reference.
pub unsafe fn release_slot(k: SlotKind, p: *mut c_void) {
    if p.is_null() {
        return;
    }
    match k {
        SlotKind::List => list_release(p as *mut ListHdr),
        SlotKind::Tensor => tensor_release(p as *mut TensorDesc),
        SlotKind::Handle { release, .. } => release(p),
        _ => {}
    }
}

/// Drop one reference to a list (null is ignored).
///
/// # Safety
/// `p` must be null or a live list block.
pub unsafe fn list_release(p: *mut ListHdr) {
    if p.is_null() {
        return;
    }
    (*p).rc -= 1;
    if (*p).rc == 0 {
        rt_list_free(p);
    }
}

/// Drop one reference to a tensor (null is ignored).
///
/// # Safety
/// `p` must be null or a live descriptor.
pub unsafe fn tensor_release(p: *mut TensorDesc) {
    if p.is_null() {
        return;
    }
    (*p).rc -= 1;
    if (*p).rc == 0 {
        if let Some(d) = (*p).drop {
            d(p);
        }
    }
}

/// Free a list block whose count reached 0 (releases the elements first).
pub(crate) extern "C" fn rt_list_free(p: *mut ListHdr) {
    unsafe {
        let info = &*(*p).info;
        if info.has_rc {
            for i in 0..(*p).len as usize {
                release_elem(info, elem_ptr(p, i));
            }
        }
        let layout = block_layout((*p).cap as usize, info.size).expect("layout of a live block");
        let pool_enabled = LIST_POOL_ENABLED.try_with(|c| c.get()).unwrap_or(false);
        let mut cached = false;
        let mut evicted = None;
        if layout.size() <= LIST_POOL_MAX_BYTES && pool_enabled {
            let _ = LIST_POOL.try_with(|pool| {
                let mut pool = pool.borrow_mut();
                if pool.entries.len() >= LIST_POOL_SLOTS {
                    evicted = Some(pool.entries.remove(0));
                }
                pool.entries.push((p as *mut u8, layout));
                cached = true;
            });
        }
        if cached {
            if let Some((old, old_layout)) = evicted {
                dealloc(old, old_layout);
            }
        } else {
            dealloc(p as *mut u8, layout);
        }
    }
    let _ = LIVE_LISTS.try_with(|c| c.set(c.get() - 1));
}

/// A unique copy of a shared list (`rc > 1`): the copy has `rc == 1` and the original loses
/// the reference the caller held.
///
/// # Safety
/// `ctx` and `p` must be live; the caller must own a reference to `p`.
pub unsafe extern "C" fn rt_list_unique(ctx: *mut RtCtx, p: *mut ListHdr) -> *mut ListHdr {
    unsafe { list_copy(ctx, p, (*p).len as usize) }
}

unsafe fn list_copy(ctx: *mut RtCtx, p: *mut ListHdr, cap: usize) -> *mut ListHdr {
    let info = &*(*p).info;
    let len = (*p).len as usize;
    let _profile_cost = crate::profiling::cost("P801", len * info.size);
    let q = list_alloc_uninit(info, cap.max(len));
    if q.is_null() {
        (*ctx).raise_kind(ErrorKind::Memory, None);
        return p;
    }
    (*q).len = len as i64;
    std::ptr::copy_nonoverlapping(elem_ptr(p, 0), elem_ptr(q, 0), len * info.size);
    if info.has_rc {
        for i in 0..len {
            retain_elem(info, elem_ptr(q, i));
        }
    }
    list_release(p);
    q
}

/// Make `p` unique with room for one more element (for `append`).
///
/// # Safety
/// `ctx` and `p` must be live; the caller must own a reference to `p`.
pub unsafe extern "C" fn rt_list_grow(ctx: *mut RtCtx, p: *mut ListHdr) -> *mut ListHdr {
    unsafe {
        let len = (*p).len as usize;
        let want = if len < (*p).cap as usize { (*p).cap as usize } else { (len * 2).max(4) };
        if (*p).rc != 1 {
            return list_copy(ctx, p, want);
        }
        if len < (*p).cap as usize {
            return p;
        }
        let info = &*(*p).info;
        let (Some(old), Some(new)) = (block_layout((*p).cap as usize, info.size), block_layout(want, info.size)) else {
            (*ctx).raise_kind(ErrorKind::Memory, None);
            return p;
        };
        let _profile_cost = crate::profiling::cost("P803", new.size());
        let q = realloc(p as *mut u8, old, new.size()) as *mut ListHdr;
        if q.is_null() {
            (*ctx).raise_kind(ErrorKind::Memory, None);
            return p;
        }
        (*q).cap = want as i64;
        q
    }
}

/// A new list with `len` (clamped to >= 0) zeroed elements, or a `Memory` error.
pub(crate) extern "C" fn rt_list_new(ctx: *mut RtCtx, info: *const ElemInfo, len: i64) -> *mut ListHdr {
    let p = list_alloc(unsafe { &*info }, len.max(0) as usize);
    if p.is_null() {
        unsafe { (*ctx).raise_kind(ErrorKind::Memory, None) };
    }
    p
}

/// `[elem] * n`: copies the element at `e` `n` times (retaining its references `n` times; the
/// caller still owns the original).
pub(crate) extern "C" fn rt_list_repeat(ctx: *mut RtCtx, info: *const ElemInfo, e: *const u8, n: i64) -> *mut ListHdr {
    let info = unsafe { &*info };
    let n = n.max(0) as usize;
    if !info.has_rc && info.size == 8 {
        let val = unsafe { *(e as *const u64) };
        let p = if val == 0 { list_alloc(info, n) } else { list_alloc_uninit(info, n) };
        if p.is_null() {
            unsafe { (*ctx).raise_kind(ErrorKind::Memory, None) };
            return p;
        }
        if val != 0 && n > 0 {
            unsafe {
                let dst = std::slice::from_raw_parts_mut((p as *mut u8).add(LIST_DATA as usize) as *mut u64, n);
                dst.fill(val);
            }
        }
        return p;
    }
    let p = list_alloc_uninit(info, n);
    if p.is_null() {
        unsafe { (*ctx).raise_kind(ErrorKind::Memory, None) };
        return p;
    }
    unsafe {
        let sz = info.size;
        let base = (p as *mut u8).add(LIST_DATA as usize);
        for i in 0..n {
            std::ptr::copy_nonoverlapping(e, base.add(i * sz), sz);
            if info.has_rc {
                retain_elem(info, e);
            }
        }
    }
    p
}

/// Structural equality of two lists of the same type (no handles/tensors inside).
pub(crate) extern "C" fn rt_list_eq(a: *mut ListHdr, b: *mut ListHdr) -> u8 {
    unsafe { list_eq(a, b) as u8 }
}

unsafe fn list_eq(a: *mut ListHdr, b: *mut ListHdr) -> bool {
    if a == b {
        return true;
    }
    let la = if a.is_null() { 0 } else { (*a).len };
    let lb = if b.is_null() { 0 } else { (*b).len };
    if la != lb {
        return false;
    }
    if la == 0 {
        return true;
    }
    let info = &*(*a).info;
    for i in 0..la as usize {
        let (x, y) = (elem_ptr(a, i), elem_ptr(b, i));
        for (off, k) in &info.slots {
            let (px, py) = (x.add(*off), y.add(*off));
            let same = match k {
                SlotKind::I64 => *(px as *const i64) == *(py as *const i64),
                SlotKind::F64 => *(px as *const f64) == *(py as *const f64),
                SlotKind::Bool | SlotKind::Tag => *px == *py,
                SlotKind::List => list_eq(*(px as *const *mut ListHdr), *(py as *const *mut ListHdr)),
                SlotKind::Handle { .. } | SlotKind::Tensor => *(px as *const usize) == *(py as *const usize),
            };
            if !same {
                return false;
            }
        }
    }
    true
}

/// Raise `IndexOutOfRange` for a list index.
pub(crate) extern "C" fn rt_index_error(ctx: *mut RtCtx, idx: i64, len: i64) {
    let msg = format!("index {idx} is out of range for a list of length {len}");
    unsafe { (*ctx).raise_kind(ErrorKind::IndexOutOfRange, Some(msg)) };
}

/// Raise `IndexOutOfRange` for a tensor index (`axis` is the axis, `size` its length).
pub(crate) extern "C" fn rt_tensor_index_error(ctx: *mut RtCtx, idx: i64, axis: i64, size: i64) {
    let msg = format!("index {idx} is out of range for axis {axis} with size {size}");
    unsafe { (*ctx).raise_kind(ErrorKind::IndexOutOfRange, Some(msg)) };
}

/// Raise `IndexOutOfRange` for a tensor axis.
pub(crate) extern "C" fn rt_axis_error(ctx: *mut RtCtx, axis: i64, rank: i64) {
    let msg = format!("axis {axis} is out of range for a tensor of rank {rank}");
    unsafe { (*ctx).raise_kind(ErrorKind::IndexOutOfRange, Some(msg)) };
}

/// A tensor descriptor (see the module docs). `#[repr(C)]`; generated code uses the
/// `TENSOR_*` offsets.
#[repr(C)]
pub struct TensorDesc {
    /// Non-atomic reference count.
    pub rc: i64,
    /// [`crate::ir::DType`] code.
    pub dtype: u32,
    pub rank: u32,
    /// Address of element `[0, 0, ...]` (the view offset is already applied).
    pub data: *mut u8,
    /// `rank` dims.
    pub shape: *const i64,
    /// `rank` strides, in elements (0 for a broadcast axis).
    pub strides: *const i64,
    /// Called when `rc` reaches 0 (frees the descriptor and drops the owner's buffer).
    pub drop: Option<unsafe extern "C" fn(*mut TensorDesc)>,
    /// Free for the tensor runtime (e.g. the owning `ptl_tensor` object).
    pub owner: *mut c_void,
}

pub const TENSOR_RC: i32 = offset_of!(TensorDesc, rc) as i32;
pub const TENSOR_DTYPE: i32 = offset_of!(TensorDesc, dtype) as i32;
pub const TENSOR_RANK: i32 = offset_of!(TensorDesc, rank) as i32;
pub const TENSOR_DATA: i32 = offset_of!(TensorDesc, data) as i32;
pub const TENSOR_SHAPE: i32 = offset_of!(TensorDesc, shape) as i32;
pub const TENSOR_STRIDES: i32 = offset_of!(TensorDesc, strides) as i32;
pub const TENSOR_DROP: i32 = offset_of!(TensorDesc, drop) as i32;

/// Called by generated code when a tensor's count reaches 0.
pub(crate) extern "C" fn rt_tensor_drop(p: *mut TensorDesc) {
    unsafe {
        if let Some(d) = (*p).drop {
            d(p);
        }
    }
}
