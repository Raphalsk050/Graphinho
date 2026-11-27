# Graphinho: notes for agents working on this repository

Graphinho is a Rust binary that indexes source code into a graph and answers queries
about it for AI agents. This file has two parts: how to navigate this repository (with
the tool itself) and how to work on it.

<!-- graphinho:start -->
## Code navigation: use `graphinho` first

This repository is indexed by `graphinho`, a code graph of every symbol, reference,
call, import and test. Query it **before** grepping or opening files: one call answers
what would otherwise take many reads. The index refreshes itself on every call, so it
always matches the files on disk. Never rebuild it by hand.

| You want to | Run |
|---|---|
| get oriented in the repo | `graphinho overview` |
| find where a feature lives (code + tests) | `graphinho context "<words>"` |
| find a symbol | `graphinho search <words> [--kind fn\|class\|...] [--path dir/]` |
| know everything about a symbol | `graphinho show <sel>` (add `--source` for the body) |
| read only its code | `graphinho source <sel>` |
| see every usage with the line of code | `graphinho refs <sel>` |
| walk the call tree up / down | `graphinho callers <sel> -d 3` / `graphinho callees <sel> -d 3` |
| outline a file | `graphinho file <path>` |
| see file dependencies | `graphinho deps <path>` / `graphinho deps <path> --reverse` |
| check the blast radius before editing | `graphinho impact <sel>` |
| find the tests that cover something | `graphinho tests <sel>` |
| see what your diff affects and which tests to run | `graphinho changed [base]` |
| see how A reaches B | `graphinho path <A> <B>` |

**Selectors** (`<sel>`): `name`, `Type::name` or `Type.name`, `path/file.ext`,
`path:line`, `path:name`. When a name is ambiguous the output lists the candidates as
`path:line`; run again with one of them.

**Reading the output**: locations are `path:line`; `<-N` is the number of references;
`xN` a repeated link; `dN` the distance in hops; `[test]` marks test code; a trailing
`?` marks a link made by name only (plausible, not verified).

**Workflow**
1. `overview` once per session in an unfamiliar repo.
2. `context "<feature words>"` or `search` to find the entry points.
3. `show <sel>` for the symbols that matter; add `--source` only when the body is needed.
4. Before editing: `impact <sel>` and `tests <sel>`.
5. After editing: `changed` to list what the diff touches and the tests to run.

**Limits**: links through reflection, dynamic dispatch on untyped values, macros and
generated code can be missing. For string literals, config keys or comments use a
text search instead. `-n <rows>` raises the row limit of any command.
<!-- graphinho:end -->

## Working on Graphinho

### Build, test, run

```sh
cargo build --release          # binary at target/release/graphinho
cargo test                     # fixture-driven tests in src/tests.rs
cargo fmt                      # CI rejects unformatted code
graphinho doctor               # every node kind named in src/lang.rs must exist in its grammar
```

If `graphinho` is not on the PATH, use `target/release/graphinho` (build it first).

### Layout

| File | Role |
|---|---|
| `src/model.rs` | Data model: `SymDef`, `RefSite`, `Import`, `FileRec`, `Edge`, `Snapshot`. Strings are `Cow<'static, str>` borrowed from the leaked snapshot buffer. |
| `src/lang.rs` | Per-language grammar and the table mapping node kinds to `Role`s. Add a language or a construct here first. |
| `src/extract_more.rs` | Handlers for the grammars with few named fields (Kotlin, Swift, Scala, Dart, Lua, Bash). A child module of `extract.rs`. |
| `src/json.rs` | The `--json` form of the queries. |
| `src/extract.rs` | One file in, `FileFacts` out. Generic walker driven by roles, plus `Sp` handlers for language-specific nodes. Also the local type environment used for receiver inference. |
| `src/resolve.rs` | Import-to-file mapping per language and reference scoring (`resolve_ref`). Produces `Edge`s with a confidence. |
| `src/index.rs` | Walk, incremental merge, snapshot load/save, and the in-memory `Index` (adjacency, name lookup). |
| `src/query.rs` | Every query, returning text. Selector parsing lives in `select`. |
| `src/live.rs` | Index kept in memory by long-lived processes, and the name-based query dispatcher shared by MCP and the UI. |
| `src/mcp.rs` | MCP server on stdio. |
| `src/serve.rs`, `ui/index.html` | Local web UI. The page is embedded at build time; `serve --ui-file ui/index.html` reads it from disk while developing. |
| `src/init.rs` | `init` and the agent guide text (`GUIDE`). The block above is generated from it. |
| `tests/fixtures/poly/` | One small file per language; the tests copy it to a temp dir and assert on it. |

### Rules that keep the tool correct

- **Extraction is per file and pure.** It must not look at other files: that is what
  makes the cache valid. Cross-file knowledge belongs in `resolve.rs`.
- **Changing what is extracted or how it is resolved needs no cache handling.** The
  snapshot is tied to the binary (version, size, mtime), so a new build re-indexes.
  Bump `SNAPSHOT_VERSION` only when the serialized layout of `model.rs` changes.
- **Every new construct gets a fixture line and a test.** Add it to the matching file in
  `tests/fixtures/poly/` and to `src/tests.rs`. Use `graphinho ast <file>` and
  `graphinho facts <file>` (hidden commands) to see the tree and what is extracted.
- **Resolution must stay linear.** `resolve_ref` runs for every reference in the repo.
  Anything that scans all candidates of a common name or all directories will turn
  seconds into minutes; narrow by file ranges as the existing code does.
- **Prefer no link to a wrong link.** A guessed edge must carry confidence 1 so queries
  print it with `?`.
- **Output is for agents.** One fact per line, `path:line` locations, ASCII only, no
  decoration, stable ordering.

### Releasing

A push to `main` that changes `version` in `Cargo.toml` triggers
`.github/workflows/release.yml`: it builds every target and publishes release
`v<version>` if that tag does not exist yet. So a release is: bump the version, commit,
push. Use a patch bump for fixes, a minor bump for new commands, languages or output
changes.

### Commits

English, imperative subject under ~70 characters, body only when it adds something
(two or three lines at most).
