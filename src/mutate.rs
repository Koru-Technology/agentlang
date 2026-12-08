//! Mutation testing for `agentlang verify` (S18): flip operators and literals one at a time, rerun the
//! examples, tests and properties, and report mutants that no test kills.

use crate::ast::*;

/// Mutation sites in one function body, in a fixed traversal order.
pub struct Mutator {
    pub target: usize,
    pub count: usize,
    pub applied: Option<(u32, String)>,
}

fn swap(op: BinOp) -> Option<BinOp> {
    use BinOp::*;
    Some(match op {
        Add => Sub,
        Sub => Add,
        Mul => Add,
        Div => Mul,
        IntDiv => Mul,
        Mod => IntDiv,
        Lt => Le,
        Le => Lt,
        Gt => Ge,
        Ge => Gt,
        Eq => Ne,
        Ne => Eq,
        And => Or,
        Or => And,
        Concat => return None,
    })
}

impl Mutator {
    fn site(&mut self) -> bool {
        let hit = self.count == self.target;
        self.count += 1;
        hit
    }

    pub fn expr(&mut self, e: &mut Expr) {
        let line = e.span.line;
        match &mut e.kind {
            ExprKind::Binary(op, l, r) => {
                if let Some(new) = swap(*op) {
                    if self.site() {
                        self.applied = Some((line, format!("`{}` -> `{}`", op.text(), new.text())));
                        *op = new;
                    }
                }
                self.expr(l);
                self.expr(r);
            }
            ExprKind::Int(i) => {
                if self.site() {
                    self.applied = Some((line, format!("{} -> {}", i, *i + 1)));
                    *i += 1;
                }
            }
            ExprKind::Bool(b) => {
                if self.site() {
                    self.applied = Some((line, format!("{} -> {}", b, !*b)));
                    *b = !*b;
                }
            }
            ExprKind::Not(x) => {
                if self.site() {
                    self.applied = Some((line, "removed `not`".into()));
                    let inner = std::mem::replace(&mut **x, Expr::synth(ExprKind::Bool(true), e.span));
                    *e = inner;
                    return;
                }
                self.expr(x);
            }
            ExprKind::Neg(x) | ExprKind::Paren(x) | ExprKind::Try(x) | ExprKind::Field(x, _) | ExprKind::Old(x) => self.expr(x),
            ExprKind::Call { args, .. } => {
                for a in args {
                    self.expr(&mut a.value);
                }
            }
            ExprKind::List(xs) => {
                for x in xs {
                    self.expr(x);
                }
            }
            ExprKind::Map(xs) => {
                for (k, v) in xs {
                    self.expr(k);
                    self.expr(v);
                }
            }
            ExprKind::Closure { body, .. } => self.expr(body),
            ExprKind::Cond(c, a, b) => {
                self.expr(c);
                self.expr(a);
                self.expr(b);
            }
            _ => {}
        }
    }

    pub fn block(&mut self, stmts: &mut [Stmt]) {
        for s in stmts {
            match &mut s.kind {
                StmtKind::Let { value, .. } | StmtKind::Assign { value, .. } => self.expr(value),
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
                        self.block(&mut a.body);
                    }
                    if let Some((b, _)) = else_body {
                        self.block(b);
                    }
                }
                StmtKind::For { iter, body, .. } => {
                    match iter {
                        ForIter::Expr(e) => self.expr(e),
                        ForIter::Range { lo, hi, inclusive } => {
                            if self.site() {
                                self.applied = Some((s.span.line, format!("range `{}` -> `{}`", if *inclusive { "..=" } else { "..<" }, if *inclusive { "..<" } else { "..=" })));
                                *inclusive = !*inclusive;
                            }
                            self.expr(lo);
                            self.expr(hi);
                        }
                    }
                    self.block(body);
                }
                StmtKind::While { cond, body, .. } => {
                    self.expr(cond);
                    self.block(body);
                }
                StmtKind::Return(Some(e)) | StmtKind::Expr(e) | StmtKind::Debug(e) => self.expr(e),
                StmtKind::Ignore { value, .. } => self.expr(value),
                _ => {}
            }
        }
    }
}

pub fn count_sites(f: &FnDecl) -> usize {
    let mut m = Mutator { target: usize::MAX, count: 0, applied: None };
    let mut body = f.body.clone();
    m.block(&mut body);
    m.count
}

pub fn mutant(f: &FnDecl, k: usize) -> (FnDecl, Option<(u32, String)>) {
    let mut g = f.clone();
    let mut m = Mutator { target: k, count: 0, applied: None };
    m.block(&mut g.body);
    (g, m.applied)
}
