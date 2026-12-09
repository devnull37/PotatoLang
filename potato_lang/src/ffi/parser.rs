//! Included under the statement parser: all FFI syntax stays out of shared parser code.
use super::*;
use ptl_rt::ffi::{CType, Signature};
impl Front<'_, '_> {
    fn ffi_error<T>(&mut self,at:Pos,msg:impl Into<String>)->PResult<T>{self.report(Diag::new("P910",msg).at(self.p.span(at)));Err(Stop)}
    fn ffi_signature(&mut self,params:&mut [Param],returns:&mut Option<Type>,library:String,symbol:String,at:Pos)->PResult<Signature>{
        if params.len()>32{return self.ffi_error(at,"C declarations accept at most 32 arguments")}
        if symbol.is_empty()||!symbol.bytes().enumerate().all(|(i,b)|b.is_ascii_alphabetic()||b==b'_'||(i>0&&b.is_ascii_digit())){return self.ffi_error(at,"C symbol must be an ASCII identifier (use an extern C wrapper for C++)")}
        if library.contains('\0'){return self.ffi_error(at,"C library name contains NUL")}
        let mut types=vec![];
        for p in params{
            if p.mutable||p.default.is_some(){return self.ffi_error(p.pos,"C parameters have no var or defaults")}
            let Some(t)=p.annotation.as_mut() else{return self.ffi_error(p.pos,"every C parameter needs an explicit ABI type")};
            let Some(c)=crate::ffi::annotation(t).filter(|c|*c!=CType::Void) else{return self.ffi_error(t.pos,"C parameter type must be int, float, bool, str, ptr or a fixed integer width")};
            types.push(c);crate::ffi::normalize(t,c);
        }
        let Some(t)=returns.as_mut() else{return self.ffi_error(at,"C declaration needs an explicit return type (None for void)")};
        let Some(ret)=crate::ffi::annotation(t) else{return self.ffi_error(t.pos,"unsupported C return type")};crate::ffi::normalize(t,ret);
        Ok(Signature{library,symbol,params:types,ret})
    }
    pub(super) fn foreign_function(&mut self,indent:u32,start:Pos)->PResult<Stmt>{
        if !self.frames.is_empty(){return self.ffi_error(start,"extern functions must be declared at top level")}
        self.p.advance();let library_at=self.p.pos();
        let library=if let Tok::Str(s,..)=self.p.peek().clone(){self.p.advance();s}else{return self.ffi_error(library_at,"write extern \"library\" fn name(...) -> type = \"symbol\", then end")};
        if library.is_empty(){return self.ffi_error(library_at,"C library name cannot be empty")}
        if !self.p.eat_kw(Kw::Fn){return self.ffi_error(self.p.pos(), "expected fn after C library")}let(name,name_pos)=self.name()?;
        let mut params=self.params(false)?;let mut returns=if self.p.eat_op(Op::Arrow){Some(self.annotation()?)}else{None};
        self.expect_op(Op::Assign)?;let symbol_at=self.p.pos();
        let symbol=if let Tok::Str(s,..)=self.p.peek().clone(){self.p.advance();s}else{return self.ffi_error(symbol_at,"C symbol must be a quoted string")};
        let sig=self.ffi_signature(&mut params,&mut returns,library,symbol,start)?;
        let (body,owns)=self.body(indent,start,false)?;self.end(owns)?;
        if !body.is_empty(){return self.ffi_error(start,"extern declaration has no body; close it with end")}
        let mut args=vec![Expr::new(ExprKind::Str{value:sig.encode(),quote:Quote::Double},library_at)];
        args.extend(params.iter().map(|p|Expr::new(ExprKind::Name(p.name.clone()),p.name_pos)));
        let call=Expr::new(ExprKind::Call{func:Box::new(Expr::new(ExprKind::Name("__ffi$call".into()),start)),args,kwargs:vec![]},start.to(symbol_at));
        Ok(Stmt{kind:StmtKind::Fn{name,name_pos,params,returns,body:vec![Stmt{kind:StmtKind::Return(Some(call)),pos:start}]},pos:start.to(self.statement_end())})
    }
    pub(super) fn exported_function(&mut self,indent:u32,start:Pos)->PResult<Stmt>{
        self.p.advance();if !self.p.is_kw(Kw::Fn){return self.ffi_error(start,"export must be followed by fn")}
        let mut s=self.function(indent,start)?;
        if let StmtKind::Fn{name,params,returns,body,..}=&mut s.kind{
            let sig=self.ffi_signature(params,returns,String::new(),name.clone(),start)?;
            body.insert(0,Stmt{kind:StmtKind::Bind{mutable:false,target:Target::Name("__ffi_export$".into(),start),annotation:None,value:Expr::new(ExprKind::Str{value:format!("{}{}",crate::ffi::EXPORT_MARKER,sig.encode()),quote:Quote::Double},start)},pos:start});
        }Ok(s)
    }
}
