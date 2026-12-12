//! Runtime imports use the same live host, RNG and tensor mode as their VM caller.
use super::{HostBinding, EntryStub, native_values};
use ptl_jit::{ir as i, RtCtx};
use ptl_rt::{
    builtins::{BuiltinContext, CallResult, Caller, Keywords},
    Fault, RtResult, Str, Value,
};
use ptl_vm::bytecode::{Binary, Compare};
use std::collections::VecDeque;
use std::rc::Rc;

/// Format a signed 64-bit integer into a stack buffer with zero heap allocation.
#[inline]
fn format_i64_stack(n: i64, buf: &mut [u8; 24]) -> &str {
    let neg = n < 0;
    let mut mag = n.unsigned_abs();
    let mut pos = buf.len();
    if mag == 0 {
        pos -= 1;
        buf[pos] = b'0';
    } else {
        while mag >= 100 {
            let rem = (mag % 100) as usize;
            mag /= 100;
            pos -= 2;
            const LUT: &[u8; 200] = b"0001020304050607080910111213141516171819\
                                      2021222324252627282930313233343536373839\
                                      4041424344454647484950515253545556575859\
                                      6061626364656667686970717273747576777879\
                                      8081828384858687888990919293949596979899";
            buf[pos] = LUT[rem * 2];
            buf[pos + 1] = LUT[rem * 2 + 1];
        }
        if mag >= 10 {
            let rem = mag as usize;
            pos -= 2;
            buf[pos] = b'0' + (rem / 10) as u8;
            buf[pos + 1] = b'0' + (rem % 10) as u8;
        } else if mag > 0 {
            pos -= 1;
            buf[pos] = b'0' + mag as u8;
        }
    }
    if neg {
        pos -= 1;
        buf[pos] = b'-';
    }
    // SAFETY: only ASCII digits and optional '-' were written.
    unsafe { std::str::from_utf8_unchecked(&buf[pos..]) }
}

