"""Run untrusted Python 3 code in the PotatoLang sandbox, from Python.

Zero dependencies: the standard library and ``ctypes`` over ``libptl_sandbox_c``.

    from potatolang_sandbox import Sandbox

    sb = Sandbox.strict_python(fuel=200_000).with_virtual_text("sales.csv", "day,amount\\nmon,3\\n")
    r = sb.eval("rows = csv.read('sales.csv')[1:]\\nsum(int(r[1]) for r in rows)")
    assert r.ok and r.result == 3

Stateful sessions: ``ws = sb.workspace()`` keeps variables, functions and virtual files across
``ws.eval(...)`` turns (a failed turn changes nothing); ``ws.snapshot()``, ``snap.fork()`` and
``ws.restore(snap)`` are O(1) copy-on-write.

Every run is deny-by-default (no real disk, network, env, subprocess or FFI: error R222) and
stops at hard budgets: fuel (R223), live heap memory (R224), wall time (R225), output (R226).
``try``/``except`` inside the program can never catch these.

The shared library is found in this order: ``$PTL_SANDBOX_LIB``; next to this module; the
repository's ``potato_lang/target/{release,debug}`` (so it works straight from a checkout).
"""

from __future__ import annotations

import ctypes
import json
import os
import sys
import threading
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional

__all__ = [
    "Sandbox",
    "Workspace",
    "WorkspaceSnapshot",
    "CompiledProgram",
    "Receipt",
    "SandboxError",
    "CompileError",
    "SandboxRunError",
    "library_path",
    "version",
]

# ---------------------------------------------------------------------------------------------
# the shared library


def _lib_names() -> List[str]:
    if sys.platform == "darwin":
        return ["libptl_sandbox_c.dylib"]
    if sys.platform == "win32":
        return ["ptl_sandbox_c.dll"]
    return ["libptl_sandbox_c.so"]


def _candidates() -> List[Path]:
    out: List[Path] = []
    env = os.environ.get("PTL_SANDBOX_LIB")
    if env:
        out.append(Path(env))
    here = Path(__file__).resolve().parent
    for name in _lib_names():
        out.append(here / name)
    # bindings/python/potatolang_sandbox -> repository root
    for root in [here.parents[2], Path.cwd()]:
        for profile in ("release", "debug"):
            for name in _lib_names():
                out.append(root / "potato_lang" / "target" / profile / name)
                out.append(root / "ptl_sandbox_c" / "target" / profile / name)
    return out


def library_path() -> Path:
    """The shared library this module loads (raises ``OSError`` when none is found)."""
    env = os.environ.get("PTL_SANDBOX_LIB")
    if env and not Path(env).is_file():
        raise OSError(f"PTL_SANDBOX_LIB={env} is not a file")
    for p in _candidates():
        if p.is_file():
            return p
    raise OSError(
        "libptl_sandbox_c not found. Build it with:\n"
        "  CARGO_TARGET_DIR=potato_lang/target cargo build --release --manifest-path ptl_sandbox_c/Cargo.toml\n"
        "or set PTL_SANDBOX_LIB to its path."
    )


_REPLY = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int)
_TOOL_CB = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, _REPLY, ctypes.c_void_p)


class _PtlScalarOut(ctypes.Structure):
    _fields_ = [
        ("tag", ctypes.c_uint8),
        ("_pad", ctypes.c_uint8 * 7),
        ("i64_val", ctypes.c_int64),
        ("f64_val", ctypes.c_double),
    ]


class _PtlReceiptFlat(ctypes.Structure):
    _fields_ = [
        ("ok", ctypes.c_uint8),
        ("deterministic", ctypes.c_uint8),
        ("result_tag", ctypes.c_uint8),
        ("flags", ctypes.c_uint8),
        ("exit_code", ctypes.c_int32),
        ("result_i64", ctypes.c_int64),
        ("result_f64", ctypes.c_double),
        ("fuel_used", ctypes.c_uint64),
        ("memory_peak_bytes", ctypes.c_size_t),
        ("native_calls", ctypes.c_uint64),
        ("elapsed_ms", ctypes.c_double),
        ("stdout_len", ctypes.c_size_t),
        ("result_len", ctypes.c_size_t),
    ]


_lib: Optional[ctypes.CDLL] = None
_lib_lock = threading.Lock()
_fn_scalar: Any = None
_fn_flat: Any = None
_fn_value_buf: Any = None
_fn_eval_flat: Any = None
_fn_eval_scalar: Any = None
_string_at = ctypes.string_at


