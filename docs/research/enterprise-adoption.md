# Enterprise adoption: what a large company needs before it picks ptl over C or Rust

Date: 2026-10-10. Status: research note. Items marked (judgement) are not from a source.

## 1. What large companies weigh

| Factor | What the buyer asks | ptl state (from DESIGN-YUKON.md) |
|---|---|---|
| Performance | Is it near C on our hot paths? | Typed JIT and asm tiers; measured against C in the race. Checks stay on. |
| Memory safety | Can it remove the bug class? Will regulators accept it? | Partial. See section 3. |
| C/C++ interop | Can we adopt it one module at a time? | Gap. No FFI design exists. |
| Tooling | Formatter, linter, debugger, profiler, IDE, CI? | Strong for agents (`fmt`, `check --json`, `mcp`). No debugger, no LSP. |
| Hiring and learning | Can new staff be productive in weeks? | Strong. Small spec, one way to write each thing. |
| Compile time | Does CI stay fast on a large code base? | JIT and VM start fast. No large-project data. |
| Stability | Will code from today build in 5 years? | Gap. 2.0 breaks 1.0. Needs editions and a freeze policy. |
| Supply chain | Can we audit, pin and reproduce every dependency? | Gap. No package manager, no SBOM, no signing. |
| Ecosystem | Are the libraries we need there? | Gap. Small stdlib. |
| Support | Who is on call? Is there a vendor or foundation? | Gap. (judgement) |

Evidence for the memory-safety row:

- Microsoft: about 70% of the CVEs it fixes are memory-safety bugs. Tools and training did not stop them. [MSRC 2019](https://msrc.microsoft.com/blog/2019/07/we-need-a-safer-systems-programming-language)
- US government: CISA and FBI asked critical-infrastructure vendors for a memory-safety roadmap by 2026-01-01. This is guidance, not law. A memory-safe language is the accepted answer. [TechRepublic summary](https://www.techrepublic.com/article/cisa-fbi-memory-safety-recommendations)
- ONCD report, Feb 2024: memory-safe languages can remove whole classes of vulnerabilities. Makers carry the duty. [ONCD press release](https://bidenwhitehouse.archives.gov/oncd/briefing-room/2024/02/26/press-release-technical-report)
- The NSA list of memory-safe languages includes Rust, Go, Java, C#, Swift, Python and Ada. ptl is not on it yet. Buyers will ask for the same argument for ptl. (From the summaries above.)

## 2. Where Rust beats C, and why companies adopted it

Rust gives C-class speed with no tracing GC, and it makes use-after-free, double free, buffer overflow and data races compile errors in safe code.

Hard numbers:

- Android: memory-safety bugs fell below 20% of all vulnerabilities in 2025. Google reports about 1000x lower memory-safety vulnerability density in Rust than in C/C++. Rust changes had a 4x lower rollback rate and needed 25% less review time. These are Google's own figures. [The Hacker News](https://thehackernews.com/2025/11/rust-adoption-drives-android-memory.html), [Google blog](https://blog.google/security/rust-in-android-move-fast-fix-things/)
- Linux: in Dec 2025 maintainers ended the "experimental" label. Rust is now permanent. It is still about 25 thousand lines next to about 34 million lines of C. [Phoronix](https://www.phoronix.com/news/Rust-To-Stay-Linux-Kernel), [devclass](https://devclass.com/2025/12/15/rust-boosted-by-permanent-adoption-for-linux-kernel-code/)

Why it won (judgement, consistent with the sources):

1. It is incremental. New code is Rust, old C stays. Interop through `extern "C"` and cargo made this cheap.
2. The compiler enforces safety. No reliance on discipline or review.
3. One toolchain: cargo, rustfmt, clippy, tests, docs. Editions keep old code building.
4. Safety is a cost-free default, and `unsafe` marks the audit surface.

Where Rust still hurts, and ptl can win: slow compiles, a steep borrow-checker learning curve, a large dependency tree (supply-chain risk), and no stable ABI. ptl's pitch is "Rust's guarantee without the borrow checker".

## 3. Memory safety for ptl at no speed cost

### 3.1 What ptl already gives

- Value semantics, no references, no identity. No aliasing bugs. No dangling pointers in ptl code.
- RC plus COW. No use-after-free, no double free. No cycles, so no leaks from cycles and no cycle collector.
- Checked integer overflow (R202). Index errors (R205) are catchable.
- Closures capture values. No shared mutable state.

### 3.2 What is missing

| Gap | Risk | Mechanism |
|---|---|---|
| Bounds checks cost time | Teams disable checks to be fast | Prove checks away (3.3 a). Keep them when not proven. |
| Overflow checks cost ~3.5% | Same | Late lowering, range analysis (3.3 a). |
| FFI | One raw pointer breaks every guarantee | `unsafe` block and typed boundary (3.3 d). |
| Threads | Data races | Moves plus immutable sharing (3.3 c). No threads exist yet, only the tensor pool. |
| Runtime and asm code | The runtime is hand-written x86-64 | Fuzz it, run Miri-style checks on the Rust parts, test with sanitizers. |
| Stack depth | Crash on deep recursion | Depth check exists. Make it a stable error code. |
| Uninitialized data, tensor views | Stale reads | Defined zero init. Views cannot outlive their base (already specified). |

### 3.3 Mechanisms

a) **Proven-check elimination.** In the typed IR, track integer ranges and loop facts. Remove the bounds check for `for i in 0..len(xs)` and for `xs[i]` when `i` is a counted index over a value that is not resized in the loop. Value semantics makes this easy: a unique list cannot change length behind the loop's back. Hoist the rest out of loops. Keep the checks that cannot be proven, and use a cold trap path. Report removed and kept checks in `potato profile --json`, so a buyer can see the cost. Target: under 2% geomean over the unchecked build.

b) **Region and arena inference.** Today arenas serve the tape and non-escaping temporaries. Extend escape analysis to whole call trees. Values that do not escape a loop body go to a bump arena that resets each iteration. This removes RC traffic and `free` calls with no user annotation. Because there are no references, escape analysis is simple and sound.

c) **Ownership moves.** Add a last-use analysis. The final use of a value is a move, not a copy, so RC stays at 1 and COW never copies. For threads, `spawn(f, args)` moves its arguments. The result comes back by `join`. Shared data is immutable and uses atomic RC only for values that cross threads. Channels move values. No shared mutable state means no data race, and no borrow checker is needed. Reuse the existing rule: atomic RC only for values handed to another thread.

d) **`unsafe` FFI block.** Allow `extern` declarations with C types (`c_int`, `c_str`, `ptr[T]`, `buf[T]`). Calls to them are legal only inside `unsafe ... end`. The checker rejects raw `ptr` outside `unsafe`. Safe wrappers copy data across the boundary (`text` to NUL-terminated buffer, `list[T]` to a pinned buffer). Rules: ptl never lends interior pointers of RC values past the call, a callback receives copies, and every `unsafe` block shows up in `potato check --json` and in an audit report (`potato audit`). Library authors then ship a safe wrapper and the audit surface is small and grep-able, as in Rust. Also offer `export` so C can call ptl (C ABI, header generation).

