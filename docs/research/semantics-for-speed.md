# ptl2 Yukon: semantics that make a language fast

Scope: which **language rules** make fast code possible for the design in `DESIGN-2.0.md`, independent of which compiler emits the code. A rule counts when it gives every correct compiler a fact it can use: a value fits in a register, two names do not alias, a check is redundant on the continuing path, an allocation dies at a known point. A compiler still has to use the fact. Numbers below are from named workloads. They are evidence that the fact matters, not a speed promise for PotatoLang.

This note assumes the execution plan in `docs/research/speed-and-ml.md` (register VM for untyped code, Cranelift for typed code, tensors as descriptors over contiguous buffers). It does not restate that plan. It fixes the semantic permissions that plan needs.

PotatoLang 1.0, as implemented, is the baseline those permissions would change:

- `int` is `i64`. Overflow is an error (`checked_add` / `checked_sub` / `checked_mul` in `interp.rs`).
- `float` is `f64`. Division by zero is an error. A scalar result that is not finite is an error (`check_float`).
- `text` is a Rust `String`. `len` and indexing count Unicode scalars and walk the string (`chars().count`, `chars().nth`), so both are linear.
- Lists are shared and mutable (`RefCell` in the baked runtime). Assignment shares the list. `+` copies.

Agent-friendliness below means: one sentence in a spec that must stay under about 2,500 tokens, a failure the JSON diagnostic can point at, and a default that matches code models already emit (Python-shaped indexing, loops, and data). It is design judgment from those constraints, not a measured pass rate.

## 1. Value semantics, with copy-on-write for the big values

**Rule.** A name holds a value. Assignment copies the value. Mutating one name does not change any other name. There is no object identity.

Small values (`int`, `float`, `bool`, records of small values) are stored inline. The copy is a register or a `memcpy` of a few words. `text`, `list`, `map`, and the buffer inside a tensor are values too, but the copy shares immutable storage until a `var` write. The write copies then, and only if the storage is shared. Swift's `Array`, `String`, and `Dictionary` are this design: value semantics, out-of-line buffer, copy-on-write.

**Speed.** Inline storage removes a heap allocation and a pointer chase for the small types that numeric code actually passes around. Apple's 2024 performance session states the trade directly: inline storage is the right default for small values, and the cost of copying a large struct is both the bytes and the retains of any heap fields inside it; copy-on-write is how Swift gets value semantics without that copy ([WWDC24 session 10217](https://developer.apple.com/videos/play/wwdc2024/10217/)).

The optimizer consequence is aliasing. After `b = a`, `a` and `b` do not share mutable storage, so a write through `b` cannot invalidate a value loaded from `a`. Fortran has had the same fact for dummy arguments for decades; it is the historical reason numeric Fortran beat C, and the reason C99 added `restrict` (Robison, "Restricted Pointers are Coming", *C/C++ Users Journal*, July 1999). Value semantics grant that fact for ordinary local names, with no annotation.

Reference semantics, which 1.0 lists have, make the opposite fact the default: any two names of the same type may alias, so a store is a barrier to moving loads, and a loop that updates a field must reload it. Shared mutation also forces atomic reference-count traffic or a GC write barrier on the hot path.

**Agents.** The spec sentence is: "Assignment copies. Changing a `var` changes that name only." Models trained on Python will get `b = a; b[0] = 1` wrong once. The test fails, the diagnostic points at the write, and the repair is local. That is a better failure than native code that disagrees with the VM because two names aliased. Shared mutable graphs are rare in the planned tasks (text, data, algorithms, small ML). An explicit cell can be added later if a task needs identity. It should not be the default, and 2.0 should not keep 1.0's shared lists.

## 2. Immutability is a property of the binding

**Rule.** `let` cannot be assigned. `var` can. Immutability is not a persistent data structure. A unique `var` of a `list[int]` updates the elements in place. Rebinding is a new value in the same slot.

