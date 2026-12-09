#!/usr/bin/env python3
"""Regenerate fixtures; common.h/common.rs contain the matching handwritten peers."""
import re
from pathlib import Path
D=Path(__file__).parent
PROGRAMS={}
PROGRAMS['fannkuch-redux']='''fn work(n: int, seed: int) -> int
    var perm: list[int] = [0] * n
    for i in range(n)
        perm[i] = i
    end
    var count: list[int] = [0] * n
    var maximum = 0
    var checksum = 0
    var parity = 1
    var r = n
    while True
        while r != 1
            count[r - 1] = r
            r -= 1
        end
        var p = perm.copy()
        var flips = 0
        while p[0] != 0
            let k = p[0]
            for j in range((k + 1) // 2)
                let tmp = p[j]
                p[j] = p[k - j]
                p[k - j] = tmp
            end
            flips += 1
        end
        maximum = max(maximum, flips)
        checksum += parity * flips
        parity = -parity
        while True
            if r == n
                return checksum * 100 + maximum + seed
            end
            let first = perm[0]
            for j in range(r)
                perm[j] = perm[j + 1]
            end
            perm[r] = first
            count[r] -= 1
            if count[r] > 0
                break
            end
            r += 1
        end
    end
    return 0
end
'''
PROGRAMS['fasta']='''fn work(n: int, seed: int) -> int
    var state = seed
    var chars: list[str] = []
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        var c = "t"
        if state < 41990
            c = "a"
        elif state < 69984
            c = "c"
        elif state < 97977
            c = "g"
        end
        chars.append(c)
    end
    let sequence = "".join(chars)
    var checksum = 0
    for ch in sequence
        checksum = (checksum * 31 + ord(ch)) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['reverse-complement']='''fn work(n: int, seed: int) -> int
    let alphabet = "ACGTMRWSYKVHDBN"
    let complement = "TGCAKYWSRMBDHVN"
    var state = seed
    var chars: list[str] = []
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        chars.append(alphabet[state % 15])
    end
    let sequence = "".join(chars)
    var output: list[str] = []
    for i in range(n - 1, -1, -1)
        let index = alphabet.find(sequence[i])
        output.append(complement[index])
    end
    let result = "".join(output)
    var checksum = 0
    for ch in result
        checksum = (checksum * 31 + ord(ch)) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['k-nucleotide']='''fn work(n: int, seed: int) -> int
    let alphabet = "ACGT"
    var chars: list[str] = []
    var state = seed
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        chars.append(alphabet[(state // 97) % 4])
    end
    let sequence = "".join(chars)
    var keys: list[str] = [""] * 8192
    var values: list[int] = [0] * 8192
    for k in [1, 2, 3, 4, 6]
        for i in range(n - k + 1)
            let key = sequence[i:i + k]
            var slot = 0
            for c in key
                slot = (slot * 31 + ord(c)) % 8192
            end
            while keys[slot] != "" and keys[slot] != key
                slot = (slot + 1) % 8192
            end
            if keys[slot] == ""
                keys[slot] = key
            end
            values[slot] += 1
        end
    end
    var checksum = 0
    for i in range(8192)
        checksum = (checksum + (i + 1) * values[i]) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['word-frequency']='''fn work(n: int, seed: int) -> int
    var state = seed
    var words: list[str] = []
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        words.append(f"word{state % 4096}")
    end
    let text = " ".join(words)
    var keys: list[str] = [""] * 16384
    var values: list[int] = [0] * 16384
    for key in text.split()
        var slot = 0
        for c in key
            slot = (slot * 31 + ord(c)) % 16384
        end
        while keys[slot] != "" and keys[slot] != key
            slot = (slot + 1) % 16384
        end
        if keys[slot] == ""
            keys[slot] = key
        end
        values[slot] += 1
    end
    var checksum = 0
    for i in range(16384)
        checksum = (checksum + (i + 1) * values[i]) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['hash-map']='''fn work(n: int, seed: int) -> int
    var keys: list[int] = [-1] * 32768
    var values: list[int] = [0] * 32768
    var state = seed
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        let key = state % 16384
        var slot = (key * 31 + key // 97) % 32768
        while keys[slot] != -1 and keys[slot] != key
            slot = (slot + 1) % 32768
        end
        keys[slot] = key
        values[slot] += 1
    end
    var checksum = 0
    state = seed
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        let key = state % 16384
        var slot = (key * 31 + key // 97) % 32768
        while keys[slot] != -1 and keys[slot] != key
            slot = (slot + 1) % 32768
        end
        checksum = (checksum + values[slot] * (key + 1)) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['matrix-multiply']='''fn work(n: int, seed: int) -> int
    var a: list[float] = [0.0] * (n * n)
    var b: list[float] = [0.0] * (n * n)
    var state = seed
    for i in range(n * n)
        state = (state * 3877 + 29573) % 139968
        a[i] = float((state // 97) % 16) / 16.0
        state = (state * 3877 + 29573) % 139968
        b[i] = float((state // 97) % 16) / 16.0
    end
    var c: list[float] = [0.0] * (n * n)
    for i in range(n)
        for j in range(n)
            var total = 0.0
            for k in range(n)
                total += a[i * n + k] * b[k * n + j]
            end
            c[i * n + j] = total
        end
    end
    var checksum = 0
    for i in range(n * n)
        checksum = (checksum + int(c[i] * 256.0) * (i + 1)) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['grid-dp']='''fn work(n: int, seed: int) -> int
    var costs: list[int] = [0] * (n * n)
    var state = seed
    for i in range(n * n)
        state = (state * 3877 + 29573) % 139968
        costs[i] = state % 100
    end
    var dp: list[int] = [0] * (n * n)
    for y in range(n)
        for x in range(n)
            let i = y * n + x
            if x == 0 and y == 0
                dp[i] = costs[i]
            elif x == 0
                dp[i] = dp[i - n] + costs[i]
            elif y == 0
                dp[i] = dp[i - 1] + costs[i]
            else
                dp[i] = min(dp[i - 1], dp[i - n]) + costs[i]
            end
        end
    end
    var checksum = 0
    for i in range(n * n)
        checksum = (checksum + dp[i] * (i + 1)) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['string-building']='''fn work(n: int, seed: int) -> int
    var parts: list[str] = []
    var state = seed
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        parts.append(f"row:{state};")
    end
    let text = "".join(parts)
    var checksum = 0
    for ch in text
        checksum = (checksum * 31 + ord(ch)) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['json-roundtrip']='''fn work(n: int, seed: int) -> int
    var parts: list[str] = []
    var state = seed
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        parts.append(f"[{i},{state}]")
    end
    let body = ",".join(parts)
    let text = f"[{body}]"
    var numbers: list[int] = [0] * (2 * n)
    var number_count = 0
    var value = 0
    var in_number = False
    for ch in text
        if ch >= "0" and ch <= "9"
            value = value * 10 + ord(ch) - 48
            in_number = True
        elif in_number
            numbers[number_count] = value
            number_count += 1
            value = 0
            in_number = False
        end
    end
    var encoded: list[str] = []
    for i in range(n)
        encoded.append(f"[{numbers[2 * i]},{numbers[2 * i + 1]}]")
    end
    let encoded_body = ",".join(encoded)
    let result = f"[{encoded_body}]"
    assert result == text
    var checksum = 0
    for ch in result
        checksum = (checksum * 31 + ord(ch)) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['csv-aggregation']='''fn work(n: int, seed: int) -> int
    var parts: list[str] = []
    var state = seed
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        parts.append(f"{state % 64},{state}\\n")
    end
    let text = "".join(parts)
    var sums: list[int] = [0] * 64
    var counts: list[int] = [0] * 64
    for row in text.splitlines()
        let fields = row.split(",")
        let group = int(fields[0])
        sums[group] += int(fields[1])
        counts[group] += 1
    end
    var checksum = 0
    for i in range(64)
        checksum = (checksum + (i + 1) * sums[i] + counts[i]) % 1000000007
    end
    return checksum
end
'''
PROGRAMS['record-sort']='''type Row(key: int, payload: int)

fn work(n: int, seed: int) -> int
    var rows: list[Row] = [Row(0, 0)] * n
    var state = seed
    for i in range(n)
        state = (state * 3877 + 29573) % 139968
        rows[i] = Row(state * n + i, i)
    end
    # Bottom-up heapsort, same comparisons and swaps in all languages.
    var start = n // 2 - 1
    var stop = n - 1
    while stop > 0
        var root = 0
        if start >= 0
            root = start
            start -= 1
        else
            let tmp = rows[stop]
            rows[stop] = rows[0]
            rows[0] = tmp
            stop -= 1
        end
        while root * 2 + 1 <= stop
            var child = root * 2 + 1
            if child + 1 <= stop and rows[child].key < rows[child + 1].key
                child += 1
            end
            if rows[root].key >= rows[child].key
                break
            end
            let tmp = rows[root]
            rows[root] = rows[child]
            rows[child] = tmp
            root = child
        end
    end
    var checksum = 0
    for i in range(n)
        checksum = (checksum + rows[i].payload * (i + 1)) % 1000000007
    end
    return checksum
end
'''
MAX_N={'fannkuch-redux':11,'matrix-multiply':2048,'grid-dp':8192,'hash-map':500000000}
TAIL='''let n = int(sys.argv[1])
let seed = int(sys.argv[2])
assert n >= 1 and seed >= 0 and seed < 139968
print(work(n, seed))
'''
def python(source):
    out=['# Generated from the matching ptl fixture by generate.py.', 'import sys']
    if 'type Row(' in source:out.append('from dataclasses import dataclass')
    for line in source.splitlines():
        if line.strip() == 'end': continue
        if line.startswith('type Row('):
            out += ['@dataclass(slots=True)', 'class Row:', '    key: int', '    payload: int']; continue
        line=re.sub(r'^(\s*)fn (.*)',r'\1def \2:',line)
        line=re.sub(r'^(\s*)(?:let|var) (\w+)(?:\s*:\s*[^=]+)?\s*=',r'\1\2 =',line)
        if re.match(r'^\s*(?:for|while|if|elif|else)\b',line): line+=':'
        out.append(line)
    return '\n'.join(out)+'\n'
def main():
    for name,source in PROGRAMS.items():
        limit=MAX_N.get(name,10000000)
        source=source.replace('state = (state * 3877 + 29573) % 139968','state = next_seed(state)')
        helper='fn next_seed(s: int) -> int\n    return (s * 3877 + 29573) % 139968\nend\n\n'
        full='# Common-algorithm benchmark; N and seed come from argv.\n'+helper+source+TAIL.replace('n >= 1 and seed',f'n >= 1 and n <= {limit} and seed')
        (D/(name+'.ptl')).write_text(full)
        (D/(name+'.py')).write_text(python(full))
        f=name.replace('-', '_')
        (D/(name+'.c')).write_text('#include "common.h"\nint main(int argc,char **argv){assert(argc==3);I n=strtoll(argv[1],0,10),seed=strtoll(argv[2],0,10);assert(n>=1&&n<='+str(limit)+'&&seed>=0&&seed<139968);printf("%lld\\n",(long long)'+f+'(n,seed));return 0;}\n')
        (D/(name+'.rs')).write_text('#![allow(dead_code)]\ninclude!("common.rs");\nfn main(){let args:Vec<String>=std::env::args().collect();assert_eq!(args.len(),3);let n:usize=args[1].parse().unwrap();let seed:i64=args[2].parse().unwrap();assert!(n>=1&&n<='+str(limit)+'&&seed>=0&&seed<139968);println!("{}",'+f+'(n,seed));}\n')
if __name__=='__main__': main()