e) **Evidence.** Publish a memory-safety statement: which classes ptl removes, which `unsafe` and runtime parts remain, and a mapping to the CISA roadmap language. Get ptl named in the same list as Rust and Go (judgement).

## 4. Ranked work packages for DESIGN-YUKON.md

Ranked by how much each moves a large-company decision.

| # | Name | Scope (one line) | Why it moves adoption |
|---|---|---|---|
| 1 | W-FFI: C interop | `extern` declarations, C ABI call, `export` with header generation, `unsafe` block, safe-wrapper pattern. | No interop means no incremental adoption. This blocks every large company. |
| 2 | W-EDIT: Editions and stability | Edition marker in the project file, a freeze policy, deprecation windows, `potato migrate` per edition. | Buyers need code that builds in 5 years. 2.0 broke 1.0. |
| 3 | W-PKG: Package manager and supply chain | Lockfile, hashes, vendoring, offline build, SBOM, signing, `potato audit` for `unsafe` and deps. | Supply chain is a legal topic now (judgement), and Rust's weak point is its deep tree. |
| 4 | W-SAFE: Safety statement and test evidence | Memory-safety model document, sanitizer and fuzz CI for runtime and asm, check-cost report. | Gives compliance teams a document to accept. |
| 5 | W-PROVE: Proven-check elimination | Range and loop analysis in typed IR, hoisting, profile report of kept and removed checks. | Makes "safe and as fast as C" a measured claim. |
| 6 | W-THREAD: Safe threads | `spawn`/`join`/channels with moves, immutable sharing, atomic RC at the boundary, deterministic by default. | Real services need threads. Race-free by construction beats C and matches Rust. |
| 7 | W-TOOL: Editor and debug tooling | LSP server, DAP debugger, source maps for JIT frames, `perf` and `gdb` symbols, coverage. | Large teams do not adopt without an IDE and a debugger. |
| 8 | W-BUILD: AOT static binaries and compile speed | `potato build` to a small static ELF/PE/Mach-O, incremental builds, cache, cross compile, large-project compile benchmark. | Shipping a binary, and fast CI, are baseline needs. |
| 9 | W-ARENA: Region inference and ownership moves | Whole-program escape analysis, last-use moves, per-iteration arenas, zero RC ops in typed loops. | Removes the last speed gap to C and Rust without annotations. |
| 10 | W-ECO: Core library and bindings | Files, sockets, TLS, JSON, time, process, plus generated bindings for popular C libraries (curl, sqlite, zlib). | Ecosystem is a top reason to reject a new language. Bindings use W-FFI. |

Order logic: 1-3 remove blockers (cannot adopt, cannot trust, cannot audit). 4-6 make the safety and speed claim true and provable. 7-10 remove day-to-day friction.

## 5. Open risks

- Rust has a decade of production use and a foundation. ptl has neither. Governance (foundation, RFC process, LTS) is outside the work packages above and should be decided early (judgement).
- Safe-language claims need third-party review. Budget an external audit of the runtime before any large-company pitch.
- The government lists name specific languages. Do not claim compliance until a regulator or a customer's compliance team confirms it.

## Sources

- [MSRC: We need a safer systems programming language (2019)](https://msrc.microsoft.com/blog/2019/07/we-need-a-safer-systems-programming-language)
- [CISA/FBI memory-safety roadmap guidance, summary](https://www.techrepublic.com/article/cisa-fbi-memory-safety-recommendations)
- [ONCD technical report press release, 2024-02-26](https://bidenwhitehouse.archives.gov/oncd/briefing-room/2024/02/26/press-release-technical-report)
- [Google: Rust in Android](https://blog.google/security/rust-in-android-move-fast-fix-things/)
- [The Hacker News: Rust adoption drives Android memory safety (2025-11)](https://thehackernews.com/2025/11/rust-adoption-drives-android-memory.html)
- [Phoronix: Rust in the Linux kernel is here to stay](https://www.phoronix.com/news/Rust-To-Stay-Linux-Kernel)
- [devclass: Rust permanent in Linux (2025-12)](https://devclass.com/2025/12/15/rust-boosted-by-permanent-adoption-for-linux-kernel-code/)