def _load() -> ctypes.CDLL:
    global _lib, _fn_scalar, _fn_flat, _fn_value_buf, _fn_eval_flat, _fn_eval_scalar
    if _lib is not None:
        return _lib
    with _lib_lock:
        if _lib is None:
            lib = ctypes.CDLL(str(library_path()))
            # Owned strings come back as raw pointers so they can be freed by the library.
            lib.ptl_sandbox_version.restype = ctypes.c_char_p
            lib.ptl_sandbox_version.argtypes = []
            lib.ptl_sandbox_eval_json.restype = ctypes.c_void_p
            lib.ptl_sandbox_eval_json.argtypes = [ctypes.c_char_p]
            lib.ptl_sandbox_eval_with_tools_json.restype = ctypes.c_void_p
            lib.ptl_sandbox_eval_with_tools_json.argtypes = [ctypes.c_char_p, _TOOL_CB, ctypes.c_void_p]
            lib.ptl_sandbox_compile.restype = ctypes.c_void_p
            lib.ptl_sandbox_compile.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.POINTER(ctypes.c_void_p)]
            lib.ptl_sandbox_compile_json.restype = ctypes.c_void_p
            lib.ptl_sandbox_compile_json.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_void_p)]
            lib.ptl_sandbox_eval_compiled_json.restype = ctypes.c_void_p
            lib.ptl_sandbox_eval_compiled_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
            lib.ptl_sandbox_eval_compiled_with_tools_json.restype = ctypes.c_void_p
            lib.ptl_sandbox_eval_compiled_with_tools_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p, _TOOL_CB, ctypes.c_void_p]
            lib.ptl_sandbox_program_sha256.restype = ctypes.c_char_p
            lib.ptl_sandbox_program_sha256.argtypes = [ctypes.c_void_p]
            lib.ptl_sandbox_free_program.restype = None
            lib.ptl_sandbox_free_program.argtypes = [ctypes.c_void_p]
            lib.ptl_sandbox_free_string.restype = None
            lib.ptl_sandbox_free_string.argtypes = [ctypes.c_void_p]
            lib.ptl_sandbox_runner_new.restype = ctypes.c_void_p
            lib.ptl_sandbox_runner_new.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_void_p)]
            lib.ptl_sandbox_runner_new_with_tools.restype = ctypes.c_void_p
            lib.ptl_sandbox_runner_new_with_tools.argtypes = [ctypes.c_char_p, _TOOL_CB, ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)]
            lib.ptl_sandbox_runner_run_compiled.restype = ctypes.c_void_p
            lib.ptl_sandbox_runner_run_compiled.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
            lib.ptl_sandbox_runner_run_compiled_value.restype = ctypes.c_void_p
            lib.ptl_sandbox_runner_run_compiled_value.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(ctypes.c_int)]
            try:
                f = lib.ptl_sandbox_runner_run_compiled_value_buf
                f.restype = ctypes.c_void_p
                f.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(ctypes.c_int), ctypes.c_char_p, ctypes.c_size_t]
                _fn_value_buf = f
            except AttributeError:  # an older library: the owned-string call only
                _fn_value_buf = None
            try:
                f = lib.ptl_sandbox_runner_run_compiled_scalar
                f.restype = ctypes.c_void_p
                f.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(_PtlScalarOut), ctypes.c_void_p, ctypes.c_size_t]
                _fn_scalar = f
            except AttributeError:
                _fn_scalar = None
            try:
                f = lib.ptl_sandbox_runner_run_compiled_flat
                f.restype = ctypes.c_void_p
                f.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(_PtlReceiptFlat), ctypes.c_void_p, ctypes.c_size_t]
                _fn_flat = f
            except AttributeError:
                _fn_flat = None
            try:
                f = lib.ptl_sandbox_runner_eval_flat
                f.restype = ctypes.c_void_p
                f.argtypes = [
                    ctypes.c_void_p,
                    ctypes.c_char_p,
                    ctypes.c_size_t,
                    ctypes.c_char_p,
                    ctypes.POINTER(_PtlReceiptFlat),
                    ctypes.c_void_p,
                    ctypes.c_size_t,
                ]
                _fn_eval_flat = f
            except AttributeError:
                _fn_eval_flat = None
            try:
                f = lib.ptl_sandbox_runner_eval_scalar
                f.restype = ctypes.c_void_p
                f.argtypes = [
                    ctypes.c_void_p,
                    ctypes.c_char_p,
                    ctypes.c_size_t,
                    ctypes.c_char_p,
                    ctypes.POINTER(_PtlScalarOut),
                    ctypes.c_void_p,
                    ctypes.c_size_t,
                ]
                _fn_eval_scalar = f
            except AttributeError:
                _fn_eval_scalar = None
            lib.ptl_sandbox_runner_free.restype = None
            lib.ptl_sandbox_runner_free.argtypes = [ctypes.c_void_p]
            if hasattr(lib, "ptl_sandbox_workspace_new"):
                lib.ptl_sandbox_workspace_new.restype = ctypes.c_void_p
                lib.ptl_sandbox_workspace_new.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_void_p)]
                lib.ptl_sandbox_workspace_new_with_tools.restype = ctypes.c_void_p
                lib.ptl_sandbox_workspace_new_with_tools.argtypes = [ctypes.c_char_p, _TOOL_CB, ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)]
                lib.ptl_sandbox_workspace_eval.restype = ctypes.c_void_p
                lib.ptl_sandbox_workspace_eval.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
                lib.ptl_sandbox_workspace_variables.restype = ctypes.c_void_p
                lib.ptl_sandbox_workspace_variables.argtypes = [ctypes.c_void_p]
                lib.ptl_sandbox_workspace_snapshot.restype = ctypes.c_void_p
                lib.ptl_sandbox_workspace_snapshot.argtypes = [ctypes.c_void_p]
                lib.ptl_sandbox_snapshot_fork.restype = ctypes.c_void_p
                lib.ptl_sandbox_snapshot_fork.argtypes = [ctypes.c_void_p]
                lib.ptl_sandbox_workspace_restore.restype = ctypes.c_int
                lib.ptl_sandbox_workspace_restore.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
                lib.ptl_sandbox_workspace_reset.restype = ctypes.c_int
                lib.ptl_sandbox_workspace_reset.argtypes = [ctypes.c_void_p]
                lib.ptl_sandbox_workspace_free.restype = None
                lib.ptl_sandbox_workspace_free.argtypes = [ctypes.c_void_p]
                lib.ptl_sandbox_snapshot_free.restype = None
                lib.ptl_sandbox_snapshot_free.argtypes = [ctypes.c_void_p]
            _lib = lib
    return _lib


def _take_string(lib: ctypes.CDLL, ptr: Optional[int]) -> str:
    """Copy and free a string the library returned."""
    if not ptr:
        raise RuntimeError("ptl_sandbox returned NULL")
    try:
        return ctypes.string_at(ptr).decode("utf-8", errors="replace")
    finally:
        lib.ptl_sandbox_free_string(ptr)


# Bytes of the per-sandbox buffer for flat/scalar fast paths (longer ones fall back to owned strings).
_VALUE_BUF = 1024

_JSON_CONSTANTS = {"null": None, "true": True, "false": False}


