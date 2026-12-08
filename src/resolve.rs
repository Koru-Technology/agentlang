//! Name resolution for loose input (runs after parsing, before the checker).
//!
//! Short names are qualified in place so that the checker, the interpreter and `agentlang fix` all see
//! fully qualified paths:
//! - items of the current module: `helper(x)`, `Interval(...)`, `Shape.circle` → `app.m.helper` …
//! - prelude names: `some`/`Some`, `none`/`None`, `ok`/`Ok`, `err`/`Err`, `Option`, `Result`
//! - std modules without the `std.` prefix: `list.len(xs)`, `text.ParseError`
//! - other project modules by their last segment: `geo.area` → `app.geo.area`
//! - bare variant names of the module's own enums: `circle(radius: r)`
//! - familiar type names: `int`, `str`, `float`, `bool`, `list`, `dict`, `Optional`
//!
//! It also turns a first assignment to an unbound name (`total = 0`) into a declaration, and names
//! positional pattern fields (`case some(x):` → `some(value: x)`).

use crate::ast::*;
use crate::stdlib;
use std::collections::{HashMap, HashSet};

const PRIMITIVES: &[&str] = &["Int", "Float", "Bool", "Text", "Bytes", "Unit", "List", "Map", "Set", "Untrusted"];

pub struct Names {
    values: HashSet<String>,
    /// constants (project and std): a path may continue past one with fields or a method
    consts: HashSet<String>,
    types: HashSet<String>,
    /// variant path -> field names
    variants: HashMap<String, Vec<String>>,
    project_modules: Vec<String>,
    /// module path -> its enums' variant names (for bare variant names)
    module_variants: HashMap<String, Vec<(String, String)>>,
}

impl Names {
    pub fn build(project: &[&Module], std_mods: &[Module]) -> Names {
        let mut n = Names { values: HashSet::new(), consts: HashSet::new(), types: HashSet::new(), variants: HashMap::new(), project_modules: vec![], module_variants: HashMap::new() };
        for sf in stdlib::STD_FNS {
            n.values.insert(sf.path.to_string());
        }
        for (p, _, _) in stdlib::STD_CONSTS {
            n.values.insert(p.to_string());
            n.consts.insert(p.to_string());
        }
        for p in stdlib::STD_OPAQUE {
            n.types.insert(p.to_string());
        }
        let all: Vec<&Module> = project.iter().copied().chain(std_mods.iter()).collect();
        for m in all {
            for it in &m.items {
                let path = format!("{}.{}", m.path, it.name());
                match it {
                    Item::Fn(_) => {
                        n.values.insert(path);
                    }
                    Item::Const(_) => {
                        n.values.insert(path.clone());
                        n.consts.insert(path);
                    }
                    Item::Type(_) => {
                        n.values.insert(path.clone());
                        n.types.insert(path);
                    }
                    Item::Enum(e) => {
                        n.types.insert(path.clone());
                        for v in &e.variants {
                            let vp = format!("{}.{}", path, v.name);
                            n.values.insert(vp.clone());
                            n.variants.insert(vp, v.fields.iter().map(|f| f.name.clone()).collect());
                            n.module_variants.entry(m.path.clone()).or_default().push((v.name.clone(), path.clone()));
                        }
                    }
                    Item::Test(_) => {}
                }
            }
        }
        n.project_modules = project.iter().map(|m| m.path.clone()).collect();
        n
    }

