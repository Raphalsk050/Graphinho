//! End-to-end checks over the multi-language fixture in `tests/fixtures/poly`.

use crate::extract::type_from_text;
use crate::index::Index;
use crate::model::*;
use crate::query::{self, Opts};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Copies the fixture out of `tests/` so its files are not flagged as tests.
fn copy_fixture(tag: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/poly");
    let dst = std::env::temp_dir().join(format!("graphinho-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dst);
    std::fs::create_dir_all(&dst).unwrap();
    for e in std::fs::read_dir(&src).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_file() {
            std::fs::copy(e.path(), dst.join(e.file_name())).unwrap();
        }
    }
    dst
}

fn idx() -> &'static Index {
    static IDX: OnceLock<Index> = OnceLock::new();
    IDX.get_or_init(|| Index::open(&copy_fixture("shared"), false).unwrap().0)
}

fn find(name: &str, kind: SymKind, file: &str) -> u32 {
    let i = idx();
    *i.named(name)
        .iter()
        .find(|&&id| i.sym(id).kind == kind && i.file(id).path == file)
        .unwrap_or_else(|| panic!("{} {name} not found in {file}", kind.name()))
}

fn callers(id: u32) -> Vec<String> {
    let i = idx();
    let mut v: Vec<String> = i.inc(id).map(|e| i.qualified(e.from)).collect();
    v.sort();
    v.dedup();
    v
}

#[test]
fn grammars_match_the_tables() {
    assert_eq!(crate::lang::spec_problems(), vec![]);
}

#[test]
fn every_language_yields_its_symbols() {
    use SymKind::*;
    let cases: &[(&str, &str, SymKind)] = &[
        ("shapes.rs", "Shape", Trait),
        ("shapes.rs", "Circle", Struct),
        ("shapes.rs", "radius", Field),
        ("shapes.rs", "Round", Variant),
        ("shapes.rs", "MAX", Constant),
        ("shapes.rs", "total", Function),
        ("shapes.rs", "area_works", Function),
        ("service.py", "UserService", Class),
        ("service.py", "__init__", Constructor),
        ("service.py", "find", Method),
        ("service.py", "repo", Field),
        ("service.py", "DEFAULT_LIMIT", Constant),
        ("app.ts", "Options", Interface),
        ("app.ts", "Id", TypeAlias),
        ("app.ts", "Green", Variant),
        ("app.ts", "Widget", Class),
        ("app.ts", "helper", Function),
        ("app.ts", "store", Field),
        ("app.ts", "renders", Test),
        ("server.go", "Server", Struct),
        ("server.go", "Handler", Interface),
        ("server.go", "Start", Method),
        ("server.go", "MaxConn", Constant),
        ("Repo.java", "Repo", Class),
        ("Repo.java", "find", Method),
        ("Repo.java", "LIMIT", Constant),
        ("Repo.java", "FAST", Variant),
        ("Svc.cs", "OrderService", Class),
        ("Svc.cs", "Count", Property),
        ("Svc.cs", "Place", Method),
        ("Svc.cs", "Acme.Services", Namespace),
        ("engine.hpp", "Engine", Class),
        ("engine.hpp", "MAX_ITEMS", Macro),
        ("engine.hpp", "Point", Struct),
        ("engine.cpp", "run", Method),
        ("engine.cpp", "helper", Function),
        ("cart.rb", "Cart", Class),
        ("cart.rb", "add", Method),
        ("cart.rb", "adds items", Test),
        ("Ctl.php", "UserController", Class),
        ("Ctl.php", "show", Method),
        ("Ctl.php", "mailer", Field),
        ("util.js", "Queue", Class),
        ("util.js", "add", Function),
        ("Store.kt", "Store", Class),
        ("Store.kt", "Closeable", Interface),
        ("Store.kt", "add", Method),
        ("Store.kt", "repo", Field),
        ("Store.kt", "LIMIT", Constant),
        ("Store.kt", "FAST", Variant),
        ("Store.kt", "constructor", Constructor),
        ("Store.kt", "validate", Function),
        ("Player.swift", "Drawable", Interface),
        ("Player.swift", "Player", Class),
        ("Player.swift", "Player", Impl),
        ("Player.swift", "Point", Struct),
        ("Player.swift", "init", Constructor),
        ("Player.swift", "custom", Variant),
        ("Player.swift", "engine", Field),
        ("Player.swift", "helper", Function),
        ("Service.scala", "Service", Class),
        ("Service.scala", "Logging", Trait),
        ("Service.scala", "find", Method),
        ("Service.scala", "cache", Field),
        ("Service.scala", "finds user", Test),
        ("cart.dart", "Cart", Class),
        ("cart.dart", "Loggable", Trait),
        ("cart.dart", "add", Method),
        ("cart.dart", "_repo", Field),
        ("cart.dart", "empty", Constructor),
        ("cart.dart", "adds", Test),
        ("queue.lua", "push", Method),
        ("queue.lua", "new", Function),
        ("queue.lua", "MAX", Constant),
        ("queue.lua", "pushes", Test),
        ("deploy.sh", "build", Function),
        ("deploy.sh", "TARGET", Constant),
    ];
    for (file, name, kind) in cases {
        find(name, *kind, file);
    }
}

