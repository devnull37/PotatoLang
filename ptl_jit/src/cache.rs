//! Relocatable native code. No raw process addresses are persisted.
//! Cache failures are misses; a cache is an optional performance hint.
use cranelift_codegen::{binemit::Reloc, Context};
use cranelift_module::{FuncId, ModuleReloc, ModuleRelocTarget};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
};

/// Compact structural key, preserving float bits, source lines, local names and
/// every IR operand. Static addresses are replaced by caller-supplied identities.
pub(crate) fn ir_key(m: &crate::ir::Module, statics: &std::collections::HashMap<usize,String>) -> Option<Vec<u8>> {
    use crate::ir::*;
    struct Key { bytes: Vec<u8>, last_line: Line }
    impl std::ops::Deref for Key {
        type Target = Vec<u8>;
        fn deref(&self) -> &Vec<u8> { &self.bytes }
    }
    impl std::ops::DerefMut for Key {
        fn deref_mut(&mut self) -> &mut Vec<u8> { &mut self.bytes }
    }
    fn line(out: &mut Key, n: Line) {
        // Preserve every line exactly; consecutive and repeated lines take one
        // byte instead of repeatedly encoding the absolute source position.
        let delta = n as i64 - out.last_line as i64;
        out.last_line = n;
        put(out, ((delta << 1) ^ (delta >> 63)) as u64);
    }
    // Most operands and tags are small. Fixed eight-byte fields made the key
    // larger than the machine code and dominated both lookup and checksumming.
    fn put(out: &mut Key, mut n: u64) {
        while n >= 128 { out.push(n as u8 | 128); n >>= 7; }
        out.push(n as u8);
    }
    fn bytes(out: &mut Key, value: &[u8]) {
        put(out, value.len() as u64); out.extend_from_slice(value);
    }
    fn ty(out: &mut Key, t: Ty) {
        match t {
            Ty::I64 => put(out,0), Ty::F64 => put(out,1), Ty::Bool => put(out,2),
            Ty::Rec(id) => { put(out,3); put(out,id.0 as u64); },
            Ty::List(id) => { put(out,4); put(out,id.0 as u64); },
            Ty::Opt(id) => { put(out,5); put(out,id.0 as u64); },
            Ty::Handle(id) => { put(out,6); put(out,id.0 as u64); },
            Ty::Tensor(dtype,rank) => { put(out,7); put(out,dtype as u64); put(out,rank as u64); },
        }
    }
    fn expr(out: &mut Key, e: &Expr, statics: &std::collections::HashMap<usize,String>) -> Option<()> {
        line(out,e.line);
        macro_rules! tag { ($n:expr) => { put(out,$n) }; }
        use ExprKind::*;
        match &e.kind {
            I64(n) => {tag!(0);put(out,*n as u64);},
            F64(n) => {tag!(1);put(out,n.to_bits());},
            Bool(n) => {tag!(2);put(out,*n as u64);},
            Local(n) => {tag!(3);put(out,n.0 as u64);},
            Unary(op,a) => {tag!(4);put(out,*op as u64);expr(out,a,statics)?;},
            Binary(op,a,b) => {tag!(5);put(out,*op as u64);expr(out,a,statics)?;expr(out,b,statics)?;},
            Cond(c,a,b) => {tag!(6);expr(out,c,statics)?;expr(out,a,statics)?;expr(out,b,statics)?;},
            Call(id,args) => {tag!(7);put(out,id.0 as u64);args_key(out,args,statics)?;},
            CallHost(id,args) => {tag!(8);put(out,id.0 as u64);args_key(out,args,statics)?;},
            NoneOf(t) => {tag!(9);ty(out,*t);},
            Some(t,a) => {tag!(10);ty(out,*t);expr(out,a,statics)?;},
            IsNone(a) => {tag!(11);expr(out,a,statics)?;},
            Unwrap(a) => {tag!(12);expr(out,a,statics)?;},
            Record(id,args) => {tag!(13);put(out,id.0 as u64);args_key(out,args,statics)?;},
            Field(a,id) => {tag!(14);put(out,*id as u64);expr(out,a,statics)?;},
            List(t,args) => {tag!(15);ty(out,*t);args_key(out,args,statics)?;},
            ListRepeat(t,a,b) => {tag!(16);ty(out,*t);expr(out,a,statics)?;expr(out,b,statics)?;},
            Len(a) => {tag!(17);expr(out,a,statics)?;},
            Index(a,b) => {tag!(18);expr(out,a,statics)?;expr(out,b,statics)?;},
            TensorDim(a,b) => {tag!(19);expr(out,a,statics)?;expr(out,b,statics)?;},
            TensorGet(a,args) => {tag!(20);expr(out,a,statics)?;args_key(out,args,statics)?;},
            Static(t,p) => {tag!(21);ty(out,*t);bytes(out,statics.get(&(*p as usize))?.as_bytes());},
        }
        Option::Some(())
    }
    fn args_key(out: &mut Key, args: &[Expr], statics: &std::collections::HashMap<usize,String>) -> Option<()> {
        put(out,args.len() as u64);for e in args {expr(out,e,statics)?;} Some(())
    }
    fn place(out: &mut Key, p: &Place, statics: &std::collections::HashMap<usize,String>) -> Option<()> {
        put(out,p.local.0 as u64);put(out,p.path.len() as u64);
        for step in &p.path {match step {
            PlaceElem::Field(n) => {put(out,0);put(out,*n as u64);},
            PlaceElem::Index(e) => {put(out,1);expr(out,e,statics)?;},
        }} Some(())
    }
    fn block(out: &mut Key, body: &[Stmt], statics: &std::collections::HashMap<usize,String>) -> Option<()> {
        put(out,body.len() as u64);
        let mut statements=body.iter().peekable();
        while let Some(s)=statements.next() {
            // Common checked scalar updates need no recursive key walk. The
            // distinct statement tag preserves the full operand and line tuple;
            // larger IDs/constants continue through the general encoding.
            if let StmtKind::Assign(p,e) = &s.kind {
                if p.path.is_empty() {
                    if let ExprKind::Binary(op,left,right) = &e.kind {
                        if let (ExprKind::Local(local),ExprKind::I64(n)) = (&left.kind,&right.kind) {
                            if p.local.0 <= 255 && local.0 <= 255 && *op as u64 <= 255 && (0..=255).contains(n) {
                                if e.line == s.line && left.line == s.line && right.line == s.line {
                                    let mut count=1; let mut last=s.line;
                                    while let Some(next)=statements.peek() {
                                        if last.checked_add(1) != Some(next.line) { break; }
                                        let StmtKind::Assign(next_place,next_expr)=&next.kind else { break; };
                                        if next_place.local != p.local || !next_place.path.is_empty() || next_expr.line != next.line { break; }
                                        let ExprKind::Binary(next_op,a,b)=&next_expr.kind else { break; };
                                        if next_op != op || a.line != next.line || b.line != next.line { break; }
                                        if !matches!((&a.kind,&b.kind),(ExprKind::Local(id),ExprKind::I64(value)) if id == local && value == n) { break; }
                                        last=next.line; count+=1; statements.next();
                                    }
                                    if count > 1 {
                                        // Count + first line reconstruct every consecutive
                                        // statement and expression line, without dropping any.
                                        line(out,s.line);
                                        out.extend_from_slice(&[13,p.local.0 as u8,local.0 as u8,*op as u8,*n as u8]);
                                        put(out,count); out.last_line=last;
                                        continue;
                                    }
                                }
                                let delta=s.line as i64-out.last_line as i64;
                                let encoded=((delta<<1)^(delta>>63)) as u64;
                                if encoded < 128 && e.line == s.line && left.line == s.line && right.line == s.line {
                                    out.extend_from_slice(&[encoded as u8,11,p.local.0 as u8,local.0 as u8,*op as u8,*n as u8,0,0,0]);
                                    out.last_line=s.line;
                                    continue;
                                }
                                line(out,s.line);
                                out.extend_from_slice(&[11,p.local.0 as u8,local.0 as u8,*op as u8,*n as u8]);
                                line(out,e.line); line(out,left.line); line(out,right.line);
                                continue;
                            }
                        }
                    }
                }
            }
            line(out,s.line);
            use StmtKind::*;
            match &s.kind {
                Set(id,e) => {put(out,0);put(out,id.0 as u64);expr(out,e,statics)?;},
                Assign(p,e) | Push(p,e) => {put(out,if matches!(s.kind,Assign(..)) {1} else {2});place(out,p,statics)?;expr(out,e,statics)?;},
                Pop(p,id) => {put(out,3);place(out,p,statics)?;put(out,id.map_or(u64::MAX,|id|id.0 as u64));},
                Expr(e) => {put(out,4);expr(out,e,statics)?;},
                If(e,a,b) => {put(out,5);expr(out,e,statics)?;block(out,a,statics)?;block(out,b,statics)?;},
                While(e,b) => {put(out,6);expr(out,e,statics)?;block(out,b,statics)?;},
                ForRange {var,start,end,step,body} => {put(out,7);put(out,var.0 as u64);expr(out,start,statics)?;expr(out,end,statics)?;put(out,step.is_some() as u64);if let Some(e)=step {expr(out,e,statics)?;}block(out,body,statics)?;},
                Break => put(out,8), Continue => put(out,9),
                Return(e) => {put(out,10);put(out,e.is_some() as u64);if let Some(e)=e {expr(out,e,statics)?;}},
            }
        } Some(())
    }
    let mut out=Key { bytes: Vec::with_capacity(m.funcs.iter().map(|f| f.body.len()).sum::<usize>().saturating_mul(16)), last_line: 0 };
    bytes(&mut out,format!("{:?}|{:?}|{:?}|{:?}",m.hosts,m.records,m.types,m.handles).as_bytes());
    put(&mut out,m.funcs.len() as u64);
    for f in &m.funcs {
        bytes(&mut out,f.name.as_bytes());put(&mut out,f.n_params as u64);line(&mut out,f.line);
        put(&mut out,f.ret.is_some() as u64);
        if let Some(t) = f.ret { ty(&mut out,t); }
        put(&mut out,f.locals.len() as u64);
        for local in &f.locals { bytes(&mut out,local.name.as_bytes()); ty(&mut out,local.ty); }
        block(&mut out,&f.body,statics)?;
    }
    Some(out.bytes)
}

