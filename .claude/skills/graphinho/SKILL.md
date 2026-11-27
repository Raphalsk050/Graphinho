---
name: graphinho
description: Query the code graph of this repository (symbols, references, callers, callees, imports, impact, tests) instead of grepping and reading files. Use when exploring unfamiliar code, locating where a feature is implemented, finding usages or callers of a symbol, checking what a change affects, or finding which tests cover some code.
---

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
