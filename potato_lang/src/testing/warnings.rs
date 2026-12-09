//! W502/W552 live with the test runner. This pass uses resolved calls, including
//! reachable helper functions, so spelling in strings/comments and user names do not warn.
use crate::{error::Diag, yukon::{ast::*, resolver::Resolution}};
use std::collections::{HashMap, HashSet};

fn expressions(stmt:&Stmt)->Vec<&Expr> {
    match &stmt.kind {
        StmtKind::Bind{value,..}=>vec![value],
        StmtKind::Assign{target,value}|StmtKind::AugAssign{target,value,..}=>vec![target,value],
        StmtKind::Expr(e)|StmtKind::Del(e)|StmtKind::Fail(e)|StmtKind::Return(Some(e))=>vec![e],
        StmtKind::Assert{cond,message}=>{let mut es=vec![cond];es.extend(message);es},
        StmtKind::While{cond,..}=>vec![cond],StmtKind::For{iter,..}=>vec![iter],
        StmtKind::If{arms,..}=>arms.iter().map(|a|&a.cond).collect(),_=>vec![],
    }
}
fn children(e:&Expr)->Vec<&Expr> {
    match &e.kind {
        ExprKind::Unary{operand,..}|ExprKind::Starred(operand)=>vec![operand],
        ExprKind::Binary{left,right,..}=>vec![left,right],
        ExprKind::BoolOp{values,..}|ExprKind::Tuple(values)|ExprKind::List(values)|ExprKind::Set(values)=>values.iter().collect(),
        ExprKind::Compare{first,rest,..}=>{let mut v=vec![first.as_ref()];v.extend(rest);v},
        ExprKind::IfExp{cond,then,other}=>vec![cond,then,other],
        ExprKind::Lambda{body,params}=>{let mut v=vec![body.as_ref()];v.extend(params.iter().filter_map(|p|p.default.as_ref()));v},
        ExprKind::Call{func,args,kwargs}=>{let mut v=vec![func.as_ref()];v.extend(args);v.extend(kwargs.iter().map(|k|&k.value));v},
        ExprKind::Attr{obj,..}=>vec![obj],ExprKind::Index{obj,index}=>vec![obj,index],
        ExprKind::Slice{lo,hi,step}=>[lo,hi,step].into_iter().flatten().map(|e|e.as_ref()).collect(),
        ExprKind::Dict(ds)=>ds.iter().flat_map(|d|match d{DictItem::Pair(k,v)=>vec![k,v],DictItem::Spread(e)=>vec![e]}).collect(),
        ExprKind::Comp{elt,gens,..}=>{let mut v=vec![elt.as_ref()];for g in gens{v.push(&g.iter);v.extend(&g.conds);}v},
        ExprKind::DictComp{key,value,gens}=>{let mut v=vec![key.as_ref(),value.as_ref()];for g in gens{v.push(&g.iter);v.extend(&g.conds);}v},
        ExprKind::FStr{parts,..}=>{let mut v=vec![];fparts(parts,&mut v);v},_=>vec![],
    }
}
fn fparts<'a>(parts:&'a [FPart],es:&mut Vec<&'a Expr>){for p in parts{if let FPart::Field(f)=p{es.push(&f.expr);if let Some(FSpec::Dynamic(ps))=&f.spec{fparts(ps,es);}}}}
struct Analysis<'a>{res:&'a Resolution,functions:HashMap<usize,&'a Block>,active:HashSet<usize>,has_assert:bool,random:Vec<Pos>}
impl Analysis<'_>{
    fn expr(&mut self,e:&Expr,seeded:&mut bool){
        for c in children(e){self.expr(c,seeded);}
        if let ExprKind::Call{func,..}=&e.kind {
            let builtin=self.res.builtins.get(&func.pos).copied().or_else(||self.res.references.get(&func.pos).and_then(|id|self.res.bindings[*id].builtin_alias));
            if let Some(name)=builtin{
                if matches!(name,"assert_close"|"assert_grad_close"){self.has_assert=true;}
                if name=="random.seed"{*seeded=true;}
                else if !*seeded && (name.starts_with("random.")||matches!(name,"rand"|"randn"|"randint"|"dropout")){self.random.push(e.pos);}
            }
            if let Some(&id)=self.res.references.get(&func.pos){
                if let Some(&body)=self.functions.get(&id){if self.active.insert(id){self.block(body,seeded);self.active.remove(&id);}}
            }
        }
    }
    fn block(&mut self,body:&Block,seeded:&mut bool){for s in body{
        if matches!(s.kind,StmtKind::Assert{..}){self.has_assert=true;}
        for e in expressions(s){self.expr(e,seeded);}
        match &s.kind {
            StmtKind::If{arms,otherwise}=>{let mut all=*seeded;let mut seeds=vec![];for a in arms{let mut state=*seeded;self.block(&a.body,&mut state);seeds.push(state);}if let Some(b)=otherwise{let mut state=*seeded;self.block(b,&mut state);seeds.push(state);all=seeds.into_iter().all(|b|b);}*seeded=all;},
            StmtKind::While{body,..}|StmtKind::For{body,..}=>{let mut state=*seeded;self.block(body,&mut state);},_=>{},
        }
    }}
}
pub fn warnings(program:&Program,res:&Resolution,source:&str,file:&str)->Vec<Diag>{
    let functions=program.body.iter().filter_map(|s|if let StmtKind::Fn{name_pos,body,..}=&s.kind{res.references.get(name_pos).map(|id|(*id,body))}else{None}).collect();
    let mut a=Analysis{res,functions,active:HashSet::new(),has_assert:false,random:vec![]};
    let mut seeded=false;a.block(&program.body,&mut seeded);a.random.clear();a.has_assert=false;
    let mut diags=vec![];
    for stmt in &program.body{if let StmtKind::Test{name,body,..}=&stmt.kind{
        a.has_assert=false;a.random.clear();a.block(body,&mut seeded.clone());
        if !a.has_assert{diags.push(Diag::new("W502","test has no assertion").at(stmt.pos.span(file)).sym(format!("test {name:?}")).with_source(source).hint("add assert, assert_close or assert_grad_close"));}
        a.random.sort();a.random.dedup();
        for pos in &a.random{diags.push(Diag::new("W552","randomness in this test has no explicit seed").at(pos.span(file)).sym(format!("test {name:?}")).with_source(source).hint("call random.seed(0) before drawing values, or test with --seed N"));}
    }}
    diags
}
