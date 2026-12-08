//! Canonical form, limits, unused items, duplicates, glossary and test-presence rules.

use crate::ast::*;
use crate::check::{to_snake, Globals, ItemFacts};
use crate::diag::{hex_hash, Diag, Span};
use crate::printer::{diff_hunks, Printer};
use crate::project::Manifest;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const LIMIT_COMPLEXITY: u32 = 15;
pub const LIMIT_NESTING: u32 = 4;
pub const LIMIT_PARAMS: usize = 5;
pub const LIMIT_FN_LINES: u32 = 60;
pub const LIMIT_FILE_LINES: usize = 400;
pub const LIMIT_RULES: &[&str] = &["limit.complexity", "limit.nesting", "limit.parameters", "limit.function_length", "boundary", "contract"];

pub fn canonical(rel: &str, text: &str, m: &Module, g: &crate::check::Globals, release: bool) -> Vec<Diag> {
    let canon = Printer::module(&crate::abbreviate::abbreviate_module(m, g));
    if canon == text {
        return vec![];
    }
    let hunks = diff_hunks(text, &canon);
    let total = hunks.len();
    if !release {
        // dev: loose source is fine; one note per file
        let first = hunks.first().map(|h| h.0).unwrap_or(1);
        return vec![Diag::warning(
            "W-NONCANONICAL",
            Span::new(first as u32, 1),
            format!("not in stored form ({} region(s) differ); `agentlang fix` rewrites the file into canonical, fully elaborated text", total),
        )
        .in_file(rel)];
    }
    let mut out = vec![];
    for (from, to, lines) in hunks.into_iter().take(4) {
        let src_lines: Vec<&str> = text.split('\n').collect();
        let found = if to >= from { src_lines[from - 1..to].join("\n") } else { String::new() };
        let expected = lines.join("\n");
        let msg = if to < from {
            if lines.iter().all(|l| l.trim().is_empty()) {
                format!("non-canonical layout: insert {} blank line(s) before line {}", lines.len(), from)
            } else {
                format!("non-canonical layout: insert before line {}", from)
            }
        } else if lines.is_empty() {
            if found.trim().is_empty() {
                format!("non-canonical layout: remove blank line(s) {}-{}", from, to)
            } else {
                format!("non-canonical layout: remove line(s) {}-{}", from, to)
            }
        } else {
            format!("non-canonical form at line(s) {}-{}", from, to)
        };
        let mut d = Diag::error("E-NONCANONICAL", Span::new(from as u32, 1), msg)
            .in_file(rel)
            .found(found)
            .expected(expected.clone())
            .fix(json!({"kind": "replace_lines", "from": from, "to": to, "text": expected}));
        if total > 4 {
            d = d.note(format!("{} more non-canonical regions; `agentlang fix` rewrites the whole file into canonical form", total - 4));
        }
        out.push(d);
    }
    out
}

// ---------------- complexity & nesting

fn bool_runs(e: &Expr) -> u32 {
    fn walk(e: &Expr, last: Option<BinOp>, n: &mut u32) {
        match &e.kind {
            ExprKind::Binary(op, l, r) if matches!(op, BinOp::And | BinOp::Or) => {
                if last != Some(*op) {
                    *n += 1;
                }
                walk(l, Some(*op), n);
                walk(r, Some(*op), n);
            }
            ExprKind::Paren(x) | ExprKind::Not(x) => walk(x, None, n),
            ExprKind::Cond(c, a, b) => {
                *n += 1;
                walk(c, None, n);
                walk(a, None, n);
                walk(b, None, n);
            }
            _ => {}
        }
    }
    let mut n = 0;
    walk(e, None, &mut n);
    n
}