pub(crate) fn digest(bytes: &[u8]) -> [u8; 16] {
    // Non-cryptographic filename hint/corruption checksum. Word-wide multiply
    // mixing follows the approach of Orson Peters' rustc-hash byte hasher
    // (Apache-2.0/MIT), with independent seeds/mixing constants for each half.
    // Complete key comparison, not this digest, decides IR compatibility.
    #[inline]
    fn mix(x: u64, y: u64) -> u64 {
        let product = (x as u128) * (y as u128);
        product as u64 ^ (product >> 64) as u64
    }
    fn hash(bytes: &[u8], seed: u64) -> u64 {
        let mut a = 0x243f6a8885a308d3 ^ seed;
        let mut b = 0x13198a2e03707344 ^ seed.rotate_left(31);
        let constant = 0xa4093822299f31d0 ^ seed;
        let mut chunks = bytes.chunks_exact(16);
        for chunk in &mut chunks {
            let x = u64::from_le_bytes(chunk[..8].try_into().unwrap());
            let y = u64::from_le_bytes(chunk[8..].try_into().unwrap());
            let next = mix(a ^ x, constant ^ y);
            a = b; b = next;
        }
        let mut tail = [0;16]; tail[..chunks.remainder().len()].copy_from_slice(chunks.remainder());
        a ^= u64::from_le_bytes(tail[..8].try_into().unwrap());
        b ^= u64::from_le_bytes(tail[8..].try_into().unwrap());
        mix(a ^ bytes.len() as u64, b ^ constant)
    }
    let mut out = [0;16];
    out[..8].copy_from_slice(&hash(bytes,0).to_le_bytes());
    out[8..].copy_from_slice(&hash(bytes,0x9e3779b97f4a7c15).to_le_bytes());
    out
}
pub fn user_cache_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")))
}
pub fn default_code_cache_dir() -> Option<PathBuf> {
    if std::env::var_os("PTL_JIT_CACHE").is_some_and(|s| s == "0") { return None; }
    let root = user_cache_dir()?;
    let override_path = std::env::var_os("PTL_CODE_CACHE_DIR").map(PathBuf::from);
    let path = override_path.unwrap_or_else(|| root.join("potato/yukon/code-v1"));
    // Never put executable cache artifacts in a temporary or project directory.
    (path.is_absolute() && path.starts_with(root) && !path.components().any(|c| c == std::path::Component::ParentDir)).then_some(path)
}

