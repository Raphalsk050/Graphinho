//! Local web UI: a small HTTP server with the page embedded in the binary.

use crate::index::Index;
use crate::live::{self, Live};
use crate::model::*;
use crate::query;
use anyhow::{Result, anyhow};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use tiny_http::{Header, Response, Server};

const PAGE: &str = include_str!("../ui/index.html");

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 3 <= b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn params(query: &str) -> FxHashMap<String, String> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (decode(k), decode(v)),
            None => (decode(p), String::new()),
        })
        .collect()
}

/// Files under `focus`, with weighted links. When there are too many, whole
/// directories become single nodes: the largest ones are opened up first, until
/// the node budget is spent.
fn cluster_graph(idx: &Index, focus: &str, max: usize, tests: bool) -> Value {
    let focus = focus.trim_matches('/');
    let prefix = if focus.is_empty() {
        String::new()
    } else {
        format!("{focus}/")
    };
    let inside: Vec<u32> = (0..idx.files.len() as u32)
        .filter(|&f| {
            let file = &idx.files[f as usize];
            file.path.starts_with(&prefix) && (tests || !file.is_test)
        })
        .collect();
    let rel = |f: u32| -> &str { &idx.files[f as usize].path[prefix.len()..] };
    let collapse = inside.len() > max;

    // Directories (relative to the focus) that are shown opened.
    let mut open: FxHashSet<&str> = FxHashSet::default();
    if collapse {
        let mut total: FxHashMap<&str, usize> = FxHashMap::default();
        let mut kids: FxHashMap<&str, FxHashSet<&str>> = FxHashMap::default();
        for &f in &inside {
            let r = rel(f);
            let mut parent = "";
            for (i, _) in r.match_indices('/') {
                let dir = &r[..i];
                *total.entry(dir).or_default() += 1;
                kids.entry(parent).or_default().insert(dir);
                parent = dir;
            }
            kids.entry(parent).or_default().insert(r);
        }
        let budget = max.min(450);
        open.insert("");
        let mut count = kids.get("").map(|k| k.len()).unwrap_or(0);
        let mut heap: std::collections::BinaryHeap<(usize, &str)> = kids
            .get("")
            .into_iter()
            .flatten()
            .filter_map(|d| total.get(d).map(|n| (*n, *d)))
            .collect();
        while let Some((_, dir)) = heap.pop() {
            let children = kids.get(dir).map(|k| k.len()).unwrap_or(0);
            if count + children - 1 > budget {
                continue;
            }
            open.insert(dir);
            count += children - 1;
            for d in kids.get(dir).into_iter().flatten() {
                if let Some(n) = total.get(d) {
                    heap.push((*n, *d));
                }
            }
        }
    }

    let mut node_of = vec![-1i32; idx.files.len()];
    let mut nodes: Vec<Value> = Vec::new();
    let mut dir_node: FxHashMap<&str, usize> = FxHashMap::default();
    let mut agg: Vec<(u64, u32)> = Vec::new();
    for &f in &inside {
        let file = &idx.files[f as usize];
        let r = rel(f);
        let group = match r.find('/') {
            Some(i) => &r[..i],
            None => ".",
        };
        // The node of a file is its outermost directory that is still closed.
        let closed = if collapse {
            r.match_indices('/')
                .map(|(i, _)| &r[..i])
                .find(|d| !open.contains(d))
        } else {
            None
        };
        match closed {
            Some(dir) => {
                let id = *dir_node.entry(dir).or_insert_with(|| {
                    nodes.push(json!({
                        "label": format!("{}/", dir.rsplit('/').next().unwrap_or(dir)),
                        "path": format!("{prefix}{dir}"),
                        "kind": "dir",
                        "group": group,
                    }));
                    agg.push((0, 0));
                    nodes.len() - 1
                });
                agg[id].0 += file.lines as u64;
                agg[id].1 += 1;
                node_of[f as usize] = id as i32;
            }
            None => {
                node_of[f as usize] = nodes.len() as i32;
                nodes.push(json!({
                    "label": file.path.rsplit('/').next().unwrap_or(&file.path),
                    "path": file.path,
                    "kind": "file",
                    "lang": file.lang.name(),
                    "test": file.is_test,
                    "group": group,
                }));
                agg.push((file.lines as u64, 1));
            }
        }
    }
    for (n, (lines, files)) in nodes.iter_mut().zip(&agg) {
        n["size"] = json!(lines);
        n["files"] = json!(files);
    }
    let mut weights: FxHashMap<(u32, u32), u32> = FxHashMap::default();
    for e in &idx.edges {
        let a = node_of[idx.file_of[e.from as usize] as usize];
        let b = node_of[idx.file_of[e.to as usize] as usize];
        if a >= 0 && b >= 0 && a != b {
            *weights.entry((a as u32, b as u32)).or_default() += 1;
        }
    }
    let mut edges: Vec<(u32, u32, u32)> =
        weights.into_iter().map(|((a, b), w)| (a, b, w)).collect();
    edges.sort_unstable_by_key(|e| (std::cmp::Reverse(e.2), e.0, e.1));
    let total = edges.len();
    edges.truncate(30_000);
    json!({
        "mode": "files",
        "focus": focus,
        "nodes": nodes,
        "edges": edges.iter().map(|(a, b, w)| json!([a, b, w])).collect::<Vec<_>>(),
        "collapsed": collapse,
        "files_total": inside.len(),
        "edges_total": total,
    })
}

