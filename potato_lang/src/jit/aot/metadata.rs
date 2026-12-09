//! Bake-time layout/import metadata. No AST, IR bodies or bytecode on successful startup.
//! This private format is embedded by the matching compiler/runtime, never read from disk.
use super::super::{HostBinding, Lowered};
use ptl_jit::ir::*;

pub(crate) fn encode(lower: &Lowered) -> Vec<u8> {
    fn n(out: &mut Vec<u8>, v: usize) { out.extend_from_slice(&(v as u32).to_le_bytes()); }
    fn text(out: &mut Vec<u8>, s: &str) { n(out,s.len()); out.extend_from_slice(s.as_bytes()); }
    fn ty(out: &mut Vec<u8>, t: Ty) {
        let (tag,id) = match t { Ty::I64=>(0,0),Ty::F64=>(1,0),Ty::Bool=>(2,0),
            Ty::Rec(r)=>(3,r.0),Ty::List(r)=>(4,r.0),Ty::Opt(r)=>(5,r.0),
            Ty::Handle(r)=>(6,r.0),Ty::Tensor(d,r)=>(7,(d as u32)<<8|r as u32) };
        out.push(tag); n(out,id as usize);
    }
    let m=&lower.module;
    let mut out=vec![];
    n(&mut out,m.types.len()); for t in &m.types { ty(&mut out,*t); }
    n(&mut out,m.records.len()); for r in &m.records {
        text(&mut out,&r.name); n(&mut out,r.fields.len());
        for (name,t) in &r.fields { text(&mut out,name); ty(&mut out,*t); }
    }
    n(&mut out,m.hosts.len()); for (h,b) in m.hosts.iter().zip(&lower.hosts) {
        text(&mut out,&b.operation); n(&mut out,h.params.len());
        for t in &h.params { ty(&mut out,*t); }
        out.push(u8::from(h.ret.is_some())); if let Some(t)=h.ret { ty(&mut out,t); }
    }
    out
}
pub(super) fn decode(mut data: &[u8]) -> Lowered {
    fn byte(data: &mut &[u8]) -> u8 { let v=data[0]; *data=&data[1..]; v }
    fn n(data: &mut &[u8]) -> usize { let v=u32::from_le_bytes(data[..4].try_into().unwrap()); *data=&data[4..]; v as usize }
    fn text(data: &mut &[u8]) -> String { let len=n(data); let v=std::str::from_utf8(&data[..len]).unwrap().into(); *data=&data[len..]; v }
    fn ty(data: &mut &[u8]) -> Ty {
        let tag=byte(data); let id=n(data) as u32;
        match tag {0=>Ty::I64,1=>Ty::F64,2=>Ty::Bool,3=>Ty::Rec(RecId(id)),4=>Ty::List(TyRef(id)),
            5=>Ty::Opt(TyRef(id)),6=>Ty::Handle(HandleTy(id)),7=>Ty::Tensor(DType::from_code(id>>8).unwrap(),id as u8),_=>unreachable!()}
    }
    let mut module=Module::new();
    module.types=(0..n(&mut data)).map(|_|ty(&mut data)).collect();
    module.records=(0..n(&mut data)).map(|_| {
        let name=text(&mut data);
        let fields=(0..n(&mut data)).map(|_|(text(&mut data),ty(&mut data))).collect();
        RecordDef {name,fields}
    }).collect();
    let mut hosts=vec![];
    for id in 0..n(&mut data) {
        let operation=text(&mut data);
        let params=(0..n(&mut data)).map(|_|ty(&mut data)).collect();
        let ret=if byte(&mut data)!=0 {Some(ty(&mut data))}else{None};
        module.hosts.push(HostImport {name:operation.clone(),params,ret});
        hosts.push(HostBinding {id:HostId(id as u32),operation,tensor:None});
    }
    assert!(data.is_empty());
    Lowered {module,hosts,entries:vec![],fallback:vec![],constants:Default::default()}
}
