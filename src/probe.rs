//! Probes: the checker proposes the test cases and the author only judges them.
//!
//! For every public pure function the checker builds inputs no example covers (mutations of the
//! example inputs, literals from the code and their neighbours, edge values of each type), runs
//! them, and prints a short table `input -> actual result`. Rows are chosen to be different from
//! each other: new code paths first, then new kinds of result. A crash is an `E-BOUNDARY` error.
//!
//! The first results seen for a function are kept in `.agentlang/probes.json`. Later checks mark every
//! row whose result changed (`was ...`): the behaviour difference of an edit, without any test.

use crate::ast::*;
use crate::boundary::values;
use crate::check::{self, Globals};
use crate::diag::{hex_hash, Diag, Span};
use crate::interp::{Caps, Exc, Interp};
use crate::printer::Printer;
use crate::value::Value;
use serde_json::{json, Map as JMap, Value as J};
use crate::types::Ty;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

const MAX_CANDIDATES: usize = 220;
const ROWS_PER_FN: usize = 8;
const MAX_DRIFT_ROWS: usize = 6;
/// rows in one reply, over all functions
const MAX_ROWS: usize = 60;

pub struct Row {
    /// the example input this row starts from (functions with two or more parameters)
    pub given: Option<String>,
    /// the input, or only the parameter that differs from `given`
    pub args: String,
    pub result: String,
    pub was: Option<String>,
}

pub struct FnProbe {
    pub name: String,
    pub params: Vec<String>,
    pub rows: Vec<Row>,
}

#[derive(Default)]
pub struct Report {
    pub fns: Vec<FnProbe>,
    pub diags: Vec<Diag>,
    /// functions with probe rows that did not fit in the reply
    pub more: Vec<String>,
    /// new or changed functions for which no probe could be made
    pub unprobed: Vec<String>,
}

impl Report {
    pub fn to_json(&self) -> J {
        J::Array(
            self.fns
                .iter()
                .map(|f| {
                    json!({"fn": f.name, "params": f.params, "rows": f.rows.iter().map(|r| {
                        let mut m = JMap::new();
                        if let Some(g) = &r.given {
                            m.insert("given".into(), json!(g));
                        }
                        m.insert("args".into(), json!(r.args));
                        m.insert("result".into(), json!(r.result));
                        if let Some(w) = &r.was {
                            m.insert("was".into(), json!(w));
                        }
                        J::Object(m)
                    }).collect::<Vec<_>>()})
                })
                .collect(),
        )
    }

    /// The table as text, for `agentlang check` and `agentlang put`.
    pub fn to_text(&self) -> String {
        let unprobed = if self.unprobed.is_empty() { String::new() } else { format!("no probes for {}: nothing shows what it returns. Add `example CALL == ?` lines to see results.\n", self.unprobed.join(", ")) };
        if self.fns.is_empty() {
            return unprobed;
        }
        let more = if self.more.is_empty() { String::new() } else { format!("(not shown, also new or changed: {})\n", self.more.join(", ")) };
        let mut out = String::from("probes: actual results on inputs no example covers. Compare each row with the task; a wrong row is a bug to fix.\n");
        for f in &self.fns {
            out.push_str(&format!("{}({}):\n", f.name, f.params.join(", ")));
            // rows that start from the same example input are listed under it
            let mut givens: Vec<&Option<String>> = vec![];
            for r in &f.rows {
                if !givens.contains(&&r.given) {
                    givens.push(&r.given);
                }
            }
            for g in givens {
                let pad = match g {
                    Some(g) => {
                        out.push_str(&format!("  given {}\n", g));
                        "    "
                    }
                    None => "  ",
                };
                for r in f.rows.iter().filter(|r| &r.given == g) {
                    match &r.was {
                        Some(w) => out.push_str(&format!("{}{} -> {}   (was {})\n", pad, r.args, r.result, w)),
                        None => out.push_str(&format!("{}{} -> {}\n", pad, r.args, r.result)),
                    }
                }
            }
        }
        out.push_str(&more);
        out.push_str(&unprobed);
        out
    }
}

#[derive(Default, Clone)]
struct Lits {
    ints: Vec<i64>,
    floats: Vec<f64>,
    texts: Vec<String>,
    calls: Vec<String>,
}

pub fn walk_expr(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    match &e.kind {
        ExprKind::List(xs) => xs.iter().for_each(|x| walk_expr(x, f)),
        ExprKind::Map(xs) => xs.iter().for_each(|(k, v)| {
            walk_expr(k, f);
            walk_expr(v, f)
        }),
        ExprKind::Field(b, _) => walk_expr(b, f),
        ExprKind::Call { callee, args } => {
            walk_expr(callee, f);
            args.iter().for_each(|a| walk_expr(&a.value, f))
        }
        ExprKind::Binary(_, l, r) | ExprKind::Index(l, r) => {
            walk_expr(l, f);
            walk_expr(r, f)
        }
        ExprKind::Cond(c, a, b) => {
            walk_expr(c, f);
            walk_expr(a, f);
            walk_expr(b, f)
        }
        ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Try(x) | ExprKind::Paren(x) | ExprKind::Old(x) => walk_expr(x, f),
        ExprKind::Closure { body, .. } => walk_expr(body, f),
        _ => {}
    }
}

