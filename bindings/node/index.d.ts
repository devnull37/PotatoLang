// Types for @potatolang/sandbox.

export type Dialect = "py" | "ptl";

export interface ClientOptions {
  /** Path of the `potato` binary (default: $PTL_BIN, the repository build, then PATH). */
  bin?: string;
  /** Server maximums; calls may lower them, never raise them. */
  fuel?: number;
  memoryMb?: number;
  timeoutMs?: number;
  outputKb?: number;
  /** false: run everything on the bytecode VM. */
  jit?: boolean;
  /** false: real clock and RNG seeded per run. */
  deterministic?: boolean;
  seed?: number;
  /** Domains `requests.*` may reach (exact, or `*.example.com`). */
  allowHosts?: string[];
  /** Read-only virtual files for every call: virtual path -> host path (copied at start). */
  mounts?: Record<string, string>;
  /** Writable virtual files for every call (never written back). */
  mountsRw?: Record<string, string>;
  /** Host tools: a manifest file path, or the manifest object itself. */
  toolsManifest?: string | ToolsManifest;
  /** Where an inline manifest is written (default: os.tmpdir()). */
  scratchDir?: string;
  /** How long close() waits before it kills the worker (default 5000). */
  closeTimeoutMs?: number;
}

export interface ToolsManifest {
  tools: Array<
    | { name: string; description: string; kind: "static"; responses: Record<string, unknown>; default?: unknown }
    | { name: string; description: string; kind: "echo" }
    | { name: string; description: string; kind: "http_get"; url_template: string; allowed_hosts: string[]; timeout_ms?: number }
  >;
}

export interface RunOptions {
  dialect?: Dialect;
  /** Run inside this named stateful session (made on first use). */
  session_id?: string;
  sessionId?: string;
  /** name -> JSON value, bound as typed globals before the code runs. */
  inputs?: Record<string, unknown>;
  /** Writable virtual files for this call: path -> text. */
  files?: Record<string, string>;
  fuel?: number;
  memory_mb?: number;
  memoryMb?: number;
  timeout_ms?: number;
  timeoutMs?: number;
  seed?: number;
}

export interface SandboxErrorData {
  /** R222 capability denied, R223 fuel, R224 memory, R225 time, R226 output, E1xx check, ... */
  code: string;
  message: string;
  hint: string | null;
  line: number;
  col: number;
  symbol: string | null;
}

export interface ToolCallRecord {
  call_id: number;
  name: string;
  args_sha256: string;
  result_sha256: string;
  ok: boolean;
  suspended: boolean;
}

/** `ptl.receipt/1`, plus the worker's `limits` and compiled-cache outcome. */
export interface Receipt {
  schema: "ptl.receipt/1";
  ok: boolean;
  exit_code: number;
  /** The result value. An integer above 2^53 is a `bigint` (Node.js 21 and later; rounded before). */
  result: unknown;
  stdout: string;
  error: SandboxErrorData | null;
  fuel_used: number;
  memory_peak_bytes: number;
  elapsed_ms: number;
  deterministic: boolean;
  source_sha256: string;
  tool_calls: ToolCallRecord[];
  capabilities_denied: string[];
  virtual_files_written: string[];
  native_calls: number;
  limits: { fuel: number; memory_mb: number; timeout_ms: number; output_kb: number };
  /** Stateless calls: whether the compiled-program cache had the program. */
  cache?: "hit" | "miss";
  /** Session calls: the session after the call. */
  session?: { id: string; turns: number; variables: string[] };
}

/** `ptl.session/1`: the outcome of a `session_manage` call. */
export interface SessionResult {
  schema: "ptl.session/1";
  ok: true;
  action: "snapshot" | "fork" | "restore" | "reset" | "delete" | "list";
  session_id?: string;
  snapshot_id?: string;
  variables?: string[];
  sessions: Array<{ id: string; dialect: Dialect; turns: number; variables: string[] }>;
  snapshots: string[];
  max_sessions: number;
  max_snapshots: number;
}

export interface Diagnostic {
  code: string;
  severity: string;
  line: number;
  col: number;
  message: string;
  hint: string | null;
  fix: unknown;
}

