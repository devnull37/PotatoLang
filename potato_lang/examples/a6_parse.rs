//! Test-only parser probe for scripts/docs.py: distinguish negative syntax fixtures.
fn main() {
    let Some(path) = std::env::args().nth(1) else {std::process::exit(2)};
    let Ok(source) = std::fs::read_to_string(&path) else {std::process::exit(2)};
    let (_, diags) = potatolang::yukon::parse_program(&source, &path);
    std::process::exit(if diags.iter().any(|d| d.is_error()) {1} else {0});
}
