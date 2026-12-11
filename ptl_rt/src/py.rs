//! I1: Python interop. CPython is loaded at run time with `dlopen` (no build-time link), so a
//! machine without libpython only pays when a program asks for Python (fault `P900`).
//!
//! Python objects that have no ptl twin are `PyObject` records holding a handle id. The handle
//! table counts the live records per object and holds one Python reference for them all; the last
//! record to drop gives the reference back (`Py_DECREF` under the GIL). A ptl function passed to
//! Python becomes a `PyCFunction` whose `self` is a capsule owning the function value; the VM
//! that runs the call publishes itself (`with_caller`) so the callback can re-enter it.
//! Conversion at the boundary:
//! `None`/`bool`/`int`/`float`/`str`/`list`/`tuple`/`dict`/`set` convert by value; a tensor
//! becomes a numpy array that *shares* the tensor's storage (array interface; the array keeps
//! the storage alive): writable when the tensor is uniquely owned, read-only otherwise; a numpy array becomes a tensor by one copy (buffer protocol).
//! Python exceptions are faults `P902` (type and message in the text, traceback in the hint).
//! One mutex serialises setup; every call holds the GIL through `PyGILState_Ensure`.

use crate::{Dict, Fault, Record, RecordType, RtResult, Set, Tensor, Value};
use ptl_tensor::{DType, Tensor as Kernel};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

type P = *mut c_void;

#[cfg(not(target_arch = "wasm32"))]
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(path: *const c_char, flags: c_int) -> P;
    fn dlsym(h: P, name: *const c_char) -> P;
}

// WebAssembly has no shared libraries: libpython is never found (`py_import` reports it).
#[cfg(target_arch = "wasm32")]
unsafe fn dlopen(_path: *const c_char, _flags: c_int) -> P {
    std::ptr::null_mut()
}
#[cfg(target_arch = "wasm32")]
unsafe fn dlsym(_h: P, _name: *const c_char) -> P {
    std::ptr::null_mut()
}

const RTLD_NOW_GLOBAL: c_int = 0x2 | 0x100;
const HANDLE_TYPE: &str = "PyObject";
const CAP_NAME: &CStr = c"ptl.tensor";
const CB_NAME: &CStr = c"ptl.callback";

#[repr(C)]
struct MethodDef {
    name: *const c_char,
    meth: unsafe extern "C" fn(P, P) -> P,
    flags: c_int,
    doc: *const c_char,
}
struct SyncDef(MethodDef);
unsafe impl Sync for SyncDef {}
static CB_DEF: SyncDef = SyncDef(MethodDef { name: c"ptl_callback".as_ptr(), meth: callback, flags: 1, doc: std::ptr::null() });

#[repr(C)]
struct PyBuffer {
    buf: P,
    obj: P,
    len: isize,
    itemsize: isize,
    readonly: c_int,
    ndim: c_int,
    format: *mut c_char,
    shape: *mut isize,
    strides: *mut isize,
    suboffsets: *mut isize,
    internal: P,
}

