# Security policy

## Report a vulnerability

Please report security problems in private, through GitHub:
<https://github.com/devnull37/PotatoLang/security/advisories/new>

Do not put vulnerability details, exploit code or sensitive data in a public issue.

A useful report has the version (`potato --version`), the host (Rust, C, Python, Node, CLI, MCP or wasm), the policy in use, and the smallest program that shows the problem.

## Scope

Reports are most useful for the sandbox: a program that reads or writes host files, reaches the network, runs host code, passes a fuel, memory, time or output limit, crashes the host process, or sees data from another run.

## Supported versions

Fixes go to the latest version on `main`.
