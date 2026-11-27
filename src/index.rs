//! The on-disk index: discovery, incremental refresh, load and save.

use crate::extract;
use crate::model::*;
use crate::resolve;
use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, UNIX_EPOCH};

pub const DIR: &str = ".graphinho";
const FILE: &str = "index.bin";
const MAGIC: &[u8; 8] = b"GRPHNH\x00\x01";
const MAX_FILE: u64 = 2_000_000;
const SKIP_DIRS: [&str; 14] = [
    "node_modules",
    ".git",
    "__pycache__",
    ".venv",
    "venv",
    ".tox",
    ".mypy_cache",
    ".graphinho",
    "bower_components",
    ".next",
    ".nuxt",
    ".gradle",
    ".idea",
    ".vscode",
];

pub struct Index {
    pub root: PathBuf,
    pub files: Vec<FileRec>,
    /// Sorted by `(from, line)`.
    pub edges: Vec<Edge>,
    /// Symbol ids sorted by `(name, id)`.
    pub by_name: Vec<u32>,
    pub unresolved: u64,
    /// First global symbol id of each file, plus a final sentinel.
    pub base: Vec<u32>,
    pub file_of: Vec<u32>,
    out_start: Vec<u32>,
    in_start: Vec<u32>,
    in_edges: Vec<u32>,
}

#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub files: usize,
    pub parsed: usize,
    pub removed: usize,
    pub changed: bool,
    pub loaded: bool,
    pub ms_load: u128,
    pub ms_walk: u128,
    pub ms_parse: u128,
    pub ms_resolve: u128,
    pub ms_save: u128,
}

#[derive(Serialize)]
struct SnapshotRef<'a> {
    version: u32,
    files: &'a [FileRec],
    edges: &'a [Edge],
    by_name: &'a [u32],
    unresolved: u64,
}

struct Found {
    path: String,
    lang: Lang,
    size: u64,
    mtime: i64,
}

/// Walks up from `start` to the directory that owns the index or the repo.
pub fn find_root(start: &Path) -> PathBuf {
    let start = start.canonicalize().unwrap_or_else(|_| start.to_path_buf());
    let mut cur = Some(start.as_path());
    while let Some(d) = cur {
        if d.join(DIR).is_dir() {
            return strip_unc(d);
        }
        cur = d.parent();
    }
    let mut cur = Some(start.as_path());
    while let Some(d) = cur {
        if d.join(".git").exists() {
            return strip_unc(d);
        }
        cur = d.parent();
    }
    strip_unc(&start)
}

/// A root the user named: used as given, never widened to an enclosing repo.
pub fn explicit_root(p: &Path) -> Result<PathBuf> {
    let c = p
        .canonicalize()
        .with_context(|| format!("root {} does not exist", p.display()))?;
    Ok(strip_unc(&c))
}

fn strip_unc(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

fn walk(root: &Path) -> Vec<Found> {
    let found = Mutex::new(Vec::new());
    let mut wb = ignore::WalkBuilder::new(root);
    wb.require_git(false)
        .add_custom_ignore_filename(".graphinhoignore")
        .filter_entry(|e| {
            e.file_name()
                .to_str()
                .is_none_or(|n| !SKIP_DIRS.contains(&n))
        });
    wb.build_parallel().run(|| {
        let mut local = Local {
            buf: Vec::new(),
            sink: &found,
        };
        Box::new(move |entry| {
            let Ok(entry) = entry else {
                return ignore::WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                return ignore::WalkState::Continue;
            }
            let p = entry.path();
            let Some(lang) = p
                .extension()
                .and_then(|e| e.to_str())
                .and_then(|e| Lang::from_ext(&e.to_ascii_lowercase()))
            else {
                return ignore::WalkState::Continue;
            };
            let Ok(meta) = entry.metadata() else {
                return ignore::WalkState::Continue;
            };
            if meta.len() > MAX_FILE {
                return ignore::WalkState::Continue;
            }
            let Ok(rel) = p.strip_prefix(root) else {
                return ignore::WalkState::Continue;
            };
            let path = rel.to_string_lossy().replace('\\', "/");
            if path.ends_with(".min.js") || path.ends_with(".bundle.js") {
                return ignore::WalkState::Continue;
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i64)
                .unwrap_or(0);
            local.buf.push(Found {
                path,
                lang,
                size: meta.len(),
                mtime,
            });
            if local.buf.len() >= 512 {
                local.flush();
            }
            ignore::WalkState::Continue
        })
    });
    found.into_inner().unwrap()
}

/// Per-thread batch of walk results, flushed when the walker thread ends.
struct Local<'a> {
    buf: Vec<Found>,
    sink: &'a Mutex<Vec<Found>>,
}

