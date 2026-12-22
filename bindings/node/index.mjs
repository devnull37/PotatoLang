// @potatolang/sandbox: run untrusted Python 3 (or PotatoLang) code from Node.js / TypeScript.
//
// Zero dependencies. One persistent `potato code-mode` worker (a stdio MCP server) per client;
// calls are multiplexed over newline-delimited JSON-RPC. Each run gets a fresh VM, heap,
// virtual filesystem and budget, and repeated scripts hit the worker's compiled-program cache.
//
//   import { Sandbox } from "@potatolang/sandbox";
//   const sb = await Sandbox.start({ fuel: 200_000 });
//   const r = await sb.eval("sum(x * x for x in range(10))");
//   console.log(r.ok, r.result);   // true 285
//   await sb.close();
//
// Stateful sessions keep variables, functions and virtual files across calls (a failed call
// changes nothing), with O(1) copy-on-write snapshots and forks in the worker:
//
//   const ws = sb.session("s1");
//   await ws.eval("xs = [1, 2]");
//   await ws.snapshot("cp1");
//   const b2 = await sb.fork("cp1", "s2");   // an independent session
//   await ws.restore("cp1");

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..");
const PROTOCOL_VERSION = "2025-11-25";
const EXE = process.platform === "win32" ? "potato.exe" : "potato";

function isFile(p) {
  try {
    return statSync(p).isFile();
  } catch {
    return false;
  }
}

/** The `potato` binary: `$PTL_BIN`, the repository's release or debug build, then `PATH`. */
export function findPotato() {
  const env = process.env.PTL_BIN;
  if (env) {
    if (!isFile(env)) throw new Error(`PTL_BIN=${env} is not a file`);
    return env;
  }
  for (const profile of ["release", "debug"]) {
    const p = join(REPO, "potato_lang", "target", profile, EXE);
    if (isFile(p)) return p;
  }
  for (const dir of (process.env.PATH || "").split(delimiter)) {
    if (dir && isFile(join(dir, EXE))) return join(dir, EXE);
  }
  throw new Error("potato not found: build it (cargo build --release --bin potato in potato_lang/) or set PTL_BIN");
}

const LIMIT_CODES = new Set(["R223", "R224", "R225", "R226", "I700", "I701", "I702"]);

/** A JSON-RPC or tool-level failure (not a sandbox fault: those come back as receipts). */
export class CodeModeError extends Error {
  constructor(message, { code, data } = {}) {
    super(message);
    this.name = "CodeModeError";
    this.code = code;
    this.data = data;
  }
}

/** A throwable sandbox failure, created from a failed `Receipt` (e.g. by `evalValue`). */
export class SandboxError extends CodeModeError {
  constructor(err, receipt = null) {
    const code = err?.code || "R200";
    const msg = err?.message || "sandbox execution failed";
    const loc = err?.line ? `line ${err.line}:${err.col || 1}: ` : "";
    const hint = err?.hint ? ` (hint: ${err.hint})` : "";
    super(`${loc}${code} ${msg}${hint}`, { code, data: receipt });
    this.name = "SandboxError";
    this.code = code;
    this.errorMessage = msg;
    this.hint = err?.hint ?? null;
    this.line = err?.line ?? 0;
    this.col = err?.col ?? 0;
    this.symbol = err?.symbol ?? null;
    this.receipt = receipt;
  }

  get isLimit() {
    return LIMIT_CODES.has(this.code);
  }

  get isCapabilityDenied() {
    return this.code === "R222";
  }
}

/** Raised when a sandboxed program exceeds fuel, memory, wall-time, or output budgets. */
export class BudgetExceededError extends SandboxError {
  constructor(err, receipt = null) {
    super(err, receipt);
    this.name = "BudgetExceededError";
  }
}

/** Raised when a sandboxed program attempts a denied capability (R222). */
export class CapabilityDeniedError extends SandboxError {
  constructor(err, receipt = null) {
    super(err, receipt);
    this.name = "CapabilityDeniedError";
  }
}