/// Zero-boxing fast paths for common string operations (`ptl_str::append_inplace`,
/// `ptl_str::append_int`, `binary.+`, `str(int)`, `format(int, "", 0)`, `len(str)`,
/// `str in str`, `str.join(list[str])`, ASCII `str.split()`). Preserves exact COW
/// semantics and R224 sandbox memory accounting.
unsafe fn string_fast(
    op: &str,
    h: &i::HostImport,
    m: &i::Module,
    slots: *const u64,
) -> Option<RtResult<u64>> {
    match op {
        "ptl_str::append_inplace"
            if h.params.len() == 2
                && matches!(h.params[0], i::Ty::Handle(_))
                && matches!(h.params[1], i::Ty::Handle(_))
                && matches!(h.ret, Some(i::Ty::Handle(_))) =>
        {
            let lhs_ptr = *slots as *const Value;
            let rhs_ptr = *slots.add(1) as *const Value;
            if lhs_ptr != rhs_ptr {
                let mut lhs_rc = std::mem::ManuallyDrop::new(Rc::from_raw(lhs_ptr));
                if let Some(Value::Str(target)) = Rc::get_mut(&mut lhs_rc) {
                    if let Value::Str(rhs) = &*rhs_ptr {
                        if let Err(e) = target.append_in_place(rhs) {
                            return Some(Err(e));
                        }
                        let out = Rc::clone(&lhs_rc);
                        return Some(Ok(Rc::into_raw(out) as u64));
                    }
                }
            }
            if let (Value::Str(a), Value::Str(b)) = (&*lhs_ptr, &*rhs_ptr) {
                let mut out = a.clone();
                if let Err(e) = out.append_in_place(b) {
                    return Some(Err(e));
                }
                return Some(Ok(Rc::into_raw(Rc::new(Value::Str(out))) as u64));
            }
            None
        }
        "ptl_str::append_int"
            if h.params.len() == 2
                && matches!(h.params[0], i::Ty::Handle(_))
                && h.params[1] == i::Ty::I64
                && matches!(h.ret, Some(i::Ty::Handle(_))) =>
        {
            let lhs_ptr = *slots as *const Value;
            let n = *slots.add(1) as i64;
            let mut buf = [0u8; 24];
            let s = format_i64_stack(n, &mut buf);
            {
                let mut lhs_rc = std::mem::ManuallyDrop::new(Rc::from_raw(lhs_ptr));
                if let Some(Value::Str(target)) = Rc::get_mut(&mut lhs_rc) {
                    if let Err(e) = target.append_str_in_place(s) {
                        return Some(Err(e));
                    }
                    let out = Rc::clone(&lhs_rc);
                    return Some(Ok(Rc::into_raw(out) as u64));
                }
            }
            if let Value::Str(a) = &*lhs_ptr {
                let mut out = a.clone();
                if let Err(e) = out.append_str_in_place(s) {
                    return Some(Err(e));
                }
                return Some(Ok(Rc::into_raw(Rc::new(Value::Str(out))) as u64));
            }
            None
        }
        "ptl_str::concat_int"
            if h.params.len() == 2
                && matches!(h.params[0], i::Ty::Handle(_))
                && h.params[1] == i::Ty::I64
                && matches!(h.ret, Some(i::Ty::Handle(_))) =>
        {
            let lhs_ptr = *slots as *const Value;
            let n = *slots.add(1) as i64;
            if let Value::Str(a) = &*lhs_ptr {
                let mut buf = [0u8; 24];
                let s = format_i64_stack(n, &mut buf);
                let total = a.byte_len().saturating_add(s.len());
                if total >= ptl_vm::ops::LARGE {
                    if let Err(e) = ptl_rt::sandbox::reserve(total) {
                        return Some(Err(e));
                    }
                }
                let out = Str::concat(a, &Str::from_ascii(s));
                return Some(Ok(Rc::into_raw(Rc::new(Value::Str(out))) as u64));
            }
            None
        }
        "binary.+"
            if h.params.len() == 2
                && matches!(h.params[0], i::Ty::Handle(_))
                && matches!(h.params[1], i::Ty::Handle(_))
                && matches!(h.ret, Some(i::Ty::Handle(_))) =>
        {
            let a = &*(*slots as *const Value);
            let b = &*(*slots.add(1) as *const Value);
            if let (Value::Str(x), Value::Str(y)) = (a, b) {
                let total = x.byte_len().saturating_add(y.byte_len());
                if total >= ptl_vm::ops::LARGE {
                    if let Err(e) = ptl_rt::sandbox::reserve(total) {
                        return Some(Err(e));
                    }
                }
                return Some(Ok(Rc::into_raw(Rc::new(Value::Str(Str::concat(x, y)))) as u64));
            }
            None
        }
        "str" if h.params.len() == 1 && matches!(h.ret, Some(i::Ty::Handle(_))) => {
            match h.params[0] {
                i::Ty::I64 => {
                    let mut buf = [0u8; 24];
                    let s = format_i64_stack(*slots as i64, &mut buf);
                    Some(Ok(Rc::into_raw(Rc::new(Value::Str(Str::from_ascii(s)))) as u64))
                }
                i::Ty::Handle(_) => {
                    let p = *slots as *const Value;
                    if matches!(&*p, Value::Str(_)) {
                        Rc::increment_strong_count(p);
                        return Some(Ok(p as u64));
                    }
                    None
                }
                _ => None,
            }
        }
        "format"
            if h.params.len() == 3
                && h.params[0] == i::Ty::I64
                && matches!(h.params[1], i::Ty::Handle(_))
                && h.params[2] == i::Ty::I64
                && matches!(h.ret, Some(i::Ty::Handle(_))) =>
        {
            let conv = (*slots.add(2) as i64) as u8;
            if conv != 0 && conv != b's' {
                return None;
            }
            if let Value::Str(spec) = &*(*slots.add(1) as *const Value) {
                if spec.is_empty() {
                    let mut buf = [0u8; 24];
                    let s = format_i64_stack(*slots as i64, &mut buf);
                    return Some(Ok(Rc::into_raw(Rc::new(Value::Str(Str::from_ascii(s)))) as u64));
                }
            }
            None
        }
        "len"
            if h.params.len() == 1
                && matches!(h.params[0], i::Ty::Handle(_))
                && h.ret == Some(i::Ty::I64) =>
        {
            if let Value::Str(s) = &*(*slots as *const Value) {
                return Some(Ok(s.len() as u64));
            }
            None
        }
        "compare.In"
            if h.params.len() == 2
                && matches!(h.params[0], i::Ty::Handle(_))
                && matches!(h.params[1], i::Ty::Handle(_))
                && h.ret == Some(i::Ty::Bool) =>
        {
            if let (Value::Str(needle), Value::Str(haystack)) =
                (&*(*slots as *const Value), &*(*slots.add(1) as *const Value))
            {
                return Some(Ok(haystack.contains(needle) as u64));
            }
            None
        }
        "str.join"
            if h.params.len() == 2
                && matches!(h.params[0], i::Ty::Handle(_))
                && matches!(h.ret, Some(i::Ty::Handle(_))) =>
        {
            let i::Ty::List(el) = h.params[1] else { return None };
            if !matches!(m.ty(el), i::Ty::Handle(_)) {
                return None;
            }
            let Value::Str(sep) = &*(*slots as *const Value) else { return None };
            let list = *slots.add(1) as *mut ptl_jit::abi::ListHdr;
            let n = (*list).len as usize;
            if n == 0 {
                return Some(Ok(Rc::into_raw(Rc::new(Value::Str(Str::empty()))) as u64));
            }
            let ptrs = std::slice::from_raw_parts(
                ptl_jit::abi::elem_ptr(list, 0).cast::<*const Value>(),
                n,
            );
            let sep_bytes = sep.byte_len();
            let mut total_bytes: usize = sep_bytes.saturating_mul(n - 1);
            for &p in ptrs {
                let Value::Str(s) = &*p else { return None };
                total_bytes = match total_bytes.checked_add(s.byte_len()) {
                    Some(v) => v,
                    None => return Some(Err(Fault::out_of_range("str is too long"))),
                };
            }
            if total_bytes > 0 {
                if let Err(e) = ptl_rt::sandbox::reserve(total_bytes) {
                    return Some(Err(e));
                }
            }
            let sep_str = sep.as_str();
            let mut out = String::with_capacity(total_bytes);
            for (idx, &p) in ptrs.iter().enumerate() {
                if idx > 0 && !sep_str.is_empty() {
                    out.push_str(sep_str);
                }
                if let Value::Str(s) = &*p {
                    out.push_str(s.as_str());
                }
            }
            Some(Ok(Rc::into_raw(Rc::new(Value::Str(Str::from(out)))) as u64))
        }
        "str.split"
            if h.params.len() == 1
                && matches!(h.params[0], i::Ty::Handle(_)) =>
        {
            let Some(i::Ty::List(el)) = h.ret else { return None };
            let el_ty = m.ty(el);
            if !matches!(el_ty, i::Ty::Handle(_)) {
                return None;
            }
            let Value::Str(s) = &*(*slots as *const Value) else { return None };
            if !s.is_ascii() {
                return None;
            }
            let bytes = s.as_str().as_bytes();
            let is_space = |b: u8| matches!(b, b' ' | 0x09..=0x0d | 0x1c..=0x1f);
            let mut ranges: Vec<(usize, usize)> = Vec::new();
            let mut idx = 0;
            let len = bytes.len();
            while idx < len {
                while idx < len && is_space(bytes[idx]) {
                    idx += 1;
                }
                if idx >= len {
                    break;
                }
                let start = idx;
                while idx < len && !is_space(bytes[idx]) {
                    idx += 1;
                }
                ranges.push((start, idx));
            }
            let count = ranges.len();
            if count > 0 {
                let est = count.saturating_mul(40);
                if let Err(e) = ptl_rt::sandbox::reserve(est) {
                    return Some(Err(e));
                }
            }
            let inf = native_values::info(m, el_ty);
            let list = ptl_jit::abi::list_alloc(inf, count);
            if list.is_null() {
                return Some(Err(Fault::new("I702", "native list allocation failed")));
            }
            let raw_str = s.as_str();
            let dst = std::slice::from_raw_parts_mut(
                ptl_jit::abi::elem_ptr(list, 0).cast::<u64>(),
                count,
            );
            for (k, (a, b)) in ranges.into_iter().enumerate() {
                let part = Str::from_ascii(&raw_str[a..b]);
                dst[k] = Rc::into_raw(Rc::new(Value::Str(part))) as u64;
            }
            Some(Ok(list as u64))
        }
        _ => None,
    }
}

