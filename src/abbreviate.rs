//! The stored form is concise: the elaborated program printed with everything the checker can
//! re-derive left out. Own-module names are short, prelude constructors are `some(x)` / `ok(x)`,
//! std calls are methods (`xs.len()`), local / loop / closure types and inferred `covers` lines are
//! omitted. Each abbreviation is applied only where name resolution maps it back to the same thing,
//! so `elaborate(parse(print(abbreviate(m))))` is the same program as `m`.
//!
//! Kept: signatures, effects lines, contracts, examples, and argument names for calls with two or
//! more parameters (they guard against swapped arguments).

use crate::ast::*;
use crate::check::{method_target, Globals};
use std::collections::{BTreeSet, HashSet};

struct Ab<'g> {
    g: &'g Globals,
    module: String,
    /// names that a short form must not collide with: locals of the item and module items
    taken: HashSet<String>,
    /// own enum variants whose bare name is unambiguous
    bare_variants: HashSet<String>,
    /// every project module path
    modules: Vec<String>,
}

fn project_modules(g: &Globals) -> Vec<String> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    for k in g.fns.keys().chain(g.records.keys()).chain(g.enums.keys()).chain(g.consts.keys()) {
        if !k.starts_with("std.") {
            if let Some((m, _)) = k.rsplit_once('.') {
                out.insert(m.to_string());
            }
        }
    }
    out.into_iter().collect()
}

const PRELUDE: &[(&str, &str)] = &[
    ("std.option.Option.some", "some"),
    ("std.option.Option.none", "none"),
    ("std.result.Result.ok", "ok"),
    ("std.result.Result.err", "err"),
];

fn collect_locals(stmts: &[Stmt], out: &mut HashSet<String>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Let { name, value, .. } => {
                out.insert(name.clone());
                expr_locals(value, out);
            }
            StmtKind::For { var, body, .. } => {
                out.insert(var.clone());
                collect_locals(body, out);
            }
            StmtKind::If { arms, else_body } => {
                for (_, b, _) in arms {
                    collect_locals(b, out);
                }
                if let Some((b, _)) = else_body {
                    collect_locals(b, out);
                }
            }
            StmtKind::Match { arms, else_body, .. } => {
                for a in arms {
                    if let Pattern::Variant { fields, .. } = &a.pattern {
                        for (_, b, _) in fields {
                            out.insert(b.clone());
                        }
                    }
                    collect_locals(&a.body, out);
                }
                if let Some((b, _)) = else_body {
                    collect_locals(b, out);
                }
            }
            StmtKind::While { body, .. } => collect_locals(body, out),
            StmtKind::Expr(e) | StmtKind::Return(Some(e)) => expr_locals(e, out),
            _ => {}
        }
    }
}

fn expr_locals(e: &Expr, out: &mut HashSet<String>) {
    if let ExprKind::Closure { params, body, .. } = &e.kind {
        for p in params {
            out.insert(p.name.clone());
        }
        expr_locals(body, out);
    }
    if let ExprKind::Call { callee, args } = &e.kind {
        expr_locals(callee, out);
        for a in args {
            expr_locals(&a.value, out);
        }
    }
}

impl<'g> Ab<'g> {
    fn short_path(&self, path: &str) -> Option<String> {
        if let Some((_, s)) = PRELUDE.iter().find(|(p, _)| *p == path) {
            if !self.taken.contains(*s) {
                return Some(s.to_string());
            }
            return None;
        }
        let rest = match path.strip_prefix(&format!("{}.", self.module)) {
            Some(r) => r,
            None => return self.other_module(path),
        };
        let first = rest.split('.').next().unwrap();
        if self.taken.contains(first) {
            return None;
        }
        // Enum.Variant -> Variant when unambiguous
        if let Some((_, v)) = rest.split_once('.') {
            if self.bare_variants.contains(v) && !self.taken.contains(v) {
                return Some(v.to_string());
            }
        }
        Some(rest.to_string())
    }

    /// `shop.money.percent_of` is stored as `money.percent_of`: the module's last segment says
    /// where the name lives, when no other module ends the same way.
    fn other_module(&self, path: &str) -> Option<String> {
        let pm = self.modules.iter().filter(|m| path.starts_with(&format!("{}.", m))).max_by_key(|m| m.len())?;
        let last = pm.rsplit('.').next().unwrap_or(pm);
        if pm == last || self.taken.contains(last) || self.modules.iter().filter(|m| m.rsplit('.').next() == Some(last)).count() != 1 {
            return None;
        }
        Some(format!("{}.{}", last, &path[pm.len() + 1..]))
    }

