# limits: what a program may use

| Limit | Default of `sandbox` | Default of `verify`, for each test | Flag | Code |
|---|---|---|---|---|
| work | 1,000,000 fuel | 50,000,000 fuel | `--fuel N` | R223 |
| memory | 32 MB | 256 MB | `--memory-mb N` | R224 |
| time | 2,000 ms | 10,000 ms | `--timeout-ms N` | R225 |
| output | 64 KB | 1,024 KB | `--output-kb N` | R226 |

Fuel counts work, not time, so the same program always uses the same fuel, on each machine. In a
simple loop with numbers one unit is one pass of the loop; in other programs it is about 16 steps of the
engine. The time limit is checked between steps, so one long built-in call can go over it. The receipt (`--receipt`) has `fuel_used` and `memory_peak_bytes`: run once with
a high limit, then set the limit to a few times what the program used.

Nothing is allowed at the start. These flags open one thing each:

| Flag | Opens |
|---|---|
| `--mount NAME=PATH` | one host file, copied in, read-only |
| `--mount-rw NAME=PATH` | the same, and the program can change its copy (the host file stays as it is) |
| `--allow-host DOMAIN` | `requests` to one host, or `*.example.com` |
| `--input NAME=JSON` | one value |

`potato code-mode --tools-manifest tools.json` gives a program host functions as `tools.NAME(...)`.
The sandbox runs inside your process. For code from an attacker, put it in a container or a virtual
machine as well: a second wall is cheap.