    fn prelude(first: &str) -> Option<&'static str> {
        Some(match first {
            "some" | "Some" => "std.option.Option.some",
            "none" | "None" => "std.option.Option.none",
            "ok" | "Ok" => "std.result.Result.ok",
            "err" | "Err" => "std.result.Result.err",
            "Option" => "std.option.Option",
            "Result" => "std.result.Result",
            _ => return None,
        })
    }

    /// Qualify a value path (a function, constant, record constructor or variant), if it can be.
    /// A constant may be followed by field reads and a method: `limits.max_len`, `words.contains(w)`.
    pub fn value(&self, segs: &[String], module: &str) -> Option<Vec<String>> {
        if let Some(q) = self.value_exact(segs, module) {
            return Some(q);
        }
        if self.values.contains(&segs.join(".")) {
            return None;
        }
        for k in (1..segs.len()).rev() {
            let head = &segs[..k];
            let q = match self.value_exact(head, module) {
                Some(q) => q,
                None => head.to_vec(),
            };
            if self.consts.contains(&q.join(".")) {
                let mut out = q;
                out.extend(segs[k..].iter().cloned());
                return if out == segs { None } else { Some(out) };
            }
        }
        None
    }

    fn value_exact(&self, segs: &[String], module: &str) -> Option<Vec<String>> {
        let full = segs.join(".");
        let known = |p: &str| self.values.contains(p);
        let split = |p: String| p.split('.').map(|x| x.to_string()).collect::<Vec<_>>();
        if known(&full) {
            return None; // already qualified
        }
        let mut cands: Vec<String> = vec![format!("{}.{}", module, full)];
        if let Some(p) = Self::prelude(&segs[0]) {
            let rest = &segs[1..];
            cands.push(if rest.is_empty() { p.to_string() } else { format!("{}.{}", p, rest.join(".")) });
        }
        cands.push(format!("std.{}", full));
        for pm in &self.project_modules {
            if pm.ends_with(&format!(".{}", segs[0])) && segs.len() > 1 {
                cands.push(format!("{}.{}", pm, segs[1..].join(".")));
            }
        }
        for c in cands {
            if known(&c) {
                return Some(split(c));
            }
        }
        if segs.len() == 1 {
            if let Some(vs) = self.module_variants.get(module) {
                let hits: Vec<&(String, String)> = vs.iter().filter(|(v, _)| *v == segs[0]).collect();
                if hits.len() == 1 {
                    return Some(split(format!("{}.{}", hits[0].1, segs[0])));
                }
            }
        }
        // Any name in the project works bare when exactly one module has it: there are no imports.
        let elsewhere: Vec<String> = self.project_modules.iter().filter(|pm| pm.as_str() != module).map(|pm| format!("{}.{}", pm, full)).filter(|c| known(c)).collect();
        if elsewhere.len() == 1 {
            return Some(split(elsewhere[0].clone()));
        }
        if segs.len() == 1 && elsewhere.is_empty() {
            let hits: Vec<String> = self
                .project_modules
                .iter()
                .filter_map(|pm| self.module_variants.get(pm))
                .flat_map(|vs| vs.iter())
                .filter(|(v, _)| *v == segs[0])
                .map(|(v, e)| format!("{}.{}", e, v))
                .collect();
            if hits.len() == 1 {
                return Some(split(hits[0].clone()));
            }
        }
        None
    }

    pub fn type_path(&self, path: &str, module: &str) -> Option<String> {
        let alias = match path {
            "int" => Some("Int"),
            "float" => Some("Float"),
            "bool" | "Boolean" | "boolean" => Some("Bool"),
            "str" | "string" | "String" => Some("Text"),
            "list" => Some("List"),
            "dict" | "Dict" | "HashMap" => Some("Map"),
            "set" | "HashSet" => Some("Set"),
            "Optional" => Some("std.option.Option"),
            "None" => Some("Unit"),
            _ => None,
        };
        if let Some(a) = alias {
            return Some(a.to_string());
        }
        if PRIMITIVES.contains(&path) || self.types.contains(path) {
            return None;
        }
        let first = path.split('.').next().unwrap_or("");
        let mut cands = vec![format!("{}.{}", module, path)];
        if let Some(p) = Self::prelude(first) {
            if !p.ends_with(".some") && !p.ends_with(".none") && !p.ends_with(".ok") && !p.ends_with(".err") {
                cands.push(p.to_string());
            }
        }
        cands.push(format!("std.{}", path));
        for pm in &self.project_modules {
            if let Some(rest) = path.strip_prefix(&format!("{}.", pm.rsplit('.').next().unwrap_or(""))) {
                cands.push(format!("{}.{}", pm, rest));
            }
        }
        if let Some(c) = cands.into_iter().find(|c| self.types.contains(c)) {
            return Some(c);
        }
        // a type of another module, by its bare name, when exactly one module has it
        let elsewhere: Vec<String> = self.project_modules.iter().map(|pm| format!("{}.{}", pm, path)).filter(|c| self.types.contains(c)).collect();
        if elsewhere.len() == 1 {
            return Some(elsewhere[0].clone());
        }
        None
    }
}

