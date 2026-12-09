//! B2 batteries: every successful program must agree on interpreter, VM and JIT.
use potatolang::{vm::yukon, yukon::check_typed_program};
use ptl_rt::builtins::{host::MemoryHost, Runtime};

fn run_all(source: &str) -> String {
    let mut outs = Vec::new();
    {
        let mut it = potatolang::interp::yukon::Interpreter::new(MemoryHost::default(), Default::default());
        let r = it.run(source, "b2.ptl");
        assert_eq!(r, Ok(0), "interp: {source}");
        outs.push(("interp", it.runtime.host.output.clone()));
    }
    {
        let checked = check_typed_program(source, "b2.ptl");
        let program = yukon::compile_hir(&checked.hir, source, "b2.ptl").map_err(|d| d.one_line()).unwrap();
        let mut rt = Runtime::new(MemoryHost::default(), 0);
        let r = ptl_vm::Vm::new(&program).run(&mut rt).map_err(|e| yukon::diagnostic(e, source).one_line());
        assert_eq!(r, Ok(0), "vm: {source}");
        outs.push(("vm", rt.host.output));
    }
    {
        let checked = check_typed_program(source, "b2.ptl");
        let mut rt = Runtime::new(MemoryHost::default(), 0);
        let r = potatolang::jit::tier::run(&checked.hir, source, "b2.ptl", &mut rt, false).map_err(|d| d.one_line());
        assert_eq!(r, Ok(0), "jit: {source}");
        outs.push(("jit", rt.host.output));
    }
    for (tier, out) in &outs[1..] { assert_eq!(out, &outs[0].1, "{tier} differs from interp for {source}"); }
    outs.remove(0).1
}

fn runtime_fault(source: &str) -> String {
    let mut it = potatolang::interp::yukon::Interpreter::new(MemoryHost::default(), Default::default());
    let interp = it.run(source, "b2.ptl").unwrap_err();

    let checked = check_typed_program(source, "b2.ptl");
    let program = yukon::compile_hir(&checked.hir, source, "b2.ptl").unwrap();
    let mut vm_rt = Runtime::new(MemoryHost::default(), 0);
    let vm = ptl_vm::Vm::new(&program).run(&mut vm_rt).unwrap_err();
    let vm = yukon::diagnostic(vm, source);

    let mut jit_rt = Runtime::new(MemoryHost::default(), 0);
    let jit = potatolang::jit::tier::run(&checked.hir, source, "b2.ptl", &mut jit_rt, false).unwrap_err();
    assert_eq!(interp.code, "R218");
    assert_eq!(vm.code, "R218");
    assert_eq!(jit.code, "R218");
    interp.code
}

fn scratch(name: &str) -> String {
    let base = std::env::var("PTL_B2_SCRATCH").unwrap_or_else(|_| env!("CARGO_TARGET_TMPDIR").to_owned());
    let dir = format!("{base}/b2-{name}");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn hashlib_and_base64_use_text() {
    let out = run_all(
        "print(hashlib.md5(\"abc\"))\n\
         print(hashlib.sha1(\"abc\"))\n\
         print(hashlib.sha256(\"abc\"))\n\
         print(hashlib.sha512(\"abc\"))\n\
         print(base64.b64encode(\"hello\"), base64.b64decode(\"aGVsbG8=\"))\n\
         print(base64.urlsafe_b64encode(\"ÿÿ\"), base64.urlsafe_b64decode(\"w7_Dvw==\"))\n",
    );
    assert_eq!(out,
        "900150983cd24fb0d6963f7d28e17f72\n\
         a9993e364706816aba3e25717850c26c9cd0d89d\n\
         ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n\
         ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f\n\
         aGVsbG8= hello\n\
         w7_Dvw== ÿÿ\n");
    assert_eq!(runtime_fault("print(base64.b64decode(\"!\"))"), "R218");
    assert_eq!(runtime_fault("print(base64.b64decode(\"/w==\"))"), "R218");
}

#[test]
fn uuid_and_logging_are_plain_text_effects() {
    let out = run_all(
        "let id = uuid.uuid4()\n\
         print(len(id), id[14], id[19] in [\"8\", \"9\", \"a\", \"b\"])\n\
         logging.basicConfig(level=\"DEBUG\")\n\
         logging.debug(\"debug message\")\n\
         logging.info(\"info message\")\n\
         logging.warning(\"warning message\")\n\
         logging.error(\"error message\")\n",
    );
    assert_eq!(out, "36 4 True\n");
}

#[test]
fn shutil_and_walk_use_sorted_rows() {
    let dir = scratch("filesystem");
    let out = run_all(&format!(
        "os.makedirs(\"{dir}/src/sub\")\n\
         write_file(\"{dir}/src/a.txt\", \"data\")\n\
         let dest = shutil.copy(\"{dir}/src/a.txt\", \"{dir}/copy.txt\")\n\
         print(dest == \"{dir}/copy.txt\", read_file(dest))\n\
         print(os.walk(\"{dir}/src\"))\n\
         print(shutil.which(\"sh\") != None, shutil.which(\"b2-no-such-executable\") == None)\n\
         shutil.rmtree(\"{dir}/src\")\n"
    ));
    assert_eq!(out.lines().next(), Some("True data"));
    let walk = format!("[['{dir}/src', ['sub'], ['a.txt']], ['{dir}/src/sub', [], []]]");
    assert!(out.contains(walk.as_str()));
    assert_eq!(out.lines().last(), Some("True True"));
    assert_eq!(std::fs::read_to_string(format!("{dir}/copy.txt")).unwrap(), "data");
}

struct TmpdirRestore(Option<std::ffi::OsString>);
impl Drop for TmpdirRestore {
    fn drop(&mut self) {
        unsafe {
            if let Some(value) = &self.0 { std::env::set_var("TMPDIR", value); }
            else { std::env::remove_var("TMPDIR"); }
        }
    }
}

#[test]
fn mkdtemp_uses_tmpdir_and_cleans_up() {
    let dir = scratch("tmpdir");
    let _restore = TmpdirRestore(std::env::var_os("TMPDIR"));
    unsafe { std::env::set_var("TMPDIR", &dir); }
    let out = run_all(
        "let p = tempfile.mkdtemp(prefix=\"b2-\")\n\
         print(os.path.dirname(p) == \"__TMPDIR__\")\n\
         shutil.rmtree(p)\n".replace("__TMPDIR__", &dir).as_str(),
    );
    assert_eq!(out, "True\n");
}

