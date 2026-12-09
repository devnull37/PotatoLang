//! P5's borrowed host slots and owned results. All opaque pointers use P4's ABI.
use ptl_jit::{abi, ir as i, layout};
use ptl_rt::{Fault, RtResult, Value as V};
use std::{ffi::c_void, rc::Rc};

unsafe extern "C" fn retain(p: *mut c_void) {
    Rc::increment_strong_count(p.cast::<V>());
}
unsafe extern "C" fn release(p: *mut c_void) {
    Rc::decrement_strong_count(p.cast::<V>());
}
pub(super) fn info(m: &i::Module, t: i::Ty) -> &'static abi::ElemInfo {
    abi::elem_info(&layout::slot_kinds(&layout::slots(m, t),
                &|_| abi::SlotKind::Handle { retain, release }))
}
/// Decode borrowed slots without consuming any references.
pub(super) unsafe fn read(m: &i::Module, t: i::Ty, slots: &[u64]) -> V {
    use i::Ty::*;
    match t {
        I64 => V::Int(slots[0] as i64),
        F64 => V::Float(f64::from_bits(slots[0])),
        Bool => V::Bool(slots[0] != 0),
        Handle(_) => (*(slots[0] as *const V)).clone(),
        Tensor(..) =>
            V::Tensor(super::boundary::borrow_tensor(slots[0] as
                        *const abi::TensorDesc)),
        List(el) => {
            let p = slots[0] as *mut abi::ListHdr;
            let t = m.ty(el);
            let inf = &*(*p).info;
            if matches!(t, I64 | F64 | Bool) {
                return V::list((0..(*p).len as usize).map(|k| {
                    let element = abi::elem_ptr(p, k);
                    match t {
                        I64 => V::Int(*element.cast::<i64>()),
                        F64 => V::Float(*element.cast::<f64>()),
                        _ => V::Bool(*element != 0),
                    }
                }).collect());
            }
            V::list((0..(*p).len as
                                    usize).map(|k|
                            {
                                let e = abi::elem_ptr(p, k);
                                let raw =
                                    inf.slots.iter().map(|(o, kind)|
                                                if kind.size() == 1 {
                                                    *e.add(*o) as u64
                                                } else { *(e.add(*o).cast::<u64>()) }).collect::<Vec<_>>();
                                read(m, t, &raw)
                            }).collect())
        }
        Opt(el) =>
            if slots[0] == 0 {
                V::None
            } else { read(m, m.ty(el), &slots[1..]) },
        Rec(r) => {
            let def = m.record(r);
            let mut off = 0;
            let vs =
                def.fields.iter().map(|(_, t)|
                            {
                                let n = layout::slots(m, *t).len();
                                let v = read(m, *t, &slots[off..off + n]);
                                off += n;
                                v
                            }).collect();
            if def.name == "$none" {
                V::None
            } else if def.name.starts_with("$tuple") {
                V::tuple(vs)
            } else {
                V::Record(ptl_rt::Record::new(ptl_rt::RecordType::new(&def.name,
                                &def.fields.iter().map(|(n, _)|
                                                n.as_str()).collect::<Vec<_>>()), vs).unwrap())
            }
        }
    }
}
/// Encode owned slots. Returned pointers each own one reference; nested list elements
/// transfer those references into the new list block.
pub(super) fn write(m: &i::Module, t: i::Ty, v: V) -> RtResult<Vec<u64>> {
    use i::Ty::*;
    Ok(match (t, v) {
            (I64, V::Int(n)) => vec![n as u64],
            (F64, V::Float(n)) => vec![n.to_bits()],
            (F64, V::Int(n)) => vec![(n as f64).to_bits()],
            (Bool, V::Bool(b)) => vec![b as u64],
            (Handle(_), v) => vec![Rc::into_raw(Rc::new(v)) as u64],
            (Tensor(..), V::Tensor(v)) =>
                vec![super::boundary::make_tensor(v) as u64],
            (List(el), V::List(vs)) => {
                let el = m.ty(el);
                let inf = info(m, el);
                let p = abi::list_alloc(inf, vs.len());
                if p.is_null() {
                    return Err(Fault::new("I702",
                                "native list allocation failed"));
                }
                for (k, v) in vs.iter().enumerate() {
                    // Scalar arrays cross this bridge without one heap allocation
                    // per element. Compound elements retain the recursive encoder.
                    let scalar = match (el, v) {
                        (I64, V::Int(n)) => Some(*n as u64),
                        (F64, V::Float(n)) => Some(n.to_bits()),
                        (F64, V::Int(n)) => Some((*n as f64).to_bits()),
                        (Bool, V::Bool(n)) => Some(*n as u64),
                        _ => None,
                    };
                    if let Some(raw) = scalar {
                        unsafe {
                            let element = abi::elem_ptr(p, k);
                            if el == Bool { *element = raw as u8; }
                            else { *element.cast::<u64>() = raw; }
                        }
                        continue;
                    }
                    let raw =
                        match write(m, el, v.clone()) {
                            Ok(v) => v,
                            Err(e) => {
                                unsafe { abi::list_release(p); }
                                return Err(e);
                            }
                        };
                    unsafe {
                        let e = abi::elem_ptr(p, k);
                        for ((off, kind), v) in inf.slots.iter().zip(raw) {
                            if kind.size() == 1 {
                                *e.add(*off) = v as u8;
                            } else { *e.add(*off).cast::<u64>() = v; }
                        }
                    }
                }
                vec![p as u64]
            }
            (Opt(_), V::None) => vec![0;layout::slots(m,t).len()],
            (Opt(el), v) => {
                let mut raw = vec![1];
                raw.extend(write(m, m.ty(el), v)?);
                raw
            }
            (Rec(r), v) => {
                let vs =
                    match v {
                        V::Tuple(v) => v.as_slice().to_vec(),
                        V::Record(v) => v.values().to_vec(),
                        V::None if m.record(r).name == "$none" => vec![],
                        _ =>
                            return Err(Fault::wrong_type("native record result mismatch")),
                    };
                let mut raw = vec![];
                for ((_, t), v) in m.record(r).fields.iter().zip(vs) {
                    raw.extend(write(m, *t, v)?);
                }
                raw
            }
            _ =>
                return Err(Fault::wrong_type("runtime result does not match native signature")),
        })
}
