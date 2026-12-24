# Coding agents

There are two ways to use PotatoLang with agents:

- **Code Mode and the sandbox.** The agent keeps writing Python 3. `potato code-mode` (an MCP server)
  or `potato sandbox` (a CLI) runs that code in a deny-by-default sandbox with hard budgets and returns
  a JSON receipt. No language switch is needed. See [Sandbox and Code Mode](sandbox.md).
- **Writing ptl.** The agent writes PotatoLang (`.ptl`) and uses the check, fix and test loop below.

The [agent skill](../../skills/ptl/SKILL.md) teaches an agent both the sandbox and `potato verify`.
`potato guide` prints it, and `potato guide --install SKILLS_DIR` writes it to the skills folder of your agent.

## Code Mode in one minute

```sh
potato sandbox -e 'import json
json.dumps({"total": sum([1, 2, 3])})' --receipt     # run one program, print its receipt
potato check agent.py --json                         # check Python without running it
potato effects agent.py --allow none                 # what each function can touch, without a run
potato verify agent.py --json                        # property tests, proofs, contracts and models of the file
potato code-mode --tools-manifest examples/code_mode_tools.json   # MCP server: run_code, check_code, sandbox_info
```

`potato code-mode` gives the agent three small tools (the whole catalog is under 2 KB). The agent writes
one short program per task, does loops and filtering inside the sandbox, calls the host operations you
list in the manifest as `tools.NAME(...)`, and gets back only the result. Files, network, environment
and subprocesses are denied (`R222`); fuel, memory, time and output budgets stop runaway code
(`R223` to `R226`), and `try`/`except` cannot catch those faults. In the
[security matrix](../../bench/sandbox/measurements.txt), 29 of 29 escape and exhaustion attacks are
blocked, including `with open()` on host paths, writes to a read-only virtual file, memory,
combinatorial and exponential DAG bombs, JIT post-loop bounds checks, and a URL that tries to slip past the host allow-list. A repeated
script skips parsing and checking through the server's compiled-program cache; one compiled
program runs in a median of 0.66 us in process (0.48 us for the value only on a reusable
`SandboxRunner`), and 100 small scripts finish in 3.41 ms on two threads against 1038.3 ms for
two CPython worker processes ([measurements](../../bench/sandbox/measurements.txt)).

Pass a `session_id` to `run_code` and the call runs in a stateful session: variables, functions,
classes, imports and virtual files stay for the next call, and a call that fails changes nothing.
`session_manage` takes copy-on-write snapshots and forks, so an agent can try several plans from
one checkpoint and keep the one that works. On a workspace that holds a 100,000-element list, a
10,000-entry dict and a 256x256 tensor, a snapshot and a fork take 0.04 us each in Rust
(about 2 us each from Python) ([measurements](../../bench/sandbox/measurements.txt)). Agent code
is plain Python 3.13: classes, generators, `async`, exceptions and more than 110 standard library
modules work ([what differs from CPython](sandbox.md#python-support)). To try the sandbox without installing anything, open the **Python Sandbox** mode of the
[playground](https://devnull37.github.io/PotatoLang/playground.html).

If your agent harness is itself a program, embed the sandbox instead of starting a server: Python
(`from potatolang_sandbox import Sandbox`), Node.js (`import { Sandbox } from "@potatolang/sandbox"`)
and C (`ptl_sandbox.h`). The [sandbox quickstart](sandbox.md#quickstart) has a working snippet for
each. The client configuration is the same as for `potato mcp` below, with `"args": ["code-mode"]`
(plus `"--tools-manifest", "tools.json"` when you expose host tools); [the sandbox guide](sandbox.md)
has the full blocks for Claude Code, Codex and OpenCode.

## Writing ptl

ptl tools are opt-in. An agent client does not switch a project to ptl automatically: ask for ptl or
make it an explicit project instruction. Add `potato` to the agent's PATH, point its project guidance
at the language docs, and configure MCP only for agents that should receive ptl tools.

### Give the agent the language context

The repository [`llms.txt`](../../llms.txt) is the short model guide. `potato docs --llms` emits the
offline model bundle; `potato docs --llms-full` includes the larger reference. `potato new` creates
`AGENTS.md` with a project starter and test loop. Do not edit generated `llms*.txt` files by hand.

At minimum, tell the agent to read the Yukon spec, preserve value semantics, and run the check/fix/test
loop after editing. The recommended loop is:

```sh
potato check src/main.ptl --json
potato fix src/main.ptl
potato check src/main.ptl --json
potato test tests --json
potato run src/main.ptl
```

The JSON check result carries stable codes, source spans, hints, and verified fixes. `potato fix` applies
only machine fixes by default. Tests emit NDJSON events with a summary and rerun command. Use
`potato profile` after correctness passes to find measured hot spots.

### Enable MCP when wanted

`potato mcp` is a stdio MCP server. It exposes spec, check, fix, format, run, test, outline/show/edit,
profile, and REPL tools. Start with `ptl_spec`, then inspect symbols, use guarded edits, check, and test.
MCP uses the same language and CLI behavior; it does not choose ptl for the agent. See the
[tool spec](../../spec/tools.md) for tool names and guarded-edit behavior.

Add this server to the client configuration only when you want the agent to call those tools:

**Claude Code**, project-level `.mcp.json`:

```json
{
  "mcpServers": {
    "potato": {
      "type": "stdio",
      "command": "potato",
      "args": ["mcp"]
    }
  }
}
```

Project-scoped servers may require workspace trust and approval. See the [Claude Code MCP guide](https://code.claude.com/docs/en/mcp).

**Codex**, project-level `.codex/config.toml` or user-level `~/.codex/config.toml`:

```toml
[mcp_servers.potato]
command = "potato"
args = ["mcp"]
```

Codex also supports adding and listing MCP servers from its CLI; see the [Codex MCP guide](https://developers.openai.com/codex/mcp).

**OpenCode v2**: add a local stdio server in `opencode.json`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "potato": {
        "type": "local",
        "command": ["potato", "mcp"]
      }
    }
  }
}
```

See [OpenCode MCP configuration](https://opencode.ai/v2/docs/mcp-servers) for the current schema.

## Editors

The VS Code extension described in its [package manifest](../../editors/vscode/package.json) starts `potato lsp` and provides
diagnostics, quick fixes, hover, definition, outline, formatting, and completion. Put `potato` on
`PATH` or set `potatolang.server.path`. The extension's syntax grammar works without its optional
language-server dependency. Its [README](../../editors/vscode/README.md) has local install/package
steps; use the Yukon spec for syntax because that README's syntax examples are stale.

Other LSP clients can launch `potato lsp` over stdio. The server shares the CLI checker and formatter;
it does not require MCP.
