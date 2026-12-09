//! Preserve the canonical interop surface when formatting desugared functions.
use super::*;
impl Printer<'_>{
    pub(super) fn foreign(&mut self,s:&Stmt,depth:usize)->bool{
        let StmtKind::Fn{name,params,body,..}=&s.kind else{return false};
        let exported=crate::ffi::exported(s);
        let foreign=crate::ffi::declared(s);
        let Some(sig)=exported.as_ref().or(foreign.as_ref()) else{return false};
        let params=params.iter().zip(&sig.params).map(|(p,t)|format!("{}: {}",p.name,t.name())).collect::<Vec<_>>().join(", ");
        let header=if exported.is_some(){format!("export fn {name}({params}) -> {}",sig.ret.name())}else{format!("extern {} fn {name}({params}) -> {} = {}",string(&sig.library),sig.ret.name(),string(&sig.symbol))};
        self.line(header,s.pos.line,depth);
        if exported.is_some(){self.block(&body[1..],depth+1)}
        self.line("end".into(),s.pos.end_line,depth);true
    }
}
