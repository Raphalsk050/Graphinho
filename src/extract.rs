//! Turns one source file into `FileFacts`: symbols, reference sites, imports.
//!
//! Purely per-file and side-effect free, so files are extracted in parallel
//! and the result is cached until the file changes.

use crate::lang::{self, Role, Sp};
use crate::model::*;
use rustc_hash::{FxHashSet, FxHasher};
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use tree_sitter::{Node, Parser};

const SIG_CAP: usize = 220;
const DOC_CAP: usize = 320;

const NAME_FIELDS: [&str; 5] = ["name", "field", "property", "attribute", "method"];
#[path = "extract_more.rs"]
mod more;

const OBJ_FIELDS: [&str; 11] = [
    "table",
    "object",
    "value",
    "operand",
    "argument",
    "expression",
    "path",
    "scope",
    "receiver",
    "package",
    "qualifier",
];
const WRAP_FIELDS: [&str; 3] = ["function", "type", "constructor"];
/// Generic containers that are transparent for method calls on their content.
const WRAPPERS: [&str; 24] = [
    "Box",
    "Arc",
    "Rc",
    "Option",
    "RefCell",
    "Mutex",
    "RwLock",
    "Cell",
    "Pin",
    "Promise",
    "Optional",
    "Readonly",
    "Partial",
    "Awaited",
    "unique_ptr",
    "shared_ptr",
    "Ref",
    "RefMut",
    "Result",
    "Task",
    "Future",
    "Weak",
    "OnceCell",
    "OnceLock",
];

/// Reduces a type expression to the name of the type that receives method calls.
pub fn type_from_text(text: &str) -> String {
    let mut t = text.trim();
    for _ in 0..6 {
        loop {
            let before = t;
            t = t.trim_start_matches(|c: char| {
                matches!(c, '&' | '*' | '?' | ':' | '(' | ' ' | '"' | '\\' | '\n')
            });
            if let Some(rest) = t.strip_prefix('\'') {
                // Rust lifetime
                t = rest.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
            }
            for kw in [
                "mut ",
                "const ",
                "dyn ",
                "impl ",
                "struct ",
                "class ",
                "enum ",
                "readonly ",
                "final ",
                "volatile ",
                "static ",
                "unsigned ",
                "typename ",
            ] {
                if let Some(rest) = t.strip_prefix(kw) {
                    t = rest;
                }
            }
            if t == before {
                break;
            }
        }
        let end = t
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | ':' | '.' | '\\' | '$')))
            .unwrap_or(t.len());
        let path = t[..end].trim_end_matches([':', '.']);
        let name = path
            .rsplit("::")
            .next()
            .unwrap_or(path)
            .rsplit(['.', '\\'])
            .next()
            .unwrap_or(path);
        let rest = &t[end..];
        if WRAPPERS.contains(&name) && (rest.starts_with('<') || rest.starts_with('[')) {
            t = &rest[1..];
            continue;
        }
        if !is_ident_start(name) {
            return String::new();
        }
        return name.to_string();
    }
    String::new()
}

thread_local! {
    static PARSERS: RefCell<Vec<Option<Parser>>> = RefCell::new((0..LANG_COUNT).map(|_| None).collect());
}

pub fn extract(path: &str, lang: Lang, src: &str) -> (FileFacts, u32) {
    let table = lang::table(lang);
    let tree = PARSERS.with(|p| {
        let mut p = p.borrow_mut();
        let slot = &mut p[lang as usize];
        if slot.is_none() {
            let mut parser = Parser::new();
            parser
                .set_language(&table.language)
                .expect("grammar ABI mismatch");
            *slot = Some(parser);
        }
        slot.as_mut().unwrap().parse(src, Option::None)
    });
    let lines = src.as_bytes().iter().filter(|&&b| b == b'\n').count() as u32 + 1;
    let file_test = lang::is_test_path(path);
    let file_name = path.rsplit('/').next().unwrap_or(path);
    let mut ex = Extractor {
        src,
        lang,
        roles: &table.roles,
        out: FileFacts::default(),
        cur: 0,
        skip: usize::MAX,
        file_test,
        seen_use: FxHashSet::default(),
        env: Vec::new(),
        inline_sig: usize::MAX,
    };
    ex.out.symbols.push(SymDef {
        name: s(file_name),
        kind: SymKind::File,
        parent: NONE,
        scope: EMPTY,
        line: 1,
        end_line: lines,
        sig: EMPTY,
        doc: EMPTY,
        ty: EMPTY,
        flags: if file_test { flags::TEST } else { 0 },
    });
    if let Some(tree) = &tree {
        let root = tree.root_node();
        let doc = ex.file_doc(root);
        ex.out.symbols[0].doc = doc;
        ex.visit(root);
    }
    (ex.out, lines)
}

pub(crate) struct Extractor<'a> {
    src: &'a str,
    lang: Lang,
    roles: &'static [Role],
    out: FileFacts,
    /// Local index of the symbol currently being walked.
    cur: u32,
    /// Node id that must not be visited (the name of the current definition).
    skip: usize,
    file_test: bool,
    seen_use: FxHashSet<(u32, u64)>,
    /// Dart: the signature node already consumed by its enclosing declaration.
    inline_sig: usize,
    /// Known types of names in scope: `(name, type)`, innermost last.
    env: Vec<(String, String)>,
}

fn is_ident_start(t: &str) -> bool {
    t.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '$' | '~' | '@'))
}

pub(crate) fn collapse(text: &str, cap: usize) -> String {
    let mut out = String::with_capacity(text.len().min(cap + 4));
    let mut space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(ch);
        if out.len() >= cap {
            out.push_str("..");
            break;
        }
    }
    out
}

pub(crate) fn unquote(t: &str) -> &str {
    let t = t.trim();
    let t = t
        .trim_start_matches(|c| matches!(c, 'r' | 'b' | 'f' | 'u' | 'R' | 'B' | 'F' | 'U'))
        .trim();
    for q in ["\"\"\"", "'''", "\"", "'", "`"] {
        if t.len() >= 2 * q.len() && t.starts_with(q) && t.ends_with(q) {
            return &t[q.len()..t.len() - q.len()];
        }
    }
    if t.starts_with('<') && t.ends_with('>') && t.len() >= 2 {
        return &t[1..t.len() - 1];
    }
    t
}

