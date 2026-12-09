//! P10 optional native-runtime cost seam. Embedders own source attribution.
use std::{cell::Cell, time::Instant};
pub type Hook = fn(&'static str, usize, u64);
thread_local! { static HOOK: Cell<Option<Hook>> = const { Cell::new(None) }; }
pub struct Session(Option<Hook>);
pub fn install(hook: Hook) -> Session { Session(HOOK.with(|h|h.replace(Some(hook)))) }
impl Drop for Session { fn drop(&mut self) { HOOK.with(|h|h.set(self.0)); } }
pub(crate) struct Cost(Option<(Hook, Instant, &'static str, usize)>);
pub(crate) fn cost(kind: &'static str, bytes: usize) -> Cost {
    Cost(HOOK.with(|h| h.get().map(|hook|(hook,Instant::now(),kind,bytes))))
}
impl Drop for Cost { fn drop(&mut self) { if let Some((hook,start,kind,bytes))=self.0 {hook(kind,bytes,start.elapsed().as_nanos() as u64);} } }
pub(crate) extern "C" fn bounds() { HOOK.with(|h|if let Some(hook)=h.get(){hook("P804.native",0,0);}); }