impl Local<'_> {
    fn flush(&mut self) {
        self.sink.lock().unwrap().append(&mut self.buf);
    }
}

impl Drop for Local<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

fn parse_one(root: &Path, f: &Found) -> FileRec {
    let abs = root.join(&f.path);
    let bytes = std::fs::read(&abs).unwrap_or_default();
    let src = String::from_utf8_lossy(&bytes);
    // Minified or generated blobs: keep the file node, skip the contents.
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count() + 1;
    let blob = bytes.len() > 30_000 && bytes.len() / newlines > 1500;
    let (facts, lines) = if blob {
        extract::extract(&f.path, f.lang, "")
    } else {
        extract::extract(&f.path, f.lang, &src)
    };
    FileRec {
        path: s(&f.path),
        lang: f.lang,
        size: f.size,
        mtime: f.mtime,
        lines: if blob { newlines as u32 } else { lines },
        is_test: crate::lang::is_test_path(&f.path),
        facts,
    }
}

static INDEX_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Stores the index outside the repository (read-only checkouts, experiments).
pub fn set_index_dir(dir: PathBuf) {
    let _ = INDEX_DIR.set(dir);
}

/// Where the index of `root` lives.
pub fn index_dir(root: &Path) -> PathBuf {
    match INDEX_DIR.get() {
        Some(d) => d.clone(),
        None => root.join(DIR),
    }
}

fn load(root: &Path) -> Option<Snapshot> {
    let bytes = std::fs::read(index_dir(root).join(FILE)).ok()?;
    if bytes.len() < 16 || &bytes[..8] != MAGIC {
        return None;
    }
    let tool = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    if tool != tool_tag() {
        return None;
    }
    // The buffer is leaked on purpose: every string in the index borrows from it.
    let leaked: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    let snap: Snapshot = postcard::from_bytes(&leaked[16..]).ok()?;
    (snap.version == SNAPSHOT_VERSION).then_some(snap)
}

/// Changes whenever the binary does, forcing a clean rebuild.
fn tool_tag() -> u64 {
    static TAG: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *TAG.get_or_init(|| {
        let mut h = rustc_hash::FxHasher::default();
        std::hash::Hash::hash(env!("CARGO_PKG_VERSION"), &mut h);
        std::hash::Hash::hash(&SNAPSHOT_VERSION, &mut h);
        // A rebuilt binary may extract or resolve differently: never trust its predecessor's cache.
        if let Some(meta) = std::env::current_exe().ok().and_then(|p| p.metadata().ok()) {
            std::hash::Hash::hash(&meta.len(), &mut h);
            if let Ok(d) = meta
                .modified()
                .map(|t| t.duration_since(UNIX_EPOCH).unwrap_or_default())
            {
                std::hash::Hash::hash(&d.as_nanos(), &mut h);
            }
        }
        std::hash::Hasher::finish(&h)
    })
}

impl Index {
    /// Loads the index for `root` and brings it up to date with the files on disk.
    pub fn open(root: &Path, frozen: bool) -> Result<(Index, Stats)> {
        let mut st = Stats::default();
        let t = Instant::now();
        let old = load(root);
        st.ms_load = t.elapsed().as_millis();
        st.loaded = old.is_some();
        if frozen {
            if let Some(snap) = old {
                st.files = snap.files.len();
                return Ok((Index::assemble(root, snap), st));
            }
        }
        let idx = Index::update(root, old.unwrap_or_default(), &mut st)?;
        Ok((idx, st))
    }

    /// Re-checks the files on disk and returns an up-to-date index, reusing
    /// everything already in memory. For long-lived processes.
    pub fn refresh(self) -> Result<(Index, Stats)> {
        let mut st = Stats {
            loaded: true,
            ..Stats::default()
        };
        let root = self.root.clone();
        let snap = Snapshot {
            version: SNAPSHOT_VERSION,
            files: self.files,
            edges: self.edges,
            by_name: self.by_name,
            unresolved: self.unresolved,
        };
        let idx = Index::update(&root, snap, &mut st)?;
        Ok((idx, st))
    }