pub fn walk_stmts(stmts: &[Stmt], f: &mut dyn FnMut(&Expr), pats: &mut dyn FnMut(&Pattern)) {
    for s in stmts {
        match &s.kind {
            StmtKind::Let { value, .. } | StmtKind::Assign { value, .. } | StmtKind::Ignore { value, .. } => walk_expr(value, f),
            StmtKind::If { arms, else_body } => {
                for (c, b, _) in arms {
                    walk_expr(c, f);
                    walk_stmts(b, f, pats);
                }
                if let Some((b, _)) = else_body {
                    walk_stmts(b, f, pats);
                }
            }
            StmtKind::Match { scrutinee, arms, else_body } => {
                walk_expr(scrutinee, f);
                for a in arms {
                    pats(&a.pattern);
                    walk_stmts(&a.body, f, pats);
                }
                if let Some((b, _)) = else_body {
                    walk_stmts(b, f, pats);
                }
            }
            StmtKind::For { iter, body, .. } => {
                match iter {
                    ForIter::Expr(e) => walk_expr(e, f),
                    ForIter::Range { lo, hi, .. } => {
                        walk_expr(lo, f);
                        walk_expr(hi, f);
                    }
                }
                walk_stmts(body, f, pats);
            }
            StmtKind::While { cond, body, .. } => {
                walk_expr(cond, f);
                walk_stmts(body, f, pats);
            }
            StmtKind::Return(Some(e)) | StmtKind::Expr(e) | StmtKind::Debug(e) => walk_expr(e, f),
            _ => {}
        }
    }
}

fn lits_of(g: &Globals, f: &FnDecl) -> Lits {
    let mut l = Lits::default();
    let mut ints = vec![];
    let mut floats = vec![];
    let mut texts = vec![];
    let mut calls = vec![];
    {
        let mut on_expr = |e: &Expr| match &e.kind {
            ExprKind::Int(i) => ints.push(*i),
            ExprKind::Float(x) => floats.push(*x),
            ExprKind::Text(t) => texts.push(t.clone()),
            ExprKind::Path(p) => {
                let full = p.join(".");
                if !full.starts_with("std.") && (g.fns.contains_key(&full) || g.consts.contains_key(&full)) {
                    calls.push(full);
                }
            }
            _ => {}
        };
        let mut pints = vec![];
        let mut ptexts = vec![];
        let mut on_pat = |p: &Pattern| match p {
            Pattern::Int(i, _) => pints.push(*i),
            Pattern::Text(t, _) => ptexts.push(t.clone()),
            _ => {}
        };
        walk_stmts(&f.body, &mut on_expr, &mut on_pat);
        ints.extend(pints);
        texts.extend(ptexts);
    }
    l.ints = ints;
    l.floats = floats;
    l.texts = texts;
    l.calls = calls;
    l
}

fn dedup_keep_order<T: PartialEq + Clone>(xs: &[T]) -> Vec<T> {
    let mut out: Vec<T> = vec![];
    for x in xs {
        if !out.contains(x) {
            out.push(x.clone());
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Digit,
    Alpha,
    Space,
    Other,
}

fn class(c: char) -> Class {
    if c.is_ascii_digit() {
        Class::Digit
    } else if c.is_alphabetic() {
        Class::Alpha
    } else if c.is_whitespace() {
        Class::Space
    } else {
        Class::Other
    }
}

fn chunks(s: &str) -> Vec<(Class, String)> {
    let mut out: Vec<(Class, String)> = vec![];
    for c in s.chars() {
        let k = class(c);
        match out.last_mut() {
            // punctuation is one chunk per character: "1,,2" has two separators
            Some((lk, t)) if *lk == k && k != Class::Other => t.push(c),
            _ => out.push((k, c.to_string())),
        }
    }
    out
}

/// Variations of a text taken from an example, each with the kind of change it makes: the
/// malformed and reordered inputs that hidden cases tend to try. The most telling kinds are first.
fn text_mutations(s: &str) -> Vec<(String, String)> {
    let mut out: Vec<(&str, String)> = vec![("empty", String::new())];
    let cs = chunks(s);
    let n = cs.len();
    let join = |xs: &[(Class, String)]| xs.iter().map(|x| x.1.as_str()).collect::<String>();
    if n > 1 {
        // repeat the last unit, reorder, a space inside, drop a piece
        let tail = join(&cs[n - 2..]);
        out.push(("repeat", format!("{}{}", s, tail)));
        for k in [n / 2, 2] {
            if k > 0 && k < n {
                out.push(("reorder", format!("{}{}", join(&cs[k..]), join(&cs[..k]))));
            }
        }
        let k = (n / 2).max(1);
        out.push(("space", format!("{} {}", join(&cs[..k]), join(&cs[k..]))));
        let mut v = cs.clone();
        v.remove(0);
        out.push(("drop-first", join(&v)));
        let mut v = cs.clone();
        v.pop();
        out.push(("drop-last", join(&v)));
        if n > 2 {
            let mut v = cs.clone();
            v.remove(1);
            out.push(("drop-inner", join(&v)));
        }
    }
    if !s.is_empty() {
        out.push(("padded", format!(" {} ", s)));
        out.push(("sign", format!("-{}", s)));
        if s.to_uppercase() != s {
            out.push(("upper", s.to_uppercase()));
        }
        if s.to_lowercase() != s {
            out.push(("lower", s.to_lowercase()));
        }
    }
    if let Some(i) = cs.iter().rposition(|c| c.0 == Class::Alpha) {
        let mut v = cs.clone();
        v[i].1 = "q".to_string();
        out.push(("other-word", join(&v)));
    }
    if let Some(i) = cs.iter().position(|c| c.0 == Class::Digit) {
        for (kind, rep) in [("zero", "0".to_string()), ("decimal", format!("{}.5", cs[i].1)), ("leading-zero", format!("0{}", cs[i].1)), ("big", "99999".to_string())] {
            let mut v = cs.clone();
            v[i].1 = rep;
            out.push((kind, join(&v)));
        }
    }
    if let Some(i) = cs.iter().position(|c| c.0 == Class::Other) {
        let sep = cs[i].1.clone();
        let mut v = cs.clone();
        v.insert(i, (Class::Other, sep.clone()));
        out.push(("double-sep", join(&v)));
        out.push(("trailing-sep", format!("{}{}", s, sep)));
        out.push(("leading-sep", format!("{}{}", sep, s)));
        let mut v = cs.clone();
        v.remove(i);
        out.push(("no-sep", join(&v)));
    }
    if let Some(i) = cs.iter().position(|c| c.0 == Class::Space) {
        let mut v = cs.clone();
        v[i].1 = format!("{} ", v[i].1);
        out.push(("double-space", join(&v)));
    }
    if !s.is_empty() {
        out.push(("special", format!("{}<&\"'>", s)));
        out.push(("blank", "   ".to_string()));
        out.push(("twice", format!("{}{}", s, s)));
    }
    let mut seen: Vec<String> = vec![s.to_string()];
    let mut res = vec![];
    for (k, t) in out {
        if !seen.contains(&t) {
            seen.push(t.clone());
            res.push((k.to_string(), t));
        }
    }
    res
}

fn int_mutations(n: i64, lits: &Lits) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = vec![("zero".into(), 0), ("plus1".into(), n.saturating_add(1)), ("minus1".into(), n.saturating_sub(1)), ("negative".into(), if n > 0 { n.saturating_neg() } else { -1 })];
    // an example that sits on a number the code compares with: its two neighbours come first
    if lits.ints.iter().any(|c| (c - n).abs() <= 1 && c.abs() > 1) {
        out.swap(0, 2);
    }
    for c in lits.ints.iter().take(8) {
        if c.abs() < 1_000_000 && c.abs() > 1 {
            out.push((format!("at {}", c), *c));
            out.push((format!("below {}", c), c - 1));
            out.push((format!("above {}", c), c + 1));
        }
    }
    out.push(("one".into(), 1));
    out.push(("times10".into(), n.saturating_mul(10)));
    let mut seen = vec![n];
    out.retain(|(_, x)| {
        if seen.contains(x) {
            false
        } else {
            seen.push(*x);
            true
        }
    });
    out
}

fn float_mutations(x: f64, lits: &Lits) -> Vec<(String, f64)> {
    let mut out: Vec<(String, f64)> = vec![("zero".into(), 0.0), ("negative".into(), if x > 0.0 { -x } else { -1.0 }), ("plus-half".into(), x + 0.5), ("half".into(), x / 2.0)];
    for c in lits.floats.iter().take(6) {
        out.push((format!("at {}", c), *c));
        out.push((format!("below {}", c), c - 0.01));
        out.push((format!("above {}", c), c + 0.01));
    }
    for c in lits.ints.iter().take(4) {
        if c.abs() < 1_000_000 && c.abs() > 1 {
            out.push((format!("at {}", c), *c as f64));
        }
    }
    let mut seen = vec![x];
    out.retain(|(_, y)| {
        if !y.is_finite() || seen.contains(y) {
            false
        } else {
            seen.push(*y);
            true
        }
    });
    out
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s.to_string()
    }
}

