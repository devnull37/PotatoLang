//! W-FFI declaration metadata and ABI-specific backend support.
use crate::yukon::{ast::*, hir::Ty};
use ptl_rt::ffi::{CType, Signature};
pub const EXPORT_MARKER:&str="__ptl_export|";
pub fn language_type(t:CType)->Ty { match t {CType::F64=>Ty::Float,CType::Bool=>Ty::Bool,CType::Str=>Ty::Str,CType::Void=>Ty::None,_=>Ty::Int} }
pub fn annotation(t:&Type)->Option<CType> {match &t.kind{TypeKind::Name(n)=>CType::parse(n),TypeKind::None=>Some(CType::Void),_=>None}}
pub fn normalize(t:&mut Type,c:CType){t.kind=match c{CType::Void=>TypeKind::None,_=>TypeKind::Name(match c{CType::F64=>"float",CType::Bool=>"bool",CType::Str=>"str",_=>"int"}.into())};}
pub fn exported(s:&Stmt)->Option<Signature>{let StmtKind::Fn{body,..}=&s.kind else{return None};let StmtKind::Bind{value:Expr{kind:ExprKind::Str{value,..},..},..}=&body.first()?.kind else{return None};Signature::decode(value.strip_prefix(EXPORT_MARKER)?).ok()}
pub fn foreign_call(args:&[Expr])->Option<Signature>{let ExprKind::Str{value,..}=&args.first()?.kind else{return None};Signature::decode(value).ok()}

#[cfg(feature="jit")]
pub mod jit;

pub fn declared(s:&Stmt)->Option<Signature>{
    let StmtKind::Fn{body,..}=&s.kind else{return None};
    let [Stmt{kind:StmtKind::Return(Some(Expr{kind:ExprKind::Call{func,args,..},..})),..}]=body.as_slice() else{return None};
    if !matches!(&func.kind,ExprKind::Name(n) if n=="__ffi$call"){return None}foreign_call(args)
}
pub fn validate(program:&Program,file:&str)->Vec<crate::error::Diag>{
    let mut seen=std::collections::HashMap::new();let mut diags=vec![];
    for s in &program.body{if let Some(sig)=declared(s){
        if let Some(previous)=seen.insert(sig.symbol.clone(),sig.encode()){
            if previous!=sig.encode(){diags.push(crate::error::Diag::new("P910",format!("C symbol {} has conflicting libraries or signatures",sig.symbol)).at(s.pos.span(file)))}
        }
    }}diags
}
