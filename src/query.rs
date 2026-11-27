//! Read-only queries over the index. Each returns compact text meant to be
//! read by an agent: one fact per line, paths as `file:line`, no decoration.

use crate::index::Index;
use crate::model::*;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;
use std::fmt::Write;

pub struct Opts {
    pub limit: usize,
    pub depth: usize,
    pub kind: Option<SymKind>,
    pub path: Option<String>,
    pub source: bool,
    pub include_tests: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            limit: 30,
            depth: 2,
            kind: None,
            path: None,
            source: false,
            include_tests: true,
        }
    }
}

// ------------------------------------------------------------------ helpers

pub(crate) fn is_test(idx: &Index, id: u32) -> bool {
    idx.sym(id).flags & flags::TEST != 0
}

/// A test entry point: something a test runner would execute.
pub(crate) fn is_test_case(idx: &Index, id: u32) -> bool {
    let sy = idx.sym(id);
    sy.flags & flags::TEST != 0 && (sy.kind.is_callable() || sy.kind == SymKind::Test)
}

pub fn loc(idx: &Index, id: u32) -> String {
    format!("{}:{}", idx.file(id).path, idx.sym(id).line)
}

pub fn label(idx: &Index, id: u32) -> String {
    let sy = idx.sym(id);
    if sy.kind == SymKind::File {
        return format!("file {}", idx.file(id).path);
    }
    format!("{} {}", sy.kind.name(), idx.qualified(id))
}

fn line1(idx: &Index, id: u32) -> String {
    let sy = idx.sym(id);
    if sy.kind == SymKind::File {
        return format!("file {}", idx.file(id).path);
    }
    format!(
        "{} {}  {}:{}-{}",
        sy.kind.name(),
        idx.qualified(id),
        idx.file(id).path,
        sy.line,
        sy.end_line
    )
}

/// One-line declaration: the signature when it says what the symbol is,
/// otherwise the kind in front of it.
fn decl(sy: &SymDef) -> String {
    if sy.sig.is_empty() {
        return format!("{} {}", sy.kind.name(), sy.name);
    }
    let self_describing = sy.kind.is_callable() && sy.kind != SymKind::Test
        || (sy.kind.is_type() && sy.kind != SymKind::TypeAlias)
        || matches!(
            sy.kind,
            SymKind::Module | SymKind::Namespace | SymKind::Macro
        );
    if self_describing || sy.sig.starts_with(sy.kind.name()) {
        sy.sig.to_string()
    } else {
        format!("{} {}", sy.kind.name(), sy.sig)
    }
}

fn kind_rank(k: SymKind) -> u8 {
    use SymKind::*;
    match k {
        Class | Struct | Interface | Trait | Enum | Union => 0,
        Function | Method | Constructor | Macro => 1,
        TypeAlias | Module | Namespace | Constant => 2,
        Test | Property | Variant => 3,
        File => 4,
        Field | Variable => 5,
        Impl => 6,
    }
}

fn rank_key(idx: &Index, id: u32) -> (bool, bool, u8, i64) {
    let sy = idx.sym(id);
    (
        sy.flags & flags::TEST != 0,
        sy.flags & flags::DECL != 0,
        kind_rank(sy.kind),
        -(idx.in_degree(id) as i64),
    )
}

pub fn find_file(idx: &Index, p: &str) -> Option<u32> {
    let p = p.replace('\\', "/");
    let p = p.trim_start_matches("./");
    if let Ok(i) = idx.files.binary_search_by(|f| f.path.as_ref().cmp(p)) {
        return Some(i as u32);
    }
    let suffix = format!("/{p}");
    let mut hits = idx
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.path.ends_with(&suffix));
    match (hits.next(), hits.next()) {
        (Some((i, _)), None) => Some(i as u32),
        _ => None,
    }
}

/// Innermost symbol of file `f` whose span contains `line`.
fn sym_at(idx: &Index, f: u32, line: u32) -> u32 {
    let b = idx.base[f as usize];
    let mut best = b;
    let mut best_span = u32::MAX;
    for (i, sy) in idx.files[f as usize]
        .facts
        .symbols
        .iter()
        .enumerate()
        .skip(1)
    {
        if sy.line <= line && line <= sy.end_line {
            let span = sy.end_line - sy.line;
            if span <= best_span {
                best_span = span;
                best = b + i as u32;
            }
        }
    }
    best
}

/// Resolves a selector: `name`, `Type::name`, `Type.name`, `path`,
/// `path:line`, `path:name`.
pub fn select(idx: &Index, sel: &str) -> Vec<u32> {
    let sel = sel.trim();
    if let Some((lhs, rhs)) = sel.rsplit_once(':') {
        if !lhs.ends_with(':') {
            if let Some(f) = find_file(idx, lhs) {
                if let Ok(line) = rhs.parse::<u32>() {
                    return vec![sym_at(idx, f, line)];
                }
                let b = idx.base[f as usize];
                let mut v: Vec<u32> = idx.files[f as usize]
                    .facts
                    .symbols
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.name == rhs)
                    .map(|(i, _)| b + i as u32)
                    .collect();
                if !v.is_empty() {
                    v.sort_by_key(|&id| rank_key(idx, id));
                    return v;
                }
            }
        }
    }
    if let Some(f) = find_file(idx, sel) {
        return vec![idx.file_sym(f)];
    }
    let mut out: Vec<u32> = Vec::new();
    let split = sel
        .rsplit_once("::")
        .or_else(|| sel.rsplit_once('#'))
        .or_else(|| sel.rsplit_once('.'));
    if let Some((cont, name)) = split {
        let cont_last = cont.rsplit(['.', ':']).next().unwrap_or(cont);
        out.extend(
            idx.named(name)
                .iter()
                .copied()
                .filter(|&id| idx.container(id) == cont_last),
        );
    }
    if out.is_empty() {
        out.extend_from_slice(idx.named(sel));
    }
    if out.is_empty() {
        let lower = sel.to_lowercase();
        for id in 0..idx.sym_count() as u32 {
            if idx.sym(id).name.eq_ignore_ascii_case(&lower) {
                out.push(id);
            }
        }
    }
    out.sort_by_key(|&id| rank_key(idx, id));
    out
}

/// Splits matches into the symbol asked for (with its other declarations) and the rest.
fn primary(idx: &Index, m: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let head = m[0];
    let (hs, hf) = (idx.sym(head), idx.file(head));
    let mut same = Vec::new();
    let mut rest = Vec::new();
    for &id in m {
        let (sy, f) = (idx.sym(id), idx.file(id));
        let twin = id == head
            || (f.lang.family() == hf.lang.family()
                && idx.container(id) == idx.container(head)
                && (f.path == hf.path || (sy.flags ^ hs.flags) & flags::DECL != 0));
        // Impl blocks and constructors are part of the type, not other matches.
        let part =
            sy.kind == SymKind::Impl || (sy.kind == SymKind::Constructor && hs.kind.is_type());
        if twin {
            same.push(id);
        } else if !part {
            rest.push(id);
        }
    }
    (same, rest)
}

fn also_named(idx: &Index, sel: &str, rest: &[u32], s: &mut String) {
    if rest.is_empty() {
        return;
    }
    let _ = writeln!(
        s,
        "also named '{sel}' ({}): use path:line to pick one",
        rest.len()
    );
    for &x in rest.iter().take(10) {
        let _ = writeln!(s, "  {}", line1(idx, x));
    }
    if rest.len() > 10 {
        let _ = writeln!(s, "  (+{} more)", rest.len() - 10);
    }
}