def _result_value(text: str) -> Any:
    """``json.loads`` for a result, with the common scalars (``null``, booleans, ASCII
    integers) parsed directly: ``json.loads`` costs about a microsecond even for ``"7"``."""
    v = _JSON_CONSTANTS.get(text, _JSON_CONSTANTS)
    if v is not _JSON_CONSTANTS:
        return v
    digits = text[1:] if text[:1] == "-" else text
    if digits.isascii() and digits.isdigit():
        return int(text)
    return json.loads(text)


def version() -> str:
    """The PotatoLang version of the loaded library."""
    return _load().ptl_sandbox_version().decode()


# ---------------------------------------------------------------------------------------------
# receipts


_LIMIT_CODES = frozenset(("R223", "R224", "R225", "R226", "I700", "I701", "I702"))


class PotatoError(Exception):
    """Common base class for all PotatoLang sandbox exceptions."""


@dataclass(frozen=True)
class SandboxError(PotatoError):
    """Why a run failed: ``code`` is stable (R222 capability, R223 fuel, R224 memory, R225 time,
    R226 output, E1xx check errors, ``EXIT`` for ``exit(n)`` with ``n != 0`` from
    ``Sandbox.eval_compiled_value``, ...); ``line``/``col`` point into the submitted source.

    It is data in ``Receipt.error`` and the exception ``Sandbox.eval_compiled_value`` raises."""

    code: str
    message: str
    hint: Optional[str] = None
    line: int = 0
    col: int = 0
    symbol: Optional[str] = None

    @property
    def is_limit(self) -> bool:
        """True when the error was a fuel, memory, wall-time, or output budget limit."""
        return self.code in _LIMIT_CODES

    @property
    def is_capability_denied(self) -> bool:
        """True when the error was a denied capability (R222)."""
        return self.code == "R222"

    def __str__(self) -> str:
        at = f"line {self.line}:{self.col}: " if self.line else ""
        hint = f" (hint: {self.hint})" if self.hint else ""
        return f"{at}{self.code} {self.message}{hint}"


@dataclass(frozen=True)
class Receipt:
    """The outcome of one sandboxed run (``ptl.receipt/1``)."""

    ok: bool
    exit_code: int
    result: Any
    stdout: str
    fuel_used: int
    memory_peak_bytes: int
    native_calls: int
    elapsed_ms: float
    source_sha256: str
    deterministic: bool
    tool_calls: List[Dict[str, Any]] = field(default_factory=list)
    capabilities_denied: List[str] = field(default_factory=list)
    files: Dict[str, str] = field(default_factory=dict)
    error: Optional[SandboxError] = None
    raw_json: str = field(default_factory=str)

    @classmethod
    def from_json(cls, text: str) -> "Receipt":
        d = json.loads(text)
        e = d.get("error")
        # The fields directly (a frozen dataclass's __init__ pays a guarded setattr per field).
        r = object.__new__(cls)
        r.__dict__.update(
            ok=bool(d.get("ok")),
            exit_code=int(d.get("exit_code", 1)),
            result=d.get("result"),
            stdout=d.get("stdout", ""),
            fuel_used=int(d.get("fuel_used", 0)),
            memory_peak_bytes=int(d.get("memory_peak_bytes", 0)),
            native_calls=int(d.get("native_calls", 0)),
            elapsed_ms=float(d.get("elapsed_ms") or 0.0),
            source_sha256=d.get("source_sha256", ""),
            deterministic=bool(d.get("deterministic", True)),
            tool_calls=list(d.get("tool_calls") or []),
            capabilities_denied=list(d.get("capabilities_denied") or []),
            files=dict(d.get("files") or {}),
            error=_error(e) if e else None,
            raw_json=text,
        )
        return r

    def __getattr__(self, name: str) -> Any:
        if name == "raw_json":
            text = json.dumps(
                {
                    "schema": "ptl.receipt/1",
                    "ok": self.ok,
                    "exit_code": self.exit_code,
                    "result": self.result,
                    "stdout": self.stdout,
                    "error": None
                    if self.error is None
                    else {
                        "code": self.error.code,
                        "message": self.error.message,
                        "hint": self.error.hint,
                        "line": self.error.line,
                        "col": self.error.col,
                        "symbol": self.error.symbol,
                    },
                    "fuel_used": self.fuel_used,
                    "memory_peak_bytes": self.memory_peak_bytes,
                    "elapsed_ms": round(self.elapsed_ms, 3),
                    "deterministic": self.deterministic,
                    "source_sha256": self.source_sha256,
                    "tool_calls": self.tool_calls,
                    "capabilities_denied": self.capabilities_denied,
                    "virtual_files_written": sorted(self.files),
                    "native_calls": self.native_calls,
                    "files": self.files,
                },
                separators=(",", ":"),
            )
            self.__dict__["raw_json"] = text
            return text
        raise AttributeError(name)

    @property
    def error_code(self) -> Optional[str]:
        return self.error.code if self.error else None

    def raise_for_error(self) -> "Receipt":
        """Return self, or raise a ``SandboxRunError`` subclass when the run failed."""
        if not self.ok:
            if self.error is not None:
                if self.error.is_capability_denied:
                    raise CapabilityDeniedError(self)
                if self.error.is_limit:
                    raise BudgetExceededError(self)
            raise SandboxRunError(self)
        return self


def _error(e: Dict[str, Any]) -> SandboxError:
    return SandboxError(**{k: e.get(k) for k in ("code", "message", "hint", "line", "col", "symbol")})


class SandboxRunError(PotatoError):
    """A failed run, from ``Receipt.raise_for_error`` or ``Sandbox.eval_value``."""

    def __init__(self, receipt: Receipt):
        self.receipt = receipt
        super().__init__(str(receipt.error) if receipt.error else f"exit code {receipt.exit_code}")

    @property
    def error(self) -> Optional[SandboxError]:
        return self.receipt.error

    @property
    def code(self) -> Optional[str]:
        return self.receipt.error_code