/// Two long results that differ in one place: only that place, with a little of what surrounds it.
fn changed_part(now: &str, was: &str) -> (String, String) {
    let a: Vec<char> = now.chars().collect();
    let b: Vec<char> = was.chars().collect();
    if a.len().max(b.len()) <= 70 {
        return (now.to_string(), was.to_string());
    }
    let mut p = 0;
    while p < a.len() && p < b.len() && a[p] == b[p] {
        p += 1;
    }
    let mut q = 0;
    while q < a.len() - p && q < b.len() - p && a[a.len() - 1 - q] == b[b.len() - 1 - q] {
        q += 1;
    }
    let ctx = 18;
    let window = |x: &[char]| -> String {
        let from = p.saturating_sub(ctx);
        let to = (x.len() - q + ctx).min(x.len());
        let mid: String = x[from..to].iter().collect();
        format!("{}{}{}", if from > 0 { "…" } else { "" }, cut(&mid, 160), if to < x.len() { "…" } else { "" })
    };
    (window(&a), window(&b))
}

thread_local! {
    /// project enums whose variants all have no fields: path -> variant names
    static ENUMS: std::cell::RefCell<BTreeMap<String, Vec<String>>> = std::cell::RefCell::new(BTreeMap::new());
}

/// Variations of one value with the kind of each change, the most telling first. `depth` bounds
/// the recursion into collections and records.
fn mutations(v: &Value, lits: &Lits, depth: u32) -> Vec<(String, Value)> {
    if depth > 3 {
        return vec![];
    }
    let cap = if depth == 0 { 40 } else { 6 };
    let mut out: Vec<(String, Value)> = match v {
        Value::Int(n) => int_mutations(*n, lits).into_iter().map(|(k, x)| (k, Value::Int(x))).collect(),
        Value::Float(x) => float_mutations(*x, lits).into_iter().map(|(k, y)| (k, Value::Float(y))).collect(),
        Value::Bool(b) => vec![("flip".into(), Value::Bool(!b))],
        // an enum value without fields: every other variant of it
        Value::Variant(x) if x.2.is_empty() => ENUMS.with(|e| {
            e.borrow().get(x.0).map(|vs| vs.iter().filter(|n| **n != x.1).map(|n| (format!("variant {}", n), Value::variant(&x.0, n, vec![]))).collect()).unwrap_or_default()
        }),
        Value::Text(s) => {
            let mut ts = text_mutations(s);
            let mut seen: Vec<String> = ts.iter().map(|t| t.1.clone()).collect();
            seen.push(s.to_string());
            for t in lits.texts.iter().take(8) {
                if t.is_empty() || t.len() > 40 {
                    continue;
                }
                for (k, x) in [("code-text", t.clone()), ("code-text-lower", t.to_lowercase()), ("code-text-upper", t.to_uppercase()), ("code-text-padded", format!(" {} ", t))] {
                    if !seen.contains(&x) {
                        seen.push(x.clone());
                        ts.push((format!("{} {}", k, t), x));
                    }
                }
            }
            ts.into_iter().map(|(k, t)| (k, Value::text(&t))).collect()
        }
        Value::List(xs) => {
            let mut o: Vec<(String, Vec<Value>)> = vec![("empty".into(), vec![])];
            if let Some(x0) = xs.first() {
                if xs.len() > 1 {
                    o.push(("single".into(), vec![x0.clone()]));
                    let mut r = xs.as_ref().clone();
                    r.reverse();
                    o.push(("reversed".into(), r));
                }
                let mut tie = xs.as_ref().clone();
                tie.push(x0.clone());
                o.push(("repeat-first".into(), tie));
                if xs.len() > 1 {
                    let mut d = xs.as_ref().clone();
                    d.pop();
                    o.push(("drop-last".into(), d));
                }
                for (i, limit) in [(0usize, 8usize), (xs.len() - 1, 3)] {
                    if i == 0 || xs.len() > 1 {
                        for (k, m) in mutations(&xs[i], lits, depth + 1).into_iter().take(limit) {
                            let mut c = xs.as_ref().clone();
                            c[i] = m;
                            o.push((format!("item {}", k), c));
                        }
                    }
                }
            }
            o.into_iter().map(|(k, x)| (k, Value::List(Rc::new(x)))).collect()
        }
        Value::Set(xs) => {
            let mut o = vec![("empty".to_string(), Value::Set(Rc::new(BTreeSet::new())))];
            if xs.len() > 1 {
                let mut c = xs.as_ref().clone();
                let first = c.iter().next().cloned();
                if let Some(f) = first {
                    c.remove(&f);
                }
                o.push(("drop-first".into(), Value::Set(Rc::new(c))));
            }
            o
        }
        Value::Map(m) => {
            let mut o = vec![("empty".to_string(), Value::Map(Rc::new(BTreeMap::new())))];
            if let Some((k0, v0)) = m.iter().next() {
                if m.len() > 1 {
                    let mut c = m.as_ref().clone();
                    c.remove(k0);
                    o.push(("drop-first".into(), Value::Map(Rc::new(c))));
                    let mut one = BTreeMap::new();
                    one.insert(k0.clone(), v0.clone());
                    o.push(("single".into(), Value::Map(Rc::new(one))));
                }
                for (k, mv) in mutations(v0, lits, depth + 1).into_iter().take(3) {
                    let mut c = m.as_ref().clone();
                    c.insert(k0.clone(), mv);
                    o.push((format!("value {}", k), Value::Map(Rc::new(c))));
                }
                for (k, mk) in mutations(k0, lits, depth + 1).into_iter().take(2) {
                    let mut c = m.as_ref().clone();
                    c.remove(k0);
                    c.insert(mk, v0.clone());
                    o.push((format!("key {}", k), Value::Map(Rc::new(c))));
                }
            }
            o
        }
        Value::Rec(r) => {
            // round-robin over the fields so every field gets its first change before any second
            let per: Vec<Vec<(String, Value)>> = r.1.iter().map(|(_, fv)| mutations(fv, lits, depth + 1).into_iter().take(4).collect()).collect();
            let mut o = vec![];
            for k in 0..4 {
                for (i, ms) in per.iter().enumerate() {
                    if let Some((kind, m)) = ms.get(k) {
                        let mut fields = r.1.clone();
                        fields[i].1 = m.clone();
                        o.push((format!("{} {}", r.1[i].0, kind), Value::Rec(Rc::new((r.0.clone(), fields)))));
                    }
                }
            }
            o
        }
        Value::Variant(x) => {
            let mut o = vec![];
            for (i, (fname, fv)) in x.2.iter().enumerate() {
                for (k, m) in mutations(fv, lits, depth + 1).into_iter().take(3) {
                    let mut fields: Vec<(crate::value::Name, Value)> = x.2.clone();
                    fields[i].1 = m;
                    o.push((format!("{} {}", fname, k), Value::variant(&x.0, &x.1, fields)));
                }
            }
            o
        }
        Value::Untrusted(x) => mutations(x, lits, depth).into_iter().map(|(k, m)| (k, Value::Untrusted(Rc::new(m)))).collect(),
        _ => vec![],
    };
    out.truncate(cap);
    out
}