/** Turn a failed `Receipt` into the most specific `SandboxError` subclass. */
export function errorFromReceipt(receipt) {
  const err = receipt?.error || { code: "EXIT", message: `exit code ${receipt?.exit_code ?? 1}` };
  if (err.code === "R222") return new CapabilityDeniedError(err, receipt);
  if (LIMIT_CODES.has(err.code)) return new BudgetExceededError(err, receipt);
  return new SandboxError(err, receipt);
}

function serverArgs(o, manifestPath) {
  const args = ["code-mode"];
  const num = (flag, v) => {
    if (v !== undefined && v !== null) args.push(flag, String(v));
  };
  num("--fuel", o.fuel);
  num("--memory-mb", o.memoryMb);
  num("--timeout-ms", o.timeoutMs);
  num("--output-kb", o.outputKb);
  num("--seed", o.seed);
  if (o.jit === false) args.push("--no-jit");
  if (o.deterministic === false) args.push("--no-deterministic");
  for (const h of o.allowHosts || []) args.push("--allow-host", h);
  for (const [vpath, host] of Object.entries(o.mounts || {})) args.push("--mount", `${vpath}=${host}`);
  for (const [vpath, host] of Object.entries(o.mountsRw || {})) args.push("--mount-rw", `${vpath}=${host}`);
  if (manifestPath) args.push("--tools-manifest", manifestPath);
  return args;
}

/** `JSON.parse` reviver: an integer that a `number` cannot hold becomes a `bigint` (Node.js 21 and later). */
function exact(_key, value, context) {
  if (typeof value !== "number" || Number.isSafeInteger(value) || !context?.source) return value;
  return /^-?\d+$/.test(context.source) ? BigInt(context.source) : value;
}

/** A client for one persistent `potato code-mode` worker. Use `await CodeModeClient.start()`. */
export class CodeModeClient {
  /** Start a worker and finish the MCP handshake. */
  static async start(options = {}) {
    const client = new this(options);
    await client.ready;
    return client;
  }

  constructor(options = {}) {
    this.options = options;
    this.bin = options.bin || findPotato();
    this._pending = new Map();
    this._nextId = 1;
    this._stderr = "";
    this._closed = false;
    this._tmp = null;
    let manifest = options.toolsManifest;
    if (manifest && typeof manifest === "object") {
      this._tmp = mkdtempSync(join(options.scratchDir || tmpdir(), "ptl-code-mode-"));
      const p = join(this._tmp, "tools.json");
      writeFileSync(p, JSON.stringify(manifest));
      manifest = p;
    }
    this.child = spawn(this.bin, serverArgs(options, manifest), { stdio: ["pipe", "pipe", "pipe"], env: { ...process.env, NO_COLOR: "1" } });
    this.child.stderr.setEncoding("utf8");
    this.child.stderr.on("data", (d) => {
      this._stderr = (this._stderr + d).slice(-8192);
    });
    this.child.stdin.on("error", () => {}); // reported through `exit`
    this._exited = new Promise((res) => {
      this.child.on("exit", (code, signal) => {
        this._closed = true;
        const why = new CodeModeError(`potato code-mode exited (${signal || code})${this._stderr ? ": " + this._stderr.trim() : ""}`);
        for (const { reject } of this._pending.values()) reject(why);
        this._pending.clear();
        this._cleanup();
        res({ code, signal });
      });
      this.child.on("error", (e) => {
        this._closed = true;
        for (const { reject } of this._pending.values()) reject(e);
        this._pending.clear();
        this._cleanup();
        res({ code: null, signal: null, error: e });
      });
    });
    createInterface({ input: this.child.stdout }).on("line", (line) => this._onLine(line));
    this.ready = this._handshake();
    this.ready.catch(() => {}); // surfaced by the first awaited call
  }

  async _handshake() {
    this.serverInfo = await this.request("initialize", {
      protocolVersion: PROTOCOL_VERSION,
      capabilities: {},
      clientInfo: { name: "potatolang-sandbox-node", version: "2.0.0" },
    });
    this._send({ jsonrpc: "2.0", method: "notifications/initialized" });
    return this.serverInfo;
  }

