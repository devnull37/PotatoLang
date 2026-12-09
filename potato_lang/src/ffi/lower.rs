//! Native foreign lowering, included inside jit::lower to keep its shared hook small.
use super::*;
use ptl_rt::ffi::CType;
impl FunctionCx<'_, '_> {
    pub(super) fn foreign(&mut self,args:&[a::Expr],at:a::Pos,out:&mut Vec<i::Stmt>)->R<i::Expr>{
        let sig=crate::ffi::foreign_call(args).ok_or_else(||LowerError{at,reason:"C call needs a literal signature".into()})?;
        let mut original=vec![];
        for a in &args[1..]{let e=self.expr(a,out)?;original.push(self.temp(e,out)?);}
        if !sig.params.contains(&CType::Str) {
            let mut native=vec![];
            for (arg,t) in original.into_iter().zip(&sig.params) {
                if matches!(t,CType::I64|CType::F64|CType::Bool|CType::Ptr){native.push(arg)}else{
                    let check=self.host_expr(&format!("ffi.check|{}",t.name()),vec![arg],Some(H::Int),at)?;
                    native.push(self.temp(check,out)?);
                }
            }
            let ret=match sig.ret{CType::Void=>None,CType::F64=>Some(H::Float),CType::Bool=>Some(H::Bool),_=>Some(H::Int)};
            let value=self.host_expr(&format!("ffi.direct|{}",sig.encode()),native,ret,at)?;
            let mut raw=vec![];
            if sig.ret==CType::Void{out.push(b::expr(value).at(at.line));}else{raw.push(self.temp(value,out)?);}
            return self.host_expr(&format!("ffi.return|{}",sig.ret.name()),raw,Some(crate::ffi::language_type(sig.ret)),at);
        }
        let frame=self.host_expr(&format!("ffi.prepare|{}",sig.encode()),original,Some(H::Int),at)?;
        let frame=self.temp(frame,out)?;
        let mut native=vec![];
        for(k,t)in sig.params.iter().enumerate(){
            let h=match t{CType::F64=>H::Float,CType::Bool=>H::Bool,_=>H::Int};
            let arg=self.host_expr(&format!("ffi.arg|{k}"),vec![frame.clone()],Some(h),at)?;
            native.push(self.temp(arg,out)?);
        }
        let rt=match sig.ret{CType::Void=>None,CType::F64=>Some(H::Float),CType::Bool=>Some(H::Bool),_=>Some(H::Int)};
        let value=self.host_expr(&format!("ffi.direct|{}",sig.encode()),native,rt,at)?;
        let mut finish=vec![frame];
        if sig.ret==CType::Void{out.push(b::expr(value).at(at.line));}else{finish.push(self.temp(value,out)?);}
        self.host_expr("ffi.finish",finish,Some(crate::ffi::language_type(sig.ret)),at)
    }
}