/// A symbol (or every symbol of a file) with its neighbours up to `depth` hops.
fn ego_graph(idx: &Index, sel: &str, depth: usize, cap: usize) -> Result<Value> {
    let m = query::select(idx, sel);
    let Some(&root) = m.first() else {
        return Err(anyhow!("no symbol matches '{sel}'"));
    };
    let root_sym = idx.sym(root);
    let mut dist: FxHashMap<u32, usize> = FxHashMap::default();
    let mut q = VecDeque::new();
    if root_sym.kind == SymKind::File {
        let f = idx.file_of[root as usize] as usize;
        for id in idx.base[f] + 1..idx.base[f + 1] {
            let k = idx.sym(id).kind;
            let quiet = matches!(k, SymKind::Field | SymKind::Variant | SymKind::Variable)
                && idx.in_degree(id) == 0;
            if !quiet {
                dist.insert(id, 0);
                q.push_back(id);
            }
        }
    } else {
        dist.insert(root, 0);
        q.push_back(root);
        for c in idx.children(root) {
            dist.insert(c, 0);
            q.push_back(c);
        }
    }
    while let Some(id) = q.pop_front() {
        let d = dist[&id];
        if d >= depth || dist.len() >= cap {
            continue;
        }
        let mut next: Vec<u32> = idx
            .out(id)
            .iter()
            .filter(|e| e.kind != RefKind::Import && e.conf >= 2)
            .map(|e| e.to)
            .collect();
        next.extend(
            idx.inc(id)
                .filter(|e| e.kind != RefKind::Import && e.conf >= 2)
                .map(|e| e.from),
        );
        for n in next {
            if dist.len() >= cap {
                break;
            }
            if !dist.contains_key(&n) {
                dist.insert(n, d + 1);
                q.push_back(n);
            }
        }
    }
    let mut ids: Vec<u32> = dist.keys().copied().collect();
    ids.sort_unstable();
    let pos: FxHashMap<u32, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let nodes: Vec<Value> = ids
        .iter()
        .map(|&id| {
            let sy = idx.sym(id);
            let file = idx.file(id);
            json!({
                "label": if sy.kind == SymKind::File { file.path.to_string() } else { sy.name.to_string() },
                "full": idx.qualified(id),
                "kind": sy.kind.name(),
                "path": file.path,
                "line": sy.line,
                "group": file.path,
                "size": (sy.end_line - sy.line + 1),
                "root": dist[&id] == 0,
                "test": sy.flags & flags::TEST != 0,
            })
        })
        .collect();
    let mut seen: FxHashSet<(usize, usize, u8)> = FxHashSet::default();
    let mut edges = Vec::new();
    for &id in &ids {
        for e in idx.out(id) {
            if e.kind == RefKind::Import {
                continue;
            }
            if let Some(&b) = pos.get(&e.to) {
                let a = pos[&id];
                if a != b && seen.insert((a, b, e.kind as u8)) {
                    edges.push(json!([a, b, e.kind.name()]));
                }
            }
        }
        // Containment keeps members next to their type.
        if let Some(p) = idx.parent(id) {
            if let Some(&b) = pos.get(&p) {
                edges.push(json!([pos[&id], b, "member"]));
            }
        }
    }
    Ok(json!({
        "mode": "symbols",
        "focus": query::label(idx, root),
        "sel": sel,
        "nodes": nodes,
        "edges": edges,
        "capped": dist.len() >= cap,
    }))
}