struct Api {
    init: unsafe extern "C" fn(c_int),
    save_thread: unsafe extern "C" fn() -> P,
    gil_ensure: unsafe extern "C" fn() -> c_int,
    gil_release: unsafe extern "C" fn(c_int),
    incref: unsafe extern "C" fn(P),
    decref: unsafe extern "C" fn(P),
    import: unsafe extern "C" fn(*const c_char) -> P,
    getattr: unsafe extern "C" fn(P, *const c_char) -> P,
    call: unsafe extern "C" fn(P, P, P) -> P,
    getitem: unsafe extern "C" fn(P, P) -> P,
    str: unsafe extern "C" fn(P) -> P,
    isinstance: unsafe extern "C" fn(P, P) -> c_int,
    long_from: unsafe extern "C" fn(i64) -> P,
    long_as: unsafe extern "C" fn(P, *mut c_int) -> i64,
    float_from: unsafe extern "C" fn(f64) -> P,
    float_as: unsafe extern "C" fn(P) -> f64,
    bool_from: unsafe extern "C" fn(i64) -> P,
    str_from: unsafe extern "C" fn(*const c_char, isize) -> P,
    str_as: unsafe extern "C" fn(P, *mut isize) -> *const c_char,
    list_new: unsafe extern "C" fn(isize) -> P,
    list_set: unsafe extern "C" fn(P, isize, P) -> c_int,
    list_size: unsafe extern "C" fn(P) -> isize,
    list_get: unsafe extern "C" fn(P, isize) -> P,
    tuple_new: unsafe extern "C" fn(isize) -> P,
    tuple_set: unsafe extern "C" fn(P, isize, P) -> c_int,
    tuple_size: unsafe extern "C" fn(P) -> isize,
    tuple_get: unsafe extern "C" fn(P, isize) -> P,
    dict_new: unsafe extern "C" fn() -> P,
    dict_set: unsafe extern "C" fn(P, P, P) -> c_int,
    dict_next: unsafe extern "C" fn(P, *mut isize, *mut P, *mut P) -> c_int,
    dict_get_str: unsafe extern "C" fn(P, *const c_char) -> P,
    set_new: unsafe extern "C" fn(P) -> P,
    set_add: unsafe extern "C" fn(P, P) -> c_int,
    seq_list: unsafe extern "C" fn(P) -> P,
    slice_new: unsafe extern "C" fn(P, P, P) -> P,
    err_occurred: unsafe extern "C" fn() -> P,
    err_fetch: unsafe extern "C" fn(*mut P, *mut P, *mut P),
    err_normalize: unsafe extern "C" fn(*mut P, *mut P, *mut P),
    err_clear: unsafe extern "C" fn(),
    capsule_new: unsafe extern "C" fn(P, *const c_char, unsafe extern "C" fn(P)) -> P,
    capsule_get: unsafe extern "C" fn(P, *const c_char) -> P,
    run_string: unsafe extern "C" fn(*const c_char, c_int, P, P) -> P,
    get_buffer: unsafe extern "C" fn(P, *mut PyBuffer, c_int) -> c_int,
    release_buffer: unsafe extern "C" fn(*mut PyBuffer),
    err_set: unsafe extern "C" fn(P, *const c_char),
    cfunction: unsafe extern "C" fn(*const MethodDef, P, P) -> P,
    richcompare: unsafe extern "C" fn(P, P, c_int) -> P,
    contains: unsafe extern "C" fn(P, P) -> c_int,
    power: unsafe extern "C" fn(P, P, P) -> P,
    binops: Vec<(&'static str, unsafe extern "C" fn(P, P) -> P)>,
    unops: Vec<(&'static str, unsafe extern "C" fn(P) -> P)>,
    exc_runtime: P,
    none: P,
    t_bool: P,
    t_long: P,
    t_float: P,
    t_str: P,
    t_list: P,
    t_tuple: P,
    t_dict: P,
    t_set: P,
    t_frozenset: P,
    /// The helper namespace (Python code run once at start-up).
    helpers: P,
    version: String,
}
impl Api {
    fn bool_true(&self) -> P {
        unsafe { (self.bool_from)(1) }
    }
    fn bool_false(&self) -> P {
        unsafe { (self.bool_from)(0) }
    }
}
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Result<Api, (String, String)>> = OnceLock::new();

/// One slot per distinct Python object: the object pointer (0 when free) and the number of live
/// handle records that name it. The table owns one Python reference per used slot.
struct Handles {
    slots: Vec<(usize, usize)>,
    free: Vec<usize>,
    by_ptr: Option<HashMap<usize, usize>>,
}
static HANDLES: Mutex<Handles> = Mutex::new(Handles { slots: Vec::new(), free: Vec::new(), by_ptr: None });

fn table() -> std::sync::MutexGuard<'static, Handles> {
    HANDLES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Number of Python objects the handle table keeps alive (tests use this to check for leaks).
pub fn live_handles() -> usize {
    table().slots.iter().filter(|s| s.0 != 0).count()
}

/// Calling context published by the VM so that a Python call back into ptl can re-enter it.
#[derive(Clone, Copy)]
struct Ctx {
    rt: *mut (dyn crate::builtins::BuiltinContext + 'static),
    caller: *mut (dyn crate::builtins::Caller + 'static),
}

thread_local! {
    static HANDLE_RT: Rc<RecordType> = RecordType::new(HANDLE_TYPE, &["type", "id"]);
    static CTX: Cell<Option<Ctx>> = const { Cell::new(None) };
    /// The fault of a ptl callback that failed inside Python (returned instead of the P902 wrapper).
    static PENDING: RefCell<Option<Fault>> = const { RefCell::new(None) };
}

const HELPERS: &str = r#"
def _fmt(t, v, tb):
    import traceback
    msg = ''.join(traceback.format_exception_only(t, v)).strip()
    tbs = ''.join(traceback.format_tb(tb)).rstrip() if tb is not None else ''
    return (t.__name__, msg, tbs)
class _V:
    def __init__(s, ptr, shape, typestr, strides, cap, ro):
        s.__array_interface__ = {'version': 3, 'data': (ptr, ro), 'shape': shape, 'typestr': typestr, 'strides': strides}
        s._cap = cap
def _view(ptr, shape, typestr, strides, cap, ro):
    import numpy
    return numpy.asarray(_V(ptr, shape, typestr, strides, cap, ro))
def _empty(shape, typestr):
    import numpy
    return numpy.zeros(shape, dtype=typestr)
def _kind(o):
    t = type(o)
    if getattr(t, '__module__', '') == 'numpy':
        if t.__name__ == 'ndarray':
            return 2 if o.ndim == 0 else 1
        if hasattr(o, 'item') and hasattr(o, 'dtype') and getattr(o, 'ndim', 1) == 0:
            return 2
    return 0
def _tname(o):
    return type(o).__name__
def _venv(v):
    import glob, site, sys
    for p in glob.glob('%s/lib/python%d.%d/site-packages' % (v, sys.version_info[0], sys.version_info[1])):
        site.addsitedir(p)
def _eval(src):
    try:
        return eval(src, {})
    except SyntaxError:
        g = {}
        exec(src, g)
        return g
"#;

// ---------------------------------------------------------------------------------------------
// loading

fn lib_candidates() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(p) = std::env::var("PTL_PYTHON_LIB") {
        if !p.is_empty() {
            return vec![p];
        }
    }
    if let Ok(venv) = std::env::var("VIRTUAL_ENV") {
        if let Ok(cfg) = std::fs::read_to_string(format!("{venv}/pyvenv.cfg")) {
            for line in cfg.lines() {
                if let Some(home) = line.strip_prefix("home") {
                    let home = home.trim_start().trim_start_matches('=').trim();
                    let prefix = std::path::Path::new(home).parent().map(|p| p.to_path_buf());
                    if let Some(prefix) = prefix {
                        scan_dir(&prefix.join("lib"), &mut v);
                    }
                }
            }
        }
    }
    for minor in (8..=14).rev() {
        v.push(format!("libpython3.{minor}.so.1.0"));
        v.push(format!("libpython3.{minor}.so"));
    }
    for dir in ["/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu", "/usr/lib64", "/usr/lib", "/usr/local/lib"] {
        scan_dir(std::path::Path::new(dir), &mut v);
    }
    if let Ok(home) = std::env::var("HOME") {
        if let Ok(rd) = std::fs::read_dir(format!("{home}/.local/share/uv/python")) {
            let mut dirs: Vec<_> = rd.flatten().map(|e| e.path().join("lib")).collect();
            dirs.sort();
            dirs.reverse();
            for d in dirs {
                scan_dir(&d, &mut v);
            }
        }
    }
    v
}

fn scan_dir(dir: &std::path::Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut found: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("libpython3.") && n.contains(".so") && n.as_bytes().get(11).is_some_and(u8::is_ascii_digit))
        .collect();
    found.sort();
    found.reverse();
    out.extend(found.into_iter().map(|n| dir.join(n).to_string_lossy().to_string()));
}

fn load() -> Result<Api, (String, String)> {
    let missing = |why: String| {
        (
            format!("cannot load libpython: {why}"),
            "install a shared libpython (python3-dev) or set PTL_PYTHON_LIB=/path/to/libpython3.x.so; VIRTUAL_ENV is honored".to_string(),
        )
    };
    let mut handle: P = std::ptr::null_mut();
    let mut used = String::new();
    let candidates = lib_candidates();
    for c in &candidates {
        let Ok(cs) = CString::new(c.as_str()) else { continue };
        let h = unsafe { dlopen(cs.as_ptr(), RTLD_NOW_GLOBAL) };
        if !h.is_null() {
            handle = h;
            used = c.clone();
            break;
        }
    }
    if handle.is_null() {
        return Err(missing(format!("tried {} candidates (first: {})", candidates.len(), candidates.first().cloned().unwrap_or_default())));
    }
    // A relocated Python (uv, conda, python-build-standalone) finds its stdlib from its prefix.
    if std::env::var_os("PYTHONHOME").is_none() {
        let lib = std::path::Path::new(&used);
        if let (Some(dir), Some(name)) = (lib.parent(), lib.file_name().and_then(|n| n.to_str())) {
            let ver = name.trim_start_matches("libpython").split(".so").next().unwrap_or("");
            if let Some(prefix) = dir.parent() {
                if dir.join(format!("python{ver}")).is_dir() {
                    // SAFETY: set once, before CPython starts, under the OnceLock.
                    unsafe { std::env::set_var("PYTHONHOME", prefix) };
                }
            }
        }
    }
    macro_rules! sym {
        ($name:literal) => {{
            let p = unsafe { dlsym(handle, concat!($name, "\0").as_ptr().cast()) };
            if p.is_null() {
                return Err(missing(format!("{used} has no symbol {}", $name)));
            }
            p
        }};
    }
    macro_rules! func {
        ($name:literal) => {
            {
                let p = sym!($name);
                unsafe { std::mem::transmute(p) }
            }
        };
    }
    let mut api = Api {
        init: func!("Py_InitializeEx"),
        save_thread: func!("PyEval_SaveThread"),
        gil_ensure: func!("PyGILState_Ensure"),
        gil_release: func!("PyGILState_Release"),
        incref: func!("Py_IncRef"),
        decref: func!("Py_DecRef"),
        import: func!("PyImport_ImportModule"),
        getattr: func!("PyObject_GetAttrString"),
        call: func!("PyObject_Call"),
        getitem: func!("PyObject_GetItem"),
        str: func!("PyObject_Str"),
        isinstance: func!("PyObject_IsInstance"),
        long_from: func!("PyLong_FromLongLong"),
        long_as: func!("PyLong_AsLongLongAndOverflow"),
        float_from: func!("PyFloat_FromDouble"),
        float_as: func!("PyFloat_AsDouble"),
        bool_from: func!("PyBool_FromLong"),
        str_from: func!("PyUnicode_FromStringAndSize"),
        str_as: func!("PyUnicode_AsUTF8AndSize"),
        list_new: func!("PyList_New"),
        list_set: func!("PyList_SetItem"),
        list_size: func!("PyList_Size"),
        list_get: func!("PyList_GetItem"),
        tuple_new: func!("PyTuple_New"),
        tuple_set: func!("PyTuple_SetItem"),
        tuple_size: func!("PyTuple_Size"),
        tuple_get: func!("PyTuple_GetItem"),
        dict_new: func!("PyDict_New"),
        dict_set: func!("PyDict_SetItem"),
        dict_next: func!("PyDict_Next"),
        dict_get_str: func!("PyDict_GetItemString"),
        set_new: func!("PySet_New"),
        set_add: func!("PySet_Add"),
        seq_list: func!("PySequence_List"),
        slice_new: func!("PySlice_New"),
        err_occurred: func!("PyErr_Occurred"),
        err_fetch: func!("PyErr_Fetch"),
        err_normalize: func!("PyErr_NormalizeException"),
        err_clear: func!("PyErr_Clear"),
        capsule_new: func!("PyCapsule_New"),
        capsule_get: func!("PyCapsule_GetPointer"),
        run_string: func!("PyRun_String"),
        get_buffer: func!("PyObject_GetBuffer"),
        release_buffer: func!("PyBuffer_Release"),
        err_set: func!("PyErr_SetString"),
        cfunction: func!("PyCFunction_NewEx"),
        richcompare: func!("PyObject_RichCompare"),
        contains: func!("PySequence_Contains"),
        power: func!("PyNumber_Power"),
        binops: Vec::new(),
        unops: Vec::new(),
        exc_runtime: {
            let p = sym!("PyExc_RuntimeError");
            unsafe { *(p as *const P) }
        },
        none: sym!("_Py_NoneStruct"),
        t_bool: sym!("PyBool_Type"),
        t_long: sym!("PyLong_Type"),
        t_float: sym!("PyFloat_Type"),
        t_str: sym!("PyUnicode_Type"),
        t_list: sym!("PyList_Type"),
        t_tuple: sym!("PyTuple_Type"),
        t_dict: sym!("PyDict_Type"),
        t_set: sym!("PySet_Type"),
        t_frozenset: sym!("PyFrozenSet_Type"),
        helpers: std::ptr::null_mut(),
        version: used,
    };
    for (op, name) in [
        ("+", "PyNumber_Add"), ("-", "PyNumber_Subtract"), ("*", "PyNumber_Multiply"), ("/", "PyNumber_TrueDivide"),
        ("//", "PyNumber_FloorDivide"), ("%", "PyNumber_Remainder"), ("@", "PyNumber_MatrixMultiply"),
        ("&", "PyNumber_And"), ("|", "PyNumber_Or"), ("^", "PyNumber_Xor"), ("<<", "PyNumber_Lshift"), (">>", "PyNumber_Rshift"),
    ] {
        let p = unsafe { dlsym(handle, CString::new(name).unwrap().as_ptr()) };
        if p.is_null() {
            return Err(missing(format!("{used_name} has no symbol {name}", used_name = api.version)));
        }
        api.binops.push((op, unsafe { std::mem::transmute::<P, unsafe extern "C" fn(P, P) -> P>(p) }));
    }
    for (op, name) in [("-", "PyNumber_Negative"), ("+", "PyNumber_Positive"), ("~", "PyNumber_Invert")] {
        let p = unsafe { dlsym(handle, CString::new(name).unwrap().as_ptr()) };
        if p.is_null() {
            return Err(missing(format!("{used_name} has no symbol {name}", used_name = api.version)));
        }
        api.unops.push((op, unsafe { std::mem::transmute::<P, unsafe extern "C" fn(P) -> P>(p) }));
    }
    unsafe {
        (api.init)(0);
        let g = (api.gil_ensure)();
        let ns = (api.dict_new)();
        let code = CString::new(HELPERS).unwrap();
        let r = (api.run_string)(code.as_ptr(), 257, ns, ns);
        if r.is_null() {
            (api.err_clear)();
            (api.gil_release)(g);
            return Err(missing("helper start-up failed".into()));
        }
        (api.decref)(r);
        api.helpers = ns;
        if let Ok(venv) = std::env::var("VIRTUAL_ENV") {
            if let Some(f) = helper_raw(&api, "_venv") {
                let arg = (api.str_from)(venv.as_ptr().cast(), venv.len() as isize);
                let t = (api.tuple_new)(1);
                (api.tuple_set)(t, 0, arg);
                let r = (api.call)(f, t, std::ptr::null_mut());
                (api.decref)(t);
                if r.is_null() {
                    (api.err_clear)();
                } else {
                    (api.decref)(r);
                }
            }
        }
        (api.gil_release)(g);
        // Release the GIL taken by initialisation; every later call re-takes it.
        (api.save_thread)();
    }
    Ok(api)
}

unsafe fn helper_raw(api: &Api, name: &str) -> Option<P> {
    let n = CString::new(name).ok()?;
    let p = unsafe { (api.dict_get_str)(api.helpers, n.as_ptr()) };
    (!p.is_null()).then_some(p)
}

fn api() -> RtResult<&'static Api> {
    match API.get_or_init(load) {
        Ok(a) => Ok(a),
        Err((m, h)) => Err(Fault::new("P900", m.clone()).with_hint(h.clone())),
    }
}

/// True when Python can be started here (tests use this to skip).
pub fn available() -> bool {
    api().is_ok()
}

/// True when `import numpy` works (tests use this to skip).
pub fn numpy_available() -> bool {
    available() && import("numpy").is_ok()
}

// ---------------------------------------------------------------------------------------------
// guards

struct Gil(c_int, &'static Api);
impl Gil {
    fn take() -> RtResult<Gil> {
        let a = api()?;
        Ok(Gil(unsafe { (a.gil_ensure)() }, a))
    }
}
impl Drop for Gil {
    fn drop(&mut self) {
        unsafe { (self.1.gil_release)(self.0) }
    }
}

/// One owned reference. Always dropped while a `Gil` is alive (declare the guard first).
struct Obj(P, &'static Api);
impl Obj {
    fn new(p: P, a: &'static Api) -> RtResult<Obj> {
        if p.is_null() { Err(take_error(a)) } else { Ok(Obj(p, a)) }
    }
    fn borrowed(p: P, a: &'static Api) -> Obj {
        unsafe { (a.incref)(p) };
        Obj(p, a)
    }
    /// Give the reference away (to a stealing C API call).
    fn into_raw(self) -> P {
        let p = self.0;
        std::mem::forget(self);
        p
    }
}
impl Drop for Obj {
    fn drop(&mut self) {
        unsafe { (self.1.decref)(self.0) }
    }
}

fn cstr(s: &str) -> RtResult<CString> {
    CString::new(s).map_err(|_| Fault::new("P903", "a Python name or text contains a NUL character"))
}

fn text(a: &'static Api, o: P) -> Option<String> {
    let mut n: isize = 0;
    let p = unsafe { (a.str_as)(o, &mut n) };
    if p.is_null() {
        unsafe { (a.err_clear)() };
        return None;
    }
    Some(String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n as usize) }).into_owned())
}

