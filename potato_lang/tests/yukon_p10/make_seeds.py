"""Deterministic planted causes; no profiler-specific directives in the programs."""
from pathlib import Path
import json
root = Path(__file__).parent
cases = []
def seed(name, code, tier, cause, source):
    (root / (name + '.ptl')).write_text(source)
    cases.append(dict(name=name, code=code, tier=tier, cause=cause))
seed('01_dynamic_int', 'P800', 'jit', 'untyped values', '''fn tally(n: Any)
    var total = 0
    for i in range(n)
        total += i
    end
    return total
end
print(tally(2000000))
''')
seed('02_dynamic_float', 'P800', 'jit', 'untyped values', '''fn accumulate(x: Any, n: int)
    var total = 0.0
    for i in range(n)
        total += x
    end
    return total
end
print(accumulate(0.25, 2000000))
''')
for name, n, arg in [('03_list_growth', 9000, 'i'), ('04_list_growth', 12000, 'i * 2')]:
    seed(name, 'P803', 'jit', 'list growth', f'''fn grow(n: int)
    var xs = []
    for i in range(n)
        xs = xs + [{arg}]
    end
    return len(xs)
end
print(grow({n}))
''')
seed('05_shared_list', 'P801', 'vm', 'storage is shared', '''fn mutate()
    var xs = [0] * 100000
    for i in range(500)
        let snapshot = xs
        xs[0] = i
    end
    return xs[0]
end
print(mutate())
''')
seed('06_shared_tensor', 'P801', 'vm', 'storage is shared', '''fn mutate()
    var xs = zeros(512, 512)
    for i in range(1200)
        let snapshot = xs
        xs[0, 0] = float(i)
    end
    return xs[0, 0]
end
print(mutate())
''')
for name, n, dtype, size in [('07_unfused', 40, 'f32', 16777216), ('08_unfused', 30, 'f64', 8388608)]:
    seed(name, 'P802', 'jit', 'breaks expression fusion', f'''fn forward(a: tensor[{dtype}, (N)], b: tensor[{dtype}, (N)], c: tensor[{dtype}, (N)]) -> tensor[{dtype}, (N)]
    let product = b * c
    let preactivation = a + product
    return relu(preactivation)
end
let a = ones({size}, dtype={dtype})
let b = ones({size}, dtype={dtype})
let c = ones({size}, dtype={dtype})
var total = 0.0
for i in range({n})
    total += float(forward(a, b, c)[0])
end
print(total)
''')
seed('09_bounds', 'P804', 'vm', 'bounds checks kept', '''fn reduce()
    let xs = [3] * 2000000
    var total = 0
    for i in range(len(xs))
        total += xs[i]
    end
    return total
end
print(reduce())
''')
seed('10_noncontiguous', 'P805', 'vm', 'non-contiguous view', '''fn reshape_view()
    let x = ones(1024, 1024)
    let view = transpose(x)
    var total = 0.0
    for i in range(1200)
        let flat = reshape(view, (1048576,))
        total += float(flat[0])
    end
    return total
end
print(reshape_view())
''')
(root / 'seeds.json').write_text(json.dumps(cases, indent=2) + '\n')