class BudgetExceededError(SandboxRunError):
    """The sandbox stopped a run for exceeding fuel, memory, wall-time, or output limits."""


class CapabilityDeniedError(SandboxRunError):
    """The sandbox denied a forbidden capability (R222)."""


class CompileError(PotatoError):
    """``Sandbox.compile`` found errors; ``receipt`` holds them."""

    def __init__(self, receipt: Receipt):
        self.receipt = receipt
        super().__init__(str(receipt.error) if receipt.error else "compile failed")

    @property
    def error(self) -> Optional[SandboxError]:
        return self.receipt.error

    @property
    def code(self) -> Optional[str]:
        return self.receipt.error_code


# ---------------------------------------------------------------------------------------------
# compiled programs


class CompiledProgram:
    """A program parsed, checked and compiled once. Run it with ``Sandbox.eval_compiled``.

    Free it with ``close()`` or a ``with`` block (``__del__`` frees it too). It may be shared
    across threads and sandboxes."""

    def __init__(self, handle: int, lib: ctypes.CDLL):
        self._handle: Optional[int] = handle
        self._lib = lib
        self.source_sha256: str = lib.ptl_sandbox_program_sha256(handle).decode()

    @property
    def closed(self) -> bool:
        return self._handle is None

    def _ptr(self) -> int:
        if self._handle is None:
            raise ValueError("the compiled program is closed")
        return self._handle

    def close(self) -> None:
        handle, self._handle = self._handle, None
        if handle:
            self._lib.ptl_sandbox_free_program(handle)

    def __enter__(self) -> "CompiledProgram":
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    def __del__(self) -> None:
        try:
            self.close()
        except Exception:
            pass

    def __repr__(self) -> str:
        state = "closed" if self.closed else self.source_sha256[:12]
        return f"<CompiledProgram {state}>"


# ---------------------------------------------------------------------------------------------
# the sandbox

ToolFn = Callable[..., Any]


