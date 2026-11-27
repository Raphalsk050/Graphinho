//! Per-language grammar and the table that maps grammar node kinds to roles.
//!
//! The extractor never compares kind strings while walking: each language
//! gets a `Vec<Role>` indexed by the grammar's numeric kind id, built once.

use crate::model::{ALL_LANGS, Lang, RefKind, SymKind};
use std::sync::OnceLock;
use tree_sitter::Language;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    None,
    /// Never descended into (attributes, package clauses).
    Skip,
    Comment,
    /// Definition whose name is the `name` field.
    Def(SymKind),
    /// C-family record: a definition only when it has a body.
    Record(SymKind),
    Call,
    New,
    Decorator,
    /// Every type name below this node is a base of the enclosing symbol.
    Heritage(RefKind),
    /// `path::name` style reference.
    Scoped(RefKind),
    /// `object.name` style access.
    Member,
    TypeIdent,
    Ident,
    /// Declares a typed local or parameter (feeds receiver type inference).
    Bind,
    Sp(Sp),
}

/// Nodes that need language-specific handling.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sp {
    RustImpl,
    RustUse,
    RustMod,
    RustMacro,
    RustTokenTree,
    PyAssign,
    PyImport,
    PyFromImport,
    JsVarDecl,
    JsField,
    JsCall,
    JsImport,
    JsExport,
    JsJsx,
    TsEnumBody,
    GoMethod,
    GoTypeSpec,
    GoValueSpec,
    GoField,
    GoImport,
    DeclFields,
    JavaImport,
    CsUsing,
    CFunc,
    CDecl,
    CFieldDecl,
    CTypedef,
    CInclude,
    RubyCall,
    RubyAssign,
    PhpProperty,
    PhpConst,
    PhpUse,
    PhpScoped,
    KtClass,
    KtParam,
    KtCtor,
    KtProperty,
    KtEnumEntry,
    KtTypeAlias,
    KtImport,
    KtUserType,
    SwiftClass,
    SwiftInit,
    SwiftProperty,
    SwiftEnumEntry,
    SwiftImport,
    SwiftParam,
    ScalaVal,
    ScalaClassParam,
    ScalaImport,
    ScalaCall,
    DartFunc,
    DartSig,
    DartVar,
    DartParam,
    DartImport,
    DartCall,
    DartExtension,
    DartTypedef,
    LuaFunc,
    LuaAssign,
    LuaCall,
    BashCommand,
    BashVar,
}

pub struct LangTable {
    pub language: Language,
    pub roles: Vec<Role>,
    /// Spec entries that name no node kind in the grammar (a spec bug).
    pub missing: Vec<&'static str>,
}

use Role::*;
use SymKind as K;

const RUST: &[(&str, Role)] = &[
    ("function_item", Def(K::Function)),
    ("function_signature_item", Def(K::Function)),
    ("struct_item", Def(K::Struct)),
    ("enum_item", Def(K::Enum)),
    ("union_item", Def(K::Union)),
    ("trait_item", Def(K::Trait)),
    ("type_item", Def(K::TypeAlias)),
    ("associated_type", Def(K::TypeAlias)),
    ("const_item", Def(K::Constant)),
    ("static_item", Def(K::Constant)),
    ("macro_definition", Def(K::Macro)),
    ("enum_variant", Def(K::Variant)),
    ("field_declaration", Def(K::Field)),
    ("mod_item", Sp(Sp::RustMod)),
    ("impl_item", Sp(Sp::RustImpl)),
    ("use_declaration", Sp(Sp::RustUse)),
    ("macro_invocation", Sp(Sp::RustMacro)),
    ("token_tree", Sp(Sp::RustTokenTree)),
    ("call_expression", Call),
    ("struct_expression", New),
    ("scoped_identifier", Scoped(RefKind::Use)),
    ("scoped_type_identifier", Scoped(RefKind::Type)),
    ("field_expression", Member),
    ("type_identifier", TypeIdent),
    ("identifier", Ident),
    ("parameter", Bind),
    ("let_declaration", Bind),
    ("attribute_item", Skip),
    ("inner_attribute_item", Skip),
    ("line_comment", Comment),
    ("block_comment", Comment),
];

const PYTHON: &[(&str, Role)] = &[
    ("function_definition", Def(K::Function)),
    ("class_definition", Def(K::Class)),
    ("assignment", Sp(Sp::PyAssign)),
    ("import_statement", Sp(Sp::PyImport)),
    ("import_from_statement", Sp(Sp::PyFromImport)),
    ("future_import_statement", Skip),
    ("typed_parameter", Bind),
    ("typed_default_parameter", Bind),
    ("call", Call),
    ("attribute", Member),
    ("identifier", Ident),
    ("comment", Comment),
];

