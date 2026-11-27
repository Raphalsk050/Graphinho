mod extract;
mod index;
mod init;
mod json;
mod lang;
mod live;
mod mcp;
mod model;
mod query;
mod resolve;
mod serve;
#[cfg(test)]
mod tests;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use index::Index;
use model::{Lang, SymKind};
use query::Opts;
use std::io::Write;
use std::path::PathBuf;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Parser)]
#[command(
    name = "graphinho",
    version,
    about = "Code graph for AI agents: symbols, references, calls, tests and impact.",
    after_help = "SELECTORS: name | Type::name | Type.name | path/to/file | path:line | path:name\n\
                  The index refreshes itself before every query; nothing needs to be rebuilt by hand."
)]
struct Cli {
    /// Repository root (default: nearest directory with .graphinho or .git)
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    /// Use the index as it is on disk, without checking files for changes
    #[arg(long, global = true, env = "GRAPHINHO_FROZEN")]
    frozen: bool,
    /// Maximum number of rows per section
    #[arg(long, short = 'n', global = true)]
    limit: Option<usize>,
    /// How many hops to follow (callers, callees, impact, tests)
    #[arg(long, short = 'd', global = true)]
    depth: Option<usize>,
    /// Keep the index in this directory instead of <root>/.graphinho
    #[arg(long, global = true, env = "GRAPHINHO_INDEX_DIR")]
    index_dir: Option<PathBuf>,
    /// Print structured JSON instead of text
    #[arg(long, global = true)]
    json: bool,
    /// Print index timings to stderr
    #[arg(long, global = true)]
    timing: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Build or refresh the index and print what changed
    Index {
        /// Discard the cache and re-parse every file
        #[arg(long)]
        full: bool,
    },
    /// Repository map: languages, directories, entry points, most used symbols
    #[command(alias = "map")]
    Overview,
    /// Find symbols by name, words, path or doc text
    Search {
        query: Vec<String>,
        /// Only this kind (fn, method, class, struct, trait, interface, enum, const, ...)
        #[arg(long, short)]
        kind: Option<String>,
        /// Only files whose path contains this text
        #[arg(long, short)]
        path: Option<String>,
        #[arg(long)]
        no_tests: bool,
    },
    /// Everything about one symbol: signature, doc, members, callers, callees, tests
    #[command(alias = "symbol")]
    Show {
        selector: String,
        /// Append the source code of the symbol
        #[arg(long, short)]
        source: bool,
    },
    /// Source code of a symbol, with line numbers
    Source { selector: String },
    /// Every reference to a symbol, with the line of code
    Refs {
        selector: String,
        #[arg(long)]
        no_tests: bool,
    },
    /// Who calls a symbol, as a tree
    Callers { selector: String },
    /// What a symbol calls, as a tree
    Callees { selector: String },
    /// Outline of a file: imports, importers, symbols with signatures
    File { path: String },
    /// Files a file depends on (or, with --reverse, files that depend on it)
    Deps {
        path: String,
        #[arg(long, short)]
        reverse: bool,
    },
    /// What breaks if a symbol or file changes, and which tests cover it
    Impact { selector: String },
    /// Tests that reach a symbol or file
    Tests { selector: String },
    /// Feature lookup: the symbols, files and tests related to some words
    Context {
        query: Vec<String>,
        #[arg(long, short)]
        path: Option<String>,
    },
    /// Shortest dependency chain between two symbols
    Path { from: String, to: String },
    /// Symbols changed in the working tree, what they affect, tests to run
    Changed {
        /// Revision to diff against
        #[arg(default_value = "HEAD")]
        base: String,
    },
    /// Index counters
    Stats,
    /// Open the graph explorer in the browser
    #[command(alias = "ui")]
    Serve {
        #[arg(long, short, default_value_t = 7878)]
        port: u16,
        /// Do not open the browser
        #[arg(long)]
        no_open: bool,
        /// Serve the page from this file instead of the embedded one (UI development)
        #[arg(long, hide = true)]
        ui_file: Option<PathBuf>,
    },
    /// Run as an MCP server on stdio (tools for agents, index kept in memory)
    Mcp,
    /// Set this repository up for agents: AGENTS.md section, skill, optional MCP config
    Init {
        /// Also register the MCP server in .mcp.json
        #[arg(long)]
        mcp: bool,
        /// Do not write the skill file
        #[arg(long)]
        no_skill: bool,
    },
    /// Print the agent guide (what `init` writes)
    Guide,
    /// Check that every language grammar matches the extractor
    Doctor,
    #[command(hide = true)]
    Ast { file: PathBuf },
    #[command(hide = true)]
    Facts { file: PathBuf },
}

fn main() {
    let cli = Cli::parse();
    let _ = rayon::ThreadPoolBuilder::new()
        .stack_size(32 << 20)
        .build_global();
    match run(cli) {
        Ok(text) => {
            let out = std::io::stdout();
            let mut out = out.lock();
            let _ = out.write_all(text.as_bytes());
            let _ = out.flush();
        }
        Err(e) => {
            eprintln!("graphinho: {e:#}");
            std::process::exit(1);
        }
    }
}