class Sandbox:
    """A sandbox policy plus virtual files, inputs and host tools.

    Builder methods return ``self``, so calls chain. Every run gets a fresh VM, heap, virtual
    filesystem and budget. ``eval_compiled`` and ``eval_compiled_value`` run on a native runner
    the sandbox keeps (made again whenever the policy, files, inputs or tools change); free it
    with ``close()`` or a ``with`` block (``__del__`` frees it too)."""

    # Changing one of these rebuilds the native runner before the next compiled run.
    _POLICY = frozenset(("dialect", "fuel", "memory_mb", "timeout_ms", "output_kb", "jit", "deterministic", "seed"))

    def __setattr__(self, name: str, value: Any) -> None:
        object.__setattr__(self, name, value)
        if name in Sandbox._POLICY:
            object.__setattr__(self, "_version", self.__dict__.get("_version", 0) + 1)

    def __init__(
        self,
        *,
        dialect: str = "py",
        fuel: int = 1_000_000,
        memory_mb: int = 32,
        timeout_ms: int = 2000,
        output_kb: int = 64,
        jit: bool = True,
        deterministic: bool = True,
        seed: int = 0,
    ):
        if dialect not in ("py", "ptl"):
            raise ValueError("dialect must be 'py' or 'ptl'")
        self.dialect = dialect
        self.fuel = fuel
        self.memory_mb = memory_mb
        self.timeout_ms = timeout_ms
        self.output_kb = output_kb
        self.jit = jit
        self.deterministic = deterministic
        self.seed = seed
        self._files: Dict[str, str] = {}
        self._read_only: Dict[str, str] = {}
        self._inputs: Dict[str, Any] = {}
        self._hosts: List[str] = []
        self._tools: Dict[str, ToolFn] = {}
        self._version = 0  # bumped by every builder call (invalidates the cached request)
        self._compiled_req: Optional[tuple] = None
        # The native runner of compiled runs: (key, handle, callback kept alive).
        self._runner: Optional[tuple] = None
        self._runner_lock = threading.Lock()
        self._escaped: List[BaseException] = []
        self._ok = ctypes.c_int(0)
        self._ok_ref = ctypes.byref(self._ok)
        # Reusable C structs & scratch buffer for flat receipt and binary scalar fast paths.
        self._scalar_out = _PtlScalarOut()
        self._scalar_ref = ctypes.byref(self._scalar_out)
        self._flat_out = _PtlReceiptFlat()
        self._flat_ref = ctypes.byref(self._flat_out)
        self._value_buf = ctypes.create_string_buffer(_VALUE_BUF)
        self._value_buf_ptr = ctypes.addressof(self._value_buf)

    @classmethod
    def strict_python(cls, **limits: Any) -> "Sandbox":
        """Python 3 syntax; deny everything; fuel 1,000,000; 32 MiB; 2 s; 64 KiB output."""
        return cls(dialect="py", **limits)

    @classmethod
    def strict(cls, **limits: Any) -> "Sandbox":
        """As ``strict_python`` for programs in PotatoLang syntax."""
        return cls(dialect="ptl", **limits)

    # ---- builders ----

    def with_virtual_text(self, path: str, text: str) -> "Sandbox":
        """A writable virtual file (writes stay in the sandbox; see ``Receipt.files``)."""
        self._files[path] = text
        self._version += 1
        return self

    def with_read_only_file(self, path: str, text: str) -> "Sandbox":
        """A read-only virtual file (writes fail with R222)."""
        self._read_only[path] = text
        self._version += 1
        return self

    def with_input(self, name: str, value: Any) -> "Sandbox":
        """Bind ``name`` to a JSON-compatible value before the program runs."""
        # A JSON copy: fails early on non-JSON data, and later changes to `value` do not leak in.
        self._inputs[name] = json.loads(json.dumps(value))
        self._version += 1
        return self

    def allow_host(self, domain: str) -> "Sandbox":
        """Let ``requests.*`` reach ``domain`` (exact, or ``*.example.com``)."""
        self._hosts.append(domain)
        self._version += 1
        return self

    def register_tool(self, name: str, fn: ToolFn) -> "Sandbox":
        """Expose ``fn`` to programs as ``tools.NAME(...)``. Arguments and the return value are
        JSON data; an exception becomes a failed tool call (R218) the program may catch."""
        if not callable(fn):
            raise TypeError("fn must be callable")
        self._tools[name] = fn
        self._version += 1
        return self

    # ---- running ----

    def _request(self, code: Optional[str] = None) -> Dict[str, Any]:
        req: Dict[str, Any] = {
            "dialect": self.dialect,
            "fuel": self.fuel,
            "memory_mb": self.memory_mb,
            "timeout_ms": self.timeout_ms,
            "output_kb": self.output_kb,
            "jit": self.jit,
            "deterministic": self.deterministic,
            "seed": self.seed,
        }
        if code is not None:
            req["code"] = code
        if self._inputs:
            req["inputs"] = self._inputs
        if self._files:
            req["files"] = self._files
        if self._read_only:
            req["read_only_files"] = self._read_only
        if self._hosts:
            req["allow_hosts"] = self._hosts
        if self._tools:
            req["tools"] = list(self._tools)
        return req

    def _with_tools(self, call: Callable[[Any], Optional[int]]) -> Receipt:
        """Run ``call(cb)`` with a ctypes callback that dispatches to the registered tools."""
        lib = _load()
        escaped: List[BaseException] = []
        tools = self._tools

        def dispatch(_user: Any, name: bytes, args_json: bytes, reply: Any, ctx: Any) -> None:
            try:
                fn = tools[name.decode()]
                args = json.loads(args_json.decode())
                value = fn(*args)
                text = json.dumps(value)
            except Exception as e:  # the program sees a failed tool call
                reply(ctx, f"{type(e).__name__}: {e}".encode(), 1)
                return
            except BaseException as e:  # KeyboardInterrupt, SystemExit: re-raised after the run
                escaped.append(e)
                reply(ctx, b"the host interrupted the tool call", 1)
                return
            reply(ctx, text.encode(), 0)

        cb = _TOOL_CB(dispatch)  # referenced until the call returns
        receipt = Receipt.from_json(_take_string(lib, call(cb)))
        if escaped:
            raise escaped[0]
        return receipt

    def _eval_json(self, code: str) -> Receipt:
        """Fallback JSON request path for eval (when runner is unavailable or policy is invalid)."""
        lib = _lib or _load()
        req = json.dumps(self._request(code)).encode()
        if self._tools:
            return self._with_tools(lambda cb: lib.ptl_sandbox_eval_with_tools_json(req, cb, None))
        return Receipt.from_json(_take_string(lib, lib.ptl_sandbox_eval_json(req)))

    def eval(self, code: str) -> Receipt:
        """Check, compile and run ``code`` once."""
        lib = _lib or _load()
        run_eval_flat = _fn_eval_flat
        if run_eval_flat is not None:
            code_bytes = code.encode("utf-8")
            with self._runner_lock:
                runner = self._runner
                handle = runner[1] if runner is not None and runner[0] == self._version else self._runner_handle(lib)
                if handle is not None:
                    flat = self._flat_out
                    buf_ptr = self._value_buf_ptr
                    owned = run_eval_flat(
                        handle, code_bytes, len(code_bytes), None, self._flat_ref, buf_ptr, _VALUE_BUF
                    )
                    if self._escaped:
                        if owned:
                            lib.ptl_sandbox_free_string(owned)
                        self._rethrow()
                    if flat.flags == 0:
                        slen = flat.stdout_len
                        rlen = flat.result_len
                        stdout = _string_at(buf_ptr, slen).decode("utf-8", errors="replace") if slen else ""
                        tag = flat.result_tag
                        if tag == 2:
                            result: Any = flat.result_i64
                        elif tag == 0:
                            result = None
                        elif tag == 3:
                            result = flat.result_f64
                        elif tag == 1:
                            result = bool(flat.result_i64)
                        elif tag == 8:
                            result = _string_at(buf_ptr + slen, rlen).decode("utf-8", errors="replace")
                        else:
                            result = json.loads(_string_at(buf_ptr + slen, rlen).decode("utf-8", errors="replace"))
                        sha = _string_at(buf_ptr + slen + rlen, 64).decode("ascii")
                        r = object.__new__(Receipt)
                        object.__setattr__(
                            r,
                            "__dict__",
                            {
                                "ok": bool(flat.ok),
                                "exit_code": flat.exit_code,
                                "result": result,
                                "stdout": stdout,
                                "fuel_used": flat.fuel_used,
                                "memory_peak_bytes": flat.memory_peak_bytes,
                                "native_calls": flat.native_calls,
                                "elapsed_ms": flat.elapsed_ms,
                                "source_sha256": sha,
                                "deterministic": bool(flat.deterministic),
                                "tool_calls": [],
                                "capabilities_denied": [],
                                "files": {},
                                "error": None,
                            },
                        )
                        return r
                    text = (
                        _take_string(lib, owned)
                        if owned
                        else _string_at(buf_ptr, flat.result_len).decode("utf-8", errors="replace")
                    )
                    return Receipt.from_json(text)
        return self._eval_json(code)

    def eval_value(self, code: str) -> Any:
        """Check, compile, and run ``code`` once, returning its result value directly.
        Raises ``CapabilityDeniedError``, ``BudgetExceededError``, or ``SandboxRunError`` on failure."""
        lib = _lib or _load()
        run_eval_scalar = _fn_eval_scalar
        if run_eval_scalar is not None:
            code_bytes = code.encode("utf-8")
            with self._runner_lock:
                runner = self._runner
                handle = runner[1] if runner is not None and runner[0] == self._version else self._runner_handle(lib)
                if handle is not None:
                    out = self._scalar_out
                    buf_ptr = self._value_buf_ptr
                    owned = run_eval_scalar(
                        handle, code_bytes, len(code_bytes), None, self._scalar_ref, buf_ptr, _VALUE_BUF
                    )
                    if self._escaped:
                        if owned:
                            lib.ptl_sandbox_free_string(owned)
                        self._rethrow()
                    tag = out.tag
                    if tag == 2:
                        return out.i64_val
                    if tag == 0:
                        return None
                    if tag == 3:
                        return out.f64_val
                    if tag == 1:
                        return bool(out.i64_val)
                    if tag == 8:
                        return _string_at(buf_ptr, out.i64_val).decode("utf-8", errors="replace")
                    if tag == 4:
                        return json.loads(_string_at(buf_ptr, out.i64_val).decode("utf-8", errors="replace"))
                    if tag == 5:
                        return json.loads(_take_string(lib, owned))
                    text = (
                        _string_at(buf_ptr, out.i64_val).decode("utf-8", errors="replace")
                        if tag == 6
                        else _take_string(lib, owned)
                    )
                    Receipt.from_json(text).raise_for_error()
        return self.eval(code).raise_for_error().result

    def compile(self, code: str) -> CompiledProgram:
        """Compile ``code`` once for this sandbox's dialect and inputs (raises ``CompileError``)."""
        lib = _load()
        req = {"code": code, "dialect": self.dialect}
        for key, value in (("inputs", self._inputs), ("files", self._files), ("read_only_files", self._read_only)):
            if value:
                req[key] = value
        err = ctypes.c_void_p()
        handle = lib.ptl_sandbox_compile_json(json.dumps(req).encode(), ctypes.byref(err))
        if not handle:
            raise CompileError(Receipt.from_json(_take_string(lib, err.value)))
        return CompiledProgram(handle, lib)

    def _compiled_request(self) -> bytes:
        """The encoded request of a compiled run, reused while the sandbox is unchanged."""
        key = (self._version, self.fuel, self.memory_mb, self.timeout_ms, self.output_kb, self.jit, self.deterministic, self.seed)
        cached = self._compiled_req
        if cached is not None and cached[0] == key:
            return cached[1]
        req = self._request()
        req.pop("dialect")
        data = json.dumps(req).encode()
        self._compiled_req = (key, data)
        return data

    def _eval_compiled_request(self, program: CompiledProgram) -> Receipt:
        """A compiled run from a request (the path when no runner can be made)."""
        lib = _load()
        data = self._compiled_request()
        ptr = program._ptr()
        if self._tools:
            return self._with_tools(lambda cb: lib.ptl_sandbox_eval_compiled_with_tools_json(ptr, data, cb, None))
        return Receipt.from_json(_take_string(lib, lib.ptl_sandbox_eval_compiled_json(ptr, data)))

    def _runner_handle(self, lib: ctypes.CDLL) -> Optional[int]:
        """The native runner for the current policy (call with ``_runner_lock`` held), or None
        when the policy is invalid (the request path then reports why)."""
        key = self._version
        if self._runner is not None and self._runner[0] == key:
            return self._runner[1]
        self._free_runner()
        data = json.dumps(self._request()).encode()
        err = ctypes.c_void_p()
        cb = None
        if self._tools:
            tools = dict(self._tools)
            escaped = self._escaped

            def dispatch(_user: Any, name: bytes, args_json: bytes, reply: Any, ctx: Any) -> None:
                try:
                    fn = tools[name.decode()]
                    value = fn(*json.loads(args_json.decode()))
                    text = json.dumps(value)
                except Exception as e:  # the program sees a failed tool call
                    reply(ctx, f"{type(e).__name__}: {e}".encode(), 1)
                    return
                except BaseException as e:  # KeyboardInterrupt, SystemExit: re-raised after the run
                    escaped.append(e)
                    reply(ctx, b"the host interrupted the tool call", 1)
                    return
                reply(ctx, text.encode(), 0)

            cb = _TOOL_CB(dispatch)  # kept alive with the runner
            handle = lib.ptl_sandbox_runner_new_with_tools(data, cb, None, ctypes.byref(err))
        else:
            handle = lib.ptl_sandbox_runner_new(data, ctypes.byref(err))
        if err.value:
            lib.ptl_sandbox_free_string(err.value)
        if not handle:
            return None
        self._runner = (key, handle, cb)
        return handle

    def _free_runner(self) -> None:
        runner, self._runner = self._runner, None
        if runner is not None and _lib is not None:
            _lib.ptl_sandbox_runner_free(runner[1])

    def _rethrow(self) -> None:
        if self._escaped:
            e = self._escaped[0]
            self._escaped.clear()
            raise e

    def eval_compiled(self, program: CompiledProgram) -> Receipt:
        """Run a compiled program under this sandbox's policy, files, inputs and tools."""
        lib = _lib or _load()
        ptr = program._handle
        if ptr is None:
            raise ValueError("the compiled program is closed")
        with self._runner_lock:
            runner = self._runner
            handle = runner[1] if runner is not None and runner[0] == self._version else self._runner_handle(lib)
            if handle is not None:
                run_flat = _fn_flat
                if run_flat is not None:
                    flat = self._flat_out
                    buf_ptr = self._value_buf_ptr
                    owned = run_flat(handle, ptr, self._flat_ref, buf_ptr, _VALUE_BUF)
                    if self._escaped:
                        if owned:
                            lib.ptl_sandbox_free_string(owned)
                        self._rethrow()
                    if flat.flags == 0:
                        slen = flat.stdout_len
                        stdout = _string_at(buf_ptr, slen).decode("utf-8", errors="replace") if slen else ""
                        tag = flat.result_tag
                        if tag == 2:
                            result: Any = flat.result_i64
                        elif tag == 0:
                            result = None
                        elif tag == 3:
                            result = flat.result_f64
                        elif tag == 1:
                            result = bool(flat.result_i64)
                        elif tag == 8:
                            result = _string_at(buf_ptr + slen, flat.result_len).decode("utf-8", errors="replace")
                        else:
                            result = json.loads(_string_at(buf_ptr + slen, flat.result_len).decode("utf-8", errors="replace"))
                        r = object.__new__(Receipt)
                        object.__setattr__(
                            r,
                            "__dict__",
                            {
                                "ok": bool(flat.ok),
                                "exit_code": flat.exit_code,
                                "result": result,
                                "stdout": stdout,
                                "fuel_used": flat.fuel_used,
                                "memory_peak_bytes": flat.memory_peak_bytes,
                                "native_calls": flat.native_calls,
                                "elapsed_ms": flat.elapsed_ms,
                                "source_sha256": program.source_sha256,
                                "deterministic": bool(flat.deterministic),
                                "tool_calls": [],
                                "capabilities_denied": [],
                                "files": {},
                                "error": None,
                            },
                        )
                        return r
                    text = (
                        _take_string(lib, owned)
                        if owned
                        else _string_at(buf_ptr, flat.result_len).decode("utf-8", errors="replace")
                    )
                    return Receipt.from_json(text)
                text = _take_string(lib, lib.ptl_sandbox_runner_run_compiled(handle, ptr))
                if self._escaped:
                    self._rethrow()
                return Receipt.from_json(text)
        return self._eval_compiled_request(program)

    def eval_compiled_value(self, program: CompiledProgram) -> Any:
        """Run a compiled program and return only its result (the value of the last
        expression, else of a global ``result``; ``None`` when there is neither). Raises
        ``SandboxError`` when the run fails. Same policy, capabilities and budgets as
        ``eval_compiled``, without making or parsing a receipt."""
        lib = _lib or _load()
        ptr = program._handle
        if ptr is None:
            raise ValueError("the compiled program is closed")
        with self._runner_lock:
            runner = self._runner
            handle = runner[1] if runner is not None and runner[0] == self._version else self._runner_handle(lib)
            if handle is not None:
                run_scalar = _fn_scalar
                if run_scalar is not None:
                    out = self._scalar_out
                    owned = run_scalar(handle, ptr, self._scalar_ref, self._value_buf_ptr, _VALUE_BUF)
                    if self._escaped:
                        if owned:
                            lib.ptl_sandbox_free_string(owned)
                        self._rethrow()
                    tag = out.tag
                    if tag == 2:
                        return out.i64_val
                    if tag == 0:
                        return None
                    if tag == 3:
                        return out.f64_val
                    if tag == 1:
                        return bool(out.i64_val)
                    if tag == 8:
                        return _string_at(self._value_buf_ptr, out.i64_val).decode("utf-8", errors="replace")
                    if tag == 4:
                        return json.loads(_string_at(self._value_buf_ptr, out.i64_val).decode("utf-8", errors="replace"))
                    if tag == 5:
                        return json.loads(_take_string(lib, owned))
                    if tag == 6:
                        raise _error(json.loads(_string_at(self._value_buf_ptr, out.i64_val).decode("utf-8", errors="replace")))
                    raise _error(json.loads(_take_string(lib, owned)))
                buf = self._value_buf
                run = _fn_value_buf
                if run is not None:
                    owned = run(handle, ptr, self._ok_ref, buf, _VALUE_BUF)
                    text = _take_string(lib, owned) if owned else buf.value.decode("utf-8", errors="replace")
                else:
                    text = _take_string(lib, lib.ptl_sandbox_runner_run_compiled_value(handle, ptr, self._ok_ref))
                if self._escaped:
                    self._rethrow()
                if self._ok.value:
                    return _result_value(text)
                raise _error(json.loads(text))
        r = self._eval_compiled_request(program)
        if r.error is not None:
            raise r.error
        if r.exit_code != 0:
            raise SandboxError("EXIT", f"the program exited with code {r.exit_code}")
        return r.result

    def workspace(self) -> "Workspace":
        """A stateful ``Workspace`` with this sandbox's policy, files, inputs and tools (a copy:
        later changes to the sandbox do not reach it). Its default turn dialect is the
        sandbox's."""
        lib = _load()
        if not hasattr(lib, "ptl_sandbox_workspace_new"):
            raise RuntimeError("the loaded libptl_sandbox_c has no workspaces; rebuild it")
        data = json.dumps(self._request()).encode()
        family = _Family()
        err = ctypes.c_void_p()
        if self._tools:
            family.cb = _TOOL_CB(_dispatcher(dict(self._tools), family.escaped))
            handle = lib.ptl_sandbox_workspace_new_with_tools(data, family.cb, None, ctypes.byref(err))
        else:
            handle = lib.ptl_sandbox_workspace_new(data, ctypes.byref(err))
        if not handle:
            receipt = Receipt.from_json(_take_string(lib, err.value))
            raise receipt.error or SandboxError("A606", "the workspace could not be made")
        return Workspace(handle, lib, family)

    def close(self) -> None:
        """Free the native runner (the sandbox stays usable; the next compiled run makes a
        new one)."""
        with self._runner_lock:
            self._free_runner()

    def __enter__(self) -> "Sandbox":
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    def __del__(self) -> None:
        try:
            self._free_runner()
        except Exception:
            pass

    def __repr__(self) -> str:
        return (
            f"<Sandbox {self.dialect} fuel={self.fuel} memory_mb={self.memory_mb} timeout_ms={self.timeout_ms}"
            f" files={len(self._files) + len(self._read_only)} tools={list(self._tools)}>"
        )