/// Turn the pending Python exception into a `P902` fault.
fn take_error(a: &'static Api) -> Fault {
    unsafe {
        if (a.err_occurred)().is_null() {
            return Fault::new("P902", "a Python call failed without an exception");
        }
        let (mut t, mut v, mut tb): (P, P, P) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        (a.err_fetch)(&mut t, &mut v, &mut tb);
        (a.err_normalize)(&mut t, &mut v, &mut tb);
        let mut fault = Fault::new("P902", "Python raised an exception");
        if let Some(f) = helper_raw(a, "_fmt") {
            let nonnull = |p: P| if p.is_null() { a.none } else { p };
            let args = (a.tuple_new)(3);
            for (i, p) in [t, v, tb].into_iter().enumerate() {
                let p = nonnull(p);
                (a.incref)(p);
                (a.tuple_set)(args, i as isize, p);
            }
            let r = (a.call)(f, args, std::ptr::null_mut());
            (a.decref)(args);
            if r.is_null() {
                (a.err_clear)();
            } else {
                let items: Vec<String> = (0..3).map(|i| text(a, (a.tuple_get)(r, i)).unwrap_or_default()).collect();
                fault = Fault::new("P902", items[1].clone());
                if !items[2].is_empty() {
                    fault = fault.with_hint(format!("Python traceback (most recent call last):\n{}", items[2]));
                }
                (a.decref)(r);
            }
        }
        for p in [t, v, tb] {
            if !p.is_null() {
                (a.decref)(p);
            }
        }
        // A ptl callback failed inside Python: report its own fault, not the wrapper.
        PENDING.with(|p| p.borrow_mut().take()).unwrap_or(fault)
    }
}

