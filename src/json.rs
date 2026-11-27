//! Structured (`--json`) form of the queries, for programs rather than agents.
//! Same data as the text output; every symbol is the object built by `sym`.

use crate::index::Index;
use crate::model::*;
use crate::query::{self, Opts};
use anyhow::{Result, anyhow, bail};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Value, json};

fn sym(idx: &Index, id: u32) -> Value {
    let sy = idx.sym(id);
    let mut v = json!({
        "name": sy.name,
        "qualified": idx.qualified(id),
        "kind": sy.kind.name(),
        "path": idx.file(id).path,
        "line": sy.line,
        "end_line": sy.end_line,
    });
    if !sy.sig.is_empty() {
        v["signature"] = json!(sy.sig);
    }
    if !sy.ty.is_empty() {
        v["type"] = json!(sy.ty);
    }
    if sy.flags & flags::PUBLIC != 0 {
        v["public"] = json!(true);
    }
    if sy.flags & flags::TEST != 0 {
        v["test"] = json!(true);
    }
    if sy.flags & flags::DECL != 0 {
        v["declaration"] = json!(true);
    }
    v
}

fn pick(idx: &Index, sel: &str) -> Result<Vec<u32>> {
    let m = query::select(idx, sel);
    if m.is_empty() {
        bail!("no symbol matches '{sel}'");
    }
    Ok(m)
}

/// Collapses edges onto their other end: one entry per symbol with a count.
fn links(idx: &Index, items: Vec<(u32, u32, u8)>, limit: usize) -> Value {
    let mut by: FxHashMap<u32, (u32, u8, usize)> = FxHashMap::default();
    for (id, line, conf) in items {
        let e = by.entry(id).or_insert((line, conf, 0));
        e.0 = e.0.min(line);
        e.1 = e.1.max(conf);
        e.2 += 1;
    }
    let mut v: Vec<(u32, (u32, u8, usize))> = by.into_iter().collect();
    v.sort_by_key(|&(id, (_, conf, n))| (std::cmp::Reverse(conf), std::cmp::Reverse(n), id));
    Value::Array(
        v.into_iter()
            .take(limit)
            .map(|(id, (line, conf, n))| {
                let mut s = sym(idx, id);
                s["at_line"] = json!(line);
                s["count"] = json!(n);
                s["confident"] = json!(conf >= 2);
                s
            })
            .collect(),
    )
}

fn show(idx: &Index, sel: &str, o: &Opts) -> Result<Value> {
    let m = pick(idx, sel)?;
    let id = m[0];
    let sy = idx.sym(id);
    let lim = o.limit.max(50);
    let mut ids = vec![id];
    if sy.kind.is_type() {
        for e in idx.inc(id) {
            let src = idx.sym(e.from);
            if e.kind == RefKind::Type && src.kind == SymKind::Impl && src.name == sy.name {
                ids.push(e.from);
            }
        }
    }
    let (mut bases, mut calls, mut types, mut reads) = (vec![], vec![], vec![], vec![]);
    for &x in &ids {
        for e in idx.out(x) {
            if e.to == id {
                continue;
            }
            let item = (e.to, e.line, e.conf);
            match e.kind {
                RefKind::Extends | RefKind::Implements => bases.push(item),
                k if query::is_call(k) => calls.push(item),
                RefKind::Type => types.push(item),
                RefKind::Use => reads.push(item),
                _ => {}
            }
        }
    }
    let (mut subs, mut callers, mut users, mut tests) = (vec![], vec![], vec![], vec![]);
    for t in query::targets_of(idx, id) {
        for e in idx.inc(t) {
            if ids.contains(&e.from) {
                continue;
            }
            let item = (e.from, e.line, e.conf);
            if query::is_test(idx, e.from) && !query::is_test(idx, id) {
                tests.push(item);
                continue;
            }
            match e.kind {
                RefKind::Extends | RefKind::Implements => subs.push(item),
                k if query::is_call(k) => callers.push(item),
                _ => users.push(item),
            }
        }
    }
    let mut out = sym(idx, id);
    out["doc"] = json!(sy.doc);
    out["members"] = Value::Array(
        query::members(idx, id)
            .into_iter()
            .map(|x| sym(idx, x))
            .collect(),
    );
    out["overrides"] = Value::Array(
        query::overridden(idx, id)
            .into_iter()
            .map(|x| sym(idx, x))
            .collect(),
    );
    out["overridden_by"] = Value::Array(
        query::overriders(idx, id)
            .into_iter()
            .map(|x| sym(idx, x))
            .collect(),
    );
    out["extends"] = links(idx, bases, lim);
    out["calls"] = links(idx, calls, lim);
    out["uses_types"] = links(idx, types, lim);
    out["reads"] = links(idx, reads, lim);
    out["extended_by"] = links(idx, subs, lim);
    out["called_by"] = links(idx, callers, lim);
    out["referenced_by"] = links(idx, users, lim);
    out["tests"] = links(idx, tests, lim);
    out["also_named"] = Value::Array(m[1..].iter().take(20).map(|&x| sym(idx, x)).collect());
    Ok(out)
}

