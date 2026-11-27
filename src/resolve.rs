//! Links reference sites to definitions and imports to files.
//!
//! Resolution is name based with scoring: lexical scope, explicit imports,
//! receiver/qualifier, package and finally repo-wide uniqueness. Every edge
//! carries a confidence so queries can separate exact links from guesses.

use crate::model::*;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

pub struct Resolved {
    pub edges: Vec<Edge>,
    pub by_name: Vec<u32>,
    pub unresolved: u64,
}

struct Ctx<'a> {
    files: &'a [FileRec],
    base: Vec<u32>,
    file_of: &'a [u32],
    by_name: &'a [u32],
    name_map: FxHashMap<&'a str, (u32, u32)>,
    by_path: FxHashMap<&'a str, u32>,
    by_stem: FxHashMap<&'a str, Vec<u32>>,
    by_dir: FxHashMap<&'a str, Vec<u32>>,
    dirs_by_last: FxHashMap<&'a str, Vec<&'a str>>,
    /// Type name -> names of the types it extends or implements.
    bases: FxHashMap<&'a str, Vec<&'a str>>,
    /// Rust crate name (underscored) -> its `src` directory.
    crate_src: FxHashMap<String, &'a str>,
}

#[derive(Default)]
struct FileCtx<'a> {
    /// Files this file imports, sorted.
    imported: Vec<u32>,
    /// Files whose names are in scope unqualified (glob imports, includes), sorted.
    globbed: Vec<u32>,
    /// Files reachable through one more hop from the globbed ones, sorted.
    reach2: Vec<u32>,
    /// Local name -> (original name, defining file if it is in the repo).
    names: FxHashMap<&'a str, (&'a str, Option<u32>)>,
    /// Module alias -> files of that module.
    modules: FxHashMap<&'a str, Vec<u32>>,
    /// Per import: files it resolved to.
    targets: Vec<Vec<u32>>,
}

fn dir_of(path: &str) -> &str {
    path.rfind('/').map(|i| &path[..i]).unwrap_or("")
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn stem_of(path: &str) -> &str {
    let name = file_name(path);
    name.rfind('.').map(|i| &name[..i]).unwrap_or(name)
}

fn join_norm(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = if dir.is_empty() {
        Vec::new()
    } else {
        dir.split('/').collect()
    };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count()
}

fn last_seg(q: &str) -> &str {
    let q = q.rsplit("::").next().unwrap_or(q);
    let q = q.rsplit("->").next().unwrap_or(q);
    let q = q.rsplit('\\').next().unwrap_or(q);
    q.rsplit('.').next().unwrap_or(q)
}

/// `Self` as a field type means the owning type; borrow a name that lives long enough.
fn owner_static<'a>(_owner: &str, sy: &'a SymDef) -> &'a str {
    sy.ty.as_ref()
}

fn kind_ok(ref_kind: RefKind, k: SymKind) -> bool {
    use SymKind::*;
    if matches!(k, File | Impl) {
        return false;
    }
    match ref_kind {
        RefKind::Call => matches!(
            k,
            Function
                | Method
                | Constructor
                | Class
                | Struct
                | Macro
                | Variant
                | Variable
                | Constant
        ),
        RefKind::Macro => k == Macro,
        RefKind::New => matches!(
            k,
            Class | Struct | Interface | Enum | Union | TypeAlias | Function | Variant
        ),
        RefKind::Type | RefKind::Extends | RefKind::Implements => matches!(
            k,
            Class | Struct | Interface | Trait | Enum | Union | TypeAlias | Module | Namespace
        ),
        RefKind::Decorator => matches!(k, Function | Method | Class | Interface | Macro),
        RefKind::Use => !matches!(k, Constructor | Test),
        RefKind::Import => false,
    }
}

/// Method names so common in standard libraries that, on a receiver of unknown
/// type, a same-named method in the repo is almost never the target.
const STD_METHODS: &[&str] = &[
    "push",
    "pop",
    "len",
    "get",
    "set",
    "insert",
    "remove",
    "clone",
    "iter",
    "iter_mut",
    "map",
    "filter",
    "next",
    "unwrap",
    "expect",
    "to_string",
    "as_str",
    "as_ref",
    "as_mut",
    "contains",
    "extend",
    "join",
    "split",
    "trim",
    "is_empty",
    "find",
    "any",
    "all",
    "collect",
    "into",
    "keys",
    "values",
    "items",
    "append",
    "add",
    "format",
    "toString",
    "equals",
    "hashCode",
    "forEach",
    "then",
    "catch",
    "slice",
    "concat",
    "indexOf",
    "sort",
    "reverse",
    "first",
    "last",
    "take",
    "skip",
    "zip",
    "chain",
    "cloned",
    "copied",
    "is_some",
    "is_none",
    "ok",
    "err",
    "unwrap_or",
    "and_then",
    "or_else",
    "as_bytes",
    "chars",
    "bytes",
    "lines",
    "parse",
    "eq",
    "cmp",
    "hash",
    "fmt",
    "min",
    "max",
    "sum",
    "count",
    "length",
    "size",
    "has",
    "includes",
    "startsWith",
    "endsWith",
    "starts_with",
    "ends_with",
    "replace",
    "to_owned",
    "into_iter",
    "entry",
    "or_default",
    "push_str",
    "truncate",
    "clear",
    "retain",
    "dedup",
    "lock",
    "borrow",
    "strip",
    "lower",
    "upper",
    "each",
    "to_s",
    "to_a",
    "to_h",
    "to_sym",
    "to_i",
    "call",
    "send",
    "freeze",
    "dup",
    "merge",
    "fetch",
    "delete",
    "select",
    "reject",
    "raise",
    "puts",
    "inspect",
    "tap",
    "compact",
    "flatten",
    "uniq",
    "try",
    "apply",
    "bind",
    "empty?",
    "nil?",
    "present?",
    "blank?",
    "include?",
    "key?",
    "is_a?",
    "respond_to?",
    "each_with_index",
    "each_with_object",
    "getattr",
    "setattr",
    "isinstance",
    "encode",
    "decode",
    "update",
    "index",
    "substring",
    "charAt",
    "valueOf",
    "trim_start",
    "trim_end",
    "unwrap_or_default",
    "unwrap_or_else",
    "map_err",
    "ok_or",
    "ok_or_else",
    "is_ok",
    "is_err",
    "to_vec",
    "to_lowercase",
    "to_uppercase",
    "as_slice",
    "with_capacity",
];

