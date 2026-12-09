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

export interface SandboxError {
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
  result: unknown;
  stdout: string;
  error: SandboxError | null;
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
  cache: "hit" | "miss";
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
  [key: string]: unknown;
}

export declare function findPotato(): string;

export declare class CodeModeError extends Error {
  code?: number;
  data?: unknown;
}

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
  close(): Promise<void>;
  [Symbol.asyncDispose](): Promise<void>;
}

export declare class Sandbox extends CodeModeClient {
  static strictPython(options?: ClientOptions): Promise<Sandbox>;
  eval(code: string, opts?: RunOptions): Promise<Receipt>;
  check(code: string, opts?: { dialect?: Dialect }): Promise<CheckResult>;
  info(): Promise<SandboxInfo>;
}

export default Sandbox;