/// Sort `input` into `output` (same length). Equal integers are indistinguishable, so any
/// correct algorithm gives identical bytes. Large inputs use counting sort when their value
/// range is small, otherwise least-significant-digit radix sort that skips constant digits;
/// small inputs use the standard library's pattern-defeating unstable sort.
fn sort_integers(input: &[i64], output: &mut [i64]) {
    let n = input.len();
    if n < 2048 || n >= u32::MAX as usize {
        output.copy_from_slice(input);
        output.sort_unstable();
        return;
    }
    let (mut lo, mut hi) = (input[0], input[0]);
    for &v in input { lo = lo.min(v); hi = hi.max(v); }
    let range = (hi as i128 - lo as i128) as u128;
    if range < 4 * n as u128 && range <= 1 << 26 {
        let mut counts = vec![0u32; range as usize + 1];
        for &v in input { counts[(v as i128 - lo as i128) as usize] += 1; }
        let mut at = 0;
        for (offset, count) in counts.iter().enumerate() {
            let value = (lo as i128 + offset as i128) as i64;
            output[at..at + *count as usize].fill(value);
            at += *count as usize;
        }
        return;
    }
    // Keys are offsets from the minimum, so negative values order correctly.
    let key = |v: i64| (v as i128 - lo as i128) as u64;
    let bits = 64 - (range as u64).leading_zeros();
    let passes = ((bits + 10) / 11).max(1) as usize;
    let mut scratch = vec![0i64; n];
    let (mut from, mut to): (&mut [i64], &mut [i64]) = (&mut scratch, output);
    // Pass 0 reads the caller's input; later passes ping-pong between the two buffers.
    // The last pass must write `output`: with an even pass count the first one writes scratch.
    if passes % 2 == 0 { std::mem::swap(&mut from, &mut to); }
    let mut counts = vec![0u32; 2048];
    for pass in 0..passes {
        let shift = 11 * pass as u32;
        counts.iter_mut().for_each(|c| *c = 0);
        if pass == 0 {
            for &v in input { counts[((key(v) >> shift) & 2047) as usize] += 1; }
        } else {
            for &v in from.iter() { counts[((key(v) >> shift) & 2047) as usize] += 1; }
        }
        let mut sum = 0u32;
        for c in counts.iter_mut() { let k = *c; *c = sum; sum += k; }
        if pass == 0 {
            for &v in input { let d = ((key(v) >> shift) & 2047) as usize; to[counts[d] as usize] = v; counts[d] += 1; }
        } else {
            for &v in from.iter() { let d = ((key(v) >> shift) & 2047) as usize; to[counts[d] as usize] = v; counts[d] += 1; }
        }
        if pass + 1 < passes { std::mem::swap(&mut from, &mut to); }
    }
}

