//! An index held in memory by a long-lived process (MCP server, UI server).
//! It re-checks the files on disk at most once per interval, so every answer
//! reflects the current working tree without the caller asking for a rebuild.

use crate::index::Index;
use crate::model::SymKind;
use crate::query::{self, Opts};
use anyhow::{Result, anyhow, bail};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct Live {
    root: PathBuf,
    idx: Option<Index>,
    checked: Instant,
    interval: Duration,
    /// Bumped every time the index content changes; lets clients poll cheaply.
    pub generation: u64,
}

impl Live {
    pub fn new(root: PathBuf) -> Result<Live> {
        let (idx, _) = Index::open(&root, false)?;
        Ok(Live {
            root,
            idx: Some(idx),
            checked: Instant::now(),
            interval: Duration::from_millis(1500),
            generation: 1,
        })
    }

    /// The index, refreshed first if the last check is older than the interval.
    pub fn get(&mut self) -> &Index {
        if self.checked.elapsed() >= self.interval {
            if let Some(old) = self.idx.take() {
                match old.refresh() {
                    Ok((idx, st)) => {
                        if st.changed {
                            self.generation += 1;
                        }
                        self.idx = Some(idx);
                    }
                    Err(_) => {
                        // Refresh consumed the old index; fall back to disk.
                        self.idx = Index::open(&self.root, false).ok().map(|x| x.0);
                    }
                }
            }
            if self.idx.is_none() {
                self.idx = Index::open(&self.root, false).ok().map(|x| x.0);
            }
            self.checked = Instant::now();
        }
        self.idx.as_ref().expect("index available")
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
}

fn need<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    arg_str(args, key).ok_or_else(|| anyhow!("missing required argument '{key}'"))
}

/// Runs one query by name with JSON arguments. Shared by the MCP server and the UI.
pub fn run(idx: &Index, name: &str, args: &Value) -> Result<String> {
    let mut o = Opts::default();
    if let Some(n) = args.get("limit").and_then(|v| v.as_u64()) {
        o.limit = n as usize;
    }
    let depth = args
        .get("depth")
        .and_then(|v| v.as_u64())
        .map(|d| d as usize);
    if let Some(d) = depth {
        o.depth = d;
    }
    if let Some(k) = arg_str(args, "kind") {
        o.kind = Some(SymKind::parse(k).ok_or_else(|| anyhow!("unknown kind '{k}'"))?);
    }
    o.path = arg_str(args, "path_filter").map(|s| s.to_string());
    o.source = args
        .get("source")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if args
        .get("no_tests")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        o.include_tests = false;
    }
    Ok(match name {
        "overview" => query::overview(idx, &o),
        "search" => query::search(idx, need(args, "query")?, &o),
        "show" => query::show(idx, need(args, "selector")?, &o),
        "source" => query::source(idx, need(args, "selector")?, &o),
        "refs" => query::refs(idx, need(args, "selector")?, &o),
        "callers" => query::calls(idx, need(args, "selector")?, true, &o),
        "callees" => query::calls(idx, need(args, "selector")?, false, &o),
        "file" => query::file(idx, need(args, "path")?, &o),
        "deps" => {
            let reverse = args
                .get("reverse")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            query::deps(idx, need(args, "path")?, reverse, &o)
        }
        "impact" => {
            o.depth = depth.unwrap_or(3);
            query::impact(idx, need(args, "selector")?, &o)
        }
        "tests" => {
            o.depth = depth.unwrap_or(4);
            query::tests(idx, need(args, "selector")?, &o)
        }
        "context" => query::context(idx, need(args, "query")?, &o),
        "path" => query::path(idx, need(args, "from")?, need(args, "to")?),
        "changed" => query::changed(idx, arg_str(args, "base").unwrap_or("HEAD"), &o),
        "stats" => query::stats(idx),
        other => bail!("unknown query '{other}'"),
    })
}