fn refs(idx: &Index, sel: &str, o: &Opts) -> Result<Value> {
    let m = pick(idx, sel)?;
    let mut src = query::Sources::default();
    let mut rows: Vec<(u32, u32, u32, RefKind, u8)> = Vec::new();
    for t in query::targets_of(idx, m[0]) {
        for e in idx.inc(t) {
            rows.push((idx.file_of[e.from as usize], e.line, e.from, e.kind, e.conf));
        }
    }
    rows.sort_unstable_by_key(|r| (r.0, r.1, r.3 as u8));
    rows.dedup_by_key(|r| (r.0, r.1, r.3 as u8));
    if !o.include_tests {
        rows.retain(|r| !query::is_test(idx, r.2));
    }
    let total = rows.len();
    let list: Vec<Value> = rows
        .iter()
        .take(o.limit.max(200))
        .map(|r| {
            json!({
                "path": idx.files[r.0 as usize].path,
                "line": r.1,
                "kind": r.3.name(),
                "in": idx.qualified(r.2),
                "confident": r.4 >= 2,
                "text": src.line(idx, r.0, r.1),
            })
        })
        .collect();
    Ok(json!({ "symbol": sym(idx, m[0]), "total": total, "refs": list }))
}

fn tree(
    idx: &Index,
    id: u32,
    up: bool,
    depth: usize,
    seen: &mut FxHashSet<u32>,
    budget: &mut i64,
) -> Value {
    let mut node = sym(idx, id);
    if depth == 0 || *budget <= 0 {
        return node;
    }
    let mut next: Vec<(u32, u8)> = Vec::new();
    if up {
        for t in query::targets_of(idx, id) {
            for e in idx.inc(t) {
                if query::is_call(e.kind) {
                    next.push((e.from, e.conf));
                }
            }
        }
    } else {
        for e in idx.out(id) {
            if query::is_call(e.kind) {
                next.push((e.to, e.conf));
            }
        }
    }
    next.sort_unstable();
    next.dedup_by_key(|x| x.0);
    let mut kids = Vec::new();
    for (n, conf) in next {
        if *budget <= 0 {
            break;
        }
        *budget -= 1;
        let mut child = if seen.insert(n) {
            tree(idx, n, up, depth - 1, seen, budget)
        } else {
            let mut s = sym(idx, n);
            s["seen"] = json!(true);
            s
        };
        child["confident"] = json!(conf >= 2);
        kids.push(child);
    }
    node[if up { "callers" } else { "callees" }] = Value::Array(kids);
    node
}

fn file(idx: &Index, path: &str) -> Result<Value> {
    let f =
        query::find_file(idx, path).ok_or_else(|| anyhow!("no indexed file matches '{path}'"))?;
    let rec = &idx.files[f as usize];
    let fid = idx.file_sym(f);
    let mut imports: Vec<&str> = idx
        .out(fid)
        .iter()
        .filter(|e| e.kind == RefKind::Import)
        .map(|e| idx.file(e.to).path.as_ref())
        .collect();
    imports.sort_unstable();
    imports.dedup();
    let mut importers: Vec<&str> = idx
        .inc(fid)
        .filter(|e| e.kind == RefKind::Import)
        .map(|e| idx.file(e.from).path.as_ref())
        .collect();
    importers.sort_unstable();
    importers.dedup();
    let mut external: Vec<&str> = rec
        .facts
        .imports
        .iter()
        .filter(|i| !i.internal)
        .map(|i| i.module.as_ref())
        .collect();
    external.sort_unstable();
    external.dedup();
    let b = idx.base[f as usize];
    let symbols: Vec<Value> = (1..rec.facts.symbols.len() as u32)
        .map(|i| {
            let mut s = sym(idx, b + i);
            s["references"] = json!(idx.in_degree(b + i));
            if let Some(p) = idx.parent(b + i) {
                s["parent"] = json!(idx.sym(p).name);
            }
            s
        })
        .collect();
    Ok(json!({
        "path": rec.path,
        "language": rec.lang.name(),
        "lines": rec.lines,
        "test": rec.is_test,
        "doc": rec.facts.symbols[0].doc,
        "imports": imports,
        "external": external,
        "imported_by": importers,
        "symbols": symbols,
    }))
}