const JS: &[(&str, Role)] = &[
    ("function_declaration", Def(K::Function)),
    ("generator_function_declaration", Def(K::Function)),
    ("class_declaration", Def(K::Class)),
    ("method_definition", Def(K::Method)),
    ("field_definition", Sp(Sp::JsField)),
    ("variable_declarator", Sp(Sp::JsVarDecl)),
    ("call_expression", Sp(Sp::JsCall)),
    ("new_expression", New),
    ("import_statement", Sp(Sp::JsImport)),
    ("export_statement", Sp(Sp::JsExport)),
    ("class_heritage", Heritage(RefKind::Extends)),
    ("member_expression", Member),
    ("jsx_opening_element", Sp(Sp::JsJsx)),
    ("jsx_self_closing_element", Sp(Sp::JsJsx)),
    ("identifier", Ident),
    ("comment", Comment),
];

const TS_EXTRA: &[(&str, Role)] = &[
    ("class_heritage", None),
    ("interface_declaration", Def(K::Interface)),
    ("type_alias_declaration", Def(K::TypeAlias)),
    ("enum_declaration", Def(K::Enum)),
    ("abstract_class_declaration", Def(K::Class)),
    ("method_signature", Def(K::Method)),
    ("abstract_method_signature", Def(K::Method)),
    ("function_signature", Def(K::Function)),
    ("property_signature", Def(K::Field)),
    ("public_field_definition", Sp(Sp::JsField)),
    ("internal_module", Def(K::Namespace)),
    ("module", Def(K::Namespace)),
    ("enum_assignment", Def(K::Variant)),
    ("enum_body", Sp(Sp::TsEnumBody)),
    ("extends_clause", Heritage(RefKind::Extends)),
    ("implements_clause", Heritage(RefKind::Implements)),
    ("extends_type_clause", Heritage(RefKind::Extends)),
    ("required_parameter", Bind),
    ("optional_parameter", Bind),
    ("type_identifier", TypeIdent),
];

const GO: &[(&str, Role)] = &[
    ("function_declaration", Def(K::Function)),
    ("method_declaration", Sp(Sp::GoMethod)),
    ("type_spec", Sp(Sp::GoTypeSpec)),
    ("type_alias", Sp(Sp::GoTypeSpec)),
    ("const_spec", Sp(Sp::GoValueSpec)),
    ("var_spec", Sp(Sp::GoValueSpec)),
    ("field_declaration", Sp(Sp::GoField)),
    ("method_elem", Def(K::Method)),
    ("import_spec", Sp(Sp::GoImport)),
    ("parameter_declaration", Bind),
    ("short_var_declaration", Bind),
    ("call_expression", Call),
    ("composite_literal", New),
    ("qualified_type", Scoped(RefKind::Type)),
    ("selector_expression", Member),
    ("type_identifier", TypeIdent),
    ("identifier", Ident),
    ("package_clause", Skip),
    ("comment", Comment),
];

const JAVA: &[(&str, Role)] = &[
    ("class_declaration", Def(K::Class)),
    ("interface_declaration", Def(K::Interface)),
    ("enum_declaration", Def(K::Enum)),
    ("record_declaration", Def(K::Class)),
    ("annotation_type_declaration", Def(K::Interface)),
    ("method_declaration", Def(K::Method)),
    ("constructor_declaration", Def(K::Constructor)),
    ("compact_constructor_declaration", Def(K::Constructor)),
    ("enum_constant", Def(K::Variant)),
    ("field_declaration", Sp(Sp::DeclFields)),
    ("constant_declaration", Sp(Sp::DeclFields)),
    ("method_invocation", Call),
    ("object_creation_expression", New),
    ("superclass", Heritage(RefKind::Extends)),
    ("super_interfaces", Heritage(RefKind::Implements)),
    ("extends_interfaces", Heritage(RefKind::Extends)),
    ("import_declaration", Sp(Sp::JavaImport)),
    ("marker_annotation", Decorator),
    ("annotation", Decorator),
    ("formal_parameter", Bind),
    ("local_variable_declaration", Bind),
    ("field_access", Member),
    ("type_identifier", TypeIdent),
    ("identifier", Ident),
    ("package_declaration", Skip),
    ("line_comment", Comment),
    ("block_comment", Comment),
];