#[derive(Clone)]
pub(crate) struct Blob { pub id: u32, pub align: u64, pub bytes: Vec<u8>, pub range: Option<std::ops::Range<usize>>, pub relocs: Vec<ModuleReloc> }
impl Blob {
    pub fn len(&self) -> usize { self.range.as_ref().map_or(self.bytes.len(), |r| r.len()) }
    pub fn from_context(id: FuncId, ctx: &Context) -> Self {
        let code = ctx.compiled_code().unwrap();
        Self { id: id.as_u32(), align: code.buffer.alignment as u64, bytes: code.code_buffer().to_vec(), range: None,
            relocs: code.buffer.relocs().iter().map(|r| ModuleReloc::from_mach_reloc(r, &ctx.func, id)).collect() }
    }
}
pub(crate) struct Artifact { pub data: Vec<String>, pub blobs: Vec<Blob>, pub memory: Option<CachedCode> }

/// A cache hit owns one executable allocation, with no Cranelift module/context.
pub(crate) struct CachedCode {
    memory: cranelift_jit::SystemMemoryProvider,
    base: *mut u8,
    len: usize,
    pub addresses: Vec<usize>,
}

/// Shareable wrapper for a finalized, immutable RX `CachedCode` allocation.
pub(crate) struct SharedCode(pub(crate) CachedCode);
// SAFETY: `SharedCode` is only constructed after `CachedCode` has been finalized
// into read-only executable pages; the backing allocation is never mutated again
// and is freed only when the final `Arc<SharedCode>` is dropped.
unsafe impl Send for SharedCode {}
unsafe impl Sync for SharedCode {}