pub fn complexity(stmts: &[Stmt], nesting: u32) -> u32 {
    let mut c = 0;
    for s in stmts {
        match &s.kind {
            StmtKind::If { arms, else_body } => {
                c += 1 + nesting;
                for (i, (cond, b, _)) in arms.iter().enumerate() {
                    if i > 0 {
                        c += 1;
                    }
                    c += bool_runs(cond);
                    c += complexity(b, nesting + 1);
                }
                if let Some((b, _)) = else_body {
                    c += 1 + complexity(b, nesting + 1);
                }
            }
            StmtKind::Match { arms, else_body, .. } => {
                c += 1 + nesting;
                for a in arms {
                    c += complexity(&a.body, nesting + 1);
                }
                if let Some((b, _)) = else_body {
                    c += complexity(b, nesting + 1);
                }
            }
            StmtKind::For { body, .. } => c += 1 + nesting + complexity(body, nesting + 1),
            StmtKind::While { cond, body, .. } => c += 1 + nesting + bool_runs(cond) + complexity(body, nesting + 1),
            StmtKind::Let { value, .. } | StmtKind::Assign { value, .. } => c += bool_runs(value),
            StmtKind::Return(Some(e)) => c += bool_runs(e),
            _ => {}
        }
    }
    c
}

pub fn max_depth(stmts: &[Stmt], d: u32) -> (u32, u32) {
    // returns (depth, line of deepest block)
    let mut best = (d, 0);
    for s in stmts {
        let kids: Vec<&Vec<Stmt>> = match &s.kind {
            StmtKind::If { arms, else_body } => arms.iter().map(|a| &a.1).chain(else_body.iter().map(|e| &e.0)).collect(),
            StmtKind::Match { arms, else_body, .. } => arms.iter().map(|a| &a.body).chain(else_body.iter().map(|e| &e.0)).collect(),
            StmtKind::For { body, .. } | StmtKind::While { body, .. } => vec![body],
            _ => vec![],
        };
        if !kids.is_empty() && d + 1 > best.0 {
            best = (d + 1, s.span.line);
        }
        for k in kids {
            let r = max_depth(k, d + 1);
            if r.0 > best.0 {
                best = r;
            }
        }
    }
    best
}

pub fn limits(m: &Module, f: &FnDecl, path: &str) -> Vec<Diag> {
    let mut out = vec![];
    let allowed: BTreeSet<&str> = f.allows.iter().map(|a| a.rule.as_str()).collect();
    for a in &f.allows {
        if !LIMIT_RULES.contains(&a.rule.as_str()) {
            out.push(Diag::error("E-ALLOW", a.span, format!("unknown rule `{}`; overridable rules are: {}", a.rule, LIMIT_RULES.join(", "))));
        }
        if a.why.trim().len() < 8 {
            out.push(Diag::error("E-WHY-EMPTY", a.span, "an override needs a real reason in its why text"));
        }
    }
    let mut lim = |rule: &str, cond: bool, span: Span, msg: String, note: &str| {
        if cond && !allowed.contains(rule) {
            out.push(
                Diag::error("E-LIMIT", span, msg)
                    .note(note.to_string())
                    .fix(json!({"kind": "override", "text": format!("allow {} why \"<reason>\"", rule), "note": "only with a real reason; overrides appear in every review"})),
            );
        }
    };
    lim(
        "limit.parameters",
        f.params.len() > LIMIT_PARAMS,
        f.span,
        format!("`{}` has {} parameters (limit {})", f.name, f.params.len(), LIMIT_PARAMS),
        "group related parameters into a record type",
    );
    let body_lines = f.end_line.saturating_sub(f.begin_line);
    lim(
        "limit.function_length",
        body_lines > LIMIT_FN_LINES,
        f.span,
        format!("`{}` body is {} lines (limit {})", f.name, body_lines, LIMIT_FN_LINES),
        "split it into smaller functions with their own examples",
    );
    let (depth, dline) = max_depth(&f.body, 0);
    lim(
        "limit.nesting",
        depth > LIMIT_NESTING,
        Span::new(dline, 1),
        format!("`{}` nests blocks {} deep (limit {})", f.name, depth, LIMIT_NESTING),
        "move the inner loop or branch into a helper function",
    );
    let cc = complexity(&f.body, 0);
    lim(
        "limit.complexity",
        cc > LIMIT_COMPLEXITY,
        f.span,
        format!("`{}` has cognitive complexity {} (limit {})", f.name, cc, LIMIT_COMPLEXITY),
        "extract branches into helper functions; prefer `match` over long if chains",
    );
    out.into_iter().map(|d| d.in_file(&m.file).symbol(path.to_string())).collect()
}

