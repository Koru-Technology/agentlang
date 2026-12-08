use crate::ast::*;
use std::collections::HashMap;

pub fn fmt_float(f: f64) -> String {
    if f.is_nan() {
        return "std.float.nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "std.float.infinity".into() } else { "-std.float.infinity".into() };
    }
    let s = format!("{}", f);
    if s.contains('.') {
        s
    } else {
        format!("{}.0", s)
    }
}

pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[derive(Default)]
pub struct Printer {
    pub out: Vec<String>,
    /// optional renaming of local names (used for normalized hashing)
    pub rename: Option<HashMap<String, String>>,
}

pub fn type_str(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Named { path, args, .. } => {
            if args.is_empty() {
                path.clone()
            } else {
                format!("{}[{}]", path, args.iter().map(type_str).collect::<Vec<_>>().join(", "))
            }
        }
        TypeExpr::Fn { params, ret, effects, .. } => format!(
            "fn({}) -> {}{}",
            params.iter().map(|(n, t)| format!("{}: {}", n, type_str(t))).collect::<Vec<_>>().join(", "),
            type_str(ret),
            effects_suffix(effects)
        ),
    }
}

/// ` effects {a, b}` for a non-empty set; empty (pure) is the default and is not printed.
pub fn effects_suffix(e: &EffectsExpr) -> String {
    if e.items.is_empty() {
        String::new()
    } else {
        format!(" effects {}", effects_str(e))
    }
}

pub fn effects_str(e: &EffectsExpr) -> String {
    let mut items = e.items.clone();
    // canonical order: labels (dotted or known words) sorted, then effect variables sorted
    items.sort_by(|a, b| {
        let av = is_effect_var(a);
        let bv = is_effect_var(b);
        av.cmp(&bv).then(a.cmp(b))
    });
    items.dedup();
    format!("{{{}}}", items.join(", "))
}

pub fn is_effect_var(s: &str) -> bool {
    s.len() == 1 && s.chars().all(|c| c.is_ascii_lowercase())
}