impl SharedCode {
    pub(crate) fn addresses(&self) -> &[usize] {
        &self.0.addresses
    }
}

const MAX_MEM_ENTRIES: usize = 256;
const MAX_MEM_ARTIFACT_BYTES: usize = 2 * 1024 * 1024;

struct MemEntry {
    data: Vec<String>,
    blobs: Vec<Blob>,
    linked: Option<(Vec<usize>, u64, Arc<SharedCode>)>,
}

struct MemCache {
    entries: HashMap<Vec<u8>, MemEntry>,
    order: VecDeque<Vec<u8>>,
}

fn mem_cache() -> &'static Mutex<MemCache> {
    static CACHE: OnceLock<Mutex<MemCache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(MemCache {
            entries: HashMap::new(),
            order: VecDeque::new(),
        })
    })
}

/// Look up a process-local cached artifact by its full structural+flag key.
/// Never touches the filesystem; keys include `fuel=` so metered and unmetered
/// code are strictly isolated.
pub(crate) fn mem_load(
    key: &[u8],
    functions: usize,
    names: &[String],
    symbols: &[usize],
    min_align: u64,
) -> Option<(Arc<SharedCode>, usize)> {
    let cloned = {
        let guard = mem_cache().lock().ok()?;
        let entry = guard.entries.get(key)?;
        if entry.data != names || entry.blobs.len() != functions.checked_mul(2)? {
            return None;
        }
        let code_size = entry.blobs[..functions].iter().map(|b| b.len()).sum();
        if let Some((ref addrs, align, ref code)) = entry.linked {
            if addrs.as_slice() == symbols && align == min_align {
                return Some((Arc::clone(code), code_size));
            }
        }
        let artifact = Artifact {
            data: entry.data.clone(),
            blobs: entry.blobs.clone(),
            memory: None,
        };
        (artifact, code_size)
    };
    let (mut artifact, code_size) = cloned;
    let code = Arc::new(SharedCode(artifact.link(symbols, min_align)?));
    if let Ok(mut guard) = mem_cache().lock() {
        if let Some(entry) = guard.entries.get_mut(key) {
            entry.linked = Some((symbols.to_vec(), min_align, Arc::clone(&code)));
        }
    }
    Some((code, code_size))
}