    fn ty(&self, t: &mut TypeExpr) {
        match t {
            TypeExpr::Named { path, args, .. } => {
                if path == "std.option.Option" {
                    *path = "Option".into();
                } else if path == "std.result.Result" {
                    *path = "Result".into();
                } else if let Some(rest) = path.strip_prefix(&format!("{}.", self.module)) {
                    if !rest.contains('.') {
                        *path = rest.to_string();
                    }
                } else if let Some(short) = self.other_module(path) {
                    *path = short;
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

    fn needs_type(v: &Expr) -> bool {
        match &v.kind {
            ExprKind::List(xs) => xs.is_empty(),
            ExprKind::Map(xs) => xs.is_empty(),
            ExprKind::Closure { .. } => true,
            ExprKind::Call { args, callee } => {
                args.is_empty()
                    || matches!(&callee.kind, ExprKind::Path(p) if {
                        let s = p.join(".");
                        PRELUDE.iter().any(|(q, _)| *q == s)
                    })
            }
            ExprKind::Path(p) => p.join(".") == "std.option.Option.none",
            _ => false,
        }
    }

    fn block(&self, stmts: &mut [Stmt]) {
        for s in stmts.iter_mut() {
            match &mut s.kind {
                StmtKind::Let { ty, value, implicit, .. } => {
                    *implicit = true;
                    if Self::needs_type(value) {
                        if let Some(t) = ty {
                            self.ty(t);
                        }
                    } else {
                        *ty = None;
                    }
                    self.expr(value, false);
                }
                StmtKind::Assign { value, .. } => self.expr(value, false),
                StmtKind::If { arms, else_body } => {
                    for (c, b, _) in arms.iter_mut() {
                        self.expr(c, false);
                        self.block(b);
                    }
                    if let Some((b, _)) = else_body {
                        self.block(b);
                    }
                }
                StmtKind::Match { scrutinee, arms, else_body } => {
                    self.expr(scrutinee, false);
                    for a in arms.iter_mut() {
                        self.pattern(&mut a.pattern);
                        self.block(&mut a.body);
                    }
                    if let Some((b, _)) = else_body {
                        self.block(b);
                    }
                }
                StmtKind::For { ty, iter, body, .. } => {
                    *ty = None;
                    match iter {
                        ForIter::Expr(e) => self.expr(e, false),
                        ForIter::Range { lo, hi, .. } => {
                            self.expr(lo, false);
                            self.expr(hi, false);
                        }
                    }
                    self.block(body);
                }
                StmtKind::While { cond, bound, body } => {
                    self.expr(cond, false);
                    self.expr(bound, false);
                    self.block(body);
                }
                StmtKind::Return(Some(e)) | StmtKind::Expr(e) | StmtKind::Debug(e) => self.expr(e, false),
                StmtKind::Ignore { value, .. } => self.expr(value, false),
                _ => {}
            }
        }
    }

    fn pattern(&self, p: &mut Pattern) {
        if let Pattern::Variant { path, fields, .. } = p {
            if let Some(s) = self.short_path(path) {
                *path = s;
            }
            if fields.len() == 1 || fields.iter().all(|(f, b, _)| f == b) {
                for (f, _, _) in fields.iter_mut() {
                    f.clear();
                }
            }
        }
    }

    /// `as_arg`: the expression is a call argument, where closure annotations are inferred.
    fn expr(&self, e: &mut Expr, as_arg: bool) {
        // children first
        match &mut e.kind {
            ExprKind::List(xs) => xs.iter_mut().for_each(|x| self.expr(x, false)),
            ExprKind::Map(xs) => {
                for (k, v) in xs.iter_mut() {
                    self.expr(k, false);
                    self.expr(v, false);
                }
            }
            ExprKind::Field(b, _) => self.expr(b, false),
            ExprKind::Call { args, .. } => {
                for a in args.iter_mut() {
                    self.expr(&mut a.value, true);
                }
            }
            ExprKind::Binary(_, l, r) | ExprKind::Index(l, r) => {
                self.expr(l, false);
                self.expr(r, false);
            }
            ExprKind::Cond(c, a, b) => {
                self.expr(c, false);
                self.expr(a, false);
                self.expr(b, false);
            }
            ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Try(x) | ExprKind::Paren(x) | ExprKind::Old(x) => self.expr(x, false),
            ExprKind::Closure { params, ret, effects, body } => {
                self.expr(body, false);
                if as_arg {
                    for p in params.iter_mut() {
                        p.ty = None;
                    }
                    *ret = None;
                    *effects = None;
                } else {
                    for p in params.iter_mut() {
                        if let Some(t) = &mut p.ty {
                            self.ty(t);
                        }
                    }
                    if let Some(t) = ret {
                        self.ty(t);
                    }
                }
            }
            _ => {}
        }
        // then this node
        let span = e.span;
        // `?` re-derives the error conversion
        if let ExprKind::Try(x) = &mut e.kind {
            let mut inner: Option<Expr> = None;
            if let ExprKind::Call { callee, args } = &mut x.kind {
                match &mut callee.kind {
                    ExprKind::Path(p) if p.join(".") == "std.result.err_text" && args.len() == 1 => inner = Some(args.remove(0).value),
                    ExprKind::Field(b, m) if m == "err_text" && args.is_empty() => inner = Some((**b).clone()),
                    _ => {}
                }
            }
            if let Some(i) = inner {
                **x = i;
            }
        }
        match &mut e.kind {
            ExprKind::Path(p) => {
                if let Some(s) = self.short_path(&p.join(".")) {
                    *p = s.split('.').map(|x| x.to_string()).collect();
                }
            }
            ExprKind::Call { callee, args } => {
                let path = match &callee.kind {
                    ExprKind::Path(p) => p.join("."),
                    _ => return,
                };
                // std function -> method on its first argument
                if path.starts_with("std.") && !args.is_empty() {
                    if let Some(fi) = self.g.fns.get(&path) {
                        let fname = path.rsplit('.').next().unwrap();
                        if !fi.params.is_empty() && args[0].name == fi.params[0].0 && method_target(self.g, &fi.params[0].1, fname, args.len() - 1).as_deref() == Some(path.as_str()) {
                            let recv = args.remove(0).value;
                            **callee = Expr::synth(ExprKind::Field(Box::new(recv), fname.to_string()), span);
                            if args.len() == 1 {
                                args[0].name.clear();
                                args[0].is_mut = false;
                            }
                            return;
                        }
                    }
                }
                let is_prelude = PRELUDE.iter().any(|(p, _)| *p == path);
                if let Some(s) = self.short_path(&path) {
                    **callee = Expr::synth(ExprKind::Path(s.split('.').map(|x| x.to_string()).collect()), callee.span);
                    // one argument (or a prelude constructor): positional
                    if args.len() == 1 && (is_prelude || !args[0].is_mut) {
                        args[0].name.clear();
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn abbreviate_module(m: &Module, g: &Globals) -> Module {
    let mut m = m.clone();
    let module = m.path.clone();
    let mut item_names: HashSet<String> = HashSet::new();
    let mut variant_count: std::collections::HashMap<String, usize> = Default::default();
    for it in &m.items {
        match it {
            Item::Fn(f) => {
                item_names.insert(f.name.clone());
            }
            Item::Type(t) => {
                item_names.insert(t.name.clone());
            }
            Item::Enum(e) => {
                item_names.insert(e.name.clone());
                for v in &e.variants {
                    *variant_count.entry(v.name.clone()).or_default() += 1;
                }
            }
            Item::Const(c) => {
                item_names.insert(c.name.clone());
            }
            Item::Test(_) => {}
        }
    }
    let bare_variants: HashSet<String> = variant_count.into_iter().filter(|(v, n)| *n == 1 && !item_names.contains(v)).map(|(v, _)| v).collect();
    let own_fns: HashSet<String> = m.items.iter().filter_map(|i| if let Item::Fn(f) = i { Some(format!("{}.{}", module, f.name)) } else { None }).collect();
    for it in m.items.iter_mut() {
        let mut taken: HashSet<String> = HashSet::new();
        match &*it {
            Item::Fn(f) => {
                taken.extend(f.params.iter().map(|p| p.name.clone()));
                collect_locals(&f.body, &mut taken);
            }
            Item::Test(t) => {
                taken.extend(t.foralls.iter().map(|f| f.0.clone()));
                for l in &t.lines {
                    if let TestLine::Let { name, .. } = l {
                        taken.insert(name.clone());
                    }
                }
            }
            Item::Type(t) => taken.extend(t.fields.iter().map(|f| f.name.clone())),
            _ => {}
        }
        // a short name must not be read as a local
        let ab = Ab { g, module: module.clone(), taken, bare_variants: bare_variants.clone(), modules: project_modules(g) };
        match it {
            Item::Fn(f) => {
                for p in f.params.iter_mut() {
                    ab.ty(&mut p.ty);
                }
                ab.ty(&mut f.ret);
                for l in f.requires.iter_mut().chain(f.ensures.iter_mut()).chain(f.examples.iter_mut()) {
                    ab.expr(&mut l.value, false);
                }
                ab.block(&mut f.body);
            }
            Item::Type(t) => {
                for fd in t.fields.iter_mut() {
                    ab.ty(&mut fd.ty);
                }
                for inv in t.invariants.iter_mut() {
                    ab.expr(&mut inv.value, false);
                }
            }
            Item::Enum(e) => {
                for v in e.variants.iter_mut() {
                    for fd in v.fields.iter_mut() {
                        ab.ty(&mut fd.ty);
                    }
                }
            }
            Item::Const(c) => {
                ab.ty(&mut c.ty);
                ab.expr(&mut c.value, false);
            }
            Item::Test(t) => {
                // covers lines that inference would produce anyway are dropped
                let mut inferred: Vec<String> = vec![];
                for l in &t.lines {
                    let e = match l {
                        TestLine::Let { value, .. } => value,
                        TestLine::Expect { expr, .. } => expr,
                    };
                    crate::resolve::called(e, &own_fns, &mut inferred);
                }
                let given: BTreeSet<String> = t.covers.iter().map(|c| c.value.clone()).collect();
                if given == inferred.iter().cloned().collect::<BTreeSet<_>>() {
                    t.covers.clear();
                }
                for (_, ty, _) in t.foralls.iter_mut() {
                    ab.ty(ty);
                }
                for l in t.lines.iter_mut() {
                    match l {
                        TestLine::Let { ty, value, .. } => {
                            if Ab::needs_type(value) {
                                if let Some(t) = ty {
                                    ab.ty(t);
                                }
                            } else {
                                *ty = None;
                            }
                            ab.expr(value, false);
                        }
                        TestLine::Expect { expr, .. } => ab.expr(expr, false),
                    }
                }
            }
        }
    }
    m
}

/// One expression in the concise form, for messages and traces (display only).
pub fn short_expr(e: &Expr, g: &Globals) -> String {
    // the module is the one that owns the first qualified user name in the expression, if any
    fn first_user_path(e: &Expr, g: &Globals) -> Option<String> {
        let mut found = None;
        walk(e, &mut |x| {
            if found.is_none() {
                if let ExprKind::Path(p) = &x.kind {
                    let full = p.join(".");
                    if !full.starts_with("std.") && (g.fns.contains_key(&full) || g.records.contains_key(&full)) {
                        found = full.rsplit_once('.').map(|x| x.0.to_string());
                    }
                }
            }
        });
        found
    }
    fn walk(e: &Expr, f: &mut dyn FnMut(&Expr)) {
        f(e);
        match &e.kind {
            ExprKind::List(xs) => xs.iter().for_each(|x| walk(x, f)),
            ExprKind::Map(xs) => xs.iter().for_each(|(k, v)| {
                walk(k, f);
                walk(v, f)
            }),
            ExprKind::Field(b, _) => walk(b, f),
            ExprKind::Call { callee, args } => {
                walk(callee, f);
                args.iter().for_each(|a| walk(&a.value, f))
            }
            ExprKind::Binary(_, l, r) | ExprKind::Index(l, r) => {
                walk(l, f);
                walk(r, f)
            }
            ExprKind::Cond(c, a, b) => {
                walk(c, f);
                walk(a, f);
                walk(b, f)
            }
            ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Try(x) | ExprKind::Paren(x) | ExprKind::Old(x) => walk(x, f),
            ExprKind::Closure { body, .. } => walk(body, f),
            _ => {}
        }
    }
    let module = first_user_path(e, g).unwrap_or_default();
    let ab = Ab { g, module, taken: HashSet::new(), bare_variants: HashSet::new(), modules: project_modules(g) };
    let mut e2 = e.clone();
    ab.expr(&mut e2, false);
    crate::printer::Printer::default().expr(&e2)
}
