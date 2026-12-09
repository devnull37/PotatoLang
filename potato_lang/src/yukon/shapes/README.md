# F9: symbolic shapes

The typed checker runs shape analysis after F8 inference. It preserves ordinary
F8 types and adds tensor dtype/rank/dimension information to HIR bindings and
expressions. `check --shapes` uses the existing deterministic `ptl.types/2` dump.

The dimension solver supports fixed sizes, independent unknowns, per-call symbolic
equalities, leading ellipses, and products. Record dimension binders belong to each
record value; fields of that value share their dimensions. The checker implements
the strict Yukon elementwise broadcast rule, vector/batched matmul, constructors,
reductions, indexing and slices, shape transformations, and literal `rearrange`
patterns. Named axes are rewritten to integer expressions in the checked HIR,
retaining the original source positions.

Static failures emit X400–X405 and X407–X409 with both shapes in the message and
the diagnostic shape fields. Repairs are `maybe` because choosing a layout,
reduction, cast, or explicit broadcast can change program intent. F8's existing
fix verification runs on these edits. X406 remains the M5 runtime nonfinite
diagnostic; shape analysis does not duplicate finite-value checks.

`hir.shapes.entry_guards` contains `ShapeGuard` descriptors. Each descriptor names
a function scope, parameter binding, record/tuple path, expected tensor contract,
and the function declaration position. All descriptors belong to function entry;
none belong to a loop or tensor operation. Lowerers must execute the descriptors
once per invocation. `validate_entry(hir, scope, arguments)` provides the shared
evaluator with fresh dimension bindings per invocation and X400/X403/X408 faults.
It does not require runtime tensors to retain symbolic axis names. Wiring that
evaluator into a lowerer's call entry is a downstream consumer responsibility.

`potato_lang/tests/yukon_shapes.rs` checks all four actual E3 mutants and their
fixed files, requires both shapes and applicable edits, and verifies that each
offered mutation repair removes its diagnostic. It also checks the literal MLP
example from DESIGN-YUKON.md: the program checks cleanly and every guard points
to a top-level function declaration, giving zero guards in its training loop.
Additional coverage checks named-axis lowering, products, strict broadcasting,
matmul, record scopes, inferred parameters, dtype fixes, views, shape operations,
and entry-guard evaluation.

Final verification on 2026-10-09: the default-feature release binaries passed all
20 F9 tests, all 12 F8 tests, and all 6 A1 tests, including the complete published
fix audit. A1 updated X400–X405 and X407–X409 to declare `maybe` repairs and
regenerated its documentation. The full `cargo test --release --offline` attempt
compiled the main crate but stopped on a concurrent P4 test/source snapshot
mismatch involving `EntryStub.shape_guards`; the current P4 source now includes
that field, and the complete suite needs a rerun after those changes stabilize.