#[test]
fn rust_impls_fold_into_the_type() {
    let i = idx();
    let out = query::show(i, "Circle", &Opts::default());
    assert!(out.contains("pub fn new(radius: f64) -> Self"), "{out}");
    assert!(out.contains("fn area(&self) -> f64"), "{out}");
    assert!(out.contains("trait Shape"), "{out}");
}

#[test]
fn calls_resolve_within_and_across_scopes() {
    // self.method() in Python
    let wrap = find("_wrap", SymKind::Method, "service.py");
    assert_eq!(callers(wrap), vec!["UserService::find"]);
    // implicit this in Java
    let jfind = find("find", SymKind::Method, "Repo.java");
    assert!(callers(jfind).contains(&"Repo::findsUser".to_string()));
    // receiver typed by its parameter in Go
    let serve = find("Serve", SymKind::Method, "server.go");
    assert!(
        callers(serve).contains(&"Server::Start".to_string()),
        "{:?}",
        callers(serve)
    );
    // out-of-line C++ method calling a free function declared in the header
    let helper = find("helper", SymKind::Function, "engine.cpp");
    assert!(callers(helper).contains(&"eng::Engine::run".to_string()));
}

#[test]
fn same_name_in_other_languages_is_not_linked() {
    let ts = find("helper", SymKind::Function, "app.ts");
    for c in callers(ts) {
        assert!(
            !c.contains("Engine"),
            "C++ caller leaked into TS symbol: {c}"
        );
    }
}

#[test]
fn tests_are_found_through_the_graph() {
    let i = idx();
    let out = query::tests(
        i,
        "Circle::new",
        &Opts {
            depth: 4,
            ..Opts::default()
        },
    );
    assert!(out.contains("area_works"), "{out}");
    let out = query::tests(
        i,
        "app.ts:helper",
        &Opts {
            depth: 4,
            ..Opts::default()
        },
    );
    assert!(out.contains("renders"), "{out}");
}

#[test]
fn overrides_carry_callers_of_the_base_method() {
    let i = idx();
    let out = query::show(i, "Circle::area", &Opts::default());
    assert!(out.contains("overrides"), "{out}");
    assert!(out.contains("Shape::area"), "{out}");
}

#[test]
fn imports_resolve_to_files() {
    let i = idx();
    let out = query::file(i, "engine.cpp", &Opts::default());
    assert!(out.contains("imports: engine.hpp"), "{out}");
}

