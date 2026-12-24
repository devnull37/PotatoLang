# Security policy

## Report a vulnerability

Please report security problems in private, through GitHub:
<https://github.com/devnull37/PotatoLang/security/advisories/new>

Do not put vulnerability details, exploit code or sensitive data in a public issue.

A useful report has the version (`potato --version`), the host (Rust, C, Python, Node, CLI, MCP or wasm), the policy in use, and the smallest program that shows the problem.

## Scope

Reports are most useful for the sandbox: a program that reads or writes host files, reaches the network, runs host code, passes a fuel, memory, time or output limit, crashes the host process, or sees data from another run.

A program that makes the machine code compiler produce a wrong result, a different fuel count or a crash is in scope too. `--no-jit` (`with_jit(false)` in Rust) turns that compiler off and is the workaround until a fix is out.

## Supported versions

Fixes go to the latest version on `main`.
