# PotatoLang (ptl) Yukon

For developers who choose ptl for their coding agents. Configure `potato mcp` explicitly;
no tool changes an agent's language automatically.

Product tagline: “The language your agent gets right the first time, and it runs 20x faster
than Python.” This is a release claim to verify against the public
[agent results](https://github.com/devnull37/PotatoLang/tree/main/bench/agents) and
[performance results](https://github.com/devnull37/PotatoLang/tree/main/bench/perf).
It is not a measured Yukon release result yet. The release gates and measurement rules are in
[the Yukon design](DESIGN-YUKON.md#7-benchmark-and-evaluation-plan).

Read [the core spec](spec.md), [builtin signatures](builtins.md), [ML](ml.md),
[diagnostic codes](errors.md), and [tools](tools.md). Start with `potato new my-project`,
then `potato check my-project/main.ptl --json` and `potato test my-project/main.ptl --json`.

Model documentation: [llms.txt](llms.txt), [llms-full.txt](llms-full.txt).
Offline copies: `potato docs --llms`, `potato docs --llms-full`, `potato docs --md PAGE`.
Grammar exports: `potato spec --gbnf` and `potato spec --lark`. Generated grammars describe
syntax; run `potato check` to validate indentation, names, types, shapes and f-string fields.

The [browser playground](playground.html) runs Python 3 in the sandbox and the classic language.
For Python in the sandbox, read `potato guide`. Spud, `draw potato`, and potato facts stay.

## Ten examples

Each example is self-contained and checked in CI. The complete program reads stdin;
the remaining examples illustrate a single construct.

{{EXAMPLES}}
