/*
 * ptl_sandbox.h: C ABI of the PotatoLang sandbox (libptl_sandbox_c).
 *
 * Run untrusted Python 3 (or PotatoLang) code in a deny-by-default sandbox with hard budgets
 * (fuel, live heap memory, wall time, output) and get a `ptl.receipt/1` JSON receipt back.
 *
 * Build: cargo build --release --manifest-path ptl_sandbox_c/Cargo.toml
 *        (gives libptl_sandbox_c.so / .dylib / .dll)
 *
 * MEMORY RULES (no allocator is shared across the boundary):
 *   - Every `char*` this library returns is owned by the caller and must be released with
 *     ptl_sandbox_free_string(), never with free(). They are never NULL, except where noted.
 *   - `const char*` results (version, program hash) are owned by the library: never free them.
 *   - Programs from ptl_sandbox_compile*() are released with ptl_sandbox_free_program().
 *   - Runners from ptl_sandbox_runner_new*() are released with ptl_sandbox_runner_free().
 *   - Workspaces (ptl_sandbox_workspace_new*(), ptl_sandbox_snapshot_fork()) are released with
 *     ptl_sandbox_workspace_free(); snapshots with ptl_sandbox_snapshot_free().
 *   - Host tools answer through `reply` (see PtlToolCallback); the library copies the text
 *     before `reply` returns, so the tool keeps ownership of its own buffer.
 *
 * No Rust panic crosses this boundary: an internal failure gives a receipt with error code I799.
 *
 * REQUEST JSON (all fields optional except `code` where a run needs it; null = default):
 *   code             string   program text
 *   dialect          string   "py" (default) or "ptl"
 *   fuel             int      default 1000000          (R223 when exceeded)
 *   memory_mb        int      default 32 (live heap)    (R224)
 *   timeout_ms       int      default 2000              (R225)
 *   output_kb        int      default 64 (stdout)       (R226)
 *   jit              bool     default true  (fuel-metered native code for typed functions)
 *   deterministic    bool     default true  (fixed seed, virtual clock)
 *   seed             int      default 0
 *   inputs           object   name -> JSON value, bound as typed globals before the code runs
 *   files            object   virtual path -> text (writable; writes never reach the disk)
 *   read_only_files  object   virtual path -> text (writes fail with R222)
 *   allow_hosts      array    domains requests.* may reach ("api.example.com", "*.example.com")
 *   tools            array    host tool names served by the callback (tools.NAME(...) in code)
 * Unknown fields are rejected (error code A606) so typos never weaken a policy.
 *
 * RECEIPT JSON: {"schema":"ptl.receipt/1","ok":..,"exit_code":..,"result":..,"stdout":..,
 *   "error":{"code","message","hint","line","col","symbol"}|null,"fuel_used":..,
 *   "memory_peak_bytes":..,"elapsed_ms":..,"deterministic":..,"source_sha256":..,
 *   "tool_calls":[..],"capabilities_denied":[..],"virtual_files_written":[..],
 *   "native_calls":..,"files":{path: text written by the program}}
 *
 * THREADS: every call is independent and may run on any thread. A PtlCompiledProgram is
 * immutable and may be shared by concurrent calls on several threads. A workspace and every
 * snapshot and fork made from it form one "family" that shares values: one call at a time
 * per family (a concurrent or re-entrant call is refused with A606 / NULL / 0, never raced).
 */
#ifndef PTL_SANDBOX_H
#define PTL_SANDBOX_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct PtlCompiledProgram PtlCompiledProgram;
typedef struct PtlRunner PtlRunner;
typedef struct PtlWorkspace PtlWorkspace;
typedef struct PtlSnapshot PtlSnapshot;

/* How a host tool answers. `text` is a JSON value when is_error == 0, else an error message
 * the program sees as a failed tool call (R218). The text is copied before reply returns.
 * Call it once, before the callback returns; later or extra calls are ignored (never UB). */
typedef void (*PtlToolReply)(void *reply_ctx, const char *text, int is_error);

/* A host tool call: `tool_name` and `args_json` (a JSON array of the positional arguments)
 * are valid only during the call. The callback runs on the thread that called eval, while
 * the program waits. A callback that returns without replying fails the call (R218). */
typedef void (*PtlToolCallback)(void *user_data, const char *tool_name, const char *args_json,
                                PtlToolReply reply, void *reply_ctx);

/* The library version, e.g. "2.0.0". Static: never free it. */
const char *ptl_sandbox_version(void);

/* Run request.code once. Returns a receipt (free with ptl_sandbox_free_string). */
char *ptl_sandbox_eval_json(const char *request_json);

/* As ptl_sandbox_eval_json; tools.NAME(...) for each NAME in request.tools calls `cb`. */
char *ptl_sandbox_eval_with_tools_json(const char *request_json, PtlToolCallback cb,
                                       void *user_data);

/* Parse, type-check and compile `source` once. `dialect`: "py" (default when NULL) or "ptl".
 * Returns NULL on failure and, when err_json_out != NULL, stores the error receipt there
 * (free it with ptl_sandbox_free_string; it is set to NULL on success). */