const CSHARP: &[(&str, Role)] = &[
    ("namespace_declaration", Def(K::Namespace)),
    ("file_scoped_namespace_declaration", Def(K::Namespace)),
    ("class_declaration", Def(K::Class)),
    ("interface_declaration", Def(K::Interface)),
    ("struct_declaration", Def(K::Struct)),
    ("enum_declaration", Def(K::Enum)),
    ("record_declaration", Def(K::Class)),
    ("delegate_declaration", Def(K::TypeAlias)),
    ("method_declaration", Def(K::Method)),
    ("constructor_declaration", Def(K::Constructor)),
    ("property_declaration", Def(K::Property)),
    ("enum_member_declaration", Def(K::Variant)),
    ("local_function_statement", Def(K::Function)),
    ("field_declaration", Sp(Sp::DeclFields)),
    ("event_field_declaration", Sp(Sp::DeclFields)),
    ("invocation_expression", Call),
    ("object_creation_expression", New),
    ("base_list", Heritage(RefKind::Extends)),
    ("using_directive", Sp(Sp::CsUsing)),
    ("parameter", Bind),
    ("variable_declaration", Bind),
    ("attribute", Decorator),
    ("member_access_expression", Member),
    ("identifier", Ident),
    ("comment", Comment),
];

const C: &[(&str, Role)] = &[
    ("function_definition", Sp(Sp::CFunc)),
    ("declaration", Sp(Sp::CDecl)),
    ("field_declaration", Sp(Sp::CFieldDecl)),
    ("struct_specifier", Record(K::Struct)),
    ("union_specifier", Record(K::Union)),
    ("enum_specifier", Record(K::Enum)),
    ("enumerator", Def(K::Variant)),
    ("type_definition", Sp(Sp::CTypedef)),
    ("preproc_def", Def(K::Macro)),
    ("preproc_function_def", Def(K::Macro)),
    ("preproc_include", Sp(Sp::CInclude)),
    ("parameter_declaration", Bind),
    ("call_expression", Call),
    ("field_expression", Member),
    ("type_identifier", TypeIdent),
    ("identifier", Ident),
    ("comment", Comment),
];

const CPP_EXTRA: &[(&str, Role)] = &[
    ("class_specifier", Record(K::Class)),
    ("namespace_definition", Def(K::Namespace)),
    ("alias_declaration", Def(K::TypeAlias)),
    ("concept_definition", Def(K::Interface)),
    ("base_class_clause", Heritage(RefKind::Extends)),
    ("new_expression", New),
    ("qualified_identifier", Scoped(RefKind::Use)),
];

const RUBY: &[(&str, Role)] = &[
    ("class", Def(K::Class)),
    ("module", Def(K::Module)),
    ("method", Def(K::Method)),
    ("singleton_method", Def(K::Method)),
    ("call", Sp(Sp::RubyCall)),
    ("assignment", Sp(Sp::RubyAssign)),
    ("scope_resolution", Scoped(RefKind::Type)),
    ("constant", TypeIdent),
    ("identifier", Ident),
    ("comment", Comment),
];

const PHP: &[(&str, Role)] = &[
    ("namespace_definition", Def(K::Namespace)),
    ("class_declaration", Def(K::Class)),
    ("interface_declaration", Def(K::Interface)),
    ("trait_declaration", Def(K::Trait)),
    ("enum_declaration", Def(K::Enum)),
    ("function_definition", Def(K::Function)),
    ("method_declaration", Def(K::Method)),
    ("enum_case", Def(K::Variant)),
    ("property_declaration", Sp(Sp::PhpProperty)),
    ("const_declaration", Sp(Sp::PhpConst)),
    ("namespace_use_declaration", Sp(Sp::PhpUse)),
    ("base_clause", Heritage(RefKind::Extends)),
    ("class_interface_clause", Heritage(RefKind::Implements)),
    ("use_declaration", Heritage(RefKind::Extends)),
    ("named_type", Heritage(RefKind::Type)),
    ("function_call_expression", Call),
    ("member_call_expression", Call),
    ("nullsafe_member_call_expression", Call),
    ("scoped_call_expression", Call),
    ("object_creation_expression", New),
    ("class_constant_access_expression", Sp(Sp::PhpScoped)),
    ("simple_parameter", Bind),
    ("assignment_expression", Bind),
    ("comment", Comment),
];

const KOTLIN: &[(&str, Role)] = &[
    ("class_declaration", Sp(Sp::KtClass)),
    ("object_declaration", Def(K::Class)),
    ("function_declaration", Def(K::Function)),
    ("secondary_constructor", Sp(Sp::KtCtor)),
    ("property_declaration", Sp(Sp::KtProperty)),
    ("class_parameter", Sp(Sp::KtParam)),
    ("parameter", Sp(Sp::KtParam)),
    ("enum_entry", Sp(Sp::KtEnumEntry)),
    ("type_alias", Sp(Sp::KtTypeAlias)),
    ("import", Sp(Sp::KtImport)),
    ("delegation_specifiers", Heritage(RefKind::Extends)),
    ("call_expression", Call),
    ("navigation_expression", Member),
    ("user_type", Sp(Sp::KtUserType)),
    ("identifier", Ident),
    ("package_header", Skip),
    ("line_comment", Comment),
    ("block_comment", Comment),
];