    fn update(root: &Path, old: Snapshot, st: &mut Stats) -> Result<Index> {
        let t = Instant::now();
        let mut found = walk(root);
        found.par_sort_unstable_by(|a, b| a.path.cmp(&b.path));
        found.dedup_by(|a, b| a.path == b.path);
        st.ms_walk = t.elapsed().as_millis();
        st.files = found.len();

        let t = Instant::now();
        // Both lists are sorted by path: merge them, reusing unchanged files.
        let mut old_iter = old.files.into_iter().peekable();
        let mut slots: Vec<Option<FileRec>> = Vec::with_capacity(found.len());
        let mut todo: Vec<usize> = Vec::new();
        let mut removed = 0;
        for (i, f) in found.iter().enumerate() {
            while old_iter
                .peek()
                .is_some_and(|o| o.path.as_ref() < f.path.as_str())
            {
                old_iter.next();
                removed += 1;
            }
            match old_iter.peek() {
                Some(o) if o.path == f.path && o.size == f.size && o.mtime == f.mtime => {
                    slots.push(old_iter.next());
                }
                Some(o) if o.path == f.path => {
                    // Same file, new content.
                    old_iter.next();
                    slots.push(None);
                    todo.push(i);
                }
                _ => {
                    slots.push(None);
                    todo.push(i);
                }
            }
        }
        st.removed = removed + old_iter.count();
        st.parsed = todo.len();

        let parsed: Vec<(usize, FileRec)> = todo
            .par_iter()
            .map(|&i| (i, parse_one(root, &found[i])))
            .collect();
        for (i, rec) in parsed {
            slots[i] = Some(rec);
        }
        let mut files: Vec<FileRec> = slots.into_iter().flatten().collect();
        st.ms_parse = t.elapsed().as_millis();

        st.changed = st.parsed > 0 || st.removed > 0 || !st.loaded;
        if !st.changed {
            let snap = Snapshot {
                version: SNAPSHOT_VERSION,
                files,
                edges: old.edges,
                by_name: old.by_name,
                unresolved: old.unresolved,
            };
            return Ok(Index::assemble(root, snap));
        }

        let t = Instant::now();
        let res = resolve::resolve(&mut files);
        st.ms_resolve = t.elapsed().as_millis();
        let snap = Snapshot {
            version: SNAPSHOT_VERSION,
            files,
            edges: res.edges,
            by_name: res.by_name,
            unresolved: res.unresolved,
        };
        let idx = Index::assemble(root, snap);
        let t = Instant::now();
        idx.save().context("writing the index")?;
        st.ms_save = t.elapsed().as_millis();
        Ok(idx)
    }

