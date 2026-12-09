"""Untimed correctness oracles using library/alternative formulations, never peers."""
import json
from collections import Counter

def states(n, seed):
    for _ in range(n):
        seed = (seed * 3877 + 29573) % 139968
        yield seed

def digest(text):
    h = 0
    for ch in text:
        h = (h * 31 + ord(ch)) % 1000000007
    return h

def placed_counts(counts, capacity):
    # Place each distinct key once; the timed kernels update on every occurrence.
    slots = [None] * capacity
    total = 0
    for key, count in counts.items():
        slot = 0
        for ch in key:
            slot = (slot * 31 + ord(ch)) % capacity
        while slots[slot] is not None:
            slot = (slot + 1) % capacity
        slots[slot] = key
        total += (slot + 1) * count
    return total % 1000000007

def expected(task, n, seed):
    mod = 1000000007
    values = list(states(n, seed))
    if task == 'fannkuch-redux':
        assert n == 7
        return 228 * 100 + 16 + seed  # canonical checksum/max for width seven
    if task == 'fasta':
        return digest(''.join('a' if s < 41990 else 'c' if s < 69984 else 'g' if s < 97977 else 't' for s in values))
    if task == 'reverse-complement':
        seq = ''.join('ACGTMRWSYKVHDBN'[s % 15] for s in values)
        return digest(seq.translate(str.maketrans('ACGTMRWSYKVHDBN', 'TGCAKYWSRMBDHVN'))[::-1])
    if task == 'k-nucleotide':
        seq = ''.join('ACGT'[(s // 97) % 4] for s in values)
        counts = Counter(seq[i:i+k] for k in [1,2,3,4,6] for i in range(n-k+1))
        return placed_counts(counts, 8192)
    if task == 'word-frequency':
        return placed_counts(Counter(f'word{s % 4096}' for s in values), 16384)
    if task == 'hash-map':
        counts = Counter(s % 16384 for s in values)
        return sum((k+1)*v*v for k,v in counts.items()) % mod
    if task == 'record-sort':
        rows = sorted((s*n+i, i) for i,s in enumerate(values))
        return sum((i+1)*r[1] for i,r in enumerate(rows)) % mod
    if task == 'json-roundtrip':
        pairs = [[i,s] for i,s in enumerate(values)]
        return digest(json.dumps(pairs, separators=(',', ':')))
    if task == 'string-building':
        return digest(''.join(f'row:{s};' for s in values))
    if task == 'csv-aggregation':
        return sum((s % 64 + 1)*s + 1 for s in values) % mod
    if task == 'grid-dp':
        costs = list(states(n*n,seed));table = [[0]*n for _ in range(n)]
        for y in range(n):
            for x in range(n):
                predecessors = ([table[y-1][x]] if y else []) + ([table[y][x-1]] if x else [])
                table[y][x] = (min(predecessors) if predecessors else 0) + costs[y*n+x] % 100
        return sum((y*n+x+1)*table[y][x] for y in range(n) for x in range(n)) % mod
    if task == 'matrix-multiply':
        # Integer arithmetic in units of 1/16; independent of the peers' floats.
        v = list(states(2*n*n,seed))
        a = [[(v[2*(i*n+k)]//97)%16 for k in range(n)] for i in range(n)]
        b = [[(v[2*(k*n+j)+1]//97)%16 for j in range(n)] for k in range(n)]
        return sum((i*n+j+1)*sum(a[i][k]*b[k][j] for k in range(n)) for i in range(n) for j in range(n)) % mod
    raise ValueError(task)