PtlCompiledProgram *ptl_sandbox_compile(const char *source, const char *dialect,
                                        char **err_json_out);

/* As ptl_sandbox_compile, from a request (code, dialect, inputs, files, read_only_files):
 * compile against the inputs later runs bind, so those runs skip compilation. */
PtlCompiledProgram *ptl_sandbox_compile_json(const char *request_json, char **err_json_out);

/* Run a compiled program (microseconds for small programs) with a fresh VM, heap, virtual
 * filesystem and budget. The request takes every field except `code` (NULL means "{}").
 * Inputs with other names, types or values than at compile time compile the program again
 * for this run (same receipt, just slower). */
char *ptl_sandbox_eval_compiled_json(const PtlCompiledProgram *prog, const char *request_json);

/* As ptl_sandbox_eval_compiled_json, with host tools (see ptl_sandbox_eval_with_tools_json). */
char *ptl_sandbox_eval_compiled_with_tools_json(const PtlCompiledProgram *prog,
                                                const char *request_json, PtlToolCallback cb,
                                                void *user_data);

/* A reusable runner: a request without `code` (dialect, budgets, inputs, files,
 * read_only_files, allow_hosts; NULL means "{}") parsed once, plus a sandbox state, host and
 * VM storage that every run resets in place. Each run is as isolated as
 * ptl_sandbox_eval_compiled_json with the same request: nothing (globals, files, output,
 * faults, tool records, RNG state) carries over. Returns NULL on failure and, when
 * err_json_out != NULL, stores an error receipt there (set to NULL on success).
 * One call at a time per runner: a concurrent or re-entrant call is refused (A606), never
 * raced. Use one runner per thread, or a lock. */
PtlRunner *ptl_sandbox_runner_new(const char *request_json, char **err_json_out);

/* As ptl_sandbox_runner_new; tools.NAME(...) for each NAME in request.tools calls `cb` with
 * `user_data` (both must stay valid until the runner is freed). */
PtlRunner *ptl_sandbox_runner_new_with_tools(const char *request_json, PtlToolCallback cb,
                                             void *user_data, char **err_json_out);

/* Run a compiled program on a runner. Returns the receipt (as ptl_sandbox_eval_compiled_json
 * gives it; free with ptl_sandbox_free_string). Never NULL. */
char *ptl_sandbox_runner_run_compiled(PtlRunner *runner, const PtlCompiledProgram *prog);

/* Run a compiled program on a runner and return only the outcome: *ok_out = 1 and the JSON
 * of the result value (null when there is none), or *ok_out = 0 and the error object
 * {"code","message","hint","line","col","symbol"} (code "EXIT" for exit(n) with n != 0).
 * Every capability and budget holds; only the receipt is skipped. Free the string with
 * ptl_sandbox_free_string. Never NULL. */
char *ptl_sandbox_runner_run_compiled_value(PtlRunner *runner, const PtlCompiledProgram *prog,
                                            int *ok_out);

/* As ptl_sandbox_runner_run_compiled_value, but the JSON goes into the caller's buffer when it
 * fits: then it is written NUL-terminated into buf (cap bytes) and the call returns NULL (no
 * string to free). Otherwise the call returns the JSON as an owned string (free it with
 * ptl_sandbox_free_string) and leaves buf alone. buf may be NULL when cap is 0. */
char *ptl_sandbox_runner_run_compiled_value_buf(PtlRunner *runner, const PtlCompiledProgram *prog,
                                                int *ok_out, char *buf, size_t cap);

/* Binary scalar result tag values (shared by PtlScalarOut and PtlReceiptFlat):
 *   0 = None
 *   1 = Bool    (i64_val != 0)
 *   2 = Int     (i64_val)
 *   3 = Float   (f64_val)
 *   4 = JSON value in caller buf (length in i64_val / result_len)
 *   5 = JSON value returned as owned char* (free with ptl_sandbox_free_string)
 *   6 = Error JSON in caller buf (length in i64_val)
 *   7 = Error JSON returned as owned char* (free with ptl_sandbox_free_string)
 *   8 = Raw UTF-8 Str in caller buf (length in i64_val / result_len)
 */
typedef struct PtlScalarOut {
    uint8_t tag;
    uint8_t _pad[7];
    int64_t i64_val;
    double f64_val;
} PtlScalarOut;

/* Binary flat receipt for common clean runs (no error, tool calls, denials, or written files).
 * When flags == 0: all fields are valid, stdout is buf[0..stdout_len] (UTF-8), and result is
 * decoded via result_tag (if 4 or 8, at buf[stdout_len..stdout_len+result_len]).
 * When flags & 1: full receipt JSON is either returned as an owned char* (if return != NULL)
 * or written into buf[0..result_len] (if return == NULL). */