/// Pure operations on unboxed integer arrays avoid boxing the entire input.
/// Equal integers are indistinguishable, so unstable sorting preserves the
/// language's observable stable-sort semantics for this one element type.
unsafe fn integer_list(op: &str, h: &i::HostImport, m: &i::Module, slots: *const u64) -> Option<RtResult<u64>> {
    let first = h.params.first().copied()?;
    let list_index = if op == "compare.In" { 1 } else { 0 };
    let i::Ty::List(el) = *h.params.get(list_index)? else { return None; };
    if m.ty(el) != i::Ty::I64 { return None; }
    let pointer = *slots.add(list_index) as *mut ptl_jit::abi::ListHdr;
    let values = std::slice::from_raw_parts(ptl_jit::abi::elem_ptr(pointer, 0).cast::<i64>(), (*pointer).len as usize);
    match op {
        "compare.In" if first == i::Ty::I64 => Some(Ok(values.contains(&(*slots as i64)) as u64)),
        "list.index" if h.params.len() == 2 && h.params[1] == i::Ty::I64 => {
            let target = *slots.add(1) as i64;
            Some(values.iter().position(|n| *n == target).map(|n| n as u64)
                .ok_or_else(|| Fault::new("R211", "value is not in list")))
        }
        "sorted" | "sorted[reverse]" if h.ret == Some(first) && (h.params.len() == 1 || (h.params.len() == 2 && h.params[1] == i::Ty::Bool)) => {
            let result = ptl_jit::abi::list_alloc(&*(*pointer).info, values.len());
            if result.is_null() { return Some(Err(Fault::new("I702", "native list allocation failed"))); }
            let output = std::slice::from_raw_parts_mut(ptl_jit::abi::elem_ptr(result, 0).cast::<i64>(), values.len());
            sort_integers(values, output);
            if op == "sorted[reverse]" && *slots.add(1) != 0 { output.reverse(); }
            Some(Ok(result as u64))
        }
        _ => None,
    }
}