// ---------------------------------------------------------------------------------------------
// handles

pub fn is_handle(v: &Value) -> bool {
    matches!(v, Value::Record(r) if r.type_name() == HANDLE_TYPE && r.values().len() == 2)
}

/// True for the one record type this module made (a user `type PyObject(..)` is not a handle).
fn is_handle_type(ty: &Rc<RecordType>, values: &[Value]) -> Option<usize> {
    if ty.name.as_str().len() != HANDLE_TYPE.len() || ty.name.as_str() != HANDLE_TYPE {
        return None;
    }
    let ours = HANDLE_RT.try_with(|t| Rc::ptr_eq(t, ty)).unwrap_or(false);
    match (ours, values) {
        (true, [_, Value::Int(id)]) => Some(*id as usize),
        _ => None,
    }
}

/// A handle record was copied (copy-on-write of a record): the copy owns one more count.
pub(crate) fn record_cloned(ty: &Rc<RecordType>, values: &[Value]) {
    if let Some(id) = is_handle_type(ty, values) {
        if let Some(slot) = table().slots.get_mut(id) {
            slot.1 += 1;
        }
    }
}

/// A handle record was dropped: the last one for an object gives its Python reference back.
pub(crate) fn record_dropped(ty: &Rc<RecordType>, values: &[Value]) {
    let Some(id) = is_handle_type(ty, values) else { return };
    let ptr = {
        let mut h = table();
        let Some(slot) = h.slots.get_mut(id) else { return };
        if slot.0 == 0 {
            return;
        }
        slot.1 -= 1;
        if slot.1 > 0 {
            return;
        }
        let ptr = slot.0;
        slot.0 = 0;
        h.by_ptr.as_mut().map(|m| m.remove(&ptr));
        h.free.push(id);
        ptr
    };
    // The table lock is free here: a `__del__` may run ptl code that drops more handles.
    if let Ok(g) = Gil::take() {
        unsafe { (g.1.decref)(ptr as P) };
    }
}

