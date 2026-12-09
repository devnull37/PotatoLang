# The old transpilers 🥔

These are the Windows builds of the original PotatoLang transpiler from 2024 and early 2025
(v1, v1.0.1 and the "beta v2, still lots of problems" build). They turned `.ptl` files into
Rust and called `rustc`. They are kept here for history. Use the `potato` command from
`potato_lang/` instead: it runs programs directly and can still bake them into Rust.

Programs written for PotatoLang 1.0 can be converted to 2.0 with `potato migrate old.ptl -o new.ptl`.
