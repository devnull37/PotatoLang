# PotatoLang (ptl) Yukon: tools

> Run `potato check --json` after every edit, apply `machine` fixes with `potato fix`, then test, then run.

## CLI

| Command | Does |
|---|---|
| `potato spec [--section core\|builtins\|ml\|errors\|tools] [--json] [--gbnf\|--lark] [--check]` | this page set; `--check` runs every code block |
| `potato check [paths] [--json] [--format concise\|detailed] [--types] [--shapes] [--max-diagnostics N]` | parse, names, types, shapes |
| `potato type-at FILE:L:C [--json]` | expected type at a point and the names in scope |
| `potato fmt [paths] [--check]` | canonical form (idempotent) |
| `potato fix [paths] [--only CODE...] [--level machine\|maybe] [--dry-run] [--json]` | apply fixes, re-check, up to 5 passes |
| `potato explain CODE [--json]` | why, wrong, right, fix kinds |
| `potato outline FILE` / `potato show SYMBOL` | symbols with spans and hashes / one symbol's source |
| `potato edit --json < request` | guarded edit by symbol |
| `potato run FILE [--json] [--stream] [--timeout S] [--seed N] [--input TEXT] [--tier vm\|jit\|interp] [--allow-nonfinite]` | run |
| `potato test [paths] [--filter TEXT] [--json] [--fail-fast]` | NDJSON test events |
| `potato repl [--keep NAME] [--json]` | JSON-lines REPL |
| `potato profile FILE [--json] [--top N]` | hot spots with P8xx notes |
| `potato bake FILE --to exe\|asm [-o OUT]` | native binary |
| `potato migrate OLD.ptl [-o NEW.ptl]` | old ptl to Yukon |
| `potato new NAME` | project with `main.ptl`, a test and `AGENTS.md` |
| `potato mcp` | MCP server on stdio |
| `potato lsp` | language server (LSP) on stdio: diagnostics + fixes, hover, definition, outline, format, completion |

Exit codes: 0 ok (warnings allowed), 1 error, fault or failed test, 2 usage, 3 edit rejected,
4 time/memory/output limit, 70 internal bug, `exit(n)` gives n.

## Diagnostics

Default: one line per problem. `--json`: one `ptl.check/2` document. `--pretty`: the human view.

```text
src/main.ptl:12:5-10 E107 `total` is a let, it cannot change; fix(machine) 11:5-8 => var
```

```json
{"code":"E107","sev":"error","at":"src/main.ptl:12:5-10","sym":"fn tally",
 "msg":"`total` is a let, it cannot change","hint":"make it a var",
 "expected":"a var binding","found":"let total","src":"    total += x",
 "fixes":[{"id":"E107.use-var","app":"machine","title":"change `let total` to `var total`",
           "edits":[{"at":"src/main.ptl:11:5-8","new":"var"}]}]}
```

- `at` is `PATH:L:C-L2:C2` or `PATH:L:C-C2` (1-based, end exclusive, columns count Unicode
  characters); `L:C-C` is an insertion point.
- `app`: `machine` (safe; `potato fix` applies it), `maybe` (meaning can change; check it),
  `placeholder` (has `⟨…⟩` holes; never applied). The edits of one fix go together.
- Envelopes: `ptl.check/2` `{ok, counts, diags, truncated}` · `ptl.run/2` `{ok, exit, stdout, error}` ·
  `ptl.test/2` NDJSON (`start`, `pass`, `fail` with `left`/`right`, `summary` with a `rerun` command) ·
  `ptl.fix/2` `{applied, skipped, remaining, diff}`. Ignore unknown fields.

## Guarded edits

```json
{"schema":"ptl.edit/2","file":"src/main.ptl","require":"parse",
 "edits":[{"replace_symbol":"fn area","if_hash":"b3f1c2","with":"fn area(w: float, h: float) -> float\n    return w * h\nend"},
          {"old_text":"print(\"big\")","new_text":"print(\"large\")","in":"fn report"}]}
```

Selectors: `fn NAME`, `test "NAME"`, `type NAME`, top-level `let NAME`/`var NAME`. Ops: `replace_symbol`,
`insert_after`, `delete_symbol`, `old_text`/`new_text` (must match once; `"all": true` for every
match). The request is atomic; a result that does not parse is rejected (A603) and nothing is
written. `"require":"check"` also rejects new errors (A604). The reply has the new hashes and diagnostics.

## MCP (`potato mcp`)

Tools: `ptl_spec ptl_explain ptl_check ptl_scope ptl_outline ptl_show ptl_edit ptl_fix ptl_fmt ptl_run
ptl_test ptl_repl ptl_profile`. Each returns the CLI JSON as `structuredContent`. Resources:
`ptl://spec`, `ptl://spec/{section}`, `ptl://codes`, `ptl://explain/{code}`. Order of work:
read `ptl_spec` once, then outline/show → edit → check → test → profile.

## REPL (`potato repl --json`)

One JSON line in, one out: `{"id":1,"eval":"let w = 3"}` → `{"id":1,"ok":true,"value":null,"stdout":"","changed":["w"]}`.
A failed eval returns a diagnostic and keeps the state. Commands: `bindings`, `load`, `export`, `reset`.

## Packages and editions

- `potato add <git-url|path>[@rev]` records a dependency in `potato.toml`; `potato install` fetches it into `potato.lock` (sha256-pinned, no build scripts). `import x` resolves through the lock.
- `edition = "2026"` in `potato.toml` or `# edition: 2026` atop a file. Code of a supported edition keeps building; `potato migrate --edition` moves it forward.


## C ABI interop

Declare `extern "m" fn c_sqrt(x: float) -> float = "sqrt"`, closed on the next line by `end`.
All engines call C. ABI types: `int`/`i64`, `float`/`f64`, `bool`, `str`, `ptr`,
`i8 i16 i32 u8 u16 u32 u64 usize`; `None` is void return. Narrow integer ranges are checked.
A bare library name loads `libNAME.so` and links `-lNAME`; `"c"` and `"m"` select libc/libm.
Explicit library paths work too. C++ needs unmangled `extern "C"` wrappers.

Write `export fn ptl_add(a: int, b: int) -> int ... end` and
`potato bake source.ptl --to lib -o libyukon.a` to generate a static archive and `libyukon.h`.
Link with the system/library flags listed in the header. Exported functions must compile
natively; library loading does not run top-level statements. Export faults abort the caller.

Input `str` is borrowed NUL-terminated UTF-8 until return (no retained pointers or interior NUL).
Returned C `str` is copied immediately and never freed by ptl; declare nullable/owned returns
as `ptr` and use `ffi_string(ptr)` (NULL becomes None) and the library's release function.
Exported `str` results are owned copies released by C with `ptl_ffi_string_free`.
`ffi_buffer(size)` allocates zeroed bytes; `ffi_write(ptr, offset, bytes)`, `ffi_read(ptr, size)`
and `ffi_free(ptr)` check live ptl-owned allocations. C may mutate a buffer until it is freed.
Linux x86-64 SysV initially; up to 32 arguments; no callbacks, varargs, aggregates by value,
f32 or shared-library exports. P910–P913 explain declaration, loading, value and export errors.
See `examples/ffi/` for complete examples.