// ---------------- normalized hashing for duplicate detection

fn collect_bindings(stmts: &[Stmt], out: &mut Vec<String>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Let { name, .. } => out.push(name.clone()),
            StmtKind::For { var, body, .. } => {
                out.push(var.clone());
                collect_bindings(body, out);
            }
            StmtKind::If { arms, else_body } => {
                for a in arms {
                    collect_bindings(&a.1, out);
                }
                if let Some((b, _)) = else_body {
                    collect_bindings(b, out);
                }
            }
            StmtKind::Match { arms, else_body, .. } => {
                for a in arms {
                    if let Pattern::Variant { fields, .. } = &a.pattern {
                        for (_, b, _) in fields {
                            out.push(b.clone());
                        }
                    }
                    collect_bindings(&a.body, out);
                }
                if let Some((b, _)) = else_body {
                    collect_bindings(b, out);
                }
            }
            StmtKind::While { body, .. } => collect_bindings(body, out),
            _ => {}
        }
    }
}

pub fn normalized_body(f: &FnDecl) -> String {
    let mut names: Vec<String> = f.params.iter().map(|p| p.name.clone()).collect();
    collect_bindings(&f.body, &mut names);
    let mut map = HashMap::new();
    for (i, n) in names.iter().enumerate() {
        map.entry(n.clone()).or_insert_with(|| format!("v{}", i));
    }
    let mut p = Printer { rename: Some(map), ..Default::default() };
    p.body_text(&f.body)
}