#[test]
fn selectors_pick_the_right_symbol() {
    let i = idx();
    assert_eq!(query::select(i, "shapes.rs:22").len(), 1);
    assert_eq!(i.sym(query::select(i, "shapes.rs:22")[0]).name, "new");
    assert_eq!(i.sym(query::select(i, "Circle::new")[0]).name, "new");
    assert_eq!(i.sym(query::select(i, "shapes.rs")[0]).kind, SymKind::File);
    assert!(query::show(i, "NoSuchThingAnywhere", &Opts::default()).contains("no symbol matches"));
}

#[test]
fn type_names_are_reduced_to_the_receiver() {
    for (text, want) in [
        ("&mut Foo", "Foo"),
        ("Arc<Mutex<Bar>>", "Bar"),
        ("*cfg.Config", "Config"),
        (": Promise<User>", "User"),
        ("Optional[User]", "User"),
        ("std::unique_ptr<Engine>", "Engine"),
        ("const Vec&", "Vec"),
        ("&'a str", "str"),
        ("\"Repo\"", "Repo"),
        ("[]Item", ""),
    ] {
        assert_eq!(type_from_text(text), want, "for {text:?}");
    }
}

#[test]
fn only_changed_files_are_reparsed() {
    let root = copy_fixture("incremental");
    let (_, st) = Index::open(&root, false).unwrap();
    assert!(st.parsed > 5 && st.changed);
    let (_, st) = Index::open(&root, false).unwrap();
    assert_eq!((st.parsed, st.removed, st.changed), (0, 0, false));

    let file = root.join("service.py");
    let mut src = std::fs::read_to_string(&file).unwrap();
    src.push_str("\n\ndef brand_new_function():\n    return UserService.build(None)\n");
    std::fs::write(&file, src).unwrap();
    let (i, st) = Index::open(&root, false).unwrap();
    assert_eq!(st.parsed, 1);
    assert_eq!(i.named("brand_new_function").len(), 1);

    std::fs::remove_file(root.join("cart.rb")).unwrap();
    let (i, st) = Index::open(&root, false).unwrap();
    assert_eq!((st.parsed, st.removed), (0, 1));
    assert!(i.named("Shop").is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn newer_languages_resolve_their_calls() {
    let has = |callee: u32, caller: &str| {
        let list = callers(callee);
        assert!(list.iter().any(|c| c == caller), "{caller} not in {list:?}");
    };
    // Kotlin: bare call to a top-level function, and a method reached from a test
    has(
        find("validate", SymKind::Function, "Store.kt"),
        "Store::add",
    );
    has(
        find("add", SymKind::Method, "Store.kt"),
        "StoreTest::addsItem",
    );
    // Swift: an extension calls a private method of the type it extends
    has(
        find("reset", SymKind::Method, "Player.swift"),
        "Player::boost",
    );
    has(
        find("helper", SymKind::Function, "Player.swift"),
        "Player::draw",
    );
    // Scala: companion object method, and a test block
    has(
        find("wrap", SymKind::Method, "Service.scala"),
        "Service::find",
    );
    has(
        find("find", SymKind::Method, "Service.scala"),
        "ServiceSpec::finds user",
    );
    // Dart: implicit this from an extension, and a top-level function
    has(find("_reset", SymKind::Method, "cart.dart"), "Cart::boost");
    has(
        find("validate", SymKind::Function, "cart.dart"),
        "Cart::add",
    );
    // Lua: `self:method()` and a local function
    has(find("size", SymKind::Method, "queue.lua"), "Queue::push");
    has(
        find("validate", SymKind::Function, "queue.lua"),
        "Queue::push",
    );
    has(find("push", SymKind::Method, "queue.lua"), "Queue::pushes");
    // Bash: one function calling another
    has(find("build", SymKind::Function, "deploy.sh"), "deploy");
}

#[test]
fn extensions_fold_into_the_type() {
    let i = idx();
    let out = query::show(i, "Player.swift:Player", &Opts::default());
    assert!(out.contains("func boost()"), "{out}");
    assert!(out.contains("Drawable"), "{out}");
}
