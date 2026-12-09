# A4: opt-in Yukon MCP server

The developer chooses ptl and configures this server explicitly. Installing or
running PotatoLang does not configure an agent or change its chosen language.
`potato mcp` speaks newline-delimited JSON-RPC 2.0 on stdio, pinned to MCP
2025-06-18. stdout contains protocol messages only; EOF closes the server.

Run the server in the project's working directory. It advertises the thirteen
tools in DESIGN-YUKON §3.7, self-contained input/output schemas, resources,
resource templates, and the prescribed outline/show → edit → check → test →
profile instructions. Results contain the CLI JSON as `structuredContent` and
as text. Check errors, failed tests and runtime faults remain normal result
envelopes; invalid tool arguments and rejected guarded edits set `isError` and
carry A600–A606 diagnostics. Unknown tools/methods and malformed JSON use
JSON-RPC errors. Notifications receive no reply.

Claude Code can use a developer-supplied MCP configuration:

```json
{"mcpServers":{"potato":{"command":"/absolute/path/to/potato","args":["mcp"]}}}
```

Codex can use an explicit configuration entry:

```toml
[mcp_servers.potato]
command = "/absolute/path/to/potato"
args = ["mcp"]
cwd = "/absolute/path/to/project"
```

See the [official OpenAI MCP documentation](https://learn.chatgpt.com/docs/extend/mcp?surface=cli)
for Codex configuration and the [MCP stdio specification](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports)
for transport framing. These examples do not install configuration.

Resources are compiled into the binary, including the core and five spec
sections, diagnostic registry, individual explanations and ten runnable example
pages. Arbitrary filesystem paths are not resource names. File-oriented tools
use project-relative paths and can process directories; omitted paths discover
`.ptl` files while excluding hidden and target directories.

REPL sessions are in memory, isolated by session name, and use A5's transactional
API with its ten-second evaluation deadline. `load` takes `cmd="load"` plus
`file`. There are at most 32 live session names; reuse/reset an existing name.
`ptl_run` defaults to a ten-second deadline, empty stdin, seed zero and the
CLI's default tier, retaining R4's memory/output limits. Inline code files are
removed after the call; sibling imports use project modules, and fault spans
are reported as `code.ptl` (or the imported module name). The adapter bounds CLI responses at
8 MiB and ordinary CLI operations at 15 seconds; requests are capped at 1 MiB.

P10 has not implemented `potato profile`, so `ptl_profile` currently returns
A600 with the availability reason. The adapter forwards every requested tier to
the CLI; `jit` returns A606 when a VM-only build or a pre-P5 CLI rejects it.
Profiler measurements become available when P10 lands.

Acceptance commands (one heavy cargo invocation at a time on the shared VPS):

```sh
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/a4/target
export TMPDIR=/root/.cache/ptl-targets/a4/scratch
nice -n 10 cargo test --release --manifest-path potato_lang/Cargo.toml -j 2 --test yukon_mcp -- --test-threads=2
python3 scripts/mcp.py --potato "$CARGO_TARGET_DIR/release/potato" --scratch "$TMPDIR"
python3 scripts/mcp-clients.py --potato "$CARGO_TARGET_DIR/release/potato" --scratch "$TMPDIR" --client both
```

The deterministic conformance script initializes, lists schemas, calls all
thirteen tools, reads every resource/template, checks error recovery and stale
hash/parse rejection, verifies REPL isolation/rollback and execution limits, and
solves three tool-only smoke workflows. If Python `jsonschema` is installed it
also validates every tool result; the transport script itself uses the stdlib.
The client acceptance script requires authenticated installed Claude Code and
Codex clients. It uses temporary per-run configuration, audits tool-only use,
preserves the test blocks and independently verifies all three resulting tasks
through MCP. Its logs stay in the requested scratch directory.

`python3 scripts/mcp-schemas.py --check` detects schema drift. Regenerate with
`python3 scripts/mcp-schemas.py` after a CLI envelope changes. A4 adds no Cargo
dependencies and changes no runtime or compiler semantics.
