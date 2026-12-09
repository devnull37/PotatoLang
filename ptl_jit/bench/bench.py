# Python equivalents of examples/bench.rs (one run each; CPython is slow).
import sys, time

def fib(n):
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

def intloop(n):
    s = 0
    for i in range(n):
        s = s + (i * i) % 7 + i
    return s

def floatloop(n):
    s = 0.0
    sign = 1.0
    for i in range(n):
        s = s + sign / (2.0 * float(i) + 1.0)
        sign = -sign
    return 4.0 * s

n = int(sys.argv[1]) if len(sys.argv) > 1 else 100_000_000
for name, f, arg in [("fib(35)", fib, 35), ("intloop(100M)", intloop, n), ("floatloop(100M)", floatloop, n)]:
    t = time.perf_counter()
    r = f(arg)
    print(f"{name:<16}= {r!r:<22} {(time.perf_counter() - t) * 1e3:8.1f} ms", flush=True)