export interface CheckResult {
  schema: "ptl.check-code/1";
  ok: boolean;
  dialect: Dialect;
  diagnostics: Diagnostic[];
}

export interface SandboxInfo {
  schema: "ptl.code-mode-info/1";
  version: string;
  dialects: Dialect[];
  default_dialect: Dialect;
  limits: Receipt["limits"];
  jit: boolean;
  deterministic: boolean;
  capabilities: Record<string, unknown>;
  modules: string[];
  mounts: Array<{ path: string; bytes: number; writable: boolean }>;
  tools: Array<{ name: string; call: string; kind: string; description: string }>;
  compiled_cache: { capacity: number; entries: number; hits: number; misses: number };
  sessions: { live: number; max: number; snapshots: number; max_snapshots: number };
  [key: string]: unknown;
}

export declare function findPotato(): string;

export declare class CodeModeError extends Error {
  code?: number | string;
  data?: unknown;
}

export declare class SandboxError extends CodeModeError {
  constructor(err: Partial<SandboxErrorData>, receipt?: Receipt | null);
  code: string;
  errorMessage: string;
  hint: string | null;
  line: number;
  col: number;
  symbol: string | null;
  receipt: Receipt | null;
  readonly isLimit: boolean;
  readonly isCapabilityDenied: boolean;
}

export declare class BudgetExceededError extends SandboxError {}

export declare class CapabilityDeniedError extends SandboxError {}

export declare function errorFromReceipt(receipt: Receipt): SandboxError;

export declare class CodeModeClient {
  static start<T extends CodeModeClient>(this: new (o?: ClientOptions) => T, options?: ClientOptions): Promise<T>;
  constructor(options?: ClientOptions);
  readonly bin: string;
  readonly ready: Promise<unknown>;
  readonly closed: boolean;
  serverInfo?: unknown;
  request(method: string, params?: unknown): Promise<any>;
  callTool(name: string, args?: Record<string, unknown>): Promise<{ result: any; isError: boolean }>;
  listTools(): Promise<Array<{ name: string; description: string; inputSchema: unknown }>>;
  runCode(code: string, opts?: RunOptions): Promise<Receipt>;
  checkCode(code: string, opts?: { dialect?: Dialect }): Promise<CheckResult>;
  sandboxInfo(): Promise<SandboxInfo>;
  sessionManage(action: SessionResult["action"], args?: Record<string, unknown>): Promise<SessionResult>;
  /** A handle on the named stateful session (made by its first eval). */
  session(id: string, opts?: RunOptions): Session;
  /** Fork snapshot `snapshotId` into a new session `newId`. */
  fork(snapshotId: string, newId: string, opts?: { dialect?: Dialect }): Promise<Session>;
  sessions(): Promise<SessionResult>;
  deleteSnapshot(snapshotId: string): Promise<SessionResult>;
  close(): Promise<void>;
  [Symbol.asyncDispose](): Promise<void>;
}

/** A named stateful session in the worker: variables, functions and files persist across
 * eval calls; a failed call changes nothing. Snapshots and forks are O(1) copy-on-write. */
export declare class Session {
  constructor(client: CodeModeClient, id: string, opts?: RunOptions);
  readonly client: CodeModeClient;
  readonly id: string;
  eval(code: string, opts?: RunOptions): Promise<Receipt>;
  evalValue(code: string, opts?: RunOptions): Promise<unknown>;
  snapshot(snapshotId: string): Promise<SessionResult>;
  restore(snapshotId: string): Promise<SessionResult>;
  reset(): Promise<SessionResult>;
  delete(): Promise<SessionResult>;
  fork(snapshotId: string, newId: string, opts?: { dialect?: Dialect }): Promise<Session>;
  [Symbol.asyncDispose](): Promise<void>;
}

export declare class Sandbox extends CodeModeClient {
  static strictPython(options?: ClientOptions): Promise<Sandbox>;
  eval(code: string, opts?: RunOptions): Promise<Receipt>;
  evalValue(code: string, opts?: RunOptions): Promise<unknown>;
  check(code: string, opts?: { dialect?: Dialect }): Promise<CheckResult>;
  info(): Promise<SandboxInfo>;
}

export default Sandbox;
