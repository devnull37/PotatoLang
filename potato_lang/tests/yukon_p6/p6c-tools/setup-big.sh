#!/usr/bin/env bash
# Scaled copies of bench/native (ptl and C) for steady-state measurements. Usage: setup-big.sh DIR
set -eu
N="$(cd "$(dirname "$0")/../../../.." && pwd)/bench/native"; D=${1:?scratch directory}
mkdir -p "$D"; cd "$D"
sed 's/fib(35)/fib(39)/' $N/fib.ptl > fib.ptl; sed 's/fib(35)/fib(39)/' $N/fib.c > fib.c
sed 's/3000000/60000000/' $N/loop3m.ptl > loop3m.ptl; sed 's/3000000/60000000/' $N/loop3m.c > loop3m.c
sed 's/20000/400000/' $N/nbody.ptl > nbody.ptl; sed 's/20000/400000/' $N/nbody.c > nbody.c
sed 's/work(300)/work(1200)/' $N/spectral-norm.ptl > spectral-norm.ptl; sed 's/int n=300/int n=1200/' $N/spectral-norm.c > spectral-norm.c
sed 's/work(400)/work(1600)/' $N/mandelbrot.ptl > mandelbrot.ptl; sed 's/n=400/n=1600/' $N/mandelbrot.c > mandelbrot.c
sed 's/10000000/200000000/' $N/points.ptl > points.ptl; sed 's/10000000/200000000/' $N/points.c > points.c
for t in fib loop3m nbody spectral-norm mandelbrot points; do gcc -O2 -ffp-contract=off -fno-math-errno $t.c -lm -o c-$t; done