/// Store a freshly compiled artifact in the bounded process-local memory cache.
pub(crate) fn mem_save(key: Vec<u8>, artifact: Artifact) {
    let total_bytes: usize = artifact.blobs.iter().map(|b| b.bytes.len()).sum();
    if total_bytes > MAX_MEM_ARTIFACT_BYTES {
        return;
    }
    let Ok(mut guard) = mem_cache().lock() else { return };
    if guard.entries.contains_key(&key) {
        return;
    }
    while guard.order.len() >= MAX_MEM_ENTRIES {
        if let Some(oldest) = guard.order.pop_front() {
            guard.entries.remove(&oldest);
        }
    }
    let blobs = artifact
        .blobs
        .iter()
        .map(|b| Blob {
            id: b.id,
            align: b.align,
            bytes: artifact.code(b).to_vec(),
            range: None,
            relocs: b.relocs.clone(),
        })
        .collect();
    guard.order.push_back(key.clone());
    guard.entries.insert(key, MemEntry { data: artifact.data, blobs, linked: None });
}
impl CachedCode {
    fn allocate(len: usize, alignment: u64) -> Option<Self> {
        use cranelift_jit::{JITMemoryKind, JITMemoryProvider, SystemMemoryProvider};
        let mut code = Self { memory: SystemMemoryProvider::new(), base: std::ptr::null_mut(), len, addresses: vec![] };
        code.base = code.memory.allocate(len.max(1), alignment, JITMemoryKind::Executable).ok()?;
        Some(code)
    }
    fn bytes(&self) -> &[u8] {
        // SystemMemoryProvider's first allocation is a zero-initialized anonymous
        // mmap. This wrapper exclusively owns it, including after finalization.
        unsafe { std::slice::from_raw_parts(self.base, self.len) }
    }
    fn bytes_mut(&mut self) -> &mut [u8] {
        // Used only before finalization, with exclusive access to the allocation.
        unsafe { std::slice::from_raw_parts_mut(self.base, self.len) }
    }
}
impl Drop for CachedCode {
    fn drop(&mut self) {
        use cranelift_jit::JITMemoryProvider;
        // No pointer outlives the CompiledModule which owns this allocation.
        unsafe { self.memory.free_memory(); }
    }
}
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAGIC: &[u8] = b"PTL-CODE-3\0";
fn put(out: &mut Vec<u8>, n: u64) { out.extend(n.to_le_bytes()); }
fn bytes(out: &mut Vec<u8>, v: &[u8]) { put(out, v.len() as u64); out.extend(v); }
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> { let v = self.0.get(..n)?; self.0 = &self.0[n..]; Some(v) }
    fn num(&mut self) -> Option<u64> { Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?)) }
    fn count(&mut self) -> Option<usize> { usize::try_from(self.num()?).ok().filter(|n| *n <= MAX_BYTES) }
    fn bytes(&mut self) -> Option<&'a [u8]> { let n = self.count()?; self.take(n) }
    fn text(&mut self) -> Option<&'a str> { std::str::from_utf8(self.bytes()?).ok() }
}
// Persist only relocation kinds supported by the current JIT loader. Other
// architectures still compile normally; unsupported artifacts are not cached.
fn kind(n: u64) -> Option<(Reloc, usize)> {
    Some(match n { 0 => (Reloc::Abs4,4), 1 => (Reloc::Abs8,8), 2 => (Reloc::X86PCRel4,4),
        3 => (Reloc::X86CallPCRel4,4), 4 => (Reloc::X86CallPLTRel4,4), 5 => (Reloc::X86GOTPCRel4,4), _ => return None })
}
fn kind_code(r: Reloc) -> Option<u64> { (0..6).find(|n| kind(*n).unwrap().0 == r) }
impl Artifact {
    pub fn code<'a>(&'a self, blob: &'a Blob) -> &'a [u8] {
        match (&self.memory, &blob.range) {
            (Some(memory), Some(range)) => &memory.bytes()[range.clone()],
            _ => &blob.bytes,
        }
    }
    /// Batch-link the native non-PIC x86 code model. Other architectures,
    /// libcalls and relocations needing veneers/GOTs use Cranelift's loader.
    pub fn link(&mut self, symbols: &[usize], minimum_align: u64) -> Option<CachedCode> {
        if !cfg!(target_arch = "x86_64") { return None; }
        use cranelift_jit::{BranchProtection, JITMemoryProvider};
        if self.blobs.iter().flat_map(|b| &b.relocs).any(|r|
            !matches!(r.kind, Reloc::Abs4 | Reloc::Abs8 | Reloc::X86PCRel4 | Reloc::X86CallPCRel4 | Reloc::X86CallPLTRel4)
            || matches!(r.name, ModuleRelocTarget::LibCall(_))) { return None; }
        if self.memory.is_none() {
            let mut offsets = Vec::with_capacity(self.blobs.len());
            let mut size = 0usize;
            let mut alignment = minimum_align;
            for b in &self.blobs {
                let align = b.align.max(minimum_align);
                alignment = alignment.max(align);
                size = size.checked_add(align as usize - 1)? & !(align as usize - 1);
                offsets.push(size);
                size = size.checked_add(b.bytes.len())?;
            }
            let code = CachedCode::allocate(size,alignment)?;
            for (b, offset) in self.blobs.iter_mut().zip(offsets) {
                unsafe { std::ptr::copy_nonoverlapping(b.bytes.as_ptr(), code.base.add(offset), b.bytes.len()); }
                b.range = Some(offset..offset+b.bytes.len());
            }
            self.memory = Some(code);
        }
        let code = self.memory.as_mut()?;
        let base = code.base;
        code.addresses = self.blobs.iter().map(|b| Some(base as usize + b.range.as_ref()?.start)).collect::<Option<Vec<_>>>()?;
        if self.blobs.iter().zip(&code.addresses).any(|(b,address)| address % b.align.max(minimum_align) as usize != 0) { return None; }
        for b in &self.blobs {
            let offset = b.range.as_ref()?.start;
            for r in &b.relocs {
                let target = match r.name {
                    ModuleRelocTarget::User { namespace: 0, index } => *code.addresses.get(index as usize)?,
                    ModuleRelocTarget::User { namespace: 1, index } => *symbols.get(index as usize)?,
                    ModuleRelocTarget::FunctionOffset(id, offset) => code.addresses.get(id.as_u32() as usize)?.checked_add(offset as usize)?,
                    _ => return None,
                }.checked_add_signed(isize::try_from(r.addend).ok()?)?;
                let at = unsafe { base.add(offset + r.offset as usize) };
                // Unaligned writes match Cranelift's relocation semantics. On
                // overflow, retain the bytes for Cranelift's ordinary loader.
                match r.kind {
                    Reloc::Abs4 => unsafe { at.cast::<u32>().write_unaligned(u32::try_from(target).ok()?); },
                    Reloc::Abs8 => unsafe { at.cast::<u64>().write_unaligned(target as u64); },
                    Reloc::X86PCRel4 | Reloc::X86CallPCRel4 | Reloc::X86CallPLTRel4 => unsafe {
                        at.cast::<i32>().write_unaligned(i32::try_from(target as i128 - at as usize as i128).ok()?);
                    },
                    _ => return None,
                }
            }
        }
        code.memory.finalize(BranchProtection::None).ok()?;
        self.memory.take()
    }

