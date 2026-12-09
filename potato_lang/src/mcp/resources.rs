use crate::{docs, error::{registry, render::{json_list, Obj}}};
const SECTIONS: &[&str] = &["core", "builtins", "ml", "errors", "tools"];
const EXAMPLES: &[&str] = &["core_01", "core_02", "core_03", "core_04", "core_05", "core_07", "core_08", "core_09", "core_10", "core_11"];
fn resource(uri: &str, name: &str, mime: &str) -> String {
    Obj::new().str("uri", uri).str("name", name).str("mimeType", mime).finish()
}
pub(super) fn list() -> String {
    let mut items = vec![resource("ptl://spec", "Yukon core spec", "text/markdown"), resource("ptl://codes", "Diagnostic registry", "text/markdown")];
    items.extend(SECTIONS.iter().map(|s| resource(&format!("ptl://spec/{s}"), s, "text/markdown")));
    items.extend(EXAMPLES.iter().map(|s| resource(&format!("ptl://examples/{s}"), s, "text/markdown")));
    Obj::new().raw("resources", &json_list(items)).finish()
}
pub(super) fn templates() -> String {
    let items = [("ptl://spec/{section}", "Spec section", "text/markdown"), ("ptl://explain/{code}", "Explain diagnostic", "application/json"), ("ptl://examples/{name}", "Example", "text/markdown")];
    Obj::new().raw("resourceTemplates", &json_list(items.iter().map(|(uri,name,mime)| Obj::new().str("uriTemplate", uri).str("name", name).str("mimeType", mime).finish()))).finish()
}
pub(super) fn read(uri: &str) -> Option<String> {
    let (mime, text) = if uri == "ptl://spec" {("text/markdown", docs::section("core")?.to_string())}
    else if uri == "ptl://codes" {("text/markdown", registry::codes_markdown())}
    else if let Some(section) = uri.strip_prefix("ptl://spec/") {("text/markdown", docs::section(section)?.to_string())}
    else if let Some(code) = uri.strip_prefix("ptl://explain/") {("application/json", registry::lookup(code)?.to_json())}
    else if let Some(name) = uri.strip_prefix("ptl://examples/").filter(|s| EXAMPLES.contains(s)) {("text/markdown", docs::page(&format!("examples/{name}"))?.to_string())}
    else {return None;};
    Some(Obj::new().raw("contents", &format!("[{}]", Obj::new().str("uri", uri).str("mimeType", mime).str("text", &text).finish())).finish())
}