fn wrap(o: Obj, a: &'static Api) -> RtResult<Value> {
    let ptr = o.0 as usize;
    let tn = helper_call(a, "_tname", &[o.0])?;
    let name = text(a, tn.0).unwrap_or_default();
    let id = {
        let mut h = table();
        let known = h.by_ptr.get_or_insert_with(HashMap::new).get(&ptr).copied();
        match known {
            Some(id) => {
                h.slots[id].1 += 1; // the table already owns a reference; `o` drops its extra one
                id
            }
            None => {
                let id = match h.free.pop() {
                    Some(id) => {
                        h.slots[id] = (ptr, 1);
                        id
                    }
                    None => {
                        h.slots.push((ptr, 1));
                        h.slots.len() - 1
                    }
                };
                h.by_ptr.get_or_insert_with(HashMap::new).insert(ptr, id);
                std::mem::forget(o);
                id
            }
        }
    };
    let rt = HANDLE_RT.with(Rc::clone);
    Record::new(rt, vec![Value::str(&name), Value::Int(id as i64)]).map(Value::Record)
}

fn handle_obj(v: &Value, a: &'static Api) -> RtResult<Obj> {
    let Value::Record(r) = v else { return Err(Fault::wrong_type("not a Python object")) };
    let Some(id) = is_handle_type(r.ty(), r.values()) else { return Err(Fault::wrong_type("not a Python object")) };
    let ptr = table().slots.get(id).map(|s| s.0).filter(|p| *p != 0);
    match ptr {
        Some(p) => Ok(Obj::borrowed(p as P, a)),
        None => Err(Fault::wrong_type("not a live Python object handle")),
    }
}

fn helper_call(a: &'static Api, name: &str, args: &[P]) -> RtResult<Obj> {
    unsafe {
        let f = helper_raw(a, name).ok_or_else(|| Fault::new("P902", format!("missing helper {name}")))?;
        let t = (a.tuple_new)(args.len() as isize);
        for (i, p) in args.iter().enumerate() {
            (a.incref)(*p);
            (a.tuple_set)(t, i as isize, *p);
        }
        let r = (a.call)(f, t, std::ptr::null_mut());
        (a.decref)(t);
        Obj::new(r, a)
    }
}

// ---------------------------------------------------------------------------------------------
// ptl -> Python

fn to_py(a: &'static Api, v: &Value) -> RtResult<Obj> {
    unsafe {
        Ok(match v {
            Value::None => Obj::borrowed(a.none, a),
            Value::Bool(b) => Obj::new((a.bool_from)(*b as i64), a)?,
            Value::Int(i) => Obj::new((a.long_from)(*i), a)?,
            Value::Float(f) => Obj::new((a.float_from)(*f), a)?,
            Value::Str(s) => Obj::new((a.str_from)(s.as_str().as_ptr().cast(), s.as_str().len() as isize), a)?,
            Value::List(l) => {
                let list = Obj::new((a.list_new)(l.len() as isize), a)?;
                // PyList_New leaves NULL slots: fill them all so a failure frees cleanly.
                for (i, x) in l.iter().enumerate() {
                    let o = to_py(a, x)?;
                    (a.list_set)(list.0, i as isize, o.into_raw());
                }
                list
            }
            Value::Tuple(t) => {
                let items = t.iter().cloned().collect::<Vec<_>>();
                let tup = Obj::new((a.tuple_new)(items.len() as isize), a)?;
                for (i, x) in items.iter().enumerate() {
                    let o = to_py(a, x)?;
                    (a.tuple_set)(tup.0, i as isize, o.into_raw());
                }
                tup
            }
            Value::Dict(d) => {
                let dict = Obj::new((a.dict_new)(), a)?;
                for (k, x) in d.iter() {
                    let (k, x) = (to_py(a, k)?, to_py(a, x)?);
                    if (a.dict_set)(dict.0, k.0, x.0) != 0 {
                        return Err(take_error(a));
                    }
                }
                dict
            }
            Value::Set(s) => {
                let set = Obj::new((a.set_new)(std::ptr::null_mut()), a)?;
                for x in s.iter() {
                    let x = to_py(a, x)?;
                    if (a.set_add)(set.0, x.0) != 0 {
                        return Err(take_error(a));
                    }
                }
                set
            }
            Value::Range(r) => {
                let list = Obj::new((a.list_new)(r.len() as isize), a)?;
                for i in 0..r.len() {
                    (a.list_set)(list.0, i as isize, (a.long_from)(r.at(i)));
                }
                list
            }
            Value::Tensor(t) => tensor_to_py(a, t)?,
            Value::Record(_) if is_handle(v) => handle_obj(v, a)?,
            Value::Func(_) => callback_to_py(a, v)?,
            other => {
                return Err(Fault::new("P903", format!("cannot pass {} to Python", other.type_name()))
                    .with_hint("Python calls take None, bool, int, float, str, list, tuple, dict, set, tensors, functions and Python objects"))
            }
        })
    }
}

unsafe extern "C" fn drop_tensor(cap: P) {
    if let Some(a) = API.get().and_then(|r| r.as_ref().ok()) {
        let p = unsafe { (a.capsule_get)(cap, CAP_NAME.as_ptr()) };
        if !p.is_null() {
            drop(unsafe { Box::from_raw(p.cast::<Kernel>()) });
        }
    }
}

fn typestr(d: DType) -> &'static str {
    match d {
        DType::F32 => "<f4",
        DType::F64 => "<f8",
        DType::I32 => "<i4",
        DType::I64 => "<i8",
        DType::Bool => "|b1",
    }
}

