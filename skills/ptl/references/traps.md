# traps: what is different from CPython

| You write | What happens here | Write this |
|---|---|---|
| `open('/home/me/a.csv')` | R222: there are no host files | `--mount a.csv=/home/me/a.csv`, then `open('a.csv')` |
| `os.environ['KEY']` | R222 | `--input 'key="..."'`, then use `key` |
| `subprocess.run(...)`, `socket` | R222 | give the program the data, or a host tool in `potato code-mode` |
| `import pandas`, `import yaml` | `ModuleNotFoundError` | `csv`, `json`, `tomllib`, `statistics`, `numpy` |
| `try: ... except BaseException` around a limit | R222 to R226 are not exceptions | stay below the limit |
| `threading.Thread(...).start()` | the work runs at once, in order | `asyncio` for tasks that wait |
| `time.sleep(5)`, `asyncio.sleep(5)` | no real time passes | nothing, or `--no-deterministic` |
| `random.random()` | the same numbers in each run | `--seed N` |
| `weakref.ref(x)` and `del x` | the object stays alive until the end | do not wait for it to go |
| `pickle.load` of a CPython file | the format is an own one | `json` |
| `f.__code__ = g.__code__` | `TypeError` | call the other function |
| `a.shape = (2, 3)` | `AttributeError` | `a = a.reshape(2, 3)` |
| `print` in a long loop | R226 at 64 KB | collect, then return the value |

Each run starts empty: no names, files or modules stay from the run before. For a session, pass a
`session_id` to `run_code` of `potato code-mode`, or use `SandboxWorkspace` in Rust.

Speed: loops with numbers are fast. Many short-lived objects are not faster than in CPython. Do numeric
work on lists of numbers or `numpy` arrays, and use `str.join` for text.
