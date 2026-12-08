//! `agentlang check`: the full per-edit pipeline, verdict objects and the last-green snapshot.

use crate::ast::*;
use crate::check::{self, CheckOutput, Globals};
use crate::diag::{hex_hash, Diag, Severity, Span};
use crate::interp::{Caps, Exc, Interp, RtErr};
use crate::lints;
use crate::printer::Printer;
use crate::project::{self, Project};
use crate::value::Value;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

pub struct Analysis {
    pub project: Project,
    pub std_mods: Vec<Module>,
    pub g: Globals,
    pub out: CheckOutput,
    pub diags: Vec<Diag>,
}

impl Analysis {
    pub fn modules(&self) -> Vec<&Module> {
        self.project.files.iter().filter_map(|f| f.module.as_ref()).collect()
    }
    pub fn blocking(&self) -> bool {
        self.diags.iter().any(|d| d.severity == Severity::Error && check::is_blocking(d.code))
    }
    pub fn interp(&self, caps: Caps) -> Interp<'_> {
        Interp::new(&self.g, &self.modules(), caps, self.project.root.clone())
    }
}

pub fn analyze(root: &Path) -> Result<Analysis, Diag> {
    let mut project = project::load(root)?;
    let std_mods = check::std_modules();
    // 1. qualify short names, implicit declarations (syntactic)
    {
        let names = {
            let mods: Vec<&Module> = project.files.iter().filter_map(|f| f.module.as_ref()).collect();
            crate::resolve::Names::build(&mods, &std_mods)
        };
        for f in project.files.iter_mut() {
            if let Some(m) = f.module.as_mut() {
                crate::resolve::resolve_module(m, &names);
            }
        }
    }
    let mods: Vec<&Module> = project.files.iter().filter_map(|f| f.module.as_ref()).collect();
    let (mut g, gdiags) = check::build_globals(&mods, &std_mods);
    // 2. check; functions without an `effects` line get their effects inferred (to a fixpoint,
    //    since a caller's effects include its callees')
    let mut out = check::check_project(&g, &mods);
    for _ in 0..6 {
        let mut changed = false;
        for (path, ex) in &out.elab.fn_effects {
            if let Some(fi) = g.fns.get_mut(path) {
                let mut es = crate::types::EffSet::default();
                for i in &ex.items {
                    if crate::printer::is_effect_var(i) {
                        es.vars.insert(i.clone());
                    } else {
                        es.labels.insert(i.clone());
                    }
                }
                if fi.effects != es {
                    fi.effects = es;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
        out = check::check_project(&g, &mods);
    }
    drop(mods);
    // 3. elaborate: the program that runs (and that `agentlang fix` writes) is the strict one
    for f in project.files.iter_mut() {
        if let Some(m) = f.module.as_mut() {
            crate::elaborate::apply_module(m, &out.elab);
        }
    }
    // cascade suppression: an item that failed to parse is missing from the symbol table, so
    // unknown-name errors that point into a module with a parse error are consequences, not causes.
    let broken: Vec<String> = project
        .files
        .iter()
        .filter(|f| project.diags.iter().any(|d| d.file == f.rel && d.severity == Severity::Error))
        .map(|f| f.rel.trim_start_matches("src/").trim_end_matches(".agentlang").replace('/', "."))
        .collect();
    let mut diags: Vec<Diag> = project.diags.clone();
    for d in gdiags.iter().chain(out.diags.iter()) {
        let cascade = matches!(d.code, "E-NAME-UNKNOWN" | "E-COVERS" | "E-TYPE-UNKNOWN" | "E-UNUSED-ITEM")
            && broken.iter().any(|m| d.message.contains(&format!("`{}.", m)) || d.message.contains(&format!(" {}.", m)));
        if !cascade {
            diags.push(d.clone());
        }
    }
    Ok(Analysis { project, std_mods, g, out, diags })
}

#[derive(Default, Debug)]
pub struct RunStats {
    pub examples: usize,
    pub tests: usize,
    pub property_cases: usize,
    pub failed: usize,
    pub pending: usize,
}

fn rt_diag(code: &'static str, file: &str, span: Span, sym: &str, what: &str, e: &RtErr) -> Diag {
    let mut d = Diag::error(code, span, format!("{} failed at runtime: {}", what, e.msg)).in_file(file).symbol(sym.to_string());
    if !e.func.is_empty() {
        d = d.note(format!("failure inside {} at line {}", e.func, e.span.line));
    }
    if e.trace.len() > 1 {
        d = d.note(format!("call stack: {}", e.trace.join(" <- ")));
    }
    d
}

fn run_assertion(it: &mut Interp, e: &Expr) -> Result<Option<String>, RtErr> {
    // Ok(None) = passed; Ok(Some(msg)) = assertion false; Err = runtime failure
    let res = (|| -> Result<Option<String>, Exc> {
        if let ExprKind::Binary(BinOp::Eq, l, r) = &e.kind {
            let a = it.eval(l)?;
            let b = it.eval(r)?;
            if a == b {
                return Ok(None);
            }
            let ls = crate::abbreviate::short_expr(l, it.g);
            let rs = crate::abbreviate::short_expr(r, it.g);
            if crate::printer::Printer::default().expr(r) == b.show() || rs == b.brief() || matches!(b, Value::Bool(_)) {
                return Ok(Some(format!("{} returned {}, expected {}", ls, a.brief(), b.brief())));
            }
            return Ok(Some(format!("left side {} is {}, right side {} is {}", ls, a.brief(), rs, b.brief())));
        }
        let v = it.eval(e)?;
        Ok(if v.as_bool() { None } else { Some("evaluated to false".into()) })
    })();
    match res {
        Ok(x) => Ok(x),
        Err(Exc::Fail(e)) => Err(e),
        Err(Exc::Prop(v)) => Err(RtErr { msg: format!("`?` propagated {} out of an assertion", v.show()), span: e.span, func: String::new(), trace: vec![] }),
    }
}

pub fn run_tests(a: &Analysis, property_cases: usize) -> (Vec<Diag>, RunStats, HashSet<(String, u32)>) {
    run_tests_opt(&a.g, &a.modules(), &a.project.root, property_cases, 2)
}

pub fn run_tests_on(g: &Globals, modules: &[&Module], root: &Path, property_cases: usize) -> (Vec<Diag>, RunStats, HashSet<(String, u32)>) {
    run_tests_opt(g, modules, root, property_cases, 0)
}

/// Re-run a failed example with tracing on: what every executed line bound or decided.
fn trace_note(it: &mut Interp, e: &Expr) -> Option<String> {
    it.reset_env();
    it.fuel = 200_000;
    it.trace = Some(vec![]);
    let _ = run_assertion(it, e);
    let t = it.trace.take()?;
    if t.is_empty() {
        return None;
    }
    let mut lines: Vec<String> = vec![];
    if t.len() > 30 {
        lines.extend(t[..12].iter().cloned());
        lines.push(format!("... {} more steps ...", t.len() - 28));
        lines.extend(t[t.len() - 16..].iter().cloned());
    } else {
        lines = t;
    }
    Some(format!("trace of this example (line: what happened):\n      {}", lines.join("\n      ")))
}

/// `traces`: how many failing examples get an execution trace attached.
pub fn run_tests_opt(g: &Globals, modules: &[&Module], root: &Path, property_cases: usize, traces: usize) -> (Vec<Diag>, RunStats, HashSet<(String, u32)>) {
    let mut traces_left = traces;
    let mut diags = vec![];
    let mut stats = RunStats::default();
    let mut it = Interp::new(g, modules, Caps { test_mode: true, granted: None }, root.to_path_buf());
    for m in modules.iter().copied() {
        for item in &m.items {
            match item {
                Item::Fn(f) => {
                    let path = format!("{}.{}", m.path, f.name);
                    let sym = path.to_string();
                    if check::body_has_todo(&f.body) {
                        stats.pending += f.examples.len();
                        continue;
                    }
                    for ex in &f.examples {
                        stats.examples += 1;
                        it.reset_env();
                        it.fuel = 5_000_000;
                        it.seed(hex_hash(&sym).len() as u64 + ex.span.line as u64);
                        match run_assertion(&mut it, &ex.value) {
                            Ok(None) => {}
                            Ok(Some(msg)) => {
                                stats.failed += 1;
                                let mut d = Diag::error("E-EXAMPLE-FAILED", ex.span, format!("example failed: {}", msg)).in_file(&m.file).symbol(sym.clone());
                                if traces_left > 0 {
                                    if let Some(t) = trace_note(&mut it, &ex.value) {
                                        traces_left -= 1;
                                        d = d.note(t);
                                    }
                                }
                                diags.push(d);
                            }
                            Err(e) => {
                                stats.failed += 1;
                                let mut d = rt_diag("E-EXAMPLE-FAILED", &m.file, ex.span, &sym, "example", &e);
                                if traces_left > 0 {
                                    if let Some(t) = trace_note(&mut it, &ex.value) {
                                        traces_left -= 1;
                                        d = d.note(t);
                                    }
                                }
                                diags.push(d);
                            }
                        }
                    }
                }
                Item::Test(t) => {
                    let sym = format!("{}.\"{}\"", m.path, t.name);
                    let cases = if t.is_property { property_cases } else { 1 };
                    let mut seed = crate::diag::fnv64(sym.as_bytes());
                    let mut failed = false;
                    for case in 0..cases {
                        if failed {
                            break;
                        }
                        it.reset_env();
                        it.fuel = 5_000_000;
                        seed = seed.wrapping_add(case as u64 + 1);
                        it.seed(seed);
                        let mut shown = vec![];
                        for (n, ty, _) in &t.foralls {
                            let tt = check::resolve_type(g, ty, &check::TypeScope { tparams: &[] }, &[]).unwrap_or(crate::types::Ty::Unit);
                            let size = 2 + (case as u32 % 8);
                            let v = it.gen(&tt, size);
                            shown.push(format!("{} = {}", n, v.show()));
                            it.bind_pub(n, v);
                        }
                        if t.is_property {
                            stats.property_cases += 1;
                        } else {
                            stats.tests += 1;
                        }
                        for l in &t.lines {
                            match l {
                                TestLine::Let { name, value, span, .. } => match it.eval(value) {
                                    Ok(v) => it.bind_pub(name, v),
                                    Err(Exc::Fail(e)) => {
                                        if t.is_property && e.msg.starts_with("precondition failed") {
                                            break;
                                        }
                                        diags.push(rt_diag("E-TEST-FAILED", &m.file, *span, &sym, "test setup", &e));
                                        failed = true;
                                        break;
                                    }
                                    Err(Exc::Prop(_)) => {
                                        failed = true;
                                        break;
                                    }
                                },
                                TestLine::Expect { expr, span } => match run_assertion(&mut it, expr) {
                                    Ok(None) => {}
                                    Ok(Some(msg)) => {
                                        let mut d = Diag::error("E-TEST-FAILED", *span, format!("{} \"{}\" failed: {}", if t.is_property { "property" } else { "test" }, t.name, msg))
                                            .in_file(&m.file)
                                            .symbol(sym.clone());
                                        if !shown.is_empty() {
                                            d = d.note(format!("counterexample: {}", shown.join(", ")));
                                        }
                                        diags.push(d);
                                        failed = true;
                                        break;
                                    }
                                    Err(e) => {
                                        if t.is_property && e.msg.starts_with("precondition failed") {
                                            break;
                                        }
                                        let mut d = rt_diag("E-TEST-FAILED", &m.file, *span, &sym, "expect", &e);
                                        if !shown.is_empty() {
                                            d = d.note(format!("counterexample: {}", shown.join(", ")));
                                        }
                                        diags.push(d);
                                        failed = true;
                                        break;
                                    }
                                },
                            }
                        }
                    }
                    if failed {
                        stats.failed += 1;
                    }
                }
                _ => {}
            }
        }
    }
    let cov = std::mem::take(&mut it.coverage);
    (diags, stats, cov)
}

fn coverage_diags(a: &Analysis, cov: &HashSet<(String, u32)>) -> Vec<Diag> {
    let mut out = vec![];
    for m in a.modules() {
        for item in &m.items {
            if let Item::Fn(f) = item {
                if check::body_has_todo(&f.body) {
                    continue;
                }
                let path = format!("{}.{}", m.path, f.name);
                let mut br = vec![];
                lints::branches(&f.body, &mut br);
                let missing: Vec<&(u32, String)> = br.iter().filter(|(l, _)| !cov.contains(&(path.clone(), *l))).collect();
                if !missing.is_empty() {
                    let lines: Vec<String> = missing.iter().map(|(l, k)| format!("line {} ({})", l, k)).collect();
                    out.push(
                        Diag::error("E-UNCOVERED-BRANCH", Span::new(missing[0].0, 1), format!("no example or test reaches: {}", lines.join(", ")))
                            .in_file(&m.file)
                            .symbol(path.to_string())
                            .note("add an `example` line (on an exported function) or a `test` block whose input takes each branch"),
                    );
                }
            }
        }
    }
    out
}

// ---------------- snapshot of the last green state (for review views and the test-tampering guard)

pub fn item_hashes(a: &Analysis) -> BTreeMap<String, J> {
    let mut covers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for m in a.modules() {
        for it in &m.items {
            if let Item::Test(t) = it {
                for c in &t.covers {
                    covers.entry(c.value.clone()).or_default().push(Printer::item_text(it));
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    for m in a.modules() {
        for it in &m.items {
            if let Item::Fn(f) = it {
                let path = format!("{}.{}", m.path, f.name);
                let body = Printer::default().body_text(&f.body);
                let header = crate::printer::fn_header(f);
                let mut tests: Vec<String> = f.examples.iter().map(|e| Printer::default().expr(&e.value)).collect();
                tests.extend(covers.get(&path).cloned().unwrap_or_default());
                let effects: Vec<String> = a.g.fns.get(&path).map(|fi| fi.effects.labels.iter().cloned().collect()).unwrap_or_default();
                out.insert(
                    path,
                    json!({
                        "body": hex_hash(&format!("{}\n{}", header, body)),
                        "tests": hex_hash(&tests.join("\n")),
                        "effects": effects,
                        "overrides": f.allows.iter().map(|x| format!("{}: {}", x.rule, x.why)).collect::<Vec<_>>(),
                    }),
                );
            } else if !matches!(it, Item::Test(_)) {
                let path = format!("{}.{}", m.path, it.name());
                out.insert(path, json!({"body": hex_hash(&Printer::item_text(it))}));
            }
        }
    }
    out
}

pub fn tree_hash(p: &Project) -> String {
    let mut s = String::new();
    for f in &p.files {
        s.push_str(&f.rel);
        s.push('\0');
        s.push_str(&f.text);
        s.push('\0');
    }
    s.push_str(&p.manifest.raw);
    hex_hash(&s)
}

pub fn load_snapshot(root: &Path) -> Option<J> {
    let t = std::fs::read_to_string(root.join(".agentlang/last_green.json")).ok()?;
    serde_json::from_str(&t).ok()
}

pub struct CheckResult {
    pub verdict: J,
    pub diags: Vec<Diag>,
    pub probes: crate::probe::Report,
}

pub fn run_check(root: &Path, release: bool) -> Result<CheckResult, Diag> {
    let started = std::time::Instant::now();
    let a = analyze(root)?;
    let mods = a.modules();
    let mut diags = a.diags.clone();
    // canonical form (only for files that parsed completely)
    let parse_failed: BTreeSet<String> = a.project.diags.iter().filter(|d| d.code == "E-SYNTAX" || d.code == "E-FOREIGN-SYNTAX" || d.code.starts_with("E-NONCANONICAL")).map(|d| d.file.clone()).collect();
    for f in &a.project.files {
        if let Some(m) = &f.module {
            if !parse_failed.contains(&f.rel) {
                diags.extend(lints::canonical(&f.rel, &f.text, m, &a.g, release));
            }
            if m.line_count > lints::LIMIT_FILE_LINES {
                diags.push(Diag::error("E-LIMIT", Span::new(1, 1), format!("file has {} lines (limit {}); split the module", m.line_count, lints::LIMIT_FILE_LINES)).in_file(&f.rel));
            }
        }
    }
    for m in &mods {
        for it in &m.items {
            if let Item::Fn(f) = it {
                diags.extend(lints::limits(m, f, &format!("{}.{}", m.path, f.name)));
            }
        }
    }
    diags.extend(lints::unused_items(&mods, &a.out.facts));
    diags.extend(lints::untested(&mods));
    diags.extend(lints::duplicates(&mods));
    diags.extend(lints::glossary(&mods, &a.project.manifest));
    diags.extend(lints::grants(&mods, &a.g, &a.project.manifest));
    diags.extend(lints::scaffolding(&mods, &a.out.facts, release));
    diags.extend(lints::contracts(&mods, &a.g));

    // run examples, tests and properties when the program is well-formed
    let blocking = diags.iter().any(|d| d.severity == Severity::Error && check::is_blocking(d.code));
    let mut stats = RunStats::default();
    let mut ran = false;
    let mut probes = crate::probe::Report::default();
    if !blocking {
        crate::interp::set_deadline(Some(std::time::Instant::now() + std::time::Duration::from_secs(8)));
        let (tdiags, st, cov) = run_tests(&a, 100);
        crate::interp::set_deadline(None);
        ran = true;
        let failures = !tdiags.is_empty();
        diags.extend(tdiags);
        stats = st;
        if !failures {
            diags.extend(coverage_diags(&a, &cov));
            crate::interp::set_deadline(Some(std::time::Instant::now() + std::time::Duration::from_millis(1500)));
            probes = crate::probe::run(&a.g, &mods, &a.project.root, true);
            diags.extend(probes.diags.drain(..));
            if release {
                crate::interp::set_deadline(Some(std::time::Instant::now() + std::time::Duration::from_millis(2500)));
                diags.extend(mutation_sample(&a, &mods, std::time::Instant::now()));
            }
            crate::interp::set_deadline(None);
        }
    }

    // dev profile: hygiene is reported but never blocks; `--profile release` makes it blocking
    if !release {
        for d in diags.iter_mut() {
            if d.severity == Severity::Error && check::is_hygiene(d.code) {
                d.severity = Severity::Warning;
            }
        }
    }

    // rule ablations from agentlang.toml [rules] off = [...]
    let off = &a.project.manifest.rules_off;
    diags.retain(|d| !off.iter().any(|o| o == d.code));

    diags.sort_by(|x, y| {
        (x.severity != Severity::Error, &x.file, x.span.line, x.span.col).cmp(&(y.severity != Severity::Error, &y.file, y.span.line, y.span.col))
    });
    let errors = diags.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = diags.len() - errors;
    let todos: Vec<String> = a.out.facts.iter().filter(|(_, f)| f.has_todo).map(|(k, _)| k.clone()).collect();

    // compare with the last green snapshot
    let hashes = item_hashes(&a);
    let snap = load_snapshot(&a.project.root);
    let mut effects_added = vec![];
    let mut tests_changed_with_code = vec![];
    let mut changed = vec![];
    if let Some(s) = &snap {
        let prev = s.get("items").cloned().unwrap_or(json!({}));
        for (path, h) in &hashes {
            match prev.get(path) {
                None => changed.push(format!("+{}", path)),
                Some(p) => {
                    let body_changed = p.get("body") != h.get("body");
                    let tests_changed = p.get("tests") != h.get("tests");
                    if body_changed || tests_changed {
                        changed.push(format!("~{}", path));
                    }
                    if body_changed && tests_changed && p.get("tests").is_some() {
                        tests_changed_with_code.push(path.clone());
                    }
                    let pe: BTreeSet<String> = p.get("effects").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                    if let Some(he) = h.get("effects").and_then(|x| x.as_array()) {
                        for e in he {
                            let e = e.as_str().unwrap_or("").to_string();
                            if !pe.contains(&e) {
                                effects_added.push(format!("{}: {}", path, e));
                            }
                        }
                    }
                }
            }
        }
        if let Some(po) = prev.as_object() {
            for k in po.keys() {
                if !hashes.contains_key(k) {
                    changed.push(format!("-{}", k));
                }
            }
        }
    } else {
        for (path, h) in &hashes {
            if let Some(he) = h.get("effects").and_then(|x| x.as_array()) {
                for e in he {
                    effects_added.push(format!("{}: {}", path, e.as_str().unwrap_or("")));
                }
            }
        }
    }
    let overrides: Vec<String> = mods
        .iter()
        .flat_map(|m| {
            m.items.iter().filter_map(move |it| if let Item::Fn(f) = it { Some((m, f)) } else { None }).flat_map(|(m, f)| {
                f.allows.iter().map(move |x| format!("{}.{}: {} \"{}\"", m.path, f.name, x.rule, x.why))
            })
        })
        .collect();
    let trust: Vec<String> = a.out.facts.iter().flat_map(|(k, f)| f.trust_points.iter().map(move |t| format!("{} {}", k, t))).collect();
    let verdict = if errors > 0 {
        "red"
    } else if !todos.is_empty() {
        "spec"
    } else {
        "green"
    };
    let th = tree_hash(&a.project);
    let v = json!({
        "verdict": verdict,
        "tier": "check",
        "profile": if release { "release" } else { "dev" },
        "tree_hash": th,
        "errors": errors,
        "warnings": warnings,
        "tests_run": if ran { json!(stats.examples + stats.tests + stats.property_cases) } else { json!("skipped: fix the errors above first") },
        "tests_failed": stats.failed,
        "todo": todos,
        "effects_added": effects_added,
        "overrides": overrides,
        "trust_points": trust,
        "changed_since_green": changed,
        "tests_changed_with_code": tests_changed_with_code,
        "elapsed_ms": started.elapsed().as_millis() as u64,
        "probes": probes.to_json(),
    });
    if verdict == "green" {
        let _ = std::fs::create_dir_all(a.project.root.join(".agentlang"));
        let snap = json!({"tree_hash": th, "items": hashes});
        let _ = std::fs::write(a.project.root.join(".agentlang/last_green.json"), serde_json::to_string_pretty(&snap).unwrap());
    }
    Ok(CheckResult { verdict: v, diags, probes })
}

pub fn value_of_call(a: &Analysis, it: &mut Interp, path: &str, args: &J) -> Result<Value, String> {
    let fi = a.g.fns.get(path).ok_or_else(|| format!("unknown function {}", path))?;
    let obj = args.as_object().ok_or("args must be a JSON object")?;
    let mut vals = vec![];
    for (n, t, _) in &fi.params {
        let j = obj.get(n).ok_or_else(|| format!("missing argument {}", n))?;
        vals.push((n.clone(), it.from_json(j, t)?));
    }
    it.reset_env();
    match it.call_function(path, vals, Span::default()) {
        Ok((v, _)) => Ok(v),
        Err(Exc::Fail(e)) => Err(format!("{} (in {} line {})", e.msg, e.func, e.span.line)),
        Err(Exc::Prop(v)) => Ok(v),
    }
}

/// A few mutants per function, on a time budget: tests that cannot tell a changed `<` from `<=`
/// usually miss the boundary case the hidden checks probe.
fn mutation_sample(a: &Analysis, mods: &[&Module], started: std::time::Instant) -> Vec<Diag> {
    let mut out = vec![];
    let mut seen: BTreeSet<(u32, String)> = BTreeSet::new();
    let mut total = 0usize;
    'outer: for (mi, m) in mods.iter().enumerate() {
        for (ii, it) in m.items.iter().enumerate() {
            let f = match it {
                Item::Fn(f) if !check::body_has_todo(&f.body) => f,
                _ => continue,
            };
            let n = crate::mutate::count_sites(f);
            if n == 0 {
                continue;
            }
            // spread up to 4 samples over the function's mutation sites
            let picks: BTreeSet<usize> = (0..4usize).map(|i| i * n / 4).collect();
            for k in picks {
                if total >= 40 || started.elapsed().as_millis() > 2500 {
                    break 'outer;
                }
                let (mf, applied) = crate::mutate::mutant(f, k);
                let mut mm: Module = (*mods[mi]).clone();
                mm.items[ii] = Item::Fn(mf);
                let mut variant: Vec<&Module> = mods.to_vec();
                variant[mi] = &mm;
                total += 1;
                let (ds, _, _) = run_tests_on(&a.g, &variant, &a.project.root, 20);
                if ds.is_empty() {
                    let (line, what) = applied.unwrap_or((f.span.line, String::new()));
                    if !seen.insert((line, what.clone())) {
                        continue;
                    }
                    out.push(
                        Diag::warning("W-MUTANT-SURVIVED", Span::new(line, 1), format!("no example or test notices if `{}` changes here: {}", f.name, what))
                            .in_file(&m.file)
                            .symbol(format!("{}.{}", m.path, f.name))
                            .note("add an `example` whose answer would differ under this change (often a boundary case)"),
                    );
                    if out.len() >= 3 {
                        break 'outer;
                    }
                }
            }
        }
    }
    out
}

/// `agentlang verify`: the slow tier. Properties with 1000 cases, then mutation testing.
pub fn run_verify(root: &Path, max_mutants: usize) -> Result<J, Diag> {
    let started = std::time::Instant::now();
    let a = analyze(root)?;
    if a.blocking() {
        return Ok(json!({"verdict": "red", "error": "the program has errors; run `agentlang check` first"}));
    }
    let (diags, stats, _) = run_tests(&a, 1000);
    if !diags.is_empty() {
        return Ok(json!({"verdict": "red", "tier": "verify", "diagnostics": diags.iter().map(|d| d.to_json()).collect::<Vec<_>>()}));
    }
    let mods: Vec<&Module> = a.modules();
    let mut killed = 0usize;
    let mut survived = vec![];
    let mut total = 0usize;
    'outer: for (mi, m) in mods.iter().enumerate() {
        for (ii, it) in m.items.iter().enumerate() {
            let f = match it {
                Item::Fn(f) if !check::body_has_todo(&f.body) => f,
                _ => continue,
            };
            let n = crate::mutate::count_sites(f);
            for k in 0..n {
                if total >= max_mutants {
                    break 'outer;
                }
                let (mf, applied) = crate::mutate::mutant(f, k);
                let mut mm: Module = (*mods[mi]).clone();
                mm.items[ii] = Item::Fn(mf);
                let mut variant: Vec<&Module> = mods.clone();
                variant[mi] = &mm;
                total += 1;
                let (ds, _, _) = run_tests_on(&a.g, &variant, &a.project.root, 100);
                if ds.is_empty() {
                    let (line, what) = applied.unwrap_or((0, String::new()));
                    survived.push(json!({"symbol": format!("{}.{}", m.path, f.name), "file": m.file, "line": line, "mutation": what}));
                } else {
                    killed += 1;
                }
            }
        }
    }
    let score = if total == 0 { 1.0 } else { killed as f64 / total as f64 };
    Ok(json!({
        "verdict": if survived.is_empty() { "green" } else { "amber" },
        "tier": "verify",
        "tests_run": stats.examples + stats.tests + stats.property_cases,
        "mutants": total,
        "killed": killed,
        "mutation_score": (score * 1000.0).round() / 1000.0,
        "survivors": survived,
        "note": "a surviving mutant is a change to the code that no example or test notices: add an example that distinguishes it",
        "elapsed_ms": started.elapsed().as_millis() as u64,
    }))
}

/// `agentlang accept`: rewrite failed `example CALL == EXPECTED` lines to what the call returns now.
/// For an intended change of behaviour: the reply lists every rewritten example with its old
/// expectation, so the author confirms the new results instead of retyping them. `only` limits
/// it to functions with these names. Returns the list lines.
pub fn accept_examples(root: &Path, only: Option<&[String]>, skip: &[String]) -> Result<Vec<String>, String> {
    let a = analyze(root).map_err(|d| d.message)?;
    if a.blocking() {
        return Ok(vec![]);
    }
    let mods = a.modules();
    let mut it = a.interp(Caps { test_mode: true, granted: None });
    let mut out = vec![];
    for f in &a.project.files {
        let m = match &f.module {
            Some(m) => m,
            None => continue,
        };
        let mut lines: Vec<String> = f.text.split('\n').map(|l| l.to_string()).collect();
        let mut notes = vec![];
        for item in &m.items {
            let fd = match item {
                Item::Fn(fd) if !check::body_has_todo(&fd.body) => fd,
                _ => continue,
            };
            if let Some(names) = only {
                if !names.iter().any(|n| n.rsplit('.').next() == Some(fd.name.as_str())) {
                    continue;
                }
            }
            for ex in &fd.examples {
                let (l, r) = match &ex.value.kind {
                    ExprKind::Binary(BinOp::Eq, l, r) => (l, r),
                    _ => continue,
                };
                it.reset_env();
                it.fuel = 5_000_000;
                let got = match it.eval(l) {
                    Ok(v) => v,
                    Err(Exc::Prop(v)) => v,
                    Err(_) => continue,
                };
                it.reset_env();
                let want = match it.eval(r) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                if got == want {
                    continue;
                }
                let idx = (ex.span.line as usize).saturating_sub(1);
                let old = match lines.get(idx) {
                    Some(t) if t.trim_start().starts_with("example ") => t.clone(),
                    _ => continue,
                };
                // an example the author has just written says what they expect: it stays
                if skip.iter().any(|k| k == old.trim()) {
                    continue;
                }
                let cut = match old.rfind(" == ") {
                    Some(c) => c,
                    None => continue,
                };
                lines[idx] = format!("{} == {}", &old[..cut], got.show());
                notes.push(format!("  {} == {}   (was {})", crate::abbreviate::short_expr(l, &a.g), got.brief_cut(160), want.brief_cut(80)));
            }
        }
        if notes.is_empty() {
            continue;
        }
        let text = lines.join("\n");
        // only a file that still parses is written
        let (pm, pds) = crate::project::parse_source(&f.rel, &text);
        if pm.is_none() || pds.iter().any(|d| d.severity == Severity::Error) {
            continue;
        }
        std::fs::write(root.join(&f.rel), &text).map_err(|e| e.to_string())?;
        out.extend(notes);
    }
    let _ = mods;
    Ok(out)
}

/// Examples written as `CALL == ?` are stored as `CALL == CALL`; once the program checks, the
/// right side becomes what the call returns. Returns one line per filled example.
pub fn fill_examples(root: &Path) -> Result<Vec<String>, String> {
    let a = analyze(root).map_err(|d| d.message)?;
    if a.blocking() {
        return Ok(vec![]);
    }
    let mut it = a.interp(Caps { test_mode: true, granted: None });
    let pr = crate::printer::Printer::default();
    let mut out = vec![];
    for f in &a.project.files {
        let m = match &f.module {
            Some(m) => m,
            None => continue,
        };
        let mut lines: Vec<String> = f.text.split('\n').map(|l| l.to_string()).collect();
        let mut notes = vec![];
        for item in &m.items {
            let fd = match item {
                Item::Fn(fd) if !check::body_has_todo(&fd.body) => fd,
                _ => continue,
            };
            for ex in &fd.examples {
                let (l, r) = match &ex.value.kind {
                    ExprKind::Binary(BinOp::Eq, l, r) => (l, r),
                    _ => continue,
                };
                if !matches!(l.kind, ExprKind::Call { .. }) || pr.expr(l) != pr.expr(r) {
                    continue;
                }
                it.reset_env();
                it.fuel = 5_000_000;
                let got = match it.eval(l) {
                    Ok(v) => v,
                    Err(Exc::Prop(v)) => v,
                    Err(Exc::Fail(e)) => {
                        notes.push(format!("  {} stops with `{}`: not filled", crate::abbreviate::short_expr(l, &a.g), e.msg));
                        continue;
                    }
                };
                let idx = (ex.span.line as usize).saturating_sub(1);
                let old = match lines.get(idx) {
                    Some(t) if t.trim_start().starts_with("example ") => t.clone(),
                    _ => continue,
                };
                // the two sides are the same text: the line is `example X == X`
                let body = old.trim_start().strip_prefix("example ").unwrap_or("");
                let half = match body.len().checked_sub(4).map(|n| n / 2) {
                    Some(h) if body.is_char_boundary(h) && body[h..].starts_with(" == ") => h,
                    _ => continue,
                };
                let indent = &old[..old.len() - old.trim_start().len()];
                lines[idx] = format!("{}example {} == {}", indent, &body[..half], got.show());
                notes.push(format!("  {} == {}", crate::abbreviate::short_expr(l, &a.g), got.brief_cut(200)));
            }
        }
        if notes.is_empty() {
            continue;
        }
        let text = lines.join("\n");
        let (pm, pds) = crate::project::parse_source(&f.rel, &text);
        if pm.is_none() || pds.iter().any(|d| d.severity == Severity::Error) {
            continue;
        }
        std::fs::write(root.join(&f.rel), &text).map_err(|e| e.to_string())?;
        out.extend(notes);
    }
    Ok(out)
}
