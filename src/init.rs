//! `graphinho init`: teaches the agents working in a repository to use the graph.
//! Everything written is idempotent and limited to a marked block.

use anyhow::{Context, Result};
use std::path::Path;

const START: &str = "<!-- graphinho:start -->";
const END: &str = "<!-- graphinho:end -->";

/// The instructions an agent needs. Kept short: it is loaded into every session.
pub const GUIDE: &str = r#"## Code navigation: use `graphinho` first

This repository is indexed by `graphinho`, a code graph of every symbol, reference,
call, import and test. Query it **before** grepping or opening files: one call answers
what would otherwise take many reads. The index refreshes itself on every call, so it
always matches the files on disk. Never rebuild it by hand.

| You want to | Run |
|---|---|
| get oriented in the repo | `graphinho overview` |
| find where a feature lives (code + tests) | `graphinho context "<words>"` |
| find a symbol | `graphinho search <words> [--kind fn\|class\|...] [--path dir/]` |
| know everything about a symbol | `graphinho show <sel>` (add `--source` for the body) |
| read only its code | `graphinho source <sel>` |
| see every usage with the line of code | `graphinho refs <sel>` |
| walk the call tree up / down | `graphinho callers <sel> -d 3` / `graphinho callees <sel> -d 3` |
| outline a file | `graphinho file <path>` |
| see file dependencies | `graphinho deps <path>` / `graphinho deps <path> --reverse` |
| check the blast radius before editing | `graphinho impact <sel>` |
| find the tests that cover something | `graphinho tests <sel>` |
| see what your diff affects and which tests to run | `graphinho changed [base]` |
| see how A reaches B | `graphinho path <A> <B>` |

**Selectors** (`<sel>`): `name`, `Type::name` or `Type.name`, `path/file.ext`,
`path:line`, `path:name`. When a name is ambiguous the output lists the candidates as
`path:line`; run again with one of them.

**Reading the output**: locations are `path:line`; `<-N` is the number of references;
`xN` a repeated link; `dN` the distance in hops; `[test]` marks test code; a trailing
`?` marks a link made by name only (plausible, not verified).

**Workflow**
1. `overview` once per session in an unfamiliar repo.
2. `context "<feature words>"` or `search` to find the entry points.
3. `show <sel>` for the symbols that matter; add `--source` only when the body is needed.
4. Before editing: `impact <sel>` and `tests <sel>`.
5. After editing: `changed` to list what the diff touches and the tests to run.

**Limits**: links through reflection, dynamic dispatch on untyped values, macros and
generated code can be missing. For string literals, config keys or comments use a
text search instead. `-n <rows>` raises the row limit of any command.
"#;

const SKILL_HEAD: &str = r#"---
name: graphinho
description: Query the code graph of this repository (symbols, references, callers, callees, imports, impact, tests) instead of grepping and reading files. Use when exploring unfamiliar code, locating where a feature is implemented, finding usages or callers of a symbol, checking what a change affects, or finding which tests cover some code.
---

"#;

/// Replaces the marked block in `text`, or appends it.
fn upsert(text: &str, block: &str) -> String {
    let wrapped = format!("{START}\n{block}{END}\n");
    match (text.find(START), text.find(END)) {
        (Some(a), Some(b)) if b > a => {
            let tail = text[b + END.len()..].trim_start_matches(['\r', '\n']);
            format!(
                "{}{}{}",
                &text[..a],
                wrapped,
                if tail.is_empty() {
                    String::new()
                } else {
                    format!("\n{tail}")
                }
            )
        }
        _ if text.trim().is_empty() => wrapped,
        _ => format!("{}\n\n{}", text.trim_end(), wrapped),
    }
}

fn write_if_changed(path: &Path, content: &str, log: &mut String) -> Result<()> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    if old == content {
        log.push_str(&format!("  unchanged {}\n", path.display()));
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))?;
    log.push_str(&format!(
        "  {} {}\n",
        if old.is_empty() { "created" } else { "updated" },
        path.display()
    ));
    Ok(())
}

pub fn init(root: &Path, mcp: bool, skill: bool) -> Result<String> {
    let mut log = String::new();

    let agents = root.join("AGENTS.md");
    let old = std::fs::read_to_string(&agents).unwrap_or_default();
    write_if_changed(&agents, &upsert(&old, GUIDE), &mut log)?;

    if skill {
        let path = root
            .join(".claude")
            .join("skills")
            .join("graphinho")
            .join("SKILL.md");
        write_if_changed(&path, &format!("{SKILL_HEAD}{GUIDE}"), &mut log)?;
    }

    if mcp {
        let path = root.join(".mcp.json");
        let mut doc: serde_json::Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        if !doc.is_object() {
            doc = serde_json::json!({});
        }
        let servers = doc
            .as_object_mut()
            .unwrap()
            .entry("mcpServers")
            .or_insert_with(|| serde_json::json!({}));
        if let Some(map) = servers.as_object_mut() {
            map.insert(
                "graphinho".to_string(),
                serde_json::json!({ "command": "graphinho", "args": ["mcp"] }),
            );
        }
        let text = serde_json::to_string_pretty(&doc)? + "\n";
        write_if_changed(&path, &text, &mut log)?;
    }
    Ok(log)
}