const SWIFT: &[(&str, Role)] = &[
    ("class_declaration", Sp(Sp::SwiftClass)),
    ("protocol_declaration", Def(K::Interface)),
    ("function_declaration", Def(K::Function)),
    ("protocol_function_declaration", Def(K::Method)),
    ("init_declaration", Sp(Sp::SwiftInit)),
    ("property_declaration", Sp(Sp::SwiftProperty)),
    ("protocol_property_declaration", Sp(Sp::SwiftProperty)),
    ("enum_entry", Sp(Sp::SwiftEnumEntry)),
    ("typealias_declaration", Def(K::TypeAlias)),
    ("import_declaration", Sp(Sp::SwiftImport)),
    ("inheritance_specifier", Heritage(RefKind::Extends)),
    ("parameter", Sp(Sp::SwiftParam)),
    ("call_expression", Call),
    ("navigation_expression", Member),
    ("type_identifier", TypeIdent),
    ("simple_identifier", Ident),
    ("comment", Comment),
    ("multiline_comment", Comment),
];

const SCALA: &[(&str, Role)] = &[
    ("class_definition", Def(K::Class)),
    ("object_definition", Def(K::Class)),
    ("trait_definition", Def(K::Trait)),
    ("enum_definition", Def(K::Enum)),
    ("function_definition", Def(K::Function)),
    ("function_declaration", Def(K::Function)),
    ("type_definition", Def(K::TypeAlias)),
    ("val_definition", Sp(Sp::ScalaVal)),
    ("var_definition", Sp(Sp::ScalaVal)),
    ("val_declaration", Sp(Sp::ScalaVal)),
    ("var_declaration", Sp(Sp::ScalaVal)),
    ("class_parameter", Sp(Sp::ScalaClassParam)),
    ("parameter", Bind),
    ("extends_clause", Heritage(RefKind::Extends)),
    ("import_declaration", Sp(Sp::ScalaImport)),
    ("call_expression", Sp(Sp::ScalaCall)),
    ("instance_expression", New),
    ("field_expression", Member),
    ("type_identifier", TypeIdent),
    ("identifier", Ident),
    ("package_clause", Skip),
    ("comment", Comment),
    ("block_comment", Comment),
];

const DART: &[(&str, Role)] = &[
    ("class_declaration", Def(K::Class)),
    ("mixin_declaration", Def(K::Trait)),
    ("enum_declaration", Def(K::Enum)),
    ("enum_entry", Def(K::Variant)),
    ("extension_declaration", Sp(Sp::DartExtension)),
    ("type_alias", Sp(Sp::DartTypedef)),
    ("function_declaration", Sp(Sp::DartFunc)),
    ("method_declaration", Sp(Sp::DartFunc)),
    ("function_signature", Sp(Sp::DartSig)),
    ("getter_signature", Sp(Sp::DartSig)),
    ("setter_signature", Sp(Sp::DartSig)),
    ("constructor_signature", Sp(Sp::DartSig)),
    ("factory_constructor_signature", Sp(Sp::DartSig)),
    ("initialized_identifier", Sp(Sp::DartVar)),
    ("static_final_declaration", Sp(Sp::DartVar)),
    ("initialized_variable_declaration", Sp(Sp::DartVar)),
    ("local_function_declaration", Sp(Sp::DartFunc)),
    ("new_expression", New),
    ("const_object_expression", New),
    ("formal_parameter", Sp(Sp::DartParam)),
    ("import_specification", Sp(Sp::DartImport)),
    ("call_expression", Sp(Sp::DartCall)),
    ("member_expression", Member),
    ("type_identifier", TypeIdent),
    ("identifier", Ident),
    ("comment", Comment),
    ("documentation_comment", Comment),
];

const LUA: &[(&str, Role)] = &[
    ("function_declaration", Sp(Sp::LuaFunc)),
    ("assignment_statement", Sp(Sp::LuaAssign)),
    ("function_call", Sp(Sp::LuaCall)),
    ("dot_index_expression", Member),
    ("identifier", Ident),
    ("comment", Comment),
];