enum Outcome {
    Value(Value),
    Skip,
    Stop(String),
    Crash(String, Span, String),
}

fn run_one(it: &mut Interp, path: &str, args: &[(String, Value)], span: Span) -> (Outcome, BTreeSet<(String, u32)>) {
    it.reset_env();
    it.fuel = 200_000;
    it.coverage.clear();
    let res = it.call_function(path, args.to_vec(), span);
    let cov: BTreeSet<(String, u32)> = it.coverage.iter().cloned().collect();
    let out = match res {
        Ok((v, _)) => Outcome::Value(v),
        Err(Exc::Prop(v)) => Outcome::Value(v),
        Err(Exc::Fail(e)) => {
            let own_pre = e.msg.starts_with("precondition failed") && (e.func.is_empty() || e.func == path) && e.trace.len() <= 1;
            if own_pre || e.msg.starts_with("step budget") || e.msg.starts_with("time budget") {
                Outcome::Skip
            } else if e.msg.starts_with("fail:") {
                Outcome::Stop(e.msg.clone())
            } else {
                Outcome::Crash(e.msg.clone(), e.span, e.func.clone())
            }
        }
    };
    (out, cov)
}

/// The kind of a result, used to prefer rows that differ from each other.
fn result_class(v: &Value) -> String {
    match v {
        Value::Variant(x) => x.1.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::List(xs) => if xs.is_empty() { "[]".into() } else { "list".into() },
        Value::Text(t) => if t.is_empty() { "\"\"".into() } else { "text".into() },
        Value::Int(i) => if *i == 0 { "0".into() } else if *i < 0 { "neg".into() } else { "int".into() },
        Value::Float(f) => if *f == 0.0 { "0.0".into() } else if *f < 0.0 { "negf".into() } else { "float".into() },
        Value::Map(m) => if m.is_empty() { "{}".into() } else { "map".into() },
        _ => "other".into(),
    }
}

