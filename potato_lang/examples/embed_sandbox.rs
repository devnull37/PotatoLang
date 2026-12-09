//! Embed the PotatoLang sandbox in a Rust host: run agent-written Python 3 against a virtual
//! CSV file, a host tool and NumPy-style tensors, read the receipt, then drive a session that
//! suspends at a tool call the host answers later.
//!
//! cargo run --example embed_sandbox
use potatolang::sandbox::{Sandbox, SessionStep};
use ptl_rt::Value;

// Meter the live heap so the memory budget (R224) holds for everything the program allocates.
#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

const SCORE: &str = r#"import numpy as np

def freshness(days: int) -> float:
    score = 1.0
    for _ in range(days):
        score *= 0.9
    return score

rows = csv.read("data/potatoes.csv")[1:]
weights = np.array([0.7, 0.3])
scores = {}
for row in rows:
    features = np.array([float(row[1]), float(tools.stock(row[0]))])
    scores[row[0]] = round(float(np.sum(weights * features)) * freshness(len(row[0])), 2)
best = max(scores, key=lambda name: scores[name])
{"best": best, "scores": scores}
"#;

fn main() {
    // Deny-by-default, Python 3 syntax: 1M fuel, 32 MiB, 2 s, 64 KiB of output.
    let mut sandbox = Sandbox::strict_python()
        .with_read_only_file("data/potatoes.csv", "name,rating\nrusset,8\nyukon,9\nfingerling,6\n")
        .with_tool("stock", |args, _kw| match args {
            [Value::Str(name)] => Ok(Value::Int(name.as_str().len() as i64)),
            _ => Err("stock(name: str)".into()),
        });
    let receipt = sandbox.eval(SCORE);
    assert!(receipt.ok, "{}", receipt.to_json());
    println!("result      {}", receipt.result_json);
    println!("fuel_used   {}", receipt.fuel_used);
    println!("memory_peak {} bytes", receipt.memory_peak_bytes);
    println!("native      {} calls", receipt.native_calls);
    println!("tool_calls  {}", receipt.tool_calls.len());
    println!("receipt     {} bytes of ptl.receipt/1 JSON", receipt.to_json().len());

    // The same program shape, but `quote` has no handler: the session suspends at each call
    // and the host answers whenever it likes (a queue, an approval step, a remote API).
    let mut session = sandbox
        .start_session("total = 0.0\nfor name in [\"russet\", \"yukon\"]:\n    total += tools.quote(name)\ntotal\n")
        .unwrap_or_else(|r| panic!("{}", r.to_json()));
    let mut step = session.step();
    let receipt = loop {
        match step {
            SessionStep::Suspended { call_id, tool_name, args, .. } => {
                println!("suspended   #{call_id} {tool_name}{args:?}");
                step = session.resume(Value::Float(if args == [Value::str("yukon")] { 2.5 } else { 1.25 }));
            }
            SessionStep::Completed(r) => break r,
        }
    };
    println!("session     {} after {} tool calls", receipt.result_json, receipt.tool_calls.len());

    // Escapes are denied, never silently allowed.
    let denied = sandbox.eval("import subprocess\nsubprocess.run([\"id\"])\n");
    println!("escape      {} {:?}", denied.error.map(|e| e.code).unwrap_or_default(), denied.capabilities_denied);
}
