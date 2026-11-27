//! Model Context Protocol server over stdio (JSON-RPC 2.0, one message per line).
//! Exposes the same queries as the CLI, answered from an in-memory index.

use crate::live::{self, Live};
use anyhow::Result;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;

const INSTRUCTIONS: &str = "Graphinho is a code graph of this repository. Use it instead of \
grepping and reading files to understand code: `context` for a feature, `show` for a symbol, \
`refs`/`callers` for usages, `impact`/`tests` before changing something, `file` for an outline. \
The index refreshes itself; answers always reflect the files on disk. Selectors: name, \
Type::name, path, path:line, path:name. A trailing `?` on a row marks a link made by name only.";

fn tool(name: &str, desc: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": desc,
        "inputSchema": { "type": "object", "properties": props, "required": required }
    })
}

fn tools() -> Value {
    let sel = json!({"type": "string", "description": "Symbol selector: name, Type::name, path, path:line or path:name"});
    let limit = json!({"type": "integer", "description": "Max rows per section"});
    let depth = json!({"type": "integer", "description": "Hops to follow"});
    json!([
        tool(
            "overview",
            "Repository map: languages, directories with their key symbols, entry points, most used symbols. Start here in an unfamiliar repo.",
            json!({"limit": limit}),
            &[]
        ),
        tool(
            "context",
            "Feature lookup. Given words describing a feature or concept, returns the symbols that implement it grouped by file, with signatures, how they call each other, and the tests covering them.",
            json!({"query": {"type": "string"}, "path_filter": {"type": "string", "description": "Only files whose path contains this"}, "limit": limit}),
            &["query"]
        ),
        tool(
            "search",
            "Find symbols by name, words, path or doc text. Ranked.",
            json!({"query": {"type": "string"}, "kind": {"type": "string", "description": "fn, method, class, struct, trait, interface, enum, const, field, type, macro, test, file"}, "path_filter": {"type": "string"}, "no_tests": {"type": "boolean"}, "limit": limit}),
            &["query"]
        ),
        tool(
            "show",
            "Everything about one symbol: signature, doc, members, base types, overrides, what it calls and reads, who calls and references it, tests. Set source=true to append its code.",
            json!({"selector": sel, "source": {"type": "boolean"}, "limit": limit}),
            &["selector"]
        ),
        tool(
            "source",
            "Source code of a symbol with line numbers.",
            json!({"selector": sel, "limit": {"type": "integer", "description": "Max lines"}}),
            &["selector"]
        ),
        tool(
            "refs",
            "Every reference to a symbol with file, line, kind and the line of code.",
            json!({"selector": sel, "no_tests": {"type": "boolean"}, "limit": limit}),
            &["selector"]
        ),
        tool(
            "callers",
            "Tree of who calls a symbol, transitively.",
            json!({"selector": sel, "depth": depth, "limit": limit}),
            &["selector"]
        ),
        tool(
            "callees",
            "Tree of what a symbol calls, transitively.",
            json!({"selector": sel, "depth": depth, "limit": limit}),
            &["selector"]
        ),
        tool(
            "file",
            "Outline of a file: doc, imports, importers, every symbol with signature, line range and reference count.",
            json!({"path": {"type": "string"}, "limit": limit}),
            &["path"]
        ),
        tool(
            "deps",
            "Files a file depends on, or with reverse=true the files that depend on it.",
            json!({"path": {"type": "string"}, "reverse": {"type": "boolean"}}),
            &["path"]
        ),
        tool(
            "impact",
            "What is affected if a symbol or file changes: dependent symbols by file and distance, and the tests to run.",
            json!({"selector": sel, "depth": depth, "limit": limit}),
            &["selector"]
        ),
        tool(
            "tests",
            "Tests that reach a symbol or file through the call graph.",
            json!({"selector": sel, "depth": depth}),
            &["selector"]
        ),
        tool(
            "path",
            "Shortest dependency chain between two symbols.",
            json!({"from": sel, "to": sel}),
            &["from", "to"]
        ),
        tool(
            "changed",
            "Symbols changed in the working tree against a git revision, what they affect and which tests to run.",
            json!({"base": {"type": "string", "description": "Revision to diff against, default HEAD"}}),
            &[]
        ),
    ])
}

pub fn serve(root: PathBuf) -> Result<()> {
    let mut live = Live::new(root)?;
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            let err = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}});
            writeln!(stdout.lock(), "{err}")?;
            continue;
        };
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result: Option<std::result::Result<Value, (i64, String)>> = match method {
            "initialize" => {
                let version = params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or("2024-11-05");
                Some(Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "graphinho", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS
                })))
            }
            "ping" => Some(Ok(json!({}))),
            "tools/list" => Some(Ok(json!({ "tools": tools() }))),
            "tools/call" => {
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let (text, is_error) = match live::run(live.get(), name, &args) {
                    Ok(t) => (t, false),
                    Err(e) => (format!("error: {e:#}"), true),
                };
                Some(Ok(json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": is_error
                })))
            }
            "resources/list" => Some(Ok(json!({ "resources": [] }))),
            "prompts/list" => Some(Ok(json!({ "prompts": [] }))),
            m if m.starts_with("notifications/") => None,
            _ => Some(Err((-32601, format!("method not found: {method}")))),
        };
        // Notifications (no id) never get a response.
        let (Some(id), Some(result)) = (id, result) else {
            continue;
        };
        let reply = match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        };
        let mut out = stdout.lock();
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}