fn strip_tags(l: &str) -> String {
    let mut out = String::with_capacity(l.len());
    let mut depth = 0;
    for ch in l.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn clean_doc(raw: &[&str]) -> String {
    let mut out = String::new();
    'outer: for block in raw {
        for line in block.lines() {
            let mut l = line.trim();
            if l.starts_with("#!") {
                continue; // shebang
            }
            for p in ["///", "//!", "//", "/**", "/*!", "/*", "#", "---", "--"] {
                if let Some(rest) = l.strip_prefix(p) {
                    l = rest;
                    break;
                }
            }
            let l = l.trim_end_matches("*/").trim();
            let l = l.strip_prefix('*').unwrap_or(l).trim();
            let stripped;
            let l = if l.contains('<') && l.contains('>') {
                stripped = strip_tags(l);
                stripped.trim()
            } else {
                l
            };
            if l.is_empty() {
                if out.is_empty() {
                    continue;
                }
                break 'outer;
            }
            if l.chars().all(|c| !c.is_alphanumeric()) {
                continue;
            }
            // Editor and tool directives are not documentation.
            const NOISE: [&str; 10] = [
                "frozen_string_literal",
                ":markup:",
                "-*-",
                "coding:",
                "eslint-",
                "@ts-",
                "pragma",
                "nolint",
                "noqa",
                "clang-format",
            ];
            if l.starts_with('!') || NOISE.iter().any(|p| l.contains(p)) {
                continue;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(l);
            if out.len() >= DOC_CAP {
                break 'outer;
            }
        }
    }
    if out.len() > DOC_CAP {
        let mut cut = DOC_CAP;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("..");
    }
    out
}

impl<'a> Extractor<'a> {
    fn text(&self, n: Node<'a>) -> &'a str {
        self.src.get(n.byte_range()).unwrap_or("")
    }

    fn role(&self, n: Node<'a>) -> Role {
        self.roles
            .get(n.kind_id() as usize)
            .copied()
            .unwrap_or(Role::None)
    }

    fn line(n: Node<'a>) -> u32 {
        n.start_position().row as u32 + 1
    }

    fn cur_kind(&self) -> SymKind {
        self.out.symbols[self.cur as usize].kind
    }

    // ---------------------------------------------------------------- walk

    fn visit(&mut self, n: Node<'a>) {
        if n.id() == self.skip {
            return;
        }
        match self.role(n) {
            Role::None => self.children(n),
            Role::Skip | Role::Comment => {}
            Role::Def(kind) => self.def(n, kind),
            Role::Record(kind) => self.record(n, kind),
            Role::Call => self.call(n, RefKind::Call),
            Role::New => self.call(n, RefKind::New),
            Role::Decorator => self.call(n, RefKind::Decorator),
            Role::Heritage(kind) => self.heritage(n, kind, true),
            Role::Scoped(kind) => self.member(n, kind),
            Role::Member => self.member(n, RefKind::Use),
            Role::TypeIdent => {
                let t = self.text(n);
                self.add_ref(t, EMPTY, RefKind::Type, Self::line(n));
            }
            Role::Ident => {
                let t = self.text(n);
                self.add_ref(t, EMPTY, RefKind::Use, Self::line(n));
            }
            Role::Bind => {
                self.bind(n);
                self.children(n);
            }
            Role::Sp(sp) => self.special(n, sp),
        }
    }

    fn children(&mut self, n: Node<'a>) {
        if n.child_count() == 0 {
            return;
        }
        let mut c = n.walk();
        if c.goto_first_child() {
            loop {
                self.visit(c.node());
                if !c.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    /// Walks the body of definition `idx`, attributing everything inside to it.
    fn enter(&mut self, idx: u32, n: Node<'a>, skip: usize) {
        let kind = self.out.symbols[idx as usize].kind;
        let (prev, prev_skip) = (self.cur, self.skip);
        let env_len = self.env.len();
        self.cur = idx;
        self.skip = skip;
        let mut c = n.walk();
        if c.goto_first_child() {
            loop {
                let ch = c.node();
                match c.field_name() {
                    Some("superclasses") | Some("superclass") => {
                        self.heritage(ch, RefKind::Extends, true)
                    }
                    Some("interfaces") => self.heritage(ch, RefKind::Implements, true),
                    Some("bounds") if kind == SymKind::Trait => {
                        self.heritage(ch, RefKind::Extends, true)
                    }
                    _ => self.visit(ch),
                }
                if !c.goto_next_sibling() {
                    break;
                }
            }
        }
        self.cur = prev;
        self.skip = prev_skip;
        self.env.truncate(env_len);
    }

    // --------------------------------------------------------------- types

    /// Records the type of a parameter or local so calls on it can be resolved.
    fn bind(&mut self, n: Node<'a>) {
        let mut target = n
            .child_by_field_name("pattern")
            .or_else(|| n.child_by_field_name("name"))
            .or_else(|| n.child_by_field_name("declarator"))
            .or_else(|| n.child_by_field_name("left"));
        if target.is_none() {
            // C#: `variable_declaration` holds its declarators as plain children.
            let mut c = n.walk();
            target = n
                .named_children(&mut c)
                .find(|ch| ch.kind() == "variable_declarator");
        }
        let Some(mut name_node) = target else {
            return;
        };
        let mut value = n
            .child_by_field_name("value")
            .or_else(|| n.child_by_field_name("right"));
        for _ in 0..4 {
            match name_node.kind() {
                "variable_declarator" | "init_declarator" => {
                    if value.is_none() {
                        value = name_node.child_by_field_name("value").or_else(|| {
                            let last = name_node.named_child_count().checked_sub(1)?;
                            name_node.named_child(last as u32).filter(|_| last > 0)
                        });
                    }
                    let Some(inner) = name_node
                        .child_by_field_name("name")
                        .or_else(|| name_node.child_by_field_name("declarator"))
                        .or_else(|| name_node.named_child(0))
                    else {
                        return;
                    };
                    name_node = inner;
                }
                "mut_pattern"
                | "pointer_declarator"
                | "reference_declarator"
                | "expression_list" => {
                    if name_node.named_child_count() != 1 {
                        return;
                    }
                    name_node = name_node.named_child(0).unwrap();
                }
                _ => break,
            }
        }
        if name_node.child_count() != 0 && name_node.kind() != "variable_name" {
            return;
        }
        let name = self.text(name_node).trim_start_matches('$');
        if name.is_empty() || !is_ident_start(name) {
            return;
        }
        let mut ty = n
            .child_by_field_name("type")
            .map(|t| type_from_text(self.text(t)))
            .unwrap_or_default();
        if ty.is_empty() || matches!(ty.as_str(), "var" | "auto" | "let" | "val" | "const") {
            ty = value.map(|v| self.type_of_value(v)).unwrap_or_default();
        }
        if ty.is_empty() {
            return;
        }
        // TypeScript parameter properties declare a field on the class.
        if self.cur_kind() == SymKind::Constructor && n.kind() == "required_parameter" {
            let mut c = n.walk();
            let is_prop = n
                .children(&mut c)
                .any(|ch| matches!(ch.kind(), "accessibility_modifier" | "readonly"));
            let class = self.out.symbols[self.cur as usize].parent;
            if is_prop && class != NONE {
                let sig = collapse(self.text(n), 100);
                let prev = self.cur;
                self.cur = class;
                let idx = self.push(n, name, SymKind::Field, EMPTY, Some(sig), 0);
                self.out.symbols[idx as usize].ty = s(&ty);
                self.cur = prev;
            }
        }
        self.env.push((name.to_string(), ty));
    }

    /// Best guess at the type an expression evaluates to, or `""`.
    fn type_of_value(&self, v: Node<'a>) -> String {
        let mut v = v;
        for _ in 0..4 {
            match v.kind() {
                "try_expression"
                | "await_expression"
                | "parenthesized_expression"
                | "unary_expression"
                | "reference_expression"
                | "expression_list"
                | "pointer_expression" => match v.named_child(0) {
                    Some(inner) => v = inner,
                    Option::None => return String::new(),
                },
                _ => break,
            }
        }
        match self.role(v) {
            Role::New => {
                let target = v
                    .child_by_field_name("constructor")
                    .or_else(|| v.child_by_field_name("type"))
                    .or_else(|| v.child_by_field_name("name"))
                    .or_else(|| v.named_child(0));
                target
                    .and_then(|t| self.callee(t))
                    .map(|(nm, _)| self.text(nm).to_string())
                    .unwrap_or_default()
            }
            Role::Call
            | Role::Sp(Sp::JsCall)
            | Role::Sp(Sp::RubyCall)
            | Role::Sp(Sp::ScalaCall)
            | Role::Sp(Sp::DartCall)
            | Role::Sp(Sp::LuaCall) => {
                let f = v.child_by_field_name("function").unwrap_or(v);
                let Some((nm, qual)) = self.callee(f) else {
                    return String::new();
                };
                let name = self.text(nm);
                let upper = |x: &str| x.chars().next().is_some_and(|c| c.is_uppercase());
                if qual.is_empty() {
                    if upper(name) {
                        name.to_string()
                    } else {
                        format!("ret:{name}")
                    }
                } else {
                    let q = qual
                        .rsplit("::")
                        .next()
                        .unwrap_or("")
                        .rsplit('.')
                        .next()
                        .unwrap_or("");
                    // A copy has the type of what it copies.
                    if matches!(name, "clone" | "to_owned" | "copy" | "dup" | "cloned")
                        && qual != "?"
                        && !qual.contains(['.', ':'])
                        && upper(&qual)
                    {
                        return qual.to_string();
                    }
                    let ctor = matches!(name, "new" | "default" | "create" | "instance" | "open")
                        || name.starts_with("from")
                        || name.starts_with("with_")
                        || name.starts_with("getInstance");
                    if upper(q) && ctor {
                        q.to_string()
                    } else {
                        String::new()
                    }
                }
            }
            _ => String::new(),
        }
    }

    // ---------------------------------------------------------------- refs

    fn add_ref(&mut self, name: &str, qual: Str, kind: RefKind, line: u32) {
        if name.is_empty() || name.len() > 80 || !is_ident_start(name) {
            return;
        }
        if matches!(
            name,
            "self" | "this" | "super" | "Self" | "cls" | "true" | "false" | "null" | "nil" | "None"
        ) {
            return;
        }
        if kind == RefKind::Use {
            let mut h = FxHasher::default();
            name.hash(&mut h);
            qual.hash(&mut h);
            if !self.seen_use.insert((self.cur, h.finish())) {
                return;
            }
        }
        self.out.refs.push(RefSite {
            name: s(name),
            qual,
            kind,
            line,
            from: self.cur,
        });
    }

    fn qual_text(&self, n: Node<'a>) -> Str {
        let t = self.text(n);
        if n.child_count() == 0 || n.kind() == "variable_name" {
            let key = t.trim_start_matches('$');
            if let Some((_, ty)) = self.env.iter().rev().find(|(name, _)| name == key) {
                return s(ty);
            }
        }
        // `make().run()`: the receiver is whatever the call returns.
        if matches!(
            self.role(n),
            Role::Call
                | Role::New
                | Role::Sp(Sp::JsCall)
                | Role::Sp(Sp::RubyCall)
                | Role::Sp(Sp::ScalaCall)
                | Role::Sp(Sp::DartCall)
                | Role::Sp(Sp::LuaCall)
        ) {
            let ty = self.type_of_value(n);
            if !ty.is_empty() {
                return s(&ty);
            }
        }
        if t.len() <= 60 && !t.contains(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | '{'))
        {
            s(t.trim_start_matches('$'))
        } else {
            s("?")
        }
    }

    /// Finds the name node of a reference target and the text in front of it.
    fn callee(&self, n: Node<'a>) -> Option<(Node<'a>, Str)> {
        let mut n = n;
        for _ in 0..6 {
            if n.child_count() == 0 {
                return (n.is_named() && is_ident_start(self.text(n))).then_some((n, EMPTY));
            }
            // Kotlin and Swift: `object.name` and calls carry no usable field names.
            if matches!(self.lang, Lang::Kotlin | Lang::Swift) {
                match n.kind() {
                    "navigation_expression" => {
                        let obj = n
                            .child_by_field_name("target")
                            .or_else(|| n.named_child(0))?;
                        let last = n.named_child(n.named_child_count().checked_sub(1)? as u32)?;
                        let mut nm = n.child_by_field_name("suffix").unwrap_or(last);
                        if nm.child_count() > 0 {
                            nm = nm
                                .child_by_field_name("suffix")
                                .or_else(|| nm.named_child(0))?;
                        }
                        if nm.id() == obj.id() || nm.child_count() > 0 {
                            return Option::None;
                        }
                        let qual = self.qual_text(obj);
                        return is_ident_start(self.text(nm)).then_some((nm, qual));
                    }
                    "call_expression" | "constructor_invocation" => {
                        n = n.named_child(0)?;
                        continue;
                    }
                    _ => {}
                }
            }
            for f in NAME_FIELDS {
                if let Some(nm) = n.child_by_field_name(f) {
                    let qual = OBJ_FIELDS
                        .iter()
                        .find_map(|f| n.child_by_field_name(f))
                        .map(|o| self.qual_text(o))
                        .unwrap_or(EMPTY);
                    if nm.child_count() > 0 {
                        let (inner, q2) = self.callee(nm)?;
                        return Some((inner, if q2.is_empty() { qual } else { q2 }));
                    }
                    return is_ident_start(self.text(nm)).then_some((nm, qual));
                }
            }
            if let Some(inner) = WRAP_FIELDS.iter().find_map(|f| n.child_by_field_name(f)) {
                n = inner;
                continue;
            }
            let k = n.kind();
            if k.contains("generic") || k.contains("template") {
                n = n.named_child(0)?;
                continue;
            }
            return Option::None;
        }
        Option::None
    }

    /// Visits everything inside a reference target except the name itself.
    fn visit_rest(&mut self, target: Node<'a>, name: Node<'a>) {
        if target.id() == name.id() || target.child_count() == 0 {
            return;
        }
        let mut c = target.walk();
        if c.goto_first_child() {
            loop {
                let ch = c.node();
                if ch.id() != name.id() {
                    if ch.start_byte() <= name.start_byte() && name.end_byte() <= ch.end_byte() {
                        self.visit_rest(ch, name);
                    } else {
                        self.visit(ch);
                    }
                }
                if !c.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    fn call(&mut self, n: Node<'a>, kind: RefKind) {
        let target = match kind {
            RefKind::Call => n.child_by_field_name("function").unwrap_or(n),
            RefKind::New => n
                .child_by_field_name("constructor")
                .or_else(|| n.child_by_field_name("type"))
                .or_else(|| n.child_by_field_name("name"))
                .or_else(|| n.named_child(0))
                .unwrap_or(n),
            _ => n,
        };
        match self.callee(target) {
            Some((nm, qual)) => {
                let name = self.text(nm);
                // Ruby spells construction as `Foo.new`.
                if self.lang == Lang::Ruby && name == "new" && !qual.is_empty() && qual != "?" {
                    let cls = qual.rsplit("::").next().unwrap_or("").to_string();
                    self.add_ref(&cls, EMPTY, RefKind::New, Self::line(n));
                } else {
                    self.add_ref(name, qual, kind, Self::line(n));
                }
                self.visit_rest(n, nm);
            }
            Option::None => self.children(n),
        }
    }

    fn member(&mut self, n: Node<'a>, kind: RefKind) {
        match self.callee(n) {
            Some((nm, qual)) => {
                if qual != "?" {
                    let name = self.text(nm);
                    self.add_ref(name, qual, kind, Self::line(n));
                }
                self.visit_rest(n, nm);
            }
            Option::None => self.children(n),
        }
    }

    fn heritage(&mut self, n: Node<'a>, kind: RefKind, top: bool) {
        let k = n.kind();
        if !top && (k.contains("argument") || matches!(k, "access_specifier" | "keyword_argument"))
        {
            return;
        }
        if matches!(self.role(n), Role::Comment) {
            return;
        }
        if !top || n.child_count() == 0 {
            if let Some((nm, qual)) = self.callee(n) {
                let name = self.text(nm);
                self.add_ref(name, qual, kind, Self::line(n));
                return;
            }
            if k.contains("scoped") || k.contains("qualified") {
                if let Some(last) = n.named_child(n.named_child_count().saturating_sub(1) as u32) {
                    self.heritage(last, kind, false);
                }
                return;
            }
        }
        let mut c = n.walk();
        if c.goto_first_child() {
            loop {
                let ch = c.node();
                if ch.is_named() {
                    self.heritage(ch, kind, false);
                }
                if !c.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    // ---------------------------------------------------------------- defs

    fn signature(&self, n: Node<'a>, end: Option<usize>) -> String {
        let start = n.start_byte();
        let has_body;
        let end = match end {
            Some(e) => {
                has_body = true;
                e
            }
            Option::None => match n
                .child_by_field_name("body")
                .or_else(|| n.child_by_field_name("accessors"))
                .or_else(|| {
                    let mut c = n.walk();
                    n.named_children(&mut c)
                        .find(|ch| ch.kind().ends_with("_body") || ch.kind() == "block")
                }) {
                Some(b) => {
                    has_body = true;
                    b.start_byte()
                }
                Option::None => {
                    has_body = false;
                    n.end_byte()
                }
            },
        };
        let mut raw = self.src.get(start..end.max(start)).unwrap_or("");
        let _ = has_body;
        if self.lang == Lang::Ruby {
            raw = raw.lines().next().unwrap_or("");
            raw = raw.split(" #").next().unwrap_or(raw);
        }
        let mut sig = collapse(raw, SIG_CAP);
        while sig.ends_with(['{', ':', '=', ' ', ';']) || sig.ends_with("=>") {
            if sig.ends_with("=>") {
                sig.truncate(sig.len() - 2);
            } else {
                sig.pop();
            }
        }
        sig
    }

    /// Doc comment in front of `n`, plus whether a test attribute precedes it.
    fn doc_for(&self, n: Node<'a>, kind: SymKind) -> (String, bool) {
        if self.lang == Lang::Python
            && matches!(kind, SymKind::Function | SymKind::Method | SymKind::Class)
        {
            if let Some(d) = self.py_docstring(n.child_by_field_name("body")) {
                return (d, false);
            }
        }
        let mut anchor = n;
        while let Some(p) = anchor.parent() {
            if matches!(
                p.kind(),
                "export_statement"
                    | "decorated_definition"
                    | "template_declaration"
                    | "member_declaration"
                    | "method_signature"
                    | "declaration"
                    | "variable_declaration"
            ) {
                anchor = p;
            } else {
                break;
            }
        }
        let mut blocks: Vec<&str> = Vec::new();
        let mut test_attr = false;
        let mut expect = anchor.start_position().row;
        let mut cur = anchor.prev_sibling();
        while let Some(p) = cur {
            match self.role(p) {
                Role::Comment => {
                    if p.end_position().row + 1 < expect {
                        break;
                    }
                    blocks.push(self.text(p));
                }
                Role::Skip => {
                    let t = self.text(p);
                    if t.contains("test") || t.contains("bench") {
                        test_attr = true;
                    }
                }
                _ => break,
            }
            expect = p.start_position().row;
            cur = p.prev_sibling();
        }
        blocks.reverse();
        (clean_doc(&blocks), test_attr)
    }

    fn py_docstring(&self, body: Option<Node<'a>>) -> Option<String> {
        let first = body?.named_child(0)?;
        if first.kind() != "expression_statement" {
            return Option::None;
        }
        let st = first.named_child(0)?;
        if st.kind() != "string" {
            return Option::None;
        }
        Some(clean_doc(&[unquote(self.text(st))]))
    }

    fn file_doc(&self, root: Node<'a>) -> Str {
        if self.lang == Lang::Python {
            if let Some(d) = self.py_docstring(Some(root)) {
                return s(&d);
            }
        }
        let mut blocks = Vec::new();
        let mut c = root.walk();
        if c.goto_first_child() {
            loop {
                let n = c.node();
                if self.role(n) != Role::Comment || n.start_position().row > 40 {
                    break;
                }
                blocks.push(self.text(n));
                if !c.goto_next_sibling() {
                    break;
                }
            }
        }
        // Rust module docs can follow attributes; keep only real prose.
        let doc = clean_doc(&blocks);
        let lower = doc.to_ascii_lowercase();
        if lower.contains("copyright") || lower.contains("license") || lower.contains("spdx") {
            return EMPTY;
        }
        s(&doc)
    }

    fn is_public(&self, n: Node<'a>, name: &str, sig: &str) -> bool {
        match self.lang {
            Lang::Rust => sig.starts_with("pub"),
            Lang::Python => !name.starts_with('_'),
            Lang::Go => name.chars().next().is_some_and(|c| c.is_uppercase()),
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => {
                if self.cur != 0 && self.cur_kind() != SymKind::Namespace {
                    return !sig.starts_with("private") && !name.starts_with('#');
                }
                let mut p = n.parent();
                for _ in 0..3 {
                    match p {
                        Some(x) if x.kind() == "export_statement" => return true,
                        Some(x) => p = x.parent(),
                        Option::None => break,
                    }
                }
                false
            }
            Lang::Java | Lang::CSharp => sig.split_whitespace().take(8).any(|w| w == "public"),
            Lang::Php => !sig
                .split_whitespace()
                .take(4)
                .any(|w| w == "private" || w == "protected"),
            Lang::C | Lang::Cpp => !sig.starts_with("static"),
            Lang::Ruby | Lang::Bash => true,
            Lang::Kotlin | Lang::Swift | Lang::Scala => !sig
                .split_whitespace()
                .take(6)
                .any(|w| matches!(w, "private" | "fileprivate" | "protected")),
            Lang::Dart => !name.starts_with('_'),
            Lang::Lua => !sig.starts_with("local"),
        }
    }

    fn push(
        &mut self,
        n: Node<'a>,
        name: &str,
        kind: SymKind,
        scope: Str,
        sig: Option<String>,
        extra_flags: u8,
    ) -> u32 {
        let sig = sig.unwrap_or_else(|| self.signature(n, Option::None));
        let (doc, test_attr) = self.doc_for(n, kind);
        let mut f = extra_flags;
        if self.is_public(n, name, &sig) {
            f |= flags::PUBLIC;
        }
        let parent_test = self.out.symbols[self.cur as usize].flags & flags::TEST != 0;
        let named_test = match self.lang {
            Lang::Rust => test_attr || (kind == SymKind::Module && name == "tests"),
            Lang::Python => {
                (kind.is_callable() && name.starts_with("test_"))
                    || (kind == SymKind::Class && name.starts_with("Test"))
            }
            Lang::Go => {
                self.file_test
                    && ["Test", "Benchmark", "Fuzz", "Example"]
                        .iter()
                        .any(|p| name.starts_with(p))
            }
            Lang::Swift => kind.is_callable() && name.starts_with("test") && self.cur != 0,
            Lang::Java | Lang::CSharp | Lang::Kotlin => [
                "@Test",
                "@ParameterizedTest",
                "@RepeatedTest",
                "[Test",
                "[Fact",
                "[Theory",
            ]
            .iter()
            .any(|p| sig.contains(p)),
            _ => false,
        };
        if parent_test || named_test || kind == SymKind::Test {
            f |= flags::TEST;
        }
        let parent = if self.cur == 0 { NONE } else { self.cur };
        let ty_node = if kind.is_callable() && self.lang == Lang::Kotlin {
            // The return type is the last type that is a direct child.
            let mut c = n.walk();
            n.named_children(&mut c)
                .filter(|ch| matches!(ch.kind(), "user_type" | "nullable_type"))
                .last()
        } else if kind.is_callable() && self.lang == Lang::Swift {
            let mut c = n.walk();
            n.children_by_field_name("name", &mut c)
                .find(|ch| ch.kind() != "simple_identifier")
        } else if kind.is_callable() {
            n.child_by_field_name("return_type")
                .or_else(|| n.child_by_field_name("result"))
                .or_else(|| n.child_by_field_name("returns"))
                .or_else(|| n.child_by_field_name("type"))
        } else if matches!(
            kind,
            SymKind::Field | SymKind::Property | SymKind::Variable | SymKind::Constant
        ) {
            n.child_by_field_name("type").or_else(|| {
                let mut c = n.walk();
                n.named_children(&mut c)
                    .find(|ch| ch.kind() == "variable_declaration")
                    .and_then(|d| d.child_by_field_name("type"))
            })
        } else {
            Option::None
        };
        let ty = ty_node
            .map(|t| type_from_text(self.text(t)))
            .unwrap_or_default();
        self.out.symbols.push(SymDef {
            name: s(name),
            kind,
            parent,
            scope,
            line: Self::line(n),
            end_line: {
                let (st, en) = (n.start_position(), n.end_position());
                if en.column == 0 && en.row > st.row {
                    en.row as u32
                } else {
                    en.row as u32 + 1
                }
            },
            sig: s(&sig),
            doc: s(&doc),
            ty: s(&ty),
            flags: f,
        });
        self.out.symbols.len() as u32 - 1
    }

    fn member_kind(&self, kind: SymKind, name: &str) -> SymKind {
        let parent = self.cur_kind();
        if matches!(kind, SymKind::Function | SymKind::Method)
            && parent.is_type()
            && self.out.symbols[self.cur as usize].name == name
        {
            return SymKind::Constructor;
        }
        match kind {
            SymKind::Function if parent.is_type() => {
                if matches!(name, "__init__" | "constructor" | "__construct") {
                    SymKind::Constructor
                } else {
                    SymKind::Method
                }
            }
            SymKind::Method if matches!(name, "constructor" | "__construct" | "initialize") => {
                SymKind::Constructor
            }
            SymKind::Method if !parent.is_type() && parent != SymKind::Module => {
                // Ruby `def` at top level, JS object-literal methods.
                if matches!(parent, SymKind::File | SymKind::Namespace) {
                    SymKind::Function
                } else {
                    SymKind::Method
                }
            }
            k => k,
        }
    }

    fn def(&mut self, n: Node<'a>, kind: SymKind) {
        let Some(name_node) = n.child_by_field_name("name") else {
            return self.children(n);
        };
        let name = if kind == SymKind::Namespace || name_node.child_count() == 0 {
            self.text(name_node)
        } else {
            match self.callee(name_node) {
                Some((nm, _)) => self.text(nm),
                Option::None => self.text(name_node),
            }
        };
        if name.is_empty() || name.len() > 120 {
            return self.children(n);
        }
        let kind = self.member_kind(kind, name);
        let idx = self.push(n, name, kind, EMPTY, Option::None, 0);
        self.enter(idx, n, name_node.id());
    }

    fn record(&mut self, n: Node<'a>, kind: SymKind) {
        match (n.child_by_field_name("name"), n.child_by_field_name("body")) {
            (Some(name_node), Some(_)) => {
                let name = match self.callee(name_node) {
                    Some((nm, _)) => self.text(nm),
                    Option::None => self.text(name_node),
                };
                let idx = self.push(n, name, kind, EMPTY, Option::None, 0);
                self.enter(idx, n, name_node.id());
            }
            _ => self.children(n),
        }
    }

    fn add_import(&mut self, module: &str, names: Vec<(Str, Str)>, line: u32, wildcard: bool) {
        let module = module.trim();
        if module.is_empty() || module.len() > 300 {
            return;
        }
        if let Some(last) = self.out.imports.last_mut() {
            if last.line == line && last.module == module {
                last.names.extend(names);
                last.wildcard |= wildcard;
                return;
            }
        }
        self.out.imports.push(Import {
            module: s(module),
            names,
            line,
            wildcard,
            internal: false,
        });
    }

    // ------------------------------------------------------------ specials

    fn special(&mut self, n: Node<'a>, sp: Sp) {
        match sp {
            Sp::RustImpl => self.rust_impl(n),
            Sp::RustUse => {
                if let Some(arg) = n.child_by_field_name("argument") {
                    let line = Self::line(n);
                    self.rust_use(arg, "", line);
                }
            }
            Sp::RustMod => {
                if n.child_by_field_name("body").is_some() {
                    self.def(n, SymKind::Module)
                } else if let Some(nm) = n.child_by_field_name("name") {
                    let module = format!("self::{}", self.text(nm));
                    self.add_import(&module, vec![], Self::line(n), false);
                }
            }
            Sp::RustMacro => {
                if let Some(m) = n.child_by_field_name("macro") {
                    if let Some((nm, qual)) = self.callee(m) {
                        let name = self.text(nm);
                        self.add_ref(name, qual, RefKind::Macro, Self::line(n));
                    }
                    let (prev, id) = (self.skip, m.id());
                    self.skip = id;
                    self.children(n);
                    self.skip = prev;
                } else {
                    self.children(n);
                }
            }
            Sp::RustTokenTree => self.rust_token_tree(n),
            Sp::PyAssign => self.py_assign(n),
            Sp::PyImport => self.py_import(n),
            Sp::PyFromImport => self.py_from_import(n),
            Sp::JsVarDecl => self.js_var_decl(n),
            Sp::JsField => self.js_field(n),
            Sp::JsCall => self.js_call(n),
            Sp::JsImport => self.js_import(n, false),
            Sp::JsExport => {
                if n.child_by_field_name("source").is_some() {
                    self.js_import(n, true);
                }
                self.children(n);
            }
            Sp::JsJsx => {
                if let Some(nm) = n.child_by_field_name("name") {
                    if let Some((leaf, qual)) = self.callee(nm) {
                        let name = self.text(leaf);
                        if name.chars().next().is_some_and(|c| c.is_uppercase()) {
                            self.add_ref(name, qual, RefKind::Call, Self::line(n));
                        }
                    }
                    let prev = self.skip;
                    self.skip = nm.id();
                    self.children(n);
                    self.skip = prev;
                } else {
                    self.children(n);
                }
            }
            Sp::TsEnumBody => {
                let mut c = n.walk();
                let kids: Vec<Node> = n.named_children(&mut c).collect();
                for k in kids {
                    if k.kind() == "property_identifier" {
                        let name = self.text(k);
                        self.push(k, name, SymKind::Variant, EMPTY, Some(name.to_string()), 0);
                    } else {
                        self.visit(k);
                    }
                }
            }
            Sp::GoMethod => self.go_method(n),
            Sp::GoTypeSpec => self.go_type_spec(n),
            Sp::GoValueSpec => self.go_value_spec(n),
            Sp::GoField => self.go_field(n),
            Sp::GoImport => {
                if let Some(p) = n.child_by_field_name("path") {
                    let module = unquote(self.text(p)).to_string();
                    let names = match n.child_by_field_name("name") {
                        Some(a) => vec![(EMPTY, s(self.text(a)))],
                        Option::None => vec![],
                    };
                    self.add_import(&module, names, Self::line(n), false);
                }
            }
            Sp::DeclFields => self.decl_fields(n),
            Sp::JavaImport => self.java_import(n),
            Sp::CsUsing => {
                let count = n.named_child_count();
                if count > 0 {
                    if let Some(last) = n.named_child(count as u32 - 1) {
                        let module = self.text(last).to_string();
                        self.add_import(&module, vec![], Self::line(n), true);
                    }
                }
            }
            Sp::CFunc => self.c_func(n),
            Sp::CDecl => self.c_decl(n),
            Sp::CFieldDecl => self.c_field_decl(n),
            Sp::CTypedef => self.c_typedef(n),
            Sp::CInclude => {
                if let Some(p) = n.child_by_field_name("path") {
                    let module = unquote(self.text(p)).to_string();
                    self.add_import(&module, vec![], Self::line(n), false);
                }
            }
            Sp::RubyCall => self.ruby_call(n),
            Sp::RubyAssign => {
                if let Some(left) = n.child_by_field_name("left") {
                    if left.kind() == "constant"
                        && matches!(
                            self.cur_kind(),
                            SymKind::File | SymKind::Class | SymKind::Module
                        )
                    {
                        let name = self.text(left);
                        let sig = collapse(self.text(n), 100);
                        let idx = self.push(n, name, SymKind::Constant, EMPTY, Some(sig), 0);
                        return self.enter(idx, n, left.id());
                    }
                }
                self.children(n);
            }
            Sp::PhpProperty => {
                let mut first = Option::None;
                let mut c = n.walk();
                for ch in n.named_children(&mut c) {
                    if ch.kind() == "property_element" {
                        if let Some(v) = ch.named_child(0) {
                            let name = self.text(v).trim_start_matches('$');
                            let sig = collapse(self.text(n), 120);
                            let idx = self.push(n, name, SymKind::Field, EMPTY, Some(sig), 0);
                            first.get_or_insert(idx);
                        }
                    }
                }
                match first {
                    Some(idx) => self.enter(idx, n, usize::MAX),
                    Option::None => self.children(n),
                }
            }
            Sp::PhpConst => {
                let mut first = Option::None;
                let mut c = n.walk();
                for ch in n.named_children(&mut c) {
                    if ch.kind() == "const_element" {
                        if let Some(v) = ch.named_child(0) {
                            let name = self.text(v);
                            let sig = collapse(self.text(n), 120);
                            let idx = self.push(n, name, SymKind::Constant, EMPTY, Some(sig), 0);
                            first.get_or_insert(idx);
                        }
                    }
                }
                match first {
                    Some(idx) => self.enter(idx, n, usize::MAX),
                    Option::None => self.children(n),
                }
            }
            Sp::PhpUse => self.php_use(n, ""),
            Sp::PhpScoped => {
                if let Some(first) = n.named_child(0) {
                    if matches!(first.kind(), "name" | "qualified_name") {
                        let full = self.text(first);
                        let cls = full.rsplit('\\').next().unwrap_or(full);
                        self.add_ref(cls, EMPTY, RefKind::Type, Self::line(n));
                        if let Some(second) = n.named_child(1) {
                            let member = self.text(second);
                            if member != "class" {
                                self.add_ref(member, s(cls), RefKind::Use, Self::line(n));
                            }
                        }
                        return;
                    }
                }
                self.children(n);
            }
            other => self.special_more(n, other),
        }
    }

    // ---------------------------------------------------------------- rust

    fn rust_impl(&mut self, n: Node<'a>) {
        let Some(ty) = n.child_by_field_name("type") else {
            return self.children(n);
        };
        let name = match self.callee(ty) {
            Some((nm, _)) => self.text(nm).to_string(),
            Option::None => collapse(self.text(ty), 60),
        };
        let idx = self.push(n, &name, SymKind::Impl, EMPTY, Option::None, 0);
        let mut skip = usize::MAX;
        if let Some(tr) = n.child_by_field_name("trait") {
            if let Some((nm, qual)) = self.callee(tr) {
                let prev = self.cur;
                self.cur = idx;
                let tname = self.text(nm);
                self.add_ref(tname, qual, RefKind::Implements, Self::line(n));
                self.cur = prev;
                skip = nm.id();
            }
        }
        self.enter(idx, n, skip);
    }

    fn rust_use(&mut self, n: Node<'a>, prefix: &str, line: u32) {
        let join = |a: &str, b: &str| {
            if a.is_empty() {
                b.to_string()
            } else {
                format!("{a}::{b}")
            }
        };
        match n.kind() {
            "use_list" => {
                let mut c = n.walk();
                let kids: Vec<Node> = n.named_children(&mut c).collect();
                for k in kids {
                    self.rust_use(k, prefix, line);
                }
            }
            "scoped_use_list" => {
                let p = match n.child_by_field_name("path") {
                    Some(p) => join(prefix, self.text(p)),
                    Option::None => prefix.to_string(),
                };
                if let Some(list) = n.child_by_field_name("list") {
                    self.rust_use(list, &p, line);
                }
            }
            "use_wildcard" => {
                let t = self.text(n).trim_end_matches('*').trim_end_matches("::");
                let module = join(prefix, t);
                self.add_import(&module, vec![], line, true);
            }
            "use_as_clause" => {
                let path = n
                    .child_by_field_name("path")
                    .map(|p| self.text(p))
                    .unwrap_or("");
                let alias = n
                    .child_by_field_name("alias")
                    .map(|p| self.text(p))
                    .unwrap_or("");
                let full = join(prefix, path);
                self.rust_use_leaf(&full, alias, line);
            }
            _ => {
                let full = join(prefix, self.text(n));
                self.rust_use_leaf(&full, "", line);
            }
        }
    }

    fn rust_use_leaf(&mut self, full: &str, alias: &str, line: u32) {
        let full: String = full.chars().filter(|c| !c.is_whitespace()).collect();
        // `use a::b::{self}` names the module `b` itself.
        let full = full.strip_suffix("::self").unwrap_or(&full);
        match full.rsplit_once("::") {
            Some((module, name)) => self.add_import(module, vec![(s(name), s(alias))], line, false),
            Option::None => self.add_import(full, vec![], line, false),
        }
    }

    fn rust_token_tree(&mut self, n: Node<'a>) {
        let mut c = n.walk();
        let kids: Vec<Node> = n.children(&mut c).collect();
        for (i, k) in kids.iter().enumerate() {
            match k.kind() {
                "token_tree" => self.rust_token_tree(*k),
                "identifier" => {
                    let name = self.text(*k);
                    let prev = if i > 0 { kids[i - 1].kind() } else { "" };
                    let is_call = kids.get(i + 1).is_some_and(|x| {
                        x.kind() == "token_tree" && self.text(*x).starts_with('(')
                    });
                    let qual = if prev == "::" && i >= 2 {
                        s(self.text(kids[i - 2]))
                    } else if prev == "." {
                        s("?")
                    } else {
                        EMPTY
                    };
                    if is_call {
                        self.add_ref(name, qual, RefKind::Call, Self::line(*k));
                    } else if prev != "." {
                        self.add_ref(name, qual, RefKind::Use, Self::line(*k));
                    }
                }
                _ => {}
            }
        }
    }

    // -------------------------------------------------------------- python

    fn py_assign(&mut self, n: Node<'a>) {
        let Some(left) = n.child_by_field_name("left") else {
            return self.children(n);
        };
        let cur_kind = self.cur_kind();
        if left.kind() == "identifier" && matches!(cur_kind, SymKind::File | SymKind::Class) {
            let name = self.text(left);
            let kind = if cur_kind == SymKind::Class {
                SymKind::Field
            } else if name.chars().all(|c| !c.is_lowercase()) {
                SymKind::Constant
            } else {
                SymKind::Variable
            };
            let sig = collapse(self.text(n).lines().next().unwrap_or(""), 100);
            self.bind(n);
            let idx = self.push(n, name, kind, EMPTY, Some(sig), 0);
            return self.enter(idx, n, left.id());
        }
        if left.kind() == "identifier" {
            self.bind(n);
        }
        // `self.x = ...` inside `__init__` declares an instance field.
        if left.kind() == "attribute" && cur_kind == SymKind::Constructor {
            let obj = left.child_by_field_name("object").map(|o| self.text(o));
            if obj == Some("self") {
                if let Some(attr) = left.child_by_field_name("attribute") {
                    let name = self.text(attr);
                    let class = self.out.symbols[self.cur as usize].parent;
                    let exists = self
                        .out
                        .symbols
                        .iter()
                        .any(|x| x.parent == class && x.name == name);
                    if class != NONE && !exists {
                        let sig = collapse(self.text(n).lines().next().unwrap_or(""), 100);
                        let ty = match n.child_by_field_name("type") {
                            Some(t) => type_from_text(self.text(t)),
                            Option::None => n
                                .child_by_field_name("right")
                                .map(|v| {
                                    let key = self.text(v);
                                    match self.env.iter().rev().find(|(k, _)| k == key) {
                                        Some((_, t)) => t.clone(),
                                        Option::None => self.type_of_value(v),
                                    }
                                })
                                .unwrap_or_default(),
                        };
                        let prev = self.cur;
                        self.cur = class;
                        let idx = self.push(n, name, SymKind::Field, EMPTY, Some(sig), 0);
                        self.out.symbols[idx as usize].ty = s(&ty);
                        self.cur = prev;
                    }
                }
            }
        }
        self.children(n);
    }

    fn py_import(&mut self, n: Node<'a>) {
        let line = Self::line(n);
        let mut c = n.walk();
        let kids: Vec<Node> = n.named_children(&mut c).collect();
        for k in kids {
            match k.kind() {
                "dotted_name" => {
                    let m = self.text(k).to_string();
                    self.add_import(&m, vec![], line, false);
                }
                "aliased_import" => {
                    let m = k
                        .child_by_field_name("name")
                        .map(|x| self.text(x))
                        .unwrap_or("");
                    let a = k
                        .child_by_field_name("alias")
                        .map(|x| self.text(x))
                        .unwrap_or("");
                    let m = m.to_string();
                    self.add_import(&m, vec![(EMPTY, s(a))], line, false);
                }
                _ => {}
            }
        }
    }

    fn py_from_import(&mut self, n: Node<'a>) {
        let line = Self::line(n);
        let Some(module) = n.child_by_field_name("module_name") else {
            return;
        };
        let module_text: String = self
            .text(module)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let mut names = Vec::new();
        let mut wildcard = false;
        let mut c = n.walk();
        let kids: Vec<Node> = n.named_children(&mut c).collect();
        for k in kids {
            if k.id() == module.id() {
                continue;
            }
            match k.kind() {
                "dotted_name" => names.push((s(self.text(k)), EMPTY)),
                "aliased_import" => {
                    let m = k
                        .child_by_field_name("name")
                        .map(|x| self.text(x))
                        .unwrap_or("");
                    let a = k
                        .child_by_field_name("alias")
                        .map(|x| self.text(x))
                        .unwrap_or("");
                    names.push((s(m), s(a)));
                }
                "wildcard_import" => wildcard = true,
                _ => {}
            }
        }
        self.add_import(&module_text, names, line, wildcard);
    }

    // ------------------------------------------------------------------ js

    fn js_var_decl(&mut self, n: Node<'a>) {
        let (Some(name_node), value) = (
            n.child_by_field_name("name"),
            n.child_by_field_name("value"),
        ) else {
            return self.children(n);
        };
        if let Some(v) = value {
            if let Some(module) = self.js_require(v) {
                let names = match name_node.kind() {
                    "identifier" => vec![(EMPTY, s(self.text(name_node)))],
                    _ => {
                        let mut out = Vec::new();
                        let mut c = name_node.walk();
                        for ch in name_node.named_children(&mut c) {
                            let t = match ch.kind() {
                                "shorthand_property_identifier_pattern" => self.text(ch),
                                "pair_pattern" => ch
                                    .child_by_field_name("key")
                                    .map(|k| self.text(k))
                                    .unwrap_or(""),
                                _ => "",
                            };
                            if !t.is_empty() {
                                out.push((s(t), EMPTY));
                            }
                        }
                        out
                    }
                };
                self.add_import(&module, names, Self::line(n), false);
                return;
            }
        }
        if name_node.kind() != "identifier" {
            return self.children(n);
        }
        self.bind(n);
        let name = self.text(name_node);
        let vkind = value.map(|v| v.kind()).unwrap_or("");
        let is_fn = matches!(
            vkind,
            "arrow_function" | "function_expression" | "function" | "generator_function"
        );
        let top = matches!(self.cur_kind(), SymKind::File | SymKind::Namespace);
        if is_fn {
            let v = value.unwrap();
            let end = v.child_by_field_name("body").map(|b| b.start_byte());
            let sig = self.signature(n, end);
            let idx = self.push(n, name, SymKind::Function, EMPTY, Some(sig), 0);
            self.enter(idx, n, name_node.id());
        } else if vkind == "class" {
            let idx = self.push(
                n,
                name,
                SymKind::Class,
                EMPTY,
                Some(format!("class {name}")),
                0,
            );
            self.enter(idx, n, name_node.id());
        } else if top {
            let is_const = n
                .parent()
                .is_some_and(|p| self.text(p).starts_with("const"));
            let kind = if is_const {
                SymKind::Constant
            } else {
                SymKind::Variable
            };
            let sig = collapse(self.text(n).lines().next().unwrap_or(""), 100);
            let idx = self.push(n, name, kind, EMPTY, Some(sig), 0);
            self.enter(idx, n, name_node.id());
        } else {
            self.children(n);
        }
    }

    fn js_require(&self, v: Node<'a>) -> Option<String> {
        if v.kind() != "call_expression" {
            return Option::None;
        }
        let f = v.child_by_field_name("function")?;
        if self.text(f) != "require" {
            return Option::None;
        }
        let arg = v.child_by_field_name("arguments")?.named_child(0)?;
        (arg.kind() == "string").then(|| unquote(self.text(arg)).to_string())
    }

    fn js_field(&mut self, n: Node<'a>) {
        let Some(name_node) = n
            .child_by_field_name("name")
            .or_else(|| n.child_by_field_name("property"))
        else {
            return self.children(n);
        };
        let value = n.child_by_field_name("value");
        let is_fn =
            value.is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression"));
        let name = self.text(name_node);
        let (kind, sig) = if is_fn {
            let end = value
                .unwrap()
                .child_by_field_name("body")
                .map(|b| b.start_byte());
            (SymKind::Method, self.signature(n, end))
        } else {
            (
                SymKind::Field,
                collapse(self.text(n).lines().next().unwrap_or(""), 100),
            )
        };
        let idx = self.push(n, name, kind, EMPTY, Some(sig), 0);
        self.enter(idx, n, name_node.id());
    }

    fn js_call(&mut self, n: Node<'a>) {
        let Some(f) = n.child_by_field_name("function") else {
            return self.children(n);
        };
        let args = n.child_by_field_name("arguments");
        let first = args.and_then(|a| a.named_child(0));
        let ftext = self.text(f);
        if (ftext == "require" || f.kind() == "import")
            && first.is_some_and(|a| a.kind() == "string")
        {
            let module = unquote(self.text(first.unwrap())).to_string();
            self.add_import(&module, vec![], Self::line(n), false);
            return;
        }
        let head = ftext.split('.').next().unwrap_or("");
        if ftext.len() < 24
            && matches!(
                head,
                "describe"
                    | "it"
                    | "test"
                    | "suite"
                    | "context"
                    | "specify"
                    | "fdescribe"
                    | "fit"
                    | "xdescribe"
                    | "xit"
            )
        {
            if let Some(a) = first {
                if matches!(a.kind(), "string" | "template_string") {
                    let name = collapse(unquote(self.text(a)), 100);
                    if !name.is_empty() {
                        let sig = format!("{ftext}({})", collapse(self.text(a), 110));
                        let idx = self.push(n, &name, SymKind::Test, EMPTY, Some(sig), flags::TEST);
                        return self.enter(idx, n, f.id());
                    }
                }
            }
        }
        self.call(n, RefKind::Call);
    }

    fn js_import(&mut self, n: Node<'a>, reexport: bool) {
        let Some(src) = n.child_by_field_name("source") else {
            return;
        };
        let module = unquote(self.text(src)).to_string();
        let mut names = Vec::new();
        let mut wildcard = false;
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            let mut c = x.walk();
            for ch in x.named_children(&mut c) {
                match ch.kind() {
                    "import_clause" | "named_imports" | "export_clause" => stack.push(ch),
                    "identifier" if !reexport => names.push((s("default"), s(self.text(ch)))),
                    "namespace_import" => {
                        if let Some(id) = ch.named_child(0) {
                            names.push((EMPTY, s(self.text(id))));
                        }
                    }
                    "import_specifier" | "export_specifier" => {
                        let nm = ch
                            .child_by_field_name("name")
                            .map(|k| self.text(k))
                            .unwrap_or("");
                        let al = ch
                            .child_by_field_name("alias")
                            .map(|k| self.text(k))
                            .unwrap_or("");
                        names.push((s(nm), s(al)));
                    }
                    _ => {}
                }
            }
        }
        if reexport && names.is_empty() {
            wildcard = true;
        }
        self.add_import(&module, names, Self::line(n), wildcard);
    }

    // ------------------------------------------------------------------ go

    fn go_method(&mut self, n: Node<'a>) {
        let Some(name_node) = n.child_by_field_name("name") else {
            return self.children(n);
        };
        let mut scope = EMPTY;
        if let Some(recv) = n.child_by_field_name("receiver") {
            let mut stack = vec![recv];
            while let Some(x) = stack.pop() {
                if x.kind() == "type_identifier" {
                    scope = s(self.text(x));
                    break;
                }
                let mut c = x.walk();
                let kids: Vec<Node> = x.named_children(&mut c).collect();
                stack.extend(kids.into_iter().rev());
            }
        }
        let name = self.text(name_node);
        let idx = self.push(n, name, SymKind::Method, scope, Option::None, 0);
        self.enter(idx, n, name_node.id());
    }

    fn go_type_spec(&mut self, n: Node<'a>) {
        let Some(name_node) = n.child_by_field_name("name") else {
            return self.children(n);
        };
        let name = self.text(name_node);
        let ty = n.child_by_field_name("type");
        let (kind, sig) = match ty.map(|t| t.kind()) {
            Some("struct_type") => (SymKind::Struct, format!("type {name} struct")),
            Some("interface_type") => (SymKind::Interface, format!("type {name} interface")),
            _ => (
                SymKind::TypeAlias,
                format!("type {}", collapse(self.text(n), 120)),
            ),
        };
        // Doc comments sit in front of the enclosing `type` declaration.
        let anchor = n
            .parent()
            .filter(|p| p.named_child_count() == 1)
            .unwrap_or(n);
        let idx = self.push(anchor, name, kind, EMPTY, Some(sig), 0);
        self.enter(idx, n, name_node.id());
    }

    fn go_value_spec(&mut self, n: Node<'a>) {
        self.bind(n);
        if self.cur_kind() != SymKind::File {
            return self.children(n);
        }
        let kind = if n.kind() == "const_spec" {
            SymKind::Constant
        } else {
            SymKind::Variable
        };
        let prefix = if kind == SymKind::Constant {
            "const"
        } else {
            "var"
        };
        let sig = format!("{prefix} {}", collapse(self.text(n), 120));
        let mut first = Option::None;
        let mut c = n.walk();
        let names: Vec<Node> = n.children_by_field_name("name", &mut c).collect();
        for nm in names {
            let name = self.text(nm);
            if name == "_" {
                continue;
            }
            let anchor = n
                .parent()
                .filter(|p| p.named_child_count() == 1)
                .unwrap_or(n);
            let idx = self.push(anchor, name, kind, EMPTY, Some(sig.clone()), 0);
            first.get_or_insert(idx);
        }
        match first {
            Some(idx) => self.enter(idx, n, usize::MAX),
            Option::None => self.children(n),
        }
    }

    fn go_field(&mut self, n: Node<'a>) {
        let mut c = n.walk();
        let names: Vec<Node> = n.children_by_field_name("name", &mut c).collect();
        if names.is_empty() {
            if let Some(ty) = n.child_by_field_name("type") {
                self.heritage(ty, RefKind::Extends, false);
            }
            return;
        }
        let sig = collapse(self.text(n), 120);
        for nm in names {
            let name = self.text(nm);
            self.push(n, name, SymKind::Field, EMPTY, Some(sig.clone()), 0);
        }
        self.children(n);
    }

    // ---------------------------------------------------------- java / c#

    fn decl_fields(&mut self, n: Node<'a>) {
        let mut found = Vec::new();
        let mut stack = vec![(n, 0)];
        while let Some((x, depth)) = stack.pop() {
            let mut c = x.walk();
            for ch in x.named_children(&mut c) {
                if ch.kind() == "variable_declarator" {
                    if let Some(nm) = ch.child_by_field_name("name").or_else(|| ch.named_child(0)) {
                        found.push(nm);
                    }
                } else if depth < 2 && ch.kind() == "variable_declaration" {
                    stack.push((ch, depth + 1));
                }
            }
        }
        if found.is_empty() {
            return self.children(n);
        }
        self.bind(n);
        let sig = collapse(self.text(n), 140);
        let mut first = Option::None;
        for nm in found {
            let name = self.text(nm);
            let kind =
                if sig.contains("const ") || (sig.contains("static") && sig.contains("final")) {
                    SymKind::Constant
                } else {
                    SymKind::Field
                };
            let idx = self.push(n, name, kind, EMPTY, Some(sig.clone()), 0);
            first.get_or_insert(idx);
        }
        self.enter(first.unwrap(), n, usize::MAX);
    }

    fn java_import(&mut self, n: Node<'a>) {
        let text = self.text(n);
        let body = text
            .trim()
            .trim_start_matches("import")
            .trim()
            .trim_start_matches("static")
            .trim()
            .trim_end_matches(';')
            .trim();
        let line = Self::line(n);
        if let Some(pkg) = body.strip_suffix(".*") {
            let pkg = pkg.to_string();
            self.add_import(&pkg, vec![], line, true);
        } else if let Some((module, name)) = body.rsplit_once('.') {
            let (module, name) = (module.to_string(), name.to_string());
            self.add_import(&module, vec![(s(&name), EMPTY)], line, false);
        }
    }

    // --------------------------------------------------------------- c/c++

    /// Drills through pointer/reference/array declarators down to the name.
    /// Returns the name node, its qualifying scope and whether it is a function.
    fn c_declarator(&self, d: Node<'a>) -> Option<(Node<'a>, Str, bool)> {
        let (nm, scope, is_fn, _) = self.c_declarator_full(d)?;
        Some((nm, scope, is_fn))
    }

    /// Like `c_declarator`, plus the id of the whole (possibly qualified) name.
    fn c_declarator_full(&self, d: Node<'a>) -> Option<(Node<'a>, Str, bool, usize)> {
        let mut d = d;
        let mut is_fn = false;
        for _ in 0..12 {
            match d.kind() {
                "function_declarator" => {
                    is_fn = true;
                    d = d.child_by_field_name("declarator")?;
                }
                "identifier" | "field_identifier" | "type_identifier" | "destructor_name"
                | "operator_name" | "operator_cast" => return Some((d, EMPTY, is_fn, d.id())),
                "qualified_identifier" => {
                    let outer = d.id();
                    let mut scope = String::new();
                    let mut q = d;
                    loop {
                        if let Some(sc) = q.child_by_field_name("scope") {
                            if !scope.is_empty() {
                                scope.push_str("::");
                            }
                            scope.push_str(self.text(sc));
                        }
                        let nm = q.child_by_field_name("name")?;
                        if nm.kind() == "qualified_identifier" {
                            q = nm;
                        } else if nm.kind() == "template_function" {
                            let inner = nm.child_by_field_name("name")?;
                            return Some((inner, s(&scope), is_fn, outer));
                        } else {
                            return Some((nm, s(&scope), is_fn, outer));
                        }
                    }
                }
                "template_function" => d = d.child_by_field_name("name")?,
                _ => {
                    d = d
                        .child_by_field_name("declarator")
                        .or_else(|| d.named_child(0))?
                }
            }
        }
        Option::None
    }

    /// Records that symbol `idx` is a member of the type named `owner`.
    fn link_owner(&mut self, idx: u32, owner: &str, line: u32) {
        if owner.is_empty() {
            return;
        }
        let prev = self.cur;
        self.cur = idx;
        self.add_ref(owner, EMPTY, RefKind::Type, line);
        self.cur = prev;
    }

    fn c_fn_kind(&self, name: &str, scope: &str) -> SymKind {
        let last = scope.rsplit("::").next().unwrap_or("");
        if !scope.is_empty() {
            if last == name {
                SymKind::Constructor
            } else {
                SymKind::Method
            }
        } else if self.cur_kind().is_type() {
            self.member_kind(SymKind::Method, name)
        } else {
            SymKind::Function
        }
    }

    fn c_func(&mut self, n: Node<'a>) {
        let Some((nm, scope, _, skip)) = n
            .child_by_field_name("declarator")
            .and_then(|d| self.c_declarator_full(d))
        else {
            return self.children(n);
        };
        let name = self.text(nm);
        let kind = self.c_fn_kind(name, &scope);
        let owner = scope.rsplit("::").next().unwrap_or("").to_string();
        let idx = self.push(n, name, kind, scope, Option::None, 0);
        self.link_owner(idx, &owner, Self::line(n));
        self.enter(idx, n, skip);
    }

    fn c_decl(&mut self, n: Node<'a>) {
        let in_code = self.cur_kind().is_callable();
        self.bind(n);
        let Some(d) = n.child_by_field_name("declarator") else {
            return self.children(n);
        };
        match self.c_declarator_full(d) {
            Some((nm, scope, true, skip)) if !in_code => {
                let name = self.text(nm);
                let kind = self.c_fn_kind(name, &scope);
                let owner = scope.rsplit("::").next().unwrap_or("").to_string();
                let idx = self.push(n, name, kind, scope, Option::None, flags::DECL);
                self.link_owner(idx, &owner, Self::line(n));
                self.enter(idx, n, skip);
            }
            Some((nm, _, false, _))
                if matches!(self.cur_kind(), SymKind::File | SymKind::Namespace)
                    && nm.kind() == "identifier" =>
            {
                let name = self.text(nm);
                let sig = collapse(self.text(n), 120);
                let kind = if sig.contains("const ") || sig.contains("constexpr ") {
                    SymKind::Constant
                } else {
                    SymKind::Variable
                };
                let extra = if sig.starts_with("extern") {
                    flags::DECL
                } else {
                    0
                };
                let idx = self.push(n, name, kind, EMPTY, Some(sig), extra);
                self.enter(idx, n, nm.id());
            }
            _ => self.children(n),
        }
    }

    fn c_field_decl(&mut self, n: Node<'a>) {
        self.bind(n);
        let mut c = n.walk();
        let decls: Vec<Node> = n.children_by_field_name("declarator", &mut c).collect();
        let mut first = Option::None;
        let mut skip = usize::MAX;
        for d in decls {
            if let Some((nm, _, is_fn)) = self.c_declarator(d) {
                let name = self.text(nm);
                let (kind, extra) = if is_fn {
                    (self.member_kind(SymKind::Method, name), flags::DECL)
                } else {
                    (SymKind::Field, 0)
                };
                let sig = collapse(self.text(n), 160);
                let idx = self.push(n, name, kind, EMPTY, Some(sig), extra);
                if first.is_none() {
                    first = Some(idx);
                    skip = nm.id();
                }
            }
        }
        match first {
            Some(idx) => self.enter(idx, n, skip),
            Option::None => self.children(n),
        }
    }

    fn c_typedef(&mut self, n: Node<'a>) {
        let Some((nm, _, _)) = n
            .child_by_field_name("declarator")
            .and_then(|d| self.c_declarator(d))
        else {
            return self.children(n);
        };
        let ty = n.child_by_field_name("type");
        let anon_record = ty.filter(|t| {
            t.child_by_field_name("body").is_some() && t.child_by_field_name("name").is_none()
        });
        let name = self.text(nm);
        let (kind, sig) = match anon_record.map(|t| t.kind()) {
            Some("struct_specifier") => (SymKind::Struct, format!("typedef struct {name}")),
            Some("union_specifier") => (SymKind::Union, format!("typedef union {name}")),
            Some("enum_specifier") => (SymKind::Enum, format!("typedef enum {name}")),
            _ => (SymKind::TypeAlias, collapse(self.text(n), 140)),
        };
        let idx = self.push(n, name, kind, EMPTY, Some(sig), 0);
        self.enter(idx, n, nm.id());
    }

    // ---------------------------------------------------------------- ruby

    fn ruby_call(&mut self, n: Node<'a>) {
        let method = n
            .child_by_field_name("method")
            .map(|m| self.text(m))
            .unwrap_or("");
        let receiver = n.child_by_field_name("receiver");
        let args = n.child_by_field_name("arguments");
        let first = args.and_then(|a| a.named_child(0));
        if receiver.is_none() {
            match method {
                "require" | "require_relative" | "load" => {
                    if let Some(a) = first.filter(|a| a.kind() == "string") {
                        let path = unquote(self.text(a));
                        let module = if method == "require_relative" && !path.starts_with('.') {
                            format!("./{path}")
                        } else {
                            path.to_string()
                        };
                        self.add_import(&module, vec![], Self::line(n), false);
                        return;
                    }
                }
                "include" | "extend" | "prepend" => {
                    // Mixins are how Ruby types inherit behaviour.
                    if let Some(a) = args {
                        if self.cur_kind().is_type() || self.cur_kind() == SymKind::Module {
                            self.heritage(a, RefKind::Extends, true);
                            return;
                        }
                    }
                }
                "attr_accessor" | "attr_reader" | "attr_writer" => {
                    if let Some(a) = args {
                        let mut c = a.walk();
                        let syms: Vec<Node> = a.named_children(&mut c).collect();
                        for sy in syms {
                            let name = self.text(sy).trim_start_matches(':');
                            let sig = format!("{method} :{name}");
                            self.push(n, name, SymKind::Field, EMPTY, Some(sig), 0);
                        }
                        return;
                    }
                }
                _ => {}
            }
        }
        let rspec_recv = receiver.is_none_or(|r| self.text(r) == "RSpec");
        if rspec_recv
            && matches!(
                method,
                "describe" | "context" | "it" | "specify" | "feature" | "scenario" | "test"
            )
            && n.child_by_field_name("block").is_some()
        {
            if let Some(a) = first {
                let name = collapse(unquote(self.text(a)), 100);
                let sig = format!("{method} {}", collapse(self.text(a), 110));
                let idx = self.push(n, &name, SymKind::Test, EMPTY, Some(sig), flags::TEST);
                return self.enter(idx, n, usize::MAX);
            }
        }
        self.call(n, RefKind::Call);
    }

    // ----------------------------------------------------------------- php

    fn php_use(&mut self, n: Node<'a>, prefix: &str) {
        let line = Self::line(n);
        let mut group_prefix = prefix.to_string();
        let mut c = n.walk();
        let kids: Vec<Node> = n.named_children(&mut c).collect();
        for k in kids {
            match k.kind() {
                "namespace_name" => {
                    group_prefix = self.text(k).trim_matches('\\').to_string();
                }
                "namespace_use_group" => self.php_use(k, &group_prefix),
                "namespace_use_clause" => {
                    let mut path = String::new();
                    let mut alias = "";
                    let mut cc = k.walk();
                    for part in k.named_children(&mut cc) {
                        match part.kind() {
                            "qualified_name" | "name" if path.is_empty() => {
                                path = self.text(part).trim_matches('\\').to_string()
                            }
                            "namespace_aliasing_clause" => {
                                alias = part.named_child(0).map(|a| self.text(a)).unwrap_or("")
                            }
                            "name" => alias = self.text(part),
                            _ => {}
                        }
                    }
                    if !group_prefix.is_empty() {
                        path = format!("{group_prefix}\\{path}");
                    }
                    match path.rsplit_once('\\') {
                        Some((module, name)) => {
                            let (module, name) = (module.to_string(), name.to_string());
                            self.add_import(&module, vec![(s(&name), s(alias))], line, false)
                        }
                        Option::None => {
                            let p = path.clone();
                            self.add_import(&p, vec![(s(&p), s(alias))], line, false)
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