# ---------------------------------------------------------------------------------------------
# stateful workspaces


def _dispatcher(tools: Dict[str, ToolFn], escaped: List[BaseException]) -> Callable[..., None]:
    """The C tool callback body: JSON arguments in, JSON result (or error) out."""

    def dispatch(_user: Any, name: bytes, args_json: bytes, reply: Any, ctx: Any) -> None:
        try:
            fn = tools[name.decode()]
            value = fn(*json.loads(args_json.decode()))
            text = json.dumps(value)
        except Exception as e:  # the program sees a failed tool call
            reply(ctx, f"{type(e).__name__}: {e}".encode(), 1)
            return
        except BaseException as e:  # KeyboardInterrupt, SystemExit: re-raised after the run
            escaped.append(e)
            reply(ctx, b"the host interrupted the tool call", 1)
            return
        reply(ctx, text.encode(), 0)

    return dispatch


class _Family:
    """What a workspace and its snapshots and forks share: the tool callback (alive while any
    of them is), escaped exceptions, and one lock (the native family serves one call at a
    time; the lock makes threads wait instead of being refused)."""

    def __init__(self) -> None:
        self.cb: Any = None
        self.escaped: List[BaseException] = []
        self.lock = threading.RLock()

    def rethrow(self) -> None:
        if self.escaped:
            e = self.escaped[0]
            self.escaped.clear()
            raise e


