# PotatoLang (ptl) Yukon: tensors and ML

> NumPy names, shape-typed tensors, strict broadcasting, functional `grad`. No imports.

- `tensor[f32, (B, 784)]`: dtypes `f32` (default) `f64 i32 i64 bool`; a capitalized dim is bound per
  call, an int is fixed, `_` is any size. Ops use NumPy names (all: `potato spec --section builtins`);
  `x.sum(axis=0)` is `sum(x, axis=0)`; `axis=` also takes a dim name.
- Broadcast needs equal ranks (each dim pair equal or 1), a scalar, or a bias (rank 1, size of the
  other's last dim). Else X402. `potato check --shapes` prints every shape.
- Dtypes never mix silently (X403: `.astype(f32)`). The first op that makes NaN/Inf aborts (X406).
- `grad(f)` differentiates `f` by its first argument (tensor, record or tuple).
  `value_and_grad(f)(p, x, y)` gives `(loss, grads)`, `grads` shaped like `p`. Optimizers return new
  values: `sgd`, `adam_state`, `adam`, `clip_grad_norm`.
- Data: `load_npy save_npy load_csv load_json`, `batches(x, y, size=64, shuffle=True)`. Random seed 0
  unless `--seed N`.

```ptl
let x = tensor([[1.0, 2.0], [3.0, 4.0]])
print(x.shape, (x + tensor([10.0, 20.0])).sum(axis=0))    # (2, 2) tensor([24.0, 46.0], f32)
```

```ptl fail X402
let col = zeros(3, 1)
print(col + zeros(3))    # X402: write zeros(3)[:, None] or col[:, 0]
```

```ptl check
type Mlp(w1: tensor[f32, (784, H)], b1: tensor[f32, (H)], w2: tensor[f32, (H, 10)], b2: tensor[f32, (10)])

fn forward(p: Mlp, x: tensor[f32, (B, 784)]) -> tensor[f32, (B, 10)]
    return relu(x @ p.w1 + p.b1) @ p.w2 + p.b2
end

fn loss(p: Mlp, x: tensor[f32, (B, 784)], y: tensor[i64, (B)]) -> float
    return cross_entropy(forward(p, x), y)
end

let x = load_npy("train_x.npy")
let y = load_npy("train_y.npy")
var p = Mlp(randn(784, 128) * 0.01, zeros(128), randn(128, 10) * 0.01, zeros(10))
var st = adam_state(p)
for epoch in range(3)
    var total = 0.0
    for xb, yb in batches(x, y, size=64, shuffle=True)
        let l, g = value_and_grad(loss)(p, xb, yb)
        p, st = adam(p, g, st, lr=1e-3)
        total += l
    end
    print(f"epoch {epoch} loss {total:.4f}")
end

test "grads match finite differences"
    let p0 = Mlp(randn(784, 8) * 0.01, zeros(8), randn(8, 10) * 0.01, zeros(10))
    let xs = randn(4, 784)
    let ys = tensor([1, 0, 3, 9])
    assert_grad_close(lambda q: loss(q, xs, ys), p0)
end
```
