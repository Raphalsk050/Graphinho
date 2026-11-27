//! Data model shared by the extractor, the resolver and the queries.
//!
//! Strings are `Cow<'static, str>`: borrowed straight out of the snapshot
//! buffer when loaded from disk, owned when freshly extracted.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;

pub type Str = Cow<'static, str>;
pub const NONE: u32 = u32::MAX;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Go,
    Java,
    C,
    Cpp,
    CSharp,
    Ruby,
    Php,
    Kotlin,
    Swift,
    Scala,
    Dart,
    Lua,
    Bash,
}

pub const LANG_COUNT: usize = 18;

pub const ALL_LANGS: [Lang; LANG_COUNT] = [
    Lang::Rust,
    Lang::Python,
    Lang::JavaScript,
    Lang::TypeScript,
    Lang::Tsx,
    Lang::Go,
    Lang::Java,
    Lang::C,
    Lang::Cpp,
    Lang::CSharp,
    Lang::Ruby,
    Lang::Php,
    Lang::Kotlin,
    Lang::Swift,
    Lang::Scala,
    Lang::Dart,
    Lang::Lua,
    Lang::Bash,
];

impl Lang {
    pub fn name(self) -> &'static str {
        match self {
            Lang::Rust => "rust",
            Lang::Python => "python",
            Lang::JavaScript => "javascript",
            Lang::TypeScript => "typescript",
            Lang::Tsx => "tsx",
            Lang::Go => "go",
            Lang::Java => "java",
            Lang::C => "c",
            Lang::Cpp => "cpp",
            Lang::CSharp => "csharp",
            Lang::Ruby => "ruby",
            Lang::Php => "php",
            Lang::Kotlin => "kotlin",
            Lang::Swift => "swift",
            Lang::Scala => "scala",
            Lang::Dart => "dart",
            Lang::Lua => "lua",
            Lang::Bash => "bash",
        }
    }

    /// Languages in the same family can reference each other's symbols.
    pub fn family(self) -> u8 {
        match self {
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => 100,
            Lang::C | Lang::Cpp => 101,
            Lang::Java | Lang::Kotlin | Lang::Scala => 102,
            other => other as u8,
        }
    }

    pub fn from_ext(ext: &str) -> Option<Lang> {
        Some(match ext {
            "rs" => Lang::Rust,
            "py" | "pyi" => Lang::Python,
            "js" | "mjs" | "cjs" | "jsx" => Lang::JavaScript,
            "ts" | "mts" | "cts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "go" => Lang::Go,
            "java" => Lang::Java,
            "c" => Lang::C,
            "h" => Lang::Cpp,
            "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "inl" | "ipp" => Lang::Cpp,
            "cs" => Lang::CSharp,
            "rb" | "rake" => Lang::Ruby,
            "php" => Lang::Php,
            "kt" | "kts" => Lang::Kotlin,
            "swift" => Lang::Swift,
            "scala" | "sc" => Lang::Scala,
            "dart" => Lang::Dart,
            "lua" => Lang::Lua,
            "sh" | "bash" | "zsh" => Lang::Bash,
            _ => return None,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum SymKind {
    File,
    Module,
    Namespace,
    Class,
    Struct,
    Interface,
    Trait,
    Enum,
    Union,
    TypeAlias,
    Function,
    Method,
    Constructor,
    Field,
    Property,
    Variant,
    Constant,
    Variable,
    Macro,
    Impl,
    Test,
}

impl SymKind {
    pub fn name(self) -> &'static str {
        match self {
            SymKind::File => "file",
            SymKind::Module => "module",
            SymKind::Namespace => "namespace",
            SymKind::Class => "class",
            SymKind::Struct => "struct",
            SymKind::Interface => "interface",
            SymKind::Trait => "trait",
            SymKind::Enum => "enum",
            SymKind::Union => "union",
            SymKind::TypeAlias => "type",
            SymKind::Function => "fn",
            SymKind::Method => "method",
            SymKind::Constructor => "ctor",
            SymKind::Field => "field",
            SymKind::Property => "prop",
            SymKind::Variant => "variant",
            SymKind::Constant => "const",
            SymKind::Variable => "var",
            SymKind::Macro => "macro",
            SymKind::Impl => "impl",
            SymKind::Test => "test",
        }
    }

    pub fn parse(s: &str) -> Option<SymKind> {
        const ALL: [SymKind; 21] = [
            SymKind::File,
            SymKind::Module,
            SymKind::Namespace,
            SymKind::Class,
            SymKind::Struct,
            SymKind::Interface,
            SymKind::Trait,
            SymKind::Enum,
            SymKind::Union,
            SymKind::TypeAlias,
            SymKind::Function,
            SymKind::Method,
            SymKind::Constructor,
            SymKind::Field,
            SymKind::Property,
            SymKind::Variant,
            SymKind::Constant,
            SymKind::Variable,
            SymKind::Macro,
            SymKind::Impl,
            SymKind::Test,
        ];
        let s = s.to_ascii_lowercase();
        ALL.into_iter()
            .find(|k| k.name() == s)
            .or(match s.as_str() {
                "function" | "func" => Some(SymKind::Function),
                "constructor" => Some(SymKind::Constructor),
                "property" => Some(SymKind::Property),
                "constant" => Some(SymKind::Constant),
                "variable" => Some(SymKind::Variable),
                "typealias" | "alias" => Some(SymKind::TypeAlias),
                _ => None,
            })
    }

    /// A type-like container whose members are addressed through it.
    pub fn is_type(self) -> bool {
        matches!(
            self,
            SymKind::Class
                | SymKind::Struct
                | SymKind::Interface
                | SymKind::Trait
                | SymKind::Enum
                | SymKind::Union
                | SymKind::TypeAlias
                | SymKind::Impl
        )
    }

    pub fn is_callable(self) -> bool {
        matches!(
            self,
            SymKind::Function | SymKind::Method | SymKind::Constructor | SymKind::Test
        )
    }

    pub fn is_member(self) -> bool {
        matches!(
            self,
            SymKind::Method
                | SymKind::Constructor
                | SymKind::Field
                | SymKind::Property
                | SymKind::Variant
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum RefKind {
    Call,
    New,
    Type,
    Extends,
    Implements,
    Use,
    Macro,
    Decorator,
    Import,
}

impl RefKind {
    pub fn name(self) -> &'static str {
        match self {
            RefKind::Call => "call",
            RefKind::New => "new",
            RefKind::Type => "type",
            RefKind::Extends => "extends",
            RefKind::Implements => "implements",
            RefKind::Use => "use",
            RefKind::Macro => "macro",
            RefKind::Decorator => "decorator",
            RefKind::Import => "import",
        }
    }
}

pub mod flags {
    pub const PUBLIC: u8 = 1;
    /// Test code: a test function, or anything inside a test module/file.
    pub const TEST: u8 = 2;
    /// Declaration without a body (C/C++ prototypes, `mod x;`).
    pub const DECL: u8 = 4;
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SymDef {
    #[serde(deserialize_with = "de_str")]
    pub name: Cow<'static, str>,
    pub kind: SymKind,
    /// Local index of the enclosing symbol in the same file, or `NONE`.
    pub parent: u32,
    /// Container named out of line (Go receiver, `Foo::bar` in C++), else empty.
    #[serde(deserialize_with = "de_str")]
    pub scope: Cow<'static, str>,
    pub line: u32,
    pub end_line: u32,
    #[serde(deserialize_with = "de_str")]
    pub sig: Cow<'static, str>,
    #[serde(deserialize_with = "de_str")]
    pub doc: Cow<'static, str>,
    /// Declared type of a field/variable, or return type of a callable.
    #[serde(deserialize_with = "de_str")]
    pub ty: Cow<'static, str>,
    pub flags: u8,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RefSite {
    #[serde(deserialize_with = "de_str")]
    pub name: Cow<'static, str>,
    /// Receiver or path in front of the name (`self`, `Foo`, `a::b`), else empty.
    #[serde(deserialize_with = "de_str")]
    pub qual: Cow<'static, str>,
    pub kind: RefKind,
    pub line: u32,
    /// Local index of the enclosing symbol (0 is the file itself).
    pub from: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Import {
    #[serde(deserialize_with = "de_str")]
    pub module: Cow<'static, str>,
    /// `(name, alias)` pairs; alias is empty when there is none.
    pub names: Vec<(Cow<'static, str>, Cow<'static, str>)>,
    pub line: u32,
    pub wildcard: bool,
    /// Set by the resolver: true when the module maps to a file in the repo.
    pub internal: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FileFacts {
    pub symbols: Vec<SymDef>,
    pub refs: Vec<RefSite>,
    pub imports: Vec<Import>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileRec {
    #[serde(deserialize_with = "de_str")]
    pub path: Cow<'static, str>,
    pub lang: Lang,
    pub size: u64,
    pub mtime: i64,
    pub lines: u32,
    pub is_test: bool,
    pub facts: FileFacts,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct Edge {
    pub from: u32,
    pub to: u32,
    pub line: u32,
    pub kind: RefKind,
    /// 3 = exact (same file, explicit import, self), 2 = likely, 1 = by name only.
    pub conf: u8,
}

pub const SNAPSHOT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Default)]
pub struct Snapshot {
    pub version: u32,
    pub files: Vec<FileRec>,
    pub edges: Vec<Edge>,
    /// Symbol ids sorted by `(name, id)`.
    pub by_name: Vec<u32>,
    /// Refs that matched no symbol in the repo (external or dynamic).
    pub unresolved: u64,
}

/// Deserializes a string without copying it.
///
/// Contract: snapshots are only ever decoded from a buffer that has been
/// leaked for the life of the process (see `index::load`), so extending the
/// borrow to `'static` is sound.
fn de_str<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Str, D::Error> {
    struct V;
    impl<'de> serde::de::Visitor<'de> for V {
        type Value = Str;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a string")
        }
        fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Str, E> {
            // SAFETY: see the contract above.
            Ok(Cow::Borrowed(unsafe {
                std::mem::transmute::<&'de str, &'static str>(v)
            }))
        }
        fn visit_str<E>(self, v: &str) -> Result<Str, E> {
            Ok(Cow::Owned(v.to_string()))
        }
    }
    d.deserialize_str(V)
}

pub fn s(v: &str) -> Str {
    Cow::Owned(v.to_string())
}

pub const EMPTY: Str = Cow::Borrowed("");