fn tensor_to_py(a: &'static Api, t: &Tensor) -> RtResult<Obj> {
    // Unique ownership (checked before the capsule takes a second reference) allows a writable view.
    let unique = t.is_sole_owner() && {
        let d = t.raw().desc();
        d.strides.iter().zip(d.shape).all(|(&s, &n)| s != 0 || n <= 1)
    };
    let raw = t.raw().detach();
    let ro = Obj::new(if unique { a.bool_false() } else { a.bool_true() }, a)?;
    let ts = typestr(raw.dtype());
    let shape: Vec<Value> = raw.shape().iter().map(|&n| Value::Int(n as i64)).collect();
    let shape_py = to_py(a, &Value::tuple(shape))?;
    let tsp = to_py(a, &Value::str(ts))?;
    if raw.numel() == 0 {
        return helper_call(a, "_empty", &[shape_py.0, tsp.0]);
    }
    let desc = raw.desc();
    let elem = raw.dtype().size_of() as isize;
    let ptr = desc.data as isize + desc.offset as isize * elem;
    let strides: Vec<Value> = desc.strides.iter().map(|&s| Value::Int(s as isize as i64 * elem as i64)).collect();
    let strides_py = to_py(a, &Value::tuple(strides))?;
    let ptr_py = Obj::new(unsafe { (a.long_from)(ptr as i64) }, a)?;
    // The capsule owns a tensor clone, so the storage lives exactly as long as the array.
    let boxed = Box::into_raw(Box::new(raw.clone())).cast::<c_void>();
    let cap = unsafe { (a.capsule_new)(boxed, CAP_NAME.as_ptr(), drop_tensor) };
    if cap.is_null() {
        drop(unsafe { Box::from_raw(boxed.cast::<Kernel>()) });
        return Err(take_error(a));
    }
    let cap = Obj(cap, a);
    helper_call(a, "_view", &[ptr_py.0, shape_py.0, tsp.0, strides_py.0, cap.0, ro.0]).map_err(|e| {
        if e.msg.contains("numpy") {
            Fault::new("P901", "passing a tensor to Python needs numpy").with_hint(e.msg)
        } else {
            e
        }
    })
}

// ---------------------------------------------------------------------------------------------
// ptl functions as Python callables

unsafe extern "C" fn drop_callback(cap: P) {
    if let Some(a) = API.get().and_then(|r| r.as_ref().ok()) {
        let p = unsafe { (a.capsule_get)(cap, CB_NAME.as_ptr()) };
        if !p.is_null() {
            drop(unsafe { Box::from_raw(p.cast::<Value>()) });
        }
    }
}

/// A ptl function value as a Python callable (`PyCFunction` whose `self` is a capsule owning it).
fn callback_to_py(a: &'static Api, f: &Value) -> RtResult<Obj> {
    let boxed = Box::into_raw(Box::new(f.clone())).cast::<c_void>();
    let cap = unsafe { (a.capsule_new)(boxed, CB_NAME.as_ptr(), drop_callback) };
    if cap.is_null() {
        drop(unsafe { Box::from_raw(boxed.cast::<Value>()) });
        return Err(take_error(a));
    }
    let cap = Obj(cap, a);
    Obj::new(unsafe { (a.cfunction)(&CB_DEF.0, cap.0, std::ptr::null_mut()) }, a)
}

/// The C entry point of every callback: run the ptl function on the VM that is calling Python.
unsafe extern "C" fn callback(cap: P, args: P) -> P {
    let Some(a) = API.get().and_then(|r| r.as_ref().ok()) else { return std::ptr::null_mut() };
    let outcome = (|| -> RtResult<Obj> {
        let f = unsafe { (a.capsule_get)(cap, CB_NAME.as_ptr()) }.cast::<Value>();
        if f.is_null() {
            return Err(take_error(a));
        }
        let n = unsafe { (a.tuple_size)(args) };
        let argv = (0..n).map(|i| from_py(a, unsafe { (a.tuple_get)(args, i) })).collect::<RtResult<Vec<_>>>()?;
        let Some(ctx) = CTX.with(Cell::get) else {
            return Err(Fault::new("P902", "a ptl function was called from Python outside the ptl call that passed it"));
        };
        // SAFETY: `with_caller` published these for the duration of the Python call we are inside.
        let v = unsafe { (*ctx.caller).call_in(&mut *ctx.rt, &*f, &argv)? };
        to_py(a, &v)
    })();
    match outcome {
        Ok(o) => o.into_raw(),
        Err(fault) => {
            let msg = CString::new(format!("ptl function failed: {}", fault.msg.replace('\0', ""))).unwrap_or_default();
            unsafe { (a.err_set)(a.exc_runtime, msg.as_ptr()) };
            PENDING.with(|p| *p.borrow_mut() = Some(fault));
            std::ptr::null_mut()
        }
    }
}