fn reach(idx: &Index, sel: &str, depth: usize, tests_only: bool) -> Result<Value> {
    let m = pick(idx, sel)?;
    let roots: Vec<u32> = m.iter().copied().take(4).collect();
    let dep = query::dependents(idx, &roots, depth);
    let with_distance = |id: u32, d: usize| {
        let mut s = sym(idx, id);
        s["distance"] = json!(d);
        s
    };
    let tests: Vec<Value> = dep
        .iter()
        .filter(|(id, _)| query::is_test_case(idx, *id))
        .map(|&(id, d)| with_distance(id, d))
        .collect();
    let mut out = json!({ "symbol": sym(idx, m[0]), "depth": depth, "tests": tests });
    if !tests_only {
        out["dependents"] = Value::Array(
            dep.iter()
                .filter(|(id, _)| !query::is_test(idx, *id))
                .map(|&(id, d)| with_distance(id, d))
                .collect(),
        );
    }
    Ok(out)
}

/// Runs a query and returns its structured form. Queries without one are
/// wrapped as `{ "text": ... }` so callers always receive valid JSON.
pub fn run(idx: &Index, name: &str, arg: &str, arg2: &str, o: &Opts) -> Result<Value> {
    Ok(match name {
        "search" => Value::Array(
            query::search_ids(idx, arg, o)
                .into_iter()
                .map(|id| sym(idx, id))
                .collect(),
        ),
        "show" => show(idx, arg, o)?,
        "refs" => refs(idx, arg, o)?,
        "callers" | "callees" => {
            let m = pick(idx, arg)?;
            let mut seen = FxHashSet::default();
            seen.insert(m[0]);
            let mut budget = o.limit.max(200) as i64;
            tree(
                idx,
                m[0],
                name == "callers",
                o.depth.max(1),
                &mut seen,
                &mut budget,
            )
        }
        "file" => file(idx, arg)?,
        "impact" => reach(idx, arg, o.depth.max(1), false)?,
        "tests" => reach(idx, arg, o.depth.max(3), true)?,
        "source" => {
            let m = pick(idx, arg)?;
            let sy = idx.sym(m[0]);
            let text =
                std::fs::read(idx.root.join(idx.file(m[0]).path.as_ref())).unwrap_or_default();
            let text = String::from_utf8_lossy(&text);
            let body: Vec<&str> = text
                .lines()
                .skip(sy.line as usize - 1)
                .take((sy.end_line - sy.line + 1) as usize)
                .collect();
            let mut out = sym(idx, m[0]);
            out["source"] = json!(body.join("\n"));
            out
        }
        "stats" => {
            let mut kinds: FxHashMap<&str, usize> = FxHashMap::default();
            for id in 0..idx.sym_count() as u32 {
                *kinds.entry(idx.sym(id).kind.name()).or_default() += 1;
            }
            let mut langs: FxHashMap<&str, usize> = FxHashMap::default();
            for f in &idx.files {
                *langs.entry(f.lang.name()).or_default() += 1;
            }
            json!({
                "files": idx.files.len(),
                "symbols": idx.sym_count() - idx.files.len(),
                "edges": idx.edges.len(),
                "unresolved_refs": idx.unresolved,
                "symbols_by_kind": kinds,
                "files_by_language": langs,
            })
        }
        other => {
            let args = json!({
                "query": arg, "selector": arg, "path": arg, "from": arg, "to": arg2,
                "base": arg, "limit": o.limit, "depth": o.depth,
                "reverse": arg2 == "reverse",
            });
            json!({ "command": other, "text": crate::live::run(idx, other, &args)? })
        }
    })
}