typedef struct PtlReceiptFlat {
    uint8_t ok;
    uint8_t deterministic;
    uint8_t result_tag;
    uint8_t flags;
    int32_t exit_code;
    int64_t result_i64;
    double result_f64;
    uint64_t fuel_used;
    size_t memory_peak_bytes;
    uint64_t native_calls;
    double elapsed_ms;
    size_t stdout_len;
    size_t result_len;
} PtlReceiptFlat;

/* Run a compiled program on a runner and return a binary scalar directly in *out when possible
 * (zero JSON serialization and zero heap allocation for None, bool, int, float, and short str).
 * Returns NULL unless tag is 5 or 7, in which case free the returned string with
 * ptl_sandbox_free_string(). */
char *ptl_sandbox_runner_run_compiled_scalar(PtlRunner *runner, const PtlCompiledProgram *prog,
                                             PtlScalarOut *out, char *buf, size_t cap);

/* Run a compiled program on a runner and populate *out directly without JSON serialization on
 * clean runs. Falls back to full receipt JSON (flags & 1) for errors, tool calls, capability
 * denials, written files, or large payloads. Free any non-NULL return with
 * ptl_sandbox_free_string(). */
char *ptl_sandbox_runner_run_compiled_flat(PtlRunner *runner, const PtlCompiledProgram *prog,
                                           PtlReceiptFlat *out, char *buf, size_t cap);

/* Free a runner (NULL is a no-op). No call may use it afterwards. */
void ptl_sandbox_runner_free(PtlRunner *runner);

/* SHA-256 (hex) of the program source. Owned by the program: valid until it is freed. */
const char *ptl_sandbox_program_sha256(const PtlCompiledProgram *prog);

/* Free a compiled program (NULL is a no-op). No call may use it afterwards. */
void ptl_sandbox_free_program(PtlCompiledProgram *prog);

/* ---- Stateful workspaces ----------------------------------------------------------------
 * A workspace runs one program ("turn") after another. A successful turn keeps its top-level
 * variables (scalars, strings, lists, dicts, sets, tuples, records, tensors), functions,
 * record types, imports and virtual files for later turns; a failed turn (compile error,
 * runtime error, R222-R226, exit(n != 0)) changes nothing. Every turn gets fresh fuel,
 * wall-time, output and memory budgets under the same policy. Snapshots and forks are O(1)
 * and copy on write: a fork's changes never reach the workspace, the snapshot or other forks.
 * Variables that hold function values (lambdas) are not kept. */

/* A workspace from a policy request without `code` (dialect = default turn dialect, budgets,
 * inputs, files, read_only_files, allow_hosts; NULL means "{}"). NULL on failure, with an
 * error receipt in *err_json_out when err_json_out != NULL (set to NULL on success). */
PtlWorkspace *ptl_sandbox_workspace_new(const char *policy_json, char **err_json_out);

/* As ptl_sandbox_workspace_new; tools.NAME(...) for each NAME in policy_json.tools calls `cb`.
 * Forks made from this workspace's snapshots call the same `cb` with the same `user_data`:
 * both must stay valid until the workspace and all its snapshots and forks are freed. */
PtlWorkspace *ptl_sandbox_workspace_new_with_tools(const char *policy_json, PtlToolCallback cb,
                                                   void *user_data, char **err_json_out);

/* Run one turn. `dialect`: "py", "ptl" or NULL (the workspace's). Returns the receipt plus
 * "files" (free with ptl_sandbox_free_string). Never NULL. */
char *ptl_sandbox_workspace_eval(PtlWorkspace *ws, const char *code, const char *dialect);

/* The names of the workspace's variables as a JSON array (free with ptl_sandbox_free_string);
 * NULL when ws is NULL or its family is busy. */
char *ptl_sandbox_workspace_variables(PtlWorkspace *ws);

/* O(1) snapshot of the workspace (free with ptl_sandbox_snapshot_free); NULL if busy. */
PtlSnapshot *ptl_sandbox_workspace_snapshot(PtlWorkspace *ws);

/* A new independent workspace starting from `snap` (O(1); free with
 * ptl_sandbox_workspace_free). Same family and same host tools as the original. NULL if busy. */
PtlWorkspace *ptl_sandbox_snapshot_fork(const PtlSnapshot *snap);

/* Rewind ws to snap. 1 on success; 0 if either is NULL, the family is busy, or snap belongs to
 * another family. */
int ptl_sandbox_workspace_restore(PtlWorkspace *ws, const PtlSnapshot *snap);

/* Back to the state the workspace was made with. 1 on success; 0 if NULL or busy. */
int ptl_sandbox_workspace_reset(PtlWorkspace *ws);

/* Free a workspace / snapshot (NULL is a no-op). A free waits while another thread uses the
 * family; from a host tool callback of the same family it happens when that call ends. */
void ptl_sandbox_workspace_free(PtlWorkspace *ws);
void ptl_sandbox_snapshot_free(PtlSnapshot *snap);

/* Free a string this library returned (NULL is a no-op). */
void ptl_sandbox_free_string(char *s);

#ifdef __cplusplus
}
#endif

#endif /* PTL_SANDBOX_H */