fn handle(live: &mut Live, url: &str, ui_file: Option<&PathBuf>) -> (u16, &'static str, String) {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let p = params(query);
    let get = |k: &str| p.get(k).map(|s| s.as_str()).unwrap_or("");
    let num = |k: &str, d: usize| p.get(k).and_then(|v| v.parse().ok()).unwrap_or(d);
    const JSON: &str = "application/json; charset=utf-8";
    const TEXT: &str = "text/plain; charset=utf-8";
    match path {
        "/" | "/index.html" => {
            // During UI development the page is read from disk on every request.
            let page = ui_file
                .and_then(|f| std::fs::read_to_string(f).ok())
                .unwrap_or_else(|| PAGE.to_string());
            (200, "text/html; charset=utf-8", page)
        }
        "/api/meta" => {
            let idx = live.get();
            let name = idx
                .root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut body = json!({
                "name": name,
                "root": idx.root.to_string_lossy(),
                "files": idx.files.len(),
                "symbols": idx.sym_count() - idx.files.len(),
                "edges": idx.edges.len(),
                "version": env!("CARGO_PKG_VERSION"),
            });
            body["generation"] = json!(live.generation);
            (200, JSON, body.to_string())
        }
        "/api/graph" => {
            let tests = get("tests") != "0";
            let body = cluster_graph(live.get(), get("focus"), num("max", 1500), tests);
            (200, JSON, body.to_string())
        }
        "/api/ego" => match ego_graph(live.get(), get("sel"), num("depth", 1), num("cap", 400)) {
            Ok(v) => (200, JSON, v.to_string()),
            Err(e) => (404, JSON, json!({"error": e.to_string()}).to_string()),
        },
        "/api/search" => {
            let idx = live.get();
            let o = query::Opts {
                limit: num("limit", 25),
                ..query::Opts::default()
            };
            let rows: Vec<Value> = query::search_ids(idx, get("q"), &o)
                .into_iter()
                .map(|id| {
                    let sy = idx.sym(id);
                    json!({
                        "name": idx.qualified(id),
                        "kind": sy.kind.name(),
                        "path": idx.file(id).path,
                        "line": sy.line,
                        "sel": format!("{}:{}", idx.file(id).path, sy.line),
                    })
                })
                .collect();
            (200, JSON, Value::Array(rows).to_string())
        }
        "/api/q" => {
            let mut args = serde_json::Map::new();
            for (k, v) in &p {
                let val = match k.as_str() {
                    "limit" | "depth" => v.parse::<u64>().map(Value::from).unwrap_or(Value::Null),
                    "source" | "reverse" | "no_tests" => Value::Bool(v == "1" || v == "true"),
                    _ => Value::String(v.clone()),
                };
                args.insert(k.clone(), val);
            }
            match live::run(live.get(), get("cmd"), &Value::Object(args)) {
                Ok(t) => (200, TEXT, t),
                Err(e) => (400, TEXT, format!("error: {e:#}")),
            }
        }
        _ => (404, TEXT, "not found".to_string()),
    }
}

pub fn serve(root: PathBuf, port: u16, open: bool, ui_file: Option<PathBuf>) -> Result<()> {
    let mut live = Live::new(root)?;
    let mut bound = None;
    // Take the next free port if the requested one is busy.
    for p in port..port.saturating_add(20) {
        if let Ok(s) = Server::http(("127.0.0.1", p)) {
            bound = Some((s, p));
            break;
        }
    }
    let (server, port) = bound.ok_or_else(|| anyhow!("no free port from {port}"))?;
    let url = format!("http://127.0.0.1:{port}");
    eprintln!("graphinho UI at {url}  (Ctrl+C to stop)");
    if open {
        open_browser(&url);
    }
    for req in server.incoming_requests() {
        let (status, ctype, body) = handle(&mut live, req.url(), ui_file.as_ref());
        let resp = Response::from_string(body)
            .with_status_code(status)
            .with_header(Header::from_bytes("Content-Type", ctype).unwrap())
            .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
        let _ = req.respond(resp);
    }
    Ok(())
}

fn open_browser(url: &str) {
    let _ = if cfg!(target_os = "windows") {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
}