fn show_args(args: &[(String, Value)]) -> String {
    if args.len() == 1 {
        args[0].1.brief_cut(140)
    } else {
        args.iter().map(|(n, v)| format!("{}: {}", n, v.brief_cut(110))).collect::<Vec<_>>().join(", ")
    }
}

/// Where two values differ, as a path into the second one (`[0].price_cents`) and the part found
/// there. An empty path means they differ as a whole.
fn diff_path<'v>(a: &Value, b: &'v Value) -> (String, &'v Value) {
    match (a, b) {
        (Value::Rec(x), Value::Rec(y)) if x.0 == y.0 && x.1.len() == y.1.len() => {
            let d: Vec<usize> = (0..x.1.len()).filter(|i| x.1[*i].1 != y.1[*i].1).collect();
            if d.len() == 1 {
                let (p, v) = diff_path(&x.1[d[0]].1, &y.1[d[0]].1);
                return (format!(".{}{}", y.1[d[0]].0, p), v);
            }
        }
        (Value::List(x), Value::List(y)) if x.len() == y.len() => {
            let d: Vec<usize> = (0..x.len()).filter(|i| x[*i] != y[*i]).collect();
            if d.len() == 1 {
                let (p, v) = diff_path(&x[d[0]], &y[d[0]]);
                return (format!("[{}]{}", d[0], p), v);
            }
        }
        (Value::Map(x), Value::Map(y)) if x.len() == y.len() && x.keys().eq(y.keys()) => {
            let d: Vec<&Value> = x.keys().filter(|k| x.get(*k) != y.get(*k)).collect();
            if d.len() == 1 {
                let (p, v) = diff_path(&x[d[0]], &y[d[0]]);
                return (format!("[{}]{}", d[0].brief(), p), v);
            }
        }
        (Value::Untrusted(x), Value::Untrusted(y)) => return diff_path(x, y),
        _ => {}
    }
    (String::new(), b)
}

fn state_path(root: &Path) -> std::path::PathBuf {
    root.join(".agentlang/probes.json")
}

/// Forget the stored results: the next check records the behaviour it sees as the baseline.
pub fn reset(root: &Path) {
    let _ = std::fs::remove_file(state_path(root));
    let _ = std::fs::remove_file(root.join(".agentlang/touched"));
}

struct Cand {
    args: Vec<(String, Value)>,
    /// every argument: the key of the stored result
    shown: String,
    /// the example input it varies, and the one changed parameter
    given: Option<String>,
    short: String,
    /// which parameter changed and how: rows are chosen to differ in this
    kind: String,
    /// the seed it varies
    si: usize,
}

