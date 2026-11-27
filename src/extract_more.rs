//! Handlers for the languages whose grammars expose few named fields:
//! Kotlin, Swift, Scala, Dart, Lua and Bash.

use super::{Extractor, collapse, type_from_text, unquote};
use crate::lang::Sp;
use crate::model::*;
use tree_sitter::Node;

const TEST_BLOCKS: [&str; 10] = [
    "describe",
    "it",
    "test",
    "group",
    "testWidgets",
    "context",
    "should",
    "property",
    "feature",
    "scenario",
];

impl<'a> Extractor<'a> {
    fn child_of_kind(&self, n: Node<'a>, kinds: &[&str]) -> Option<Node<'a>> {
        let mut c = n.walk();
        n.named_children(&mut c)
            .find(|ch| kinds.contains(&ch.kind()))
    }

    fn has_token(&self, n: Node<'a>, token: &str) -> bool {
        let mut c = n.walk();
        n.children(&mut c).any(|ch| ch.kind() == token)
    }

    /// Records `name: ty` in the local type environment.
    fn bind_pair(&mut self, name: &str, ty_text: &str) {
        let ty = type_from_text(ty_text);
        if !name.is_empty() && !ty.is_empty() {
            self.env
                .push((name.trim_start_matches('$').to_string(), ty));
        }
    }

    /// Declares a value: a field in a type, a constant/variable at file level,
    /// and only a typed local anywhere else.
    fn value_decl(
        &mut self,
        n: Node<'a>,
        name_node: Node<'a>,
        ty: &str,
        constant: bool,
        shown: Node<'a>,
    ) {
        let name = self.text(name_node);
        if !ty.is_empty() {
            self.env.push((name.to_string(), ty.to_string()));
        }
        let cur = self.cur_kind();
        let kind = if cur.is_type() {
            if constant {
                SymKind::Constant
            } else {
                SymKind::Field
            }
        } else if matches!(cur, SymKind::File | SymKind::Namespace | SymKind::Module) {
            if constant {
                SymKind::Constant
            } else {
                SymKind::Variable
            }
        } else {
            return self.children_skipping(n, name_node.id());
        };
        let sig = collapse(self.text(shown).lines().next().unwrap_or(""), 100);
        let idx = self.push(n, name, kind, EMPTY, Some(sig), 0);
        if !ty.is_empty() {
            self.out.symbols[idx as usize].ty = s(ty);
        }
        self.enter(idx, n, name_node.id());
    }

    fn children_skipping(&mut self, n: Node<'a>, skip: usize) {
        let prev = self.skip;
        self.skip = skip;
        self.children(n);
        self.skip = prev;
    }

    /// `describe("x") { ... }` style blocks become test symbols.
    fn test_block(&mut self, n: Node<'a>, label: &str, arg: Option<Node<'a>>) -> bool {
        let head = label.split('.').next().unwrap_or("");
        if label.len() > 24 || !TEST_BLOCKS.contains(&head) {
            return false;
        }
        let Some(arg) = arg else {
            return false;
        };
        if !arg.kind().contains("string") {
            return false;
        }
        let name = collapse(unquote(self.text(arg)), 100);
        if name.is_empty() {
            return false;
        }
        let sig = format!("{label}({})", collapse(self.text(arg), 110));
        let idx = self.push(n, &name, SymKind::Test, EMPTY, Some(sig), flags::TEST);
        self.enter(idx, n, usize::MAX);
        true
    }

    pub(crate) fn special_more(&mut self, n: Node<'a>, sp: Sp) {
        match sp {
            // ------------------------------------------------------ kotlin
            Sp::KtClass => {
                let Some(name_node) = n.child_by_field_name("name") else {
                    return self.children(n);
                };
                let mods = self
                    .child_of_kind(n, &["modifiers"])
                    .map(|m| self.text(m))
                    .unwrap_or("");
                let kind = if self.has_token(n, "interface") || mods.contains("annotation") {
                    SymKind::Interface
                } else if mods.split_whitespace().any(|w| w == "enum") {
                    SymKind::Enum
                } else {
                    SymKind::Class
                };
                let name = self.text(name_node);
                let idx = self.push(n, name, kind, EMPTY, Option::None, 0);
                self.enter(idx, n, name_node.id());
            }
            Sp::KtParam => {
                let Some(name_node) = self.child_of_kind(n, &["identifier"]) else {
                    return self.children(n);
                };
                let ty = self
                    .child_of_kind(n, &["user_type", "nullable_type"])
                    .map(|t| self.text(t))
                    .unwrap_or("");
                let name = self.text(name_node);
                self.bind_pair(name, ty);
                let text = self.text(n);
                let is_prop = n.kind() == "class_parameter"
                    && text.split_whitespace().any(|w| w == "val" || w == "var");
                if is_prop && self.cur_kind().is_type() {
                    let sig = collapse(text, 100);
                    let idx = self.push(n, name, SymKind::Field, EMPTY, Some(sig), 0);
                    self.out.symbols[idx as usize].ty = s(&type_from_text(ty));
                }
                self.children_skipping(n, name_node.id());
            }
            Sp::KtCtor | Sp::SwiftInit => {
                let name = if sp == Sp::KtCtor {
                    "constructor"
                } else {
                    "init"
                };
                let idx = self.push(n, name, SymKind::Constructor, EMPTY, Option::None, 0);
                self.enter(idx, n, usize::MAX);
            }
            Sp::KtProperty => {
                let Some(var) = self.child_of_kind(n, &["variable_declaration"]) else {
                    return self.children(n);
                };
                let Some(name_node) = self.child_of_kind(var, &["identifier"]) else {
                    return self.children(n);
                };
                let mut ty = self
                    .child_of_kind(var, &["user_type", "nullable_type"])
                    .map(|t| type_from_text(self.text(t)))
                    .unwrap_or_default();
                if ty.is_empty() {
                    let last = n.named_child_count().checked_sub(1);
                    if let Some(v) = last.and_then(|i| n.named_child(i as u32)) {
                        if v.id() != var.id() && v.kind() != "modifiers" {
                            ty = self.type_of_value(v);
                        }
                    }
                }
                let text = self.text(n);
                let name = self.text(name_node);
                let constant = text.split_whitespace().take(4).any(|w| w == "const")
                    || (self.cur_kind() == SymKind::File
                        && name.chars().all(|c| !c.is_lowercase()));
                self.value_decl(n, name_node, &ty, constant, n);
            }
            Sp::KtEnumEntry => {
                let Some(name_node) = self.child_of_kind(n, &["identifier"]) else {
                    return self.children(n);
                };
                let name = self.text(name_node);
                let idx = self.push(n, name, SymKind::Variant, EMPTY, Some(name.to_string()), 0);
                self.enter(idx, n, name_node.id());
            }
            Sp::KtTypeAlias => {
                let Some(name_node) = n.child_by_field_name("type") else {
                    return self.children(n);
                };
                let name = self.text(name_node);
                let idx = self.push(n, name, SymKind::TypeAlias, EMPTY, Option::None, 0);
                self.enter(idx, n, name_node.id());
            }
            Sp::KtImport => {
                let text = self.text(n).trim().trim_start_matches("import").trim();
                let (path, alias) = match text.split_once(" as ") {
                    Some((p, a)) => (p.trim(), a.trim()),
                    Option::None => (text, ""),
                };
                let line = Self::line(n);
                if let Some(pkg) = path.strip_suffix(".*") {
                    let pkg = pkg.to_string();
                    self.add_import(&pkg, vec![], line, true);
                } else if let Some((module, name)) = path.rsplit_once('.') {
                    let (module, name) = (module.to_string(), name.to_string());
                    self.add_import(&module, vec![(s(&name), s(alias))], line, false);
                }
            }
            Sp::KtUserType => {
                // `a.b.C<T>`: the last plain identifier is the type.
                let mut c = n.walk();
                let kids: Vec<Node> = n.named_children(&mut c).collect();
                let last_ident = kids
                    .iter()
                    .rev()
                    .find(|k| k.kind() == "identifier")
                    .copied();
                if let Some(id) = last_ident {
                    let name = self.text(id);
                    self.add_ref(name, EMPTY, RefKind::Type, Self::line(n));
                }
                for k in kids {
                    if k.kind() != "identifier" {
                        self.visit(k);
                    }
                }
            }

            // ------------------------------------------------------- swift
            Sp::SwiftClass => {
                let Some(name_node) = n.child_by_field_name("name") else {
                    return self.children(n);
                };
                let kind = if self.has_token(n, "extension") {
                    SymKind::Impl
                } else if self.has_token(n, "struct") {
                    SymKind::Struct
                } else if self.has_token(n, "enum") {
                    SymKind::Enum
                } else {
                    SymKind::Class
                };
                let name = type_from_text(self.text(name_node));
                if name.is_empty() {
                    return self.children(n);
                }
                let idx = self.push(n, &name, kind, EMPTY, Option::None, 0);
                if kind == SymKind::Impl {
                    self.link_owner(idx, &name, Self::line(n));
                }
                self.enter(idx, n, name_node.id());
            }
            Sp::SwiftProperty => {
                let Some(pattern) = n.child_by_field_name("name") else {
                    return self.children(n);
                };
                let name_node = pattern
                    .child_by_field_name("bound_identifier")
                    .unwrap_or(pattern);
                if name_node.child_count() != 0 {
                    return self.children(n);
                }
                let mut ty = self
                    .child_of_kind(n, &["type_annotation"])
                    .map(|t| type_from_text(self.text(t)))
                    .unwrap_or_default();
                if ty.is_empty() {
                    if let Some(v) = n.child_by_field_name("value") {
                        ty = self.type_of_value(v);
                    }
                }
                let text = self.text(n);
                let constant = self.cur_kind() == SymKind::File
                    && text.split_whitespace().take(4).any(|w| w == "let");
                self.value_decl(n, name_node, &ty, constant, n);
            }
            Sp::SwiftEnumEntry => {
                let mut c = n.walk();
                let names: Vec<Node> = n.children_by_field_name("name", &mut c).collect();
                for nm in names {
                    let name = self.text(nm);
                    self.push(n, name, SymKind::Variant, EMPTY, Some(name.to_string()), 0);
                }
                self.children(n);
            }
            Sp::SwiftImport => {
                let count = n.named_child_count();
                if let Some(last) = count.checked_sub(1).and_then(|i| n.named_child(i as u32)) {
                    let module = self.text(last).to_string();
                    self.add_import(&module, vec![], Self::line(n), true);
                }
            }
            Sp::SwiftParam => {
                let mut c = n.walk();
                let parts: Vec<Node> = n.children_by_field_name("name", &mut c).collect();
                let name_node = parts
                    .iter()
                    .find(|p| p.kind() == "simple_identifier")
                    .copied();
                let ty = parts
                    .iter()
                    .find(|p| p.kind() != "simple_identifier")
                    .map(|t| self.text(*t))
                    .unwrap_or("");
                match name_node {
                    Some(nm) => {
                        let name = self.text(nm);
                        self.bind_pair(name, ty);
                        self.children_skipping(n, nm.id());
                    }
                    Option::None => self.children(n),
                }
            }

            // ------------------------------------------------------- scala
            Sp::ScalaVal => {
                let Some(name_node) = n.child_by_field_name("pattern") else {
                    return self.children(n);
                };
                if name_node.child_count() != 0 {
                    return self.children(n);
                }
                let mut ty = n
                    .child_by_field_name("type")
                    .map(|t| type_from_text(self.text(t)))
                    .unwrap_or_default();
                if ty.is_empty() {
                    if let Some(v) = n.child_by_field_name("value") {
                        ty = self.type_of_value(v);
                    }
                }
                let constant = self.cur_kind() == SymKind::File && n.kind().starts_with("val");
                self.value_decl(n, name_node, &ty, constant, n);
            }
            Sp::ScalaClassParam => {
                let Some(name_node) = n.child_by_field_name("name") else {
                    return self.children(n);
                };
                let ty = n
                    .child_by_field_name("type")
                    .map(|t| self.text(t))
                    .unwrap_or("");
                let name = self.text(name_node);
                self.bind_pair(name, ty);
                if self.cur_kind().is_type() {
                    let sig = collapse(self.text(n), 100);
                    let idx = self.push(n, name, SymKind::Field, EMPTY, Some(sig), 0);
                    self.out.symbols[idx as usize].ty = s(&type_from_text(ty));
                }
                self.children_skipping(n, name_node.id());
            }
            Sp::ScalaImport => {
                let line = Self::line(n);
                let mut c = n.walk();
                let path: Vec<&str> = n
                    .children_by_field_name("path", &mut c)
                    .filter(|p| p.is_named())
                    .map(|p| self.text(p))
                    .collect();
                if path.is_empty() {
                    return;
                }
                if self.child_of_kind(n, &["namespace_wildcard"]).is_some() {
                    let module = path.join(".");
                    return self.add_import(&module, vec![], line, true);
                }
                match self.child_of_kind(n, &["namespace_selectors"]) {
                    Some(sel) => {
                        let mut names = Vec::new();
                        let mut wildcard = false;
                        let mut c2 = sel.walk();
                        for k in sel.named_children(&mut c2) {
                            match k.kind() {
                                "identifier" => names.push((s(self.text(k)), EMPTY)),
                                "arrow_renamed_identifier" | "as_renamed_identifier" => {
                                    let nm = k
                                        .child_by_field_name("name")
                                        .map(|x| self.text(x))
                                        .unwrap_or("");
                                    let al = k
                                        .child_by_field_name("alias")
                                        .map(|x| self.text(x))
                                        .unwrap_or("");
                                    names.push((s(nm), s(al)));
                                }
                                "namespace_wildcard" => wildcard = true,
                                _ => {}
                            }
                        }
                        let module = path.join(".");
                        self.add_import(&module, names, line, wildcard);
                    }
                    Option::None if path.len() > 1 => {
                        let module = path[..path.len() - 1].join(".");
                        let name = path[path.len() - 1];
                        self.add_import(&module, vec![(s(name), EMPTY)], line, false);
                    }
                    Option::None => self.add_import(path[0], vec![], line, false),
                }
            }
            Sp::ScalaCall => {
                // test("name") { body }
                if let Some(inner) = n
                    .child_by_field_name("function")
                    .filter(|f| f.kind() == "call_expression")
                {
                    let label = inner
                        .child_by_field_name("function")
                        .map(|f| self.text(f))
                        .unwrap_or("");
                    let arg = inner
                        .child_by_field_name("arguments")
                        .and_then(|a| a.named_child(0));
                    if self.test_block(n, label, arg) {
                        return;
                    }
                }
                self.call(n, RefKind::Call);
            }

            // -------------------------------------------------------- dart
            Sp::DartFunc => {
                let sig = n.child_by_field_name("signature").map(|x| {
                    if x.kind() == "method_signature" {
                        x.named_child(0).unwrap_or(x)
                    } else {
                        x
                    }
                });
                match sig {
                    Some(sig) => self.dart_def(n, sig),
                    Option::None => self.children(n),
                }
            }
            Sp::DartSig => {
                if n.id() == self.inline_sig {
                    self.children(n)
                } else {
                    self.dart_def(n, n)
                }
            }
            Sp::DartVar => {
                let Some(name_node) = n.child_by_field_name("name") else {
                    return self.children(n);
                };
                let decl = n.parent().and_then(|p| p.parent());
                let ty_node = self
                    .child_of_kind(n, &["type"])
                    .or_else(|| decl.and_then(|d| self.child_of_kind(d, &["type"])));
                let mut ty = ty_node
                    .map(|t| type_from_text(self.text(t)))
                    .unwrap_or_default();
                if ty.is_empty() {
                    if let Some(v) = n.child_by_field_name("value") {
                        ty = self.type_of_value(v);
                    }
                }
                let shown = decl
                    .filter(|d| d.kind().contains("declaration") && d.kind() != "class_declaration")
                    .unwrap_or(n);
                let around = self.text(shown);
                let constant = around.split_whitespace().take(3).any(|w| w == "const");
                self.value_decl(n, name_node, &ty, constant, shown);
            }
            Sp::DartParam => {
                let name_node = n.child_by_field_name("name");
                let ty = self
                    .child_of_kind(n, &["type"])
                    .map(|t| self.text(t))
                    .unwrap_or("");
                match name_node {
                    Some(nm) => {
                        let name = self.text(nm);
                        self.bind_pair(name, ty);
                        self.children_skipping(n, nm.id());
                    }
                    Option::None => self.children(n),
                }
            }
            Sp::DartImport => {
                if let Some(uri) = n.child_by_field_name("uri") {
                    let module = unquote(self.text(uri)).to_string();
                    let names = match n.child_by_field_name("alias") {
                        Some(a) => vec![(EMPTY, s(self.text(a)))],
                        Option::None => vec![],
                    };
                    self.add_import(&module, names, Self::line(n), false);
                }
            }
            Sp::DartCall | Sp::LuaCall => {
                let callee = n
                    .child_by_field_name("function")
                    .or_else(|| n.child_by_field_name("name"));
                let label = callee.map(|f| self.text(f)).unwrap_or("");
                let arg = n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0));
                if sp == Sp::LuaCall && label == "require" {
                    if let Some(a) = arg.filter(|a| a.kind() == "string") {
                        let module = unquote(self.text(a)).to_string();
                        return self.add_import(&module, vec![], Self::line(n), false);
                    }
                }
                if self.test_block(n, label, arg) {
                    return;
                }
                self.call(n, RefKind::Call);
            }
            Sp::DartExtension => {
                let Some(on) = n.child_by_field_name("class") else {
                    return self.children(n);
                };
                let name = type_from_text(self.text(on));
                if name.is_empty() {
                    return self.children(n);
                }
                let idx = self.push(n, &name, SymKind::Impl, EMPTY, Option::None, 0);
                self.link_owner(idx, &name, Self::line(n));
                let skip = n
                    .child_by_field_name("name")
                    .map(|x| x.id())
                    .unwrap_or(usize::MAX);
                self.enter(idx, n, skip);
            }
            Sp::DartTypedef => {
                let Some(name_node) = self.child_of_kind(n, &["type_identifier"]) else {
                    return self.children(n);
                };
                let name = self.text(name_node);
                let idx = self.push(n, name, SymKind::TypeAlias, EMPTY, Option::None, 0);
                self.enter(idx, n, name_node.id());
            }

            // --------------------------------------------------------- lua
            Sp::LuaFunc => {
                let Some(name_node) = n.child_by_field_name("name") else {
                    return self.children(n);
                };
                self.lua_function(n, name_node);
            }
            Sp::LuaAssign => {
                let names = self.child_of_kind(n, &["variable_list"]);
                let values = self.child_of_kind(n, &["expression_list"]);
                let name_node = names.and_then(|l| l.child_by_field_name("name"));
                let value = values.and_then(|l| l.child_by_field_name("value"));
                let (Some(name_node), Some(value)) = (name_node, value) else {
                    return self.children(n);
                };
                if value.kind() == "function_definition" {
                    return self.lua_function(n, name_node);
                }
                if value.kind() == "function_call" {
                    let callee = value.child_by_field_name("name").map(|f| self.text(f));
                    let arg = value
                        .child_by_field_name("arguments")
                        .and_then(|a| a.named_child(0))
                        .filter(|a| a.kind() == "string");
                    if let (Some("require"), Some(a)) = (callee, arg) {
                        let module = unquote(self.text(a)).to_string();
                        let alias = self.text(name_node);
                        let names = vec![(EMPTY, s(alias))];
                        return self.add_import(&module, names, Self::line(n), false);
                    }
                }
                if name_node.kind() == "identifier" && self.cur_kind() == SymKind::File {
                    let name = self.text(name_node);
                    if self
                        .out
                        .symbols
                        .iter()
                        .any(|x| x.parent == NONE && x.name == name)
                    {
                        return self.children(n);
                    }
                    let constant = name.chars().all(|c| !c.is_lowercase());
                    return self.value_decl(n, name_node, "", constant, n);
                }
                self.children(n);
            }

            // -------------------------------------------------------- bash
            Sp::BashCommand => {
                let Some(name_node) = n.child_by_field_name("name") else {
                    return self.children(n);
                };
                let name = self.text(name_node);
                if name == "source" || name == "." {
                    if let Some(arg) = n.child_by_field_name("argument") {
                        let text = self.text(arg);
                        if !text.contains('$') {
                            let module = unquote(text).to_string();
                            return self.add_import(&module, vec![], Self::line(n), false);
                        }
                    }
                }
                self.add_ref(name, EMPTY, RefKind::Call, Self::line(n));
                self.children_skipping(n, name_node.id());
            }
            Sp::BashVar => {
                let Some(name_node) = n.child_by_field_name("name") else {
                    return self.children(n);
                };
                let name = self.text(name_node);
                let known = self
                    .out
                    .symbols
                    .iter()
                    .any(|x| x.parent == NONE && x.name == name);
                if self.cur_kind() != SymKind::File || known {
                    return self.children_skipping(n, name_node.id());
                }
                let constant = name.chars().all(|c| !c.is_lowercase());
                self.value_decl(n, name_node, "", constant, n);
            }
            _ => self.children(n),
        }
    }

    /// A Dart function or method: `n` is the whole declaration, `sig` its signature.
    fn dart_def(&mut self, n: Node<'a>, sig: Node<'a>) {
        let mut c = sig.walk();
        let names: Vec<Node> = sig.children_by_field_name("name", &mut c).collect();
        let Some(&name_node) = names.last() else {
            return self.children(n);
        };
        let name = self.text(name_node);
        let kind = if sig.kind().contains("constructor") {
            SymKind::Constructor
        } else {
            self.member_kind(SymKind::Function, name)
        };
        let text = collapse(self.text(sig), 220);
        let idx = self.push(n, name, kind, EMPTY, Some(text), 0);
        if let Some(rt) = sig.child_by_field_name("return_type") {
            self.out.symbols[idx as usize].ty = s(&type_from_text(self.text(rt)));
        }
        let prev = self.inline_sig;
        self.inline_sig = sig.id();
        self.enter(idx, n, name_node.id());
        self.inline_sig = prev;
    }

    /// `function a.b()`, `function a:b()`, `local function f()` and `x = function() end`.
    fn lua_function(&mut self, n: Node<'a>, name_node: Node<'a>) {
        let (name, scope, kind) = match name_node.kind() {
            "dot_index_expression" => (
                name_node
                    .child_by_field_name("field")
                    .map(|x| self.text(x))
                    .unwrap_or(""),
                name_node
                    .child_by_field_name("table")
                    .map(|x| self.text(x))
                    .unwrap_or(""),
                SymKind::Function,
            ),
            "method_index_expression" => (
                name_node
                    .child_by_field_name("method")
                    .map(|x| self.text(x))
                    .unwrap_or(""),
                name_node
                    .child_by_field_name("table")
                    .map(|x| self.text(x))
                    .unwrap_or(""),
                SymKind::Method,
            ),
            _ => (self.text(name_node), "", SymKind::Function),
        };
        if name.is_empty() {
            return self.children(n);
        }
        let scope_last = scope.rsplit('.').next().unwrap_or("");
        let first_line = self.text(n).lines().next().unwrap_or("");
        let head = match first_line.find(')') {
            Some(i) => &first_line[..=i],
            Option::None => first_line,
        };
        let sig = collapse(head, 200);
        let idx = self.push(n, name, kind, s(scope_last), Some(sig), 0);
        self.enter(idx, n, name_node.id());
    }
}