pub fn params_str(ps: &[Param]) -> String {
    ps.iter()
        .map(|p| format!("{}: {}{}", p.name, if p.is_mut { "mut " } else { "" }, type_str(&p.ty)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn is_unit(t: &TypeExpr) -> bool {
    matches!(t, TypeExpr::Named { path, args, .. } if path == "Unit" && args.is_empty())
}

/// `pub fn name[T](x: Int) -> Int` (without the trailing colon); `-> Unit` is not printed.
pub fn fn_header(f: &FnDecl) -> String {
    let tps = if f.tparams.is_empty() { String::new() } else { format!("[{}]", f.tparams.join(", ")) };
    format!(
        "{}fn {}{}({}){}",
        if f.public { "pub " } else { "" },
        f.name,
        tps,
        params_str(&f.params),
        if is_unit(&f.ret) { String::new() } else { format!(" -> {}", type_str(&f.ret)) }
    )
}

pub const INDENT: &str = "    ";

impl Printer {
    fn line(&mut self, indent: usize, s: String) {
        self.out.push(format!("{}{}", INDENT.repeat(indent), s));
    }

    pub fn module(m: &Module) -> String {
        let mut p = Printer::default();
        p.line(0, format!("module {}", m.path));
        for it in &m.items {
            p.out.push(String::new());
            p.item(it);
        }
        let mut s = p.out.join("\n");
        s.push('\n');
        s
    }

    pub fn item_text(it: &Item) -> String {
        let mut p = Printer::default();
        p.item(it);
        p.out.join("\n")
    }

    pub fn item(&mut self, it: &Item) {
        match it {
            Item::Fn(f) => self.func(f),
            Item::Type(t) => {
                let tps = if t.tparams.is_empty() { String::new() } else { format!("[{}]", t.tparams.join(", ")) };
                self.line(0, format!("{}type {}{}:", if t.public { "pub " } else { "" }, t.name, tps));
                if let Some(w) = &t.why {
                    self.line(1, format!("why {}", quote(w)));
                }
                for f in &t.fields {
                    self.line(1, format!("{}: {}", f.name, type_str(&f.ty)));
                }
                for inv in &t.invariants {
                    let e = self.expr(&inv.value);
                    self.line(1, format!("invariant {}", e));
                }
            }
            Item::Enum(e) => {
                let tps = if e.tparams.is_empty() { String::new() } else { format!("[{}]", e.tparams.join(", ")) };
                self.line(0, format!("{}enum {}{}:", if e.public { "pub " } else { "" }, e.name, tps));
                if let Some(w) = &e.why {
                    self.line(1, format!("why {}", quote(w)));
                }
                for v in &e.variants {
                    if v.fields.is_empty() {
                        self.line(1, v.name.clone());
                    } else {
                        let fs = v.fields.iter().map(|f| format!("{}: {}", f.name, type_str(&f.ty))).collect::<Vec<_>>().join(", ");
                        self.line(1, format!("{}({})", v.name, fs));
                    }
                }
            }
            Item::Const(c) => {
                let v = self.expr(&c.value);
                self.line(0, format!("{}const {}: {} = {}", if c.public { "pub " } else { "" }, c.name, type_str(&c.ty), v));
            }
            Item::Test(t) => {
                let kw = if t.is_property { "property" } else { "test" };
                self.line(0, format!("{} {}:", kw, quote(&t.name)));
                for c in &t.covers {
                    self.line(1, format!("covers {}", c.value));
                }
                for (n, ty, _) in &t.foralls {
                    self.line(1, format!("forall {}: {}", n, type_str(ty)));
                }
                for l in &t.lines {
                    match l {
                        TestLine::Let { name, ty, value, .. } => {
                            let v = self.expr(value);
                            let t = ty.as_ref().map(|t| format!(": {}", type_str(t))).unwrap_or_default();
                            self.line(1, format!("let {}{} = {}", name, t, v));
                        }
                        TestLine::Expect { expr, .. } => {
                            let v = self.expr(expr);
                            self.line(1, format!("expect {}", v));
                        }
                    }
                }
            }
        }
    }

    pub fn func(&mut self, f: &FnDecl) {
        self.line(0, format!("{}:", fn_header(f)));
        if let Some(w) = &f.why {
            self.line(1, format!("why {}", quote(w)));
        }
        for a in &f.allows {
            self.line(1, format!("allow {} why {}", a.rule, quote(&a.why)));
        }
        if !f.effects.items.is_empty() {
            self.line(1, format!("effects {}", effects_str(&f.effects)));
        }
        for r in &f.requires {
            let e = self.expr(&r.value);
            self.line(1, format!("requires {}", e));
        }
        for r in &f.ensures {
            let e = self.expr(&r.value);
            self.line(1, format!("ensures {}", e));
        }
        for r in &f.examples {
            let e = self.expr(&r.value);
            self.line(1, format!("example {}", e));
        }
        self.block(&f.body, 1);
    }

    pub fn body_text(&mut self, body: &[Stmt]) -> String {
        self.out.clear();
        self.block(body, 1);
        self.out.join("\n")
    }

    fn block(&mut self, stmts: &[Stmt], ind: usize) {
        for s in stmts {
            self.stmt(s, ind);
        }
    }

    fn name(&self, n: &str) -> String {
        if let Some(r) = &self.rename {
            if let Some(x) = r.get(n) {
                return x.clone();
            }
        }
        n.to_string()
    }

    fn stmt(&mut self, s: &Stmt, ind: usize) {
        match &s.kind {
            StmtKind::Let { name, ty, value, mutable, implicit } => {
                let v = self.expr(value);
                let n = self.name(name);
                let t = ty.as_ref().map(|t| format!(": {}", type_str(t))).unwrap_or_default();
                if *implicit {
                    self.line(ind, format!("{}{} = {}", n, t, v));
                } else {
                    self.line(ind, format!("{} {}{} = {}", if *mutable { "var" } else { "let" }, n, t, v));
                }
            }
            StmtKind::Assign { name, value } => {
                let v = self.expr(value);
                let n = self.name(name);
                self.line(ind, format!("{} = {}", n, v));
            }
            StmtKind::If { arms, else_body } => {
                for (i, (c, b, _)) in arms.iter().enumerate() {
                    let cs = self.expr(c);
                    self.line(ind, format!("{} {}:", if i == 0 { "if" } else { "elif" }, cs));
                    self.block(b, ind + 1);
                }
                if let Some((b, _)) = else_body {
                    self.line(ind, "else:".into());
                    self.block(b, ind + 1);
                }
            }
            StmtKind::Match { scrutinee, arms, else_body } => {
                let sc = self.expr(scrutinee);
                self.line(ind, format!("match {}:", sc));
                for a in arms {
                    let p = self.pattern(&a.pattern);
                    self.line(ind + 1, format!("case {}:", p));
                    self.block(&a.body, ind + 2);
                }
                if let Some((b, _)) = else_body {
                    self.line(ind + 1, "case _:".into());
                    self.block(b, ind + 2);
                }
            }
            StmtKind::For { var, ty, iter, body } => {
                let n = self.name(var);
                let head = match iter {
                    ForIter::Expr(e) => {
                        let t = ty.as_ref().map(|t| format!(": {}", type_str(t))).unwrap_or_default();
                        format!("for {}{} in {}:", n, t, self.expr(e))
                    }
                    ForIter::Range { lo, hi, inclusive } => format!(
                        "for {} in {}{}{}:",
                        n,
                        self.expr_ctx(lo, 5, false),
                        if *inclusive { "..=" } else { "..<" },
                        self.expr_ctx(hi, 5, false)
                    ),
                };
                self.line(ind, head);
                self.block(body, ind + 1);
            }
            StmtKind::While { cond, bound, body } => {
                let c = self.expr(cond);
                let b = self.expr(bound);
                self.line(ind, format!("while {} bound {}:", c, b));
                self.block(body, ind + 1);
            }
            StmtKind::Return(e) => match e {
                Some(e) => {
                    let v = self.expr(e);
                    self.line(ind, format!("return {}", v));
                }
                None => self.line(ind, "return".into()),
            },
            StmtKind::Expr(e) => {
                let v = self.expr(e);
                self.line(ind, v);
            }
            StmtKind::Fail(w) => self.line(ind, format!("fail(why: {})", quote(w))),
            StmtKind::Ignore { value, why } => {
                let v = self.expr(value);
                self.line(ind, format!("ignore(value: {}, why: {})", v, quote(why)));
            }
            StmtKind::Todo => self.line(ind, "todo".into()),
            StmtKind::Pass => self.line(ind, "pass".into()),
            StmtKind::Break => self.line(ind, "break".into()),
            StmtKind::Continue => self.line(ind, "continue".into()),
            StmtKind::Debug(e) => {
                let v = self.expr(e);
                self.line(ind, format!("debug(value: {})", v));
            }
        }
    }

    fn pattern(&self, p: &Pattern) -> String {
        match p {
            Pattern::Variant { path, fields, .. } => {
                if fields.is_empty() {
                    path.clone()
                } else {
                    format!(
                        "{}({})",
                        path,
                        fields
                            .iter()
                            .map(|(f, b, _)| if f.is_empty() { self.name(b) } else { format!("{}: {}", f, self.name(b)) })
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            Pattern::Int(i, _) => i.to_string(),
            Pattern::Text(s, _) => quote(s),
            Pattern::Bool(b, _) => b.to_string(),
        }
    }

    pub fn expr(&self, e: &Expr) -> String {
        self.expr_ctx(e, 0, false)
    }

    /// Print `e` in a context of binding power `ctx` (0 = top level; 9 = postfix operand).
    fn expr_ctx(&self, e: &Expr, ctx: u8, right: bool) -> String {
        match &e.kind {
            ExprKind::Int(i) => {
                if *i < 0 && ctx >= 9 {
                    format!("({})", i)
                } else {
                    i.to_string()
                }
            }
            ExprKind::Float(f) => {
                let s = fmt_float(*f);
                if *f < 0.0 && ctx >= 9 {
                    format!("({})", s)
                } else {
                    s
                }
            }
            ExprKind::Text(s) => quote(s),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::List(items) => format!("[{}]", items.iter().map(|x| self.expr(x)).collect::<Vec<_>>().join(", ")),
            // a map is written with brackets; only the empty one keeps `{}`
            ExprKind::Map(items) if items.is_empty() => "{}".to_string(),
            ExprKind::Map(items) => format!(
                "[{}]",
                items.iter().map(|(k, v)| format!("{}: {}", self.expr(k), self.expr(v))).collect::<Vec<_>>().join(", ")
            ),
            ExprKind::Path(p) => {
                let mut parts = p.clone();
                parts[0] = self.name(&parts[0]);
                parts.join(".")
            }
            ExprKind::Field(b, f) => format!("{}.{}", self.expr_ctx(b, 9, false), f),
            ExprKind::Call { callee, args } => {
                let c = self.expr_ctx(callee, 9, false);
                let a = args
                    .iter()
                    .map(|a| {
                        if a.name.is_empty() {
                            format!("{}{}", if a.is_mut { "mut " } else { "" }, self.expr(&a.value))
                        } else {
                            format!("{}: {}{}", a.name, if a.is_mut { "mut " } else { "" }, self.expr(&a.value))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}({})", c, a)
            }
            ExprKind::Binary(op, l, r) => {
                let p = op.prec();
                let side = |x: &Expr, right: bool| {
                    if clarifying_parens(*op, x) {
                        format!("({})", self.expr_ctx(strip_parens(x), 0, false))
                    } else {
                        self.expr_ctx(x, p, right)
                    }
                };
                let s = format!("{} {} {}", side(l, false), op.text(), side(r, true));
                if needs_parens_bin(p, ctx, right) {
                    format!("({})", s)
                } else {
                    s
                }
            }
            ExprKind::Not(x) => {
                let s = format!("not {}", self.expr_ctx(x, 3, false));
                if ctx > 3 {
                    format!("({})", s)
                } else {
                    s
                }
            }
            ExprKind::Neg(x) => {
                let s = format!("-{}", self.expr_ctx(x, 8, false));
                if ctx >= 9 {
                    format!("({})", s)
                } else {
                    s
                }
            }
            ExprKind::Try(x) => format!("{}?", self.expr_ctx(x, 9, false)),
            ExprKind::Paren(inner) => {
                // Parentheses are canonical only where they change the parse.
                if paren_needed(inner, ctx, right) {
                    format!("({})", self.expr_ctx(inner, 0, false))
                } else {
                    self.expr_ctx(inner, ctx, right)
                }
            }
            ExprKind::Result => "result".into(),
            ExprKind::Old(x) => format!("old({})", self.expr(x)),
            ExprKind::Closure { params, ret, effects, body } => {
                let ps = params
                    .iter()
                    .map(|p| match &p.ty {
                        Some(t) => format!("{}: {}", p.name, type_str(t)),
                        None => p.name.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let r = ret.as_ref().map(|t| format!(" -> {}", type_str(t))).unwrap_or_default();
                let ef = effects.as_ref().map(effects_suffix).unwrap_or_default();
                let s = format!("fn({}){}{}: {}", ps, r, ef, self.expr(body));
                if ctx > 0 {
                    format!("({})", s)
                } else {
                    s
                }
            }
            ExprKind::Index(b, i) => format!("{}[{}]", self.expr_ctx(b, 9, false), self.expr(i)),
            ExprKind::Cond(c, a, b) => {
                let s = format!("{} if {} else {}", self.expr_ctx(a, 1, false), self.expr_ctx(c, 1, false), self.expr_ctx(b, 0, true));
                if ctx > 0 {
                    format!("({})", s)
                } else {
                    s
                }
            }
        }
    }
}

fn strip_parens(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Paren(x) => strip_parens(x),
        _ => e,
    }
}

/// Parentheses that the canonical form keeps although precedence makes them redundant: mixing
/// `*`, `/`, `div` and `mod` in one chain, and `and` inside `or`. Readers misjudge both.
fn clarifying_parens(parent: BinOp, child: &Expr) -> bool {
    use BinOp::*;
    let ExprKind::Binary(c, _, _) = &strip_parens(child).kind else { return false };
    let mul = |o: BinOp| matches!(o, Mul | Div | IntDiv | Mod);
    (mul(parent) && mul(*c) && parent != *c) || (parent == Or && *c == And)
}

fn needs_parens_bin(p: u8, ctx: u8, right: bool) -> bool {
    if ctx == 0 {
        return false;
    }
    if p < ctx {
        return true;
    }
    // left-associative operators: a right operand of equal precedence needs parentheses;
    // comparisons never chain so both sides do.
    p == ctx && (right || p == 4)
}

fn paren_needed(inner: &Expr, ctx: u8, right: bool) -> bool {
    match &inner.kind {
        ExprKind::Binary(op, _, _) => needs_parens_bin(op.prec(), ctx, right),
        ExprKind::Not(_) => ctx > 3,
        ExprKind::Cond(..) => ctx > 0,
        ExprKind::Neg(_) => ctx >= 9,
        ExprKind::Int(i) => *i < 0 && ctx >= 9,
        ExprKind::Float(f) => *f < 0.0 && ctx >= 9,
        ExprKind::Paren(x) => paren_needed(x, ctx, right),
        _ => false,
    }
}

/// Line-level diff between `src` and `canon`; returns hunks (src_start, src_end, canon_lines) using 1-based lines.
pub fn diff_hunks(src: &str, canon: &str) -> Vec<(usize, usize, Vec<String>)> {
    let a: Vec<&str> = src.split('\n').collect();
    let b: Vec<&str> = canon.split('\n').collect();
    let n = a.len();
    let m = b.len();
    if n * m > 4_000_000 {
        return vec![(1, n, b.iter().map(|s| s.to_string()).collect())];
    }
    // LCS table
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }
    let mut hunks = vec![];
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        let (si, sj) = (i, j);
        while (i < n || j < m) && !(i < n && j < m && a[i] == b[j]) {
            if j < m && (i == n || dp[i][j + 1] >= dp[i + 1][j]) {
                j += 1;
            } else {
                i += 1;
            }
        }
        hunks.push((si + 1, i, b[sj..j].iter().map(|s| s.to_string()).collect()));
    }
    hunks
}
