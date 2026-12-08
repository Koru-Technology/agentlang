//! Apply the checker's elaboration to the AST: the loose source becomes the strict program that
//! runs, and the text `agentlang fix` writes back (fully qualified names, named arguments, explicit
//! types and effects, `++`, `let` for never-reassigned locals).

use crate::ast::*;
use crate::check::Elaboration;

pub fn apply_module(m: &mut Module, el: &Elaboration) {
    let mpath = m.path.clone();
    for it in m.items.iter_mut() {
        match it {
            Item::Fn(f) => {
                for l in f.requires.iter_mut().chain(f.ensures.iter_mut()).chain(f.examples.iter_mut()) {
                    expr(&mut l.value, el);
                }
                block(&mut f.body, el);
                if f.effects_inferred {
                    if let Some(e) = el.fn_effects.get(&format!("{}.{}", mpath, f.name)) {
                        f.effects = e.clone();
                    }
                }
            }
            Item::Type(t) => {
                for inv in t.invariants.iter_mut() {
                    expr(&mut inv.value, el);
                }
            }
            Item::Const(c) => expr(&mut c.value, el),
            Item::Test(t) => {
                for l in t.lines.iter_mut() {
                    match l {
                        TestLine::Let { ty, value, .. } => {
                            if ty.is_none() {
                                *ty = el.let_types.get(&value.id).cloned();
                            }
                            expr(value, el);
                        }
                        TestLine::Expect { expr: e, .. } => expr(e, el),
                    }
                }
            }
            Item::Enum(_) => {}
        }
    }
}

fn block(stmts: &mut [Stmt], el: &Elaboration) {
    for s in stmts.iter_mut() {
        match &mut s.kind {
            StmtKind::Let { ty, value, mutable, .. } => {
                if ty.is_none() {
                    *ty = el.let_types.get(&value.id).cloned();
                }
                if *mutable && el.var_to_let.contains(&value.id) {
                    *mutable = false;
                }
                expr(value, el);
            }
            StmtKind::Assign { value, .. } => expr(value, el),
            StmtKind::If { arms, else_body } => {
                for (c, b, _) in arms.iter_mut() {
                    expr(c, el);
                    block(b, el);
                }
                if let Some((b, _)) = else_body {
                    block(b, el);
                }
            }
            StmtKind::Match { scrutinee, arms, else_body } => {
                let rest = el.match_else.get(&scrutinee.id).cloned();
                expr(scrutinee, el);
                for a in arms.iter_mut() {
                    block(&mut a.body, el);
                }
                if let Some((b, _)) = else_body {
                    block(b, el);
                }
                // `case _:` on an enum becomes one arm per remaining variant
                if let (Some(rest), Some((b, sp))) = (rest, else_body.clone()) {
                    for (path, fields) in rest {
                        let fs = fields.into_iter().map(|f| (f, "_".to_string(), sp)).collect();
                        arms.push(Arm { pattern: Pattern::Variant { path, fields: fs, span: sp }, body: b.clone(), span: sp });
                    }
                    *else_body = None;
                }
            }
            StmtKind::For { ty, iter, body, .. } => {
                match iter {
                    ForIter::Expr(e) => {
                        if ty.is_none() {
                            *ty = el.for_types.get(&e.id).cloned();
                        }
                        expr(e, el);
                    }
                    ForIter::Range { lo, hi, .. } => {
                        expr(lo, el);
                        expr(hi, el);
                    }
                }
                block(body, el);
            }
            StmtKind::While { cond, bound, body } => {
                expr(cond, el);
                expr(bound, el);
                block(body, el);
            }
            StmtKind::Return(Some(e)) | StmtKind::Expr(e) | StmtKind::Debug(e) => expr(e, el),
            StmtKind::Ignore { value, .. } => expr(value, el),
            StmtKind::Return(None) | StmtKind::Fail(_) | StmtKind::Todo | StmtKind::Pass | StmtKind::Break | StmtKind::Continue => {}
        }
    }
}

fn expr(e: &mut Expr, el: &Elaboration) {
    if let ExprKind::Closure { params, ret, effects, .. } = &mut e.kind {
        if let Some((ps, r, ef)) = el.closures.get(&e.id) {
            for (p, t) in params.iter_mut().zip(ps.iter()) {
                if p.ty.is_none() {
                    p.ty = Some(t.clone());
                }
            }
            if ret.is_none() {
                *ret = Some(r.clone());
            }
            if effects.is_none() {
                *effects = Some(ef.clone());
            }
        }
    }
    if e.id != 0 {
        if let Some(r) = el.rewrites.get(&e.id) {
            let span = e.span;
            *e = r.clone();
            e.span = span;
        }
    }
    match &mut e.kind {
        ExprKind::List(xs) => xs.iter_mut().for_each(|x| expr(x, el)),
        ExprKind::Map(xs) => {
            for (k, v) in xs {
                expr(k, el);
                expr(v, el);
            }
        }
        ExprKind::Field(b, _) => expr(b, el),
        ExprKind::Call { callee, args } => {
            expr(callee, el);
            for a in args {
                expr(&mut a.value, el);
            }
        }
        ExprKind::Binary(_, l, r) | ExprKind::Index(l, r) => {
            expr(l, el);
            expr(r, el);
        }
        ExprKind::Cond(c, a, b) => {
            expr(c, el);
            expr(a, el);
            expr(b, el);
        }
        ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Try(x) | ExprKind::Paren(x) | ExprKind::Old(x) => expr(x, el),
        ExprKind::Closure { body, .. } => expr(body, el),
        ExprKind::Path(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Text(_) | ExprKind::Bool(_) | ExprKind::Result => {}
    }
}
