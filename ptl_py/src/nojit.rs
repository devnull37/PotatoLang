//! Without the compiler: the interpreter runs everything.
pub type ProfCell = ();
impl crate::val::CodeRt { #[inline] pub fn note_result(&self, _: usize, _: &crate::val::Val) {} }
/// Code never gets hot.
pub fn warm() -> i32 { 0 }
