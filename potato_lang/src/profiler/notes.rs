use crate::{error::{Diag, Span, App, diag::Fix}, yukon::{self, ast as a, hir::Hir}};
use ptl_tensor::profile::{Data, Site};
use std::collections::{BTreeMap, HashMap};
pub(super) fn source_line(file:&str,line:usize)->String {std::fs::read_to_string(file).ok().and_then(|s|s.lines().nth(line.saturating_sub(1)).map(str::to_string)).unwrap_or_default()}
fn span(site:&Site)->Span {Span::on_line(&site.file,site.line,site.col,site.col+1)}
fn note(site:&Site,code:&str,msg:impl Into<String>,fix:&str)->Diag {
    Diag::new(code,msg).at(span(site)).sym(&site.sym).hint(format!("fix: {fix}"))
        .fix(Fix::new(format!("{code}.repair"),App::Placeholder,fix))
}
fn replacement(file:&str,source:&str,line:usize,text:&str,title:&str,code:&str)->Fix {
    Fix::maybe(format!("{code}.repair"),title).edit(Span::whole_line(file,source,line),text)
}
fn identifier(s:&str)->bool {!s.is_empty() && s.chars().all(|c|c=='_'||c.is_alphanumeric())}
fn finish(mut d:Diag,fix:Option<Fix>,source:&str,file:&str)->Diag {
    if let Some(fix)=fix {
        // Never publish an executable edit that fails parsing or checking.
        if let Ok(fixed)=fix.apply(file,source) {if yukon::check_typed_program(&fixed,file).ok() {d.fixes=vec![fix];}}
    }
    d.with_source(source)
}
pub(super) fn diagnose(data:&Data,hir:&Hir,source:&str,file:&str,tier:&str,fallback:&[String])->Vec<Diag> {
    let lines=source.lines().collect::<Vec<_>>();
    let mut samples=HashMap::<(&str,usize),u64>::new();
    let mut syms=HashMap::<&str,u64>::new();
    for s in &data.samples {if let Some(&id)=s.stack.last() {let site=&data.sites[id];*samples.entry((&site.sym,site.line)).or_default()+=s.ns; *syms.entry(&site.sym).or_default()+=s.ns;}}
    let mut ranked=Vec::<(u64,Diag)>::new();
    // Aggregate by source line, not bytecode instruction, to prevent duplicates.
    let mut effects=BTreeMap::<(&str,usize,&str),(usize,u64,u64,u64)>::new();
    for ((id,code),cost) in &data.effects {
        if !code.starts_with('P') {continue;}
        let s=&data.sites[*id];let e=effects.entry((&s.sym,s.line,code)).or_insert((*id,0,0,0));e.1+=cost.calls;e.2+=cost.bytes;e.3+=cost.ns;
    }
    for ((sym,line,code),(id,calls,bytes,ns)) in &effects {
        if *calls<2 || (*code=="P803" && *bytes==0) {continue;}
        let site=&data.sites[*id];
        let text=lines.get(line.saturating_sub(1)).copied().unwrap_or("").trim();
        let mut fix=None;
        let native_checks = *code == "P804.native";
        let code=code.split('.').next().unwrap_or(code);
        let (msg,repair)=match code {
            "P801"=>{
                // Resolver evidence: an unused direct alias still keeps COW storage alive.
                for b in &hir.resolution.bindings {
                    if b.copied && b.reads==0 && b.symbol.as_deref()==Some(sym) {
                        let alias=lines.get(b.declaration.line as usize-1).copied().unwrap_or("").trim();
                        let root=text.split('[').next().unwrap_or("");
                        if alias != format!("let {} = {root}",b.name) && alias != format!("var {} = {root}",b.name) {continue;}
                        let l=b.declaration.line as usize;
                        fix=Some(replacement(file,source,l,"","remove the unused alias before mutation","P801"));break;
                    }
                }
                (format!("storage is shared: {calls} copy-on-write copies ({bytes} bytes)"),"release unused aliases before mutation, or build the final value once outside the loop")
            }
            "P803"=>{
                if let Some((lhs,rhs))=text.split_once(" = ") {
                    if identifier(lhs) {if let Some(arg)=rhs.strip_prefix(&format!("{lhs} + [")).and_then(|s|s.strip_suffix(']')) {
                        fix=Some(replacement(file,source,*line,&format!("{lhs}.append({arg})"),"append in place instead of concatenating the growing boxed list","P803"));
                    }}
                }
                (format!("list growth in a hot loop: {calls} growth/copy requests ({bytes} bytes); boxed lists prevent native array speed"),"append/extend a unique list, or preallocate/build it once instead of repeated concatenation")
            }
            "P804"=>{
                // A sum of indexed elements can use the runtime's checked reduction once.
                if let Some((lhs,rhs))=text.split_once(" += ") {
                    if let Some((xs,index))=rhs.split_once('[').and_then(|(xs,ix)|ix.strip_suffix(']').map(|ix|(xs,ix))) {
                        if identifier(lhs)&&identifier(xs)&&identifier(index) && *line>=2 {
                            let header=lines[*line-2].trim();
                            if header==format!("for {index} in range(len({xs}))") && lines.get(*line).is_some_and(|s|s.trim()=="end") {
                                let indent=lines[*line-2].chars().take_while(|c|c.is_whitespace()).count();
                                fix=Some(Fix::maybe("P804.reduce","replace indexed loop with one checked sum")
                                    .edit(Span::new(file,*line-1,indent+1,*line+1,lines[*line].chars().count()+1),format!("{lhs} += sum({xs})")));
                            }
                        }
                    }
                }
                (format!("bounds checks kept in the hot {} loop: {calls} checked {} reads",if native_checks {"native"} else {"VM"},if native_checks {"array"} else {"boxed-list"}),"use a bulk sum/reduction or a typed list and canonical range(len(xs)) loop so the JIT can hoist checks")
            }
            "P805"=>{
                // Materialize a loop-invariant view once at the declaration.
                let root=text.split("reshape(").nth(1).and_then(|s|s.split(',').next()).map(str::trim);
                if let Some(root)=root.filter(|s|identifier(s)) {
                    for (n,t) in lines.iter().enumerate().take(line.saturating_sub(1)) {
                        let t=t.trim();
                        if let Some(rhs)=t.strip_prefix(&format!("let {root} = ")).filter(|rhs|rhs.starts_with("transpose(")) {
                            fix=Some(replacement(file,source,n+1,&format!("let {root} = ({rhs}).copy()"),"materialize the invariant transposed view once before the loop","P805"));
                        }
                    }
                }
                (format!("non-contiguous view copied {calls} times ({bytes} bytes) during materialization/reshape"),"make the invariant view contiguous once outside the loop, then reshape the contiguous value")
            }
            _=>continue,
        };
        let observed=samples.get(&(*sym,*line)).copied().unwrap_or(0);
        // Rank measured root-cause time, with sampled source cost as a fallback.
        let score=if *ns>0 { *ns } else {observed/4};
        ranked.push((score,finish(note(site,code,msg,repair),fix,source,file)));
    }
    // Actual runtime types name the Any source; fully inferred unannotated code gets no warning.
    for (id,b) in hir.resolution.bindings.iter().enumerate() {
        if hir.bindings[id].is_concrete() {continue;}
        let Some(sym)=b.symbol.as_deref() else {continue;};
        let ns=syms.get(sym).copied().unwrap_or(0);if ns==0 {continue;}
        let actual=data.arguments.get(&(sym.into(),b.name.clone()));
        let site=Site {sym:sym.into(),file:file.into(),line:b.pos.line as usize,col:b.pos.col as usize};
        let mut fix=None;
        if let Some(types)=actual.filter(|ts|ts.len()==1) {
            let ty=types.first().unwrap();
            if matches!(ty.as_str(),"int"|"float"|"bool"|"str") {
                let text=lines.get(site.line-1).copied().unwrap_or("");
                let needle=format!("{}: Any",b.name);
                if text.contains(&needle) {fix=Some(replacement(file,source,site.line,text.trim_start().replace(&needle,&format!("{}: {ty}",b.name)).as_str(),"annotate the observed parameter type to enable unboxed native execution","P800"));}
                else if b.annotation.is_none() {fix=Some(Fix::maybe("P800.annotate","annotate the observed parameter type").edit(b.pos.end().span(file),format!(": {ty}")));}
            }
        }
        let cause=if b.annotation.is_some() {"an explicit dynamic annotation"}else{"failed inference from incompatible/unknown call sites"};
        ranked.push((ns,finish(note(&site,"P800",format!("hot function has untyped values: `{}` is {} from {cause}; tagged values block native speed",b.name,hir.bindings[id]),"annotate the numeric parameter/local, normalize call-site types, and run with --tier jit"),fix,source,file)));
    }
    for reason in fallback {
        let Some((name,why))=reason.split_once(": ") else {continue;};
        let sym=format!("fn {name}");let ns=syms.get(sym.as_str()).copied().unwrap_or(0);if ns==0 {continue;}
        if ranked.iter().any(|(_,d)|d.code=="P800"&&d.sym.as_deref()==Some(sym.as_str())) {continue;}
        let line=hir.program.body.iter().find_map(|s|matches!(&s.kind,a::StmtKind::Fn{name:n,..} if n==name).then_some(s.pos.line as usize)).unwrap_or(1);
        let site=Site {sym,file:file.into(),line,col:1};
        ranked.push((ns/4,note(&site,"P800",format!("native lowering failed: {why}; hot code stays in tagged/boxed VM values"),"rewrite the named unsupported operation using a supported typed operation; annotations alone cannot repair this lowering failure").with_source(source)));
    }
    // Fusion currently spans expressions. A single-use intermediate ends that expression.
    // Restrict to observed tensor kernels and verifier-checked edits, never dead code.
    let unfused=data.kernels.iter().filter(|((_,op),_)|op.starts_with("binary.")||op.starts_with("unary.")).map(|(_,c)|c.ns).sum::<u64>();
    if unfused>0 {
        let mut edits=Vec::new();let mut first=None;
        let mut rewritten=lines.iter().map(|s|s.to_string()).collect::<Vec<_>>();
        for n in 0..rewritten.len() {
            let t=rewritten[n].clone();
            let Some((name,rhs))=t.trim().strip_prefix("let ").and_then(|s|s.split_once(" = ")) else {continue;};
            if !identifier(name) || n+1>=lines.len() {continue;}
            let Some((id,_))=data.kernels.iter().find(|((id,op),_)|data.sites[*id].line==n+1 && (op.starts_with("binary.")||op.starts_with("unary."))) .map(|((id,op),_)|(*id,op)) else {continue;};
            let next=rewritten[n+1].trim();
            let words=|s:&str|s.split(|c:char|!c.is_alphanumeric()&&c!='_').filter(|w|*w==name).count();
            if words(source)!=2 || words(next)!=1 {continue;}
            // Replace a whole identifier, never a substring in a larger name.
            let mut out=String::new();let mut word=String::new();
            for c in next.chars().chain(std::iter::once('\0')) {if c.is_alphanumeric()||c=='_' {word.push(c);} else {if word==name {out.push_str(&format!("({rhs})"));}else{out.push_str(&word);}word.clear();if c!='\0'{out.push(c);}}}
            rewritten[n]=String::new();
            let indent=lines[n+1].chars().take_while(|c|c.is_whitespace()).count();
            rewritten[n+1]=format!("{}{out}"," ".repeat(indent));
            edits.push((n+1,n+2,out));first.get_or_insert(id);
        }
        if let Some(id)=first {
            let mut fix=Fix::maybe("P802.inline","inline single-use tensor intermediates into one expression and execute with --tier jit");
            for (n,(old,new)) in lines.iter().zip(&rewritten).enumerate() {
                if old.trim()!=new.trim() {fix=fix.edit(Span::whole_line(file,source,n+1),new.trim_start());}
            }
            let msg=if tier=="vm" {"VM tensor operations execute unfused"}else{"single-use tensor intermediate breaks expression fusion"};
            ranked.push((unfused,finish(note(&data.sites[id],"P802",format!("{msg}; intermediate buffers and memory passes block native speed"),"inline single-use tensor intermediates into one expression and run with --tier jit"),Some(fix),source,file)));
        }
    }
    ranked.sort_by(|(a,da),(b,db)|b.cmp(a).then_with(||da.code.cmp(&db.code)).then_with(||da.at.cmp(&db.at)));
    ranked.into_iter().map(|(_,d)|d).collect()
}