/// Run `f` (a Python call) so that ptl functions passed to Python can re-enter `caller`.
pub fn with_caller<R>(
    rt: &mut dyn crate::builtins::BuiltinContext,
    caller: &mut dyn crate::builtins::Caller,
    f: impl FnOnce() -> R,
) -> R {
    // SAFETY: the lifetimes are erased only for the duration of `f`; the previous context is restored.
    let (rt, caller): (*mut dyn crate::builtins::BuiltinContext, *mut dyn crate::builtins::Caller) = (rt, caller);
    let ctx = unsafe {
        Ctx {
            rt: std::mem::transmute::<*mut dyn crate::builtins::BuiltinContext, *mut (dyn crate::builtins::BuiltinContext + 'static)>(rt),
            caller: std::mem::transmute::<*mut dyn crate::builtins::Caller, *mut (dyn crate::builtins::Caller + 'static)>(caller),
        }
    };
    let prev = CTX.with(|c| c.replace(Some(ctx)));
    struct Restore(Option<Ctx>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CTX.with(|c| c.set(self.0));
        }
    }
    let _r = Restore(prev);
    f()
}

// ---------------------------------------------------------------------------------------------
// Python -> ptl

fn is_instance(a: &'static Api, o: P, t: P) -> bool {
    let r = unsafe { (a.isinstance)(o, t) };
    if r < 0 {
        unsafe { (a.err_clear)() };
    }
    r > 0
}

fn from_py(a: &'static Api, o: P) -> RtResult<Value> {
    unsafe {
        if o == a.none {
            return Ok(Value::None);
        }
        if is_instance(a, o, a.t_bool) {
            let truthy = (a.long_as)(o, &mut 0) != 0;
            return Ok(Value::Bool(truthy));
        }
        if is_instance(a, o, a.t_long) {
            let mut overflow: c_int = 0;
            let n = (a.long_as)(o, &mut overflow);
            if overflow != 0 {
                (a.err_clear)();
                return Err(Fault::new("P903", "a Python int does not fit in a 64-bit ptl int").with_hint("ptl int is i64 (R202 on overflow)"));
            }
            if n == -1 && !(a.err_occurred)().is_null() {
                return Err(take_error(a));
            }
            return Ok(Value::Int(n));
        }
        if is_instance(a, o, a.t_float) {
            let f = (a.float_as)(o);
            if f.is_nan() {
                return Err(Fault::new("P903", "a Python float is NaN; ptl floats are never NaN"));
            }
            return Ok(Value::Float(f));
        }
        if is_instance(a, o, a.t_str) {
            return text(a, o).map(|s| Value::str(&s)).ok_or_else(|| Fault::new("P903", "a Python str is not valid UTF-8 (lone surrogate)"));
        }
        if is_instance(a, o, a.t_list) {
            let n = (a.list_size)(o);
            let mut out = Vec::with_capacity(n as usize);
            for i in 0..n {
                out.push(from_py(a, (a.list_get)(o, i))?);
            }
            return Ok(Value::list(out));
        }
        if is_instance(a, o, a.t_tuple) {
            let n = (a.tuple_size)(o);
            let mut out = Vec::with_capacity(n as usize);
            for i in 0..n {
                out.push(from_py(a, (a.tuple_get)(o, i))?);
            }
            return Ok(Value::tuple(out));
        }
        if is_instance(a, o, a.t_dict) {
            let (mut pos, mut k, mut v): (isize, P, P) = (0, std::ptr::null_mut(), std::ptr::null_mut());
            let mut d = Dict::new();
            while (a.dict_next)(o, &mut pos, &mut k, &mut v) != 0 {
                d.insert(from_py(a, k)?, from_py(a, v)?)?;
            }
            return Ok(Value::Dict(d));
        }
        if is_instance(a, o, a.t_set) || is_instance(a, o, a.t_frozenset) {
            let list = Obj::new((a.seq_list)(o), a)?;
            let n = (a.list_size)(list.0);
            let mut s = Set::new();
            for i in 0..n {
                s.add(from_py(a, (a.list_get)(list.0, i))?)?;
            }
            return Ok(Value::Set(s));
        }
        let kind = helper_call(a, "_kind", &[o])?;
        let k = (a.long_as)(kind.0, &mut 0);
        match k {
            1 => return array_to_tensor(a, o),
            2 => {
                let item = Obj::new((a.getattr)(o, c"item".as_ptr()), a)?;
                let empty = Obj::new((a.tuple_new)(0), a)?;
                let r = Obj::new((a.call)(item.0, empty.0, std::ptr::null_mut()), a)?;
                return from_py(a, r.0);
            }
            _ => {}
        }
        wrap(Obj::borrowed(o, a), a)
    }
}

fn array_to_tensor(a: &'static Api, o: P) -> RtResult<Value> {
    unsafe {
        let mut view: PyBuffer = std::mem::zeroed();
        // PyBUF_STRIDES | PyBUF_FORMAT
        if (a.get_buffer)(o, &mut view, 0x0018 | 0x0004) != 0 {
            return Err(take_error(a));
        }
        let result = (|| -> RtResult<Value> {
            let fmt = if view.format.is_null() { "B".to_string() } else { CStr::from_ptr(view.format).to_string_lossy().into_owned() };
            let code = fmt.trim_start_matches(['@', '=', '<']);
            let (dtype, size) = match code {
                "d" => (DType::F64, 8),
                "f" => (DType::F32, 4),
                "l" | "q" => (DType::I64, 8),
                "i" => (DType::I32, 4),
                "?" => (DType::Bool, 1),
                _ => {
                    return Err(Fault::new("P903", format!("numpy dtype with buffer format '{fmt}' has no tensor type"))
                        .with_hint("cast it in Python first, e.g. x.astype('float64'); tensors are f32, f64, i32, i64 and bool"))
                }
            };
            if fmt.starts_with('>') || view.itemsize != size {
                return Err(Fault::new("P903", "big-endian or odd-sized numpy data is not supported"));
            }
            let nd = view.ndim as usize;
            let shape: Vec<usize> = (0..nd).map(|i| *view.shape.add(i) as usize).collect();
            let strides: Vec<isize> = (0..nd).map(|i| if view.strides.is_null() { 0 } else { *view.strides.add(i) }).collect();
            let n: usize = shape.iter().product();
            let mut bytes = vec![0u8; n * size as usize];
            let mut idx = vec![0usize; nd];
            for k in 0..n {
                let mut off: isize = 0;
                for d in 0..nd {
                    off += idx[d] as isize * strides[d];
                }
                std::ptr::copy_nonoverlapping(view.buf.cast::<u8>().offset(off), bytes.as_mut_ptr().add(k * size as usize), size as usize);
                for d in (0..nd).rev() {
                    idx[d] += 1;
                    if idx[d] < shape[d] {
                        break;
                    }
                    idx[d] = 0;
                }
            }
            macro_rules! build {
                ($t:ty) => {{
                    let mut v: Vec<$t> = vec![Default::default(); n];
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), v.as_mut_ptr().cast::<u8>(), bytes.len());
                    Kernel::from_vec(v, &shape)
                }};
            }
            let t = match dtype {
                DType::F64 => build!(f64),
                DType::F32 => build!(f32),
                DType::I64 => build!(i64),
                DType::I32 => build!(i32),
                DType::Bool => build!(bool),
            }
            .map_err(Fault::from)?;
            Ok(Value::Tensor(Tensor::new(t)))
        })();
        (a.release_buffer)(&mut view);
        result
    }
}

// ---------------------------------------------------------------------------------------------
// public operations

/// `py_import("numpy")`.
pub fn import(name: &str) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    let n = cstr(name)?;
    match Obj::new(unsafe { (a.import)(n.as_ptr()) }, a) {
        Ok(m) => wrap(m, a),
        Err(mut f) => {
            f.code = "P901";
            f.msg = format!("cannot import Python module '{name}': {}", f.msg);
            Err(f)
        }
    }
}

/// `py_eval("lambda x: x + 1")`: an expression, or a block of statements (returns its globals).
pub fn eval(src: &str) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    let s = to_py(a, &Value::str(src))?;
    let r = helper_call(a, "_eval", &[s.0])?;
    from_py(a, r.0)
}

