#!/bin/sh
# A short test of a built program: sh scripts/smoke.sh PATH/TO/potato
set -eu
P="$1"
"$P" --version
got=$("$P" sandbox -e 'sum(x * x for x in range(10))' | tr -d '\r')
[ "$got" = 285 ] || { echo "wrong result: $got" >&2; exit 1; }
got=$("$P" sandbox -e 'class A: pass
print(type(A()).__name__, 2 ** 100)' | tr -d '\r')
[ "$got" = "A 1267650600228229401496703205376" ] || { echo "wrong output: $got" >&2; exit 1; }
# long enough for machine code
got=$("$P" sandbox -e 't = 0
for i in range(100000): t = (t * 31 + i) % 1000003
print(t)' | tr -d '\r')
[ "$got" = 933429 ] || { echo "wrong sum: $got" >&2; exit 1; }
if "$P" sandbox -e 'open("/etc/passwd").read()' 2>/dev/null; then echo "a file of the host was read" >&2; exit 1; fi
echo "smoke test passed"