/// Languages where a bare `foo()` can be a method of the enclosing type.
fn implicit_this(l: Lang) -> bool {
    matches!(
        l,
        Lang::Java
            | Lang::CSharp
            | Lang::C
            | Lang::Cpp
            | Lang::Ruby
            | Lang::Php
            | Lang::Kotlin
            | Lang::Swift
            | Lang::Scala
            | Lang::Dart
    )
}

/// Languages where every file of a module sees the others without importing them.
fn module_wide(l: Lang) -> bool {
    matches!(l, Lang::Swift)
}

/// Languages where files in one directory share a namespace.
fn dir_is_package(l: Lang) -> bool {
    matches!(
        l,
        Lang::Go | Lang::Java | Lang::CSharp | Lang::Php | Lang::Kotlin | Lang::Scala
    )
}

/// Languages where a name is only visible if imported or in the same module.
fn strict_scope(l: Lang) -> bool {
    matches!(
        l,
        Lang::Rust
            | Lang::Python
            | Lang::JavaScript
            | Lang::TypeScript
            | Lang::Tsx
            | Lang::Go
            | Lang::Dart
    )
}

impl<'a> Ctx<'a> {
    fn new(
        files: &'a [FileRec],
        by_name: &'a [u32],
        base: Vec<u32>,
        file_of: &'a [u32],
    ) -> Ctx<'a> {
        let mut by_path = FxHashMap::default();
        let mut by_stem: FxHashMap<&str, Vec<u32>> = FxHashMap::default();
        let mut by_dir: FxHashMap<&str, Vec<u32>> = FxHashMap::default();
        let mut dirs_by_last: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
        for (i, f) in files.iter().enumerate() {
            let path: &str = f.path.as_ref();
            by_path.insert(path, i as u32);
            by_stem.entry(stem_of(path)).or_default().push(i as u32);
            let dir = dir_of(path);
            let e = by_dir.entry(dir).or_default();
            if e.is_empty() {
                dirs_by_last.entry(file_name(dir)).or_default().push(dir);
            }
            e.push(i as u32);
        }
        let mut crate_src: FxHashMap<String, &str> = FxHashMap::default();
        for &d in by_dir.keys() {
            let Some(parent) = d.strip_suffix("/src") else {
                continue;
            };
            let name = file_name(parent);
            // Vendored crates are stored as `name-1.2.3`.
            let name = match name.rfind('-') {
                Some(i) if name[i + 1..].starts_with(|c: char| c.is_ascii_digit()) => &name[..i],
                _ => name,
            };
            crate_src.entry(name.replace('-', "_")).or_insert(d);
        }
        let mut bases: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
        for f in files {
            for r in &f.facts.refs {
                if matches!(r.kind, RefKind::Extends | RefKind::Implements) {
                    if let Some(from) = f.facts.symbols.get(r.from as usize) {
                        let e = bases.entry(from.name.as_ref()).or_default();
                        if !e.contains(&r.name.as_ref()) {
                            e.push(r.name.as_ref());
                        }
                    }
                }
            }
        }
        // Names shared by unrelated types (`T`, `Error`) collect too many bases to mean anything.
        bases.retain(|name, bs| bs.len() <= 24 && name.len() > 1);
        let mut name_map: FxHashMap<&str, (u32, u32)> = FxHashMap::default();
        let mut i = 0;
        let sym = |id: u32| -> &'a SymDef {
            let f = file_of[id as usize] as usize;
            &files[f].facts.symbols[(id - base[f]) as usize]
        };
        while i < by_name.len() {
            let name: &str = sym(by_name[i]).name.as_ref();
            let mut j = i + 1;
            while j < by_name.len() && sym(by_name[j]).name == name {
                j += 1;
            }
            name_map.insert(name, (i as u32, (j - i) as u32));
            i = j;
        }
        Ctx {
            files,
            base,
            file_of,
            by_name,
            name_map,
            by_path,
            by_stem,
            by_dir,
            dirs_by_last,
            bases,
            crate_src,
        }
    }

    /// The subset of `all` (sorted symbol ids) defined in the given files.
    fn in_files(&self, all: &[u32], files: &[u32], out: &mut Vec<u32>) {
        for &tf in files {
            let (lo, hi) = (self.base[tf as usize], self.base[tf as usize + 1]);
            let a = all.partition_point(|&id| id < lo);
            let b = all.partition_point(|&id| id < hi);
            out.extend_from_slice(&all[a..b]);
        }
    }

    /// True when type `ty` is `ancestor` or inherits from it (by name).
    fn is_a(&self, ty: &str, ancestor: &str) -> bool {
        if ty == ancestor {
            return true;
        }
        if !self.bases.contains_key(ty) {
            return false;
        }
        let mut stack: Vec<(&str, u8)> = vec![(ty, 0)];
        let mut seen: Vec<&str> = Vec::new();
        while let Some((t, d)) = stack.pop() {
            if d >= 5 || seen.len() >= 48 || seen.contains(&t) {
                continue;
            }
            seen.push(t);
            if let Some(bs) = self.bases.get(t) {
                for &b in bs {
                    if b == ancestor {
                        return true;
                    }
                    stack.push((b, d + 1));
                }
            }
        }
        false
    }

    /// Declared type of field `field` on type `owner` (or one of its bases).
    fn field_type(
        &self,
        owner: &str,
        field: &str,
        fam: u8,
        f: u32,
        fc: &FileCtx<'a>,
    ) -> Option<&'a str> {
        if owner.is_empty() {
            return None;
        }
        let all = self.cands(field);
        // Fields of the enclosing type live in this file or in an imported one.
        let narrowed: Vec<u32>;
        let list: &[u32] = if all.len() > 16 {
            let mut v = Vec::new();
            self.in_files(all, &[f], &mut v);
            self.in_files(all, &fc.imported, &mut v);
            narrowed = v;
            &narrowed
        } else {
            all
        };
        list.iter().find_map(|&c| {
            let cf = self.file_of(c);
            let sy = self.sym(c);
            let ok = matches!(
                sy.kind,
                SymKind::Field | SymKind::Property | SymKind::Variable | SymKind::Constant
            ) && !sy.ty.is_empty()
                && self.files[cf as usize].lang.family() == fam
                && self.is_a(owner, self.container(cf, sy));
            ok.then(|| {
                if sy.ty == "Self" {
                    owner_static(owner, sy)
                } else {
                    sy.ty.as_ref()
                }
            })
        })
    }

    /// Return type shared by every callable named `name`, if they agree.
    fn return_type(&self, name: &str, fam: u8) -> Option<&'a str> {
        let mut found: Option<&'a str> = None;
        let all = self.cands(name);
        if all.len() > 64 {
            return None;
        }
        for &c in all {
            let sy = self.sym(c);
            if !sy.kind.is_callable() || sy.ty.is_empty() {
                continue;
            }
            if self.files[self.file_of(c) as usize].lang.family() != fam {
                continue;
            }
            match found {
                None => found = Some(sy.ty.as_ref()),
                Some(t) if t == sy.ty => {}
                Some(_) => return None,
            }
        }
        found.filter(|t| *t != "Self")
    }

    fn file_of(&self, id: u32) -> u32 {
        self.file_of[id as usize]
    }

    fn sym(&self, id: u32) -> &'a SymDef {
        let f = self.file_of(id) as usize;
        &self.files[f].facts.symbols[(id - self.base[f]) as usize]
    }

    fn cands(&self, name: &str) -> &'a [u32] {
        match self.name_map.get(name) {
            Some(&(start, len)) => &self.by_name[start as usize..(start + len) as usize],
            None => &[],
        }
    }

    fn container(&self, f: u32, sy: &'a SymDef) -> &'a str {
        if sy.parent != NONE {
            let p = &self.files[f as usize].facts.symbols[sy.parent as usize];
            if p.kind != SymKind::File {
                return p.name.as_ref();
            }
        }
        last_seg(sy.scope.as_ref())
    }

    fn is_member(&self, f: u32, sy: &SymDef) -> bool {
        if sy.kind.is_member() || !sy.scope.is_empty() {
            return true;
        }
        sy.parent != NONE
            && self.files[f as usize].facts.symbols[sy.parent as usize]
                .kind
                .is_type()
    }

    // ------------------------------------------------------- file lookup

    fn try_paths(&self, base: &str, suffixes: &[&str]) -> Option<u32> {
        let mut buf = String::with_capacity(base.len() + 12);
        for suf in suffixes {
            buf.clear();
            buf.push_str(base);
            buf.push_str(suf);
            if let Some(&f) = self.by_path.get(buf.as_str()) {
                return Some(f);
            }
        }
        None
    }

    /// File whose extension-less path ends with `parts`, closest to `near`.
    fn find_suffix(&self, parts: &[&str], near: u32, strict_single: bool) -> Option<u32> {
        let last = parts.last()?;
        let cands = self.by_stem.get(last)?;
        let fam = self.files[near as usize].lang.family();
        let near_path: &str = self.files[near as usize].path.as_ref();
        let joined = parts.join("/");
        let mut best: Option<(usize, u32)> = None;
        let mut count = 0;
        for &c in cands {
            let f = &self.files[c as usize];
            if f.lang.family() != fam {
                continue;
            }
            let path: &str = f.path.as_ref();
            let noext = &path[..path.len() - (file_name(path).len() - stem_of(path).len())];
            let ok = noext == joined
                || (noext.ends_with(joined.as_str())
                    && noext.as_bytes()[noext.len() - joined.len() - 1] == b'/');
            if !ok {
                continue;
            }
            if strict_single && parts.len() == 1 {
                // A one-segment name only matches from an ancestor directory.
                let d = dir_of(path);
                if !(d.is_empty() || dir_of(near_path).starts_with(d)) {
                    continue;
                }
            }
            count += 1;
            let score = common_prefix(path, near_path);
            if best.is_none_or(|(s, _)| score > s) {
                best = Some((score, c));
            }
        }
        let _ = count;
        best.map(|(_, c)| c)
    }

    fn find_dir_suffix(&self, parts: &[&str], near: u32) -> Option<&'a str> {
        let last = parts.last()?;
        let dirs = self.dirs_by_last.get(last)?;
        let joined = parts.join("/");
        let near_path: &str = self.files[near as usize].path.as_ref();
        let mut best: Option<(usize, &str)> = None;
        let mut matches = 0;
        for &d in dirs {
            let ok = d == joined
                || (d.ends_with(joined.as_str())
                    && d.as_bytes()[d.len() - joined.len() - 1] == b'/');
            if !ok {
                continue;
            }
            matches += 1;
            let score = common_prefix(d, near_path);
            if best.is_none_or(|(s, _)| score > s) {
                best = Some((score, d));
            }
        }
        if parts.len() == 1 && matches > 1 {
            return None;
        }
        best.map(|(_, d)| d)
    }

    fn dir_files(&self, dir: &str, fam: u8) -> Vec<u32> {
        self.by_dir
            .get(dir)
            .map(|v| {
                v.iter()
                    .copied()
                    .filter(|&f| self.files[f as usize].lang.family() == fam)
                    .collect()
            })
            .unwrap_or_default()
    }

    // ----------------------------------------------------------- imports

    /// Returns the module's files and, per imported name, its own file if any.
    fn resolve_import(&self, f: u32, imp: &'a Import) -> (Vec<u32>, Vec<Option<u32>>) {
        let file = &self.files[f as usize];
        let path: &str = file.path.as_ref();
        let dir = dir_of(path);
        let module: &str = imp.module.as_ref();
        let fam = file.lang.family();
        let mut mods: Vec<u32> = Vec::new();
        let mut per_name: Vec<Option<u32>> = vec![None; imp.names.len()];
        match file.lang {
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => {
                const SUF: [&str; 14] = [
                    "",
                    ".ts",
                    ".tsx",
                    ".d.ts",
                    ".js",
                    ".jsx",
                    ".mjs",
                    ".cjs",
                    "/index.ts",
                    "/index.tsx",
                    "/index.js",
                    "/index.jsx",
                    "/index.mjs",
                    "/index.d.ts",
                ];
                let hit = if module.starts_with('.') {
                    let base = join_norm(dir, module);
                    self.try_paths(&base, &SUF).or_else(|| {
                        let stripped = base
                            .strip_suffix(".js")
                            .or_else(|| base.strip_suffix(".mjs"))
                            .or_else(|| base.strip_suffix(".jsx"))?;
                        self.try_paths(stripped, &SUF)
                    })
                } else {
                    let (aliased, rest) =
                        match module.strip_prefix("@/").or(module.strip_prefix("~/")) {
                            Some(r) => (true, r),
                            None => (false, module),
                        };
                    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
                    if parts.len() >= 2 || aliased {
                        let mut with_index = parts.clone();
                        with_index.push("index");
                        self.find_suffix(&parts, f, false)
                            .or_else(|| self.find_suffix(&with_index, f, false))
                    } else {
                        None
                    }
                };
                mods.extend(hit);
            }
            Lang::Python => {
                let dots = module.bytes().take_while(|&b| b == b'.').count();
                let rest: Vec<&str> = module[dots..]
                    .split('.')
                    .filter(|p| !p.is_empty())
                    .collect();
                if dots > 0 {
                    let mut base = dir.to_string();
                    for _ in 1..dots {
                        base = dir_of(&base).to_string();
                    }
                    let target = join_norm(&base, &rest.join("/"));
                    mods.extend(self.try_paths(&target, &[".py", "/__init__.py", ".pyi"]));
                    for (i, (name, _)) in imp.names.iter().enumerate() {
                        let sub = join_norm(&target, name);
                        per_name[i] = self.try_paths(&sub, &[".py", "/__init__.py"]);
                    }
                } else if !rest.is_empty() {
                    let mut init = rest.clone();
                    init.push("__init__");
                    mods.extend(
                        self.find_suffix(&rest, f, true)
                            .or_else(|| self.find_suffix(&init, f, true)),
                    );
                    for (i, (name, _)) in imp.names.iter().enumerate() {
                        if name.is_empty() {
                            continue;
                        }
                        let mut sub = rest.clone();
                        sub.push(name.as_ref());
                        per_name[i] = self.find_suffix(&sub, f, false);
                    }
                }
            }
            Lang::Rust => {
                let segs: Vec<&str> = module.split("::").filter(|p| !p.is_empty()).collect();
                let module_file = self.rust_path(f, &segs);
                for (i, (name, _)) in imp.names.iter().enumerate() {
                    let mut full = segs.clone();
                    full.push(name.as_ref());
                    per_name[i] = self.rust_path(f, &full).filter(|&x| Some(x) != module_file);
                }
                mods.extend(module_file);
            }
            Lang::Go => {
                let parts: Vec<&str> = module.split('/').filter(|p| !p.is_empty()).collect();
                for k in 0..parts.len() {
                    if let Some(d) = self.find_dir_suffix(&parts[k..], f) {
                        mods = self.dir_files(d, fam);
                        if !mods.is_empty() {
                            break;
                        }
                    }
                }
            }
            Lang::Java | Lang::Kotlin | Lang::Scala => {
                let parts: Vec<&str> = module.split('.').filter(|p| !p.is_empty()).collect();
                if imp.wildcard {
                    if let Some(d) = self.find_dir_suffix(&parts, f) {
                        mods = self.dir_files(d, fam);
                    }
                }
                for (i, (name, _)) in imp.names.iter().enumerate() {
                    let mut full = parts.clone();
                    full.push(name.as_ref());
                    per_name[i] = self.find_suffix(&full, f, false);
                }
                if per_name.iter().all(|x| x.is_none()) && !imp.wildcard {
                    // Static import: the module itself is the class.
                    mods.extend(self.find_suffix(&parts, f, false));
                    if mods.is_empty() && file.lang != Lang::Java {
                        if let Some(d) = self.find_dir_suffix(&parts, f) {
                            mods = self.dir_files(d, fam);
                        }
                    }
                }
            }
            Lang::CSharp => {
                for &c in self.cands(module) {
                    if self.sym(c).kind == SymKind::Namespace {
                        mods.push(self.file_of(c));
                    }
                }
            }
            Lang::C | Lang::Cpp => {
                let rel = join_norm(dir, module);
                match self.by_path.get(rel.as_str()) {
                    Some(&x) => mods.push(x),
                    None => {
                        let norm = join_norm("", module);
                        let near: &str = path;
                        let mut best: Option<(usize, u32)> = None;
                        if let Some(cands) = self.by_stem.get(stem_of(&norm)) {
                            for &c in cands {
                                let p: &str = self.files[c as usize].path.as_ref();
                                let ok = p == norm
                                    || (p.ends_with(norm.as_str())
                                        && p.as_bytes()[p.len() - norm.len() - 1] == b'/');
                                if ok {
                                    let sc = common_prefix(p, near);
                                    if best.is_none_or(|(s, _)| sc > s) {
                                        best = Some((sc, c));
                                    }
                                }
                            }
                        }
                        mods.extend(best.map(|(_, c)| c));
                    }
                }
            }
            Lang::Ruby => {
                if module.starts_with('.') {
                    let base = join_norm(dir, module);
                    mods.extend(self.try_paths(&base, &[".rb", ""]));
                } else {
                    let parts: Vec<&str> = module.split('/').filter(|p| !p.is_empty()).collect();
                    mods.extend(self.find_suffix(&parts, f, true));
                }
            }
            Lang::Php => {
                let parts: Vec<&str> = module.split('\\').filter(|p| !p.is_empty()).collect();
                for (i, (name, _)) in imp.names.iter().enumerate() {
                    let mut full = parts.clone();
                    if parts.last().map(|p| *p != name.as_ref()).unwrap_or(true) {
                        full.push(name.as_ref());
                    }
                    for k in 0..full.len() {
                        let hit = self.find_suffix(&full[k..], f, true);
                        if hit.is_some() {
                            per_name[i] = hit;
                            break;
                        }
                    }
                }
            }
            // Modules are build units, not files: nothing to map.
            Lang::Swift => {}
            Lang::Dart => {
                if let Some(rest) = module.strip_prefix("package:") {
                    // `package:name/a/b.dart` lives in `<name>/lib/a/b.dart`.
                    let tail = rest.split_once('/').map(|x| x.1).unwrap_or(rest);
                    let want = format!("lib/{tail}");
                    let mut best: Option<(usize, u32)> = None;
                    if let Some(cands) = self.by_stem.get(stem_of(tail)) {
                        for &c in cands {
                            let p: &str = self.files[c as usize].path.as_ref();
                            let ok = p == want
                                || p.ends_with(&format!("/{want}"))
                                || p.ends_with(&format!("/{tail}"));
                            if ok {
                                let sc = common_prefix(p, path);
                                if best.is_none_or(|(s, _)| sc > s) {
                                    best = Some((sc, c));
                                }
                            }
                        }
                    }
                    mods.extend(best.map(|(_, c)| c));
                } else if !module.contains(':') {
                    let rel = join_norm(dir, module);
                    mods.extend(self.by_path.get(rel.as_str()).copied());
                }
            }
            Lang::Lua => {
                let parts: Vec<&str> = module.split(['.', '/']).filter(|p| !p.is_empty()).collect();
                let mut init = parts.clone();
                init.push("init");
                mods.extend(
                    self.find_suffix(&parts, f, true)
                        .or_else(|| self.find_suffix(&init, f, true)),
                );
            }
            Lang::Bash => {
                let rel = join_norm(dir, module);
                match self.by_path.get(rel.as_str()) {
                    Some(&x) => mods.push(x),
                    None => {
                        let name = file_name(module);
                        let hits: Vec<u32> = self
                            .by_stem
                            .get(stem_of(name))
                            .into_iter()
                            .flatten()
                            .copied()
                            .filter(|&c| file_name(self.files[c as usize].path.as_ref()) == name)
                            .collect();
                        if hits.len() == 1 {
                            mods.push(hits[0]);
                        }
                    }
                }
            }
        }
        (mods, per_name)
    }

    /// Maps a Rust path (`crate::a::b`, `super::x`, `other_crate::y`) to a file.
    fn rust_path(&self, f: u32, segs: &[&str]) -> Option<u32> {
        let path: &str = self.files[f as usize].path.as_ref();
        let dir = dir_of(path);
        let fname = file_name(path);
        let crate_src: String = match path.rfind("/src/") {
            Some(i) => path[..i + 4].to_string(),
            None if path.starts_with("src/") => "src".to_string(),
            None => dir.to_string(),
        };
        let module_dir = if matches!(fname, "mod.rs" | "lib.rs" | "main.rs") {
            dir.to_string()
        } else {
            join_norm(dir, stem_of(path))
        };
        let module_file = |d: &str| -> Option<u32> {
            if d == crate_src {
                self.try_paths(d, &["/lib.rs", "/main.rs", "/mod.rs"])
            } else {
                self.try_paths(d, &[".rs", "/mod.rs", "/lib.rs", "/main.rs"])
            }
        };
        let descend = |base: &str, rest: &[&str]| -> Option<u32> {
            for k in (1..=rest.len()).rev() {
                let p = join_norm(base, &rest[..k].join("/"));
                if let Some(x) = self.try_paths(&p, &[".rs", "/mod.rs"]) {
                    return Some(x);
                }
            }
            module_file(base)
        };
        let first = *segs.first()?;
        match first {
            "std" | "core" | "alloc" => None,
            "crate" => descend(&crate_src, &segs[1..]),
            "self" => descend(&module_dir, &segs[1..]),
            "super" => {
                let mut base = module_dir.clone();
                let mut i = 0;
                while segs.get(i) == Some(&"super") {
                    base = dir_of(&base).to_string();
                    i += 1;
                }
                descend(&base, &segs[i..])
            }
            _ => {
                // A child module, a top-level module, or another workspace crate.
                for base in [&module_dir, &crate_src] {
                    for k in (1..=segs.len()).rev() {
                        let p = join_norm(base, &segs[..k].join("/"));
                        if let Some(x) = self.try_paths(&p, &[".rs", "/mod.rs"]) {
                            return Some(x);
                        }
                    }
                }
                self.crate_src
                    .get(first)
                    .and_then(|src| descend(src, &segs[1..]))
            }
        }
    }

    fn file_ctx(&self, f: u32) -> FileCtx<'a> {
        let file = &self.files[f as usize];
        let mut fc = FileCtx::default();
        for imp in &file.facts.imports {
            let (mods, per_name) = self.resolve_import(f, imp);
            let package_import = matches!(file.lang, Lang::Kotlin | Lang::Scala)
                && mods.len() > 1
                && per_name.iter().all(|x| x.is_none());
            let mut all = mods.clone();
            for (i, (name, alias)) in imp.names.iter().enumerate() {
                let local: &str = if alias.is_empty() {
                    name.as_ref()
                } else {
                    alias.as_ref()
                };
                if name.is_empty() {
                    if !local.is_empty() {
                        fc.modules.insert(local, mods.clone());
                    }
                    continue;
                }
                match per_name[i] {
                    Some(nf) => {
                        all.push(nf);
                        // The name may be a module itself (`from pkg import mod`).
                        fc.modules.insert(local, vec![nf]);
                        fc.names.insert(local, (name.as_ref(), Some(nf)));
                    }
                    // A top-level member of a package: any of its files may hold it.
                    None if package_import => {}
                    None => {
                        fc.names
                            .insert(local, (name.as_ref(), mods.first().copied()));
                    }
                }
            }
            if imp.names.is_empty() && !mods.is_empty() {
                let m: &str = imp.module.as_ref();
                let tail = m
                    .rsplit(['/', '.', ':', '\\'])
                    .find(|p| !p.is_empty())
                    .unwrap_or(m);
                // `foo.h` is addressed as `foo`.
                let tail = tail.split('.').next().unwrap_or(tail);
                fc.modules.insert(tail, mods.clone());
            }
            let brings_names = imp.wildcard
                || (imp.names.is_empty()
                    && matches!(
                        file.lang,
                        Lang::C | Lang::Cpp | Lang::Ruby | Lang::Dart | Lang::Bash
                    ))
                || package_import;
            if brings_names {
                fc.globbed.extend(mods.iter().copied());
            }
            // When every name is a module of its own, the parent module is not a dependency.
            if !imp.names.is_empty() && !imp.wildcard && per_name.iter().all(|x| x.is_some()) {
                all.retain(|x| per_name.contains(&Some(*x)));
            }
            all.sort_unstable();
            all.dedup();
            fc.imported.extend(all.iter().copied());
            fc.targets.push(all);
        }
        fc.imported.sort_unstable();
        fc.imported.dedup();
        fc.globbed.sort_unstable();
        fc.globbed.dedup();
        fc
    }

    // -------------------------------------------------------------- refs

    fn enclosing_type(&self, f: u32, from: u32) -> &'a str {
        let syms = &self.files[f as usize].facts.symbols;
        let mut cur = from;
        for _ in 0..12 {
            let Some(sy) = syms.get(cur as usize) else {
                break;
            };
            if sy.kind.is_type() {
                return sy.name.as_ref();
            }
            if !sy.scope.is_empty() {
                return last_seg(sy.scope.as_ref());
            }
            if sy.parent == NONE {
                break;
            }
            cur = sy.parent;
        }
        ""
    }

    fn resolve_ref(&self, f: u32, fcs: &[FileCtx<'a>], r: &'a RefSite, out: &mut Vec<(u32, u8)>) {
        out.clear();
        let fc = &fcs[f as usize];
        let file = &self.files[f as usize];
        let fam = file.lang.family();
        let path: &str = file.path.as_ref();
        let dir = dir_of(path);
        let from_gid = self.base[f as usize] + r.from;
        let encl = self.enclosing_type(f, r.from);

        // Turn value receivers into the type they are known to have.
        let mut qual: &str = r.qual.as_ref();
        let mut typed = false;
        if let Some(fname) = qual.strip_prefix("ret:") {
            match self.return_type(fname, fam) {
                Some(t) => {
                    qual = t;
                    typed = true;
                }
                None => qual = "?",
            }
        } else if let Some(field) = ["self.", "this.", "this->", "@"]
            .iter()
            .find_map(|p| qual.strip_prefix(p))
        {
            if field.chars().all(|c| c.is_alphanumeric() || c == '_') {
                match self.field_type(encl, field, fam, f, fc) {
                    Some(t) => {
                        qual = t;
                        typed = true;
                    }
                    None => qual = "?",
                }
            }
        } else if !qual.is_empty()
            && qual != "?"
            && qual.chars().all(|c| c.is_alphanumeric() || c == '_')
            && qual.chars().next().is_some_and(|c| !c.is_uppercase())
            && !fc.modules.contains_key(qual)
        {
            if let Some(t) = self.field_type(encl, qual, fam, f, fc) {
                qual = t;
                typed = true;
            }
        }

        let mut name: &str = r.name.as_ref();
        let mut explicit: Option<Option<u32>> = None;
        if qual.is_empty() {
            if let Some(&(orig, target)) = fc.names.get(name) {
                if target.is_none() {
                    return; // imported from outside the repo
                }
                name = orig;
                explicit = Some(target);
            }
        }
        let all = self.cands(name);
        if all.is_empty() {
            return;
        }

        let q_self = matches!(qual, "self" | "this" | "Self" | "cls" | "super" | "base");
        let q_unknown = qual == "?";
        let q_last = if qual.is_empty() || q_self || q_unknown {
            ""
        } else {
            last_seg(qual)
        };
        let implicit = implicit_this(file.lang);
        let package = dir_is_package(file.lang);
        // Linking by method name alone is pointless for names every library has.
        let by_name_ok = !STD_METHODS.contains(&name);
        // `Foo::bar` / `Foo.bar` names a type or module, never a value receiver.
        let q_static = typed
            || qual.contains("::")
            || qual.contains('\\')
            || q_last.chars().next().is_some_and(|c| c.is_uppercase());

        // Very common names: only look where the name could plausibly come from.
        let narrowed: Vec<u32>;
        let cands: &[u32] = if all.len() > 48 {
            let mut files: Vec<u32> = Vec::with_capacity(fc.imported.len() + 8);
            files.push(f);
            files.extend(fc.imported.iter().copied());
            files.extend(self.by_dir.get(dir).into_iter().flatten().copied());
            if let Some(m) = fc.modules.get(q_last) {
                files.extend(m.iter().copied());
            }
            if !q_last.is_empty() {
                let types = self.cands(q_last);
                if types.len() <= 8 {
                    files.extend(types.iter().map(|&t| self.file_of(t)));
                }
            }
            files.sort_unstable();
            files.dedup();
            let mut v = Vec::new();
            self.in_files(all, &files, &mut v);
            narrowed = v;
            &narrowed
        } else {
            all
        };

        let mut scored: Vec<(i32, u32)> = Vec::with_capacity(cands.len().min(16));
        let mut best = 0;
        for &c in cands {
            let cf = self.file_of(c);
            let cfile = &self.files[cf as usize];
            if cfile.lang.family() != fam {
                continue;
            }
            let sy = &cfile.facts.symbols[(c - self.base[cf as usize]) as usize];
            if !kind_ok(r.kind, sy.kind) {
                continue;
            }
            if c == from_gid && r.kind != RefKind::Call {
                continue;
            }
            let cpath: &str = cfile.path.as_ref();
            let same_file = cf == f;
            let imported = fc.imported.binary_search(&cf).is_ok();
            let same_dir = dir_of(cpath) == dir;
            let near = if same_file {
                15
            } else if imported {
                10
            } else if same_dir {
                5
            } else {
                0
            };
            let cont = self.container(cf, sy);
            let member = self.is_member(cf, sy);
            let score = if q_self {
                if !encl.is_empty() && cont == encl {
                    100 + near
                } else if member && !encl.is_empty() && !cont.is_empty() && self.is_a(encl, cont) {
                    92
                } else if member {
                    30 + near
                } else {
                    0
                }
            } else if q_unknown {
                if member && by_name_ok { 20 + near } else { 0 }
            } else if !q_last.is_empty() {
                if !cont.is_empty() && cont == q_last {
                    90 + near
                } else if member && !cont.is_empty() && self.is_a(q_last, cont) {
                    86
                } else if !member && fc.modules.get(q_last).is_some_and(|m| m.contains(&cf)) {
                    95
                } else if !member
                    && (stem_of(cpath) == q_last || file_name(dir_of(cpath)) == q_last)
                {
                    70 + near
                } else if member && r.kind != RefKind::Use && !q_static && by_name_ok {
                    20 + near
                } else {
                    0
                }
            } else if member {
                if !encl.is_empty() && cont == encl && (implicit || sy.kind == SymKind::Variant) {
                    85
                } else if implicit && r.kind == RefKind::Call {
                    15 + near
                } else {
                    0
                }
            } else {
                match explicit {
                    Some(Some(tf)) if tf == cf => 95,
                    // Re-exported through the file it was imported from.
                    Some(Some(tf)) if fcs[tf as usize].imported.binary_search(&cf).is_ok() => 88,
                    Some(_) => 10,
                    None if same_file => 80,
                    None if fc.globbed.binary_search(&cf).is_ok() => 60,
                    None if fc.reach2.binary_search(&cf).is_ok() => 50,
                    None if same_dir && package => 45,
                    // Same module: approximated by sharing the top-level directory.
                    None if module_wide(file.lang)
                        && cpath.split('/').next() == path.split('/').next() =>
                    {
                        42
                    }
                    None => 10,
                }
            };
            if score > 0 {
                best = best.max(score);
                scored.push((score, c));
            }
        }
        if best == 0 {
            return;
        }
        let winners = scored.iter().filter(|(s, _)| *s == best).count();
        let conf = if best >= 80 {
            3
        } else if best >= 40 {
            2
        } else {
            1
        };
        let accept = match conf {
            3 => winners <= 8,
            2 => winners <= 4,
            _ if best > 10 => r.kind != RefKind::Use && winners <= 3,
            _ => {
                // Unique in the whole repo, where the language allows unqualified reach.
                let distinctive =
                    name.len() >= 4 && name.chars().any(|c| c.is_uppercase() || c == '_');
                winners == 1
                    && (!qual.is_empty() || !strict_scope(file.lang))
                    && (r.kind != RefKind::Use || distinctive)
            }
        };
        if !accept {
            return;
        }
        for &(sc, c) in &scored {
            if sc == best {
                out.push((c, conf));
            }
        }
        // C-family: an edge to a prototype also reaches its definition.
        if fam == Lang::C.family() {
            let n = out.len();
            for i in 0..n {
                let (c, conf) = out[i];
                let cf = self.file_of(c);
                let sy = self.sym(c);
                if sy.flags & flags::DECL == 0 {
                    continue;
                }
                let cont = self.container(cf, sy);
                let mut defs = all.iter().copied().filter(|&d| {
                    let df = self.file_of(d);
                    let ds = self.sym(d);
                    ds.flags & flags::DECL == 0
                        && ds.kind == sy.kind
                        && self.files[df as usize].lang.family() == fam
                        && self.container(df, ds) == cont
                });
                if let (Some(d), None) = (defs.next(), defs.next()) {
                    if !out.iter().any(|(x, _)| *x == d) {
                        out.push((d, conf));
                    }
                }
            }
        }
    }
}

