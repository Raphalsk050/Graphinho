# Graphinho

A code graph built for AI agents. One native binary indexes a repository into symbols,
references, calls, imports, inheritance and tests, then answers the questions an agent
would otherwise spend dozens of file reads on:

- *Where does this feature live, and which tests cover it?*
- *Who calls this, and what does it call?*
- *What breaks if I change this?*
- *What does my diff affect, and which tests should run?*

Answers are compact text: one fact per line, every location as `path:line`.

## Why

Reading files to understand code is the most expensive thing an agent does. Graphinho
moves that work into an index that is:

- **Fast.** Written in Rust, parsing with tree-sitter on all cores. 148k lines index in
  under 100 ms; 1.2 GB of source (26.8k files, 3.7M symbols) in about 11 s.
- **Always current.** Every query first compares the files on disk with the index and
  re-parses only what changed. There is no rebuild step to remember.
- **Complete enough to replace reading.** Signatures, doc comments, members, base types,
  overrides, callers, callees, type usage, tests and source spans come from one call.
- **Honest.** Each link carries a confidence. Links made by name alone are marked `?`.

## Install

Prebuilt binaries for Linux, macOS and Windows (x86-64 and ARM64) are attached to every
[release](https://github.com/Raphalsk050/Graphinho/releases).

```sh
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/Raphalsk050/Graphinho/main/install.sh | sh
```

```powershell
# Windows
irm https://raw.githubusercontent.com/Raphalsk050/Graphinho/main/install.ps1 | iex
```

From source (needs Rust and a C compiler):

```sh
cargo install --git https://github.com/Raphalsk050/Graphinho
```

## Use

Run it inside any repository. The first call builds the index in `.graphinho/`
(git-ignored automatically); later calls update it.

```sh
graphinho overview                      # languages, directories, entry points, hubs
graphinho context "user login"          # symbols, files and tests behind a feature
graphinho search parse config --kind fn
graphinho show UserService              # signature, doc, members, callers, callees, tests
graphinho show UserService::find --source
graphinho refs UserService::find        # every usage with its line of code
graphinho callers find -d 3             # call tree upwards
graphinho callees main -d 2             # call tree downwards
graphinho file src/auth/session.ts      # outline with signatures and reference counts
graphinho deps src/auth/session.ts --reverse
graphinho impact Session                # dependents by file and distance, tests to run
graphinho tests src/auth/session.ts
graphinho changed main                  # what the diff touches, affects, and should test
graphinho path handler Database::query  # shortest dependency chain
```

Selectors accept `name`, `Type::name`, `Type.name`, a file path, `path:line` or
`path:name`. Ambiguous names print the candidates as `path:line`.

Add `--json` to any query for structured output. `--index-dir <dir>` keeps the index
outside the repository, for read-only checkouts.

### Example

```
$ graphinho show Circle
struct Circle  src/shapes.rs:13-15  [public]
  sig: pub struct Circle
  doc: A circle.
  members (3):
    src/shapes.rs:14 field pub radius: f64
    src/shapes.rs:22 pub fn new(radius: f64) -> Self
    src/shapes.rs:28 fn area(&self) -> f64
  extends/implements (1):
    trait Shape  src/shapes.rs:7
  called by (1):
    fn total  src/shapes.rs:34
  tests (1):
    fn tests::area_works  src/shapes.rs:44
```

## Set up a repository for agents

```sh
graphinho init          # writes an AGENTS.md section and a skill file
graphinho init --mcp    # also registers the MCP server in .mcp.json
```

`init` is idempotent: it only rewrites its own marked block. `graphinho guide` prints
the same instructions.

### MCP server

`graphinho mcp` speaks the Model Context Protocol on stdio and exposes every query as a
tool. The index stays in memory and is refreshed between calls.

```json
{ "mcpServers": { "graphinho": { "command": "graphinho", "args": ["mcp"] } } }
```

## Explore visually

```sh
graphinho serve
```

Opens a local page with the file graph (directories collapse automatically in large
repositories), symbol neighbourhoods, search, and a detail panel with the same answers
the CLI gives. The page follows changes on disk.

## Languages

Rust, Python, JavaScript, TypeScript/TSX, Go, Java, Kotlin, Scala, Swift, C, C++, C#,
Ruby, PHP, Dart, Lua and Bash.

## How it works

1. **Discover.** A parallel walk that honours `.gitignore` and `.graphinhoignore`.
2. **Extract.** Each changed file is parsed with tree-sitter and reduced to symbols
   (with signature, doc, span, visibility, declared type), reference sites and imports.
   Extraction is per file, so it parallelises and caches cleanly.
3. **Resolve.** Imports are mapped to files; references are linked to definitions by
   lexical scope, explicit imports, receiver type (parameters, locals, fields, return
   types, inheritance) and package. Every edge gets a confidence.
4. **Query.** The snapshot loads with zero-copy strings and answers from in-memory
   adjacency lists.

## Limits

Resolution is static and name based. Reflection, dynamic dispatch on untyped values,
macro-generated code and build-time code generation can leave links missing; rows marked
`?` are plausible but unverified. For string literals and config keys, use a text search.

## Development

```sh
cargo test            # extraction, resolution and incremental checks on tests/fixtures
cargo build --release
graphinho doctor      # verifies every grammar against the extractor tables
```

Bumping `version` in `Cargo.toml` on `main` publishes a release with binaries for all
platforms. See [AGENTS.md](AGENTS.md) for the layout of the code.

## License

MIT
