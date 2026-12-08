//! Tree-walking interpreter with checked arithmetic, contracts, while bounds, capabilities and coverage.

use crate::ast::*;
use crate::check::Globals;
use crate::diag::Span;
use crate::types::{Ty, OPTION, RESULT};
use crate::value::{Closure, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct RtErr {
    pub msg: String,
    pub span: Span,
    pub func: String,
    pub trace: Vec<String>,
}

pub enum Exc {
    Fail(RtErr),
    /// `?` propagation: the value to return from the current function
    Prop(Value),
}

type R<T> = Result<T, Exc>;

enum Flow {
    Next,
    Ret(Value),
    Break,
    Continue,
}

#[derive(Clone)]
pub struct Caps {
    pub test_mode: bool,
    /// None: everything allowed (tests use fakes); Some: only these labels (sandbox for `agentlang run`)
    pub granted: Option<BTreeSet<String>>,
}

pub struct Interp<'a> {
    pub g: &'a Globals,
    pub fns: HashMap<String, &'a FnDecl>,
    pub records: HashMap<String, &'a TypeDecl>,
    pub consts: HashMap<String, &'a Expr>,
    env: Vec<(String, Value)>,
    base: usize,
    pub coverage: HashSet<(String, u32)>,
    pub fuel: u64,
    depth: u32,
    pub caps: Caps,
    rng: u64,
    pub out: Vec<String>,
    pub contracts: bool,
    stack: Vec<(String, Span)>,
    olds: Vec<HashMap<usize, Value>>,
    pub root: PathBuf,
    pub test_args: Vec<String>,
    deadline: Option<std::time::Instant>,
    /// when set, records what each executed line bound or decided (for failing examples)
    pub trace: Option<Vec<String>>,
}

pub const MAX_DEPTH: u32 = 3000;

thread_local! {
    static DEADLINE: std::cell::Cell<Option<std::time::Instant>> = std::cell::Cell::new(None);
}

/// A wall-clock limit for every interpreter created afterwards on this thread (mutants, boundary runs).
pub fn set_deadline(d: Option<std::time::Instant>) {
    DEADLINE.with(|c| c.set(d));
}

