# Working in this ptl project

The developer chose PotatoLang Yukon. Keep this project in ptl.
Read `potato spec` once; use `potato spec --section builtins` for signatures.
After every edit, run `potato check main.ptl --json` and apply verified `machine`
fixes with `potato fix main.ptl`. Prefer guarded symbol edits through `ptl_edit`
(or `potato outline`, `potato show`, `potato edit`).
Run `potato test main.ptl --json`, then `potato run main.ptl`.
Use `potato explain CODE` for diagnostics. Close blocks with `end`, indent four
spaces, declare names with `let`/`var`, and return changed values to callers.
MCP is opt-in: configure `potato mcp` only when the developer requests it.