  _cleanup() {
    if (this._tmp) {
      rmSync(this._tmp, { recursive: true, force: true });
      this._tmp = null;
    }
  }

  _onLine(line) {
    if (!line.trim()) return;
    let msg;
    try {
      msg = /\d{16}/.test(line) ? JSON.parse(line, exact) : JSON.parse(line);
    } catch {
      return;
    }
    const waiter = this._pending.get(msg.id);
    if (!waiter) return;
    this._pending.delete(msg.id);
    if (msg.error) waiter.reject(new CodeModeError(msg.error.message, { code: msg.error.code, data: msg.error.data }));
    else waiter.resolve(msg.result);
  }

  _send(msg) {
    if (this._closed) throw new CodeModeError("the code-mode worker is closed");
    this.child.stdin.write(JSON.stringify(msg) + "\n");
  }

  /** Send one JSON-RPC request; resolves with its `result`. */
  request(method, params = {}) {
    return new Promise((resolve, reject) => {
      if (this._closed) return reject(new CodeModeError("the code-mode worker is closed"));
      const id = this._nextId++;
      this._pending.set(id, { resolve, reject });
      try {
        this._send({ jsonrpc: "2.0", id, method, params });
      } catch (e) {
        this._pending.delete(id);
        reject(e);
      }
    });
  }

  /** Call one MCP tool; resolves with `{ result, isError }` (`result` is structuredContent). */
  async callTool(name, args = {}) {
    await this.ready;
    const r = await this.request("tools/call", { name, arguments: args });
    return { result: r.structuredContent, isError: !!r.isError };
  }

  /** The tools the worker offers (`run_code`, `check_code`, `session_manage`, `sandbox_info`). */
  async listTools() {
    await this.ready;
    return (await this.request("tools/list", {})).tools;
  }

  /**
   * Run a program. Resolves with its `ptl.receipt/1` receipt, also when the program fails
   * (`receipt.ok === false`, `receipt.error.code` R222..R226, ...). Rejects only for invalid
   * arguments or a dead worker.
   */
  async runCode(code, opts = {}) {
    const args = { code };
    for (const k of ["dialect", "session_id", "inputs", "files", "fuel", "memory_mb", "timeout_ms", "seed"]) {
      if (opts[k] !== undefined) args[k] = opts[k];
    }
    if (opts.memoryMb !== undefined) args.memory_mb = opts.memoryMb;
    if (opts.timeoutMs !== undefined) args.timeout_ms = opts.timeoutMs;
    if (opts.sessionId !== undefined) args.session_id = opts.sessionId;
    const { result } = await this.callTool("run_code", args);
    if (!result || result.schema !== "ptl.receipt/1") {
      const d = result?.diags?.[0];
      throw new CodeModeError(d ? `${d.code} ${d.msg || d.message}` : "run_code failed", { data: result });
    }
    return result;
  }

  /** Check a program without running it (`ptl.check-code/1`: ok + diagnostics). */
  async checkCode(code, opts = {}) {
    const args = { code };
    if (opts.dialect) args.dialect = opts.dialect;
    const { result, isError } = await this.callTool("check_code", args);
    if (isError) throw new CodeModeError("check_code failed", { data: result });
    return result;
  }

  /**
   * One `session_manage` call (`action`: snapshot, fork, restore, reset, delete, list).
   * Resolves with the `ptl.session/1` result; rejects with CodeModeError (A606) on failure.
   */
  async sessionManage(action, args = {}) {
    const { result, isError } = await this.callTool("session_manage", { action, ...args });
    if (isError) {
      const d = result?.diags?.[0];
      throw new CodeModeError(d ? `${d.code} ${d.msg || d.message}` : `session_manage ${action} failed`, { data: result });
    }
    return result;
  }

  /** A handle on the named session (made by its first `eval`). */
  session(id, opts = {}) {
    return new Session(this, id, opts);
  }

