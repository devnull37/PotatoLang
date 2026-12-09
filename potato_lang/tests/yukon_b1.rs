//! B1 "Batteries": csv, files and paths, regex, env/args, subprocess, HTTP client, datetime, plots.
//! Every program runs on the interpreter, the VM and the JIT tier and must print the same text.
//! The HTTP tests talk to a local server thread; nothing leaves the machine.
use potatolang::{vm::yukon, yukon::check_typed_program};
use ptl_rt::builtins::{host::MemoryHost, Runtime};
use std::io::{Read, Write};
use std::net::TcpListener;

fn run_all(source: &str) -> String {
    let mut outs = Vec::new();
    {
        let mut it = potatolang::interp::yukon::Interpreter::new(MemoryHost::default(), Default::default());
        let r = it.run(source, "b1.ptl");
        assert_eq!(r, Ok(0), "interp: {source}");
        outs.push(("interp", it.runtime.host.output.clone()));
    }
    {
        let checked = check_typed_program(source, "b1.ptl");
        let program = yukon::compile_hir(&checked.hir, source, "b1.ptl").map_err(|d| d.one_line()).unwrap();
        let mut rt = Runtime::new(MemoryHost::default(), 0);
        let r = ptl_vm::Vm::new(&program).run(&mut rt).map_err(|e| yukon::diagnostic(e, source).one_line());
        assert_eq!(r, Ok(0), "vm: {source}");
        outs.push(("vm", rt.host.output));
    }
    {
        let checked = check_typed_program(source, "b1.ptl");
        let mut rt = Runtime::new(MemoryHost::default(), 0);
        let r = potatolang::jit::tier::run(&checked.hir, source, "b1.ptl", &mut rt, false).map_err(|d| d.one_line());
        assert_eq!(r, Ok(0), "jit: {source}");
        outs.push(("jit", rt.host.output));
    }
    for (tier, out) in &outs[1..] {
        assert_eq!(out, &outs[0].1, "{tier} differs from interp for {source}");
    }
    outs.remove(0).1
}
fn scratch(name: &str) -> String {
    let dir = format!("{}/b1-{name}", env!("CARGO_TARGET_TMPDIR"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn errors(source: &str) -> Vec<String> {
    check_typed_program(source, "b1.ptl").diags.iter().filter(|d| d.is_error()).map(|d| d.code.clone()).collect()
}

#[test]
fn regex_matches_python_meaning() {
    let out = run_all(
        "print(re.match(\"a+\", \"aab\"), re.match(\"b\", \"aab\"), re.search(\"b\", \"aab\"), re.fullmatch(\"a+\", \"aab\"))\n\
         print(re.findall(\"[a-z]+\", \"ab 12 cd\"), re.findall(\"(\\\\w)(\\\\d)\", \"a1 b2\"), re.findall(\"x(\\\\d)\", \"x1 x2\"))\n\
         print(re.sub(\"(\\\\d+)-(\\\\d+)\", \"\\\\2:\\\\1\", \"10-20 3-4\"), re.sub(\"a\", \"_\", \"aaa\", count=2))\n\
         print(re.split(\"[,;]\", \"a,b;c\"), re.split(\"(-)\", \"a-b\"), re.split(\",\", \"a,b,c\", maxsplit=1))\n\
         print(re.groups(\"(a)(x)?\", \"ab\"), re.groupdict(\"(?P<k>\\\\w)=(?P<v>\\\\d)\", \"a=1\"), re.escape(\"a.b\"))\n",
    );
    assert_eq!(
        out,
        "aa None b None\n\
         ['ab', 'cd'] [('a', '1'), ('b', '2')] ['1', '2']\n\
         20:10 4:3 __a\n\
         ['a', 'b', 'c'] ['a', '-', 'b'] ['a', 'b,c']\n\
         ['a', None] {'k': 'a', 'v': '1'} a\\.b\n"
    );
    assert_eq!(errors("print(re.sub(\"a\", 1, \"b\"))"), ["T303"]);
    assert_eq!(errors("print(re.replace(\"a\", \"b\", \"c\"))"), ["E105"]);
}

#[test]
fn csv_text_and_files_round_trip() {
    let dir = scratch("csv");
    let out = run_all(&format!(
        "print(csv.loads(\"a,b\\n1,\\\"x,y\\\"\\n\\n3,\\\"q\\\"\\\"z\\\"\\n\"))\n\
         print(csv.dumps([[\"n\", \"v\"], [1, 2.5], [\"a,b\", None]]), end=\"\")\n\
         csv.write(\"{dir}/r.csv\", [[\"n\", \"v\"], [1, 2], [3, 4]])\n\
         print(csv.read(\"{dir}/r.csv\"))\n\
         csv.write_dicts(\"{dir}/d.csv\", [{{\"a\": 1, \"b\": \"x\"}}, {{\"a\": 2}}])\n\
         print(read_file(\"{dir}/d.csv\"), end=\"\")\n\
         print(csv.read_dicts(\"{dir}/d.csv\"), csv.loads(\"a;b\", delimiter=\";\"))\n"
    ));
    assert_eq!(
        out,
        "[['a', 'b'], ['1', 'x,y'], [], ['3', 'q\"z']]\n\
         n,v\n1,2.5\n\"a,b\",\n\
         [['n', 'v'], ['1', '2'], ['3', '4']]\n\
         a,b\n1,x\n2,\n\
         [{'a': '1', 'b': 'x'}, {'a': '2', 'b': ''}] [['a', 'b']]\n"
    );
}

#[test]
fn files_paths_glob_json_env_and_args() {
    let dir = scratch("files");
    let out = run_all(&format!(
        "os.makedirs(\"{dir}/sub/deep\")\n\
         write_file(\"{dir}/a.txt\", \"hi\")\n\
         append_file(\"{dir}/a.txt\", \" there\")\n\
         write_file(\"{dir}/sub/deep/b.txt\", \"x\")\n\
         print(read_file(\"{dir}/a.txt\"), os.path.exists(\"{dir}/a.txt\"), os.path.isdir(\"{dir}/sub\"), os.path.isfile(\"{dir}/sub\"), os.path.getsize(\"{dir}/a.txt\"))\n\
         print(os.listdir(\"{dir}\"), len(glob.glob(\"{dir}/*.txt\")), len(glob.glob(\"{dir}/**/*.txt\")), len(glob.glob(\"{dir}/**/*.txt\", recursive=True)))\n\
         print(os.path.join(\"a\", \"b\", \"c.tar.gz\"), os.path.join(\"a\", \"/b\"), os.path.basename(\"/x/y.txt\"), os.path.dirname(\"/x/y.txt\"), os.path.splitext(\"y.tar.gz\"), os.path.splitext(\".bashrc\"))\n\
         json.dump({{\"k\": [1, 2]}}, \"{dir}/o.json\", sort_keys=True)\n\
         print(json.load(\"{dir}/o.json\"), os.getenv(\"B1_SURELY_UNSET\"), os.getenv(\"B1_SURELY_UNSET\", \"d\"), type_of(sys.argv))\n\
         os.rename(\"{dir}/a.txt\", \"{dir}/c.txt\")\n\
         os.remove(\"{dir}/c.txt\")\n\
         os.remove(\"{dir}/o.json\")\n\
         print(os.path.exists(\"{dir}/c.txt\"), \"HOME\" in os.environ, len(os.getcwd()) > 0)\n"
    ).replace("type_of(sys.argv)", "isinstance(sys.argv, list)"));
    assert_eq!(
        out,
        "hi there True True False 8\n\
         ['a.txt', 'sub'] 1 0 2\n\
         a/b/c.tar.gz /b y.txt /x ('y.tar', '.gz') ('.bashrc', '')\n\
         {'k': [1, 2]} None d True\n\
         False True True\n"
    );
    assert_eq!(errors("os.path.exists(1)"), ["T303"]);
}

#[test]
fn subprocess_runs_commands() {
    let out = run_all(
        "let r = subprocess.run([\"echo\", \"hi\"])\n\
         print(r[\"returncode\"], repr(r[\"stdout\"]), repr(r[\"stderr\"]))\n\
         print(subprocess.run(\"cat; exit 3\", input=\"piped\", shell=True))\n\
         print(subprocess.run([\"pwd\"], cwd=\"/\")[\"stdout\"], end=\"\")\n",
    );
    assert_eq!(out, "0 'hi\\n' ''\n{'returncode': 3, 'stdout': 'piped', 'stderr': ''}\n/\n");
    let (checked, _) = (check_typed_program("subprocess.run([\"sleep\", \"5\"], timeout=0.1)", "b1.ptl"), 0);
    let mut it = potatolang::interp::yukon::Interpreter::new(MemoryHost::default(), Default::default());
    let _ = checked;
    let d = it.run("subprocess.run([\"sleep\", \"5\"], timeout=0.1)", "b1.ptl").unwrap_err();
    assert_eq!(d.code, "R218");
}

#[test]
fn datetime_and_strftime() {
    let out = run_all(
        "print(datetime.strptime(\"10/Oct/2026 08:05 PM\", \"%d/%b/%Y %I:%M %p\"), datetime.fromisoformat(\"2026-10-10T12:00:00+02:00\"))\n\
         print(datetime.add(\"2026-02-28\", days=1, hours=36), datetime.diff(\"2026-03-01\", \"2026-02-01\"), datetime.weekday(\"2026-10-10\"))\n\
         print(datetime.strftime(\"2026-10-10T08:30:15\", \"%A %B %e %Y %j %H:%M:%S %%\"), datetime.timestamp(\"1970-01-02\"), datetime.fromtimestamp(1.5))\n\
         print(time.strftime(\"%Y-%m-%d %a\", 86400 * 365), datetime.now(), datetime.today())\n",
    );
    assert_eq!(
        out,
        "2026-10-10T20:05:00 2026-10-10T10:00:00\n\
         2026-03-02T12:00:00 2419200.0 5\n\
         Saturday October 10 2026 283 08:30:15 % 86400.0 1970-01-01T00:00:01.500000\n\
         1971-01-01 Fri 1970-01-01T00:00:00 1970-01-01\n"
    );
    let mut it = potatolang::interp::yukon::Interpreter::new(MemoryHost::default(), Default::default());
    assert_eq!(it.run("print(datetime.fromisoformat(\"2026-13-01\"))", "b1.ptl").unwrap_err().code, "R218");
    assert_eq!(it.run("print(datetime.strptime(\"x\", \"%Y\"))", "b1.ptl").unwrap_err().code, "R218");
}

#[test]
fn plots_text_and_files() {
    let dir = scratch("plot");
    let out = run_all(&format!(
        "print(plot.sparkline([1, 3, 2, 8, 5]), plot.sparkline([2, 2]))\n\
         print(plot.bar({{\"a\": 3, \"bb\": 10, \"c\": 0.5}}, width=20))\n\
         print(plot.bar([1, 2]))\n\
         plot.line([1, 4, 2, 8], \"{dir}/p.svg\", title=\"T <1>\")\n\
         plot.line([1.5, 4, 2], \"{dir}/p.png\", xs=[0, 1, 2], width=200, height=100)\n"
    ));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "▁▃▂█▅ ▁▁");
    assert_eq!(lines[1], " a │██████ 3");
    assert_eq!(lines[2], "bb │████████████████████ 10");
    assert_eq!(lines[3], " c │█ 0.5");
    assert!(lines[4].starts_with("0 │") && lines[5].ends_with(" 2"));
    let svg = std::fs::read_to_string(format!("{dir}/p.svg")).unwrap();
    assert!(svg.starts_with("<svg ") && svg.contains("<polyline") && svg.contains("T &lt;1&gt;"));
    let png = std::fs::read(format!("{dir}/p.png")).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png[16..24], &[0, 0, 0, 200, 0, 0, 0, 100]);
    assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));
}