fn run(cli: Cli) -> Result<String> {
    let cwd = std::env::current_dir()?;
    let root = match &cli.root {
        Some(r) => index::explicit_root(r)?,
        None => index::find_root(&cwd),
    };
    if let Some(d) = &cli.index_dir {
        index::set_index_dir(d.clone());
    }
    let mut o = Opts::default();
    if let Some(l) = cli.limit {
        o.limit = l;
    }
    if let Some(d) = cli.depth {
        o.depth = d;
    }
    let open = |frozen: bool| -> Result<Index> {
        let (idx, st) = Index::open(&root, frozen)?;
        if cli.timing {
            eprintln!(
                "index: {} files, parsed {}, removed {} | load {}ms walk {}ms parse {}ms resolve {}ms save {}ms",
                st.files,
                st.parsed,
                st.removed,
                st.ms_load,
                st.ms_walk,
                st.ms_parse,
                st.ms_resolve,
                st.ms_save
            );
        }
        Ok(idx)
    };
    if cli.json {
        if let Some((name, a, b)) = json_query(&cli.cmd, &mut o, cli.depth)? {
            let value = json::run(&open(cli.frozen)?, name, &a, &b, &o)?;
            return Ok(serde_json::to_string_pretty(&value)?
                + "
");
        }
    }
    Ok(match cli.cmd {
        Cmd::Index { full } => {
            if full {
                let _ = std::fs::remove_file(index::index_dir(&root).join("index.bin"));
            }
            let t = std::time::Instant::now();
            let (idx, st) = Index::open(&root, false)?;
            format!(
                "indexed {} in {}ms: {} files ({} parsed, {} removed), {} symbols, {} edges\n\
                 timings: load {}ms, walk {}ms, parse {}ms, resolve {}ms, save {}ms\n",
                root.display(),
                t.elapsed().as_millis(),
                st.files,
                st.parsed,
                st.removed,
                idx.sym_count() - idx.files.len(),
                idx.edges.len(),
                st.ms_load,
                st.ms_walk,
                st.ms_parse,
                st.ms_resolve,
                st.ms_save
            )
        }
        Cmd::Overview => query::overview(&open(cli.frozen)?, &o),
        Cmd::Search {
            query,
            kind,
            path,
            no_tests,
        } => {
            if let Some(k) = &kind {
                o.kind = Some(match SymKind::parse(k) {
                    Some(k) => k,
                    None => bail!("unknown kind '{k}'"),
                });
            }
            o.path = path;
            o.include_tests = !no_tests;
            query::search(&open(cli.frozen)?, &query.join(" "), &o)
        }
        Cmd::Show { selector, source } => {
            o.source = source;
            query::show(&open(cli.frozen)?, &selector, &o)
        }
        Cmd::Source { selector } => query::source(&open(cli.frozen)?, &selector, &o),
        Cmd::Refs { selector, no_tests } => {
            o.include_tests = !no_tests;
            query::refs(&open(cli.frozen)?, &selector, &o)
        }
        Cmd::Callers { selector } => query::calls(&open(cli.frozen)?, &selector, true, &o),
        Cmd::Callees { selector } => query::calls(&open(cli.frozen)?, &selector, false, &o),
        Cmd::File { path } => query::file(&open(cli.frozen)?, &path, &o),
        Cmd::Deps { path, reverse } => query::deps(&open(cli.frozen)?, &path, reverse, &o),
        Cmd::Impact { selector } => {
            if cli.depth.is_none() {
                o.depth = 3;
            }
            query::impact(&open(cli.frozen)?, &selector, &o)
        }
        Cmd::Tests { selector } => {
            if cli.depth.is_none() {
                o.depth = 4;
            }
            query::tests(&open(cli.frozen)?, &selector, &o)
        }
        Cmd::Context { query, path } => {
            o.path = path;
            query::context(&open(cli.frozen)?, &query.join(" "), &o)
        }
        Cmd::Path { from, to } => query::path(&open(cli.frozen)?, &from, &to),
        Cmd::Changed { base } => query::changed(&open(cli.frozen)?, &base, &o),
        Cmd::Stats => query::stats(&open(cli.frozen)?),
        Cmd::Serve {
            port,
            no_open,
            ui_file,
        } => {
            serve::serve(root, port, !no_open, ui_file)?;
            String::new()
        }
        Cmd::Mcp => {
            mcp::serve(root)?;
            String::new()
        }
        Cmd::Init { mcp, no_skill } => {
            let log = init::init(&root, mcp, !no_skill)?;
            let (idx, st) = Index::open(&root, false)?;
            format!(
                "graphinho is set up in {}\n{log}  indexed {} files, {} symbols\n\
                 Agents will find the instructions in AGENTS.md. Try: graphinho overview\n",
                root.display(),
                st.files,
                idx.sym_count() - idx.files.len()
            )
        }
        Cmd::Guide => init::GUIDE.to_string(),
        Cmd::Doctor => {
            let problems = lang::spec_problems();
            if problems.is_empty() {
                "all grammars match the extractor tables\n".to_string()
            } else {
                problems
                    .iter()
                    .map(|(l, k)| format!("{}: unknown node kind '{}'\n", l.name(), k))
                    .collect()
            }
        }
        Cmd::Ast { file } => debug_ast(&file)?,
        Cmd::Facts { file } => debug_facts(&file)?,
    })
}

/// Maps a query command to its name and arguments for the JSON form.
fn json_query(
    cmd: &Cmd,
    o: &mut Opts,
    depth: Option<usize>,
) -> Result<Option<(&'static str, String, String)>> {
    let none = String::new;
    Ok(Some(match cmd {
        Cmd::Overview => ("overview", none(), none()),
        Cmd::Search {
            query,
            kind,
            path,
            no_tests,
        } => {
            if let Some(k) = kind {
                o.kind = Some(match SymKind::parse(k) {
                    Some(k) => k,
                    None => bail!("unknown kind '{k}'"),
                });
            }
            o.path = path.clone();
            o.include_tests = !no_tests;
            ("search", query.join(" "), none())
        }
        Cmd::Show { selector, .. } => ("show", selector.clone(), none()),
        Cmd::Source { selector } => ("source", selector.clone(), none()),
        Cmd::Refs { selector, no_tests } => {
            o.include_tests = !no_tests;
            ("refs", selector.clone(), none())
        }
        Cmd::Callers { selector } => ("callers", selector.clone(), none()),
        Cmd::Callees { selector } => ("callees", selector.clone(), none()),
        Cmd::File { path } => ("file", path.clone(), none()),
        Cmd::Deps { path, reverse } => (
            "deps",
            path.clone(),
            if *reverse {
                "reverse".to_string()
            } else {
                none()
            },
        ),
        Cmd::Impact { selector } => {
            o.depth = depth.unwrap_or(3);
            ("impact", selector.clone(), none())
        }
        Cmd::Tests { selector } => {
            o.depth = depth.unwrap_or(4);
            ("tests", selector.clone(), none())
        }
        Cmd::Context { query, path } => {
            o.path = path.clone();
            ("context", query.join(" "), none())
        }
        Cmd::Path { from, to } => ("path", from.clone(), to.clone()),
        Cmd::Changed { base } => ("changed", base.clone(), none()),
        Cmd::Stats => ("stats", none(), none()),
        _ => return Ok(None),
    }))
}

fn lang_of(file: &std::path::Path) -> Result<Lang> {
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    match Lang::from_ext(ext) {
        Some(l) => Ok(l),
        None => bail!("unsupported file type: {}", file.display()),
    }
}

fn debug_ast(file: &std::path::Path) -> Result<String> {
    let lang = lang_of(file)?;
    let src = std::fs::read_to_string(file)?;
    let mut p = tree_sitter::Parser::new();
    p.set_language(&lang::table(lang).language)?;
    let tree = p.parse(&src, None).unwrap();
    let mut out = String::new();
    fn dump(n: tree_sitter::Node, src: &str, depth: usize, out: &mut String) {
        let mut c = n.walk();
        if c.goto_first_child() {
            loop {
                let ch = c.node();
                if ch.is_named() {
                    let short: String = src[ch.byte_range()]
                        .chars()
                        .take(30)
                        .filter(|c| *c != '\n')
                        .collect();
                    out.push_str(&format!(
                        "{}{}{} `{}`\n",
                        "  ".repeat(depth),
                        c.field_name().map(|f| format!("{f}: ")).unwrap_or_default(),
                        ch.kind(),
                        short
                    ));
                    dump(ch, src, depth + 1, out);
                }
                if !c.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    dump(tree.root_node(), &src, 0, &mut out);
    Ok(out)
}

fn debug_facts(file: &std::path::Path) -> Result<String> {
    let lang = lang_of(file)?;
    let src = std::fs::read_to_string(file)?;
    let path = file.to_string_lossy().replace('\\', "/");
    let (facts, lines) = extract::extract(&path, lang, &src);
    let mut out = format!("lines {lines}\n");
    for (i, s) in facts.symbols.iter().enumerate() {
        out.push_str(&format!(
            "S{i} {} {} parent={} scope={} L{}-{} flags={} | {} | {}\n",
            s.kind.name(),
            s.name,
            s.parent as i32,
            s.scope,
            s.line,
            s.end_line,
            s.flags,
            s.sig,
            s.doc
        ));
    }
    for r in &facts.refs {
        out.push_str(&format!(
            "R {} {} qual={} L{} from=S{}\n",
            r.kind.name(),
            r.name,
            r.qual,
            r.line,
            r.from
        ));
    }
    for i in &facts.imports {
        out.push_str(&format!(
            "I {} {:?} wild={} L{}\n",
            i.module, i.names, i.wildcard, i.line
        ));
    }
    Ok(out)
}