**Speed.** The fast reading of "immutable by default" is the one Rust uses: most names are not written, so the compiler may reuse a loaded value, and the names that are written are marked. A `mut` binding of an owned value is still in-place; the move into a mutable binding is free ([Rust users forum, Nov 2024](https://users.rust-lang.org/t/default-immutability-for-parameters-may-lead-to-api-inefficiency/121345)). The Rustonomicon's account of aliasing is the performance content: a compiler only has to reload across a write, and a write is rare when mutation is opt-in ([Aliasing](https://doc.rust-lang.org/nomicon/aliasing.html)).

The slow reading is Clojure-style persistent vectors. A 32-way trie makes a one-element update copy a path of a few nodes instead of the whole array, which is a win over naive copying at a million elements ([structural sharing](https://doogal.dev/how-structural-sharing-makes-immutability-fast)). It is a loss against a unique unboxed array, whose update is one store. Numeric loops and `count += 1` want the store. Persistent structures also chase pointers, which blocks the vectorizer.

**Agents.** `let` and `var` are already the draft, and they are two words. A formatter can turn `let` into `var` when a patch assigns. Models will write mutation because Python does. Giving them an in-place `var` means the idiomatic loop does not allocate. Forcing a persistent update for every assignment would make the fast form the one the model does not emit.

## 3. Overflow is an error in every build

**Rule.** `int` is `i64`. Overflow of `+`, `-`, `*`, and integer division is a defined error, in the VM and in native code, in tests and in `potato run`. The continuing path may treat the arithmetic as not wrapping. The message is built only after the check fails. There is no silent wrap mode. Python-style unbounded integers are not `int`.

**Speed.** The check itself is cheap when it is a flag and a not-taken branch, and expensive when it is lowered in a way that blocks the rest of the optimizer or when the cold path is inlined.

- Zhang, Ling, Kasad, Sweeney, Gupta, Garfinkel, and Taram, "An Integer Overflow Endgame", USENIX Security 2026: UBSan integer checks on SPEC CPU 2017 integer benchmarks cost a geomean of 14.9% on x86, worst case 2.04×. On their Rust workloads the geomean is 3.5%, worst 10.7%. They show that a large share of that cost is LLVM-IR interference (overflow intrinsics blocking other passes), and that delaying the check drops the Rust geomean to about zero and the worst case to 1.3% ([paper](https://www.usenix.org/system/files/usenixsecurity26-zhang-zheng.pdf)).
- Dan Luu's estimate from instruction mix is a few percent on integer-heavy code, in line with John Regehr's roughly 5% estimate. On bzip2, checks that print a diagnostic cost 28% (compress) and 9% (decompress); the same checks with the diagnostic path not taken cost about 1% and 0% ([Integer overflow checking cost](https://danluu.com/integer-overflow)).
- Yuchen Zhang, Yunhang Zhang, Portokalidis, and Xu, ASE 2022: on a hand-ported algorithm suite, Rust with all checks was 1.96× C; turning overflow checks off moved that to 1.77×. Bounds checks were the larger piece (below). These are check-heavy micros ([paper](https://dl.acm.org/doi/10.1145/3551349.3559494)).

Wrapping has a second cost. If `i + 1` may wrap, the induction variable is not monotone, and the compiler loses `nsw` / `nuw`. LLVM bug 30428 is a Rust bounds check that dies once the increment is marked `nuw` and does not die without it. Rust RFC 560 records the same tension and resolves it by dropping checks in optimized builds, so debug and release disagree ([RFC 560](https://rust-lang.github.io/rfcs/0560-integer-overflow.html)). Zig does the same split: `+` panics in Debug and ReleaseSafe, and the check is removed in ReleaseFast, where overflow is undefined ([language discussion](https://www.theengineeringprojects.com/forum/discussion/zig-panics-with-integer-overflow-on-a-u8-counter-how-do-i-get-wrapping-or-saturating-arithmetic)). ptl2 should keep the check and lower it the way the USENIX paper describes: the optimizer sees ordinary arithmetic on the continuing path, and the trap is attached late. Unbounded integers make every add a possible allocation, which cannot hit the "close to C on numeric loops" target.

**Agents.** A wrap is a wrong answer with no span. An error is `{code, span, message, hint, fix}`, which is the repair loop section 5 of the design already specifies. Test and run must agree, or the agent benchmark flakes between `potato test` and a timed run. The spec line is: "Integers are 64-bit. Overflow is an error." A wrapping operator can wait until a task needs a hash; it should be a different spelling, and it should not be in the first page.

## 4. Bounds checks that the rules make removable

**Rule.** Every index is checked. A failed check is an error that names the index and the length. It is not undefined behavior. The checks the compiler may delete follow from other rules:

- `for item in xs` does not index.
- `for i in 0..n` is half-open, `i` starts in range, and the step is `+ 1`.
- Because overflow is an error, that `+ 1` does not wrap on the continuing path, so `i` stays monotone.
- The length of a list that is not assigned in the loop is invariant. A `var` list that is both indexed and mutated in the loop keeps its checks.

The cold path must not take the failing index as an argument of a call inside the loop. That argument ties the check to the iteration and blocks hoisting. Rust still hits this: a 2026 note on rust-internals shows a loop bounds check that LLVM can hoist when the failure is a trap, and cannot hoist when the panic call receives the index ([Bounds checking optimizations](https://internals.rust-lang.org/t/bounds-checking-optimizations/24021)).

**Speed.** When the check stays in the inner loop it is visible. When the compiler deletes or hoists it, it disappears.

- ASE 2022 (citation above): out-of-bounds checks were about 52.7% of the Rust-over-C gap on the algorithm micros. Disabling them moved 1.96× to 1.27×. Disabling the remaining division checks reached 1.23×. This is the worst shape: integer kernels written as indexed loops, compared with C that does not check.
- On real programs the tax is smaller. A 2025 survey of Rust indexing found typical gains from removing checks of 1–3% in numeric code, and 15% on a Fibonacci-by-index microbenchmark (about 3% for the same micro on ARM) ([shnatsel](https://shnatsel.medium.com/how-to-avoid-bounds-checks-in-rust-without-unsafe-f65e618b4c1e)). Dropbox's Brotli port gained from 224 MB/s to 249 MB/s (about 11%) when bounds checks were removed, and was still short of the C code ([reported from their write-up](https://news.ycombinator.com/item?id=39022488)).
- Würthinger, Wimmer, and Mössenböck, "Array bounds check elimination in the context of deoptimization", *Science of Computer Programming*, 2009: HotSpot's elimination approached the theoretical maximum on SciMark and did little on DaCapo. Object-heavy code is not bounds-bound; scientific loops are.
- Chandler Carruth, Nov 2024, reports libc++ hardening checks at about 0.3% and writes that the widely held belief "checks are too expensive to default on" was wrong once LLVM learned to delete them ([story-time](https://chandlerc.blog/posts/2024/11/story-time-bounds-checking/)).

So the language should keep the check and should make deletion a local proof: half-open `for`, invariant length, no-wrap on the continuing path, trap that does not use the index.

**Agents.** Off-by-one is the ordinary model mistake. A check that aborts with a span is the repair. UB would make the VM and native code diverge, which fails the differential tests the other note asks for. The spec should show `for item in sack` and `for i in 0..n` and not a while-loop with a manual index, so the emitted form is the one with nothing to check.

## 5. Aliasing: unique mutation, no `restrict`, no TBAA

**Rule.** Mutable storage has one writer. This falls out of value semantics plus unique `var`. It is a checked rule, not undefined behavior.

The surface has no references. Arguments are values. A function that should change a list returns the list. For the few builtins that edit in place, the `var` argument is lent for the call and no second name can reach it during the call. The lend ends when the call returns. User code cannot store a reference, so there is no lifetime to write down.

Tensor views are the one borrow. `t[0:32, :]` is a view consumed by the surrounding operation. A view does not escape into a `let` that outlives the tensor it borrows. Writing the parent while a view is live is an error. The tensor section of `speed-and-ml.md` already needs this for the autodiff tape.

C strict aliasing (TBAA) is not a ptl2 rule. Rust has rejected it on purpose: reading the same bytes through two integer types is defined, and the non-aliasing fact comes from `&mut`, not from the type of the memory ([Rust internals, July 2024](https://internals.rust-lang.org/t/tbaa-absence-causes-licm-optimization-failures/21154)).

**Speed.** Non-aliasing is what lets a compiler keep a value in a register and turn two identical updates into one.

- The Rustonomicon walks `compute(input, output)`: if the two pointers cannot alias, `*output = f(*input)` twice is one store. If they can, it is not ([Aliasing](https://doc.rust-lang.org/nomicon/aliasing.html)).
- Fortran's dummy-argument rule is the same permission. Robison 1999 describes it as the main reason "Fortran is faster than C" was sometimes true, because software pipelining and load hoisting stop when any two pointers of the same type might overlap.
- A Flang developer measured FIR alias metadata, lowered through LLVM TBAA, on aarch64 with `-Ofast -fno-associative-math -flto -mcpu=native`: SPEC2017 fotonik3d about +35%, roms about +12%, SPEC2000 apsi about +30%, and a 64% regression on Polyhedron `linpk` when the per-function trees got less precise after inlining ([LLVM discourse, Sept 2023](https://discourse.llvm.org/t/rfc-propagate-fir-alias-analysis-information-using-tbaa/73755)). The permission is worth real time on numeric kernels. A wrong or fragile permission is worth a miscompile or a regression.
- Smaller data points, all kernel-shaped: a long-standing Stack Overflow report of about 2× from `restrict` on an image kernel and about 20% on a microbenchmark, 9% for the same micro on a Cortex-A8 ([thread](https://stackoverflow.com/questions/1965487/does-the-restrict-keyword-provide-significant-benefits-in-gcc-g)); a Nim RFC microbenchmark where inserting `__restrict__` was about 2× against the same C without it, with larger gaps mixed in with other runtime costs ([nim-lang/RFCs#204](https://github.com/nim-lang/RFCs/issues/204)). These are not language-wide factors.

Rust's own history is a warning about lowering, not about the rule. `noalias` on `&mut` was turned off in 2016 because LLVM deleted stores that were live on the unwind path ([rust#31545](https://github.com/rust-lang/rust/pull/31545)). The semantics were right and the backend was not. ptl2 can avoid that class of bug by making faults abort rather than unwind (section 7), so calls are not side exits.

**Agents.** `restrict` placed by a model will be wrong, and the failure mode is a miscompile, which `potato check` cannot see. TBAA fails the same way the first time untyped code reads a record through `any`. A borrow checker is the main reason models bounce off Rust, and it exists to police stored references. No stored references means no lifetimes in the spec. The sentence is: "A function takes values and returns values. Changing a `var` changes that name only."

## 6. Records have a fixed layout; maps are hash tables

**Rule.** `type Point = {x: float, y: float}` is a product. Field order is the source order, field offsets are fixed, and a typed record of machine fields is inline. `map[K, V]` is an open hash table for keys that are not known in the spec. A record access that names a missing field is a static error on a typed record and a runtime error on a map.

Untyped `{x: 1, y: 2}` may use a shape cache in the VM. That is an optimization. The guarantee of "no tag, one load" exists only for a declared record in typed code.

**Speed.** A field is one displacement load. A hash lookup is a hash, a probe, and a likely cache miss, and it cannot be vectorized. For a point inside a numeric loop those are different orders of work.

Stable shape is also what inline caches buy in dynamic languages, after a warm-up and only while the shape holds. Declaring the record makes the shape a fact on the first compile, which is what "typed code has no tag checks" asks for. Pape, Kirilichev, and Hirschfeld, "Optimizing record data structures in Racket", SAC 2016, flattened and inlined record fields in Pycket and measured about 2–10× on record-heavy microbenchmarks against plain Racket ([doi:10.1145/2851613.2851732](https://doi.org/10.1145/2851613.2851732)). That gap includes the tracing JIT, so it is an upper illustration, not a pure layout delta. The direction is the one that matters: a dictionary is the wrong representation for a known field.

Array-of-structs is the right default when the loop touches most fields of one record. Struct-of-arrays is a column layout and belongs to tensors, which the design already has. Records should not try to be both.

**Agents.** Models reach for dicts. The spec should show a record for a point and a map for a word count, so the two jobs have two forms and both are one line. Records have no methods. A missing field on a typed record is a diagnostic with a fix, which is the easy type error. A hidden-class record that sometimes deoptimizes will make `potato profile` non-deterministic in a way the model cannot see.

## 7. Faults abort; expected absence is a value

**Rule.** Overflow, bounds, type mismatch, tensor shape, and scalar division by zero abort the program with one diagnostic. User code does not catch them. There is no `try`. The implementation is a cold branch to the runtime, which prints JSON and exits. It is not an unwind table.

Expected absence stays a value, in the 1.0 style: `find` returns `-1`, an empty list is empty. Parsers in the benchmark (ini, expressions, dates) branch on those values. They do not throw, and they do not return a `Result` from every helper. No function in v1 has an error generic.

**Speed.** The two published designs pull apart exactly at "does the error happen."

- Zero-cost exceptions put nothing on the happy path and make the throw very expensive. Nutrient's 2020 microbenchmark, `-O2`: throwing a `std::runtime_error` was about 1,092 ns, returning an error code about 11 ns, on the order of 100× when the failure happens ([nutrient.io](https://www.nutrient.io/blog/performance-overhead-of-exceptions-in-cpp/)).
- When the error never happens, the check that a `Result` must do can lose. CedarDB measured a recursive tree walk at about 7.7 ms with C++ exceptions and about 37 ms with `std::expected`, close to 5×, and a Rust `Result` version still about 4× the throwing C++ ([cedardb.com](https://cedardb.com/blog/exceptions_vs_errors/)). An older three-compiler harness found the same shape: Clang `-O3`, no errors, exceptions 34 ms vs `Result` 46 ms; with errors, exceptions 155 ms vs `Result` 25 ms ([exceptions-versus-results](https://github.com/simonask/exceptions-versus-results)).

ptl2 faults in a numeric loop are the rare case, so the right cost is one predicted branch, the same kind of cost as the overflow check in section 3. Threading a `Result` through every call costs a register, blocks the tail call, and adds IR even when the program is fine. Unwind-based exceptions cost more than that once user code can catch: every call becomes a side exit, and the 2016 Rust `noalias` miscompile was a store deleted because the backend ignored the unwind edge. Aborting faults have no user-visible side exit. Calls are free to move, and `noalias` does not have to survive an unwinder.

**Agents.** A `Result` on every function spends the token budget the spec does not have, and models drop the check. A `try` hides the exit, so the model cannot see it and `potato check` cannot point at a missing catch. An abort with `{code, span, message, hint, fix}` is the toolchain in section 5 of the design. The model repairs the source. Parser tasks keep branching on ordinary values, which is what the 1.0 builtins already return.

## 8. Closures capture values, and most of them never exist at runtime

**Rule.** A closure is an immutable value. It captures the values of the names it uses, at the moment it is created. It does not capture a shared mutable location. It has no identity. A closure that does not leave the caller may be inlined, and the semantics do not require a heap object for it. There is no `call/cc`, and a closure cannot re-enter the frame that built it.

`grad(loss, w)` is the closure that has to be zero-cost: `loss` is a function value the differentiater looks through, not a heap object called per step.

**Speed.** The expensive closure is the one that escapes. It allocates, and the call through it does not inline, so the body cannot see the concrete types from section 9. The cheap closure is the one the compiler inlines into the caller, which is legal only if the language does not give the closure an address the program can observe.

Appel and Shao, "An Empirical and Analytic Study of Stack vs. Heap Cost for Languages with Closures", Princeton TR-450-94 (1994), measured about 3.4 extra instructions per frame in SML/NJ when closures were forbidden to point at stack frames and had to copy free variables instead. That result argues for flexible closure representations in a language of higher-order functions and first-class continuations. ptl2 is not that language. Capturing by value, and refusing `call/cc`, means a non-escaping closure does not need to point at a frame at all. The typed implementation should inline it and allocate nothing. A Python-style closure, allocated and called indirectly, would put a heap allocation on a loop that exists only to update a tensor.

**Agents.** Python lambdas see later assignments to the captured name. That will be a silent wrong answer under value semantics unless the spec says when the capture happens: "the value at the moment the function is created." The spec examples should keep using `fn` statements. Closures are legal because `grad` needs them, and they are not the idiom the page teaches. No generators that share locals with the caller, and no async that resumes a frame. Either feature forces the frame onto the heap.

## 9. Generics are monomorphized, and there are few of them

**Rule.** `list[T]`, `map[K, V]`, declared records, `tensor[dtype, shape]`, and a user function whose types are all known are compiled once per concrete type. The body is ordinary typed code. There are no traits, interfaces, or dynamic dispatch in v1. A function that still touches `any` is the VM function, not a generic function. This is the same cut `speed-and-ml.md` already draws.

**Speed.** Ahead-of-time monomorphization is what makes generic arithmetic the same code as hand-specialized arithmetic. Pang and Watt, "Progress in Benchmarking Generics for Mathematical Computation", arXiv:2607.26206 (2026), rerun SciGMark across languages. Rust's generic/specialized ratios on the large sizes sit on top of 1: about 1.00 for Monte Carlo, 1.00 for SOR, 1.04 for LU in double, 0.94 for complex FFT. Java's erased generics fall to about 0.45 (SOR) and 0.08 (LU double). Go sits in between (about 0.62 and 0.31). The Rust gaps that remain are representation and allocation, which sections 6 and 11 cover, not the call.

Erased generics box the number. That puts the tag back that typed code is supposed to have removed, and it allocates. The cost of monomorphization is code size and compile time. It stays small here because the generic surface is the four type constructors above and each user function is inferred at one type. Existentialization can match monomorphized speed without the copies (Racordon, Bovel, Remmal, MPLR 2025, [doi:10.1145/3759426.3760975](https://doi.org/10.1145/3759426.3760975)). It is a second implementation strategy and a second thing to specify. v1 does not need it.

**Agents.** The model should usually write no type parameter. Inference fills `list[int]` for a list built from ints. The spec shows the annotation once. Trait bounds are where generated signatures go wrong, and the solver errors are hard to turn into a one-span fix. "This list holds ints, that list holds text" is the error worth having.

## 10. Text is flat UTF-8, indexed by scalar, built like a rope

**Rule.** `text` is an immutable value. The bytes are UTF-8. `len` is the number of Unicode scalars, which is what 1.0 counts and what Python 3 counts, and it is stored on the value so it is O(1). `text[i]` is scalar `i`, not byte `i`. `for ch in text` yields scalars. Concatenation and interpolation produce a value that compares equal to the flat concatenation. The implementation may build that value as a tree of chunks and flatten it on the first index, iteration, hash, or call into typed native code. There is no rope type, no encoding argument, and no grapheme-cluster index.

A lazy stride cache (a byte offset every K scalars, filled on first random index) makes sequential and repeated `text[i]` amortized O(1). Swift 5 does the analogous thing between UTF-8 and UTF-16 offsets and calls it breadcrumbing ([UTF-8 String, swift.org, 2019](https://swift.org/blog/utf8-string/)).

**Speed.** Three costs are separable.

- Encoding. UTF-8 is the bytes at the boundary (files, JSON, C). Swift moved native strings to UTF-8 so `withCString` would stop allocating and transcoding. A UCS-4 array makes `text[i]` a load and spends four bytes per scalar. That loses on the ASCII text the benchmarks are full of, and it still has to transcode at the edge. A cache on top of UTF-8 keeps the dense bytes and makes the index the model writes cheap after the first pass.
- `len` and `nth` in 1.0 walk the string every time. Caching the scalar count turns `len` into a load. The stride cache turns a loop of `text[i]` from quadratic into linear. The first random index before the cache exists is still a scan. That scan happens once per text value.
- Concatenation. Naive immutable `+` copies the growing prefix. Baeldung's Java timings put 10,000 `+` concatenations around 31 seconds against a linear builder ([baeldung.com](https://www.baeldung.com/java-string-concatenation-methods)). Models write `s = s + chunk` inside loops. A user-visible builder is a second type the spec would have to teach and the model would not use. A hidden tree that flattens on read makes the loop linear and leaves SIMD scans, regex, and the native ABI on contiguous bytes. A rope that never flattens makes those scans chase chunks.

Grapheme clusters are the wrong default index. A Swift forum measurement of one base character plus 20 million combining marks took on the order of a second for `count` and for `first`, while the scalar view was immediate ([Swift forums, Oct 2023](https://forums.swift.org/t/is-strings-subscript-o-n-when-given-a-lot-of-combining-code-points/67860)). Scalar indexing matches 1.0 and is enough for unicode-reverse and character classes. A grapheme builtin can wait for a task that needs it.

**Agents.** `text[i]` has to be a character. Go's byte index is how Unicode gets silently corrupted, and the unicode tasks will fail in ways that look like off-by-ones. `len` has to count the same unit `text[i]` addresses, or every loop bound is wrong. One type, not `text` plus `bytes`. Raw bytes can be `list[int]` until a profile says otherwise. The model never has to know the value was a tree.

## 11. A typed list is an unboxed array

**Rule.** `list[T]`, for a concrete machine `T` (`int`, `float`, `bool`, a record of those), is a contiguous vector: pointer, length, capacity, stride `size(T)`. `list[text]`, `list[list[T]]`, and `list[tensor]` are contiguous arrays of those values (a copy-on-write handle per element), not cons cells. An untyped list is a contiguous array of the VM's tagged value, which is today's representation. There is no linked list.

Appending to a unique `var` is amortized O(1) and in place. A slice copies the elements, or shares the buffer and copies on the next write of either side. It does not create a second name for the same mutable storage. Tensor slicing stays a view, because the tensor design requires it, and that view is not a list reference the user can store (section 5).

**Speed.** Contiguous unboxed elements are what a cache line and a vector register are for. One 64-byte line holds eight `f64`s or sixteen `i32`s, and one or two boxed objects with headers.

- A JMH comparison on a Ryzen 9 5900X, JDK 17, reports about a 10× penalty for add and subtract on boxed `Integer` against primitive `int`, on a million elements ([alammori.com](https://alammori.com/benchmarks/primitive-vs-boxed-performance)). The same article notes the layout reason: the primitive array is one stride, the boxed array is an array of pointers plus a second dependent load, and the box is 16 bytes for a 4-byte int.
- An older Java loop measurement saw steady-state primitive iterations around 14–17 ns with no GC in five minutes, against boxed iterations around 115–255 ns with repeated minor collections ([Java Code Geeks, 2011](https://www.javacodegeeks.com/2011/07/low-gc-in-java-use-primitives-instead.html)). One machine, one loop. The GC column is the point: boxing moves the cost out of the add and into the collector.
- The NumPy-versus-Python-list gap is the same fact plus an interpreter. A widely cited microbenchmark sums 10⁷ integers in about 100 ms as a Python list and about 6 ms with `ndarray.sum`, roughly 16×, and a Python-level loop over a NumPy object array does not get the speedup ([Stack Overflow, Tim Peters and follow-ups](https://stackoverflow.com/questions/36778568/why-are-pythons-arrays-slow)). Homogeneous layout is the part the language can guarantee before any compiler cleverness. The compiler still has to emit the straight loop. A `list[any]` that a JIT might later unbox is a bet. `list[int]` in typed code is a fact, which is the design's "no tag checks" requirement.

**Agents.** Untyped lists stay mixed and tagged, so existing dynamic programs keep working. Inference should type a list built only from ints as `list[int]` without an annotation, so the fast representation is what the model gets for writing the obvious code. Slice-copies match section 1: `b = a[1:]` followed by a write to `b` leaves `a` alone. The spec says that once.

## 12. Scalar float is IEEE and finite; tensors may contract

**Rule.** Scalar `float` is IEEE-754 binary64, round ties to even. No reassociation, no reciprocal rewrite (`a / b` stays a division), no approximate libm, no fused multiply-add for source `a * b + c`. Division by zero is an error. A scalar result that is not finite is an error. That is 1.0's `check_float`, kept in every build.

On the path where the check passed, the value is finite. The compiler may use that. It may not reassociate, because reassociation changes finite results.

Tensor elementwise ops are IEEE for the tensor's dtype (`f32` default, also `f64`). A tensor may contain infinities and NaNs. A matmul or a reduction may use fused multiply-add and a tree reduction. Tests compare tensors with a tolerance. There is no `-ffast-math` switch and no per-function fast flag in v1.

**Speed.** `fast-math` is a bundle: honor-NaNs off, honor-infinities off, reassociation, reciprocal math, approximate functions, and contraction. The bundle is what makes a floating-point reduction vectorize. It is also what makes `assert` and gradient checks flake.

- Andy Kaylor, "Towards Useful Fast-Math", LLVM Developers' Meeting, October 2024: the GCC wording he quotes is that `-ffast-math` might make some programs faster, or make them die. In GCC the flag assumes no NaN and no infinity will be seen. The LLVM flags that implement the bundle (`reassoc`, `contract`, `arcp`, `afn`, `nsz`, `nnan`, `ninf`) are individually under-specified, and `reassoc` in particular licenses both reduction trees and algebraic rewrites ([slides](https://llvm.org/devmtg/2024-10/slides/techtalk/Kaylor-Towards-Useful-Fast-Math.pdf)).
- Contraction is a different result even when every value is finite: `a * b + c` rounded once is not `a * b + c` rounded twice. Clang and GCC still refuse to emit `fma` for that source unless the user opts into fast-math or `FP_CONTRACT`, because the identity is not free ([Stack Overflow](https://stackoverflow.com/questions/55974090/clang-gcc-only-generates-fma-with-ffast-math-why)).
- On a dot-product shaped loop the bundle can be several times. One published microbenchmark reports about 28.8 µs for the IEEE loop and about 3.76 µs with unsafe math, around 8×, with a different sum (262293 vs 262330) because the fast loop used FMA ([掘金, May 2026](https://juejin.cn/post/7635895052032638995)). That is one loop on one machine. Whole programs move much less, because they are not one reduction. The win ptl2 needs is inside matmul and the elementwise kernels, where `speed-and-ml.md` already specifies FMA and a blocked microkernel. Putting the bundle on scalar code would change `area(2.0, 3.0) == 6.0` only in the lucky cases and change a longer expression silently.

Keeping scalar code strict also keeps autodiff honest. A finite-difference check against a scalar reference is meaningless if the reference was reassociated and the kernel was not, or the other way around. Tensor kernels document their contraction, and tests use a tolerance. Scalar tests stay exact, which is what the draft's `assert area(2.0, 3.0) == 6.0` needs.

**Agents.** Models already know `0.1 + 0.2` from Python, and they write exact `assert`s on small integer-valued floats. Those asserts pass if scalar arithmetic is IEEE and not contracted. A global fast-math flag, or a flag that differs between `potato test` and a benchmark run, makes the same source fail one and pass the other. Tensor code should show `assert` with a tolerance in the spec's one ML example, so the model does not compare `f32` matmul bit-exact.

The scalar/tensor split on NaN has to be one spec sentence: "Scalar math that would overflow or divide by zero is an error. Tensor math follows IEEE." Agents will mix them. The diagnostic on the scalar side is the 1.0 error they can repair; the tensor side is a value they can print.

## 13. Memory dies at the end of a value, not in a collector

**Rule.** A value is freed at its last use. The user writes no `free`, no lifetime, and no `region`.

The mechanism, which the semantics allow and do not expose:

- Inline values die with the frame.
- A copy-on-write buffer dies when its last value dies. The count is atomic only if the buffer is actually shared. A unique `var` does not touch a count on the hot path.
- A temporary that does not leave the iteration or the call (the buffer behind an interpolation, a list built and consumed, tensor scratch) is allocated by bumping a pointer in a region and abandoned by resetting the pointer. Hanson, "Fast allocation and deallocation of memory based on object lifetimes", *Software: Practice and Experience* 20(1), 1990: in instructions per byte, arenas of a common lifetime were almost half the cost of quick-fit and less than twice the cost of stack allocation, and freeing the set is one pointer reset ([doi:10.1002/spe.4380200104](https://doi.org/10.1002/spe.4380200104)).
- Typed code and tensors are not on a tracing collector. A cycle through `any` is the only thing RC cannot free. v1 value semantics do not form cycles, because there is no stored reference. If a later `box` can form one, a collector runs on that heap only.

User-written regions are the wrong surface. The ML Kit replaced GC with inferred regions and, on medium programs, ranged from about 10× faster to about 4× slower depending on how region-friendly the program was, with compiles on the order of minutes. It grew up into a hybrid with a tracing collector (Wikipedia's summary of Tofte, Birkedal, Elsman, and Hallenberg, [Region-based memory management](https://en.wikipedia.org/wiki/Region-based_memory_management)). Cyclone's explicit regions are a second borrow checker. Both fail the one-page spec.

**Speed.** A tracing collector on the tensor path adds a write barrier, a pause the profile cannot attribute to a source line, and a heap several times the live data. Throughput of a well-tuned GC can be close to explicit freeing when the heap is large. The memory multiplier and the pause are the problem for a training step and for CI numbers that have to be reproducible. Resetting a region and dropping a unique tensor are functions of the source. Last-use freeing is also why Mojo argues for ownership in an ML language: a tensor can be released at the last read rather than at the next collection, which is the difference between fitting a step and not ([Mojo values](https://docs.modular.com/mojo/manual/values/), [Mojo vs Rust](https://www.modular.com/blog/mojo-vs-rust)). ptl2 can get the same timing without Mojo's transfer sigil, because section 5 gives the user no references to transfer. The compiler sees the last use.

**Agents.** The spec says nothing about memory. There is no `free` to forget and no lifetime to misplace. Use-after-free and double-free are not expressible. The cost the model can cause is a copy, and `potato profile` should attribute copies to a span ("this list is copied because it is shared"). That hint is a patch. "The collector ran" is not.

## Recommendations

| Topic | ptl2 rule | Why this one |
|---|---|---|
| Values | Value semantics. Inline scalars and small records. Copy-on-write for `text`, `list`, `map`, tensor buffers. | Grants non-aliasing of names. Matches "assignment copies" in one spec sentence. Breaks 1.0's shared lists. |
| Bindings | `let` immutable, `var` in place when unique. Not persistent trees. | In-place `count += 1` and in-place numeric updates. Persistent vectors lose to a store. |
| Integers | `i64`. Overflow is an error in every build. Late-lowered check. No bigints. | A few percent when lowered well (USENIX 2026: 3.5% geomean on Rust workloads, mostly optimizer interference). Wrapping blocks bounds-check elimination. Test and run agree. |
| Indexes | Always checked. `for` and half-open ranges make the check deletable. Trap does not take the index. | Real cost is 1–15% where it survives, ~0 where it doesn't. Off-by-one becomes a diagnostic. |
| Aliasing | Unique `var`. No user-visible references. No `restrict`, no TBAA. Tensor views do not escape. | Fortran-class permission (measured +12% to +35% on some SPEC kernels) without a borrow checker. |
| Aggregates | Declared records are layouts. `map` is a hash table. | One load versus a probe. Models see both forms, each in one line. |
| Errors | Faults abort with JSON. No `try`. Absence is a normal value (`-1`, empty). | Happy path is a not-taken branch. No `Result` token tax. Calls do not unwind, so aliasing opts stay legal. |
| Closures | Capture by value, no identity, inline when they do not escape. | `grad(loss, w)` sees the body. No per-step allocation. |
| Generics | Monomorphize `list`, `map`, records, tensors, and fully typed functions. No traits in v1. | SciGMark 1.5: monomorphized numeric code stays near specialized; erased generics fall well below. |
| Text | Immutable UTF-8. `len` and `[i]` are scalars. Cached length and stride. Concatenation flattens on read. | Dense bytes, O(1) `len`, no quadratic `+`, no byte/scalar mix-up for the unicode tasks. |
| Lists | Typed `list[T]` is an unboxed contiguous vector. Untyped lists stay tagged. Slices don't alias. | The 10×-class gap between boxed and primitive arrays. Inference puts the obvious loop on the fast representation. |
| Floats | Scalar IEEE-754, finite, no contraction. Tensor kernels may use FMA and tree reductions; tests use a tolerance. | Keeps `assert area(2.0, 3.0) == 6.0` exact. Puts the fast-math win only inside the kernels that need it. |
| Memory | Last-use free. RC for shared buffers, bump regions for temporaries. No tracing GC on typed code or tensors. No region syntax. | Deterministic profiles. Hanson's lifetime arenas near stack cost. Nothing for the model to write. |

## What to measure

These are permissions. The benchmark harness in `speed-and-ml.md` should add the following rows before any of the numbers above are quoted as PotatoLang results. Same machine, median of many runs, compile time separate from run time.

1. Typed integer loop, checks on versus checks proven redundant. Target: the residual is in the noise, as in the late-lowered Rust checks.
2. The same loop with a `var` list mutated and indexed together, so the check must stay. Record the tax. It should look like the 1–15% band, not like a disable-the-check flag.
3. Two-array numeric kernel under the unique-`var` rule versus a deliberately shared buffer. This is the aliasing delta on our own code.
4. `list[int]` store/load versus an untyped list of the same ints. This is the unboxing delta, isolated from the VM.
5. `s = s + chunk` over 10⁵ chunks. It must be linear in the output size. If it is quadratic, the rope-or-builder rule is not actually implemented.
6. Scalar `a * b + c` bit-identical to IEEE without contraction, and a matmul compared to a tolerated reference that uses FMA.
7. A typed function that builds temporaries in a loop, profiled for allocations per iteration. The target is zero escapes and a region reset, not a GC cycle.

## Sources

- PotatoLang: `DESIGN-2.0.md`; `docs/research/speed-and-ml.md`; `potato_lang/src/interp.rs` (`check_float`, checked integer ops, scalar `chars()` indexing); `potato_lang/src/backends/prelude.rs` (shared `RefCell` lists).
- Value semantics and copy-on-write: [WWDC24 session 10217, Explore Swift performance](https://developer.apple.com/videos/play/wwdc2024/10217/).
- Aliasing: [The Rustonomicon, Aliasing](https://doc.rust-lang.org/nomicon/aliasing.html); Arch D. Robison, "Restricted Pointers are Coming", *C/C++ Users Journal*, July 1999; [Flang FIR alias metadata measurements](https://discourse.llvm.org/t/rfc-propagate-fir-alias-analysis-information-using-tbaa/73755); [Rust `noalias` unwind miscompile, rust#31545](https://github.com/rust-lang/rust/pull/31545); [Rust internals on not adopting TBAA](https://internals.rust-lang.org/t/tbaa-absence-causes-licm-optimization-failures/21154).
- Immutability as a binding: [Rust users forum, Nov 2024](https://users.rust-lang.org/t/default-immutability-for-parameters-may-lead-to-api-inefficiency/121345).
- Overflow: [Zhang et al., USENIX Security 2026](https://www.usenix.org/system/files/usenixsecurity26-zhang-zheng.pdf); [Dan Luu, integer overflow checking cost](https://danluu.com/integer-overflow); [Rust RFC 560](https://rust-lang.github.io/rfcs/0560-integer-overflow.html); [LLVM bug 30428](https://bugs.llvm.org/show_bug.cgi?id=30428).
- Bounds checks: [Y. Zhang, Y. Zhang, Portokalidis, Xu, ASE 2022](https://dl.acm.org/doi/10.1145/3551349.3559494); [Würthinger, Wimmer, Mössenböck, SCP 2009](https://www.sciencedirect.com/science/article/pii/S0167642309000197); [shnatsel, 2025](https://shnatsel.medium.com/how-to-avoid-bounds-checks-in-rust-without-unsafe-f65e618b4c1e); [Chandler Carruth, Nov 2024](https://chandlerc.blog/posts/2024/11/story-time-bounds-checking/); [rust-internals, hoisting and panic calls](https://internals.rust-lang.org/t/bounds-checking-optimizations/24021).
- Records: [Pape, Kirilichev, Hirschfeld, SAC 2016](https://doi.org/10.1145/2851613.2851732).
- Errors: [Nutrient, C++ exception overhead](https://www.nutrient.io/blog/performance-overhead-of-exceptions-in-cpp/); [CedarDB, exceptions vs error values](https://cedardb.com/blog/exceptions_vs_errors/); [simonask/exceptions-versus-results](https://github.com/simonask/exceptions-versus-results).
- Closures: Appel and Shao, Princeton CS-TR-450-94, 1994.
- Generics: [Pang and Watt, arXiv:2607.26206](https://arxiv.org/abs/2607.26206); [Racordon, Bovel, Remmal, MPLR 2025](https://doi.org/10.1145/3759426.3760975).
- Text: [Swift.org, UTF-8 String, 2019](https://swift.org/blog/utf8-string/); [Swift forums on grapheme `count`](https://forums.swift.org/t/is-strings-subscript-o-n-when-given-a-lot-of-combining-code-points/67860); [Baeldung, Java concatenation](https://www.baeldung.com/java-string-concatenation-methods).
- Unboxed arrays: [alammori, primitive vs boxed](https://alammori.com/benchmarks/primitive-vs-boxed-performance); [Java Code Geeks, 2011](https://www.javacodegeeks.com/2011/07/low-gc-in-java-use-primitives-instead.html); [Stack Overflow, Python lists vs unboxed sums](https://stackoverflow.com/questions/36778568/why-are-pythons-arrays-slow).
- Floats: [Kaylor, LLVM Dev Meeting 2024](https://llvm.org/devmtg/2024-10/slides/techtalk/Kaylor-Towards-Useful-Fast-Math.pdf); [why `fma` needs a contract flag](https://stackoverflow.com/questions/55974090/clang-gcc-only-generates-fma-with-ffast-math-why).
- Regions: [Hanson, SPE 20(1), 1990](https://doi.org/10.1002/spe.4380200104); [Region-based memory management, Wikipedia](https://en.wikipedia.org/wiki/Region-based_memory_management); [Mojo value ownership](https://docs.modular.com/mojo/manual/values/).