/// A tiny HTTP/1.1 server: answers each request with a JSON echo of method, path, a header and the body.
fn serve(requests: usize) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..requests {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            let (head_end, len) = loop {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                    let len = head.lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |v| v.trim().parse().unwrap());
                    break (i + 4, len);
                }
            };
            while buf.len() < head_end + len {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
            let body = String::from_utf8_lossy(&buf[head_end..]).into_owned();
            let first = head.lines().next().unwrap().to_owned();
            let mut parts = first.split(' ');
            let (method, path) = (parts.next().unwrap(), parts.next().unwrap());
            let header = |name: &str| head.lines().find_map(|l| l.to_lowercase().strip_prefix(&format!("{name}: ")).map(|_| l.split_once(": ").unwrap().1.to_owned())).unwrap_or_default();
            let payload = format!(
                "{{\"method\": \"{method}\", \"path\": \"{path}\", \"x\": \"{}\", \"type\": \"{}\", \"body\": {}}}",
                header("x-test"),
                header("content-type"),
                ptl_rt_json(&body)
            );
            let status = if path.starts_with("/missing") { "404 Not Found" } else { "200 OK" };
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nX-Reply: yes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len());
        }
    });
    port
}
fn ptl_rt_json(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

#[test]
fn http_client_against_a_local_server() {
    // run_all runs the program on three tiers, so the server answers 3 x 4 requests.
    let port = serve(12);
    let source = format!(
        "let base = \"http://127.0.0.1:{port}\"\n\
         let r = requests.get(base + \"/hello\", headers={{\"X-Test\": \"yes\"}}, params={{\"q\": \"a b\"}})\n\
         let d = json.loads(r[\"text\"])\n\
         print(r[\"status_code\"], r[\"ok\"], r[\"headers\"][\"x-reply\"], d[\"method\"], d[\"path\"], d[\"x\"])\n\
         let p = requests.post(base + \"/p\", json={{\"n\": [1, 2]}})\n\
         let e = json.loads(p[\"text\"])\n\
         print(p[\"status_code\"], e[\"method\"], e[\"type\"], e[\"body\"])\n\
         let f = json.loads(requests.post(base + \"/f\", data={{\"a\": \"1 2\", \"b\": \"x\"}})[\"text\"])\n\
         print(f[\"type\"], f[\"body\"])\n\
         let m = requests.get(base + \"/missing\")\n\
         print(m[\"status_code\"], m[\"ok\"])\n"
    );
    let out = run_all(&source);
    assert_eq!(
        out,
        "200 True yes GET /hello?q=a%20b yes\n\
         200 POST application/json {\"n\": [1, 2]}\n\
         application/x-www-form-urlencoded a=1%202&b=x\n\
         404 False\n"
    );
    // A connection failure aborts with R218 instead of returning a dict.
    let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut it = potatolang::interp::yukon::Interpreter::new(MemoryHost::default(), Default::default());
    let d = it.run(&format!("print(requests.get(\"http://127.0.0.1:{dead}/\", timeout=2))"), "b1.ptl").unwrap_err();
    assert_eq!(d.code, "R218");
}
