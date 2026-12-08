mod abbreviate;
mod ast;
mod boundary;
mod brief;
mod check;
mod diag;
mod driver;
mod interp;
mod lexer;
mod lints;
mod mutate;
mod resolve;
mod elaborate;
mod edit;
mod gbnf;
mod natives;
mod parser;
mod printer;
mod probe;
mod project;
mod stdlib;
mod types;
mod value;

use diag::Diag;
use serde_json::{json, Value as J};
use std::path::{Path, PathBuf};

const USAGE: &str = "agentlang 0.2 — reference checker and interpreter for the Agentlang language

USAGE
  agentlang check [DIR] [--profile dev|release] [--all]   check the project; prints a verdict and JSON diagnostics
  agentlang fix [DIR]                                     rewrite loose source into the stored form (qualified, named, typed)
  agentlang run [DIR] [--entry PATH] [-- ARGS...]         run main with the capabilities granted in agentlang.toml
  agentlang eval [DIR] --expr EXPR                        evaluate one expression (all effects allowed, test fakes)
  agentlang eval [DIR] --call PATH --args JSON            call a function with JSON arguments
  agentlang eval [DIR] --cases FILE --module PATH         run a JSON case file ({\"cases\":[{\"function\",\"args\"}]})
  agentlang ask [DIR] std [PREFIX]                        list std functions and types (exact signatures)
  agentlang ask [DIR] signature PATH                      signature, effects and doc of a function or type
  agentlang ask [DIR] module PATH                         every item of a module, without bodies
  agentlang ask [DIR] callers PATH                        items that reference PATH
  agentlang ask [DIR] search WORDS                        search names and docs (project and std)
  agentlang ask [DIR] similar PATH                        functions most similar to PATH (duplicate check)
  agentlang ask [DIR] manifest                            conventions, glossary, grants and decisions
  agentlang verify [DIR] [--max-mutants N]                slow tier: 1000-case properties and mutation testing
  agentlang review [DIR]                                  human review view: changes, effects, overrides, trust points
  agentlang put [DIR] [MODULE] < items                    replace/add whole items (by name) from stdin, then check
  agentlang edit [DIR] show|set|remove PATH               show / replace (stdin) / delete one item by name
  agentlang edit [DIR] add MODULE                         append the item(s) on stdin to a module
  agentlang grammar [--gbnf]                              the grammar summary (or a GBNF grammar for constrained decoding)
  agentlang new DIR NAME                                  create a project

DIR defaults to the current directory (any folder inside a project works).";

#[cfg(unix)]
extern "C" {
    fn signal(signum: i32, handler: usize) -> usize;
}

fn main() {
    // `agentlang ... | head` closes the pipe early: end quietly, as other tools do (SIGPIPE default)
    #[cfg(unix)]
    unsafe {
        signal(13, 0);
    }
    // Run on a big stack: the interpreter is recursive.
    let child = std::thread::Builder::new().stack_size(512 * 1024 * 1024).spawn(real_main).unwrap();
    let code = child.join().unwrap_or(70);
    std::process::exit(code);
}

fn print_json(v: &J) {
    println!("{}", serde_json::to_string_pretty(v).unwrap());
}

fn split_dir(args: &[String]) -> (PathBuf, Vec<String>) {
    if let Some(first) = args.first() {
        if !first.starts_with('-') && Path::new(first).is_dir() {
            return (PathBuf::from(first), args[1..].to_vec());
        }
    }
    (PathBuf::from("."), args.to_vec())
}

fn context_text(brief: &str) -> String {
    format!("This project is written in Agentlang, a language built for coding agents. Work through the `agentlang` command, not by editing files. What follows is the output of `agentlang brief`, kept current by the toolchain: you do not need to run it.\n\n{}\n", brief.trim_end())
}

/// Rewrite the agent context file, if the project has one, after the code changed.
fn refresh_context(root: &Path) {
    if let Ok(file) = std::fs::read_to_string(root.join(".agentlang/context_file")) {
        if let Ok(t) = brief::text(root, &[]) {
            let _ = std::fs::write(root.join(file.trim()), context_text(&t));
        }
    }
}

/// The project root of this run, for showing the source line of a diagnostic.
static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn root_or_exit(dir: &Path) -> Result<PathBuf, i32> {
    match project::find_root(dir) {
        Some(r) => {
            let _ = ROOT.set(r.clone());
            Ok(r)
        }
        None => {
            print_json(&json!({"error": "no agentlang.toml found in this folder or its parents", "fix": "create a project with `agentlang new DIR NAME`"}));
            Err(2)
        }
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn real_main() -> i32 {
    let argv: Vec<String> = std::env::args().collect();
    if argv.len() < 2 {
        println!("{}", USAGE);
        return 0;
    }
    let cmd = argv[1].as_str();
    let rest = argv[2..].to_vec();
    match cmd {
        "check" => cmd_check(rest),
        "fix" => cmd_fix(rest),
        "run" => cmd_run(rest),
        "eval" => cmd_eval(rest),
        "ask" => cmd_ask(rest),
        "review" => cmd_review(rest),
        "verify" => {
            let (dir, rest2) = split_dir(&rest);
            let root = match root_or_exit(&dir) {
                Ok(r) => r,
                Err(c) => return c,
            };
            let max = flag(&rest2, "--max-mutants").and_then(|x| x.parse().ok()).unwrap_or(300);
            match driver::run_verify(&root, max) {
                Ok(v) => {
                    print_json(&v);
                    if v["verdict"] == "red" { 1 } else { 0 }
                }
                Err(d) => {
                    print_json(&json!({"error": d.to_json()}));
                    1
                }
            }
        }
        // debug: parse one file and print it without elaboration (selfhost parser comparison)
        "__print" => {
            let path = rest.first().cloned().unwrap_or_default();
            let src = std::fs::read_to_string(&path).unwrap_or_default();
            match lexer::lex(&src) {
                Ok(toks) => {
                    let mut p = parser::Parser::new(&toks);
                    let (m, ds) = p.parse_module(&path);
                    for d in &ds {
                        println!("{} {}:{} {}", d.code, d.span.line, d.span.col, d.message);
                    }
                    if let Some(m) = m {
                        print!("{}", printer::Printer::module(&m));
                    }
                    0
                }
                Err(d) => {
                    println!("{} {}:{} {}", d.code, d.span.line, d.span.col, d.message);
                    1
                }
            }
        }
        // debug: load a project, qualify names and print every module (selfhost resolver comparison)
        "__resolve" => {
            let root = PathBuf::from(rest.first().cloned().unwrap_or_default());
            match project::load(&root) {
                Ok(mut proj) => {
                    for d in &proj.diags {
                        println!("{} {} {}:{} {}", d.code, d.file, d.span.line, d.span.col, d.message);
                    }
                    let std_mods = check::std_modules();
                    let names = {
                        let mods: Vec<&ast::Module> = proj.files.iter().filter_map(|f| f.module.as_ref()).collect();
                        resolve::Names::build(&mods, &std_mods)
                    };
                    for f in proj.files.iter_mut() {
                        if let Some(m) = f.module.as_mut() {
                            resolve::resolve_module(m, &names);
                            print!("{}", printer::Printer::module(m));
                        }
                    }
                    0
                }
                Err(d) => {
                    println!("{} {}", d.code, d.message);
                    1
                }
            }
        }
        "__check" => {
            let root = PathBuf::from(rest.first().cloned().unwrap_or_default());
            match driver::analyze(&root) {
                Ok(a) => {
                    for d in &a.diags {
                        println!("{} {} {}:{} [{}] {}", d.code, d.file, d.span.line, d.span.col, d.symbol.clone().unwrap_or_default(), d.message);
                        for n in &d.notes {
                            println!("  note: {}", n);
                        }
                    }
                    for (p, e) in &a.out.elab.fn_effects {
                        println!("effects {} {{{}}}", p, e.items.join(", "));
                    }
                    for m in a.modules() {
                        print!("{}", printer::Printer::module(m));
                    }
                    0
                }
                Err(d) => {
                    println!("{} {}", d.code, d.message);
                    1
                }
            }
        }
        "grammar" => {
            if rest.iter().any(|a| a == "--gbnf") {
                print!("{}", gbnf::grammar());
            } else {
                println!("{}", GRAMMAR);
            }
            0
        }
        "edit" => {
            let (dir, rest2) = split_dir(&rest);
            let root = match root_or_exit(&dir) {
                Ok(r) => r,
                Err(c) => return c,
            };
            let (out, code) = edit::cmd(&root, &rest2);
            print_json(&out);
            code
        }
        "put" => {
            let (dir, rest2) = split_dir(&rest);
            let root = match root_or_exit(&dir) {
                Ok(r) => r,
                Err(c) => return c,
            };
            let mut input = String::new();
            // `agentlang put FILE`: the text comes from a file, which is removed (for when a shell
            // refuses the heredoc); otherwise from stdin
            let mut module_arg = rest2.iter().find(|a| !a.starts_with('-')).cloned();
            match module_arg.as_ref().map(std::path::PathBuf::from).filter(|p| p.is_file()) {
                Some(file) => {
                    input = std::fs::read_to_string(&file).unwrap_or_default();
                    let _ = std::fs::remove_file(&file);
                    module_arg = None;
                }
                None => {
                    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
                }
            }
            match edit::put(&root, module_arg, &input) {
                Err(e) => {
                    println!("put failed: {}", e);
                    2
                }
                Ok(done) => {
                    println!("wrote {}", done.files.join(", "));
                    if !done.added.is_empty() {
                        println!("new: {} (wrong module? send it again under a `module NAME` line)", done.added.join(", "));
                    }
                    if !done.rejected.is_empty() {
                        println!("NOT written, syntax errors (the rest of your text was written; send only these again):\n{}", done.rejected.join("\n"));
                    }
                    if let Ok(notes) = driver::fill_examples(&root) {
                        if !notes.is_empty() {
                            println!("filled: these examples got their result from the code. Check each against the task:\n{}", notes.join("\n"));
                        }
                    }
                    // the example lines of this put, as written: what the author expects
                    let sent: Vec<String> = input
                        .lines()
                        .map(|l| l.trim())
                        .map(|l| if l.starts_with('@') { l.split_once(' ').map(|x| x.1.trim()).unwrap_or("") } else { l })
                        .filter(|l| l.starts_with("example "))
                        .map(|l| l.to_string())
                        .collect();
                    let dropped = drop_stale_examples(&root, &done.items, &sent);
                    if !dropped.is_empty() {
                        println!("removed: old examples that do not fit the new signature (add new ones as `example CALL == ?`):\n{}", dropped.join("\n"));
                    }
                    // old examples of the functions in this put that now give another result are
                    // rewritten to it and listed for the author to compare with the task; the
                    // examples sent in this put stay as written (`--accept` rewrites those too)
                    let all = rest2.iter().any(|a| a == "--accept");
                    // everything put since the brief counts: a function sent in an earlier, red
                    // put has its old examples compared now
                    let touched_file = root.join(".agentlang/touched");
                    let mut touched: Vec<String> = std::fs::read_to_string(&touched_file).unwrap_or_default().lines().map(|l| l.to_string()).collect();
                    for i in &done.items {
                        if !touched.contains(i) {
                            touched.push(i.clone());
                        }
                    }
                    let _ = std::fs::create_dir_all(root.join(".agentlang"));
                    let _ = std::fs::write(&touched_file, touched.join("\n"));
                    if let Ok(notes) = driver::accept_examples(&root, Some(&touched), if all { &[] } else { &sent }) {
                        if !notes.is_empty() {
                            println!("changed: old examples of the functions you put return something new and were rewritten (was ...). Each new value must be what the task wants; if one is not, the code is wrong:\n{}", notes.join("\n"));
                        }
                    }
                    // stored form first, so that the line numbers of the reply are those of the files
                    let notices = store_canonical(&root, &done.files);
                    refresh_context(&root);
                    match driver::run_check(&root, false) {
                        Ok(r) => {
                            print!("{}", text_report(&r, false));
                            for n in &notices {
                                println!("{} {}", n.code, n.message);
                            }
                            print!("{}", worklist(&root, &r, &done.items));
                            // every error is an example of a function this put changed: say the short way out
                            let errs: Vec<&Diag> = r.diags.iter().filter(|d| d.severity == diag::Severity::Error).collect();
                            if !errs.is_empty() && errs.iter().all(|d| d.code == "E-EXAMPLE-FAILED" && d.symbol.as_ref().map(|s| done.items.contains(s)).unwrap_or(false)) {
                                println!("Every error here is an example whose expected value differs from what the code returns. If the returned values are what the task wants, run `agentlang accept`; do not resend the code.");
                            }
                            if r.verdict["verdict"] == "red" { 1 } else { 0 }
                        }
                        Err(d) => {
                            println!("verdict: red\n{}", text_diag(&d, &mut std::collections::HashSet::new()));
                            1
                        }
                    }
                }
            }
        }
        "accept" => {
            let (dir, names) = split_dir(&rest);
            let root = match root_or_exit(&dir) {
                Ok(r) => r,
                Err(c) => return c,
            };
            let only = if names.is_empty() { None } else { Some(&names[..]) };
            match driver::accept_examples(&root, only, &[]) {
                Ok(notes) if notes.is_empty() => println!("accepted nothing: no failed `example CALL == VALUE` line"),
                Ok(notes) => println!("accepted: these examples now expect the new result. Check each against the task:\n{}", notes.join("\n")),
                Err(e) => {
                    println!("accept failed: {}", e);
                    return 1;
                }
            }
            let files: Vec<String> = project::load(&root).map(|p| p.files.iter().map(|f| f.rel.clone()).collect()).unwrap_or_default();
            store_canonical(&root, &files);
            match driver::run_check(&root, false) {
                Ok(r) => {
                    print!("{}", text_report(&r, false));
                    if r.verdict["verdict"] == "red" { 1 } else { 0 }
                }
                Err(d) => {
                    println!("verdict: red\n{}", text_diag(&d, &mut std::collections::HashSet::new()));
                    1
                }
            }
        }
        "show" => {
            let (dir, names) = split_dir(&rest);
            let root = match root_or_exit(&dir) {
                Ok(r) => r,
                Err(c) => return c,
            };
            match brief::show(&root, &names) {
                Ok(t) => {
                    print!("{}", t);
                    0
                }
                Err(e) => {
                    println!("show failed: {}", e);
                    1
                }
            }
        }
        "brief" => {
            let (dir, flags) = split_dir(&rest);
            let root = match root_or_exit(&dir) {
                Ok(r) => r,
                Err(c) => return c,
            };
            // `--write FILE`: the brief goes to an agent context file (CLAUDE.md, AGENTS.md) that
            // the toolchain keeps current after every put, so an agent starts with it already read
            if let Some(file) = flag(&flags, "--write") {
                return match brief::text(&root, &[]) {
                    Ok(t) => {
                        probe::reset(&root);
                        let _ = driver::run_check(&root, false);
                        let _ = std::fs::create_dir_all(root.join(".agentlang"));
                        let _ = std::fs::write(root.join(".agentlang/context_file"), &file);
                        match std::fs::write(root.join(&file), context_text(&t)) {
                            Ok(_) => {
                                println!("wrote {}", file);
                                0
                            }
                            Err(e) => {
                                println!("brief failed: {}", e);
                                1
                            }
                        }
                    }
                    Err(e) => {
                        println!("brief failed: {}", e);
                        1
                    }
                };
            }
            // `agentlang brief WORD...`: the words say what the task is about; their source is printed too
            let words: Vec<String> = flags.iter().filter(|a| !a.starts_with('-')).cloned().collect();
            match brief::text(&root, &words) {
                Ok(t) => {
                    // the behaviour as it is now becomes the baseline that later checks compare with
                    probe::reset(&root);
                    let state = match driver::run_check(&root, false) {
                        Ok(r) => text_report(&r, false).lines().next().unwrap_or("").to_string(),
                        Err(_) => String::new(),
                    };
                    println!("{}", t.trim_end());
                    if !state.is_empty() {
                        println!("Now: {}", state);
                    }
                    0
                }
                Err(e) => {
                    println!("brief failed: {}", e);
                    1
                }
            }
        }
        "new" => cmd_new(rest),
        "help" | "--help" | "-h" => {
            println!("{}", USAGE);
            0
        }
        other => {
            let all = ["check", "fix", "run", "eval", "ask", "review", "verify", "grammar", "new", "edit", "put", "brief"].iter().map(|s| s.to_string()).collect::<Vec<_>>();
            print_json(&json!({"error": format!("unknown command `{}`", other), "did_you_mean": diag::nearest(other, all.iter(), 2), "usage": "agentlang help"}));
            2
        }
    }
}

fn cmd_check(args: Vec<String>) -> i32 {
    let (dir, rest) = split_dir(&args);
    let root = match root_or_exit(&dir) {
        Ok(r) => r,
        Err(c) => return c,
    };
    let release = flag(&rest, "--profile").map(|p| p == "release").unwrap_or(false);
    let show_all = rest.iter().any(|a| a == "--all");
    let as_json = rest.iter().any(|a| a == "--json");
    if !as_json {
        return match driver::run_check(&root, release) {
            Err(d) => {
                println!("verdict: red\n{}", text_diag(&d, &mut std::collections::HashSet::new()));
                1
            }
            Ok(r) => {
                print!("{}", text_report(&r, show_all));
                if r.verdict["verdict"] == "red" {
                    1
                } else {
                    0
                }
            }
        };
    }
    match driver::run_check(&root, release) {
        Err(d) => {
            print_json(&json!({"verdict": {"verdict": "red"}, "diagnostics": [d.to_json()]}));
            1
        }
        Ok(r) => {
            let limit = if show_all { usize::MAX } else { 12 };
            let shown: Vec<J> = r.diags.iter().take(limit).map(|d| d.to_json()).collect();
            let mut out = json!({"verdict": r.verdict, "diagnostics": shown});
            if r.diags.len() > limit {
                out["more"] = json!(format!("{} more diagnostics not shown; fix these first or pass --all", r.diags.len() - limit));
            }
            print_json(&out);
            if r.verdict["verdict"] == "red" {
                1
            } else {
                0
            }
        }
    }
}

/// Old examples of a function whose signature this put changed and which no longer fit it
/// (wrong arguments) are removed, as they are when a whole function is sent with new parameters.
fn drop_stale_examples(root: &Path, items: &[String], sent: &[String]) -> Vec<String> {
    let r = match driver::run_check(root, false) {
        Ok(r) => r,
        Err(_) => return vec![],
    };
    let mut by_file: std::collections::BTreeMap<String, Vec<u32>> = Default::default();
    for d in r.diags.iter().filter(|d| d.severity == diag::Severity::Error && d.code.starts_with("E-ARG")) {
        if d.symbol.as_ref().map(|s| items.contains(s)).unwrap_or(false) {
            by_file.entry(d.file.clone()).or_default().push(d.span.line);
        }
    }
    let mut out = vec![];
    for (file, mut at) in by_file {
        let text = match std::fs::read_to_string(root.join(&file)) {
            Ok(t) => t,
            Err(_) => continue,
        };
        let mut lines: Vec<&str> = text.split('\n').collect();
        at.sort();
        at.dedup();
        let mut changed = false;
        for n in at.into_iter().rev() {
            let i = (n as usize).saturating_sub(1);
            let t = lines.get(i).map(|l| l.trim()).unwrap_or("");
            if t.starts_with("example ") && !sent.iter().any(|k| k == t) {
                out.push(format!("  {}", t));
                lines.remove(i);
                changed = true;
            }
        }
        if changed {
            let _ = std::fs::write(root.join(&file), lines.join("\n"));
        }
    }
    out
}

/// `module.function` (short module name) of the function a diagnostic lies in.
fn enclosing_fn(d: &Diag) -> Option<String> {
    let t = std::fs::read_to_string(ROOT.get()?.join(&d.file)).ok()?;
    let module = t.lines().next()?.strip_prefix("module ")?.trim().rsplit('.').next()?.to_string();
    let name = t.lines().take(d.span.line as usize).filter_map(|l| l.strip_prefix("pub fn ").or_else(|| l.strip_prefix("fn "))).last()?;
    let name: String = name.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
    Some(format!("{}.{}", module, name))
}

/// One diagnostic as a few plain lines; `learn` is shown once per code.
fn text_diag(d: &Diag, learned: &mut std::collections::HashSet<&'static str>) -> String {
    let mut s = format!("{}:{}:{} {} {}", d.file, d.span.line, d.span.col, d.code, d.message);
    // the line itself, under the address that edits it: `@module:LINE new text` in a put
    if d.span.line > 0 && d.file.ends_with(".agentlang") {
        if let Some(root) = ROOT.get() {
            if let Ok(t) = std::fs::read_to_string(root.join(&d.file)) {
                let module = t.lines().next().and_then(|l| l.strip_prefix("module ")).map(|m| m.trim().rsplit('.').next().unwrap_or("").to_string()).unwrap_or_default();
                if let Some(l) = t.lines().nth((d.span.line - 1) as usize) {
                    if !module.is_empty() && !l.trim().is_empty() && l.len() < 300 {
                        s.push_str(&format!("\n    @{}:{} | {}", module, d.span.line, l.trim()));
                        edit::note_shown(root, &[(module, d.span.line, l.to_string())]);
                    }
                }
            }
        }
    }
    if let Some(f) = &d.found {
        if !f.is_empty() && f.len() < 400 {
            s.push_str(&format!("\n    found:    {}", f.replace('\n', "\n              ")));
        }
    }
    if let Some(e) = &d.expected {
        if !e.is_empty() && e.len() < 400 {
            s.push_str(&format!("\n    expected: {}", e.replace('\n', "\n              ")));
        }
    }
    for f in &d.fixes {
        if let Some(t) = f.get("text").and_then(|t| t.as_str()) {
            let kind = f.get("kind").and_then(|k| k.as_str());
            // a missing case is given as the put line that adds it
            let owner = if kind == Some("add_arms") { enclosing_fn(d) } else { None };
            if let Some(owner) = owner {
                for arm in t.lines().filter(|a| a.starts_with("case ")) {
                    s.push_str(&format!("\n    fix, as a put line: {}.{} STATEMENT", owner, arm));
                }
            } else if kind != Some("replace_lines") {
                s.push_str(&format!("\n    fix: {}", t));
            }
        }
    }
    for n in &d.notes {
        s.push_str(&format!("\n    note: {}", n));
    }
    if learned.insert(d.code) {
        if let Some(l) = diag::learn(d.code) {
            s.push_str(&format!("\n    learn: {}", l));
        }
    }
    s
}

/// Diagnostics worth reading even when the verdict is green: they usually mean a wrong answer.
fn likely_bug(code: &str) -> bool {
    matches!(code, "W-BOUNDARY-FAIL" | "W-AUTO-UNWRAP")
}

fn text_report(r: &driver::CheckResult, show_all: bool) -> String {
    let v = &r.verdict;
    let verdict = v["verdict"].as_str().unwrap_or("red");
    let errors: Vec<&Diag> = r.diags.iter().filter(|d| d.severity == diag::Severity::Error).collect();
    let warnings: Vec<&Diag> = r.diags.iter().filter(|d| d.severity == diag::Severity::Warning).collect();
    let tests = match &v["tests_run"] {
        J::Number(n) => format!("{} examples/tests passed", n.as_u64().unwrap_or(0) - v["tests_failed"].as_u64().unwrap_or(0)),
        _ => "tests not run until the errors are fixed".to_string(),
    };
    let mut out = match verdict {
        "green" => format!("verdict: green ({})", tests),
        "spec" => format!("verdict: spec (`todo` remains in: {}; {})", v["todo"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default(), tests),
        _ => format!("verdict: red ({} error{}; {})", errors.len(), if errors.len() == 1 { "" } else { "s" }, tests),
    };
    out.push('\n');
    let mut learned = std::collections::HashSet::new();
    let limit = if show_all { usize::MAX } else { 8 };
    for d in errors.iter().take(limit) {
        out.push_str(&text_diag(d, &mut learned));
        out.push('\n');
    }
    if errors.len() > limit {
        out.push_str(&format!("... {} more errors (agentlang check --all)\n", errors.len() - limit));
    }
    let shown: Vec<&&Diag> = warnings.iter().filter(|d| show_all || likely_bug(d.code)).collect();
    for d in &shown {
        out.push_str(&text_diag(d, &mut learned));
        out.push('\n');
    }
    let hidden = warnings.len() - shown.len();
    if hidden > 0 && show_all {
        out.push_str(&format!("({} style/coverage warning{})\n", hidden, if hidden == 1 { "" } else { "s" }));
    }
    out.push_str(&r.probes.to_text());
    out
}

/// Functions that stopped checking because of a change elsewhere (a new enum variant, a changed
/// signature), with their source: the next `put` can fix them all without a read.
fn worklist(root: &std::path::Path, r: &driver::CheckResult, put_items: &[String]) -> String {
    let mut seen: Vec<String> = vec![];
    for d in r.diags.iter().filter(|d| d.severity == diag::Severity::Error) {
        if let Some(sym) = &d.symbol {
            if !put_items.contains(sym) && !seen.contains(sym) && !sym.contains('"') {
                seen.push(sym.clone());
            }
        }
    }
    if seen.is_empty() {
        return String::new();
    }
    let proj = match project::load(root) {
        Ok(p) => p,
        Err(_) => return String::new(),
    };
    let mut out = String::from("Not in your put, but they no longer check. Fix them in the next put: one line as `@module:LINE new text`, or a whole body under `name:`.\n");
    let mut rows = vec![];
    for sym in seen.iter().take(8) {
        if let Some((_, line, src)) = edit::item_source(&proj, sym) {
            let mut parts: Vec<&str> = sym.split('.').collect();
            let name = parts.pop().unwrap_or("");
            let module = parts.pop().unwrap_or("").to_string();
            out.push_str(&format!("=== {}.{}\n", module, name));
            for (k, l) in src.split('\n').enumerate() {
                let w = l.trim_start().split_whitespace().next().unwrap_or("");
                if k > 0 && (w == "why" || w == "example") {
                    continue;
                }
                let n = line + k as u32;
                out.push_str(&format!("{}| {}\n", n, l));
                rows.push((module.clone(), n, l.to_string()));
            }
        }
    }
    edit::note_shown(root, &rows);
    if seen.len() > 8 {
        out.push_str(&format!("... and {} more: {}\n", seen.len() - 8, seen[8..].join(", ")));
    }
    out
}

/// Rewrite files in the stored form (explicit `unwrap`, every enum variant listed, names
/// qualified by module) once they check. Files with comments are left as written.
fn store_canonical(root: &std::path::Path, files: &[String]) -> Vec<Diag> {
    let a = match driver::analyze(root) {
        Ok(a) => a,
        Err(_) => return vec![],
    };
    // what the rewrite makes explicit is reported once, here: the next check no longer sees it
    let mut notices: Vec<Diag> = vec![];
    for f in &a.project.files {
        let m = match &f.module {
            Some(m) if files.contains(&f.rel) => m,
            _ => continue,
        };
        let broken = a.diags.iter().chain(a.project.diags.iter()).any(|d| d.file == f.rel && d.severity == diag::Severity::Error && check::is_blocking(d.code));
        if broken || !lexer::comment_lines(&f.text).is_empty() {
            continue;
        }
        let canon = printer::Printer::module(&abbreviate::abbreviate_module(m, &a.g));
        if canon != f.text {
            let _ = std::fs::write(root.join(&f.rel), &canon);
            notices.extend(a.diags.iter().filter(|d| d.file == f.rel && d.code == "W-AUTO-UNWRAP").cloned());
        }
    }
    notices
}

// ------------------------------------------------------------------- fix


fn cmd_fix(args: Vec<String>) -> i32 {
    let (dir, _) = split_dir(&args);
    let root = match root_or_exit(&dir) {
        Ok(r) => r,
        Err(c) => return c,
    };
    // the stored form is the elaborated program: qualified names, named arguments, explicit types
    let a = match driver::analyze(&root) {
        Ok(a) => a,
        Err(d) => {
            print_json(&json!({"error": d.to_json()}));
            return 1;
        }
    };
    let mut changed = vec![];
    let mut skipped = vec![];
    for f in &a.project.files {
        let m = match &f.module {
            Some(m) => m,
            None => {
                skipped.push(json!({"file": f.rel, "reason": "does not parse; fix the syntax error first (see agentlang check)"}));
                continue;
            }
        };
        if let Some(d) = a.diags.iter().chain(a.project.diags.iter()).find(|d| d.file == f.rel && d.severity == diag::Severity::Error && check::is_blocking(d.code)) {
            skipped.push(json!({"file": f.rel, "reason": format!("has errors ({} at line {}); fix them first (see agentlang check)", d.code, d.span.line)}));
            continue;
        }
        let canon = printer::Printer::module(&abbreviate::abbreviate_module(m, &a.g));
        if canon != f.text {
            if let Err(e) = std::fs::write(root.join(&f.rel), &canon) {
                skipped.push(json!({"file": f.rel, "reason": e.to_string()}));
                continue;
            }
            let comments = lexer::comment_lines(&f.text);
            if comments.is_empty() {
                changed.push(json!({"file": f.rel}));
            } else {
                changed.push(json!({"file": f.rel, "comments_dropped_at_lines": comments, "note": "state intent in `why` lines"}));
            }
        }
    }
    print_json(&json!({"rewritten": changed, "skipped": skipped, "next": "run `agentlang check`"}));
    0
}

// ------------------------------------------------------------------- run / eval

fn cmd_run(args: Vec<String>) -> i32 {
    let (dir, rest) = split_dir(&args);
    let root = match root_or_exit(&dir) {
        Ok(r) => r,
        Err(c) => return c,
    };
    let (own, prog_args): (Vec<String>, Vec<String>) = match rest.iter().position(|a| a == "--") {
        Some(i) => (rest[..i].to_vec(), rest[i + 1..].to_vec()),
        None => (rest.clone(), vec![]),
    };
    let a = match driver::analyze(&root) {
        Ok(a) => a,
        Err(d) => {
            print_json(&json!({"error": d.to_json()}));
            return 1;
        }
    };
    if a.blocking() {
        let ds: Vec<J> = a.diags.iter().filter(|d| d.severity == diag::Severity::Error).take(5).map(|d| d.to_json()).collect();
        print_json(&json!({"error": "the program has errors; run `agentlang check`", "diagnostics": ds}));
        return 1;
    }
    let entry = flag(&own, "--entry").unwrap_or_else(|| {
        a.g.fns.values().filter(|f| !f.is_std && f.path.ends_with(".main") && f.params.is_empty()).map(|f| f.path.clone()).min().unwrap_or_default()
    });
    if !a.g.fns.contains_key(&entry) {
        print_json(&json!({"error": "no entry point: define `pub fn main id:new () -> Unit` in a module, or pass --entry PATH"}));
        return 2;
    }
    let granted: std::collections::BTreeSet<String> = a.project.manifest.grants.get("main").cloned().unwrap_or_default().into_iter().collect();
    let mut it = a.interp(interp::Caps { test_mode: false, granted: Some(granted) });
    it.test_args = prog_args;
    it.fuel = u64::MAX / 2;
    match it.call_function(&entry, vec![], diag::Span::default()) {
        Ok((v, _)) => {
            if let value::Value::Variant(x) = &v {
                if x.0 == types::RESULT && x.1 == "err" {
                    eprintln!("{}", json!({"error": x.2[0].1.show()}));
                    return 1;
                }
            }
            0
        }
        Err(interp::Exc::Fail(e)) => {
            eprintln!("{}", json!({"runtime_error": e.msg, "fn": e.func, "line": e.span.line, "trace": e.trace}));
            1
        }
        Err(interp::Exc::Prop(v)) => {
            eprintln!("{}", json!({"error": v.show()}));
            1
        }
    }
}

fn cmd_eval(args: Vec<String>) -> i32 {
    let (dir, rest) = split_dir(&args);
    let root = match root_or_exit(&dir) {
        Ok(r) => r,
        Err(c) => return c,
    };
    let a = match driver::analyze(&root) {
        Ok(a) => a,
        Err(d) => {
            print_json(&json!({"compile_error": d.to_json()}));
            return 1;
        }
    };
    if a.blocking() {
        let ds: Vec<J> = a.diags.iter().filter(|d| d.severity == diag::Severity::Error && check::is_blocking(d.code)).take(5).map(|d| d.to_json()).collect();
        print_json(&json!({"compile_error": "the program has errors; run `agentlang check`", "diagnostics": ds}));
        return 1;
    }
    let mut it = a.interp(interp::Caps { test_mode: true, granted: None });
    if let Some(src) = flag(&rest, "--expr") {
        let e = match parser::parse_expr_text(&src) {
            Ok(e) => e,
            Err(d) => {
                print_json(&json!({"error": d.to_json()}));
                return 1;
            }
        };
        let (t, ds) = check::check_standalone_expr(&a.g, &e);
        if !ds.is_empty() {
            print_json(&json!({"error": ds.iter().map(|d| d.to_json()).collect::<Vec<_>>()}));
            return 1;
        }
        it.fuel = 50_000_000;
        return match it.eval(&e) {
            Ok(v) => {
                print_json(&json!({"type": t.show(), "value": v.show(), "json": v.to_json()}));
                0
            }
            Err(interp::Exc::Fail(e)) => {
                print_json(&json!({"runtime_error": e.msg, "fn": e.func, "line": e.span.line}));
                1
            }
            Err(interp::Exc::Prop(v)) => {
                print_json(&json!({"value": v.show()}));
                0
            }
        };
    }
    if let Some(path) = flag(&rest, "--call") {
        let args_j: J = match serde_json::from_str(&flag(&rest, "--args").unwrap_or_else(|| "{}".into())) {
            Ok(v) => v,
            Err(e) => {
                print_json(&json!({"error": format!("--args is not JSON: {}", e)}));
                return 2;
            }
        };
        it.fuel = 50_000_000;
        return match driver::value_of_call(&a, &mut it, &path, &args_j) {
            Ok(v) => {
                print_json(&json!({"value": v.to_json(), "agentlang": v.show()}));
                0
            }
            Err(e) => {
                print_json(&json!({"runtime_error": e}));
                1
            }
        };
    }
    if let Some(file) = flag(&rest, "--cases") {
        let module = flag(&rest, "--module").unwrap_or_default();
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) => {
                print_json(&json!({"error": e.to_string()}));
                return 2;
            }
        };
        let cases: J = serde_json::from_str(&text).unwrap_or(json!({}));
        let mut results = vec![];
        for (i, c) in cases["cases"].as_array().cloned().unwrap_or_default().iter().enumerate() {
            let f = c["function"].as_str().unwrap_or("");
            let path = if module.is_empty() { f.to_string() } else { format!("{}.{}", module, f) };
            it.fuel = 20_000_000;
            let t0 = std::time::Instant::now();
            match driver::value_of_call(&a, &mut it, &path, &c["args"]) {
                Ok(v) => results.push(json!({"index": i, "value": v.to_json(), "ms": t0.elapsed().as_millis() as u64})),
                Err(e) => results.push(json!({"index": i, "runtime_error": e})),
            }
        }
        println!("{}", json!({"results": results}));
        return 0;
    }
    print_json(&json!({"error": "pass --expr, --call or --cases"}));
    2
}

// ------------------------------------------------------------------- ask

fn sig_text(f: &check::FnInfo) -> String {
    let mut tps: Vec<String> = f.tparams.clone();
    tps.extend(f.evars.clone());
    let tp = if tps.is_empty() { String::new() } else { format!("[{}]", tps.join(", ")) };
    format!(
        "{}{} ({}) -> {} effects {}",
        f.path,
        tp,
        f.params.iter().map(|(n, t, m)| format!("{}: {}{}", n, if *m { "mut " } else { "" }, t.show())).collect::<Vec<_>>().join(", "),
        f.ret.show(),
        f.effects.show()
    )
}

fn type_text(g: &check::Globals, p: &str) -> Option<String> {
    if let Some(r) = g.records.get(p) {
        let tp = if r.tparams.is_empty() { String::new() } else { format!("[{}]", r.tparams.join(", ")) };
        if r.opaque {
            return Some(format!("type {}{} (opaque)", p, tp));
        }
        return Some(format!("type {}{} {{ {} }}", p, tp, r.fields.iter().map(|(n, t)| format!("{}: {}", n, t.show())).collect::<Vec<_>>().join(", ")));
    }
    if let Some(e) = g.enums.get(p) {
        let tp = if e.tparams.is_empty() { String::new() } else { format!("[{}]", e.tparams.join(", ")) };
        let vs: Vec<String> = e
            .variants
            .iter()
            .map(|(n, fs)| if fs.is_empty() { format!("{}.{}", p, n) } else { format!("{}.{}({})", p, n, fs.iter().map(|(f, t)| format!("{}: {}", f, t.show())).collect::<Vec<_>>().join(", ")) })
            .collect();
        return Some(format!("enum {}{} = {}", p, tp, vs.join(" | ")));
    }
    None
}

fn cmd_ask(args: Vec<String>) -> i32 {
    let (dir, rest) = split_dir(&args);
    let mut q = rest.first().cloned().unwrap_or_default();
    let mut arg = rest.get(1..).map(|x| x.join(" ")).unwrap_or_default();
    // a bare path is a query too: `agentlang ask std.map` lists std.map; `agentlang ask app.x.f` is a signature
    const QUERIES: [&str; 8] = ["std", "signature", "module", "callers", "effects", "search", "similar", "manifest"];
    if !QUERIES.contains(&q.as_str()) && q.contains('.') && arg.is_empty() {
        arg = q.clone();
        q = if arg.starts_with("std.") { "std".into() } else { "signature".into() };
    }
    let bare_module = q == "signature";
    // std queries work without a project
    let root = project::find_root(&dir);
    let analysis = root.as_ref().and_then(|r| driver::analyze(r).ok());
    let std_only;
    let g: &check::Globals = match &analysis {
        Some(a) => &a.g,
        None => {
            let sm = check::std_modules();
            std_only = check::build_globals(&[], &sm).0;
            &std_only
        }
    };
    if bare_module && g.fns.values().any(|f| f.module == arg) {
        q = "module".into();
    }
    match q.as_str() {
        "std" => {
            let mut fns: Vec<&check::FnInfo> = g.fns.values().filter(|f| f.is_std && f.path.starts_with(&arg)).collect();
            fns.sort_by(|a, b| a.path.cmp(&b.path));
            let mut types: Vec<String> = g.type_names().into_iter().filter(|t| t.starts_with("std.") && t.starts_with(&arg)).filter_map(|t| type_text(g, &t)).collect();
            types.sort();
            let consts: Vec<String> = stdlib::STD_CONSTS.iter().filter(|c| c.0.starts_with(&arg)).map(|c| format!("{}: {} — {}", c.0, c.1, c.2)).collect();
            let lines: Vec<String> = fns
                .iter()
                .map(|f| {
                    let short = f.path.rsplit('.').next().unwrap_or("");
                    let usage = match f.params.split_first() {
                        Some(((r, _, _), rest)) => format!("{}.{}({})", r, short, rest.iter().map(|p| p.0.clone()).collect::<Vec<_>>().join(", ")),
                        None => format!("{}()", f.path),
                    };
                    format!("{}  — {}  | use: {}", sig_text(f).replace(" effects {}", ""), f.doc, usage)
                })
                .collect();
            if lines.is_empty() && types.is_empty() && consts.is_empty() {
                let mods: std::collections::BTreeSet<String> = g.fns.values().filter(|f| f.is_std).map(|f| f.module.clone()).collect();
                print_json(&json!({"error": format!("nothing under `{}`", arg), "std_modules": mods}));
                return 1;
            }
            print_json(&json!({"types": types, "constants": consts, "functions": lines, "notes": [
                "method form works on the first parameter: items.len(), text.split(\",\"); so do full calls: std.list.len(xs: items)",
                "positional arguments are fine; `agentlang fix` stores them named",
                "functions returning Option/Result: handle with match, `?`, .unwrap_or(default), or .unwrap() (stops on none/err)",
                "effect variables like {e} take the effects of the function you pass in"
            ]}));
            0
        }
        "signature" => {
            if let Some(f) = g.fns.get(&arg) {
                print_json(&json!({"signature": sig_text(f), "why": f.doc, "file": f.file, "line": f.span.line, "literal_params": f.literal}));
                return 0;
            }
            if let Some(t) = type_text(g, &arg) {
                print_json(&json!({"type": t}));
                return 0;
            }
            let all = g.all_names();
            print_json(&json!({"error": format!("unknown `{}`", arg), "did_you_mean": diag::nearest(&arg, all.iter(), 5)}));
            1
        }
        "module" => {
            let mut items = vec![];
            let mut fns: Vec<&check::FnInfo> = g.fns.values().filter(|f| f.module == arg).collect();
            fns.sort_by_key(|f| (f.span.line, f.path.clone()));
            for t in g.type_names().into_iter().filter(|t| t.rsplitn(2, '.').nth(1) == Some(arg.as_str())) {
                if let Some(x) = type_text(g, &t) {
                    items.push(x);
                }
            }
            for f in fns {
                items.push(format!("{}{}{}", if f.public { "pub " } else { "" }, sig_text(f), if f.doc.is_empty() { String::new() } else { format!("  — {}", f.doc) }));
            }
            if items.is_empty() {
                let mods: std::collections::BTreeSet<String> = g.fns.values().map(|f| f.module.clone()).collect();
                print_json(&json!({"error": format!("no module `{}`", arg), "modules": mods}));
                return 1;
            }
            print_json(&json!({"module": arg, "items": items}));
            0
        }
        "callers" => {
            let a = match &analysis {
                Some(a) => a,
                None => return no_project(),
            };
            let callers: Vec<String> = a.out.facts.iter().filter(|(_, f)| f.refs.contains(&arg)).map(|(k, _)| k.clone()).collect();
            print_json(&json!({"symbol": arg, "referenced_by": callers}));
            0
        }
        "effects" => {
            match g.fns.get(&arg) {
                Some(f) => {
                    let calls: Vec<String> = analysis
                        .as_ref()
                        .and_then(|a| a.out.facts.get(&arg))
                        .map(|fx| fx.refs.iter().filter_map(|r| g.fns.get(r)).filter(|c| !c.effects.is_empty()).map(|c| format!("{} {}", c.path, c.effects.show())).collect())
                        .unwrap_or_default();
                    print_json(&json!({"symbol": arg, "declared": f.effects.show(), "effectful_calls": calls}));
                    0
                }
                None => {
                    print_json(&json!({"error": format!("unknown function `{}`", arg)}));
                    1
                }
            }
        }
        "search" => {
            let words: Vec<String> = arg.to_lowercase().split_whitespace().map(String::from).collect();
            let mut hits: Vec<(usize, String)> = vec![];
            for f in g.fns.values() {
                let hay = format!("{} {}", f.path, f.doc).to_lowercase();
                let score = words.iter().filter(|w| hay.contains(w.as_str())).count();
                if score > 0 {
                    hits.push((score, format!("{}  — {}", sig_text(f), f.doc)));
                }
            }
            for t in g.type_names() {
                let score = words.iter().filter(|w| t.to_lowercase().contains(w.as_str())).count();
                if score > 0 {
                    if let Some(x) = type_text(g, &t) {
                        hits.push((score, x));
                    }
                }
            }
            hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            print_json(&json!({"query": arg, "results": hits.into_iter().take(25).map(|h| h.1).collect::<Vec<_>>()}));
            0
        }
        "similar" => {
            let a = match &analysis {
                Some(a) => a,
                None => return no_project(),
            };
            let mut fns: Vec<(String, String)> = vec![];
            for m in a.modules() {
                for it in &m.items {
                    if let ast::Item::Fn(f) = it {
                        fns.push((format!("{}.{}", m.path, f.name), lints::normalized_body(f)));
                    }
                }
            }
            let target = fns.iter().find(|(p, _)| *p == arg).map(|x| x.1.clone());
            let target = match target {
                Some(t) => t,
                None => {
                    // treat the argument as words: search by name
                    let mut r: Vec<String> = fns.iter().filter(|(p, _)| arg.split_whitespace().any(|w| p.contains(w))).map(|(p, _)| p.clone()).collect();
                    r.sort();
                    print_json(&json!({"note": "not a function path; functions whose names contain the words", "results": r}));
                    return 0;
                }
            };
            let mut scored: Vec<(f64, String)> = fns.iter().filter(|(p, _)| *p != arg).map(|(p, b)| (lints::similarity(&target, b), p.clone())).collect();
            scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
            print_json(&json!({"symbol": arg, "most_similar": scored.into_iter().take(5).map(|(s, p)| json!({"symbol": p, "similarity": (s * 100.0).round() / 100.0})).collect::<Vec<_>>()}));
            0
        }
        "manifest" => {
            let a = match &analysis {
                Some(a) => a,
                None => return no_project(),
            };
            let m = &a.project.manifest;
            print_json(&json!({
                "name": m.name,
                "grants": m.grants,
                "glossary": m.glossary.iter().map(|(k, (d, _))| (k.clone(), d.clone())).collect::<std::collections::BTreeMap<_, _>>(),
                "decisions": m.decisions.iter().map(|(d, t)| json!({"date": d, "text": t})).collect::<Vec<_>>(),
                "rules_off": m.rules_off,
                "modules": a.modules().iter().map(|m| m.path.clone()).collect::<Vec<_>>(),
            }));
            0
        }
        _ => {
            print_json(&json!({"error": "unknown query", "queries": ["std [PREFIX]", "signature PATH", "module PATH", "callers PATH", "effects PATH", "search WORDS", "similar PATH", "manifest"]}));
            2
        }
    }
}

fn no_project() -> i32 {
    print_json(&json!({"error": "no agentlang.toml found"}));
    2
}

// ------------------------------------------------------------------- review

fn cmd_review(args: Vec<String>) -> i32 {
    let (dir, _) = split_dir(&args);
    let root = match root_or_exit(&dir) {
        Ok(r) => r,
        Err(c) => return c,
    };
    let r = match driver::run_check(&root, false) {
        Ok(r) => r,
        Err(d) => {
            print_json(&json!({"error": d.to_json()}));
            return 1;
        }
    };
    let a = driver::analyze(&root).ok();
    let mut items = vec![];
    if let Some(a) = &a {
        for m in a.modules() {
            for it in &m.items {
                if let ast::Item::Fn(f) = it {
                    let path = format!("{}.{}", m.path, f.name);
                    let fi = &a.g.fns[&path];
                    items.push(json!({
                        "symbol": path.to_string(),
                        "signature": sig_text(fi),
                        "why": f.why,
                        "contracts": f.requires.iter().map(|x| format!("requires {}", printer::Printer::default().expr(&x.value))).chain(f.ensures.iter().map(|x| format!("ensures {}", printer::Printer::default().expr(&x.value)))).collect::<Vec<_>>(),
                        "examples": f.examples.len(),
                        "status": if check::body_has_todo(&f.body) { "spec (awaiting implementation)" } else { "implemented" },
                    }));
                }
            }
        }
    }
    print_json(&json!({"verdict": r.verdict, "functions": items, "errors": r.diags.iter().filter(|d| d.severity == diag::Severity::Error).count()}));
    0
}

// ------------------------------------------------------------------- new

fn cmd_new(args: Vec<String>) -> i32 {
    if args.len() < 2 {
        print_json(&json!({"error": "usage: agentlang new DIR NAME"}));
        return 2;
    }
    let dir = PathBuf::from(&args[0]);
    let name = &args[1];
    let _ = std::fs::create_dir_all(dir.join("src/app"));
    let manifest = format!("[project]\nname = \"{}\"\nagentlang = \"0.2\"\n\n[grants]\nmain = [\"log\"]\n\n[glossary]\n\n[rules]\noff = []\n", name);
    let main_src = "module app.main\n\npub fn main():\n    why \"program entry point\"\n    effects {log}\n    std.io.print(text: \"hello\")\n";
    let w = |p: PathBuf, s: &str| -> Result<(), Diag> {
        if p.exists() {
            return Ok(());
        }
        std::fs::write(&p, s).map_err(|e| Diag::error("E-IO", diag::Span::default(), e.to_string()))
    };
    if let Err(d) = w(dir.join("agentlang.toml"), &manifest).and_then(|_| w(dir.join("src/app/main.agentlang"), main_src)) {
        print_json(&json!({"error": d.to_json()}));
        return 1;
    }
    print_json(&json!({"created": dir.display().to_string(), "next": "agentlang fix && agentlang check"}));
    0
}

const GRAMMAR: &str = r#"Agentlang 0.2 grammar. Blocks open with `:` and are delimited by indentation (4 spaces).
Write loose, store strict: everything marked (loose) is accepted and `agentlang fix` writes the strict form.

file      := "module" path NL item*
item      := fn | type | enum | const | test | property
fn        := ["pub"] ("fn" | "def"(loose)) name ["[" tparam,... "]"] "(" [name ":" ["mut"] type ,...] ")" ["->" type] ":" NL
             INDENT header* stmt+ DEDENT          (omitted `-> T` means Unit)
header    := "why" TEXT | "allow" rule "why" TEXT | "effects" "{" label,... "}" | "requires" expr | "ensures" expr | "example" expr
             (loose: a docstring as the first line becomes `why`; omitted `effects` is inferred)
type      := ["pub"] "type" Name ["[" T,... "]"] ":" NL INDENT ["why" TEXT] (field ":" type NL)+ ("invariant" expr NL)* DEDENT
enum      := ["pub"] "enum" Name ["[" T,... "]"] ":" NL INDENT ["why" TEXT] (Variant ["(" field ":" type,... ")"] NL)+ DEDENT
const     := ["pub"] "const" name ":" type "=" literal
test      := "test" TEXT ":" NL INDENT ("covers" path NL)* ("let" name [":" type] "=" expr NL | "expect" expr NL)+ DEDENT
property  := "property" TEXT ":" NL INDENT ("covers" path NL)* ("forall" name ":" type NL)+ (let | expect)+ DEDENT
             (loose: `covers` is inferred from the functions the test calls)
stmt      := ("let" | "var") name [":" type] "=" expr | name "=" expr (loose: declares when new) | target ("+="|"-="|"*="|"/=") expr
           | "if" expr ":" block ("elif" expr ":" block)* ["else" ":" block]
           | "match" expr ":" NL INDENT ("case" pattern ":" block)+ ["case" "_" ":" block] DEDENT
           | "for" name [":" type] "in" (expr | expr "..<" expr | expr "..=" expr | "range(" ... ")") ":" block
           | "while" expr ["bound" expr] ":" block      (default bound 1000000)
           | "return" [expr] | expr | "fail(why: " TEXT ")" | "ignore(value: " expr ", why: " TEXT ")" | "todo" | "debug(value: " expr ")"
block     := NL INDENT stmt+ DEDENT | simple-stmt on the same line
pattern   := Enum.Variant ["(" (field ":" name | name),... ")"] | Variant(...) | INT | TEXT | true | false | "_"
expr      := literal | name | expr "." name | call | expr "[" expr "]" (an Option) | expr op expr | "not" expr | "-" expr | expr "?"
           | "fn(" [name [":" type],...] ")" ["->" type] ":" expr | "lambda" names ":" expr (loose)
call      := callee "(" [[name (":" | "=")] expr ,...] ")"     positional arguments are named by the checker
           | expr "." method "(" ... ")"   (UFCS: xs.len() is std.list.len(xs: xs); familiar aliases accepted)
op        := "or" < "and" < "not" < (== != < <= > >=, no chaining) < "++" < (+ -) < (* / // %)   (loose: && || ! and + on Text/List)
literal   := INT | FLOAT (always has a dot) | TEXT ("..." or '...'; \n \t \" \' \\) | true | false | [e, ...] | {k: v, ...}
types     := Int Float Bool Text Bytes Unit List[T] Map[K, V] Set[T] Untrusted[T] Option[T] Result[T, E] Name[...] fn(T) -> U
             (loose: int str float bool list dict set Optional)
effects   := fs.read fs.write fs.delete net.out net.in proc clock random env log db.read db.write ffi
names     := short names resolve to the module, the prelude (some none ok err Option Result), std modules, other project modules
"#;