pub fn getattr(h: &Value, name: &str) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    let o = handle_obj(h, a)?;
    let n = cstr(name)?;
    let r = Obj::new(unsafe { (a.getattr)(o.0, n.as_ptr()) }, a)?;
    from_py(a, r.0)
}

fn call_obj(a: &'static Api, f: &Obj, args: &[Value], kwargs: &[(String, Value)]) -> RtResult<Value> {
    unsafe {
        let t = Obj::new((a.tuple_new)(args.len() as isize), a)?;
        for (i, x) in args.iter().enumerate() {
            (a.tuple_set)(t.0, i as isize, to_py(a, x)?.into_raw());
        }
        let kw = if kwargs.is_empty() {
            None
        } else {
            let d = Obj::new((a.dict_new)(), a)?;
            for (k, x) in kwargs {
                let (k, x) = (to_py(a, &Value::str(k))?, to_py(a, x)?);
                if (a.dict_set)(d.0, k.0, x.0) != 0 {
                    return Err(take_error(a));
                }
            }
            Some(d)
        };
        let r = Obj::new((a.call)(f.0, t.0, kw.as_ref().map_or(std::ptr::null_mut(), |d| d.0)), a)?;
        from_py(a, r.0)
    }
}

/// `h(args, kw=...)`.
pub fn call(h: &Value, args: &[Value], kwargs: &[(String, Value)]) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    PENDING.with(|p| p.borrow_mut().take());
    let f = handle_obj(h, a)?;
    call_obj(a, &f, args, kwargs)
}

/// `h.name(args, kw=...)`.
pub fn call_method(h: &Value, name: &str, args: &[Value], kwargs: &[(String, Value)]) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    let o = handle_obj(h, a)?;
    let n = cstr(name)?;
    let f = Obj::new(unsafe { (a.getattr)(o.0, n.as_ptr()) }, a)?;
    PENDING.with(|p| p.borrow_mut().take());
    call_obj(a, &f, args, kwargs)
}

/// `h[index]`.
pub fn get_item(h: &Value, index: &Value) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    let o = handle_obj(h, a)?;
    let i = to_py(a, index)?;
    let r = Obj::new(unsafe { (a.getitem)(o.0, i.0) }, a)?;
    from_py(a, r.0)
}

/// `h[start:stop:step]`.
pub fn get_slice(h: &Value, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    let o = handle_obj(h, a)?;
    let part = |x: Option<i64>| match x {
        Some(n) => Obj::new(unsafe { (a.long_from)(n) }, a),
        None => Ok(Obj::borrowed(a.none, a)),
    };
    let (s, e, st) = (part(start)?, part(stop)?, part(step)?);
    let sl = Obj::new(unsafe { (a.slice_new)(s.0, e.0, st.0) }, a)?;
    let r = Obj::new(unsafe { (a.getitem)(o.0, sl.0) }, a)?;
    from_py(a, r.0)
}

/// `str(h)`.
pub fn to_str(h: &Value) -> RtResult<String> {
    let _g = Gil::take()?;
    let a = api()?;
    let o = handle_obj(h, a)?;
    let s = Obj::new(unsafe { (a.str)(o.0) }, a)?;
    text(a, s.0).ok_or_else(|| Fault::new("P903", "str() gave invalid UTF-8"))
}

/// `list(h)` for `len(h)` and `for x in h`.
pub fn to_items(h: &Value) -> RtResult<Vec<Value>> {
    let _g = Gil::take()?;
    let a = api()?;
    let o = handle_obj(h, a)?;
    let l = Obj::new(unsafe { (a.seq_list)(o.0) }, a)?;
    let n = unsafe { (a.list_size)(l.0) };
    (0..n).map(|i| from_py(a, unsafe { (a.list_get)(l.0, i) })).collect()
}

fn operands(a: &'static Api, x: &Value, y: &Value) -> RtResult<(Obj, Obj)> {
    PENDING.with(|p| p.borrow_mut().take());
    Ok((to_py(a, x)?, to_py(a, y)?))
}

/// `a op b` for the arithmetic and bit operators when either side is a Python object.
pub fn binary(op: &str, x: &Value, y: &Value) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    let (l, r) = operands(a, x, y)?;
    let res = if op == "**" {
        unsafe { (a.power)(l.0, r.0, a.none) }
    } else {
        let f = a.binops.iter().find(|(o, _)| *o == op).map(|(_, f)| *f).ok_or_else(|| Fault::wrong_type(format!("no Python operator '{op}'")))?;
        unsafe { f(l.0, r.0) }
    };
    from_py(a, Obj::new(res, a)?.0)
}

/// `-h`, `+h`, `~h`.
pub fn unary(op: &str, v: &Value) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    PENDING.with(|p| p.borrow_mut().take());
    let o = to_py(a, v)?;
    let f = a.unops.iter().find(|(n, _)| *n == op).map(|(_, f)| *f).ok_or_else(|| Fault::wrong_type(format!("no Python operator '{op}'")))?;
    from_py(a, Obj::new(unsafe { f(o.0) }, a)?.0)
}

/// `x < y` (and the other five comparisons) through Python's rich comparison.
pub fn compare(op: &str, x: &Value, y: &Value) -> RtResult<Value> {
    let _g = Gil::take()?;
    let a = api()?;
    let code = match op {
        "<" => 0,
        "<=" => 1,
        "==" => 2,
        "!=" => 3,
        ">" => 4,
        ">=" => 5,
        _ => return Err(Fault::wrong_type(format!("no Python comparison '{op}'"))),
    };
    let (l, r) = operands(a, x, y)?;
    from_py(a, Obj::new(unsafe { (a.richcompare)(l.0, r.0, code) }, a)?.0)
}

/// `item in h`.
pub fn contains(h: &Value, item: &Value) -> RtResult<bool> {
    let _g = Gil::take()?;
    let a = api()?;
    let (c, i) = operands(a, h, item)?;
    match unsafe { (a.contains)(c.0, i.0) } {
        -1 => Err(take_error(a)),
        n => Ok(n != 0),
    }
}

/// Which libpython was loaded (for diagnostics).
pub fn library() -> Option<String> {
    API.get().and_then(|r| r.as_ref().ok()).map(|a| a.version.clone())
}