pub fn resolve(files: &mut [FileRec]) -> Resolved {
    let trace = std::env::var_os("GRAPHINHO_TRACE").is_some();
    let mut clock = std::time::Instant::now();
    let mut lap = |what: &str| {
        if trace {
            eprintln!("resolve: {what} {}ms", clock.elapsed().as_millis());
        }
        clock = std::time::Instant::now();
    };
    let mut base = Vec::with_capacity(files.len() + 1);
    let mut total = 0u32;
    for f in files.iter() {
        base.push(total);
        total += f.facts.symbols.len() as u32;
    }
    base.push(total);

    let mut file_of = vec![0u32; total as usize];
    for (fi, f) in files.iter().enumerate() {
        let b = base[fi] as usize;
        file_of[b..b + f.facts.symbols.len()].fill(fi as u32);
    }
    let mut by_name: Vec<u32> = (0..total).collect();
    {
        let files_ref: &[FileRec] = files;
        let name_of = |id: u32| -> &str {
            let f = file_of[id as usize] as usize;
            files_ref[f].facts.symbols[(id - base[f]) as usize]
                .name
                .as_ref()
        };
        by_name.par_sort_unstable_by(|&a, &b| name_of(a).cmp(name_of(b)).then(a.cmp(&b)));
    }

    lap("sort names");
    let (per_file, internal): (Vec<(Vec<Edge>, u64)>, Vec<Vec<bool>>) = {
        let ctx = Ctx::new(files, &by_name, base.clone(), &file_of);
        lap("tables");
        let mut fcs: Vec<FileCtx> = (0..files.len() as u32)
            .into_par_iter()
            .map(|f| ctx.file_ctx(f))
            .collect();
        lap("imports");
        // One extra hop through barrel files and glob re-exports.
        let reach: Vec<Vec<u32>> = fcs
            .par_iter()
            .map(|fc| {
                let mut set: FxHashSet<u32> = FxHashSet::default();
                for &i in &fc.globbed {
                    for &j in &fcs[i as usize].imported {
                        set.insert(j);
                    }
                }
                let mut v: Vec<u32> = set.into_iter().collect();
                v.sort_unstable();
                v
            })
            .collect();
        for (fc, r) in fcs.iter_mut().zip(reach) {
            fc.reach2 = r;
        }
        let internal: Vec<Vec<bool>> = fcs
            .iter()
            .map(|fc| fc.targets.iter().map(|t| !t.is_empty()).collect())
            .collect();
        let per_file = (0..files.len() as u32)
            .into_par_iter()
            .map(|f| {
                let file = &ctx.files[f as usize];
                let fc = &fcs[f as usize];
                let fcs = &fcs[..];
                let b = ctx.base[f as usize];
                let mut edges: Vec<Edge> = Vec::with_capacity(file.facts.refs.len());
                let mut unresolved = 0u64;
                for (imp, targets) in file.facts.imports.iter().zip(&fc.targets) {
                    for &t in targets {
                        if t != f {
                            edges.push(Edge {
                                from: b,
                                to: ctx.base[t as usize],
                                line: imp.line,
                                kind: RefKind::Import,
                                conf: 3,
                            });
                        }
                    }
                }
                let mut out = Vec::new();
                for r in &file.facts.refs {
                    ctx.resolve_ref(f, fcs, r, &mut out);
                    if out.is_empty() {
                        if r.kind != RefKind::Use {
                            unresolved += 1;
                        }
                        continue;
                    }
                    for &(to, conf) in &out {
                        edges.push(Edge {
                            from: b + r.from,
                            to,
                            line: r.line,
                            kind: r.kind,
                            conf,
                        });
                    }
                }
                edges.sort_unstable_by_key(|e| (e.from, e.line, e.to, e.kind as u8));
                edges.dedup_by_key(|e| (e.from, e.line, e.to, e.kind as u8));
                (edges, unresolved)
            })
            .collect();
        lap("refs");
        (per_file, internal)
    };

    for (file, flags) in files.iter_mut().zip(internal) {
        for (imp, int) in file.facts.imports.iter_mut().zip(flags) {
            imp.internal = int;
        }
    }
    let mut edges = Vec::with_capacity(per_file.iter().map(|(e, _)| e.len()).sum());
    let mut unresolved = 0;
    for (e, u) in per_file {
        edges.extend(e);
        unresolved += u;
    }
    Resolved {
        edges,
        by_name,
        unresolved,
    }
}
