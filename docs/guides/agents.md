# Coding agents

ptl tools are opt-in. An agent client does not switch a project to ptl automatically: ask for ptl or
make it an explicit project instruction. Add `potato` to the agent's PATH, point its project guidance
at the language docs, and configure MCP only for agents that should receive ptl tools.

## Give the agent the language context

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

## Enable MCP when wanted

`potato mcp` is a stdio MCP server. It exposes spec, check, fix, format, run, test, outline/show/edit,
profile, and REPL tools. Start with `ptl_spec`, then inspect symbols, use guarded edits, check, and test.
MCP uses the same language and CLI behavior; it does not choose ptl for the agent. See the
[tool spec](../../spec/tools.md) for tool names and guarded-edit behavior.

Add this server to the client configuration only when you want the agent to call those tools:

**Claude Code** — project-level `.mcp.json`:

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

**Codex** — project-level `.codex/config.toml` or user-level `~/.codex/config.toml`:

```toml
[mcp_servers.potato]
command = "potato"
args = ["mcp"]
```

Codex also supports adding and listing MCP servers from its CLI; see the [Codex MCP guide](https://developers.openai.com/codex/mcp).

**OpenCode v2** — add a local stdio server in `opencode.json`:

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
