//! Small exact solver for dimension equalities and element-count products.
use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Dimension {
    Fixed(i64),
    Symbol(String),
    Unknown,
    Leading,
    Product(Vec<Dimension>),
}
impl Dimension {
    pub fn product(ds: impl IntoIterator<Item = Dimension>) -> Self {
        let mut factors = Vec::new();
        let mut constant = 1i64;
        for d in ds {
            let flat = match d { Self::Product(v) => v, d => vec![d] };
            for d in flat {
                match d {
                    Self::Fixed(n) => match constant.checked_mul(n) {
                        Some(n) => constant = n,
                        None => return Self::Unknown,
                    },
                    Self::Unknown | Self::Leading => return Self::Unknown,
                    d => factors.push(d),
                }
            }
        }
        if constant == 0 { return Self::Fixed(0); }
        factors.sort();
        if constant != 1 || factors.is_empty() { factors.insert(0, Self::Fixed(constant)); }
        if factors.len() == 1 { factors.remove(0) } else { Self::Product(factors) }
    }
}
impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(n) => write!(f, "{n}"),
            Self::Symbol(n) => write!(f, "{}", n.rsplit("::").next().unwrap_or(n).trim_start_matches("$actual:").trim_start_matches("$call:").trim_start_matches("$record:").trim_start_matches("$fields:")),
            Self::Unknown => write!(f, "_"),
            Self::Leading => write!(f, "..."),
            Self::Product(ds) => {
                for (i, d) in ds.iter().enumerate() {
                    if i > 0 { write!(f, " * ")?; }
                    write!(f, "{d}")?;
                }
                Ok(())
            }
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proof { Equal, Different, Unknown }

#[derive(Debug, Clone, Default)]
pub struct DimSolver {
    bindings: BTreeMap<String, Dimension>,
    pub products: Vec<(Dimension, Dimension)>,
}
impl DimSolver {
    pub fn resolve(&self, d: &Dimension) -> Dimension {
        self.resolve_depth(d, 0)
    }
    fn resolve_depth(&self, d: &Dimension, depth: usize) -> Dimension {
        if depth > self.bindings.len() { return d.clone(); }
        match d {
            Dimension::Symbol(n) => self.bindings.get(n)
                .map(|d| self.resolve_depth(d, depth + 1)).unwrap_or_else(|| d.clone()),
            Dimension::Product(ds) => Dimension::product(ds.iter().map(|d| self.resolve_depth(d, depth + 1))),
            _ => d.clone(),
        }
    }
    /// Symbolic dimensions in an operation are rigid: distinct names do not establish equality.
    /// Only parameter/record binding and explicit product equations introduce equalities.
    pub fn prove(&self, a: &Dimension, b: &Dimension) -> Proof {
        let (a, b) = (self.resolve(a), self.resolve(b));
        if matches!(a, Dimension::Unknown | Dimension::Leading) || matches!(b, Dimension::Unknown | Dimension::Leading) {
            Proof::Unknown
        } else if a == b { Proof::Equal }
        else if matches!((&a, &b), (Dimension::Fixed(_), Dimension::Fixed(_))) { Proof::Different }
        else if self.products.iter().any(|(x,y)| (self.resolve(x) == a && self.resolve(y) == b) || (self.resolve(x) == b && self.resolve(y) == a)) { Proof::Equal } else { Proof::Different }
    }
    pub fn bind(&mut self, expected: &Dimension, actual: &Dimension) -> Proof {
        let a = self.resolve(expected);
        let b = self.resolve(actual);
        if matches!(a, Dimension::Unknown | Dimension::Leading) || matches!(b, Dimension::Unknown | Dimension::Leading) { return Proof::Unknown; }
        if a == b { return Proof::Equal; }
        if let Dimension::Symbol(n) = &a {
            if contains(&b, n) { return Proof::Different; }
            self.bindings.insert(n.clone(), b);
            return if self.inconsistent_products() { Proof::Different } else { Proof::Equal };
        }
        if matches!(a, Dimension::Product(_)) || matches!(b, Dimension::Product(_)) {
            return self.equate_product(a, b);
        }
        Proof::Different
    }
    pub fn equate_product(&mut self, a: Dimension, b: Dimension) -> Proof {
        let (a, b) = (self.resolve(&a), self.resolve(&b));
        if a == b { return Proof::Equal; }
        let (ca, mut sa) = factors(&a);
        let (cb, mut sb) = factors(&b);
        let (Some(ca), Some(cb)) = (ca, cb) else { return Proof::Unknown; };
        let common: Vec<_> = sa.iter().filter_map(|(k,v)| sb.get(k).map(|n| (k.clone(),(*v).min(*n)))).collect();
        for (k, n) in common { if let Some(v) = sa.get_mut(&k) { *v -= n; } if let Some(v) = sb.get_mut(&k) { *v -= n; } }
        sa.retain(|_, n| *n > 0);
        sb.retain(|_, n| *n > 0);
        if sa.is_empty() && sb.is_empty() { return if ca == cb { Proof::Equal } else { Proof::Different }; }
        if sa.len() == 1 && sa.values().next() == Some(&1) && sb.is_empty() && ca != 0 {
            if cb % ca != 0 || cb / ca < 0 { return Proof::Different; }
            self.bindings.insert(sa.keys().next().unwrap().clone(), Dimension::Fixed(cb / ca));
            return if self.inconsistent_products() { Proof::Different } else { Proof::Equal };
        }
        if sb.len() == 1 && sb.values().next() == Some(&1) && sa.is_empty() && cb != 0 {
            if ca % cb != 0 || ca / cb < 0 { return Proof::Different; }
            self.bindings.insert(sb.keys().next().unwrap().clone(), Dimension::Fixed(ca / cb));
            return if self.inconsistent_products() { Proof::Different } else { Proof::Equal };
        }
        self.products.push((a, b));
        Proof::Unknown
    }
    fn inconsistent_products(&self) -> bool {
        self.products.iter().any(|(a,b)| matches!((self.resolve(a), self.resolve(b)), (Dimension::Fixed(a), Dimension::Fixed(b)) if a != b))
    }
}
fn contains(d: &Dimension, name: &str) -> bool {
    match d { Dimension::Symbol(n) => n == name, Dimension::Product(ds) => ds.iter().any(|d| contains(d, name)), _ => false }
}
fn factors(d: &Dimension) -> (Option<i64>, BTreeMap<String, usize>) {
    let mut symbols = BTreeMap::new();
    let mut constant = Some(1i64);
    fn visit(d: &Dimension, c: &mut Option<i64>, s: &mut BTreeMap<String, usize>) {
        match d {
            Dimension::Fixed(n) => *c = c.and_then(|c| c.checked_mul(*n)),
            Dimension::Symbol(n) => *s.entry(n.clone()).or_default() += 1,
            Dimension::Product(ds) => for d in ds { visit(d, c, s); },
            _ => *c = None,
        }
    }
    visit(d, &mut constant, &mut symbols);
    (constant, symbols)
}