fn tokens(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() || c == '_' || c == '.' {
            cur.push(c);
        } else {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            if !c.is_whitespace() {
                out.push(c.to_string());
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn similarity(a: &str, b: &str) -> f64 {
    let mut ids = HashMap::new();
    let ta = token_ids(a, &mut ids);
    let tb = token_ids(b, &mut ids);
    lcs_ratio(&ta, &tb)
}

/// Tokens as interned ids, cut to the first 500 (what the similarity compares).
fn token_ids(s: &str, ids: &mut HashMap<String, u32>) -> Vec<u32> {
    let mut out: Vec<u32> = tokens(s)
        .into_iter()
        .map(|t| {
            let n = ids.len() as u32;
            *ids.entry(t).or_insert(n)
        })
        .collect();
    out.truncate(500);
    out
}

/// 2 * LCS / (|a| + |b|), with one DP row.
fn lcs_ratio(ta: &[u32], tb: &[u32]) -> f64 {
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let mut row = vec![0u16; tb.len() + 1];
    for &x in ta {
        let mut diag = 0u16;
        for j in 1..=tb.len() {
            let up = row[j];
            row[j] = if x == tb[j - 1] { diag + 1 } else { up.max(row[j - 1]) };
            diag = up;
        }
    }
    2.0 * row[tb.len()] as f64 / (ta.len() + tb.len()) as f64
}

/// Size of the multiset intersection of two sorted token lists: an upper bound on their LCS.
fn bag_overlap(a: &[u32], b: &[u32]) -> usize {
    let (mut i, mut j, mut n) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Equal => {
                n += 1;
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    n
}

struct Body {
    path: String,
    file: String,
    span: Span,
    hash: String,
    /// full token count (before the 500 cut)
    len: usize,
    ids: Vec<u32>,
    sorted: Vec<u32>,
}

pub fn duplicates(modules: &[&Module]) -> Vec<Diag> {
    let mut out = vec![];
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut bodies: Vec<Body> = vec![];
    for m in modules {
        for it in &m.items {
            if let Item::Fn(f) = it {
                if crate::check::body_has_todo(&f.body) {
                    continue;
                }
                let nb = normalized_body(f);
                let len = tokens(&nb).len();
                if len < 24 {
                    continue;
                }
                let tids = token_ids(&nb, &mut ids);
                let mut sorted = tids.clone();
                sorted.sort_unstable();
                bodies.push(Body { path: format!("{}.{}", m.path, f.name), file: m.file.clone(), span: f.span, hash: hex_hash(&nb), len, ids: tids, sorted });
            }
        }
    }
    let mut by_hash: BTreeMap<String, usize> = BTreeMap::new();
    for (i, b) in bodies.iter().enumerate() {
        if let Some(&j) = by_hash.get(&b.hash) {
            out.push(
                Diag::error("E-DUPLICATE-BODY", b.span, format!("the body of `{}` is identical (after renaming locals) to `{}`", b.path, bodies[j].path))
                    .in_file(&b.file)
                    .symbol(format!("{}#", b.path))
                    .fix(json!({"kind": "reuse", "text": format!("call {} instead of repeating its body", bodies[j].path)})),
            );
        } else {
            by_hash.insert(b.hash.clone(), i);
        }
    }
    for i in 0..bodies.len() {
        for j in 0..i {
            let (a, b) = (&bodies[i], &bodies[j]);
            if a.hash == b.hash || a.len < 40 || b.len < 40 {
                continue;
            }
            // the LCS is at most the shared token multiset: skip pairs that cannot reach 85%
            let total = (a.ids.len() + b.ids.len()) as f64;
            if 2.0 * a.ids.len().min(b.ids.len()) as f64 / total < 0.85 || 2.0 * bag_overlap(&a.sorted, &b.sorted) as f64 / total < 0.85 {
                continue;
            }
            let s = lcs_ratio(&a.ids, &b.ids);
            if s >= 0.85 {
                out.push(
                    Diag::warning("W-NEAR-DUPLICATE", a.span, format!("`{}` is {:.0}% similar to `{}`", a.path, s * 100.0, b.path))
                        .in_file(&a.file)
                        .symbol(format!("{}#", a.path))
                        .note("consider one shared function with a parameter for the difference"),
                );
            }
        }
    }
    out
}

// ---------------- unused items, missing tests, glossary, grants

pub fn unused_items(modules: &[&Module], facts: &BTreeMap<String, ItemFacts>) -> Vec<Diag> {
    let mut referenced: BTreeSet<String> = BTreeSet::new();
    for f in facts.values() {
        referenced.extend(f.refs.iter().cloned());
    }
    let mut out = vec![];
    for m in modules {
        for it in &m.items {
            let public = match it {
                Item::Fn(f) => f.public,
                Item::Type(t) => t.public,
                Item::Enum(e) => e.public,
                Item::Const(c) => c.public,
                Item::Test(_) => true,
            };
            if public {
                continue;
            }
            let path = format!("{}.{}", m.path, it.name());
            if !referenced.contains(&path) {
                out.push(
                    Diag::error("E-UNUSED-ITEM", it.span(), format!("private {} `{}` is never used", it.kind(), it.name()))
                        .in_file(&m.file)
                        .symbol(path.to_string())
                        .fix(json!({"kind": "delete_item", "symbol": path})),
                );
            }
        }
    }
    out
}

pub fn untested(modules: &[&Module]) -> Vec<Diag> {
    let mut covered: BTreeSet<String> = BTreeSet::new();
    for m in modules {
        for it in &m.items {
            if let Item::Test(t) = it {
                for c in &t.covers {
                    covered.insert(c.value.clone());
                }
            }
        }
    }
    let mut out = vec![];
    for m in modules {
        for it in &m.items {
            if let Item::Fn(f) = it {
                let path = format!("{}.{}", m.path, f.name);
                if f.public && f.examples.is_empty() && !covered.contains(&path) && f.name != "main" {
                    out.push(
                        Diag::error("E-UNTESTED", f.span, format!("exported function `{}` has no example or test", f.name))
                            .in_file(&m.file)
                            .symbol(path.to_string())
                            .fix(json!({"kind": "add_example", "text": format!("  example {}(...) == <expected literal>", path)})),
                    );
                }
            }
        }
    }
    out
}

fn words(name: &str) -> Vec<String> {
    to_snake(name).split('_').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect()
}

pub fn glossary(modules: &[&Module], man: &Manifest) -> Vec<Diag> {
    let mut banned: HashMap<String, String> = HashMap::new();
    for (pref, (_, bs)) in &man.glossary {
        for b in bs {
            banned.insert(b.clone(), pref.clone());
        }
    }
    if banned.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    for m in modules {
        let mut check = |name: &str, span: Span, sym: &str| {
            for w in words(name) {
                if let Some(p) = banned.get(&w) {
                    let fixed = to_snake(name).split('_').map(|x| if x == w { p.as_str() } else { x }).collect::<Vec<_>>().join("_");
                    out.push(
                        Diag::error("E-GLOSSARY", span, format!("`{}` uses `{}`; the project glossary says `{}`", name, w, p))
                            .in_file(&m.file)
                            .symbol(sym.to_string())
                            .note(format!("{} = {}", p, man.glossary[p].0))
                            .replace_fix(if name.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) { crate::check::to_pascal(&fixed) } else { fixed }),
                    );
                }
            }
        };
        for it in &m.items {
            let sym = format!("{}.{}", m.path, it.name());
            check(it.name(), it.span(), &sym);
            match it {
                Item::Fn(f) => {
                    for p in &f.params {
                        check(&p.name, p.span, &sym);
                    }
                }
                Item::Type(t) => {
                    for fl in &t.fields {
                        check(&fl.name, fl.span, &sym);
                    }
                }
                Item::Enum(e) => {
                    for v in &e.variants {
                        check(&v.name, v.span, &sym);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

pub fn grants(modules: &[&Module], g: &Globals, man: &Manifest) -> Vec<Diag> {
    let mut out = vec![];
    for m in modules {
        for it in &m.items {
            if let Item::Fn(f) = it {
                if f.name == "main" {
                    let path = format!("{}.{}", m.path, f.name);
                    let granted: BTreeSet<String> = man.grants.get("main").cloned().unwrap_or_default().into_iter().collect();
                    if let Some(fi) = g.fns.get(&path) {
                        let missing: Vec<String> = fi.effects.labels.iter().filter(|l| !granted.contains(*l)).cloned().collect();
                        if !missing.is_empty() {
                            out.push(
                                Diag::error("E-GRANT", f.effects_span, format!("main uses effects not granted in agentlang.toml: {}", missing.join(", ")))
                                    .in_file(&m.file)
                                    .symbol(path)
                                    .note("grants are a human decision: ask before adding them to [grants] main = [...]"),
                            );
                        }
                    }
                }
            }
        }
    }
    out
}

/// Every branch arm in a function: (line, description).
pub fn branches(stmts: &[Stmt], out: &mut Vec<(u32, String)>) {
    for s in stmts {
        match &s.kind {
            StmtKind::If { arms, else_body } => {
                for (i, (_, b, sp)) in arms.iter().enumerate() {
                    out.push((sp.line, if i == 0 { "if-then".into() } else { "else-if".into() }));
                    branches(b, out);
                }
                if let Some((b, sp)) = else_body {
                    out.push((sp.line, "else".into()));
                    branches(b, out);
                }
            }
            StmtKind::Match { arms, else_body, .. } => {
                for a in arms {
                    out.push((a.span.line, "case".into()));
                    branches(&a.body, out);
                }
                if let Some((b, sp)) = else_body {
                    out.push((sp.line, "else".into()));
                    branches(b, out);
                }
            }
            StmtKind::For { body, .. } | StmtKind::While { body, .. } => branches(body, out),
            _ => {}
        }
    }
}

pub fn scaffolding(modules: &[&Module], facts: &BTreeMap<String, ItemFacts>, release: bool) -> Vec<Diag> {
    let mut out = vec![];
    for m in modules {
        for it in &m.items {
            if let Item::Fn(f) = it {
                let path = format!("{}.{}", m.path, f.name);
                if let Some(fx) = facts.get(&path) {
                    if fx.has_debug {
                        let d = if release {
                            Diag::error("E-DEBUG", f.span, format!("`{}` contains `debug(...)`, which only compiles in the dev profile", f.name))
                        } else {
                            Diag::warning("W-DEBUG", f.span, format!("`{}` contains `debug(...)`; remove it before merge", f.name))
                        };
                        out.push(d.in_file(&m.file).symbol(path.clone()));
                    }
                    if fx.has_todo && release {
                        out.push(Diag::error("E-TODO", f.span, format!("`{}` still has a `todo` body, which only compiles in the dev profile", f.name)).in_file(&m.file).symbol(path.clone()));
                    }
                }
            }
        }
    }
    out
}

// ---------------- contracts

fn mentions_result(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Result => true,
        ExprKind::List(xs) => xs.iter().any(mentions_result),
        ExprKind::Map(xs) => xs.iter().any(|(k, v)| mentions_result(k) || mentions_result(v)),
        ExprKind::Field(b, _) => mentions_result(b),
        ExprKind::Call { callee, args } => mentions_result(callee) || args.iter().any(|a| mentions_result(&a.value)),
        ExprKind::Binary(_, l, r) | ExprKind::Index(l, r) => mentions_result(l) || mentions_result(r),
        ExprKind::Cond(c, a, b) => mentions_result(c) || mentions_result(a) || mentions_result(b),
        ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Try(x) | ExprKind::Paren(x) | ExprKind::Old(x) => mentions_result(x),
        ExprKind::Closure { body, .. } => mentions_result(body),
        _ => false,
    }
}

/// A public pure function states what it guarantees: an `ensures` about `result`, or a property
/// test that covers it. Examples pin points; a contract pins the rule.
pub fn contracts(modules: &[&Module], g: &crate::check::Globals) -> Vec<Diag> {
    let mut props: BTreeSet<String> = BTreeSet::new();
    for m in modules {
        for it in &m.items {
            if let Item::Test(t) = it {
                if t.is_property {
                    props.extend(t.covers.iter().map(|c| c.value.clone()));
                }
            }
        }
    }
    let mut out = vec![];
    for m in modules {
        for it in &m.items {
            if let Item::Fn(f) = it {
                let path = format!("{}.{}", m.path, f.name);
                if !f.public || f.params.is_empty() || f.allows.iter().any(|a| a.rule == "contract") || crate::check::body_has_todo(&f.body) {
                    continue;
                }
                if g.fns.get(&path).map(|fi| !fi.effects.is_empty()).unwrap_or(true) {
                    continue;
                }
                if f.ensures.iter().any(|e| mentions_result(&e.value)) || props.contains(&path) {
                    continue;
                }
                out.push(
                    Diag::error("E-NO-CONTRACT", f.span, format!("public function `{}` states no guarantee about its result", f.name))
                        .in_file(&m.file)
                        .symbol(path)
                        .note("add `ensures <condition on result>` (e.g. `ensures std.list.len(xs: result) <= std.list.len(xs: items)`), or a `property` test that covers it"),
                );
            }
        }
    }
    out
}
