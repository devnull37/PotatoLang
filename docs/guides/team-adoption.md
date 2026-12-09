# Team adoption

Start with a bounded service or tool whose dependencies and target platform are known. ptl has a
project-local package manager and lockfile, formatter, test runner, JSON diagnostics, and LSP. Its C
FFI is limited to Linux x86-64 SysV; there is no package registry, SBOM, signing, or dependency audit.
See [evaluation status](evaluating-ptl.md)
before making a production-wide choice.

## Project, packages, and editions

`potato new <name>` creates `main.ptl`, a test, and starter `AGENTS.md`. Add a local or git package with
`potato add <path-or-git-url>[@rev]`; `potato install --locked` checks the pinned package-tree hashes.
Install does not run package build scripts. Imports resolve to a sibling ptl file first and then to
the lockfile. There is no registry or semver range resolver.

Set `edition = "2026"` in `potato.toml`, or use `# edition: 2026` at the top of a file. The stated
policy is that supported editions retain their meaning and breaking changes ship in a new edition;
`potato migrate --edition` is the migration hook. Yukon 2.0 is a breaking change from 1.0.
See [package/edition behavior](../../spec/tools.md#packages-and-editions) and the
[design notes](../DESIGN-YUKON.md).

## Tests, formatting, and CI

Put top-level `test` blocks next to the code or in a test file. Run `potato test [paths] --json` in CI;
it emits NDJSON test events. Check and format the changed source, then test and run the program:

```sh
potato fmt --check src/*.ptl tests/*.ptl
potato check src/*.ptl tests/*.ptl --json
potato test tests/*.ptl --json
potato run src/main.ptl
```

The exit code is nonzero for checker errors, runtime faults, or failed tests. Keep the exact command
and JSON output in CI artifacts so a failed check has its stable diagnostic code and source span.

## Editors and mixed Python codebases

The [VS Code extension manifest](../../editors/vscode/package.json) launches `potato lsp` for diagnostics, quick fixes,
hover, definition, symbols, formatting, and completion. Other editors can use the LSP stdio command
directly. MCP is a separate opt-in for coding agents; LSP does not enable agent tools.

ptl can call Python modules while a codebase migrates: `import py "numpy" as np` loads Python on first
use. Set `PTL_PYTHON_LIB` or `VIRTUAL_ENV` when the library is not on the normal search path. Primitive
containers cross by value, NumPy arrays become ptl tensors, and other objects remain Python handles.
Interop executes on the VM; Python cannot call back into ptl. A separate [C ABI](../DESIGN-YUKON.md)
exists with Linux x86-64 SysV and type limits, but does not provide a Python callback path. Python
interop is useful for reusing a Python library, but it is not a route to JIT every Python call.
Details and the boundary behavior are in [From Python](from-python.md#python-interop).
