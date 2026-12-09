//! M6 copy attribution seam for P801. Disabled until a consumer enables it.
use std::cell::RefCell;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyEvent {
    pub code: &'static str,
    pub operation: &'static str,
    pub reason: &'static str,
    pub bytes: usize,
}
thread_local! {
    static EVENTS: RefCell<Option<Vec<CopyEvent>>> = const { RefCell::new(None) };
    static NOTES: bool = std::env::var("PTL_COPY_NOTES").as_deref() == Ok("1");
}
/// Enable attribution on the calling thread, clearing earlier events.
pub fn enable_copy_events(enabled: bool) {
    EVENTS.with(|v| *v.borrow_mut() = enabled.then(Vec::new));
}
/// Drain events while leaving attribution enabled. Tensor workers do not copy storage.
pub fn take_copy_events() -> Vec<CopyEvent> {
    EVENTS.with(|v| v.borrow_mut().as_mut().map(std::mem::take).unwrap_or_default())
}
pub(crate) fn record(operation: &'static str, reason: &'static str, bytes: usize) {
    if bytes == 0 { return; }
    crate::profile::effect(if reason == "storage is shared" { "P801" }
        else if reason == "non-contiguous view" { "P805" } else { "copy" }, bytes);
    NOTES.with(|enabled| {
        if *enabled { eprintln!("P801: {operation}: {reason}; copied {bytes} bytes"); }
    });
    EVENTS.with(|events| {
        if let Some(events) = events.borrow_mut().as_mut() {
            events.push(CopyEvent { code: "P801", operation, reason, bytes });
        }
    });
}
