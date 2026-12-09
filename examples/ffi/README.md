Run `potato run examples/ffi/libc.ptl`, or bake it with `potato bake examples/ffi/libc.ptl --to exe -o libc-demo`.

Export to C:

```sh
potato bake examples/ffi/export.ptl --to lib -o libyukon.a
gcc examples/ffi/caller.c -I. libyukon.a -lm -ldl -lpthread -o caller
./caller
```

The generated header supports C and C++. Rust can declare the generated signatures inside
an `unsafe extern "C"` block and link the static archive plus its listed system libraries.
The import declaration names an unmangled C symbol; C++ libraries need `extern "C"` wrappers.

`str` arguments are NUL-terminated UTF-8 temporary copies, borrowed until the call returns;
C must not retain them. C string results are borrowed and copied immediately; ptl never frees
them. Use `ptr` for nullable or owned C pointers and the library's matching release function.
Exported `str` results are independent allocated copies: C calls `ptl_ffi_string_free`.

For byte buffers, `let p = ffi_buffer(64)` returns a zeroed 64-byte allocation. Pass `p` to a
foreign `ptr` parameter, then `ffi_read(p, 64)` copies its bytes. `ffi_write(p, 0, [1, 2, 3])`
changes its bytes. Finish with `ffi_free(p)`. Only live ptl-owned buffers work with these helpers;
the size/lifetime passed to arbitrary C code remains the caller's responsibility.

Initial target: Linux x86-64 SysV. Static exports only; no callbacks, varargs, structs by value,
f32 or C++ symbol mangling. Exported faults abort the caller. Top-level statements do not run
when loading a library, and exports must have a fully native implementation.
