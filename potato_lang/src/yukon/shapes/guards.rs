//! Shared entry-guard evaluator for lowerers; kernels do not need dimension-name metadata.
use super::{D, DimSolver, Proof, TensorShape};
use crate::yukon::{hir::Hir, resolver::{BindingKind,ScopeId}};
use ptl_rt::{Fault,RtResult,Value};

pub fn validate_entry(hir: &Hir, scope: ScopeId, arguments: &[Value]) -> RtResult<()> {
    let Some(scope_data) = hir.resolution.scopes.get(scope) else { return Err(Fault::wrong_type("invalid shape-guard scope")); };
    let params: Vec<_> = scope_data.bindings.iter().filter(|id| matches!(hir.resolution.bindings[**id].kind,BindingKind::Param|BindingKind::MutableParam)).copied().collect();
    let mut solver = DimSolver::default();
    let mut products = Vec::new();
    for guard in hir.shapes.entry_guards.iter().filter(|g| g.scope == scope) {
        let i = params.iter().position(|id| *id == guard.binding).ok_or_else(|| Fault::wrong_type("guard binding is not a parameter"))?;
        let mut value = arguments.get(i).ok_or_else(|| Fault::wrong_type("missing guarded argument"))?;
        for field in &guard.path {
            value = match value {
                Value::Record(r) => r.get(field)?,
                Value::Tuple(vs) => field.parse::<usize>().ok().and_then(|i| vs.as_slice().get(i)).ok_or_else(|| Fault::wrong_type("missing guarded tuple field"))?,
                _ => return Err(Fault::wrong_type("shape guard needs a record or tuple")),
            };
        }
        let Value::Tensor(t) = value else { return Err(Fault::wrong_type("shape guard requires a tensor")); };
        let actual = t.raw().shape();
        let expected = &guard.expected;
        if expected.dtype.as_ref().is_some_and(|dtype| dtype != &t.raw().dtype().to_string()) {
            return Err(fault("X403", expected,actual,&solver).with_hint("cast the input tensor explicitly before calling the function"));
        }
        if let Some(ds) = &expected.dims {
            let (dims, actual_dims) = if ds.first() == Some(&D::Leading) {
                let dims = &ds[1..];
                if actual.len() < dims.len() { return Err(fault("X400",expected,actual,&solver)); }
                (dims,&actual[actual.len()-dims.len()..])
            } else {
                if ds.len() != actual.len() { return Err(fault("X400",expected,actual,&solver)); }
                (ds.as_slice(),actual)
            };
            for (d,n) in dims.iter().zip(actual_dims) {
                let actual_d = D::Fixed((*n).try_into().map_err(|_|Fault::out_of_range("tensor dimension exceeds i64"))?);
                if matches!(d,D::Product(_)) { products.push((d.clone(),actual_d,expected.clone(),actual.to_vec())); }
                else if solver.bind(d,&actual_d) == Proof::Different { return Err(fault("X400",expected,actual,&solver)); }
            }
        }
    }
    for (d,n,expected,actual) in products {
        if solver.equate_product(d,n) == Proof::Different { return Err(fault("X408",&expected,&actual,&solver)); }
    }
    Ok(())
}
fn fault(code: &'static str, expected: &TensorShape, actual: &[usize], solver: &DimSolver) -> Fault {
    let dims = expected.dims.as_ref().map(|ds| ds.iter().map(|d| solver.resolve(d)).collect::<Vec<_>>());
    let resolved = TensorShape {dtype:expected.dtype.clone(),dims};
    let mut fault = Fault::new(code,format!("entry shape mismatch: expected {} ({}), found ({})", expected.display(),resolved.display(),actual.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")))
        .with_hint("pass tensors matching the parameter shapes; dimension names are shared within one call");
    fault.shapes = Some((resolved.dims.as_ref().map(|ds|ds.iter().filter_map(|d|if let D::Fixed(n)=d{(*n).try_into().ok()}else{None}).collect()).unwrap_or_default(),actual.to_vec()));
    fault
}