impl<'a> Interp<'a> {
    pub fn new(g: &'a Globals, modules: &[&'a Module], caps: Caps, root: PathBuf) -> Interp<'a> {
        let mut fns = HashMap::new();
        let mut records = HashMap::new();
        let mut consts = HashMap::new();
        for m in modules {
            for it in &m.items {
                match it {
                    Item::Fn(f) => {
                        fns.insert(format!("{}.{}", m.path, f.name), f);
                    }
                    Item::Type(t) => {
                        records.insert(format!("{}.{}", m.path, t.name), t);
                    }
                    Item::Const(c) => {
                        consts.insert(format!("{}.{}", m.path, c.name), &c.value);
                    }
                    _ => {}
                }
            }
        }
        Interp {
            g,
            fns,
            records,
            consts,
            env: vec![],
            base: 0,
            coverage: HashSet::new(),
            fuel: 10_000_000,
            depth: 0,
            caps,
            rng: 0x9E3779B97F4A7C15,
            out: vec![],
            contracts: true,
            stack: vec![],
            olds: vec![],
            root,
            test_args: vec![],
            deadline: DEADLINE.with(|c| c.get()),
            trace: None,
        }
    }

    pub fn reset_env(&mut self) {
        self.env.clear();
        self.base = 0;
        self.stack.clear();
        self.olds.clear();
        self.depth = 0;
    }

    pub fn seed(&mut self, s: u64) {
        self.rng = s ^ 0x9E3779B97F4A7C15;
        if self.rng == 0 {
            self.rng = 1;
        }
    }
    pub fn next_rand(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }

    pub fn fail<T>(&self, msg: impl Into<String>, span: Span) -> R<T> {
        Err(Exc::Fail(RtErr {
            msg: msg.into(),
            span,
            func: self.stack.last().map(|s| s.0.clone()).unwrap_or_default(),
            trace: self.stack.iter().rev().take(8).map(|(f, s)| format!("{} (line {})", f, s.line)).collect(),
        }))
    }

    fn tick(&mut self, span: Span) -> R<()> {
        if self.fuel == 0 {
            return self.fail("step budget exhausted (an unbounded recursion or a very long loop)", span);
        }
        self.fuel -= 1;
        if self.fuel & 0x3FF == 0 {
            if let Some(d) = self.deadline {
                if std::time::Instant::now() > d {
                    self.fuel = 0;
                    return self.fail("time budget exhausted (an unbounded recursion or a very long loop)", span);
                }
            }
        }
        Ok(())
    }

    fn cur_fn(&self) -> String {
        self.stack.last().map(|s| s.0.clone()).unwrap_or_default()
    }

    /// Record a trace event for the two outermost user frames.
    fn tr(&mut self, line: u32, what: &str, v: &Value) {
        if self.trace.is_none() || self.depth == 0 || self.depth > 2 {
            return;
        }
        let pre = if self.depth == 2 { format!("  in {} ", self.cur_fn().rsplit('.').next().unwrap_or("")) } else { String::new() };
        let text = format!("{}{}: {} {}", pre, line, what, v.brief_cut(90));
        if let Some(t) = self.trace.as_mut() {
            if t.len() < 2000 {
                t.push(text);
            }
        }
    }

    fn cover(&mut self, line: u32) {
        let f = self.cur_fn();
        self.coverage.insert((f, line));
    }

    // ---------------- locals
    fn lookup(&self, name: &str) -> Option<usize> {
        let mut i = self.env.len();
        while i > self.base {
            i -= 1;
            if self.env[i].0 == name {
                return Some(i);
            }
        }
        None
    }
    pub fn bind_pub(&mut self, name: &str, v: Value) {
        self.bind(name, v)
    }
    fn bind(&mut self, name: &str, v: Value) {
        if name != "_" {
            self.env.push((name.to_string(), v));
        }
    }

    // ---------------- calls
    pub fn call_function(&mut self, path: &str, args: Vec<(String, Value)>, span: Span) -> R<(Value, Vec<(String, Value)>)> {
        self.tick(span)?;
        if let Some(fd) = self.fns.get(path).copied() {
            return self.call_user(path, fd, args, span);
        }
        if crate::stdlib::find(path).is_some() {
            let fi = self.g.fns.get(path).unwrap();
            let order: Vec<String> = fi.params.iter().map(|p| p.0.clone()).collect();
            let mut vals: Vec<Value> = order
                .iter()
                .map(|n| args.iter().find(|(a, _)| a == n).map(|x| x.1.clone()).unwrap_or(Value::Unit))
                .collect();
            let r = crate::natives::call(self, path, &mut vals, span)?;
            let back = order.into_iter().zip(vals.into_iter()).collect();
            return Ok((r, back));
        }
        self.fail(format!("unknown function {}", path), span)
    }

    fn call_user(&mut self, path: &str, fd: &'a FnDecl, args: Vec<(String, Value)>, span: Span) -> R<(Value, Vec<(String, Value)>)> {
        if self.depth >= MAX_DEPTH {
            return self.fail(format!("call depth limit ({}) exceeded: unbounded recursion?", MAX_DEPTH), span);
        }
        self.depth += 1;
        let saved_base = self.base;
        let start = self.env.len();
        for p in &fd.params {
            let v = args.iter().find(|(n, _)| *n == p.name).map(|x| x.1.clone()).unwrap_or(Value::Unit);
            self.env.push((p.name.clone(), v));
        }
        self.base = start;
        self.stack.push((path.to_string(), span));
        let res = self.run_body(fd);
        self.stack.pop();
        let back: Vec<(String, Value)> = fd
            .params
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_mut)
            .map(|(i, p)| (p.name.clone(), std::mem::take(&mut self.env[start + i].1)))
            .collect();
        self.env.truncate(start);
        self.base = saved_base;
        self.depth -= 1;
        let v = res?;
        Ok((v, back))
    }

    fn run_body(&mut self, fd: &'a FnDecl) -> R<Value> {
        if self.contracts {
            for r in &fd.requires {
                let v = self.eval(&r.value)?;
                if !v.as_bool() {
                    let shown = crate::abbreviate::short_expr(&r.value, self.g);
                    let args: Vec<String> = fd.params.iter().filter_map(|p| self.lookup(&p.name).map(|i| format!("{} = {}", p.name, self.env[i].1.show()))).collect();
                    return self.fail(format!("precondition failed: requires {} (with {})", shown, args.join(", ")), r.span);
                }
            }
            let mut olds = HashMap::new();
            for e in &fd.ensures {
                self.collect_olds(&e.value, &mut olds)?;
            }
            self.olds.push(olds);
        }
        let flow = match self.exec_block(&fd.body) {
            Ok(f) => f,
            Err(Exc::Prop(v)) => Flow::Ret(v),
            Err(e) => {
                if self.contracts {
                    self.olds.pop();
                }
                return Err(e);
            }
        };
        let v = match flow {
            Flow::Ret(v) => v,
            Flow::Next | Flow::Break | Flow::Continue => Value::Unit,
        };
        if self.contracts {
            for e in &fd.ensures {
                self.bind("result", v.clone());
                let ok = self.eval(&e.value);
                self.env.pop();
                let ok = ok?;
                if !ok.as_bool() {
                    let shown = crate::abbreviate::short_expr(&e.value, self.g);
                    return self.fail(format!("postcondition failed: ensures {} (result = {})", shown, v.show()), e.span);
                }
            }
            self.olds.pop();
        }
        Ok(v)
    }

    fn collect_olds(&mut self, e: &Expr, out: &mut HashMap<usize, Value>) -> R<()> {
        match &e.kind {
            ExprKind::Old(x) => {
                let v = self.eval(x)?;
                out.insert(e as *const Expr as usize, v);
            }
            ExprKind::Binary(_, a, b) => {
                self.collect_olds(a, out)?;
                self.collect_olds(b, out)?;
            }
            ExprKind::Cond(c, a, b) => {
                self.collect_olds(c, out)?;
                self.collect_olds(a, out)?;
                self.collect_olds(b, out)?;
            }
            ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Paren(x) | ExprKind::Field(x, _) | ExprKind::Try(x) => self.collect_olds(x, out)?,
            ExprKind::Call { callee, args } => {
                self.collect_olds(callee, out)?;
                for a in args {
                    self.collect_olds(&a.value, out)?;
                }
            }
            ExprKind::List(xs) => {
                for x in xs {
                    self.collect_olds(x, out)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Apply a function value to positional arguments.
    pub fn apply(&mut self, f: &Value, args: Vec<Value>, span: Span) -> R<Value> {
        match f {
            Value::Func(p) => {
                let path = p.to_string();
                let names: Vec<String> = if let Some(fd) = self.fns.get(&path) {
                    fd.params.iter().map(|p| p.name.clone()).collect()
                } else {
                    self.g.fns.get(&path).map(|fi| fi.params.iter().map(|p| p.0.clone()).collect()).unwrap_or_default()
                };
                let named = names.into_iter().zip(args.into_iter()).collect();
                Ok(self.call_function(&path, named, span)?.0)
            }
            Value::Closure(c) => {
                self.tick(span)?;
                if self.depth >= MAX_DEPTH {
                    return self.fail("call depth limit exceeded", span);
                }
                self.depth += 1;
                let saved_base = self.base;
                let start = self.env.len();
                for (n, v) in &c.env {
                    self.env.push((n.clone(), v.clone()));
                }
                for (n, v) in c.params.iter().zip(args.into_iter()) {
                    self.env.push((n.clone(), v));
                }
                self.base = start;
                self.stack.push((c.fn_path.clone(), span));
                let r = self.eval(&c.body);
                self.stack.pop();
                self.env.truncate(start);
                self.base = saved_base;
                self.depth -= 1;
                match r {
                    Err(Exc::Prop(v)) => Ok(v),
                    other => other,
                }
            }
            _ => self.fail("value is not a function", span),
        }
    }

    // ---------------- statements
    fn exec_block(&mut self, stmts: &[Stmt]) -> R<Flow> {
        let mark = self.env.len();
        for s in stmts {
            match self.exec(s) {
                Ok(Flow::Next) => {}
                other => {
                    self.env.truncate(mark);
                    return other;
                }
            }
        }
        self.env.truncate(mark);
        Ok(Flow::Next)
    }

    /// The body of an `if` branch or `match` case: its variables stay until the enclosing block
    /// ends, so one assigned in every branch can be read after the statement.
    fn exec_open(&mut self, stmts: &[Stmt]) -> R<Flow> {
        for s in stmts {
            match self.exec(s) {
                Ok(Flow::Next) => {}
                other => return other,
            }
        }
        Ok(Flow::Next)
    }

    fn exec(&mut self, s: &Stmt) -> R<Flow> {
        self.tick(s.span)?;
        match &s.kind {
            StmtKind::Let { name, value, .. } => {
                let v = self.eval(value)?;
                if self.trace.is_some() {
                    self.tr(s.span.line, &format!("{} =", name), &v);
                }
                self.bind(name, v);
                Ok(Flow::Next)
            }
            StmtKind::Assign { name, value } => {
                let v = self.eval(value)?;
                if self.trace.is_some() {
                    self.tr(s.span.line, &format!("{} =", name), &v);
                }
                match self.lookup(name) {
                    Some(i) => self.env[i].1 = v,
                    None => return self.fail(format!("unknown variable {}", name), s.span),
                }
                Ok(Flow::Next)
            }
            StmtKind::If { arms, else_body } => {
                for (c, b, sp) in arms {
                    let hit = self.eval(c)?.as_bool();
                    if self.trace.is_some() {
                        let shown = crate::abbreviate::short_expr(c, self.g);
                        self.tr(sp.line, &format!("if {} is", shown), &Value::Bool(hit));
                    }
                    if hit {
                        self.cover(sp.line);
                        return self.exec_open(b);
                    }
                }
                if let Some((b, sp)) = else_body {
                    self.cover(sp.line);
                    return self.exec_open(b);
                }
                Ok(Flow::Next)
            }
            StmtKind::Match { scrutinee, arms, else_body } => {
                let v = self.eval(scrutinee)?;
                if self.trace.is_some() {
                    self.tr(s.span.line, "match on", &v);
                }
                for a in arms {
                    let mark = self.env.len();
                    if self.pattern_bind(&a.pattern, &v) {
                        self.cover(a.span.line);
                        return self.exec_open(&a.body);
                    }
                    self.env.truncate(mark);
                }
                if let Some((b, sp)) = else_body {
                    self.cover(sp.line);
                    return self.exec_open(b);
                }
                self.fail("no case matched", s.span)
            }
            StmtKind::For { var, iter, body, .. } => {
                match iter {
                    ForIter::Range { lo, hi, inclusive } => {
                        let lo = self.eval(lo)?.as_int();
                        let hi = self.eval(hi)?.as_int();
                        let end = if *inclusive { hi } else { hi.saturating_sub(1) };
                        let mut i = lo;
                        while i <= end {
                            if self.trace.is_some() {
                                self.tr(s.span.line, &format!("for {} =", var), &Value::Int(i));
                            }
                            self.bind(var, Value::Int(i));
                            let r = self.exec_block(body);
                            if var != "_" {
                                self.env.pop();
                            }
                            match r? {
                                Flow::Next | Flow::Continue => {}
                                Flow::Break => break,
                                f => return Ok(f),
                            }
                            if i == i64::MAX {
                                break;
                            }
                            i += 1;
                        }
                    }
                    ForIter::Expr(e) => {
                        let coll = self.eval(e)?;
                        let items: Vec<Value> = match &coll {
                            Value::List(xs) => xs.as_ref().clone(),
                            Value::Set(xs) => xs.iter().cloned().collect(),
                            Value::Map(m) => m.keys().cloned().collect(),
                            Value::Text(t) => t.chars().map(|c| Value::text(&c.to_string())).collect(),
                            _ => return self.fail("not iterable", s.span),
                        };
                        for it in items {
                            if self.trace.is_some() {
                                self.tr(s.span.line, &format!("for {} =", var), &it);
                            }
                            self.bind(var, it);
                            let r = self.exec_block(body);
                            if var != "_" {
                                self.env.pop();
                            }
                            match r? {
                                Flow::Next | Flow::Continue => {}
                                Flow::Break => break,
                                f => return Ok(f),
                            }
                        }
                    }
                }
                Ok(Flow::Next)
            }
            StmtKind::While { cond, bound, body } => {
                let b = self.eval(bound)?.as_int();
                let mut n: i64 = 0;
                while self.eval(cond)?.as_bool() {
                    if n >= b {
                        return self.fail(format!("while loop exceeded its bound of {} iterations", b), s.span);
                    }
                    n += 1;
                    match self.exec_block(body)? {
                        Flow::Next | Flow::Continue => {}
                        Flow::Break => break,
                        f => return Ok(f),
                    }
                }
                Ok(Flow::Next)
            }
            StmtKind::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(e)?,
                    None => Value::Unit,
                };
                if self.trace.is_some() {
                    self.tr(s.span.line, "return", &v);
                }
                Ok(Flow::Ret(v))
            }
            StmtKind::Expr(e) => {
                self.eval(e)?;
                Ok(Flow::Next)
            }
            StmtKind::Pass => Ok(Flow::Next),
            StmtKind::Break => Ok(Flow::Break),
            StmtKind::Continue => Ok(Flow::Continue),
            StmtKind::Fail(why) => self.fail(format!("fail: {}", why), s.span),
            StmtKind::Ignore { value, .. } => {
                self.eval(value)?;
                Ok(Flow::Next)
            }
            StmtKind::Todo => self.fail("reached `todo`: this function has no implementation yet", s.span),
            StmtKind::Debug(e) => {
                let v = self.eval(e)?;
                eprintln!("{}", serde_json::json!({"debug": v.show(), "fn": self.cur_fn(), "line": s.span.line}));
                Ok(Flow::Next)
            }
        }
    }

    fn pattern_bind(&mut self, p: &Pattern, v: &Value) -> bool {
        match (p, v) {
            (Pattern::Variant { path, fields, .. }, Value::Variant(x)) => {
                let (ep, vn) = path.rsplit_once('.').unwrap_or(("", path));
                if ep != x.0 || vn != x.1 {
                    return false;
                }
                for ((_, b, _), (_, fv)) in fields.iter().zip(x.2.iter()) {
                    self.bind(b, fv.clone());
                }
                true
            }
            (Pattern::Int(i, _), Value::Int(j)) => i == j,
            (Pattern::Text(a, _), Value::Text(b)) => a.as_str() == &**b,
            (Pattern::Bool(a, _), Value::Bool(b)) => a == b,
            _ => false,
        }
    }

    // ---------------- expressions
    pub fn eval(&mut self, e: &Expr) -> R<Value> {
        match &e.kind {
            ExprKind::Int(i) => Ok(Value::Int(*i)),
            ExprKind::Float(f) => Ok(Value::Float(*f)),
            ExprKind::Text(s) => Ok(Value::text(s)),
            ExprKind::Bool(b) => Ok(Value::Bool(*b)),
            ExprKind::List(xs) => {
                let mut v = Vec::with_capacity(xs.len());
                for x in xs {
                    v.push(self.eval(x)?);
                }
                Ok(Value::List(Rc::new(v)))
            }
            ExprKind::Map(xs) => {
                let mut m = BTreeMap::new();
                for (k, v) in xs {
                    let kv = self.eval(k)?;
                    let vv = self.eval(v)?;
                    m.insert(kv, vv);
                }
                Ok(Value::Map(Rc::new(m)))
            }
            ExprKind::Paren(x) => self.eval(x),
            ExprKind::Path(segs) => self.eval_path(segs, e.span),
            ExprKind::Field(b, f) => {
                let v = self.eval(b)?;
                self.field(&v, f, e.span)
            }
            ExprKind::Call { callee, args } => self.eval_call(callee, args, e.span),
            ExprKind::Binary(op, l, r) => self.binary(*op, l, r, e.span),
            ExprKind::Not(x) => Ok(Value::Bool(!self.eval(x)?.as_bool())),
            ExprKind::Neg(x) => match self.eval(x)? {
                Value::Int(i) => match i.checked_neg() {
                    Some(v) => Ok(Value::Int(v)),
                    None => self.fail("integer overflow in negation", e.span),
                },
                Value::Float(f) => Ok(Value::Float(-f)),
                _ => self.fail("bad negation", e.span),
            },
            ExprKind::Try(x) => {
                let v = self.eval(x)?;
                if let Value::Variant(var) = &v {
                    if var.0 == RESULT {
                        if var.1 == "ok" {
                            return Ok(var.2[0].1.clone());
                        }
                        if self.trace.is_some() {
                            self.tr(e.span.line, "`?` returns", &v);
                        }
                        return Err(Exc::Prop(v.clone()));
                    }
                    if var.0 == OPTION {
                        if var.1 == "some" {
                            return Ok(var.2[0].1.clone());
                        }
                        if self.trace.is_some() {
                            self.tr(e.span.line, "`?` returns", &v);
                        }
                        return Err(Exc::Prop(v.clone()));
                    }
                }
                self.fail("`?` on a value that is not a Result or Option", e.span)
            }
            ExprKind::Result => match self.lookup("result") {
                Some(i) => Ok(self.env[i].1.clone()),
                None => self.fail("`result` outside ensures", e.span),
            },
            ExprKind::Old(_) => {
                let key = e as *const Expr as usize;
                match self.olds.last().and_then(|m| m.get(&key)) {
                    Some(v) => Ok(v.clone()),
                    None => self.fail("old() value unavailable", e.span),
                }
            }
            ExprKind::Index(_, _) => self.fail("internal: indexing was not elaborated".to_string(), e.span),
            ExprKind::Cond(c, a, b) => {
                if self.eval(c)?.as_bool() {
                    self.eval(a)
                } else {
                    self.eval(b)
                }
            }
            ExprKind::Closure { params, body, .. } => {
                // capture every visible local of the current frame (they are immutable by the checker's rules)
                let env: Vec<(String, Value)> = self.env[self.base..].to_vec();
                Ok(Value::Closure(Rc::new(Closure {
                    params: params.iter().map(|p| p.name.clone()).collect(),
                    body: Rc::new((**body).clone()),
                    env,
                    fn_path: self.cur_fn(),
                })))
            }
        }
    }

    fn field(&self, v: &Value, f: &str, span: Span) -> R<Value> {
        match v {
            Value::Rec(r) => match r.1.iter().find(|(n, _)| n == f) {
                Some((_, x)) => Ok(x.clone()),
                None => self.fail(format!("no field {}", f), span),
            },
            _ => self.fail(format!("no field {} on {}", f, v.show()), span),
        }
    }

    fn eval_path(&mut self, segs: &[String], span: Span) -> R<Value> {
        if let Some(i) = self.lookup(&segs[0]) {
            let mut v = self.env[i].1.clone();
            for f in &segs[1..] {
                v = self.field(&v, f, span)?;
            }
            return Ok(v);
        }
        let full = segs.join(".");
        if let Some(e) = self.consts.get(&full).copied() {
            return self.eval(e);
        }
        match full.as_str() {
            "std.float.pi" => return Ok(Value::Float(std::f64::consts::PI)),
            "std.float.e" => return Ok(Value::Float(std::f64::consts::E)),
            "std.int.max_value" => return Ok(Value::Int(i64::MAX)),
            "std.int.min_value" => return Ok(Value::Int(i64::MIN)),
            _ => {}
        }
        if self.g.fns.contains_key(&full) {
            return Ok(Value::Func(Rc::from(full.as_str())));
        }
        if segs.len() >= 2 {
            let ep = segs[..segs.len() - 1].join(".");
            if self.g.enums.contains_key(&ep) {
                return Ok(Value::variant(&ep, &segs[segs.len() - 1], vec![]));
            }
        }
        self.fail(format!("unknown name {}", full), span)
    }

    fn eval_call(&mut self, callee: &Expr, args: &[Arg], span: Span) -> R<Value> {
        let segs = match &callee.kind {
            ExprKind::Path(s) => s.clone(),
            _ => {
                let f = self.eval(callee)?;
                let mut vals = vec![];
                for a in args {
                    vals.push(self.eval(&a.value)?);
                }
                return self.apply(&f, vals, span);
            }
        };
        if self.lookup(&segs[0]).is_some() {
            let f = self.eval_path(&segs, span)?;
            let mut vals = vec![];
            for a in args {
                vals.push(self.eval(&a.value)?);
            }
            return self.apply(&f, vals, span);
        }
        let full = segs.join(".");
        // evaluate ordinary arguments first (source order), then move `mut` arguments out of their
        // locals; the values are written back after the call (copy-in/copy-out)
        let mut vals: Vec<(String, Value)> = vec![];
        let mut mut_slots: Vec<(String, usize)> = vec![];
        for a in args {
            if !a.is_mut {
                let v = self.eval(&a.value)?;
                vals.push((a.name.clone(), v));
            }
        }
        for a in args {
            if a.is_mut {
                if let ExprKind::Path(p) = &a.value.kind {
                    if let Some(i) = self.lookup(&p[0]) {
                        let v = std::mem::take(&mut self.env[i].1);
                        vals.push((a.name.clone(), v));
                        mut_slots.push((a.name.clone(), i));
                        continue;
                    }
                }
                let v = self.eval(&a.value)?;
                vals.push((a.name.clone(), v));
            }
        }
        if self.g.fns.contains_key(&full) {
            let r = self.call_function(&full, vals, span);
            match r {
                Ok((v, back)) => {
                    for (n, slot) in mut_slots {
                        if let Some((_, bv)) = back.iter().find(|(bn, _)| *bn == n) {
                            self.env[slot].1 = bv.clone();
                        }
                    }
                    return Ok(v);
                }
                Err(e) => return Err(e),
            }
        }
        if let Some(r) = self.g.records.get(&full) {
            let fields: Vec<(String, Value)> = r
                .fields
                .iter()
                .map(|(n, _)| (n.clone(), vals.iter().find(|(a, _)| a == n).map(|x| x.1.clone()).unwrap_or(Value::Unit)))
                .collect();
            if self.contracts {
                if let Some(td) = self.records.get(&full).copied() {
                    if !td.invariants.is_empty() {
                        let start = self.env.len();
                        let saved = self.base;
                        for (n, v) in &fields {
                            self.env.push((n.clone(), v.clone()));
                        }
                        self.base = start;
                        let mut failed = None;
                        for inv in &td.invariants {
                            match self.eval(&inv.value) {
                                Ok(v) if v.as_bool() => {}
                                Ok(_) => {
                                    failed = Some(crate::printer::Printer::default().expr(&inv.value));
                                    break;
                                }
                                Err(e) => {
                                    self.env.truncate(start);
                                    self.base = saved;
                                    return Err(e);
                                }
                            }
                        }
                        self.env.truncate(start);
                        self.base = saved;
                        if let Some(f) = failed {
                            let shown = Value::Rec(Rc::new((full.clone(), fields.clone()))).show();
                            return self.fail(format!("invariant `{}` violated by {}", f, shown), span);
                        }
                    }
                }
            }
            return Ok(Value::Rec(Rc::new((full, fields))));
        }
        if segs.len() >= 2 {
            let ep = segs[..segs.len() - 1].join(".");
            let vn = &segs[segs.len() - 1];
            if let Some(en) = self.g.enums.get(&ep) {
                if let Some((_, fs)) = en.variants.iter().find(|(n, _)| n == vn) {
                    let fields = fs
                        .iter()
                        .map(|(n, _)| (n.clone(), vals.iter().find(|(a, _)| a == n).map(|x| x.1.clone()).unwrap_or(Value::Unit)))
                        .collect();
                    return Ok(Value::variant(&ep, vn, fields));
                }
            }
        }
        self.fail(format!("cannot call {}", full), span)
    }

    fn binary(&mut self, op: BinOp, l: &Expr, r: &Expr, span: Span) -> R<Value> {
        use BinOp::*;
        if op == And {
            if !self.eval(l)?.as_bool() {
                return Ok(Value::Bool(false));
            }
            return Ok(Value::Bool(self.eval(r)?.as_bool()));
        }
        if op == Or {
            if self.eval(l)?.as_bool() {
                return Ok(Value::Bool(true));
            }
            return Ok(Value::Bool(self.eval(r)?.as_bool()));
        }
        let a = self.eval(l)?;
        let b = self.eval(r)?;
        let overflow = |s: &Self| s.fail::<Value>(format!("integer overflow in `{}`", op.text()), span);
        match op {
            Eq => Ok(Value::Bool(a == b)),
            Ne => Ok(Value::Bool(a != b)),
            Lt | Le | Gt | Ge => {
                let o = match (&a, &b) {
                    (Value::Float(x), Value::Float(y)) => x.partial_cmp(y),
                    _ => Some(a.cmp(&b)),
                };
                let res = match o {
                    None => false,
                    Some(o) => match op {
                        Lt => o.is_lt(),
                        Le => o.is_le(),
                        Gt => o.is_gt(),
                        _ => o.is_ge(),
                    },
                };
                Ok(Value::Bool(res))
            }
            Concat => match (a, b) {
                (Value::Text(x), Value::Text(y)) => Ok(Value::text(&format!("{}{}", x, y))),
                (Value::List(x), Value::List(y)) => {
                    let mut v = x.as_ref().clone();
                    v.extend(y.iter().cloned());
                    Ok(Value::List(Rc::new(v)))
                }
                _ => self.fail("bad ++", span),
            },
            _ => match (a, b) {
                (Value::Int(x), Value::Int(y)) => {
                    let r = match op {
                        Add => x.checked_add(y),
                        Sub => x.checked_sub(y),
                        Mul => x.checked_mul(y),
                        IntDiv => {
                            if y == 0 {
                                return self.fail("division by zero in `div`", span);
                            }
                            x.checked_div(y).map(|q| if (x % y != 0) && ((x < 0) != (y < 0)) { q - 1 } else { q })
                        }
                        Mod => {
                            if y == 0 {
                                return self.fail("division by zero in `mod`", span);
                            }
                            x.checked_rem(y).map(|m| if m != 0 && ((m < 0) != (y < 0)) { m + y } else { m })
                        }
                        _ => None,
                    };
                    match r {
                        Some(v) => Ok(Value::Int(v)),
                        None => overflow(self),
                    }
                }
                (Value::Float(x), Value::Float(y)) => Ok(Value::Float(match op {
                    Add => x + y,
                    Sub => x - y,
                    Mul => x * y,
                    Div => x / y,
                    _ => return self.fail("bad float op", span),
                })),
                _ => self.fail("bad arithmetic operands", span),
            },
        }
    }

    // ---------------- capabilities
    pub fn need(&self, label: &str, span: Span) -> R<()> {
        match &self.caps.granted {
            None => Ok(()),
            Some(g) if g.contains(label) => Ok(()),
            Some(_) => self.fail(format!("capability `{}` is not granted to this program (agentlang.toml [grants])", label), span),
        }
    }

    /// Generate a value of a type for property tests.
    pub fn gen(&mut self, t: &Ty, size: u32) -> Value {
        let r = self.next_rand();
        match t {
            Ty::Int => {
                let pick = r % 10;
                Value::Int(match pick {
                    0 => 0,
                    1 => 1,
                    2 => -1,
                    _ => ((r >> 8) % 201) as i64 - 100,
                })
            }
            Ty::Float => Value::Float((((r >> 8) % 20001) as f64 - 10000.0) / 100.0),
            Ty::Bool => Value::Bool(r % 2 == 0),
            Ty::Text => {
                let alphabet: Vec<char> = "abcxyz ABC,.-01".chars().collect();
                let n = (r % (size as u64 + 1)) as usize;
                let mut s = String::new();
                for _ in 0..n {
                    let k = self.next_rand() as usize % alphabet.len();
                    s.push(alphabet[k]);
                }
                Value::text(&s)
            }
            Ty::Unit => Value::Unit,
            Ty::List(e) => {
                let n = (r % (size as u64 + 1)) as usize;
                Value::List(Rc::new((0..n).map(|_| self.gen(e, size / 2 + 1)).collect()))
            }
            Ty::Set(e) => {
                let n = (r % (size as u64 + 1)) as usize;
                Value::Set(Rc::new((0..n).map(|_| self.gen(e, size / 2 + 1)).collect()))
            }
            Ty::Map(k, v) => {
                let n = (r % (size as u64 + 1)) as usize;
                let mut m = BTreeMap::new();
                for _ in 0..n {
                    let kv = self.gen(k, size / 2 + 1);
                    let vv = self.gen(v, size / 2 + 1);
                    m.insert(kv, vv);
                }
                Value::Map(Rc::new(m))
            }
            Ty::Untrusted(x) => Value::Untrusted(Rc::new(self.gen(x, size))),
            Ty::Named(p, args) => {
                if let Some(rec) = self.g.records.get(p).cloned() {
                    let map: HashMap<String, Ty> = rec.tparams.iter().cloned().zip(args.iter().cloned()).collect();
                    let fields = rec.fields.iter().map(|(n, ft)| (n.clone(), self.gen(&subst(ft, &map), size / 2 + 1))).collect();
                    return Value::Rec(Rc::new((p.clone(), fields)));
                }
                if let Some(en) = self.g.enums.get(p).cloned() {
                    let map: HashMap<String, Ty> = en.tparams.iter().cloned().zip(args.iter().cloned()).collect();
                    let k = (r % en.variants.len() as u64) as usize;
                    let (vn, fs) = &en.variants[k];
                    let fields = fs.iter().map(|(n, ft)| (n.clone(), self.gen(&subst(ft, &map), size / 2 + 1))).collect();
                    return Value::variant(p, vn, fields);
                }
                Value::Unit
            }
            _ => Value::Unit,
        }
    }

    /// Convert benchmark JSON input into a value of the given type.
    pub fn from_json(&self, j: &serde_json::Value, t: &Ty) -> Result<Value, String> {
        use serde_json::Value as J;
        Ok(match (t, j) {
            (Ty::Int, J::Number(n)) => Value::Int(n.as_i64().ok_or_else(|| format!("expected an integer, got {}", n))?),
            (Ty::Float, J::Number(n)) => Value::Float(n.as_f64().unwrap()),
            (Ty::Bool, J::Bool(b)) => Value::Bool(*b),
            (Ty::Text, J::String(s)) => Value::text(s),
            (Ty::Unit, J::Null) => Value::Unit,
            (Ty::List(e), J::Array(xs)) => Value::List(Rc::new(xs.iter().map(|x| self.from_json(x, e)).collect::<Result<_, _>>()?)),
            (Ty::Set(e), J::Array(xs)) => Value::Set(Rc::new(xs.iter().map(|x| self.from_json(x, e)).collect::<Result<_, _>>()?)),
            (Ty::Map(k, v), J::Object(o)) => {
                let mut m = BTreeMap::new();
                for (ks, vj) in o {
                    let kv = match &**k {
                        Ty::Text => Value::text(ks),
                        Ty::Int => Value::Int(ks.parse().map_err(|_| format!("bad Int key {}", ks))?),
                        _ => return Err("unsupported map key type".into()),
                    };
                    m.insert(kv, self.from_json(vj, v)?);
                }
                Value::Map(Rc::new(m))
            }
            (Ty::Untrusted(x), _) => Value::Untrusted(Rc::new(self.from_json(j, x)?)),
            (Ty::Named(p, args), _) if p == OPTION => match j {
                J::Null => Value::none(),
                _ => Value::some(self.from_json(j, &args[0])?),
            },
            // a variant without fields is its name: "paid"
            (Ty::Named(p, _), J::String(name)) if self.g.enums.get(p).map(|en| en.variants.iter().any(|(n, fs)| n == name && fs.is_empty())).unwrap_or(false) => Value::variant(p, name, vec![]),
            (Ty::Named(p, args), J::Object(o)) => {
                if let Some(rec) = self.g.records.get(p) {
                    let map: HashMap<String, Ty> = rec.tparams.iter().cloned().zip(args.iter().cloned()).collect();
                    let mut fields = vec![];
                    for (n, ft) in &rec.fields {
                        let fj = o.get(n).ok_or_else(|| format!("missing field {}", n))?;
                        fields.push((n.clone(), self.from_json(fj, &subst(ft, &map))?));
                    }
                    Value::Rec(Rc::new((p.clone(), fields)))
                } else if let Some(en) = self.g.enums.get(p) {
                    let vn = o.get("$variant").and_then(|x| x.as_str()).ok_or("enum value needs $variant")?;
                    let map: HashMap<String, Ty> = en.tparams.iter().cloned().zip(args.iter().cloned()).collect();
                    let (_, fs) = en.variants.iter().find(|(n, _)| n == vn).ok_or("unknown variant")?;
                    let mut fields = vec![];
                    for (n, ft) in fs {
                        let fj = o.get(n).ok_or_else(|| format!("missing field {}", n))?;
                        fields.push((n.clone(), self.from_json(fj, &subst(ft, &map))?));
                    }
                    Value::variant(p, vn, fields)
                } else {
                    return Err(format!("cannot build {} from JSON", p));
                }
            }
            (t, j) => return Err(format!("cannot convert {} to {}", j, t.show())),
        })
    }
}

pub fn subst(t: &Ty, map: &HashMap<String, Ty>) -> Ty {
    match t {
        Ty::Param(p) => map.get(p).cloned().unwrap_or(Ty::Unit),
        Ty::List(x) => Ty::List(Box::new(subst(x, map))),
        Ty::Set(x) => Ty::Set(Box::new(subst(x, map))),
        Ty::Untrusted(x) => Ty::Untrusted(Box::new(subst(x, map))),
        Ty::Map(k, v) => Ty::Map(Box::new(subst(k, map)), Box::new(subst(v, map))),
        Ty::Named(p, a) => Ty::Named(p.clone(), a.iter().map(|x| subst(x, map)).collect()),
        _ => t.clone(),
    }
}