struct Resolver<'n> {
    names: &'n Names,
    module: String,
    scopes: Vec<HashSet<String>>,
    tparams: Vec<String>,
}

impl<'n> Resolver<'n> {
    fn bound(&self, n: &str) -> bool {
        self.scopes.iter().any(|s| s.contains(n))
    }
    fn declare(&mut self, n: &str) {
        if let Some(s) = self.scopes.last_mut() {
            s.insert(n.to_string());
        }
    }

    fn ty(&self, t: &mut TypeExpr) {
        match t {
            TypeExpr::Named { path, args, .. } => {
                if !self.tparams.contains(path) {
                    if let Some(q) = self.names.type_path(path, &self.module) {
                        *path = q;
                    }
                }
                for a in args {
                    self.ty(a);
                }
            }
            TypeExpr::Fn { params, ret, .. } => {
                for (_, p) in params {
                    self.ty(p);
                }
                self.ty(ret);
            }
        }
    }

    fn expr(&mut self, e: &mut Expr) {
        match &mut e.kind {
            ExprKind::Path(segs) => {
                if !self.bound(&segs[0]) {
                    // try the longest qualifying prefix, keeping trailing field accesses
                    if let Some(q) = self.names.value(segs, &self.module) {
                        *segs = q;
                    }
                }
            }
            ExprKind::List(xs) => xs.iter_mut().for_each(|x| self.expr(x)),
            ExprKind::Map(xs) => {
                for (k, v) in xs {
                    self.expr(k);
                    self.expr(v);
                }
            }
            ExprKind::Field(b, _) => self.expr(b),
            ExprKind::Call { callee, args } => {
                self.expr(callee);
                for a in args {
                    self.expr(&mut a.value);
                }
            }
            ExprKind::Binary(_, l, r) | ExprKind::Index(l, r) => {
                self.expr(l);
                self.expr(r);
            }
            ExprKind::Cond(c, a, b) => {
                self.expr(c);
                self.expr(a);
                self.expr(b);
            }
            ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Try(x) | ExprKind::Paren(x) | ExprKind::Old(x) => self.expr(x),
            ExprKind::Closure { params, ret, body, .. } => {
                for p in params.iter_mut() {
                    if let Some(t) = &mut p.ty {
                        self.ty(t);
                    }
                }
                if let Some(t) = ret {
                    self.ty(t);
                }
                self.scopes.push(params.iter().map(|p| p.name.clone()).collect());
                self.expr(body);
                self.scopes.pop();
            }
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Text(_) | ExprKind::Bool(_) | ExprKind::Result => {}
        }
    }

    fn pattern(&mut self, p: &mut Pattern) {
        if let Pattern::Variant { path, fields, .. } = p {
            let segs: Vec<String> = path.split('.').map(|x| x.to_string()).collect();
            if let Some(q) = self.names.value(&segs, &self.module) {
                *path = q.join(".");
            }
            if let Some(names) = self.names.variants.get(path.as_str()) {
                let mut free = names.iter().filter(|n| !fields.iter().any(|(f, _, _)| f == *n)).cloned().collect::<Vec<_>>().into_iter();
                for (f, _, _) in fields.iter_mut() {
                    if f.is_empty() {
                        if let Some(n) = free.next() {
                            *f = n;
                        }
                    }
                }
            }
            for (_, b, _) in fields.iter() {
                if b != "_" {
                    self.declare(b);
                }
            }
        }
    }

    fn block(&mut self, stmts: &mut [Stmt]) {
        self.scopes.push(HashSet::new());
        for i in 0..stmts.len() {
            let (head, rest) = stmts.split_at_mut(i + 1);
            let s = &mut head[i];
            if let StmtKind::Assign { name, value } = &s.kind {
                if !self.bound(name) && !name.contains('.') {
                    let mutable = assigned_in(name, rest);
                    let value = value.clone();
                    let name = name.clone();
                    s.kind = StmtKind::Let { name, ty: None, value, mutable, implicit: true };
                }
            }
            // `name: T = value` (annotated, Python-style): mutable only if reassigned later
            if let StmtKind::Let { name, mutable, implicit: true, .. } = &mut s.kind {
                *mutable = assigned_in(name, rest);
            }
            self.stmt(s);
            for n in exported_of(s) {
                self.declare(&n);
            }
        }
        self.scopes.pop();
    }