  /** Fork snapshot `snapshotId` into a new session `newId`; resolves with its handle. */
  async fork(snapshotId, newId, opts = {}) {
    const args = { snapshot_id: snapshotId, new_session_id: newId };
    if (opts.dialect) args.dialect = opts.dialect;
    await this.sessionManage("fork", args);
    return new Session(this, newId, opts);
  }

  /** Every live session (id, dialect, turns, variables) and snapshot id, with the caps. */
  sessions() {
    return this.sessionManage("list");
  }

  /** Delete a snapshot (frees its place under the snapshot cap). */
  deleteSnapshot(snapshotId) {
    return this.sessionManage("delete", { snapshot_id: snapshotId });
  }

  /** Limits, capabilities, modules, host tools and cache statistics of the worker. */
  async sandboxInfo() {
    return (await this.callTool("sandbox_info", {})).result;
  }

  /** Stop the worker (pending calls finish first). Safe to call twice. */
  async close() {
    if (!this._closed) {
      this.child.stdin.end();
      const timer = setTimeout(() => this.child.kill("SIGKILL"), this.options.closeTimeoutMs ?? 5000);
      await this._exited;
      clearTimeout(timer);
    }
    await this._exited;
    this._cleanup();
  }

  get closed() {
    return this._closed;
  }

  async [Symbol.asyncDispose]() {
    await this.close();
  }
}

/** A named stateful session in the worker (see `CodeModeClient.session`). */
export class Session {
  constructor(client, id, opts = {}) {
    this.client = client;
    this.id = id;
    this.options = opts;
  }

  /** Run one turn; resolves with its receipt (plus `session: {id, turns, variables}`). */
  eval(code, opts = {}) {
    return this.client.runCode(code, { ...this.options, ...opts, session_id: this.id });
  }

  /** Run one turn and return its result value directly, throwing a `SandboxError` on failure. */
  async evalValue(code, opts = {}) {
    const r = await this.eval(code, opts);
    if (!r.ok) throw errorFromReceipt(r);
    return r.result;
  }

  /** Save this session's state as snapshot `snapshotId` (O(1)). */
  snapshot(snapshotId) {
    return this.client.sessionManage("snapshot", { session_id: this.id, snapshot_id: snapshotId });
  }

  /** Rewind this session to snapshot `snapshotId`. */
  restore(snapshotId) {
    return this.client.sessionManage("restore", { session_id: this.id, snapshot_id: snapshotId });
  }

  /** Back to the server's mounts only (no variables, functions or written files). */
  reset() {
    return this.client.sessionManage("reset", { session_id: this.id });
  }

  /** Delete this session (frees its place under the session cap). */
  delete() {
    return this.client.sessionManage("delete", { session_id: this.id });
  }

  /** Fork snapshot `snapshotId` into a new session `newId`. */
  fork(snapshotId, newId, opts = {}) {
    return this.client.fork(snapshotId, newId, opts);
  }

  async [Symbol.asyncDispose]() {
    try {
      await this.delete();
    } catch {
      // Session may already be deleted or worker already closed.
    }
  }
}

/** The sandbox as a small async API over one `CodeModeClient` worker. */
export class Sandbox extends CodeModeClient {
  /** Python 3 by default; `options` set the worker's (maximum) budgets. */
  static strictPython(options = {}) {
    return this.start(options);
  }

  /** Run `code`; resolves with the receipt. */
  eval(code, opts = {}) {
    return this.runCode(code, opts);
  }

  /** Run `code` and return its result value directly, throwing a `SandboxError` on failure. */
  async evalValue(code, opts = {}) {
    const r = await this.eval(code, opts);
    if (!r.ok) throw errorFromReceipt(r);
    return r.result;
  }

  /** Check `code` without running it. */
  check(code, opts = {}) {
    return this.checkCode(code, opts);
  }

  /** The worker's limits, capabilities, modules and tools. */
  info() {
    return this.sandboxInfo();
  }
}

export default Sandbox;