    fn save(&self) -> Result<()> {
        let dir = index_dir(&self.root);
        std::fs::create_dir_all(&dir)?;
        let ignore = dir.join(".gitignore");
        if !ignore.exists() {
            std::fs::write(&ignore, "*\n")?;
        }
        let snap = SnapshotRef {
            version: SNAPSHOT_VERSION,
            files: &self.files,
            edges: &self.edges,
            by_name: &self.by_name,
            unresolved: self.unresolved,
        };
        let mut buf = Vec::with_capacity(1 << 20);
        buf.extend_from_slice(MAGIC);
        buf.extend_from_slice(&tool_tag().to_le_bytes());
        let buf = postcard::to_extend(&snap, buf)?;
        let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, &buf)?;
        if std::fs::rename(&tmp, dir.join(FILE)).is_err() {
            // Windows refuses to replace a file another process has open.
            let _ = std::fs::remove_file(dir.join(FILE));
            std::fs::rename(&tmp, dir.join(FILE))?;
        }
        Ok(())
    }

    fn assemble(root: &Path, snap: Snapshot) -> Index {
        let mut base = Vec::with_capacity(snap.files.len() + 1);
        let mut total = 0u32;
        for f in &snap.files {
            base.push(total);
            total += f.facts.symbols.len() as u32;
        }
        base.push(total);
        let mut file_of = vec![0u32; total as usize];
        for (fi, f) in snap.files.iter().enumerate() {
            let b = base[fi] as usize;
            file_of[b..b + f.facts.symbols.len()].fill(fi as u32);
        }
        let n = total as usize;
        let mut out_start = vec![0u32; n + 2];
        let mut in_start = vec![0u32; n + 2];
        for e in &snap.edges {
            if (e.from as usize) < n && (e.to as usize) < n {
                out_start[e.from as usize + 1] += 1;
                in_start[e.to as usize + 1] += 1;
            }
        }
        for i in 0..=n {
            out_start[i + 1] += out_start[i];
            in_start[i + 1] += in_start[i];
        }
        let mut cursor = in_start.clone();
        let mut in_edges = vec![0u32; snap.edges.len()];
        for (i, e) in snap.edges.iter().enumerate() {
            if (e.from as usize) < n && (e.to as usize) < n {
                let c = &mut cursor[e.to as usize];
                in_edges[*c as usize] = i as u32;
                *c += 1;
            }
        }
        Index {
            root: root.to_path_buf(),
            files: snap.files,
            edges: snap.edges,
            by_name: snap.by_name,
            unresolved: snap.unresolved,
            base,
            file_of,
            out_start,
            in_start,
            in_edges,
        }
    }

    pub fn sym_count(&self) -> usize {
        self.file_of.len()
    }

    pub fn sym(&self, id: u32) -> &SymDef {
        let f = self.file_of[id as usize] as usize;
        &self.files[f].facts.symbols[(id - self.base[f]) as usize]
    }

    pub fn file(&self, id: u32) -> &FileRec {
        &self.files[self.file_of[id as usize] as usize]
    }

    /// Global id of the file-level symbol of file `f`.
    pub fn file_sym(&self, f: u32) -> u32 {
        self.base[f as usize]
    }

    pub fn parent(&self, id: u32) -> Option<u32> {
        let f = self.file_of[id as usize] as usize;
        let p = self.sym(id).parent;
        (p != NONE).then(|| self.base[f] + p)
    }

    pub fn out(&self, id: u32) -> &[Edge] {
        let (a, b) = (
            self.out_start[id as usize] as usize,
            self.out_start[id as usize + 1] as usize,
        );
        &self.edges[a..b]
    }

    pub fn inc(&self, id: u32) -> impl Iterator<Item = &Edge> + '_ {
        let (a, b) = (
            self.in_start[id as usize] as usize,
            self.in_start[id as usize + 1] as usize,
        );
        self.in_edges[a..b].iter().map(|&i| &self.edges[i as usize])
    }

    pub fn in_degree(&self, id: u32) -> usize {
        (self.in_start[id as usize + 1] - self.in_start[id as usize]) as usize
    }

    /// Symbols whose name is exactly `name`.
    pub fn named(&self, name: &str) -> &[u32] {
        let lo = self
            .by_name
            .partition_point(|&i| self.sym(i).name.as_ref() < name);
        let hi = lo + self.by_name[lo..].partition_point(|&i| self.sym(i).name.as_ref() == name);
        &self.by_name[lo..hi]
    }

    /// Direct children of a symbol, in source order.
    pub fn children(&self, id: u32) -> Vec<u32> {
        let f = self.file_of[id as usize] as usize;
        let local = id - self.base[f];
        self.files[f]
            .facts
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, x)| x.parent == local)
            .map(|(i, _)| self.base[f] + i as u32)
            .collect()
    }

    /// Name of the type or module a symbol belongs to, or `""`.
    pub fn container(&self, id: u32) -> &str {
        let sy = self.sym(id);
        match self.parent(id) {
            Some(p) => self.sym(p).name.as_ref(),
            None => sy.scope.rsplit("::").next().unwrap_or(""),
        }
    }

    /// `Container::name`, without the file.
    pub fn qualified(&self, id: u32) -> String {
        let mut parts = vec![self.sym(id).name.to_string()];
        let scope = &self.sym(id).scope;
        if !scope.is_empty() {
            parts.push(scope.to_string());
        }
        let mut cur = self.parent(id);
        let mut guard = 0;
        while let Some(p) = cur {
            let ps = self.sym(p);
            if ps.kind != SymKind::File {
                parts.push(ps.name.to_string());
            }
            cur = self.parent(p);
            guard += 1;
            if guard > 16 {
                break;
            }
        }
        parts.reverse();
        parts.join("::")
    }
}
