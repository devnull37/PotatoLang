//! F8's CLI adapter; isolated so the runtime and agent-interface WPs own their adapters.
use super::{check_typed_program, type_query::type_at};
use crate::error::{
    diag::{Diag, SourceMap},
    envelope::{Check, Usage},
    render::Format,
};
pub fn dispatch(args: &[String]) -> Option<i32> {
    match args.first().map(String::as_str) {
        Some("check") => Some(check(&args[1..])),
        Some("type-at") => Some(scope(&args[1..])),
        _ => None,
    }
}
fn usage(msg: &str, json: bool, hint: &str) -> i32 {
    let u = Usage::new(msg, hint);
    if json {
        println!("{}", u.to_json());
    } else {
        eprintln!("{}", u.to_text());
    }
    2
}
fn check(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let mut types = false;
    let mut pretty = false;
    let mut format = Format::Concise;
    let mut max = crate::error::envelope::DEFAULT_MAX_DIAGNOSTICS;
    let mut paths = Vec::new();
    // `None` is auto: `.py` files check as Python, everything else as Yukon.
    let mut dialect: Option<crate::py_dialect::Dialect> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" | "--no-color" => {}
            "--dialect" => {
                i += 1;
                let d = args.get(i).map(String::as_str).unwrap_or("");
                if d != "auto" {
                    let Some(d) = crate::py_dialect::Dialect::parse(d) else {
                        return usage(
                            "--dialect needs py, ptl, yukon or auto",
                            json,
                            "potato check agent.py --dialect py --json",
                        );
                    };
                    dialect = Some(d);
                }
            }
            "--types" | "--shapes" => types = true,
            "--pretty" => pretty = true,
            "--format" => {
                i += 1;
                let Some(f) = args.get(i).and_then(|a| Format::parse(a)) else {
                    return usage(
                        "--format needs concise or detailed",
                        json,
                        "potato check FILE --format detailed",
                    );
                };
                format = f;
            }
            "--max-diagnostics" => {
                i += 1;
                let Some(n) = args.get(i).and_then(|a| a.parse().ok()) else {
                    return usage(
                        "--max-diagnostics needs a nonnegative integer",
                        json,
                        "potato check FILE --max-diagnostics 20",
                    );
                };
                max = n;
            }
            a if a.starts_with('-') => {
                return usage(
                    &format!("unknown checker option {a}"),
                    json,
                    "potato check FILE [--dialect py|ptl|auto] [--types] [--json]",
                )
            }
            p => paths.push(p),
        }
        i += 1;
    }
    if paths.is_empty() {
        return usage(
            "check needs at least one file",
            json,
            "potato check FILE [--types] [--json]",
        );
    }
    let mut diags = Vec::new();
    let mut sources = SourceMap::new();
    let mut hirs = Vec::new();
    for p in &paths {
        match std::fs::read_to_string(p) {
            Ok(src) => {
                let d = dialect.unwrap_or_else(|| crate::py_dialect::Dialect::for_path(p));
                if d == crate::py_dialect::Dialect::Python {
                    // Python diagnostics carry Python lines and columns; `--types` is Yukon-only.
                    diags.extend(crate::py_dialect::check_source_with_dialect(&src, p, d));
                } else {
                    let checked = check_typed_program(&src, p);
                    diags.extend(checked.diags);
                    hirs.push((*p, checked.hir));
                }
                sources.add(*p, src);
            }
            Err(e) => {
                diags.push(Diag::new("R218", e.to_string()).at(crate::error::Span::point(*p, 1, 1)))
            }
        }
    }
    let check = Check::with_max(paths.len(), diags, max);
    if json {
        let mut out = check.to_json(format, &sources);
        if types {
            let items = hirs
                .iter()
                .flat_map(|(p, h)| {
                    let s = h.types_json(p);
                    let items = s
                        .strip_prefix("{\"schema\":\"ptl.types/2\",\"items\":[")
                        .unwrap()
                        .strip_suffix("]}")
                        .unwrap();
                    if items.is_empty() {
                        Vec::new()
                    } else {
                        vec![items.to_string()]
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
            out.pop();
            out.push_str(&format!(
                ",\"types\":{{\"schema\":\"ptl.types/2\",\"items\":[{items}]}}}}"
            ));
        }
        println!("{out}");
    } else {
        if pretty {
            print!("{}", check.to_pretty(&sources, false));
        } else {
            print!("{}", check.to_text());
        }
        if types {
            for (p, h) in hirs {
                for (b, t) in h.resolution.bindings.iter().zip(h.bindings) {
                    println!(
                        "{} {}{}: {}",
                        b.pos.span(p).render(),
                        b.symbol
                            .as_ref()
                            .map(|s| format!("{s} "))
                            .unwrap_or_default(),
                        b.name,
                        t
                    );
                }
            }
        }
    }
    check.exit_code()
}
fn scope(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let targets = args
        .iter()
        .filter(|a| a.as_str() != "--json" && a.as_str() != "--no-color")
        .collect::<Vec<_>>();
    if targets.len() != 1 {
        return usage(
            "type-at needs FILE:LINE:COLUMN",
            json,
            "potato type-at main.ptl:5:12 --json",
        );
    }
    let target = targets[0];
    let parsed = (|| {
        let (head, col) = target.rsplit_once(':')?;
        let (file, line) = head.rsplit_once(':')?;
        Some((file, line.parse::<u32>().ok()?, col.parse::<u32>().ok()?))
    })();
    let Some((file, line, col)) = parsed.filter(|(_, l, c)| *l > 0 && *c > 0) else {
        return usage(
            "type-at needs positive line and column numbers",
            json,
            "potato type-at main.ptl:5:12 --json",
        );
    };
    let src = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => return usage(&e.to_string(), json, "use an existing .ptl file"),
    };
    if src
        .lines()
        .nth((line - 1) as usize)
        .is_none_or(|s| col > s.chars().count() as u32 + 1)
    {
        return usage(
            "type-at point is outside the source",
            json,
            "use a point inside the file",
        );
    }
    let checked = check_typed_program(&src, file);
    let view = type_at(&checked.hir, file, line, col);
    if json {
        println!("{}", view.to_json());
    } else {
        println!("{} expected {}", view.at, view.expected);
        for n in view.names {
            println!("{} {}: {}", n.kind, n.name, n.ty);
        }
    }
    0
}