fn no_match(idx: &Index, sel: &str) -> String {
    let mut s = format!("no symbol matches '{sel}'.");
    let hits = ranked_search(idx, sel, &Opts::default());
    if !hits.is_empty() {
        s.push_str(" Closest:\n");
        for (id, _) in hits.iter().take(8) {
            let _ = writeln!(s, "  {}", line1(idx, *id));
        }
    } else {
        s.push('\n');
    }
    s
}

/// Lazily loaded source lines, for quoting reference sites.
#[derive(Default)]
pub struct Sources {
    cache: FxHashMap<u32, Vec<String>>,
}

impl Sources {
    fn lines(&mut self, idx: &Index, f: u32) -> &Vec<String> {
        self.cache.entry(f).or_insert_with(|| {
            let p = idx.root.join(idx.files[f as usize].path.as_ref());
            let bytes = std::fs::read(p).unwrap_or_default();
            String::from_utf8_lossy(&bytes)
                .lines()
                .map(|l| l.to_string())
                .collect()
        })
    }

    pub(crate) fn line(&mut self, idx: &Index, f: u32, line: u32) -> String {
        let l = self
            .lines(idx, f)
            .get(line.saturating_sub(1) as usize)
            .map(|l| l.trim())
            .unwrap_or("");
        let mut s: String = l.chars().take(140).collect();
        if l.chars().count() > 140 {
            s.push_str("..");
        }
        s
    }
}

