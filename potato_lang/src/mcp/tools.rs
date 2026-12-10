use super::{json::{Json, parse}, Server, tool_error, MAX_SESSIONS};
use crate::error::render::{json_list, Obj};
use std::{collections::BTreeSet, fs, io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}, time::{Duration, Instant}, sync::atomic::{AtomicU64, Ordering}};
const OUTPUT_CAP: u64 = 8 * 1024 * 1024;

impl Server {
    pub(super) fn call(&mut self, name: &str, args: &Json) -> (String, bool) {
        match self.execute(name, args) {
            Ok(raw) => {
                let is_error = parse(&raw).ok().is_some_and(|v| {
                    (v.get("schema").and_then(Json::text) == Some("ptl.tool-error/2")) || ["diags", "remaining"].iter().any(|key| v.get(key).and_then(Json::array).is_some_and(|ds| ds.iter().any(|d| d.get("code").and_then(Json::text).is_some_and(|code| code.starts_with('A'))))) || v.get("ok") == Some(&Json::Bool(false)) && (name == "ptl_edit" || v.get("error").and_then(|e| e.get("code")).and_then(Json::text).is_some_and(|c| c.starts_with('A')))
                });
                (raw, is_error)
            },
            Err(msg) => tool_error("A606", &msg),
        }
    }
    fn execute(&mut self, name: &str, args: &Json) -> Result<String, String> {
        let mut argv = vec![];
        let mut temporary = None;
        let mut timeout = Duration::from_secs(15);
        match name {
            "ptl_spec" => return crate::docs::spec_json(text(args, "section").unwrap_or("core")).ok_or("unknown spec section".into()),
            "ptl_explain" => return crate::error::registry::lookup(text(args, "code").unwrap()).map(|c| c.to_json()).ok_or("unknown diagnostic code".into()),
            "ptl_outline" => argv.extend(["outline".into(), positional(text(args, "file").unwrap())?]),
            "ptl_show" => {
                argv.extend(["show".into(), text(args, "symbol").unwrap().into()]);
                if text(args, "symbol").unwrap().starts_with('-') {return Err("selector cannot start with `-`".into());}
                if let Some(file) = text(args, "file") {argv.extend(["--file".into(), file.into()]);}
            },
            "ptl_edit" => return Ok(crate::agent::edit_json(&args.dump()).to_json()),
            "ptl_repl" => {
                let session = text(args, "session").unwrap();
                if !self.sessions.contains_key(session) && self.sessions.len() >= MAX_SESSIONS {return Err("at most 32 live sessions; reuse a session and reset it".into());}
                let session = self.sessions.entry(session.into()).or_default();
                return Ok(session.request(&args.dump()));
            },
            "ptl_profile" => return Ok(tool_error("A600", "the P10 profiler is not installed; ptl_profile becomes available when P10 lands").0),
            "ptl_fmt" => return format_files(args),
            "ptl_check" => {
                let files = paths(args)?;
                if files.is_empty() {
                    return Ok(crate::error::envelope::Check::new(0, vec![]).to_json(crate::error::render::Format::Concise, &crate::error::SourceMap::new()));
                }
                argv.push("check".into()); argv.extend(files);
                option(args, "format", "--format", &mut argv);
                number_option(args, "max_diagnostics", "--max-diagnostics", &mut argv)?;
                flag(args, "types", "--types", &mut argv); flag(args, "shapes", "--shapes", &mut argv);
            },
            "ptl_scope" => argv.extend(["type-at".into(), positional(text(args, "at").unwrap())?]),
            "ptl_fix" => {
                argv.push("fix".into()); argv.extend(paths(args)?);
                option(args, "level", "--level", &mut argv); flag(args, "dry_run", "--dry-run", &mut argv);
                if let Some(only) = args.get("only").and_then(Json::array).filter(|a| !a.is_empty()) {
                    let codes: Vec<_> = only.iter().filter_map(Json::text).collect();
                    if codes.iter().any(|c| crate::error::registry::lookup(c).is_none()) {return Err("only contains an unknown diagnostic code".into());}
                    argv.push("--only".into()); argv.extend(codes.iter().map(|c| (*c).into()));
                }
            },
            "ptl_run" => {
                argv.push("run".into());
                if let Some(code) = text(args, "code") {
                    temporary = Some(Temporary::source(code)?);
                    argv.push(temporary.as_ref().unwrap().path.to_string_lossy().into());
                } else {argv.push(positional(text(args, "file").unwrap())?);}
                number_option(args, "seed", "--seed", &mut argv)?;
                let seconds = args.get("timeout_s").map(Json::dump).unwrap_or("10".into());
                timeout = Duration::try_from_secs_f64(seconds.parse::<f64>().map_err(|_| "invalid timeout")? + 2.).map_err(|_| "invalid timeout")?;
                argv.extend(["--timeout".into(), seconds, "--input".into(), text(args,"input").unwrap_or("").into()]);
                let default_tier = crate::testing::run::RunOptions::default().tier;
                let tier = text(args, "tier").unwrap_or(&default_tier);
                argv.extend(["--tier".into(), tier.into()]);
            },
            "ptl_test" => {
                argv.push("test".into()); argv.extend(paths(args)?);
                option(args, "filter", "--filter", &mut argv); flag(args, "fail_fast", "--fail-fast", &mut argv);
            },
            _ => return Err("unknown tool".into()),
        }
        argv.push("--json".into());
        let (output, exit) = command(&self.executable, &argv, timeout)?;
        let mut result = if name == "ptl_test" {test_result(&output)?} else {parse(output.trim()).map_err(|e| format!("invalid CLI response: {e}"))?};
        if exit == 2 || exit == 70 {return Err(format!("CLI rejected the request: {}", result.get("msg").and_then(Json::text).unwrap_or("internal tool error")));}
        if matches!(name, "ptl_show" | "ptl_outline") && result.get("schema").and_then(Json::text) == Some("ptl.check/2") {
            let diags = result.get("diags").and_then(Json::array).unwrap_or(&[]);
            if !diags.iter().any(|d| d.get("code").and_then(Json::text).is_some_and(|code| code.starts_with('A'))) {
                return Ok(tool_error("A603", "the source does not parse; call ptl_check to locate the syntax error").0);
            }
            return Ok(Obj::new().str("schema", "ptl.tool-error/2").bool("ok", false)
                .raw("diags", &result.get("diags").map(Json::dump).unwrap_or("[]".into())).finish());
        }
        if let Some(file) = temporary {remap_source(&mut result, &file.path.to_string_lossy());}
        Ok(result.dump())
    }
}
fn text<'a>(args: &'a Json, key: &str) -> Option<&'a str> {args.get(key).and_then(Json::text)}
fn positional(value: &str) -> Result<String, String> {
    if value.is_empty() {return Err("empty positional argument".into());}
    Ok(if value.starts_with('-') {format!("./{value}")} else {value.into()})
}
fn option(args: &Json, key: &str, flag: &str, argv: &mut Vec<String>) {
    if let Some(s) = text(args, key) {argv.extend([flag.into(), s.into()]);}
}
fn number_option(args: &Json, key: &str, flag: &str, argv: &mut Vec<String>) -> Result<(), String> {
    if let Some(Json::Number(n)) = args.get(key) {
        let normalized = if let Ok(n) = n.parse::<u64>() {n.to_string()} else {
            let n = n.parse::<f64>().map_err(|_| "invalid unsigned integer")?;
            if !(0. ..u64::MAX as f64).contains(&n) || n.fract() != 0. {return Err(format!("{key} is outside the unsigned 64-bit range"));}
            (n as u64).to_string()
        };
        argv.extend([flag.into(), normalized]);
    }
    Ok(())
}
fn flag(args: &Json, key: &str, flag: &str, argv: &mut Vec<String>) {if args.get(key).is_some_and(Json::flag) {argv.push(flag.into());}}
fn collect(path: &Path, out: &mut Vec<String>) -> Result<(), String> {
    if path.is_dir() {
        let mut entries = fs::read_dir(path).map_err(|e| e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name(); let name = name.to_string_lossy();
            if name.starts_with('.') || name == "target" || name.starts_with("target-") {continue;}
            let kind = e.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() {collect(&e.path(), out)?;} else if kind.is_file() && e.path().extension().is_some_and(|s|s=="ptl") {out.push(e.path().to_string_lossy().trim_start_matches("./").replace('\\', "/"));}
        }
    } else {out.push(path.to_string_lossy().replace('\\', "/"));}
    Ok(())
}
fn paths(args: &Json) -> Result<Vec<String>, String> {
    let supplied = args.get("paths").and_then(Json::array).unwrap_or(&[]);
    let mut files = vec![];
    if supplied.is_empty() {collect(Path::new("."), &mut files)?;} else {for path in supplied {collect(Path::new(path.text().unwrap()), &mut files)?;}}
    files.sort(); files.dedup();
    let mut seen = BTreeSet::new();
    files.retain(|p| seen.insert(fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p))));
    files.into_iter().map(|p| positional(&p)).collect()
}
pub(super) fn format_files(args: &Json) -> Result<String, String> {
    let mut changed = vec![]; let mut prepared = vec![];
    for file in paths(args)? {
        let before = fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
        let after = crate::fmt::format_yukon(&before, &file).map_err(|ds| ds.iter().map(|d|d.one_line()).collect::<Vec<_>>().join("\n"))?;
        if before != after {changed.push(file.clone());prepared.push((file, before, after));}
    }
    if !args.get("check").is_some_and(Json::flag) {
        for (file, before, _) in &prepared {
            if fs::read_to_string(file).ok().as_ref() != Some(before) {return Err(format!("A602: {file} changed while formatting"));}
        }
        for (file, before, after) in prepared {
            // A2's atomic write is reached through a single guarded full-file text edit.
            let request = Obj::new().str("schema", "ptl.edit/2").str("file", &file).str("require", "parse")
                .raw("edits", &format!("[{}]", Obj::new().str("old_text", &before).str("new_text", &after).finish())).finish();
            let result = crate::agent::edit_json(&request);
            if !result.ok {return Ok(Obj::new().str("schema", "ptl.tool-error/2").bool("ok", false).raw("diags", &json_list(result.diags.iter().map(|d| d.to_json()))).finish());}
        }
    }
    Ok(Obj::new().str("schema", "ptl.fmt/2").raw("changed", &json_list(changed.iter().map(|s|crate::error::json_str(s)))).finish())
}
fn test_result(output: &str) -> Result<Json, String> {
    let mut summary = None; let mut failures = vec![];
    for line in output.lines() {
        let event = parse(line).map_err(|e| format!("invalid test event: {e}"))?;
        match event.get("type").and_then(Json::text) {Some("summary") => summary = Some(event), Some("fail") => failures.push(event), _ => {}}
    }
    let summary = summary.ok_or_else(|| format!("test command returned no summary: {}", output.chars().take(300).collect::<String>()))?;
    parse(&Obj::new().str("schema", "ptl.test-result/2").raw("summary", &summary.dump()).raw("failures", &json_list(failures.iter().map(Json::dump))).finish())
}
/// Drain both pipes while bounding retained output. A deadline kills and reaps the child.
fn command(executable: &Path, args: &[String], timeout: Duration) -> Result<(String, i32), String> {
    let mut child = Command::new(executable).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e|e.to_string())?;
    let stdout = child.stdout.take().unwrap(); let stderr = child.stderr.take().unwrap();
    let capture = |pipe: Box<dyn Read + Send>| std::thread::spawn(move || {
        let mut output = Vec::new(); let mut pipe = pipe;
        let mut buffer = [0u8; 8192]; let mut capped = false;
        loop {let n = match pipe.read(&mut buffer) {Ok(0) | Err(_) => break, Ok(n) => n};
            let retain = n.min((OUTPUT_CAP as usize).saturating_sub(output.len()));output.extend_from_slice(&buffer[..retain]);capped |= retain<n;}
        (output, capped)
    });
    let output = capture(Box::new(stdout)); let errors = capture(Box::new(stderr));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {Ok(Some(s)) => break Ok(s), Ok(None) => {}, Err(e) => break Err(e.to_string())}
        if start.elapsed() >= timeout {break Err("tool exceeded its execution deadline".into());}
        std::thread::sleep(Duration::from_millis(2));
    };
    if status.is_err() {let _ = child.kill();}
    let _ = child.wait();
    let (output, capped) = output.join().map_err(|_|"output reader failed")?;
    let (errors, _) = errors.join().map_err(|_|"stderr reader failed")?;
    let status = status?;
    if capped {return Err("tool response exceeds 8 MiB; narrow paths or diagnostics".into());}
    if output.is_empty() {return Err(format!("CLI returned no JSON: {}", String::from_utf8_lossy(&errors)));}
    Ok((String::from_utf8(output).map_err(|_|"CLI response is not UTF-8")?, status.code().unwrap_or(70)))
}
struct Temporary {path: PathBuf, directory: PathBuf}
impl Temporary {
    fn source(source: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!("ptl-mcp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let builder = {
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            { use std::os::unix::fs::DirBuilderExt; builder.mode(0o700); }
            builder
        };
        builder.create(&directory).map_err(|e|e.to_string())?;
        // A hyphen keeps this private entry name outside the import-name grammar.
        let result = Self {path: directory.join("__mcp-code.ptl"), directory};
        // Imports are siblings of the private entry file. Link project modules into the
        // private scratch directory; file I/O still uses the real project's cwd.
        // Transitive sibling imports work without copying or editing project source.
        let cwd = std::env::current_dir().map_err(|e|e.to_string())?;
        for entry in fs::read_dir(&cwd).map_err(|e|e.to_string())? {
            let entry = entry.map_err(|e|e.to_string())?;
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "ptl") && path.is_file() && entry.file_name() != "__mcp-code.ptl" {
                let destination = result.directory.join(entry.file_name());
                #[cfg(unix)]
                std::os::unix::fs::symlink(&path, destination).map_err(|e|e.to_string())?;
                #[cfg(not(unix))]
                fs::copy(&path, destination).map_err(|e|e.to_string())?;
            }
        }
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&result.path).map_err(|e|e.to_string())?;
        file.write_all(source.as_bytes()).map_err(|e|e.to_string())?;Ok(result)
    }
}
impl Drop for Temporary {fn drop(&mut self) {let _ = fs::remove_dir_all(&self.directory);}}
fn remap_source(value: &mut Json, path: &str) {
    match value {
        Json::Object(object) => for (key, value) in object {
            if key != "at" { remap_source(value, path); continue; }
            let Json::String(span) = value else {continue;};
            if let Some(rest) = span.strip_prefix(path).filter(|s|s.starts_with(':')) {
                *span = format!("code.ptl{rest}");
            } else if let Some(parent) = Path::new(path).parent() {
                let prefix = format!("{}/", parent.to_string_lossy());
                if let Some(relative) = span.strip_prefix(&prefix) { *span = relative.to_string(); }
            }
        },
        Json::Array(items) => for value in items { remap_source(value, path); },
        _ => {},
    }
}