def _busy() -> SandboxError:
    return SandboxError("A606", "the workspace family is busy (a call from inside a host tool?)")


class Workspace:
    """A stateful sandbox: each ``eval`` continues from the variables, functions, imports and
    virtual files the last successful turn left. A failed turn (compile error, runtime error,
    R222-R226) changes nothing. Each turn gets fresh fuel, time, output and memory budgets.

    ``snapshot()`` is O(1) and copy-on-write; ``WorkspaceSnapshot.fork()`` makes an independent
    workspace from it. Free with ``close()`` or a ``with`` block (``__del__`` frees it too)."""

    def __init__(self, handle: int, lib: ctypes.CDLL, family: _Family):
        self._handle: Optional[int] = handle
        self._lib = lib
        self._family = family

    @property
    def closed(self) -> bool:
        return self._handle is None

    def _ptr(self) -> int:
        if self._handle is None:
            raise ValueError("the workspace is closed")
        return self._handle

    def eval(self, code: str, dialect: Optional[str] = None) -> Receipt:
        """Run one turn (``dialect``: ``"py"``, ``"ptl"`` or ``None`` for the workspace's)."""
        if dialect is not None and dialect not in ("py", "ptl"):
            raise ValueError("dialect must be 'py' or 'ptl'")
        with self._family.lock:
            text = _take_string(self._lib, self._lib.ptl_sandbox_workspace_eval(self._ptr(), code.encode(), dialect.encode() if dialect else None))
            self._family.rethrow()
        return Receipt.from_json(text)

    def eval_value(self, code: str, dialect: Optional[str] = None) -> Any:
        """Run one turn and return its result value directly, raising on failure."""
        return self.eval(code, dialect=dialect).raise_for_error().result

    def variables(self) -> List[str]:
        """The names of the kept variables, in declaration order."""
        with self._family.lock:
            ptr = self._lib.ptl_sandbox_workspace_variables(self._ptr())
            if not ptr:
                raise _busy()
            return json.loads(_take_string(self._lib, ptr))

    def snapshot(self) -> "WorkspaceSnapshot":
        """The workspace's state now, in O(1)."""
        with self._family.lock:
            handle = self._lib.ptl_sandbox_workspace_snapshot(self._ptr())
        if not handle:
            raise _busy()
        return WorkspaceSnapshot(handle, self._lib, self._family)

    def restore(self, snap: "WorkspaceSnapshot") -> None:
        """Rewind to ``snap`` (it must come from this workspace or a fork of it)."""
        with self._family.lock:
            if snap._family is not self._family:
                raise ValueError("the snapshot belongs to another workspace family")
            if not self._lib.ptl_sandbox_workspace_restore(self._ptr(), snap._ptr()):
                raise _busy()

    def reset(self) -> None:
        """Back to the state the workspace was made with (its files and inputs only)."""
        with self._family.lock:
            if not self._lib.ptl_sandbox_workspace_reset(self._ptr()):
                raise _busy()

    def close(self) -> None:
        handle, self._handle = self._handle, None
        if handle:
            with self._family.lock:
                self._lib.ptl_sandbox_workspace_free(handle)

    def __enter__(self) -> "Workspace":
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    def __del__(self) -> None:
        try:
            self.close()
        except Exception:
            pass

    def __repr__(self) -> str:
        return "<Workspace closed>" if self.closed else f"<Workspace {self.variables()}>"