/// The type a symbol belongs to, following Rust impls back to the type.
pub(crate) fn members(idx: &Index, id: u32) -> Vec<u32> {
    let sy = idx.sym(id);
    let mut out = idx.children(id);
    if sy.kind.is_type() && sy.kind != SymKind::Impl {
        for e in idx.inc(id) {
            if e.kind != RefKind::Type {
                continue;
            }
            let src = idx.sym(e.from);
            if src.kind == SymKind::Impl && src.name == sy.name {
                out.extend(idx.children(e.from));
            } else if !src.scope.is_empty()
                && src.scope.rsplit("::").next() == Some(sy.name.as_ref())
            {
                out.push(e.from);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn tokens(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in name.chars() {
        if !ch.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if ch.is_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = ch.is_lowercase() || ch.is_numeric();
        cur.extend(ch.to_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn stem(t: &str) -> &str {
    for suf in ["ing", "ers", "er", "es", "ed", "s"] {
        if t.len() > suf.len() + 3 {
            if let Some(x) = t.strip_suffix(suf) {
                return x;
            }
        }
    }
    t
}

/// ASCII case-insensitive substring test; `needle` must already be lowercase.
fn contains_ci(hay: &str, needle: &str) -> bool {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() {
        return true;
    }
    if h.len() < n.len() {
        return false;
    }
    let first = n[0];
    'outer: for i in 0..=h.len() - n.len() {
        if h[i].to_ascii_lowercase() != first {
            continue;
        }
        for j in 1..n.len() {
            if h[i + j].to_ascii_lowercase() != n[j] {
                continue 'outer;
            }
        }
        return true;
    }
    false
}

fn ranked_search(idx: &Index, query: &str, o: &Opts) -> Vec<(u32, f32)> {
    let terms: Vec<String> = query
        .split_whitespace()
        .flat_map(tokens)
        .filter(|t| t.len() > 1)
        .collect();
    let whole = query.trim().to_lowercase().replace(' ', "");
    if terms.is_empty() {
        return Vec::new();
    }
    let path_filter = o.path.as_ref().map(|p| p.replace('\\', "/"));
    let mut hits: Vec<(u32, f32)> = idx
        .files
        .par_iter()
        .enumerate()
        .flat_map_iter(|(fi, file)| {
            let mut out: Vec<(u32, f32)> = Vec::new();
            if let Some(pf) = &path_filter {
                if !file.path.contains(pf.as_str()) {
                    return out;
                }
            }
            let path: &str = file.path.as_ref();
            let path_hits: Vec<bool> = terms.iter().map(|t| contains_ci(path, t)).collect();
            let b = idx.base[fi];
            for (i, sy) in file.facts.symbols.iter().enumerate() {
                if let Some(k) = o.kind {
                    if sy.kind != k {
                        continue;
                    }
                } else if sy.kind == SymKind::Impl {
                    continue;
                }
                let name: &str = sy.name.as_ref();
                // Cheap rejection first: most symbols match no term at all.
                let mut any = false;
                for t in &terms {
                    if contains_ci(name, t) || contains_ci(&sy.doc, t) || contains_ci(&sy.sig, t) {
                        any = true;
                        break;
                    }
                }
                let is_file = sy.kind == SymKind::File;
                if !any && !(is_file && path_hits.iter().any(|x| *x)) {
                    continue;
                }
                let toks = tokens(name);
                let mut score = 0f32;
                let mut matched = 0;
                for (ti, t) in terms.iter().enumerate() {
                    let ts = stem(t);
                    let s = if toks.iter().any(|x| x == t) {
                        10.0
                    } else if toks.iter().any(|x| stem(x) == ts) {
                        8.0
                    } else if contains_ci(name, t) {
                        6.0
                    } else if path_hits[ti] {
                        2.5
                    } else if contains_ci(&sy.doc, t) {
                        2.0
                    } else if contains_ci(&sy.sig, t) {
                        1.0
                    } else {
                        0.0
                    };
                    if s > 0.0 {
                        matched += 1;
                    }
                    score += s;
                }
                if matched == 0 {
                    continue;
                }
                if name.eq_ignore_ascii_case(&whole) {
                    score += 25.0;
                } else if name.len() >= whole.len()
                    && name.is_char_boundary(whole.len())
                    && name[..whole.len()].eq_ignore_ascii_case(&whole)
                {
                    score += 6.0;
                }
                if matched == terms.len() {
                    score *= 1.6;
                }
                // Short names that match are more specific than long ones.
                score *= 1.0 + 1.0 / (1.0 + toks.len() as f32);
                score *= match kind_rank(sy.kind) {
                    0 | 1 => 1.0,
                    2 => 0.85,
                    3 | 4 => 0.7,
                    _ => 0.5,
                };
                if sy.flags & flags::TEST != 0 {
                    score *= if o.include_tests { 0.6 } else { 0.0 };
                }
                if sy.flags & flags::DECL != 0 {
                    score *= 0.7;
                }
                let id = b + i as u32;
                score += (1.0 + idx.in_degree(id) as f32).ln() * 0.8;
                if score > 0.0 {
                    out.push((id, score));
                }
            }
            out
        })
        .collect();
    hits.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap().then(a.0.cmp(&b.0)));
    hits
}

/// The type a method belongs to, also when it is defined outside the type body.
fn owner_type(idx: &Index, id: u32) -> Option<u32> {
    let sy = idx.sym(id);
    if let Some(p) = idx.parent(id) {
        if idx.sym(p).kind.is_type() {
            return Some(p);
        }
    }
    let owner = sy.scope.rsplit("::").next().filter(|x| !x.is_empty())?;
    idx.out(id)
        .iter()
        .find(|e| e.kind == RefKind::Type && idx.sym(e.to).name == owner)
        .map(|e| e.to)
}

/// Methods in base types that `id` overrides or implements.
pub(crate) fn overridden(idx: &Index, id: u32) -> Vec<u32> {
    let sy = idx.sym(id);
    if !sy.kind.is_callable() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut owners: Vec<u32> = owner_type(idx, id).into_iter().collect();
    let mut seen: FxHashSet<u32> = owners.iter().copied().collect();
    let mut depth = 0;
    while !owners.is_empty() && depth < 4 {
        let mut next = Vec::new();
        for owner in owners {
            for e in idx.out(owner) {
                if !matches!(e.kind, RefKind::Extends | RefKind::Implements) || !seen.insert(e.to) {
                    continue;
                }
                // A base named through a typedef stands for the type behind it.
                let mut bases = vec![e.to];
                if idx.sym(e.to).kind == SymKind::TypeAlias {
                    bases.extend(
                        idx.out(e.to)
                            .iter()
                            .filter(|x| x.kind == RefKind::Type && seen.insert(x.to))
                            .map(|x| x.to),
                    );
                }
                for base in bases {
                    for m in members(idx, base) {
                        let ms = idx.sym(m);
                        if ms.name == sy.name && ms.kind.is_callable() && m != id {
                            out.push(m);
                        }
                    }
                    next.push(base);
                }
            }
        }
        owners = next;
        depth += 1;
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Methods in subtypes that override or implement `id`.
pub(crate) fn overriders(idx: &Index, id: u32) -> Vec<u32> {
    let sy = idx.sym(id);
    if !sy.kind.is_callable() {
        return Vec::new();
    }
    let Some(owner) = owner_type(idx, id) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen: FxHashSet<u32> = FxHashSet::default();
    let mut types = vec![owner];
    let mut depth = 0;
    while !types.is_empty() && depth < 4 && out.len() < 500 {
        let mut next = Vec::new();
        for t in types {
            for e in idx.inc(t) {
                // Subtypes may inherit through a typedef of this type.
                let alias = e.kind == RefKind::Type && idx.sym(e.from).kind == SymKind::TypeAlias;
                if alias && seen.insert(e.from) {
                    next.push(e.from);
                    continue;
                }
                if !matches!(e.kind, RefKind::Extends | RefKind::Implements) || !seen.insert(e.from)
                {
                    continue;
                }
                for m in members(idx, e.from) {
                    let ms = idx.sym(m);
                    if ms.name == sy.name && ms.kind.is_callable() {
                        out.push(m);
                    }
                }
                // An impl block stands for its type when walking further down.
                if idx.sym(e.from).kind != SymKind::Impl {
                    next.push(e.from);
                }
            }
        }
        types = next;
        depth += 1;
    }
    out.sort_unstable();
    out.dedup();
    out
}

pub(crate) fn is_call(k: RefKind) -> bool {
    matches!(
        k,
        RefKind::Call | RefKind::New | RefKind::Macro | RefKind::Decorator
    )
}

/// Symbols that depend on `id`, together with ids that stand for the same thing.
pub(crate) fn targets_of(idx: &Index, id: u32) -> Vec<u32> {
    let sy = idx.sym(id);
    let mut v = vec![id];
    if sy.kind == SymKind::File {
        // A file stands for everything defined in it.
        let f = idx.file_of[id as usize];
        v.extend(idx.base[f as usize] + 1..idx.base[f as usize + 1]);
    } else if sy.kind.is_type() {
        v.extend(
            members(idx, id)
                .into_iter()
                .filter(|&m| matches!(idx.sym(m).kind, SymKind::Constructor)),
        );
    } else if sy.kind.is_callable() {
        // A call through the base type may land here.
        v.extend(overridden(idx, id));
    }
    v
}

// ----------------------------------------------------------------- commands

/// Ranked symbol ids for a query, for callers that format results themselves.
pub fn search_ids(idx: &Index, query: &str, o: &Opts) -> Vec<u32> {
    ranked_search(idx, query, o)
        .into_iter()
        .take(o.limit)
        .map(|x| x.0)
        .collect()
}

pub fn search(idx: &Index, query: &str, o: &Opts) -> String {
    let hits = ranked_search(idx, query, o);
    if hits.is_empty() {
        return format!("no symbol matches '{query}'\n");
    }
    let mut s = String::new();
    for (id, _) in hits.iter().take(o.limit) {
        let sy = idx.sym(*id);
        let _ = write!(s, "{}", line1(idx, *id));
        if !sy.sig.is_empty() && sy.kind != SymKind::File {
            let _ = write!(s, "  | {}", sy.sig);
        }
        s.push('\n');
    }
    if hits.len() > o.limit {
        let _ = writeln!(
            s,
            "(+{} more; narrow with --kind / --path or raise --limit)",
            hits.len() - o.limit
        );
    }
    s
}

fn list_edges(
    idx: &Index,
    s: &mut String,
    title: &str,
    mut items: Vec<(u32, u32, u8)>,
    limit: usize,
) {
    if items.is_empty() {
        return;
    }
    // Collapse repeated targets, keep the first line and a count.
    items.sort_by_key(|&(id, line, _)| (id, line));
    let mut merged: Vec<(u32, u32, u8, usize)> = Vec::new();
    for (id, line, conf) in items {
        match merged.last_mut() {
            Some(m) if m.0 == id => {
                m.3 += 1;
                m.2 = m.2.max(conf);
            }
            _ => merged.push((id, line, conf, 1)),
        }
    }
    merged.sort_by_key(|&(id, _, conf, n)| (std::cmp::Reverse(conf), std::cmp::Reverse(n), id));
    let _ = writeln!(s, "  {title} ({}):", merged.len());
    for &(id, _, conf, n) in merged.iter().take(limit) {
        let _ = write!(s, "    {}  {}", label(idx, id), loc(idx, id));
        if n > 1 {
            let _ = write!(s, "  x{n}");
        }
        if conf == 1 {
            s.push_str("  ?");
        }
        s.push('\n');
    }
    if merged.len() > limit {
        let _ = writeln!(s, "    (+{} more)", merged.len() - limit);
    }
}

fn card(idx: &Index, id: u32, o: &Opts, src: &mut Sources) -> String {
    let sy = idx.sym(id);
    let file = idx.file(id);
    let mut s = String::new();
    let _ = write!(s, "{}", line1(idx, id));
    let mut tags = Vec::new();
    if sy.flags & flags::PUBLIC != 0 {
        tags.push("public");
    }
    if sy.flags & flags::TEST != 0 {
        tags.push("test");
    }
    if sy.flags & flags::DECL != 0 {
        tags.push("declaration");
    }
    if !tags.is_empty() {
        let _ = write!(s, "  [{}]", tags.join(","));
    }
    s.push('\n');
    if sy.kind == SymKind::File {
        return file_outline(idx, idx.file_of[id as usize], o);
    }
    if !sy.sig.is_empty() {
        let _ = writeln!(s, "  sig: {}", sy.sig);
    }
    if !sy.doc.is_empty() {
        let _ = writeln!(s, "  doc: {}", sy.doc);
    }
    let lim = o.limit.min(25);

    let mem = members(idx, id);
    if !mem.is_empty() {
        let _ = writeln!(s, "  members ({}):", mem.len());
        for &m in mem.iter().take(60) {
            let ms = idx.sym(m);
            let _ = writeln!(s, "    {}:{} {}", idx.file(m).path, ms.line, decl(ms));
        }
        if mem.len() > 60 {
            let _ = writeln!(s, "    (+{} more)", mem.len() - 60);
        }
    }

    let mut bases = Vec::new();
    let mut calls = Vec::new();
    let mut types = Vec::new();
    let mut uses = Vec::new();
    let mut ids = vec![id];
    // A type's card also aggregates what its impl blocks declare.
    if sy.kind.is_type() {
        for e in idx.inc(id) {
            let src_sym = idx.sym(e.from);
            if e.kind == RefKind::Type && src_sym.kind == SymKind::Impl && src_sym.name == sy.name {
                ids.push(e.from);
            }
        }
    }
    for &x in &ids {
        for e in idx.out(x) {
            if e.to == id {
                continue;
            }
            match e.kind {
                RefKind::Extends | RefKind::Implements => bases.push((e.to, e.line, e.conf)),
                k if is_call(k) => calls.push((e.to, e.line, e.conf)),
                RefKind::Type => types.push((e.to, e.line, e.conf)),
                RefKind::Use => uses.push((e.to, e.line, e.conf)),
                _ => {}
            }
        }
    }
    let up: Vec<(u32, u32, u8)> = overridden(idx, id).into_iter().map(|x| (x, 0, 3)).collect();
    let down: Vec<(u32, u32, u8)> = overriders(idx, id).into_iter().map(|x| (x, 0, 3)).collect();
    list_edges(idx, &mut s, "overrides", up, lim);
    list_edges(idx, &mut s, "overridden by", down, lim);
    list_edges(idx, &mut s, "extends/implements", bases, lim);
    list_edges(idx, &mut s, "calls", calls, lim);
    list_edges(idx, &mut s, "uses types", types, lim);
    list_edges(idx, &mut s, "reads", uses, lim);

    let mut subs = Vec::new();
    let mut callers = Vec::new();
    let mut users = Vec::new();
    let mut tests = Vec::new();
    for t in targets_of(idx, id) {
        for e in idx.inc(t) {
            if ids.contains(&e.from) {
                continue;
            }
            let item = (e.from, e.line, e.conf);
            if is_test(idx, e.from) && !is_test(idx, id) {
                tests.push(item);
                continue;
            }
            match e.kind {
                RefKind::Extends | RefKind::Implements => subs.push(item),
                k if is_call(k) => callers.push(item),
                _ => users.push(item),
            }
        }
    }
    list_edges(idx, &mut s, "extended/implemented by", subs, lim);
    list_edges(idx, &mut s, "called by", callers, lim);
    list_edges(idx, &mut s, "referenced by", users, lim);
    list_edges(idx, &mut s, "tests", tests, lim);

    if o.source {
        s.push_str(&source_of(idx, id, 400, src));
    }
    let _ = file;
    s
}

pub fn show(idx: &Index, sel: &str, o: &Opts) -> String {
    let m = select(idx, sel);
    if m.is_empty() {
        return no_match(idx, sel);
    }
    let mut src = Sources::default();
    let mut s = card(idx, m[0], o, &mut src);
    let (_, rest) = primary(idx, &m);
    also_named(idx, sel, &rest, &mut s);
    s
}

fn source_of(idx: &Index, id: u32, cap: usize, src: &mut Sources) -> String {
    let sy = idx.sym(id);
    let f = idx.file_of[id as usize];
    let lines = src.lines(idx, f);
    let (a, b) = (sy.line as usize, (sy.end_line as usize).min(lines.len()));
    let mut s = format!("--- {}:{}-{}\n", idx.files[f as usize].path, a, b);
    for n in a..=b.min(a + cap - 1) {
        let _ = writeln!(
            s,
            "{n:>5}  {}",
            lines.get(n - 1).map(|l| l.as_str()).unwrap_or("")
        );
    }
    if b >= a + cap {
        let _ = writeln!(
            s,
            "  ... ({} more lines, use --limit to raise)",
            b + 1 - a - cap
        );
    }
    s
}

pub fn source(idx: &Index, sel: &str, o: &Opts) -> String {
    let m = select(idx, sel);
    if m.is_empty() {
        return no_match(idx, sel);
    }
    let mut src = Sources::default();
    let cap = if o.limit == Opts::default().limit {
        400
    } else {
        o.limit
    };
    let mut s = String::new();
    for &id in m.iter().take(if m.len() <= 3 { 3 } else { 1 }) {
        let _ = writeln!(s, "{}", line1(idx, id));
        s.push_str(&source_of(idx, id, cap, &mut src));
    }
    if m.len() > 3 {
        let _ = writeln!(s, "also named '{sel}': {} more, use path:line", m.len() - 1);
    }
    s
}

pub fn refs(idx: &Index, sel: &str, o: &Opts) -> String {
    let m = select(idx, sel);
    if m.is_empty() {
        return no_match(idx, sel);
    }
    let mut src = Sources::default();
    let mut s = String::new();
    // A declaration and its definition (or overloads) are reported together.
    let (same, rest) = primary(idx, &m);
    let mut rows: Vec<(u32, u32, u32, RefKind, u8)> = Vec::new();
    for &id in &same {
        for t in targets_of(idx, id) {
            for e in idx.inc(t) {
                rows.push((idx.file_of[e.from as usize], e.line, e.from, e.kind, e.conf));
            }
        }
    }
    rows.sort_unstable_by_key(|r| (r.0, r.1, r.3 as u8));
    rows.dedup_by_key(|r| (r.0, r.1, r.3 as u8));
    if !o.include_tests {
        rows.retain(|r| !is_test(idx, r.2));
    }
    let files: FxHashSet<u32> = rows.iter().map(|r| r.0).collect();
    let _ = writeln!(
        s,
        "{}: {} refs in {} files",
        line1(idx, m[0]),
        rows.len(),
        files.len()
    );
    let mut last = u32::MAX;
    let cap = o.limit.max(60);
    for r in rows.iter().take(cap) {
        if r.0 != last {
            let _ = writeln!(s, "{}", idx.files[r.0 as usize].path);
            last = r.0;
        }
        let text = src.line(idx, r.0, r.1);
        let within = idx.sym(r.2);
        let ctx = if within.kind == SymKind::File {
            String::new()
        } else {
            format!(" in {}", idx.qualified(r.2))
        };
        let q = if r.4 == 1 { " ?" } else { "" };
        let _ = writeln!(s, "  {}: {}{}{}  | {}", r.1, r.3.name(), ctx, q, text);
    }
    if rows.len() > cap {
        let _ = writeln!(s, "(+{} more; raise --limit)", rows.len() - cap);
    }
    also_named(idx, sel, &rest, &mut s);
    s
}

/// Call tree in one direction: who calls it (`up`) or what it calls.
pub fn calls(idx: &Index, sel: &str, up: bool, o: &Opts) -> String {
    let m = select(idx, sel);
    if m.is_empty() {
        return no_match(idx, sel);
    }
    let root = m[0];
    let mut s = format!("{}\n", line1(idx, root));
    let mut seen: FxHashSet<u32> = FxHashSet::default();
    seen.insert(root);
    let mut budget = o.limit.max(40) as i64;
    fn rec(
        idx: &Index,
        id: u32,
        up: bool,
        depth: usize,
        max: usize,
        seen: &mut FxHashSet<u32>,
        budget: &mut i64,
        s: &mut String,
    ) {
        if depth > max {
            return;
        }
        let mut next: Vec<(u32, u32, u8)> = Vec::new();
        if up {
            for t in targets_of(idx, id) {
                for e in idx.inc(t) {
                    if is_call(e.kind) {
                        next.push((e.from, e.line, e.conf));
                    }
                }
            }
        } else {
            for e in idx.out(id) {
                if is_call(e.kind) {
                    next.push((e.to, e.line, e.conf));
                }
            }
        }
        next.sort_unstable();
        next.dedup_by_key(|x| x.0);
        for (n, line, conf) in next {
            if *budget <= 0 {
                let _ = writeln!(s, "{}(limit reached)", "  ".repeat(depth));
                return;
            }
            *budget -= 1;
            let again = !seen.insert(n);
            let site = if up {
                format!("{}:{}", idx.file(n).path, line)
            } else {
                loc(idx, n)
            };
            let _ = writeln!(
                s,
                "{}{} {}  {}{}{}",
                "  ".repeat(depth),
                if up { "<-" } else { "->" },
                label(idx, n),
                site,
                if conf == 1 { "  ?" } else { "" },
                if again { "  (seen)" } else { "" }
            );
            if !again {
                rec(idx, n, up, depth + 1, max, seen, budget, s);
            }
        }
    }
    rec(
        idx,
        root,
        up,
        1,
        o.depth.max(1),
        &mut seen,
        &mut budget,
        &mut s,
    );
    if s.lines().count() == 1 {
        let _ = writeln!(s, "  (no {} found)", if up { "callers" } else { "callees" });
    }
    s
}

pub fn file_outline(idx: &Index, f: u32, o: &Opts) -> String {
    let file = &idx.files[f as usize];
    let fid = idx.file_sym(f);
    let mut s = format!(
        "file {}  {}  {} lines{}\n",
        file.path,
        file.lang.name(),
        file.lines,
        if file.is_test { "  [test]" } else { "" }
    );
    let doc = &file.facts.symbols[0].doc;
    if !doc.is_empty() {
        let _ = writeln!(s, "doc: {doc}");
    }
    let mut imports: Vec<&str> = idx
        .out(fid)
        .iter()
        .filter(|e| e.kind == RefKind::Import)
        .map(|e| idx.file(e.to).path.as_ref())
        .collect();
    imports.sort_unstable();
    imports.dedup();
    if !imports.is_empty() {
        let _ = writeln!(s, "imports: {}", imports.join(", "));
    }
    let mut external: Vec<&str> = file
        .facts
        .imports
        .iter()
        .filter(|i| !i.internal)
        .map(|i| i.module.as_ref())
        .collect();
    external.sort_unstable();
    external.dedup();
    if !external.is_empty() {
        let shown: Vec<&str> = external.iter().take(30).copied().collect();
        let _ = writeln!(s, "external: {}", shown.join(", "));
    }
    let mut importers: Vec<&str> = idx
        .inc(fid)
        .filter(|e| e.kind == RefKind::Import)
        .map(|e| idx.file(e.from).path.as_ref())
        .collect();
    importers.sort_unstable();
    importers.dedup();
    if !importers.is_empty() {
        let shown: Vec<&str> = importers.iter().take(30).copied().collect();
        let _ = writeln!(s, "imported by ({}): {}", importers.len(), shown.join(", "));
    }
    let _ = writeln!(s, "symbols ({}):", file.facts.symbols.len() - 1);
    let b = idx.base[f as usize];
    let cap = o.limit.max(200);
    for (i, sy) in file.facts.symbols.iter().enumerate().skip(1) {
        if i > cap {
            let _ = writeln!(
                s,
                "  (+{} more; raise --limit)",
                file.facts.symbols.len() - i
            );
            break;
        }
        let mut depth = 0;
        let mut p = sy.parent;
        while p != NONE && depth < 8 {
            depth += 1;
            p = file.facts.symbols[p as usize].parent;
        }
        let deg = idx.in_degree(b + i as u32);
        let _ = write!(
            s,
            "  {}{}-{} {}",
            "  ".repeat(depth),
            sy.line,
            sy.end_line,
            decl(sy)
        );
        if deg > 0 {
            let _ = write!(s, "  <-{deg}");
        }
        s.push('\n');
    }
    s
}

pub fn file(idx: &Index, path: &str, o: &Opts) -> String {
    match find_file(idx, path) {
        Some(f) => file_outline(idx, f, o),
        None => {
            let needle = path.replace('\\', "/").to_lowercase();
            let mut s = format!("no indexed file matches '{path}'.");
            let near: Vec<&str> = idx
                .files
                .iter()
                .filter(|f| f.path.to_lowercase().contains(&needle))
                .take(15)
                .map(|f| f.path.as_ref())
                .collect();
            if !near.is_empty() {
                let _ = write!(s, " Candidates:\n  {}", near.join("\n  "));
            }
            s.push('\n');
            s
        }
    }
}

/// File-level dependency listing (imports plus cross-file symbol use).
pub fn deps(idx: &Index, path: &str, reverse: bool, o: &Opts) -> String {
    let Some(f) = find_file(idx, path) else {
        return file(idx, path, o);
    };
    let mut weight: FxHashMap<u32, (usize, bool)> = FxHashMap::default();
    for id in idx.base[f as usize]..idx.base[f as usize + 1] {
        if reverse {
            for e in idx.inc(id) {
                let of = idx.file_of[e.from as usize];
                if of != f {
                    let w = weight.entry(of).or_default();
                    w.0 += 1;
                    w.1 |= e.kind == RefKind::Import;
                }
            }
        } else {
            for e in idx.out(id) {
                let of = idx.file_of[e.to as usize];
                if of != f {
                    let w = weight.entry(of).or_default();
                    w.0 += 1;
                    w.1 |= e.kind == RefKind::Import;
                }
            }
        }
    }
    let mut v: Vec<(u32, (usize, bool))> = weight.into_iter().collect();
    v.sort_by_key(|&(of, (n, _))| (std::cmp::Reverse(n), of));
    let mut s = format!(
        "{} {} {} files\n",
        idx.files[f as usize].path,
        if reverse { "is used by" } else { "depends on" },
        v.len()
    );
    for (of, (n, imp)) in v.iter().take(o.limit.max(50)) {
        let _ = writeln!(
            s,
            "  {}  refs={}{}",
            idx.files[*of as usize].path,
            n,
            if *imp { "  import" } else { "" }
        );
    }
    s
}

/// Reverse reachability: (symbol, distance) for everything that depends on `roots`.
pub(crate) fn dependents(idx: &Index, roots: &[u32], depth: usize) -> Vec<(u32, usize)> {
    let mut dist: FxHashMap<u32, usize> = FxHashMap::default();
    let mut q = VecDeque::new();
    for &r in roots {
        for t in targets_of(idx, r) {
            if dist.insert(t, 0).is_none() {
                q.push_back(t);
            }
        }
    }
    while let Some(id) = q.pop_front() {
        let d = dist[&id];
        if d >= depth {
            continue;
        }
        for e in idx.inc(id) {
            if e.kind == RefKind::Import {
                continue;
            }
            // Climb to the nearest callable/type so the walk follows behaviour.
            if !dist.contains_key(&e.from) {
                dist.insert(e.from, d + 1);
                q.push_back(e.from);
            }
        }
        for m in overriders(idx, id) {
            if !dist.contains_key(&m) {
                dist.insert(m, d + 1);
                q.push_back(m);
            }
        }
        // Being a member of a type makes the type depend on it too.
        if let Some(p) = idx.parent(id) {
            if idx.sym(p).kind == SymKind::Impl && !dist.contains_key(&p) {
                dist.insert(p, d);
                q.push_back(p);
            }
        }
    }
    let mut v: Vec<(u32, usize)> = dist.into_iter().filter(|&(_, d)| d > 0).collect();
    v.sort_by_key(|&(id, d)| (d, id));
    v
}

pub fn impact(idx: &Index, sel: &str, o: &Opts) -> String {
    let m = select(idx, sel);
    if m.is_empty() {
        return no_match(idx, sel);
    }
    let roots: Vec<u32> = m
        .iter()
        .copied()
        .filter(|&x| idx.sym(x).kind != SymKind::Impl)
        .take(4)
        .collect();
    let depth = o.depth.max(1);
    let dep = dependents(idx, &roots, depth);
    let mut s = String::new();
    for &r in &roots {
        let _ = writeln!(s, "{}", line1(idx, r));
    }
    let code: Vec<&(u32, usize)> = dep.iter().filter(|(id, _)| !is_test(idx, *id)).collect();
    let tests: Vec<&(u32, usize)> = dep
        .iter()
        .filter(|(id, _)| is_test_case(idx, *id))
        .collect();
    let files: FxHashSet<u32> = code
        .iter()
        .map(|(id, _)| idx.file_of[*id as usize])
        .collect();
    let _ = writeln!(
        s,
        "impact within {} hops: {} symbols in {} files, {} tests",
        depth,
        code.len(),
        files.len(),
        tests.len()
    );
    let mut by_file: Vec<(u32, Vec<(u32, usize)>)> = Vec::new();
    let mut sorted: Vec<(u32, usize)> = code.iter().map(|x| **x).collect();
    sorted.sort_by_key(|&(id, d)| (idx.file_of[id as usize], d, id));
    for (id, d) in sorted {
        let f = idx.file_of[id as usize];
        match by_file.last_mut() {
            Some((lf, v)) if *lf == f => v.push((id, d)),
            _ => by_file.push((f, vec![(id, d)])),
        }
    }
    by_file.sort_by_key(|(f, v)| {
        (
            v.iter().map(|x| x.1).min().unwrap_or(9),
            std::cmp::Reverse(v.len()),
            *f,
        )
    });
    let mut budget = o.limit.max(60);
    for (f, v) in &by_file {
        if budget == 0 {
            s.push_str("(more files omitted; raise --limit)\n");
            break;
        }
        let _ = writeln!(s, "{}", idx.files[*f as usize].path);
        for (id, d) in v.iter().take(12) {
            if budget == 0 {
                break;
            }
            budget -= 1;
            let sy = idx.sym(*id);
            if sy.kind == SymKind::File {
                let _ = writeln!(s, "  d{d} (file-level code)");
            } else {
                let _ = writeln!(
                    s,
                    "  d{d} {} {}:{}",
                    sy.kind.name(),
                    idx.qualified(*id),
                    sy.line
                );
            }
        }
        if v.len() > 12 {
            let _ = writeln!(s, "  (+{} more)", v.len() - 12);
        }
    }
    if !tests.is_empty() {
        let _ = writeln!(s, "tests to run ({}):", tests.len());
        for (id, d) in tests.iter().take(o.limit.max(30)) {
            let _ = writeln!(s, "  d{d} {}  {}", label(idx, *id), loc(idx, *id));
        }
    }
    s
}

pub fn tests(idx: &Index, sel: &str, o: &Opts) -> String {
    let m = select(idx, sel);
    if m.is_empty() {
        return no_match(idx, sel);
    }
    let roots: Vec<u32> = m.iter().copied().take(4).collect();
    let dep = dependents(idx, &roots, o.depth.max(3));
    let mut found: Vec<(u32, usize)> = dep
        .into_iter()
        .filter(|(id, _)| is_test_case(idx, *id))
        .collect();
    // Keep the innermost test: drop a `describe` when one of its cases is listed.
    let set: FxHashSet<u32> = found.iter().map(|x| x.0).collect();
    found.retain(|(id, _)| !idx.children(*id).iter().any(|c| set.contains(c)));
    let mut s = format!("{}\n", line1(idx, m[0]));
    if found.is_empty() {
        s.push_str("  no test reaches this symbol through the graph.\n");
        // Fall back to test files that import the file.
        let f = idx.file_of[m[0] as usize];
        let fid = idx.file_sym(f);
        let mut tf: Vec<&str> = idx
            .inc(fid)
            .filter(|e| e.kind == RefKind::Import && idx.file(e.from).is_test)
            .map(|e| idx.file(e.from).path.as_ref())
            .collect();
        tf.sort_unstable();
        tf.dedup();
        if !tf.is_empty() {
            let _ = writeln!(
                s,
                "  test files importing {}: {}",
                idx.files[f as usize].path,
                tf.join(", ")
            );
        }
        return s;
    }
    let files: FxHashSet<u32> = found.iter().map(|x| idx.file_of[x.0 as usize]).collect();
    let _ = writeln!(
        s,
        "{} tests in {} files (d = call distance):",
        found.len(),
        files.len()
    );
    for (id, d) in found.iter().take(o.limit.max(40)) {
        let _ = writeln!(s, "  d{d} {}  {}", label(idx, *id), loc(idx, *id));
    }
    if found.len() > o.limit.max(40) {
        let _ = writeln!(s, "  (+{} more)", found.len() - o.limit.max(40));
    }
    s
}

/// Feature lookup: seeds from a text query, grown along the graph, grouped by file.
pub fn context(idx: &Index, query: &str, o: &Opts) -> String {
    let mut so = Opts {
        include_tests: false,
        ..Opts::default()
    };
    so.path = o.path.clone();
    let hits = ranked_search(idx, query, &so);
    if hits.is_empty() {
        return format!("nothing in the index matches '{query}'\n");
    }
    let top = hits[0].1;
    let seeds: Vec<(u32, f32)> = hits
        .iter()
        .copied()
        .take_while(|(_, sc)| *sc >= top * 0.35)
        .take(14)
        .collect();
    let mut score: FxHashMap<u32, f32> = FxHashMap::default();
    for &(id, sc) in &seeds {
        score.insert(id, sc);
    }
    // One hop out: what the seeds call/use and what calls them.
    for &(id, sc) in &seeds {
        let mut bump = |n: u32, w: f32| {
            let k = idx.sym(n).kind;
            if k == SymKind::File || k == SymKind::Impl || is_test(idx, n) {
                return;
            }
            *score.entry(n).or_insert(0.0) += sc * w;
        };
        for e in idx.out(id) {
            if e.conf >= 2 {
                bump(e.to, 0.22);
            }
        }
        for e in idx.inc(id) {
            if e.conf >= 2 && e.kind != RefKind::Import {
                bump(e.from, 0.18);
            }
        }
        for mbr in members(idx, id) {
            if idx.sym(mbr).kind.is_callable() {
                bump(mbr, 0.1);
            }
        }
    }
    let seed_set: FxHashSet<u32> = seeds.iter().map(|x| x.0).collect();
    let mut all: Vec<(u32, f32)> = score.into_iter().collect();
    all.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap().then(a.0.cmp(&b.0)));
    all.truncate(o.limit.max(30));
    let chosen: FxHashSet<u32> = all.iter().map(|x| x.0).collect();

    let mut by_file: FxHashMap<u32, (f32, Vec<(u32, f32)>)> = FxHashMap::default();
    for &(id, sc) in &all {
        let e = by_file.entry(idx.file_of[id as usize]).or_default();
        e.0 += sc;
        e.1.push((id, sc));
    }
    let mut files: Vec<(u32, (f32, Vec<(u32, f32)>))> = by_file.into_iter().collect();
    files.sort_by(|a, b| b.1.0.partial_cmp(&a.1.0).unwrap().then(a.0.cmp(&b.0)));

    let mut s = format!(
        "context for '{query}': {} symbols in {} files (* = direct match)\n",
        all.len(),
        files.len()
    );
    for (f, (_, syms)) in &mut files {
        let file = &idx.files[*f as usize];
        let _ = writeln!(s, "{}  ({} lines)", file.path, file.lines);
        let doc = &file.facts.symbols[0].doc;
        if !doc.is_empty() {
            let _ = writeln!(s, "  doc: {doc}");
        }
        syms.sort_by_key(|x| x.0);
        for (id, _) in syms.iter() {
            let sy = idx.sym(*id);
            if sy.kind == SymKind::File {
                continue;
            }
            let star = if seed_set.contains(id) { "*" } else { " " };
            let _ = writeln!(s, " {star}{}-{} {}", sy.line, sy.end_line, decl(sy));
            if !sy.doc.is_empty() && seed_set.contains(id) {
                let _ = writeln!(s, "      doc: {}", sy.doc);
            }
            let mut to: Vec<String> = idx
                .out(*id)
                .iter()
                .filter(|e| is_call(e.kind) && e.conf >= 2 && chosen.contains(&e.to) && e.to != *id)
                .map(|e| idx.qualified(e.to))
                .collect();
            to.sort();
            to.dedup();
            if !to.is_empty() {
                let _ = writeln!(s, "      calls: {}", to.join(", "));
            }
        }
    }
    // Tests that exercise the seeds.
    let seed_ids: Vec<u32> = seeds.iter().map(|x| x.0).collect();
    let mut tests: Vec<(u32, usize)> = dependents(idx, &seed_ids, 2)
        .into_iter()
        .filter(|(id, _)| is_test_case(idx, *id))
        .collect();
    let set: FxHashSet<u32> = tests.iter().map(|x| x.0).collect();
    tests.retain(|(id, _)| !idx.children(*id).iter().any(|c| set.contains(c)));
    if !tests.is_empty() {
        let _ = writeln!(s, "tests ({}):", tests.len());
        for (id, _) in tests.iter().take(15) {
            let _ = writeln!(s, "  {}  {}", label(idx, *id), loc(idx, *id));
        }
        if tests.len() > 15 {
            let _ = writeln!(s, "  (+{} more)", tests.len() - 15);
        }
    }
    s
}

/// Shortest dependency chain from `a` to `b` (directed, then either way).
pub fn path(idx: &Index, a: &str, b: &str) -> String {
    let (ma, mb) = (select(idx, a), select(idx, b));
    if ma.is_empty() {
        return no_match(idx, a);
    }
    if mb.is_empty() {
        return no_match(idx, b);
    }
    let (start, goal) = (ma[0], mb[0]);
    let goals: FxHashSet<u32> = targets_of(idx, goal).into_iter().collect();
    for undirected in [false, true] {
        let mut prev: FxHashMap<u32, (u32, RefKind, bool)> = FxHashMap::default();
        let mut q = VecDeque::new();
        let mut seen: FxHashSet<u32> = FxHashSet::default();
        for t in targets_of(idx, start) {
            seen.insert(t);
            q.push_back(t);
        }
        let mut hit = None;
        while let Some(id) = q.pop_front() {
            if goals.contains(&id) {
                hit = Some(id);
                break;
            }
            for e in idx.out(id) {
                if seen.insert(e.to) {
                    prev.insert(e.to, (id, e.kind, true));
                    q.push_back(e.to);
                }
            }
            if undirected {
                for e in idx.inc(id) {
                    if seen.insert(e.from) {
                        prev.insert(e.from, (id, e.kind, false));
                        q.push_back(e.from);
                    }
                }
            }
            if seen.len() > 400_000 {
                break;
            }
        }
        if let Some(mut cur) = hit {
            let mut chain = vec![(cur, None)];
            while let Some(&(p, k, fwd)) = prev.get(&cur) {
                chain.last_mut().unwrap().1 = Some((k, fwd));
                chain.push((p, None));
                cur = p;
            }
            chain.reverse();
            let mut s = format!(
                "{} path, {} hops:\n",
                if undirected {
                    "undirected"
                } else {
                    "dependency"
                },
                chain.len() - 1
            );
            for (id, e) in chain {
                // Each node carries the edge that leads into it.
                if let Some((k, fwd)) = e {
                    let _ = writeln!(s, "    {} {}", if fwd { "->" } else { "<-" }, k.name());
                }
                let _ = writeln!(s, "  {}  {}", label(idx, id), loc(idx, id));
            }
            return s;
        }
    }
    format!(
        "no path between {} and {}\n",
        label(idx, start),
        label(idx, goal)
    )
}

pub fn overview(idx: &Index, o: &Opts) -> String {
    let mut s = String::new();
    let mut langs: FxHashMap<&str, (usize, u64)> = FxHashMap::default();
    let mut tests = 0;
    let mut lines = 0u64;
    for f in &idx.files {
        let e = langs.entry(f.lang.name()).or_default();
        e.0 += 1;
        e.1 += f.lines as u64;
        lines += f.lines as u64;
        tests += f.is_test as usize;
    }
    let mut lv: Vec<(&str, (usize, u64))> = langs.into_iter().collect();
    lv.sort_by_key(|x| std::cmp::Reverse(x.1.1));
    let name = idx
        .root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let _ = writeln!(
        s,
        "repo {name}: {} files, {} lines, {} symbols, {} edges, {} test files",
        idx.files.len(),
        lines,
        idx.sym_count() - idx.files.len(),
        idx.edges.len(),
        tests
    );
    let ls: Vec<String> = lv
        .iter()
        .map(|(l, (n, li))| format!("{l} {n} files/{li} lines"))
        .collect();
    let _ = writeln!(s, "languages: {}", ls.join(", "));

    // Directories, two levels deep, with their most referenced symbols.
    let mut dirs: FxHashMap<String, (usize, u64, Vec<(usize, u32)>)> = FxHashMap::default();
    for (fi, f) in idx.files.iter().enumerate() {
        let parts: Vec<&str> = f.path.split('/').collect();
        let depth = (parts.len() - 1).min(2);
        let key = if depth == 0 {
            ".".to_string()
        } else {
            parts[..depth].join("/")
        };
        let e = dirs.entry(key).or_default();
        e.0 += 1;
        e.1 += f.lines as u64;
        if !f.is_test {
            for id in idx.base[fi] + 1..idx.base[fi + 1] {
                let sy = idx.sym(id);
                if kind_rank(sy.kind) <= 1 && sy.parent == NONE {
                    let d = idx.in_degree(id);
                    if d > 0 {
                        e.2.push((d, id));
                    }
                }
            }
        }
    }
    let mut dv: Vec<(String, (usize, u64, Vec<(usize, u32)>))> = dirs.into_iter().collect();
    dv.sort_by(|a, b| a.0.cmp(&b.0));
    let _ = writeln!(s, "directories ({}):", dv.len());
    let cap = o.limit.max(40);
    let total_dirs = dv.len();
    if dv.len() > cap {
        dv.sort_by_key(|x| std::cmp::Reverse(x.1.1));
        dv.truncate(cap);
        dv.sort_by(|a, b| a.0.cmp(&b.0));
    }
    for (d, (n, li, mut top)) in dv {
        top.sort_unstable_by_key(|x| std::cmp::Reverse(x.0));
        top.dedup_by(|a, b| idx.sym(a.1).name == idx.sym(b.1).name);
        let names: Vec<String> = top
            .iter()
            .take(4)
            .map(|(_, id)| idx.sym(*id).name.to_string())
            .collect();
        let _ = write!(s, "  {d}/  {n} files, {li} lines");
        if !names.is_empty() {
            let _ = write!(s, "  key: {}", names.join(", "));
        }
        s.push('\n');
    }
    if total_dirs > cap {
        let _ = writeln!(s, "  (+{} smaller directories)", total_dirs - cap);
    }

    let mut entries: Vec<u32> = Vec::new();
    for name in ["main", "Main", "__main__"] {
        entries.extend(
            idx.named(name)
                .iter()
                .copied()
                .filter(|&id| idx.sym(id).kind.is_callable() && !is_test(idx, id)),
        );
    }
    // Shallow paths first: vendored and example programs sink to the bottom.
    entries.sort_by_key(|&id| {
        let p: &str = idx.file(id).path.as_ref();
        let vendored = ["external", "third_party", "vendor", "examples", "deps"]
            .iter()
            .any(|d| p.split('/').any(|c| c == *d));
        (vendored, p.matches('/').count(), id)
    });
    if !entries.is_empty() {
        let _ = writeln!(s, "entry points ({}):", entries.len());
        for id in entries.iter().take(12) {
            let _ = writeln!(s, "  {}", line1(idx, *id));
        }
    }

    let mut hubs: Vec<(usize, u32)> = (0..idx.sym_count() as u32)
        .filter(|&id| {
            let sy = idx.sym(id);
            kind_rank(sy.kind) <= 1 && sy.flags & flags::TEST == 0
        })
        .map(|id| {
            let files: FxHashSet<u32> = idx
                .inc(id)
                .filter(|e| e.conf >= 2)
                .map(|e| idx.file_of[e.from as usize])
                .collect();
            (files.len(), id)
        })
        .filter(|x| x.0 > 1)
        .collect();
    hubs.sort_unstable_by_key(|x| (std::cmp::Reverse(x.0), x.1));
    if !hubs.is_empty() {
        let _ = writeln!(s, "most used symbols (by files referencing them):");
        for (n, id) in hubs.iter().take(o.limit.min(25)) {
            let _ = writeln!(s, "  {n:>4}  {}", line1(idx, *id));
        }
    }
    s
}

/// Symbols touched by the working tree diff against `base`, and what they affect.
pub fn changed(idx: &Index, base: &str, o: &Opts) -> String {
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&idx.root)
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).to_string())
    };
    let Some(diff) = git(&["diff", "-U0", "--no-color", "--no-ext-diff", base]) else {
        return format!(
            "git diff against '{base}' failed (not a git repository, or unknown revision)\n"
        );
    };
    let mut hunks: Vec<(String, u32, u32)> = Vec::new();
    let mut cur = String::new();
    for l in diff.lines() {
        if let Some(p) = l.strip_prefix("+++ ") {
            cur = p.strip_prefix("b/").unwrap_or(p).to_string();
        } else if let Some(h) = l.strip_prefix("@@ ") {
            if let Some(plus) = h.split(' ').find(|p| p.starts_with('+')) {
                let mut it = plus[1..].split(',');
                let start: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
                let len: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
                hunks.push((cur.clone(), start, start + len.max(1) - 1));
            }
        }
    }
    if let Some(untracked) = git(&["ls-files", "--others", "--exclude-standard"]) {
        for p in untracked.lines() {
            hunks.push((p.to_string(), 1, u32::MAX));
        }
    }
    let mut touched: Vec<u32> = Vec::new();
    let mut other_files: Vec<String> = Vec::new();
    for (p, a, b) in &hunks {
        let Some(f) = find_file(idx, p) else {
            other_files.push(p.clone());
            continue;
        };
        let bse = idx.base[f as usize];
        let syms = &idx.files[f as usize].facts.symbols;
        let mut any = false;
        for (i, sy) in syms.iter().enumerate().skip(1) {
            if sy.line <= *b && *a <= sy.end_line {
                // Keep the innermost symbols: skip containers of another hit.
                let inner = syms.iter().enumerate().any(|(j, c)| {
                    c.parent == i as u32 && c.line <= *b && *a <= c.end_line && j != i
                });
                if !inner {
                    touched.push(bse + i as u32);
                    any = true;
                }
            }
        }
        if !any {
            touched.push(bse);
        }
    }
    touched.sort_unstable();
    touched.dedup();
    other_files.sort();
    other_files.dedup();
    if touched.is_empty() && other_files.is_empty() {
        return format!("no changes against {base}\n");
    }
    let mut s = format!("changed against {base}: {} symbols\n", touched.len());
    let mut last = u32::MAX;
    for &id in &touched {
        let f = idx.file_of[id as usize];
        if f != last {
            let _ = writeln!(s, "{}", idx.files[f as usize].path);
            last = f;
        }
        let sy = idx.sym(id);
        if sy.kind == SymKind::File {
            let _ = writeln!(s, "  (file-level code)");
        } else {
            let _ = writeln!(
                s,
                "  {} {}:{}  <-{}",
                sy.kind.name(),
                idx.qualified(id),
                sy.line,
                idx.in_degree(id)
            );
        }
    }
    if !other_files.is_empty() {
        let _ = writeln!(s, "not indexed: {}", other_files.join(", "));
    }
    let dep = dependents(idx, &touched, o.depth.max(2));
    let code: Vec<&(u32, usize)> = dep
        .iter()
        .filter(|(id, _)| !is_test(idx, *id) && !touched.contains(id))
        .collect();
    let files: FxHashSet<u32> = code
        .iter()
        .map(|(id, _)| idx.file_of[*id as usize])
        .collect();
    let _ = writeln!(
        s,
        "affects {} other symbols in {} files:",
        code.len(),
        files.len()
    );
    let mut fl: Vec<&str> = files
        .iter()
        .map(|f| idx.files[*f as usize].path.as_ref())
        .collect();
    fl.sort_unstable();
    for p in fl.iter().take(o.limit.max(40)) {
        let _ = writeln!(s, "  {p}");
    }
    let mut tests: Vec<&(u32, usize)> = dep
        .iter()
        .filter(|(id, _)| is_test_case(idx, *id))
        .collect();
    tests.sort_by_key(|x| (x.1, x.0));
    if !tests.is_empty() {
        let tf: FxHashSet<&str> = tests
            .iter()
            .map(|(id, _)| idx.file(*id).path.as_ref())
            .collect();
        let mut tf: Vec<&str> = tf.into_iter().collect();
        tf.sort_unstable();
        let _ = writeln!(s, "tests to run ({} in {} files):", tests.len(), tf.len());
        for p in tf.iter().take(40) {
            let _ = writeln!(s, "  {p}");
        }
    }
    s
}

pub fn stats(idx: &Index) -> String {
    let mut by_kind: FxHashMap<&str, usize> = FxHashMap::default();
    for id in 0..idx.sym_count() as u32 {
        *by_kind.entry(idx.sym(id).kind.name()).or_default() += 1;
    }
    let mut kv: Vec<(&str, usize)> = by_kind.into_iter().collect();
    kv.sort_by_key(|x| std::cmp::Reverse(x.1));
    let mut by_edge: FxHashMap<&str, (usize, usize)> = FxHashMap::default();
    for e in &idx.edges {
        let x = by_edge.entry(e.kind.name()).or_default();
        x.0 += 1;
        x.1 += (e.conf >= 2) as usize;
    }
    let mut ev: Vec<(&str, (usize, usize))> = by_edge.into_iter().collect();
    ev.sort_by_key(|x| std::cmp::Reverse(x.1.0));
    let mut s = format!(
        "files {}  symbols {}  edges {}  unresolved refs {}\n",
        idx.files.len(),
        idx.sym_count(),
        idx.edges.len(),
        idx.unresolved
    );
    let _ = writeln!(
        s,
        "symbols: {}",
        kv.iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        s,
        "edges: {}",
        ev.iter()
            .map(|(k, (n, c))| format!(
                "{k} {n} ({}% confident)",
                if *n > 0 { c * 100 / n } else { 0 }
            ))
            .collect::<Vec<_>>()
            .join(", ")
    );
    s
}