    fn stmt(&mut self, s: &mut Stmt) {
        match &mut s.kind {
            StmtKind::Let { name, ty, value, .. } => {
                if let Some(t) = ty {
                    self.ty(t);
                }
                self.expr(value);
                let n = name.clone();
                self.declare(&n);
            }
            StmtKind::Assign { value, .. } => self.expr(value),
            StmtKind::If { arms, else_body } => {
                for (c, b, _) in arms.iter_mut() {
                    self.expr(c);
                    self.block(b);
                }
                if let Some((b, _)) = else_body {
                    self.block(b);
                }
            }
            StmtKind::Match { scrutinee, arms, else_body } => {
                self.expr(scrutinee);
                for a in arms.iter_mut() {
                    self.scopes.push(HashSet::new());
                    self.pattern(&mut a.pattern);
                    self.block(&mut a.body);
                    self.scopes.pop();
                }
                if let Some((b, _)) = else_body {
                    self.block(b);
                }
            }
            StmtKind::For { var, ty, iter, body } => {
                if let Some(t) = ty {
                    self.ty(t);
                }
                match iter {
                    ForIter::Expr(e) => self.expr(e),
                    ForIter::Range { lo, hi, .. } => {
                        self.expr(lo);
                        self.expr(hi);
                    }
                }
                let mut sc = HashSet::new();
                sc.insert(var.clone());
                self.scopes.push(sc);
                self.block(body);
                self.scopes.pop();
            }
            StmtKind::While { cond, bound, body } => {
                self.expr(cond);
                self.expr(bound);
                self.block(body);
            }
            StmtKind::Return(Some(e)) | StmtKind::Expr(e) | StmtKind::Debug(e) => self.expr(e),
            StmtKind::Ignore { value, .. } => self.expr(value),
            StmtKind::Return(None) | StmtKind::Fail(_) | StmtKind::Todo | StmtKind::Pass | StmtKind::Break | StmtKind::Continue => {}
        }
    }
}

/// Is `name` assigned (or modified through a call) anywhere in these statements?
fn assigned_in(name: &str, stmts: &[Stmt]) -> bool {
    const MUTATING: &[&str] = &["push", "append", "pop", "insert", "insert_at", "remove", "remove_at", "set", "add", "discard", "put", "delete", "__setitem", "set_at", "sort_in_place", "clear", "extend"];
    fn expr_mutates(name: &str, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Call { callee, args } => {
                let via_method = matches!(&callee.kind, ExprKind::Path(p) if p.len() == 2 && p[0] == name && MUTATING.contains(&p[1].as_str()));
                let via_mut_arg = args.iter().any(|a| a.is_mut && matches!(&a.value.kind, ExprKind::Path(p) if p.len() == 1 && p[0] == name));
                via_method || via_mut_arg || expr_mutates(name, callee) || args.iter().any(|a| expr_mutates(name, &a.value))
            }
            ExprKind::Binary(_, l, r) | ExprKind::Index(l, r) => expr_mutates(name, l) || expr_mutates(name, r),
            ExprKind::Cond(c, a, b) => expr_mutates(name, c) || expr_mutates(name, a) || expr_mutates(name, b),
            ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Try(x) | ExprKind::Paren(x) | ExprKind::Field(x, _) => expr_mutates(name, x),
            _ => false,
        }
    }
    stmts.iter().any(|s| match &s.kind {
        StmtKind::Assign { name: n, value } => n == name || expr_mutates(name, value),
        StmtKind::Let { value, .. } => expr_mutates(name, value),
        StmtKind::If { arms, else_body } => arms.iter().any(|(c, b, _)| expr_mutates(name, c) || assigned_in(name, b)) || else_body.as_ref().map(|(b, _)| assigned_in(name, b)).unwrap_or(false),
        StmtKind::Match { scrutinee, arms, else_body } => expr_mutates(name, scrutinee) || arms.iter().any(|a| assigned_in(name, &a.body)) || else_body.as_ref().map(|(b, _)| assigned_in(name, b)).unwrap_or(false),
        StmtKind::For { body, .. } | StmtKind::While { body, .. } => assigned_in(name, body),
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) | StmtKind::Debug(e) => expr_mutates(name, e),
        StmtKind::Ignore { value, .. } => expr_mutates(name, value),
        _ => false,
    })
}