const BASH: &[(&str, Role)] = &[
    ("function_definition", Def(K::Function)),
    ("command", Sp(Sp::BashCommand)),
    ("variable_assignment", Sp(Sp::BashVar)),
    ("variable_name", Ident),
    ("comment", Comment),
];

fn specs(lang: Lang) -> Vec<&'static [(&'static str, Role)]> {
    match lang {
        Lang::Rust => vec![RUST],
        Lang::Python => vec![PYTHON],
        Lang::JavaScript => vec![JS],
        Lang::TypeScript | Lang::Tsx => vec![JS, TS_EXTRA],
        Lang::Go => vec![GO],
        Lang::Java => vec![JAVA],
        Lang::C => vec![C],
        Lang::Cpp => vec![C, CPP_EXTRA],
        Lang::CSharp => vec![CSHARP],
        Lang::Ruby => vec![RUBY],
        Lang::Php => vec![PHP],
        Lang::Kotlin => vec![KOTLIN],
        Lang::Swift => vec![SWIFT],
        Lang::Scala => vec![SCALA],
        Lang::Dart => vec![DART],
        Lang::Lua => vec![LUA],
        Lang::Bash => vec![BASH],
    }
}

fn grammar(lang: Lang) -> Language {
    match lang {
        Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
        Lang::Python => tree_sitter_python::LANGUAGE.into(),
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Lang::Go => tree_sitter_go::LANGUAGE.into(),
        Lang::Java => tree_sitter_java::LANGUAGE.into(),
        Lang::C => tree_sitter_c::LANGUAGE.into(),
        Lang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        Lang::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
        Lang::Ruby => tree_sitter_ruby::LANGUAGE.into(),
        Lang::Php => tree_sitter_php::LANGUAGE_PHP.into(),
        Lang::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
        Lang::Swift => tree_sitter_swift::LANGUAGE.into(),
        Lang::Scala => tree_sitter_scala::LANGUAGE.into(),
        Lang::Dart => tree_sitter_dart::LANGUAGE.into(),
        Lang::Lua => tree_sitter_lua::LANGUAGE.into(),
        Lang::Bash => tree_sitter_bash::LANGUAGE.into(),
    }
}

fn build(lang: Lang) -> LangTable {
    let language = grammar(lang);
    let count = language.node_kind_count();
    let mut roles = vec![Role::None; count];
    let mut missing = Vec::new();
    for spec in specs(lang) {
        for &(name, role) in spec {
            let mut found = false;
            for id in 0..count {
                let id16 = id as u16;
                if language.node_kind_is_named(id16)
                    && language.node_kind_for_id(id16) == Some(name)
                {
                    roles[id] = role;
                    found = true;
                }
            }
            // The JS spec is shared with TypeScript, which lacks a few JS kinds.
            let shared = matches!(lang, Lang::TypeScript | Lang::Tsx)
                && matches!(
                    name,
                    "field_definition" | "jsx_opening_element" | "jsx_self_closing_element"
                );
            if !found && !shared {
                missing.push(name);
            }
        }
    }
    LangTable {
        language,
        roles,
        missing,
    }
}

pub fn table(lang: Lang) -> &'static LangTable {
    static TABLES: [OnceLock<LangTable>; crate::model::LANG_COUNT] =
        [const { OnceLock::new() }; crate::model::LANG_COUNT];
    TABLES[lang as usize].get_or_init(|| build(lang))
}

/// Spec entries that match nothing in their grammar, for `graphinho doctor`.
pub fn spec_problems() -> Vec<(Lang, &'static str)> {
    let mut out = Vec::new();
    for lang in ALL_LANGS {
        for m in &table(lang).missing {
            out.push((lang, *m));
        }
    }
    out
}

pub fn is_test_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let (dir, file) = match lower.rfind('/') {
        Some(i) => (&lower[..i], &lower[i + 1..]),
        Option::None => ("", lower.as_str()),
    };
    for comp in dir.split('/') {
        if matches!(
            comp,
            "test" | "tests" | "__tests__" | "spec" | "specs" | "e2e" | "testing" | "testdata"
        ) {
            return true;
        }
    }
    let stem = file.split('.').next().unwrap_or("");
    if file.contains(".test.") || file.contains(".spec.") || file.contains("_test.") {
        return true;
    }
    if stem.starts_with("test_") || stem.ends_with("_spec") || stem == "conftest" {
        return true;
    }
    // CamelCase suffixes need the original casing.
    let orig = path.rsplit('/').next().unwrap_or(path);
    let orig_stem = orig.split('.').next().unwrap_or("");
    orig_stem.ends_with("Test") || orig_stem.ends_with("Tests") || orig_stem.ends_with("Spec")
}
