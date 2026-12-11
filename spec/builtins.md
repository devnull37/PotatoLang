# PotatoLang (ptl) Yukon: builtins

> Generated from `builtins.toml`. No imports are needed. Tensor entries are implemented by M3–M7.

## Functions

- `print(*xs: Any, sep: str | None=" ", end: str | None="\n") -> None` — Python print semantics (effect).
- `input(prompt: Any="") -> str` — Read one stdin line, preserving spaces; R210 at EOF (effect).
- `len(x: Sized) -> int` — Python len semantics (pure).
- `abs(x: int) -> int` · `abs(x: float) -> float` · `abs(x: tensor) -> tensor` — Python abs semantics (pure).
- `repr(x: Any) -> str` — Python repr semantics (pure).
- `ord(x: str) -> int` — Python ord semantics (pure).
- `chr(x: int) -> str` — Python chr semantics (pure).
- `reversed(x: Sequence[T]) -> list[T]` — Python reversed semantics (pure).
- `any(x: Iterable[bool]) -> bool` — Python any semantics (pure).
- `all(x: Iterable[bool]) -> bool` — Python all semantics (pure).
- `str(x: Any="") -> str` — Python str semantics (pure).
- `int() -> int` · `int(x: Any) -> int` · `int(x: str, base: int=10) -> int` — Python int semantics (pure).
- `float() -> float` · `float(x: Any) -> float` — Python float semantics (pure).
- `bool() -> bool` · `bool(x: Any) -> bool` — Python bool semantics (pure).
- `list() -> list[Any]` · `list(x: Iterable[T]) -> list[T]` — Python list semantics (pure).
- `dict() -> dict[Any, Any]` · `dict(x: MappingOrPairs[K, V]) -> dict[K, V]` · `dict(**values: V) -> dict[str, V]` — Python dict semantics (pure).
- `set() -> set[Any]` · `set(x: Iterable[T]) -> set[T]` — Python set semantics (pure).
- `tuple() -> tuple` · `tuple(x: Iterable[T]) -> tuple[T]` — Python tuple semantics (pure).
- `range(stop: int) -> range` · `range(start: int, stop: int, step: int=1) -> range` — Python range semantics (pure).
- `enumerate(iterable: Iterable[T], start: int=0) -> list[tuple[int, T]]` — Python enumerate semantics (pure).
- `zip(*xs: Iterable[Any], strict: bool=False) -> list[tuple]` — Python zip semantics (pure).
- `sorted(xs: Iterable[T], key: fn(T) -> Any | None=None, reverse: bool=False) -> list[T]` — Python sorted semantics (pure).
- `sum(xs: Iterable[int], start: int=0) -> int` · `sum(xs: Iterable[Number], start: Number=0) -> float` · `sum(xs: Iterable[list[T]], start: list[T]) -> list[T]` · `sum(xs: Iterable[tuple], start: tuple) -> tuple` · `sum(x: tensor, axis: int | str=None, keepdims: bool=False) -> Any` — Python sum semantics (pure).
- `min(first: T, second: T, *rest: T, key: fn(T) -> Any | None=None) -> T` · `min(*xs: Iterable[T], key: fn(T) -> Any | None=None, default: T=None) -> T` · `min(x: tensor, axis: int | str=None, keepdims: bool=False) -> Any` — Python min semantics (pure).
- `max(first: T, second: T, *rest: T, key: fn(T) -> Any | None=None) -> T` · `max(*xs: Iterable[T], key: fn(T) -> Any | None=None, default: T=None) -> T` · `max(x: tensor, axis: int | str=None, keepdims: bool=False) -> Any` — Python max semantics (pure).
- `round(number: int) -> int` · `round(number: float) -> int` · `round(number: int, ndigits: int) -> int` · `round(number: float, ndigits: int) -> float` — Python round semantics (pure).
- `divmod(a: int, b: int) -> tuple[int, int]` · `divmod(a: float, b: float) -> tuple[float, float]` · `divmod(a: int, b: float) -> tuple[float, float]` · `divmod(a: float, b: int) -> tuple[float, float]` — Python divmod semantics (pure).
- `pow(base: int, exp: int) -> Number` · `pow(base: float, exp: Number) -> float` · `pow(base: int, exp: int, mod: int) -> int` · `pow(base: int, exp: float) -> float` — Python pow semantics (pure).
- `map(f: fn(Any) -> Any, *xs: Iterable[Any]) -> list[Any]` — Python map semantics (pure).
- `filter(f: fn(T) -> bool, xs: Iterable[T]) -> list[T]` · `filter(f: None, xs: Iterable[T]) -> list[T]` — Python filter semantics (pure).
- `isinstance(x: Any, type: type) -> bool` — Python isinstance semantics (pure).
- `exit(code: int=0) -> None` — Python exit semantics (effect).
- `tensor(data: list, dtype: dtype=None) -> tensor` — Yukon tensor operation; shape rule: Construct (pure).
- `zeros(*shape: int, dtype: dtype=f32) -> tensor` — Yukon tensor operation; shape rule: Construct (pure).
- `ones(*shape: int, dtype: dtype=f32) -> tensor` — Yukon tensor operation; shape rule: Construct (pure).
- `full(shape: tuple[int, ...], fill_value: Number, dtype: dtype=f32) -> tensor` — Yukon tensor operation; shape rule: Construct (pure).
- `arange(start: Number, stop: Number=None, step: Number=1, dtype: dtype=None) -> tensor` — Yukon tensor operation; shape rule: Construct (pure).
- `linspace(start: Number, stop: Number, num: Number=50, dtype: dtype=f32) -> tensor` — Yukon tensor operation; shape rule: Construct (pure).
- `randn(*shape: int, dtype: dtype=f32) -> tensor` — Yukon tensor operation; shape rule: Construct (effect).
- `rand(*shape: int, dtype: dtype=f32) -> tensor` — Yukon tensor operation; shape rule: Construct (effect).
- `randint(low: int, high: int, shape: tuple[int, ...], dtype: dtype=i64) -> tensor` — Yukon tensor operation; shape rule: Construct (effect).
- `eye(n: Number, m: Number=None, dtype: dtype=f32) -> tensor` — Yukon tensor operation; shape rule: Construct (pure).
- `exp(x: tensor) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `log(x: tensor) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `sqrt(x: tensor) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `tanh(x: tensor) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `sigmoid(x: tensor) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `relu(x: tensor) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `gelu(x: tensor) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `maximum(x: tensor, y: tensor) -> tensor` · `maximum(x: tensor, y: Number) -> tensor` · `maximum(x: Number, y: tensor) -> tensor` — Yukon tensor operation; shape rule: Broadcast (pure).
- `minimum(x: tensor, y: tensor) -> tensor` · `minimum(x: tensor, y: Number) -> tensor` · `minimum(x: Number, y: tensor) -> tensor` — Yukon tensor operation; shape rule: Broadcast (pure).
- `where(condition: tensor[bool] | bool, x: tensor | Number, y: tensor | Number) -> tensor` — Yukon tensor operation; shape rule: Broadcast (pure).
- `clip(x: tensor, lo: Number, hi: Number) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `mean(x: tensor, axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `argmax(x: tensor, axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `argmin(x: tensor, axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `prod(x: tensor, axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `std(x: tensor, axis: int | str=None, keepdims: bool=False, ddof: int=0) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `var(x: tensor, axis: int | str=None, keepdims: bool=False, ddof: int=0) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `reshape(x: tensor, shape: tuple[int, ...]) -> tensor` — Yukon tensor operation; shape rule: Reshape (pure).
- `transpose(x: tensor, axes: tuple[int, ...]=None) -> tensor` — Yukon tensor operation; shape rule: Transpose (pure).
- `concatenate(xs: list[tensor], axis: int | str=0) -> tensor` — Yukon tensor operation; shape rule: Concatenate (pure).
- `stack(xs: list[tensor], axis: int | str=0) -> tensor` — Yukon tensor operation; shape rule: Stack (pure).
- `squeeze(x: tensor, axis: int | str=None) -> tensor` — Yukon tensor operation; shape rule: Squeeze (pure).
- `expand_dims(x: tensor, axis: int | str) -> tensor` — Yukon tensor operation; shape rule: ExpandDims (pure).
- `rearrange(x: tensor, pattern: str) -> tensor` — Yukon tensor operation; shape rule: Rearrange (pure).
- `softmax(x: tensor, axis: int | str=-1) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `log_softmax(x: tensor, axis: int | str=-1) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `logsumexp(x: tensor, axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `cross_entropy(logits: tensor, labels: tensor) -> float` — Yukon tensor operation; shape rule: Scalar (pure).
- `mse(pred: tensor, target: tensor) -> float` — Yukon tensor operation; shape rule: Scalar (pure).
- `one_hot(x: tensor, classes: int) -> tensor` — Yukon tensor operation; shape rule: OneHot (pure).
- `grad(f: fn(T) -> float) -> fn(T) -> T` · `grad(f: fn(T) -> float, x: T) -> T` — Differentiate a scalar loss with respect to its first tensor, record or tuple argument (pure).
- `value_and_grad(f: fn(T) -> float) -> fn(T) -> tuple[float, T]` — Return a scalar loss and a gradient tree with the same type as its first argument (pure).
- `assert_grad_close(f: fn(T) -> float, x: T, rtol: float=1e-6, atol: float=1e-8) -> None` — Check all parameter gradients against central finite differences (pure).
- `sgd(p: T, g: T, lr: float=0.1) -> T` — Functional SGD preserving the parameter tree (pure).
- `adam(p: T, g: T, state: Any, lr: float=1e-3, beta1: float=0.9, beta2: float=0.999, eps: float=1e-8) -> tuple[T, Any]` — Functional Adam with bias correction and persistent moment state (pure).
- `adam_state(p: T) -> Any` — Initialize Adam moments with the parameter tree (pure).
- `clip_grad_norm(g: T, max_norm: float) -> T` — Clip the global L2 gradient norm preserving its tree (pure).
- `load_npy(path: str) -> tensor` — Yukon tensor operation; shape rule: Load (effect).
- `save_npy(path: str, x: tensor) -> None` — Yukon tensor operation; shape rule: Load (effect).
- `load_csv(path: str, dtype: dtype=f32) -> tensor` — Yukon tensor operation; shape rule: Load (effect).
- `load_json(path: str) -> Any` — Yukon tensor operation; shape rule: Load (effect).
- `batches(x: tensor, y: tensor, size: int=64, shuffle: bool=True) -> list[tuple[tensor, tensor]]` — Aligned minibatches, including the final short batch, using the shared Philox stream (effect).
- `linear(x: tensor, weight: tensor, bias: tensor=None) -> tensor` — Tensor/ML API; shape constraints and implementation owned by M3–M7 (pure).
- `layer_norm(x: tensor, weight: tensor=None, bias: tensor=None, eps: float=1e-5) -> tensor` — Normalize the last axis with population variance and optional per-feature affine transform (pure).
- `dropout(x: tensor, p: float, train: bool=True) -> tensor` — Inverted dropout on the shared Philox stream; eval consumes no randomness (effect).
- `embedding(weight: tensor, indices: tensor[i64]) -> tensor` — Gather vocabulary rows; repeated indices accumulate weight gradients (pure).
- `attention(q: tensor, k: tensor, v: tensor, mask: tensor=None) -> tensor` — Fused scaled dot-product attention; bool True allows keys; float mask is additive (pure).
- `conv2d(x: tensor, weight: tensor, bias: tensor=None, stride: int=1, padding: int=0) -> tensor` — NHWC cross-correlation with HWIO weights, symmetric zero padding, and VJPs (pure).
- `max_pool2d(x: tensor, kernel: int, stride: int=None) -> tensor` — NHWC max pooling; first maximum wins ties; overlapping VJPs accumulate (pure).
- `astype(x: tensor, dtype: dtype) -> tensor` — Yukon tensor operation; shape rule: Cast (pure).
- `matmul(x: tensor, y: tensor) -> tensor` — Yukon tensor operation; shape rule: Matmul (pure).
- `item(x: tensor) -> Any` — Yukon tensor operation; shape rule: Scalar (pure).
- `tolist(x: tensor) -> Any` — Yukon tensor operation; shape rule: Preserve (pure).
- `copy(x: tensor) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `f32: dtype` — Tensor dtype constant (pure).
- `f64: dtype` — Tensor dtype constant (pure).
- `i32: dtype` — Tensor dtype constant (pure).
- `i64: dtype` — Tensor dtype constant (pure).
- `append_file(path: str, s: str) -> None` — Append text to a file, creating it if needed (open(path, "a")) (effect).

## Yukon extras

- `parse_int(s: str) -> int | None` — Parse an i64 or return None on invalid/out-of-range text (pure).
- `parse_float(s: str) -> float | None` — Parse a float or return None on invalid/non-finite text; explicit inf is allowed (pure).
- `read_all() -> str` — Read all remaining stdin (effect).
- `read_lines() -> list[str]` — Read remaining stdin as lines without newline endings (effect).
- `clear() -> None` — Emit the terminal clear-screen escape (effect).
- `draw potato() -> None` — Print Spud, the PotatoLang mascot (effect).
- `read_file(path: str) -> str` — Read a UTF-8 file; R218 on I/O failure (effect).
- `write_file(path: str, s: str) -> None` — Write UTF-8 text; R218 on I/O failure (effect).
- `fail(msg: str) -> None` — Abort with R216 and the supplied message (effect).
- `potato() -> str` — Choose a potato variety from the shared Philox stream (effect).
- `potato_fact() -> str` — Choose a potato fact from the shared Philox stream (effect).
- `spud() -> str` — Return the potato emoji (pure).

## math

- `math.sqrt(x: int) -> float` · `math.sqrt(x: float) -> float` — Python math.sqrt semantics (pure).
- `math.exp(x: int) -> float` · `math.exp(x: float) -> float` — Python math.exp semantics (pure).
- `math.log2(x: int) -> float` · `math.log2(x: float) -> float` — Python math.log2 semantics (pure).
- `math.log10(x: int) -> float` · `math.log10(x: float) -> float` — Python math.log10 semantics (pure).
- `math.sin(x: int) -> float` · `math.sin(x: float) -> float` — Python math.sin semantics (pure).
- `math.cos(x: int) -> float` · `math.cos(x: float) -> float` — Python math.cos semantics (pure).
- `math.tan(x: int) -> float` · `math.tan(x: float) -> float` — Python math.tan semantics (pure).
- `math.floor(x: int) -> int` · `math.floor(x: float) -> int` — Python math.floor semantics (pure).
- `math.ceil(x: int) -> int` · `math.ceil(x: float) -> int` — Python math.ceil semantics (pure).
- `math.log(x: int, base: int=None) -> float` · `math.log(x: float, base: float=None) -> float` — Python math.log semantics (pure).
- `math.atan2(y: int, x: int) -> float` · `math.atan2(y: float, x: float) -> float` — Python math.atan2 semantics (pure).
- `math.gcd(*xs: int) -> int` · `math.gcd(*xs: float) -> int` — Python math.gcd semantics (pure).
- `math.hypot(*xs: int) -> float` · `math.hypot(*xs: float) -> float` — Python math.hypot semantics (pure).
- `math.isclose(a: Number, b: Number, rel_tol: float=1e-9, abs_tol: float=0.0) -> bool` — Python math.isclose semantics (pure).
- `math.pi: float` — Python math constant (pure).
- `math.inf: float` — Python math constant (pure).

## random

- `random.seed(a: int=0, version: int=2) -> None` — Reset the shared Philox stream (default seed 0) (effect).
- `random.random() -> float` — Uniform [0,1) from Philox; CPython MT19937 sequences differ (effect).
- `random.randint(a: int, b: int) -> int` · `random.randint(a: float, b: float) -> int` — Python random.randint semantics (effect).
- `random.uniform(a: int, b: int) -> float` · `random.uniform(a: float, b: float) -> float` — Python random.uniform semantics (effect).
- `random.gauss(mu: float=0.0, sigma: float=1.0) -> float` — Python random.gauss semantics (effect).
- `random.choice(seq: Sequence[T]) -> T` — Python random.choice semantics (effect).
- `random.sample(population: Sequence[T], k: int, counts: Iterable[int] | None=None) -> list[T]` — Python random.sample semantics (effect).
- `random.shuffle(x: list[T]) -> None` — Shuffle a var list in place using the shared Philox stream (mutates).

## json

- `json.loads(s: str) -> Any` — Python json.loads semantics (pure).
- `json.dumps(x: Any, ensure_ascii: bool=True, sort_keys: bool=False, indent: int | str | None=None, separators: tuple[str, str] | None=None, allow_nan: bool=True) -> str` — Python json.dumps semantics (pure).
- `json.load(path: str) -> Any` — Read a JSON file (json.loads of the file text) (effect).
- `json.dump(x: Any, path: str, ensure_ascii: bool=True, sort_keys: bool=False, indent: int | str | None=None, allow_nan: bool=True) -> None` — Write x as JSON to a file path (Python takes a file object) (effect).

## time

- `time.time() -> float` — Python time.time semantics (effect).
- `time.perf_counter() -> float` — Python time.perf_counter semantics (effect).
- `time.sleep(seconds: int) -> None` · `time.sleep(seconds: float) -> None` — Python time.sleep semantics (effect).
- `time.strftime(format: str, t: float | None=None) -> str` — Format epoch seconds t (default now) in UTC; %Y %m %d %H %M %S %f %y %b %B %a %A %p %I %j %F %T %% (effect).

## str

- `str.upper() -> str` — Python str.upper semantics (pure).
- `str.lower() -> str` — Python str.lower semantics (pure).
- `str.isdigit() -> bool` — Python str.isdigit semantics (pure).
- `str.isalpha() -> bool` — Python str.isalpha semantics (pure).
- `str.isalnum() -> bool` — Python str.isalnum semantics (pure).
- `str.isspace() -> bool` — Python str.isspace semantics (pure).
- `str.isupper() -> bool` — Python str.isupper semantics (pure).
- `str.islower() -> bool` — Python str.islower semantics (pure).
- `str.title() -> str` — Python str.title semantics (pure).
- `str.capitalize() -> str` — Python str.capitalize semantics (pure).
- `str.strip(chars: str | None=None) -> str` — Python str.strip semantics (pure).
- `str.lstrip(chars: str | None=None) -> str` — Python str.lstrip semantics (pure).
- `str.rstrip(chars: str | None=None) -> str` — Python str.rstrip semantics (pure).
- `str.split(sep: str | None=None, maxsplit: int=-1) -> list[str]` — Python str.split semantics (pure).
- `str.splitlines(keepends: bool=False) -> list[str]` — Python str.splitlines semantics (pure).
- `str.join(xs: Iterable[str]) -> str` — Python str.join semantics (pure).
- `str.replace(old: str, new: str, count: int=-1) -> str` — Python str.replace semantics (pure).
- `str.startswith(sub: str | tuple[str, ...], start: int=0, end: int | None=None) -> bool` — Python str.startswith semantics (pure).
- `str.endswith(sub: str | tuple[str, ...], start: int=0, end: int | None=None) -> bool` — Python str.endswith semantics (pure).
- `str.find(sub: str | tuple[str, ...], start: int=0, end: int | None=None) -> int` — Python str.find semantics (pure).
- `str.rfind(sub: str | tuple[str, ...], start: int=0, end: int | None=None) -> int` — Python str.rfind semantics (pure).
- `str.index(sub: str | tuple[str, ...], start: int=0, end: int | None=None) -> int` — Python str.index semantics (pure).
- `str.count(sub: str | tuple[str, ...], start: int=0, end: int | None=None) -> int` — Python str.count semantics (pure).
- `str.zfill(width: int) -> str` — Python str.zfill semantics (pure).
- `str.center(width: int, fillchar: str=" ") -> str` — Python str.center semantics (pure).
- `str.ljust(width: int, fillchar: str=" ") -> str` — Python str.ljust semantics (pure).
- `str.rjust(width: int, fillchar: str=" ") -> str` — Python str.rjust semantics (pure).
- `str.partition(sep: str) -> tuple[str, str, str]` — Python str.partition semantics (pure).
- `str.rsplit(sep: str | None=None, maxsplit: int=-1) -> list[str]` — Python str.rsplit semantics (pure).
- `str.isnumeric() -> bool` — Python str.isnumeric semantics (pure).
- `str.isdecimal() -> bool` — Python str.isdecimal semantics (pure).
- `str.removeprefix(prefix: str) -> str` — Python str.removeprefix semantics (pure).
- `str.removesuffix(suffix: str) -> str` — Python str.removesuffix semantics (pure).
- `str.format(*args: Any, **kwargs: Any) -> str` — Python str.format: {}, {0}, {name}, !r/!s and format specs (pure).

## list

- `list.append(x: T) -> None` — Python list.append semantics (mutates).
- `list.extend(x: Iterable[T]) -> None` — Python list.extend semantics (mutates).
- `list.remove(x: T) -> None` — Python list.remove semantics (mutates).
- `list.insert(index: int, x: T) -> None` — Python list.insert semantics (mutates).
- `list.pop(index: int=-1) -> T` — Python list.pop semantics (mutates).
- `list.index(x: T, start: int=0, stop: int | None=None) -> int` — Python list.index semantics (pure).
- `list.count(x: T) -> int` — Python list.count semantics (pure).
- `list.sort(key: fn(T) -> Any | None=None, reverse: bool=False) -> None` — Python list.sort semantics (mutates).
- `list.reverse() -> None` — Python list.reverse semantics (mutates).
- `list.clear() -> None` — Emit the terminal clear-screen escape (mutates).
- `list.copy() -> list[T]` — Python list.copy semantics (pure).
- `list.heapify() -> None` — heapq.heapify: rearrange the list into a min-heap, in place (mutates).
- `list.heappush(item: T) -> None` — heapq.heappush: add an item to the heap, in place (O(log n)) (mutates).
- `list.heappop() -> T` — heapq.heappop: remove and return the smallest item (R205 on an empty heap) (mutates).
- `list.heappushpop(item: T) -> T` — heapq.heappushpop: push, then pop the smallest item (mutates).
- `list.heapreplace(item: T) -> T` — heapq.heapreplace: pop the smallest item, then push (R205 on an empty heap) (mutates).
- `list.insort_left(x: T, lo: int=0, hi: int | None=None, key: fn(T) -> Any=None) -> None` — bisect.insort_left: insert x into the sorted list, in place (left of equal items) (mutates).
- `list.insort_right(x: T, lo: int=0, hi: int | None=None, key: fn(T) -> Any=None) -> None` — bisect.insort_right: insert x into the sorted list, in place (right of equal items) (mutates).

## tuple

- `tuple.index(x: T, start: int=0, stop: int | None=None) -> int` — Python tuple.index semantics (pure).
- `tuple.count(x: T) -> int` — Python tuple.count semantics (pure).

## dict

- `dict.get(key: K, default: V=None) -> V | None` — Python dict.get semantics (pure).
- `dict.keys() -> list[K]` — Python dict.keys semantics (pure).
- `dict.values() -> list[V]` — Python dict.values semantics (pure).
- `dict.items() -> list[tuple[K, V]]` — Python dict.items semantics (pure).
- `dict.copy() -> dict[K, V]` — Python dict.copy semantics (pure).
- `dict.clear() -> None` — Emit the terminal clear-screen escape (mutates).
- `dict.pop(key: K, default: V=None) -> V` — Python dict.pop semantics (mutates).
- `dict.setdefault(key: K, default: V=None) -> V` — Python dict.setdefault semantics (mutates).
- `dict.update(other: MappingOrPairs[K, V]) -> None` — Python dict.update semantics (mutates).
- `dict.most_common(n: int | None=None) -> list[tuple[K, V]]` — collections.Counter.most_common: (key, count) pairs, largest first (pure).

## set

- `set.add(x: T) -> None` — Python set.add semantics (mutates).
- `set.remove(x: T) -> None` — Python set.remove semantics (mutates).
- `set.discard(x: T) -> None` — Python set.discard semantics (mutates).
- `set.union(*xs: Iterable[T]) -> set[T]` — Python set.union semantics (pure).
- `set.intersection(*xs: Iterable[T]) -> set[T]` — Python set.intersection semantics (pure).
- `set.difference(*xs: Iterable[T]) -> set[T]` — Python set.difference semantics (pure).

## tensor

- `exp() -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `log() -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `sqrt() -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `tanh() -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `sigmoid() -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `relu() -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `gelu() -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `abs() -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `maximum(y: tensor) -> tensor` — Yukon tensor operation; shape rule: Broadcast (pure).
- `minimum(y: tensor) -> tensor` — Yukon tensor operation; shape rule: Broadcast (pure).
- `clip(lo: Number, hi: Number) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `sum(axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `mean(axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `max(axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `min(axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `argmax(axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `argmin(axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `prod(axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `logsumexp(axis: int | str=None, keepdims: bool=False) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `std(axis: int | str=None, keepdims: bool=False, ddof: int=0) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `var(axis: int | str=None, keepdims: bool=False, ddof: int=0) -> Any` — Yukon tensor operation; shape rule: Reduce (pure).
- `reshape(shape: tuple[int, ...]) -> tensor` — Yukon tensor operation; shape rule: Reshape (pure).
- `transpose(axes: tuple[int, ...]=None) -> tensor` — Yukon tensor operation; shape rule: Transpose (pure).
- `squeeze(axis: int | str=None) -> tensor` — Yukon tensor operation; shape rule: Squeeze (pure).
- `expand_dims(axis: int | str) -> tensor` — Yukon tensor operation; shape rule: ExpandDims (pure).
- `rearrange(pattern: str) -> tensor` — Yukon tensor operation; shape rule: Rearrange (pure).
- `softmax(axis: int | str=-1) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `log_softmax(axis: int | str=-1) -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).
- `one_hot(classes: int) -> tensor` — Yukon tensor operation; shape rule: OneHot (pure).
- `astype(dtype: dtype) -> tensor` — Yukon tensor operation; shape rule: Cast (pure).
- `matmul(y: tensor) -> tensor` — Yukon tensor operation; shape rule: Matmul (pure).
- `item() -> Any` — Yukon tensor operation; shape rule: Scalar (pure).
- `tolist() -> Any` — Yukon tensor operation; shape rule: Preserve (pure).
- `copy() -> tensor` — Yukon tensor operation; shape rule: Preserve (pure).

## Checks

- `fails(expr: Any, code: str="") -> bool` — Catch an expected runtime fault inside a test (effect).
- `assert_close(a: Any, b: Any, rtol: float=1e-5, atol: float=1e-8) -> None` — Assert scalar or tensor values within a tolerance (effect).

## csv

- `csv.loads(s: str, delimiter: str=",") -> list[list[str]]` — Parse CSV text into rows of str (pure).
- `csv.dumps(rows: Any, delimiter: str=",") -> str` — Rows (lists of values) to CSV text; "\n" line ends, None is empty (pure).
- `csv.read(path: str, delimiter: str=",") -> list[list[str]]` — Read a CSV file into rows of str (csv.reader) (effect).
- `csv.read_dicts(path: str, delimiter: str=",") -> list[dict[str, Any]]` — Read a CSV file with a header row into dicts of str (csv.DictReader) (effect).
- `csv.write(path: str, rows: Any, delimiter: str=",") -> None` — Write rows (lists of values) to a CSV file (csv.writer) (effect).
- `csv.write_dicts(path: str, rows: Any, fieldnames: Any=None, delimiter: str=",") -> None` — Write dicts to a CSV file with a header row (csv.DictWriter); fieldnames default to the keys in order (effect).
- `csv.loads_dicts(s: str, delimiter: str=",") -> list[dict[str, Any]]` — Parse CSV text with a header row into dicts of str (csv.DictReader over text) (pure).

## os

- `os.listdir(path: str=".") -> list[str]` — File and directory names in a directory, sorted (effect).
- `os.getcwd() -> str` — Current directory (effect).
- `os.makedirs(path: str) -> None` — Create a directory and its parents; no error if it exists (exist_ok=True) (effect).
- `os.remove(path: str) -> None` — Delete a file or an empty directory (effect).
- `os.rename(src: str, dst: str) -> None` — Move or rename a file (effect).
- `os.getenv(key: str, default: Any=None) -> Any` — Environment variable, or default (None) when unset (effect).
- `os.environ: dict[str, str]` — Environment variables (a snapshot dict) (effect).
- `os.path.exists(path: str) -> bool` — True if the path exists (effect).
- `os.path.isfile(path: str) -> bool` — True if the path is a file (effect).
- `os.path.isdir(path: str) -> bool` — True if the path is a directory (effect).
- `os.path.getsize(path: str) -> int` — File size in bytes (effect).
- `os.path.join(*parts: str) -> str` — Join path parts with "/"; an absolute part restarts the path (pure).
- `os.path.basename(path: str) -> str` — Last path component (pure).
- `os.path.dirname(path: str) -> str` — Everything before the last path component (pure).
- `os.path.splitext(path: str) -> tuple[str, str]` — Split into (root, ".ext") (pure).
- `os.walk(path: str=".") -> list[list[Any]]` — Materialized depth-first rows of [root, dirs, files], with each names list sorted (effect).

## sys

- `sys.argv: list[str]` — Script path, then the arguments after it on the command line (pure).

## glob

- `glob.glob(pattern: str, recursive: bool=False) -> list[str]` — Sorted paths matching * ? [abc]; ** needs recursive=True (effect).

## re

- `re.match(pattern: str, string: str) -> str | None` — Matched text if the pattern matches at the start, else None (Rust regex syntax: no lookaround or backreferences) (pure).
- `re.search(pattern: str, string: str) -> str | None` — First matched text anywhere, else None (pure).
- `re.fullmatch(pattern: str, string: str) -> str | None` — Matched text if the whole string matches, else None (pure).
- `re.groups(pattern: str, string: str) -> list[str | None] | None` — Capture groups 1..n of the first match (m.groups()), or None (pure).
- `re.groupdict(pattern: str, string: str) -> dict[str, Any] | None` — Named groups of the first match (m.groupdict()), or None (pure).
- `re.findall(pattern: str, string: str) -> list[Any]` — All matches: list of str, of the group if there is one group, else of tuples of groups (pure).
- `re.sub(pattern: str, repl: str, string: str, count: int=0) -> str` — Replace matches; repl may use \1 and \g<name>; count 0 replaces all (pure).
- `re.split(pattern: str, string: str, maxsplit: int=0) -> list[Any]` — Split at matches; capture groups are included in the result (pure).
- `re.escape(pattern: str) -> str` — Escape regex metacharacters (pure).

## requests

- `requests.get(url: str, headers: Any=None, params: Any=None, timeout: float=30.0) -> dict[str, Any]` — HTTP GET; returns a dict with status_code, ok, text, headers, url. Non-2xx does not abort; network failure does (R218) (effect).
- `requests.head(url: str, headers: Any=None, params: Any=None, timeout: float=30.0) -> dict[str, Any]` — HTTP HEAD; returns a dict with status_code, ok, text, headers, url. Non-2xx does not abort; network failure does (R218) (effect).
- `requests.delete(url: str, headers: Any=None, params: Any=None, timeout: float=30.0) -> dict[str, Any]` — HTTP DELETE; returns a dict with status_code, ok, text, headers, url. Non-2xx does not abort; network failure does (R218) (effect).
- `requests.post(url: str, data: Any=None, json: Any=None, headers: Any=None, params: Any=None, timeout: float=30.0) -> dict[str, Any]` — HTTP POST; json= sends a JSON body, data= a str body or a dict as a form; returns a dict with status_code, ok, text, headers, url (effect).
- `requests.put(url: str, data: Any=None, json: Any=None, headers: Any=None, params: Any=None, timeout: float=30.0) -> dict[str, Any]` — HTTP PUT; json= sends a JSON body, data= a str body or a dict as a form; returns a dict with status_code, ok, text, headers, url (effect).
- `requests.patch(url: str, data: Any=None, json: Any=None, headers: Any=None, params: Any=None, timeout: float=30.0) -> dict[str, Any]` — HTTP PATCH; json= sends a JSON body, data= a str body or a dict as a form; returns a dict with status_code, ok, text, headers, url (effect).

## subprocess

- `subprocess.run(args: Any, input: str | None=None, cwd: str | None=None, shell: bool=False, timeout: float | None=None, env: Any=None) -> dict[str, Any]` — Run a command (list of str, or one str with shell=True); returns a dict with returncode, stdout, stderr (text); a nonzero exit does not abort (effect).

## datetime

- `datetime.now() -> str` — Current UTC time as ISO text "YYYY-MM-DDTHH:MM:SS" (datetimes are ISO str) (effect).
- `datetime.utcnow() -> str` — Same as datetime.now() (effect).
- `datetime.today() -> str` — Current UTC date as "YYYY-MM-DD" (effect).
- `datetime.fromtimestamp(ts: Number) -> str` — Epoch seconds to ISO text (UTC) (pure).
- `datetime.timestamp(dt: str) -> float` — ISO text to epoch seconds (a date or time zone offset is accepted) (pure).
- `datetime.fromisoformat(s: str) -> str` — Validate ISO text and normalise it to UTC (pure).
- `datetime.strftime(dt: str, format: str) -> str` — Format ISO text with strftime directives (pure).
- `datetime.strptime(s: str, format: str) -> str` — Parse text with strptime directives into ISO text (pure).
- `datetime.weekday(dt: str) -> int` — Day of week, Monday is 0 (pure).
- `datetime.add(dt: str, weeks: Number=0, days: Number=0, hours: Number=0, minutes: Number=0, seconds: Number=0) -> str` — ISO text plus a time span (dt + timedelta(...)) (pure).
- `datetime.diff(a: str, b: str) -> float` — Seconds from b to a ((a - b).total_seconds()) (pure).
- `datetime.date(year: int, month: int, day: int) -> str` — A date as ISO text "YYYY-MM-DD" (dates are ISO str; R218 for an invalid date) (pure).
- `datetime.date_fromisoformat(s: str) -> str` — Validate "YYYY-MM-DD" text (date.fromisoformat) (pure).
- `datetime.isoformat(dt: str) -> str` — A date or datetime in its ISO form (d.isoformat()) (pure).
- `datetime.year(dt: str) -> int` — The year of a date or datetime (d.year) (pure).
- `datetime.month(dt: str) -> int` — The month of a date or datetime (d.month) (pure).
- `datetime.day(dt: str) -> int` — The day of a date or datetime (d.day) (pure).
- `datetime.hour(dt: str) -> int` — The hour of a date or datetime (d.hour) (pure).
- `datetime.minute(dt: str) -> int` — The minute of a date or datetime (d.minute) (pure).
- `datetime.second(dt: str) -> int` — The second of a date or datetime (d.second) (pure).
- `datetime.microsecond(dt: str) -> int` — The microsecond of a date or datetime (d.microsecond) (pure).
- `datetime.isoweekday(dt: str) -> int` — Day of week, Monday is 1 (pure).
- `datetime.toordinal(dt: str) -> int` — Proleptic Gregorian ordinal (0001-01-01 is 1) (pure).
- `datetime.shift(dt: str, micros: int) -> str` — A date plus whole days of a span, or a datetime plus the span (d + timedelta) (pure).
- `datetime.diff_us(a: str, b: str) -> int` — Microseconds from b to a (a - b as a timedelta) (pure).
- `datetime.td_micros(days: Number=0, seconds: Number=0, microseconds: Number=0, milliseconds: Number=0, minutes: Number=0, hours: Number=0, weeks: Number=0) -> int` — A timedelta's length in microseconds (rounded half to even, like Python) (pure).
- `datetime.td_parts(micros: int) -> tuple[int, int, int]` — Microseconds as Python's normalized (days, seconds, microseconds) (pure).

## plot

- `plot.sparkline(ys: Iterable[Number]) -> str` — One line of block characters scaled between min and max (pure).
- `plot.bar(data: Any, width: int=40) -> str` — Terminal bar chart, one line per entry; data is a dict label->number or a list of numbers (pure).
- `plot.line(ys: Iterable[Number], path: str, xs: Any=None, title: str="", width: int=640, height: int=360) -> None` — Write a line plot to a .svg or .png file (PNG has no text) (effect).

## Python

- `py_import(name: str) -> Any` — Import a Python module (libpython loaded at run time); `import py "numpy" as np` is sugar for this (effect).
- `py_eval(source: str) -> Any` — Evaluate one Python expression (or run statements and return their globals dict); e.g. a lambda to pass to Python (effect).

## Threads

- `spawn(f: Any, *args: Any) -> Any` — W-THREAD: run f(args) on a new isolated thread; returns a handle, h.join() gives the result or re-raises its fault (R220). Arguments are moved or copied. Sugar: `spawn f(args)` (effect).
- `chan() -> tuple[Any, Any]` — W-THREAD: a channel; returns (send, recv) ends. tx.send(v), tx.close(), rx.recv() (None once closed and empty), rx.try_recv() (effect).
- `par_map(f: fn(Any) -> Any, xs: Iterable[Any]) -> list[Any]` — W-THREAD: map(f, xs) on isolated threads (at most PTL_THREADS); the result order is the order of xs. A fault in f is re-raised (R220) for the lowest failing index. Also `par_for i in xs` (effect).

## hashlib

- `hashlib.md5(string: str) -> str` — MD5 hex digest of UTF-8 text (pure).
- `hashlib.sha1(string: str) -> str` — SHA-1 hex digest of UTF-8 text (pure).
- `hashlib.sha256(string: str) -> str` — SHA-256 hex digest of UTF-8 text (pure).
- `hashlib.sha512(string: str) -> str` — SHA-512 hex digest of UTF-8 text (pure).

## base64

- `base64.b64encode(string: str) -> str` — Base64 encode UTF-8 text; output includes standard padding (pure).
- `base64.b64decode(string: str) -> str` — Base64 decode UTF-8 text; invalid encoding or non-UTF-8 bytes raise R218 (pure).
- `base64.urlsafe_b64encode(string: str) -> str` — URL-safe Base64 encode UTF-8 text; output includes standard padding (pure).
- `base64.urlsafe_b64decode(string: str) -> str` — URL-safe Base64 decode UTF-8 text; invalid encoding or non-UTF-8 bytes raise R218 (pure).

## uuid

- `uuid.uuid4() -> str` — Generate an RFC 4122 version 4 UUID as canonical text (effect).

## logging

- `logging.basicConfig(level: Any="WARNING") -> None` — Set the process-wide minimum logging level (effect).
- `logging.debug(message: Any) -> None` — Write DEBUG message to stderr when enabled (effect).
- `logging.info(message: Any) -> None` — Write INFO message to stderr when enabled (effect).
- `logging.warning(message: Any) -> None` — Write WARNING message to stderr when enabled (effect).
- `logging.error(message: Any) -> None` — Write ERROR message to stderr when enabled (effect).

## shutil

- `shutil.copy(src: str, dst: str) -> str` — Copy a file and return the destination path (effect).
- `shutil.rmtree(path: str) -> None` — Remove a directory tree recursively (effect).
- `shutil.which(cmd: str) -> str | None` — Find an executable on PATH, or return None (effect).

## tempfile

- `tempfile.mkdtemp(prefix: str="tmp", dir: str | None=None) -> str` — Create and return a unique temporary directory; dir defaults to TMPDIR (effect).

## FFI

- `__ffi$call(signature: str, *args: Any) -> Any` — Private implementation of extern declarations; write extern instead. (effect).
- `ffi_buffer(size: int) -> int` — Allocate a zeroed C byte buffer; release with ffi_free. (effect).
- `ffi_read(ptr: int, size: int) -> list[int]` — Copy bytes from a live ptl-owned C buffer. (effect).
- `ffi_write(ptr: int, offset: int, data: list[int]) -> None` — Write bytes 0..255 into a live ptl-owned C buffer. (effect).
- `ffi_free(ptr: int) -> None` — Free a live ptl-owned C buffer; never free library-owned memory. (effect).
- `ffi_string(ptr: int) -> str | None` — Copy a borrowed NUL-terminated UTF-8 C string; NULL becomes None. (effect).

## Sandbox

- `tool_call(name: str, *args: Any) -> Any` — Sandbox: call the embedder's host tool `name` with the arguments and return its result (R222 outside a sandbox or for an unknown tool). A session may suspend here until the host resumes it. (effect).

## collections

- `collections.Counter(xs: Iterable[T]=None) -> dict[T, int]` — Count items: a dict of item -> count (dict.most_common sorts it) (pure).

## itertools

- `itertools.chain(*xs: Iterable[T]) -> list[T]` — The items of each iterable in turn (a list) (pure).
- `itertools.islice(xs: Iterable[T], start: int | None=None, stop: int | None=None, step: int | None=None) -> list[T]` — islice(xs, stop) or islice(xs, start, stop[, step]) (a list) (pure).
- `itertools.product(*xs: Iterable[Any], repeat: int=1) -> list[tuple]` — Cartesian product as a list of tuples (pure).
- `itertools.combinations(xs: Iterable[T], r: int) -> list[tuple[T, ...]]` — r-length combinations as a list of tuples (pure).
- `itertools.permutations(xs: Iterable[T], r: int | None=None) -> list[tuple[T, ...]]` — r-length permutations as a list of tuples (pure).
- `itertools.accumulate(xs: Iterable[T], func: fn(Any, Any) -> Any=None, initial: Any=None) -> list[Any]` — Running totals (or running func results) as a list (pure).
- `itertools.groupby(xs: Iterable[T], key: fn(T) -> Any=None) -> list[tuple[Any, list[T]]]` — Consecutive groups as (key, list of items) pairs (pure).
- `itertools.zip_longest(*xs: Iterable[Any], fillvalue: Any=None) -> list[tuple]` — zip that pads shorter iterables with fillvalue (pure).
- `itertools.pairwise(xs: Iterable[T]) -> list[tuple[T, T]]` — Overlapping pairs (a, b), (b, c), ... (pure).
- `itertools.repeat(x: T, times: int) -> list[T]` — x repeated times times (a list) (pure).

## statistics

- `statistics.mean(xs: Iterable[Number]) -> Any` — Arithmetic mean (an int when the mean of ints is exact) (pure).
- `statistics.fmean(xs: Iterable[Number]) -> float` — Arithmetic mean as a float (pure).
- `statistics.median(xs: Iterable[Number]) -> Any` — Median (the mean of the middle two for even lengths) (pure).
- `statistics.median_low(xs: Iterable[Number]) -> Any` — Low median (pure).
- `statistics.median_high(xs: Iterable[Number]) -> Any` — High median (pure).
- `statistics.variance(xs: Iterable[Number]) -> Any` — Sample variance (pure).
- `statistics.pvariance(xs: Iterable[Number]) -> Any` — Population variance (pure).
- `statistics.stdev(xs: Iterable[Number]) -> float` — Sample standard deviation (pure).
- `statistics.pstdev(xs: Iterable[Number]) -> float` — Population standard deviation (pure).
- `statistics.mode(xs: Iterable[T]) -> T` — Most common value (first seen wins a tie) (pure).
- `statistics.multimode(xs: Iterable[T]) -> list[T]` — Every most common value, in first-seen order (pure).

## functools

- `functools.reduce(f: fn(Any, Any) -> Any, xs: Iterable[Any], initial: Any=None) -> Any` — Fold xs with f from the left (optional initial value) (pure).

## heapq

- `heapq.nlargest(n: int, xs: Iterable[T], key: fn(T) -> Any=None) -> list[T]` — The n largest items, largest first (sorted(xs, key=key, reverse=True)[:n]) (pure).
- `heapq.nsmallest(n: int, xs: Iterable[T], key: fn(T) -> Any=None) -> list[T]` — The n smallest items, smallest first (sorted(xs, key=key)[:n]) (pure).
- `heapq.merge(*xs: Iterable[T], key: fn(T) -> Any=None, reverse: bool=False) -> list[T]` — Merge sorted inputs into one sorted list (stable) (pure).

## bisect

- `bisect.bisect_left(a: Sequence[T], x: Any, lo: int=0, hi: int | None=None, key: fn(T) -> Any=None) -> int` — Insertion point for x in the sorted sequence a (left of equal items) (pure).
- `bisect.bisect_right(a: Sequence[T], x: Any, lo: int=0, hi: int | None=None, key: fn(T) -> Any=None) -> int` — Insertion point for x in the sorted sequence a (right of equal items) (pure).

## operator

- `operator.add(a: Any, b: Any) -> Any` — a + b (pure).
- `operator.sub(a: Any, b: Any) -> Any` — a - b (pure).
- `operator.mul(a: Any, b: Any) -> Any` — a * b (pure).
- `operator.truediv(a: Any, b: Any) -> Any` — a / b (pure).
- `operator.floordiv(a: Any, b: Any) -> Any` — a // b (pure).
- `operator.mod(a: Any, b: Any) -> Any` — a % b (pure).
- `operator.pow(a: Any, b: Any) -> Any` — a ** b (pure).
- `operator.neg(a: Any) -> Any` — -a (pure).
- `operator.pos(a: Any) -> Any` — +a (pure).

`Number` denotes the int/float overload family; `Iterable`, `Sequence`, `Sized`, and `MappingOrPairs` describe accepted input categories. `Any` is checked dynamically.

Iterator-producing functions and dict views currently return materialized snapshots on the R1a value API. `any` and `all` require bool items. Philox replaces CPython’s MT19937; random API behavior is tested using CPython methods over Philox entropy.