    fn encode(&self, key: &[u8]) -> Option<Vec<u8>> {
        let mut out = vec![]; bytes(&mut out, key); put(&mut out, self.data.len() as u64);
        for name in &self.data { bytes(&mut out, name.as_bytes()); }
        put(&mut out, self.blobs.len() as u64);
        for blob in &self.blobs {
            put(&mut out, blob.id as u64); put(&mut out, blob.align); put(&mut out,blob.len() as u64);
            let padding = (blob.align as usize - (MAGIC.len()+16+out.len()) % blob.align as usize) % blob.align as usize;
            out.resize(out.len()+padding,0);
            out.extend_from_slice(self.code(blob));
            put(&mut out, blob.relocs.len() as u64);
            for r in &blob.relocs {
                put(&mut out, r.offset as u64); put(&mut out, kind_code(r.kind)?); put(&mut out, r.addend as u64);
                match &r.name {
                    ModuleRelocTarget::User { namespace, index } => { put(&mut out,0); put(&mut out,*namespace as u64); put(&mut out,*index as u64); }
                    ModuleRelocTarget::LibCall(lib) => { put(&mut out,1); bytes(&mut out,lib.to_string().as_bytes()); }
                    ModuleRelocTarget::FunctionOffset(id, offset) => { put(&mut out,2); put(&mut out,id.as_u32() as u64); put(&mut out,*offset as u64); }
                    _ => return None,
                }
            }
        }
        (out.len() <= MAX_BYTES).then_some(out)
    }
    fn decode(body: &[u8], key: &[u8], functions: usize, base: usize) -> Option<Self> {
        let mut input = Reader(body);
        if input.bytes()? != key { return None; }
        let data_count = input.count()?;
        if data_count > 100_000 { return None; }
        let mut data = Vec::with_capacity(data_count);
        for _ in 0..data_count { data.push(input.text()?.to_owned()); }
        let count = input.count()?;
        if count != functions.checked_mul(2)? { return None; }
        let mut blobs = Vec::with_capacity(count);
        for id in 0..count {
            if input.num()? != id as u64 { return None; }
            let align = input.num()?;
            if !align.is_power_of_two() || align > 4096 { return None; }
            let size = input.count()?;
            let padding = (align as usize - (input.0.as_ptr() as usize - base) % align as usize) % align as usize;
            if input.take(padding)?.iter().any(|b| *b != 0) { return None; }
            let code = input.take(size)?;
            let offset = code.as_ptr() as usize - base;
            let reloc_count = input.count()?;
            if reloc_count > code.len() { return None; }
            let mut relocs = Vec::with_capacity(reloc_count);
            for _ in 0..reloc_count {
                let offset = u32::try_from(input.num()?).ok()?;
                let (kind, width) = kind(input.num()?)?;
                if offset as usize + width > code.len() { return None; }
                let addend = input.num()? as i64;
                let name = match input.num()? {
                    0 => {
                        let namespace = u32::try_from(input.num()?).ok()?;
                        let index = u32::try_from(input.num()?).ok()?;
                        if namespace > 1 || index as usize >= if namespace == 0 { count } else { data_count } { return None; }
                        ModuleRelocTarget::user(namespace,index)
                    }
                    1 => ModuleRelocTarget::LibCall(input.text()?.parse().ok()?),
                    2 => {
                        let f = u32::try_from(input.num()?).ok()?;
                        let off = u32::try_from(input.num()?).ok()?;
                        if f as usize >= count { return None; }
                        ModuleRelocTarget::FunctionOffset(FuncId::from_u32(f),off)
                    }
                    _ => return None,
                };
                relocs.push(ModuleReloc { offset, kind, name, addend });
            }
            blobs.push(Blob { id: id as u32, align, bytes: vec![], range: Some(offset..offset+code.len()), relocs });
        }
        if !input.0.is_empty() { return None; }
        for b in &blobs { for r in &b.relocs {
            if let ModuleRelocTarget::FunctionOffset(f, off) = r.name {
                if off as usize >= blobs[f.as_u32() as usize].len() { return None; }
            }
        } }
        Some(Self { data, blobs, memory: None })
    }
}
pub(crate) struct DiskCache { path: PathBuf, key: Vec<u8> }
impl DiskCache {
    pub fn new(dir: &Path, key: Vec<u8>) -> Self {
        let name = digest(&key).iter().map(|b| format!("{b:02x}")).collect::<String>();
        Self { path: dir.join(format!("{name}.ptlc")), key }
    }
    pub fn load(&self, functions: usize) -> Option<Artifact> {
        let trace = std::env::var_os("PTL_JIT_CACHE_TRACE").is_some();
        let start = std::time::Instant::now();
        let mut file = fs::File::open(&self.path).ok()?;
        let len = file.metadata().ok()?.len();
        if len > MAX_BYTES as u64 || len < (MAGIC.len()+16) as u64 { return None; }
        // Read directly into the mmap that will own executable code. Its padded
        // function ranges are decoded without copying machine-code bytes again.
        let mut memory = CachedCode::allocate(len as usize,4096)?;
        file.read_exact(memory.bytes_mut()).ok()?;
        if file.read(&mut [0]).ok()? != 0 { return None; }
        let mut input = Reader(memory.bytes());
        if input.take(MAGIC.len())? != MAGIC { return None; }
        let checksum = input.take(16)?;
        if trace { eprintln!("jit-cache read: {:?}", start.elapsed()); }
        let start = std::time::Instant::now();
        if digest(input.0) != checksum { return None; }
        if trace { eprintln!("jit-cache checksum: {:?}", start.elapsed()); }
        let start = std::time::Instant::now();
        let mut artifact = Artifact::decode(input.0, &self.key, functions,memory.base as usize)?;
        artifact.memory = Some(memory);
        if trace { eprintln!("jit-cache decode: {:?}", start.elapsed()); }
        Some(artifact)
    }
    pub fn save(&self, artifact: &Artifact) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let Some(body) = artifact.encode(&self.key) else { return; };
        let parent = self.path.parent().unwrap();
        if fs::create_dir_all(parent).is_err() { return; }
        let tmp = self.path.with_extension(format!("{}.{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let mut options = fs::OpenOptions::new(); options.write(true).create_new(true);
        #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
        let Ok(mut file) = options.open(&tmp) else { return; };
        let result = (|| -> std::io::Result<()> {
            file.write_all(MAGIC)?; file.write_all(&digest(&body))?; file.write_all(&body)?;
            drop(file); fs::rename(&tmp, &self.path)
        })();
        if result.is_err() { let _ = fs::remove_file(tmp); }
    }
}

/// Visit every expression without copying or mutating the IR.
pub fn inspect_block(body: &[crate::ir::Stmt],
    f: &mut impl FnMut(&crate::ir::Expr)) {
    for s in body {
        match &s.kind {
            crate::ir::StmtKind::Set(_, e) | crate::ir::StmtKind::Expr(e) => inspect_expr(e, f),
            crate::ir::StmtKind::Assign(p, e) | crate::ir::StmtKind::Push(p, e) => {
                for path in &p.path {
                    if let crate::ir::PlaceElem::Index(e) = path { inspect_expr(e, f); }
                }
                inspect_expr(e, f);
            }
            crate::ir::StmtKind::Pop(p, _) => {
                for path in &p.path {
                    if let crate::ir::PlaceElem::Index(e) = path { inspect_expr(e, f); }
                }
            }
            crate::ir::StmtKind::If(e, yes, no) => {
                inspect_expr(e, f);
                inspect_block(yes, f);
                inspect_block(no, f);
            }
            crate::ir::StmtKind::While(e, body) => {
                inspect_expr(e, f);
                inspect_block(body, f);
            }
            crate::ir::StmtKind::ForRange { start, end, step, body, .. } => {
                inspect_expr(start, f);
                inspect_expr(end, f);
                if let Some(e) = step { inspect_expr(e, f); }
                inspect_block(body, f);
            }
            crate::ir::StmtKind::Return(Some(e)) => inspect_expr(e, f),
            _ => {}
        }
    }
}
fn inspect_expr(e: &crate::ir::Expr, f: &mut impl FnMut(&crate::ir::Expr)) {
    match &e.kind {
        crate::ir::ExprKind::Unary(_, a) | crate::ir::ExprKind::IsNone(a) |
            crate::ir::ExprKind::Unwrap(a) | crate::ir::ExprKind::Some(_, a) |
            crate::ir::ExprKind::Field(a, _) | crate::ir::ExprKind::Len(a) =>
            inspect_expr(a, f),
        crate::ir::ExprKind::Binary(_, a, b) | crate::ir::ExprKind::Index(a, b) |
            crate::ir::ExprKind::TensorDim(a, b) | crate::ir::ExprKind::ListRepeat(_, a, b) =>
            {
            inspect_expr(a, f);
            inspect_expr(b, f);
        }
        crate::ir::ExprKind::Cond(c, a, b) => {
            inspect_expr(c, f);
            inspect_expr(a, f);
            inspect_expr(b, f);
        }
        crate::ir::ExprKind::Call(_, args) | crate::ir::ExprKind::CallHost(_, args) |
            crate::ir::ExprKind::Record(_, args) | crate::ir::ExprKind::List(_, args) => {
            for a in args { inspect_expr(a, f); }
        }
        crate::ir::ExprKind::TensorGet(a, ix) => {
            inspect_expr(a, f);
            for k in ix { inspect_expr(k, f); }
        }
        _ => {}
    }
    f(e);
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;

    #[test]
    fn checksum_covers_every_byte_and_tail_length() {
        for len in [0,1,7,8,15,16,17,31,32,33,256] {
            let mut bytes=vec![0;len]; let original=digest(&bytes);
            bytes.push(0); assert_ne!(original,digest(&bytes)); bytes.pop();
            for at in 0..len {
                bytes[at]=1; assert_ne!(original,digest(&bytes),"length {len}, byte {at}"); bytes[at]=0;
            }
        }
    }

    #[test]
    fn batch_link_relocates_function_offsets_and_absolute_symbols() {
        let mut a = Artifact { data: vec!["symbol".into()], memory: None, blobs: vec![
            Blob { id: 0, align: 16, range: None,
                // sub rsp,8; call fn1; add rsp,8; ret
                bytes: vec![0x48,0x83,0xec,8,0xe8,0,0,0,0,0x48,0x83,0xc4,8,0xc3],
                relocs: vec![ModuleReloc { offset: 5, kind: Reloc::X86PCRel4,
                    name: ModuleRelocTarget::FunctionOffset(FuncId::from_u32(1),0), addend: -4 }] },
            Blob { id: 1, align: 16, range: None, bytes: vec![0xb8,7,0,0,0,0xc3], relocs: vec![] },
            Blob { id: 2, align: 16, range: None, bytes: vec![0;16], relocs: vec![
                ModuleReloc { offset: 0, kind: Reloc::Abs8,
                    name: ModuleRelocTarget::user(0,1), addend: 1 },
                ModuleReloc { offset: 8, kind: Reloc::Abs4,
                    name: ModuleRelocTarget::user(1,0), addend: -1 },
            ] },
        ] };
        let code = a.link(&[123],16).unwrap();
        assert!(code.addresses.iter().all(|p| p % 16 == 0));
        // These fixed x86 instruction bytes implement the declared C signature;
        // code owns the finalized allocation for the duration of the call/read.
        unsafe {
            let f: extern "C" fn() -> u32 = std::mem::transmute(code.addresses[0]);
            assert_eq!(f(),7);
            assert_eq!((code.addresses[2] as *const u64).read_unaligned(),code.addresses[1] as u64 + 1);
            assert_eq!(((code.addresses[2]+8) as *const u32).read_unaligned(),122);
        }
    }

    #[test]
    fn batch_link_falls_back_for_unsupported_or_out_of_range_relocations() {
        let mut a = Artifact { data: vec!["symbol".into()], memory: None, blobs: vec![Blob {
            id: 0, align: 16, range: None, bytes: vec![0;8], relocs: vec![ModuleReloc {
                offset: 0, kind: Reloc::X86GOTPCRel4,
                name: ModuleRelocTarget::user(1,0), addend: 0,
            }],
        }] };
        assert!(a.link(&[123],16).is_none());
        a.blobs[0].relocs[0].kind = Reloc::Abs4;
        assert!(a.link(&[usize::MAX],16).is_none());
        a.blobs[0].relocs[0].kind = Reloc::Abs8;
        a.blobs[0].relocs[0].addend = 1;
        assert!(a.link(&[usize::MAX],16).is_none());
    }

    #[test]
    fn image_decoder_rejects_bad_relocation_ranges_even_with_a_valid_checksum() {
        let mut a = Artifact { data: vec![], memory: None, blobs: vec![
            Blob { id: 0, align: 16, range: None, bytes: vec![0;8], relocs: vec![ModuleReloc {
                offset: 1, kind: Reloc::Abs8, name: ModuleRelocTarget::user(0,1), addend: 0,
            }] },
            Blob { id: 1, align: 16, range: None, bytes: vec![0;8], relocs: vec![] },
        ] };
        for function_offset in [false,true] {
            if function_offset {
                a.blobs[0].relocs[0].offset=0;
                a.blobs[0].relocs[0].name=ModuleRelocTarget::FunctionOffset(FuncId::from_u32(1),8);
            }
            let body=a.encode(b"key").unwrap();
            let mut raw=MAGIC.to_vec(); raw.extend(digest(&body)); raw.extend(body);
            assert!(Artifact::decode(&raw[MAGIC.len()+16..],b"key",1,raw.as_ptr() as usize).is_none());
        }
    }
}
