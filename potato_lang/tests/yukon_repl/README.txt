A5 REPL acceptance tests

Implementation: src/interp/yukon_repl.rs (child of the R3 evaluator).
CLI: potato repl --json [--keep NAME]
Public embedding API: interp::yukon::repl::Session

Requests use {"id": ID, "eval": SOURCE}, or {"id": ID, "cmd": COMMAND}.
Commands: bindings, export, reset, load (with a "file" path).
Replies preserve integer/string/null IDs. Unknown fields are ignored.
Each input line gets exactly one reply, including malformed requests.
Successful eval replies contain value, stdout, changed. Failed eval replies
contain error (the shared diagnostic representation).

The default eval deadline is 10 seconds. Values have at most 200 Unicode
scalars; tensors show shape, dtype, and the two opposite corners. Output is
captured and capped at 64 KiB. Language input reads EOF; protocol stdin is
reserved for requests. File writes are staged until successful evaluation.

Bindings, closures, imported module state, RNG, and export history commit only
on success. An explicit exit() rejects the evaluation without committing it.
Export includes successful code in execution order, with generated result
bindings for expression inputs so the exported script passes Yukon checking.
Names of those generated bindings start with __repl_value_.

Kept sessions store successful inputs as JSON lines under
.potato/repl/NAME.ptlsession, replay them on startup, and persist reset. Names
use ASCII letters/digits, '-' and '_'. Loaded source is copied into the session
history, so later deletion/editing of the loaded file does not alter replay.
Sibling import lookup follows the session's working directory.

Run:
  cargo test --release --test yukon_repl

Goldens exercise transport, functions, list mutation, expressions, tensor
previews, bindings, export, reset, stdout capture, and runtime-error rollback.
Other tests cover export execution under R3, exact RNG continuation, nested
COW rollback, closures with hoisted-ID changes, imports initialized once,
malformed requests, timeout, output cap, staged file writes, and keep/replay.

Remaining tier work: move session execution to the VM after P1. The current
P1 API does not yet expose incremental execution/global-state injection.
The R3 deadline is cooperative between expressions/statements; a long native
kernel or blocking filesystem operation cannot be interrupted mid-call.