class WorkspaceSnapshot:
    """The complete state of a ``Workspace`` at one moment (O(1), copy-on-write). ``fork()``
    makes a new independent workspace from it; ``Workspace.restore`` rewinds to it. Free with
    ``close()`` or a ``with`` block (``__del__`` frees it too)."""

    def __init__(self, handle: int, lib: ctypes.CDLL, family: _Family):
        self._handle: Optional[int] = handle
        self._lib = lib
        self._family = family

    @property
    def closed(self) -> bool:
        return self._handle is None

    def _ptr(self) -> int:
        if self._handle is None:
            raise ValueError("the snapshot is closed")
        return self._handle

    def fork(self) -> Workspace:
        """A new workspace that starts from this snapshot (same host tools)."""
        with self._family.lock:
            handle = self._lib.ptl_sandbox_snapshot_fork(self._ptr())
        if not handle:
            raise _busy()
        return Workspace(handle, self._lib, self._family)

    def close(self) -> None:
        handle, self._handle = self._handle, None
        if handle:
            with self._family.lock:
                self._lib.ptl_sandbox_snapshot_free(handle)

    def __enter__(self) -> "WorkspaceSnapshot":
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    def __del__(self) -> None:
        try:
            self.close()
        except Exception:
            pass

    def __repr__(self) -> str:
        return "<WorkspaceSnapshot closed>" if self.closed else "<WorkspaceSnapshot>"


__all__ = [
    "BudgetExceededError",
    "CapabilityDeniedError",
    "CompileError",
    "CompiledProgram",
    "PotatoError",
    "Receipt",
    "Sandbox",
    "SandboxError",
    "SandboxRunError",
    "ToolFn",
    "Workspace",
    "WorkspaceSnapshot",
    "library_path",
    "version",
]