/// Run the probes of every public pure function. `write_state` records first-seen results.
pub fn run(g: &Globals, modules: &[&Module], root: &Path, write_state: bool) -> Report {
    let mut report = Report::default();
    ENUMS.with(|e| {
        *e.borrow_mut() = g.enums.iter().filter(|(_, en)| !en.is_std && en.variants.iter().all(|(_, fs)| fs.is_empty())).map(|(p, en)| (p.clone(), en.variants.iter().map(|(n, _)| n.clone()).collect())).collect();
    });
    let mut state: JMap<String, J> = std::fs::read_to_string(state_path(root)).ok().and_then(|t| serde_json::from_str::<J>(&t).ok()).and_then(|j| j.as_object().cloned()).unwrap_or_default();
    let invariant_types: BTreeSet<String> = modules
        .iter()
        .flat_map(|m| m.items.iter().filter_map(move |it| if let Item::Type(t) = it { if t.invariants.is_empty() { None } else { Some(format!("{}.{}", m.path, t.name)) } } else { None }))
        .collect();
    // literals per function, with the literals of everything it calls
    let mut lits: BTreeMap<String, Lits> = BTreeMap::new();
    let mut const_lits = Lits::default();
    for m in modules {
        for it in &m.items {
            match it {
                Item::Fn(f) => {
                    lits.insert(format!("{}.{}", m.path, f.name), lits_of(g, f));
                }
                Item::Const(c) => walk_expr(&c.value, &mut |e| match &e.kind {
                    ExprKind::Int(i) => const_lits.ints.push(*i),
                    ExprKind::Float(x) => const_lits.floats.push(*x),
                    ExprKind::Text(t) => const_lits.texts.push(t.clone()),
                    _ => {}
                }),
                _ => {}
            }
        }
    }
    let closure_lits = |path: &str| -> Lits {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut todo = vec![path.to_string()];
        let mut all = Lits::default();
        while let Some(p) = todo.pop() {
            if !seen.insert(p.clone()) {
                continue;
            }
            if let Some(l) = lits.get(&p) {
                all.ints.extend(l.ints.iter().cloned());
                all.floats.extend(l.floats.iter().cloned());
                all.texts.extend(l.texts.iter().cloned());
                todo.extend(l.calls.iter().cloned());
            }
        }
        all.ints.extend(const_lits.ints.iter().cloned());
        all.floats.extend(const_lits.floats.iter().cloned());
        all.ints = dedup_keep_order(&all.ints);
        all.floats = dedup_keep_order(&all.floats);
        all.texts = dedup_keep_order(&all.texts);
        all
    };
    // the project's constants in declaration order, with their types
    let const_order: Vec<(String, Ty)> = modules
        .iter()
        .flat_map(|m| m.items.iter().filter_map(move |it| if let Item::Const(c) = it { Some(format!("{}.{}", m.path, c.name)) } else { None }))
        .filter_map(|p| g.consts.get(&p).map(|c| (p.clone(), c.ty.clone())))
        .collect();
    // example inputs per function: every call found in an example or a test
    let mut it = Interp::new(g, modules, Caps { test_mode: true, granted: None }, root.to_path_buf());
    let mut call_sites: Vec<(String, Vec<Arg>)> = vec![];
    for m in modules {
        for item in &m.items {
            let mut collect = |e: &Expr| {
                walk_expr(e, &mut |x| {
                    if let ExprKind::Call { callee, args } = &x.kind {
                        if let ExprKind::Path(p) = &callee.kind {
                            call_sites.push((p.join("."), args.clone()));
                        }
                    }
                })
            };
            match item {
                Item::Fn(f) => f.examples.iter().for_each(|ex| collect(&ex.value)),
                Item::Test(t) if t.foralls.is_empty() => {
                    for l in &t.lines {
                        if let TestLine::Expect { expr, .. } = l {
                            collect(expr);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    for m in modules {
        for item in &m.items {
            let f = match item {
                Item::Fn(f) => f,
                _ => continue,
            };
            let path = format!("{}.{}", m.path, f.name);
            if !f.tparams.is_empty() || check::body_has_todo(&f.body) || f.allows.iter().any(|a| a.rule == "boundary") {
                continue;
            }
            let fi = match g.fns.get(&path) {
                Some(fi) => fi,
                None => continue,
            };
            if !fi.effects.is_empty() || fi.params.is_empty() || fi.params.iter().any(|p| p.2) {
                continue;
            }
            let names: Vec<String> = fi.params.iter().map(|p| p.0.clone()).collect();
            let fl = closure_lits(&path);
            // seeds: argument tuples of the examples
            let mut seeds: Vec<Vec<(String, Value)>> = vec![];
            let mut seed_src: Vec<String> = vec![];
            for (callee, args) in &call_sites {
                if *callee != path || args.len() != names.len() {
                    continue;
                }
                it.reset_env();
                it.fuel = 100_000;
                let mut tuple: Vec<(String, Value)> = vec![];
                for n in &names {
                    let arg = args.iter().find(|a| a.name == *n).or_else(|| if args.iter().all(|a| a.name.is_empty()) { args.get(tuple.len()) } else { None });
                    match arg.map(|a| it.eval(&a.value)) {
                        Some(Ok(v)) => tuple.push((n.clone(), v)),
                        _ => break,
                    }
                }
                if tuple.len() == names.len() && !seeds.contains(&tuple) {
                    // the example's own words for its input (`order: fx.o1`) when they are shorter
                    let src = args.iter().map(|a| if a.name.is_empty() || names.len() == 1 { crate::abbreviate::short_expr(&a.value, g) } else { format!("{}: {}", a.name, crate::abbreviate::short_expr(&a.value, g)) }).collect::<Vec<_>>().join(", ");
                    let plain = show_args(&tuple);
                    seed_src.push(if src.len() < plain.len() && args.iter().all(|a| !a.name.is_empty() || names.len() == 1) { src } else { plain });
                    seeds.push(tuple);
                }
            }
            let type_vals: Vec<Option<Vec<Value>>> = fi.params.iter().map(|p| values(g, &p.1, 0, &invariant_types)).collect();
            // no example: start from the project's constants of each parameter's type (a list of
            // T from every constant of type T), else from the plainest value of the type
            let mut synthetic = false;
            if seeds.is_empty() {
                let mut tuple: Vec<(String, Value)> = vec![];
                let mut src: Vec<String> = vec![];
                for ((n, vs), p) in names.iter().zip(type_vals.iter()).zip(fi.params.iter()) {
                    let short = |path: &str| path.rsplitn(3, '.').collect::<Vec<_>>().into_iter().take(2).rev().collect::<Vec<_>>().join(".");
                    let mut eval_const = |path: &str| -> Option<Value> {
                        it.reset_env();
                        it.fuel = 100_000;
                        it.eval(&Expr::synth(ExprKind::Path(path.split('.').map(|x| x.to_string()).collect()), f.span)).ok()
                    };
                    let exact = const_order.iter().find(|(_, t)| *t == p.1).map(|(c, _)| c.clone());
                    if let Some(v) = exact.as_ref().and_then(|c| eval_const(c)) {
                        src.push(format!("{}: {}", n, short(exact.as_ref().unwrap())));
                        tuple.push((n.clone(), v));
                        continue;
                    }
                    if let Ty::List(inner) = &p.1 {
                        let parts: Vec<(String, Value)> = const_order.iter().filter(|(_, t)| t == inner.as_ref()).take(4).filter_map(|(c, _)| eval_const(c).map(|v| (short(c), v))).collect();
                        if !parts.is_empty() {
                            src.push(format!("{}: [{}]", n, parts.iter().map(|x| x.0.clone()).collect::<Vec<_>>().join(", ")));
                            tuple.push((n.clone(), Value::List(Rc::new(parts.into_iter().map(|x| x.1).collect()))));
                            continue;
                        }
                    }
                    match vs.as_ref().and_then(|v| v.first().cloned()) {
                        Some(v) => {
                            src.push(format!("{}: {}", n, v.brief_cut(60)));
                            tuple.push((n.clone(), v));
                        }
                        None => break,
                    }
                }
                if tuple.len() != names.len() {
                    continue;
                }
                seed_src.push(if names.len() == 1 { src[0].splitn(2, ": ").nth(1).unwrap_or("").to_string() } else { src.join(", ") });
                seeds.push(tuple);
                synthetic = true;
            }
            let tested: HashSet<String> = seeds.iter().map(|s| show_args(s)).collect();
            // candidates: one parameter changed at a time, round-robin over seeds and parameters
            let mut per_slot: Vec<Vec<(usize, usize, String, Vec<(String, Value)>)>> = vec![];
            for (si, seed) in seeds.iter().enumerate().take(6) {
                for (pi, (_, v)) in seed.iter().enumerate() {
                    let mut muts = mutations(v, &fl, 0);
                    if si == 0 {
                        if let Some(tv) = &type_vals[pi] {
                            muts.extend(tv.iter().take(8).enumerate().map(|(k, x)| (format!("edge{}", k), x.clone())));
                        }
                    }
                    per_slot.push(
                        muts.into_iter()
                            .map(|(kind, mv)| {
                                let mut c = seed.clone();
                                c[pi].1 = mv;
                                (si, pi, format!("{} {}", pi, kind), c)
                            })
                            .collect(),
                    );
                }
            }
            let mut cands: Vec<Cand> = vec![];
            let mut seen: HashSet<String> = tested.clone();
            if synthetic {
                // nobody tested the starting input either: it is the first row
                cands.push(Cand { args: seeds[0].clone(), shown: show_args(&seeds[0]), given: None, short: seed_src[0].clone(), kind: "seed".into(), si: 0 });
            }
            let longest = per_slot.iter().map(|s| s.len()).max().unwrap_or(0);
            'fill: for k in 0..longest {
                for slot in &per_slot {
                    if let Some((si, pi, kind, c)) = slot.get(k) {
                        let shown = show_args(c);
                        if seen.insert(shown.clone()) {
                            // show only what differs from the example input
                            let (path, part) = diff_path(&seeds[*si][*pi].1, &c[*pi].1);
                            let (given, short) = if names.len() > 1 || !path.is_empty() {
                                (Some(seed_src.get(*si).cloned().unwrap_or_else(|| show_args(&seeds[*si]))), format!("{}{}: {}", c[*pi].0, path, part.brief_cut(140)))
                            } else {
                                (None, shown.clone())
                            };
                            cands.push(Cand { args: c.clone(), shown, given, short, kind: kind.clone(), si: *si });
                            if cands.len() >= MAX_CANDIDATES {
                                break 'fill;
                            }
                        }
                    }
                }
            }
            // coverage and result kinds the examples already show
            let mut covered: BTreeSet<(String, u32)> = BTreeSet::new();
            let mut classes: HashSet<String> = HashSet::new();
            let mut seed_results: Vec<Option<String>> = vec![];
            for s in seeds.iter() {
                let (o, cov) = run_one(&mut it, &path, s, f.span);
                let val = if let Outcome::Value(v) = &o { Some(v.brief_cut(2000)) } else { None };
                seed_results.push(val);
                if synthetic {
                    continue;
                }
                covered.extend(cov);
                if let Outcome::Value(v) = o {
                    classes.insert(result_class(&v));
                }
            }
            // run
            struct Res {
                kind: String,
                given: Option<String>,
                short: String,
                shown: String,
                result: String,
                class: String,
                cov: BTreeSet<(String, u32)>,
                si: usize,
                /// a whole number one step away gives another result: (which input, that number)
                edge: Option<(String, i64)>,
            }
            let mut results: Vec<Res> = vec![];
            let mut crash: Option<(String, String, Span, String)> = None;
            let mut stop: Option<(String, String)> = None;
            for c in &cands {
                let (o, cov) = run_one(&mut it, &path, &c.args, f.span);
                match o {
                    Outcome::Value(v) => results.push(Res { kind: c.kind.clone(), given: c.given.clone(), short: c.short.clone(), shown: c.shown.clone(), result: v.brief_cut(2000), class: result_class(&v), cov, si: c.si, edge: None }),
                    Outcome::Skip => {}
                    Outcome::Stop(msg) => {
                        if stop.is_none() {
                            stop = Some((c.shown.clone(), msg));
                        }
                    }
                    Outcome::Crash(msg, sp, func) => {
                        if crash.is_none() {
                            crash = Some((c.shown.clone(), msg, sp, func));
                        }
                    }
                }
            }
            // thresholds: where a whole number one step away gives another result
            {
                let key = |r: &Res| -> Option<(String, i64)> {
                    let (slot, val) = match r.short.rsplit_once(": ") {
                        Some((a, b)) => (a.to_string(), b),
                        None => (String::new(), r.short.as_str()),
                    };
                    val.parse::<i64>().ok().map(|v| (format!("{}|{}|{}", r.si, r.given.clone().unwrap_or_default(), slot), v))
                };
                let keyed: Vec<Option<(String, i64)>> = results.iter().map(|r| key(r)).collect();
                // per input: every whole number tried, with its result (the example's own too)
                let mut table: HashMap<String, Vec<(i64, String)>> = HashMap::new();
                for (i, r) in results.iter().enumerate() {
                    if let Some((slot, v)) = &keyed[i] {
                        let t = table.entry(slot.clone()).or_default();
                        t.push((*v, r.result.clone()));
                        let seed_at = if r.kind.ends_with("minus1") { Some(v + 1) } else if r.kind.ends_with("plus1") { Some(v - 1) } else { None };
                        if let (Some(n), Some(Some(sr))) = (seed_at, seed_results.get(r.si)) {
                            if !t.iter().any(|(x, _)| *x == n) {
                                t.push((n, sr.clone()));
                            }
                        }
                    }
                }
                for i in 0..results.len() {
                    let (slot, v) = match &keyed[i] {
                        Some(k) => k.clone(),
                        None => continue,
                    };
                    let t = &table[&slot];
                    // a threshold has a flat side: one of the two results is shared by another
                    // number. Where every number gives its own result there is nothing to point at.
                    let flat = |res: &str| t.iter().filter(|(_, r)| r == res).count() >= 2;
                    let mine = &results[i].result;
                    if let Some((n, other)) = t.iter().find(|(x, r)| (x - v).abs() == 1 && r != mine && (flat(mine) || flat(r))) {
                        results[i].edge = Some((slot.clone(), *n));
                        let _ = other;
                    }
                }
            }
            if let Some((shown, msg, sp, func)) = &crash {
                let mut d = Diag::error("E-BOUNDARY", f.span, format!("{}({}) crashes: {}", f.name, shown, msg)).in_file(&m.file).symbol(path.clone());
                if !func.is_empty() && *func != path {
                    d = d.note(format!("failure inside {} at line {}", func, sp.line));
                } else {
                    d = d.note(format!("at line {}", sp.line));
                }
                report.diags.push(d);
            } else if let Some((shown, msg)) = &stop {
                report.diags.push(
                    Diag::warning("W-BOUNDARY-FAIL", f.span, format!("{}({}) stops with `{}`", f.name, shown, msg))
                        .in_file(&m.file)
                        .symbol(path.clone())
                        .note("intended? a caller cannot recover from `fail`; return an Option/Result, or add a `requires` line for inputs that cannot happen"),
                );
            }
            // compare with the first results seen for this function
            let body_hash = hex_hash(&Printer::default().body_text(&f.body));
            let known = state.get(&path).cloned();
            let known_rows: JMap<String, J> = known.as_ref().and_then(|k| k["rows"].as_object().cloned()).unwrap_or_default();
            let unchanged = known.as_ref().map(|k| k["hash"].as_str() == Some(&body_hash)).unwrap_or(false);
            let mut rows: Vec<Row> = vec![];
            let mut picked: HashSet<String> = HashSet::new();
            // one row per kind of change: inputs that changed the same way are counted, not listed
            let mut drift_at: HashMap<(String, String), (usize, usize)> = HashMap::new();
            for r in &results {
                if let Some(old) = known_rows.get(&r.shown).and_then(|x| x.as_str()) {
                    if old != r.result {
                        picked.insert(r.shown.clone());
                        // the same change is the same changed part, whatever surrounds it
                        let (now, was) = changed_part(&r.result, old);
                        if let Some(e) = drift_at.get_mut(&(was.clone(), now.clone())) {
                            e.1 += 1;
                        } else if rows.len() < MAX_DRIFT_ROWS {
                            drift_at.insert((was.clone(), now.clone()), (rows.len(), 0));
                            rows.push(Row { given: r.given.clone(), args: r.short.clone(), result: now, was: Some(was) });
                        }
                    }
                }
            }
            for (at, more) in drift_at.values() {
                if *more > 0 {
                    if let Some(w) = rows[*at].was.as_mut() {
                        w.push_str(&format!("; same change on {} more inputs", more));
                    }
                }
            }
            // a parameter with a handful of possible values (an enum without fields, a Bool):
            // every value no example uses is shown, so a new variant is never left out
            let small_domain = names.len() == 1
                && match &fi.params[0].1 {
                    Ty::Bool => true,
                    Ty::Named(p, _) => g.enums.get(p).map(|en| !en.is_std && en.variants.len() <= 12 && en.variants.iter().all(|(_, fs)| fs.is_empty())).unwrap_or(false),
                    _ => false,
                };
            if small_domain && !unchanged {
                for r in &results {
                    if picked.insert(r.shown.clone()) {
                        rows.push(Row { given: None, args: r.shown.clone(), result: cut(&r.result, 160), was: None });
                    }
                }
            }
            if !unchanged && !small_domain {
                // Greedy: each pick is the row that adds the most. A new code path or a new kind
                // of result counts double, a kind of input change not shown yet counts once.
                let cap = if names.len() == 1 { ROWS_PER_FN + 2 } else { ROWS_PER_FN };
                let mut kinds: HashSet<String> = HashSet::new();
                let mut edges_shown: HashMap<String, usize> = HashMap::new();
                let mut shown_results: HashSet<String> = rows.iter().map(|r| r.result.clone()).collect();
                while rows.len() < cap {
                    let mut best: Option<(usize, u32)> = None;
                    for (i, r) in results.iter().enumerate() {
                        if picked.contains(&r.shown) {
                            continue;
                        }
                        let mut score = 0;
                        if r.cov.iter().any(|c| !covered.contains(c)) {
                            score += 4;
                        }
                        if !classes.contains(&r.class) {
                            score += 4;
                        }
                        // a new kind of input only tells something when the result is new too
                        if !shown_results.contains(&r.result) {
                            score += 1;
                            if !kinds.contains(&r.kind) {
                                score += 2;
                            }
                        }
                        // both sides of a threshold are worth a row each
                        if let Some((slot, _)) = &r.edge {
                            if edges_shown.get(slot).copied().unwrap_or(0) < 2 {
                                score += 3;
                            }
                        }
                        if score >= 2 && best.map(|b| score > b.1).unwrap_or(true) {
                            best = Some((i, score));
                        }
                    }
                    let i = match best {
                        Some((i, _)) => i,
                        None => break,
                    };
                    let r = &results[i];
                    covered.extend(r.cov.iter().cloned());
                    classes.insert(r.class.clone());
                    kinds.insert(r.kind.clone());
                    shown_results.insert(r.result.clone());
                    picked.insert(r.shown.clone());
                    let mut text = cut(&r.result, 160);
                    if let Some((slot, n)) = &r.edge {
                        *edges_shown.entry(slot.clone()).or_default() += 1;
                        text = format!("{}   (differs at {})", text, n);
                    }
                    rows.push(Row { given: r.given.clone(), args: r.short.clone(), result: text, was: None });
                }
            }
            if rows.is_empty() && !unchanged && f.examples.is_empty() {
                report.unprobed.push(f.name.clone());
            }
            if !rows.is_empty() {
                let shown_rows: usize = report.fns.iter().map(|f| f.rows.len()).sum();
                if shown_rows + rows.len() <= MAX_ROWS {
                    report.fns.push(FnProbe { name: f.name.clone(), params: names.clone(), rows });
                } else {
                    report.more.push(f.name.clone());
                }
            }
            // first-seen results stay; inputs not seen before are added
            let mut all_rows = known_rows;
            for r in &results {
                if !all_rows.contains_key(&r.shown) {
                    all_rows.insert(r.shown.clone(), json!(r.result));
                }
            }
            let hash = known.as_ref().and_then(|k| k["hash"].as_str().map(|s| s.to_string())).unwrap_or(body_hash);
            state.insert(path.clone(), json!({"hash": hash, "rows": all_rows}));
        }
    }
    if write_state {
        let _ = std::fs::create_dir_all(root.join(".agentlang"));
        let _ = std::fs::write(state_path(root), serde_json::to_string(&J::Object(state)).unwrap_or_default());
    }
    report
}