pub(super) struct Event {
    pub name: String,
    pub result: RtResult<Value>,
    pub receiver: Option<Value>,
}
pub(super) struct HostState<'a> {
    pub runtime: &'a mut dyn BuiltinContext,
    pub module: &'a i::Module,
    pub hosts: &'a [HostBinding],
    pub fault: Option<Fault>,
    pub exit: Option<i32>,
    pub events: VecDeque<Event>,
    pub hot: *mut super::tier::HotState,
    pub allow_nonfinite: bool,
    pub entries: &'a [EntryStub],
    pub entry_ids: &'a [usize],
    pub prepared_entry: Option<u32>,
}
pub(super) unsafe extern "C" fn guard(ctx: *mut RtCtx, id: u32,
    slots: *const u64) {
    let state = &mut *((*ctx).user.cast::<HostState<'_>>());
    if state.prepared_entry == Some(id) {
        state.prepared_entry = None;
        return;
    }
    let f = state.module.func(i::FuncId(id));
    let mut off = 0;
    let args =
        f.param_types().iter().map(|t|
                    {
                        let n = ptl_jit::layout::slots(state.module, *t).len();
                        let v =
                            native_values::read(state.module, *t,
                                std::slice::from_raw_parts(slots.add(off), n));
                        off += n;
                        v
                    }).collect::<Vec<_>>();
    if let Err(e) =
            state.entries[state.entry_ids[id as usize]].validate_shapes(&args)
        {
        let code =
            if e.reason.starts_with("X403") {
                "X403"
            } else if e.reason.starts_with("X408") { "X408" } else { "X400" };
        let fault = Fault::new(code, e.reason);
        (*ctx).raise(fault.msg.clone());
        state.fault = Some(fault);
    }
}
pub(super) struct NoCaller;
impl Caller for NoCaller {}
pub(crate) fn supported(op: &str) -> bool {
    let name = op.split('[').next().unwrap();
    if ptl_rt::builtins::lookup("",name).is_some_and(|s|s.purity==ptl_rt::builtins::Purity::Mutates) {
        return false;
    }
    if let Some((receiver, name)) = name.split_once('.') {
        if let Some(spec) = ptl_rt::builtins::lookup(receiver, name) {
            // P4's host arguments are borrowed: mutation requires a write-back ABI.
            return spec.purity != ptl_rt::builtins::Purity::Mutates;
        }
    }
    true
}
pub(super) unsafe extern "C" fn invoke(ctx: *mut RtCtx, id: u32,
    slots: *const u64) -> u64 {
    let op = &(*((*ctx).user.cast::<HostState<'_>>())).hosts[id as usize].operation;
    if op.starts_with("ffi.") { return ffi::invoke(ctx,id,slots); }
    let state = &mut *((*ctx).user.cast::<HostState<'_>>());
    let h = &state.module.hosts[id as usize];
    let operation = &state.hosts[id as usize].operation;
    if let Some(plan) = &state.hosts[id as usize].tensor {
        return match super::tensors::invoke(plan, h, slots) {
            Ok(value) => value,
            Err(fault) => { (*ctx).raise(fault.msg.clone()); state.fault = Some(fault); 0 }
        };
    }
    if let Some(result) = string_fast(operation, h, state.module, slots) {
        return match result {
            Ok(value) => value,
            Err(fault) => { (*ctx).raise(fault.msg.clone()); state.fault = Some(fault); 0 }
        };
    }
    if let Some(result) = integer_list(operation, h, state.module, slots) {
        return match result {
            Ok(value) => value,
            Err(fault) => { (*ctx).raise(fault.msg.clone()); state.fault = Some(fault); 0 }
        };
    }
    let args =
        h.params.iter().enumerate().map(|(k, t)|
                    native_values::read(state.module, *t,
                        std::slice::from_raw_parts(slots.add(k),
                            1))).collect::<Vec<_>>();
    let op = &state.hosts[id as usize].operation;
    let (name, keys) =
        op.split_once('[').map_or((op.as_str(), vec![]),
            |(name, keys)|
                (name,
                    keys.trim_end_matches(']').split(',').collect::<Vec<_>>()));
    let n = args.len() - keys.len();
    let kwargs =
        keys.iter().zip(&args[n..]).map(|(k, v)|
                    (k.to_string(), v.clone())).collect::<Vec<_>>();
    let args = &args[..n];
    let result =
        if let Some(op) = name.strip_prefix("binary.") {
            let op =
                match op {
                    "+" => Binary::Add,
                    "-" => Binary::Sub,
                    "*" => Binary::Mul,
                    "/" => Binary::Div,
                    "//" => Binary::FloorDiv,
                    "%" => Binary::Mod,
                    "**" => Binary::Pow,
                    "@" => Binary::MatMul,
                    "&" => Binary::BitAnd,
                    "|" => Binary::BitOr,
                    "^" => Binary::BitXor,
                    "<<" => Binary::Shl,
                    ">>" => Binary::Shr,
                    _ => unreachable!("P4 binary import"),
                };
            ptl_vm::ops::binary(op, &args[0], &args[1])
        } else if let Some(op) = name.strip_prefix("compare.") {
            let op =
                match op {
                    "Eq" => Compare::Eq,
                    "Ne" => Compare::Ne,
                    "Lt" => Compare::Lt,
                    "Le" => Compare::Le,
                    "Gt" => Compare::Gt,
                    "Ge" => Compare::Ge,
                    "In" => Compare::In,
                    _ => unreachable!("P4 comparison import"),
                };
            ptl_vm::ops::compare(op, &args[0], &args[1])
        } else if name == "format" {
            let conv = ptl_vm::ops::integer(&args[2]).unwrap() as u8;
            let spec = ptl_rt::fmt::str(&args[1]);
            let converted = match conv {
                b's' => Some(Value::str(&ptl_rt::fmt::str(&args[0]))),
                b'a' => {
                    let mut text = String::new();
                    for c in ptl_rt::fmt::repr(&args[0]).chars() {
                        if c.is_ascii() { text.push(c); }
                        else if c as u32 <= 255 { text.push_str(&format!("\\x{:02x}", c as u32)); }
                        else if c as u32 <= 65535 { text.push_str(&format!("\\u{:04x}", c as u32)); }
                        else { text.push_str(&format!("\\U{:08x}", c as u32)); }
                    }
                    Some(Value::str(&text))
                }
                _ => None,
            };
            ptl_rt::fmt::format(converted.as_ref().unwrap_or(&args[0]), &spec, conv == b'r')
                .map(|text| Value::str(&text))
                .map_err(|e| Fault::new(e.code(), format!("invalid format spec {spec:?}: {e:?}")))
        } else if name == "index" {
            args[0].get_item(&args[1])
        } else if let Some((receiver, method)) =
                name.split_once('.').filter(|(r, _)|
                        matches!(*r,"str"|"list"|"dict"|"set"|"tensor")) {
            let mut value = args[0].clone();
            let result =
                state.runtime.method_with(&mut value, method, &args[1..],
                    &kwargs, &mut NoCaller);
            if !ptl_rt::builtins::lookup(receiver, method).is_some_and(|s| s.purity == ptl_rt::builtins::Purity::Pure) {
                state.events.push_back(Event {
                    name: method.to_string(),
                    result: result.clone(),
                    receiver: Some(value),
                });
            }
            result
        } else {
            let result =
                state.runtime.call(name, args,
                        &kwargs).and_then(|v|
                        match v {
                            CallResult::Value(v) => Ok(v),
                            CallResult::Exit(code) => {
                                state.exit = Some(code);
                                Err(Fault::new("R200", "native exit"))
                            }
                        });
            if !ptl_rt::builtins::lookup("", name).is_some_and(|s| s.purity == ptl_rt::builtins::Purity::Pure) {
                state.events.push_back(Event {
                    name: name.to_string(),
                    result: result.clone(),
                    receiver: None,
                });
            }
            result
        };
    let result =
        result.and_then(|v|
                {
                    if !state.allow_nonfinite {
                        ptl_vm::ops::finite_result(&v,
                                args.iter().chain(kwargs.iter().map(|(_, v)| v)))?;
                    }
                    Ok(v)
                });
    match result.and_then(|v|
                h.ret.map_or(Ok(0),
                    |t| native_values::write(state.module, t, v).map(|v| v[0])))
        {
        Ok(v) => v,
        Err(e) => {
            (*ctx).raise(e.msg.clone());
            state.fault = Some(e);
            0
        }
    }
}
/// Native failures are replayed in bytecode for exact diagnostics. Host effects and
/// randomness are replayed from values, so files, output and input are touched once.
pub(super) struct Replay {
    pub events: VecDeque<Event>,
    pub pure: ptl_rt::builtins::Runtime<ptl_rt::builtins::host::MemoryHost>,
}
impl Replay {
    fn next(&mut self, name: &str, method: bool) -> Option<Event> {
        if self.events.front().is_some_and(|e| e.name == name && e.receiver.is_some() == method) {
            self.events.pop_front()
        } else { None }
    }
    fn missing() -> Fault {
        Fault::new("I799", "native diagnostic replay exhausted host events")
    }
}
impl BuiltinContext for Replay {
    fn call(&mut self, name: &str, args: &[Value], kwargs: &Keywords)
        -> RtResult<CallResult> {
        if let Some(e) = self.next(name, false) { return e.result.map(CallResult::Value); }
        // P4 lowers numeric builtins and len directly, so they have no host event.
        if ptl_rt::builtins::lookup("", name).is_some_and(|s| s.purity == ptl_rt::builtins::Purity::Pure) {
            self.pure.call(name, args, kwargs)
        } else { Err(Self::missing()) }
    }
    fn call_with(&mut self, n: &str, a: &[Value], k: &Keywords,
        _: &mut dyn Caller) -> RtResult<CallResult> {
        self.call(n, a, k)
    }
    fn method_with(&mut self, v: &mut Value, name: &str, args: &[Value],
        kwargs: &Keywords, _: &mut dyn Caller) -> RtResult<Value> {
        if let Some(e) = self.next(name, true) {
            if let Some(r) = e.receiver { *v = r; }
            return e.result;
        }
        // Native list push/pop only mutate the failed invocation's private values.
        if matches!(v, Value::List(_)) && matches!(name, "append" | "pop") {
            self.pure.method_with(v, name, args, kwargs, &mut NoCaller)
        } else if ptl_rt::builtins::lookup(v.type_name(), name).is_some_and(|s| s.purity == ptl_rt::builtins::Purity::Pure) {
            self.pure.method_with(v, name, args, kwargs, &mut NoCaller)
        } else { Err(Self::missing()) }
    }
    fn call_mut(&mut self, name: &str, v: &mut Value, args: &[Value], kwargs: &Keywords)
        -> RtResult<CallResult> {
        self.method_with(v, name, args, kwargs, &mut NoCaller).map(CallResult::Value)
    }
}

#[path="../ffi/native.rs"]
mod ffi;