pub fn resolve_module(m: &mut Module, names: &Names) {
    let module = m.path.clone();
    for it in m.items.iter_mut() {
        let mut r = Resolver { names, module: module.clone(), scopes: vec![], tparams: vec![] };
        match it {
            Item::Fn(f) => {
                r.tparams = f.tparams.clone();
                for p in f.params.iter_mut() {
                    r.ty(&mut p.ty);
                }
                r.ty(&mut f.ret);
                // examples see only globals
                for ex in f.examples.iter_mut() {
                    r.expr(&mut ex.value);
                }
                r.scopes.push(f.params.iter().map(|p| p.name.clone()).collect());
                for l in f.requires.iter_mut().chain(f.ensures.iter_mut()) {
                    r.expr(&mut l.value);
                }
                r.block(&mut f.body);
            }
            Item::Type(t) => {
                r.tparams = t.tparams.clone();
                for f in t.fields.iter_mut() {
                    r.ty(&mut f.ty);
                }
                r.scopes.push(t.fields.iter().map(|f| f.name.clone()).collect());
                for inv in t.invariants.iter_mut() {
                    r.expr(&mut inv.value);
                }
            }
            Item::Enum(e) => {
                r.tparams = e.tparams.clone();
                for v in e.variants.iter_mut() {
                    for f in v.fields.iter_mut() {
                        r.ty(&mut f.ty);
                    }
                }
            }
            Item::Const(c) => {
                r.ty(&mut c.ty);
                r.expr(&mut c.value);
            }
            Item::Test(t) => {
                for c in t.covers.iter_mut() {
                    let segs: Vec<String> = c.value.split('.').map(|x| x.to_string()).collect();
                    if let Some(q) = names.value(&segs, &module) {
                        c.value = q.join(".");
                    }
                }
                r.scopes.push(HashSet::new());
                for (n, ty, _) in t.foralls.iter_mut() {
                    r.ty(ty);
                    r.declare(n);
                }
                for l in t.lines.iter_mut() {
                    match l {
                        TestLine::Let { name, ty, value, .. } => {
                            if let Some(t) = ty {
                                r.ty(t);
                            }
                            r.expr(value);
                            let n = name.clone();
                            r.declare(&n);
                        }
                        TestLine::Expect { expr, .. } => r.expr(expr),
                    }
                }
            }
        }
    }
    // a test without `covers` covers the module's functions it calls
    let own: HashSet<String> = m.items.iter().filter_map(|i| if let Item::Fn(f) = i { Some(format!("{}.{}", module, f.name)) } else { None }).collect();
    for it in m.items.iter_mut() {
        if let Item::Test(t) = it {
            if !t.covers.is_empty() {
                continue;
            }
            let mut found: Vec<String> = vec![];
            for l in &t.lines {
                let e = match l {
                    TestLine::Let { value, .. } => value,
                    TestLine::Expect { expr, .. } => expr,
                };
                called(e, &own, &mut found);
            }
            for f in found {
                t.covers.push(Line { value: f, span: t.span });
            }
        }
    }
}

pub fn called(e: &Expr, own: &HashSet<String>, out: &mut Vec<String>) {
    match &e.kind {
        ExprKind::Call { callee, args } => {
            if let ExprKind::Path(p) = &callee.kind {
                let q = p.join(".");
                if own.contains(&q) && !out.contains(&q) {
                    out.push(q);
                }
            }
            called(callee, own, out);
            for a in args {
                called(&a.value, own, out);
            }
        }
        ExprKind::List(xs) => xs.iter().for_each(|x| called(x, own, out)),
        ExprKind::Map(xs) => xs.iter().for_each(|(k, v)| {
            called(k, own, out);
            called(v, own, out)
        }),
        ExprKind::Field(b, _) => called(b, own, out),
        ExprKind::Binary(_, l, r) | ExprKind::Index(l, r) => {
            called(l, own, out);
            called(r, own, out)
        }
        ExprKind::Cond(c, a, b) => {
            called(c, own, out);
            called(a, own, out);
            called(b, own, out)
        }
        ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Try(x) | ExprKind::Paren(x) | ExprKind::Old(x) => called(x, own, out),
        ExprKind::Closure { body, .. } => called(body, own, out),
        _ => {}
    }
}
