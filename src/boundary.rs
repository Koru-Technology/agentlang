//! Boundary inputs: run every public pure function on edge-case arguments (empty text and lists,
//! zero, negative numbers, `none`, malformed numerals...) and report crashes and contract
//! violations with the input that caused them. This is the cheap, automatic version of the edge
//! cases hidden tests tend to probe.

use crate::ast::*;
use crate::check::{self, Globals};
use crate::diag::{Diag, Span};
use crate::interp::{subst, Caps, Exc, Interp};
use crate::types::{Ty, OPTION};
use crate::value::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

const MAX_CASES: usize = 40;

pub fn values(g: &Globals, t: &Ty, depth: u32, invariant_types: &BTreeSet<String>) -> Option<Vec<Value>> {
    if depth > 3 {
        return None;
    }
    let sub = |t: &Ty| values(g, t, depth + 1, invariant_types);
    Some(match t {
        Ty::Int => vec![Value::Int(0), Value::Int(1), Value::Int(-1), Value::Int(2), Value::Int(100), Value::Int(-100)],
        Ty::Float => vec![Value::Float(0.0), Value::Float(1.0), Value::Float(-1.0), Value::Float(0.5)],
        Ty::Bool => vec![Value::Bool(false), Value::Bool(true)],
        Ty::Text => ["", "a", " ", "0", "-1", "1.", ".5", "a,b", "  x  ", "A b", "abc:"].iter().map(|s| Value::text(s)).collect(),
        Ty::Unit => vec![Value::Unit],
        Ty::List(e) => {
            let es = sub(e)?;
            let mut v = vec![Value::List(Rc::new(vec![])), Value::List(Rc::new(vec![es[0].clone()]))];
            if es.len() > 1 {
                v.push(Value::List(Rc::new(vec![es[1].clone(), es[0].clone()])));
                v.push(Value::List(Rc::new(vec![es[1].clone(), es[1].clone()])));
            }
            v
        }
        Ty::Set(e) => {
            let es = sub(e)?;
            vec![Value::Set(Rc::new(BTreeSet::new())), Value::Set(Rc::new(es.iter().take(2).cloned().collect()))]
        }
        Ty::Map(k, v) => {
            let ks = sub(k)?;
            let vs = sub(v)?;
            let mut one = BTreeMap::new();
            one.insert(ks[0].clone(), vs[0].clone());
            vec![Value::Map(Rc::new(BTreeMap::new())), Value::Map(Rc::new(one))]
        }
        Ty::Untrusted(x) => sub(x)?.into_iter().map(|v| Value::Untrusted(Rc::new(v))).collect(),
        Ty::Named(p, args) => {
            if invariant_types.contains(p) {
                return None;
            }
            if let Some(rec) = g.records.get(p) {
                if rec.opaque {
                    return None;
                }
                let map: HashMap<String, Ty> = rec.tparams.iter().cloned().zip(args.iter().cloned()).collect();
                let mut cols = vec![];
                for (n, ft) in &rec.fields {
                    cols.push((n.clone(), sub(&subst(ft, &map))?));
                }
                // all-first, all-second, then each field varied alone
                let mut out = vec![];
                for pick in 0..2 {
                    out.push(Value::Rec(Rc::new((crate::value::intern(p), cols.iter().map(|(n, vs)| (crate::value::intern(n), vs[pick.min(vs.len() - 1)].clone())).collect()))));
                }
                for (i, (_, vs)) in cols.iter().enumerate() {
                    for v in vs.iter().skip(2).take(2) {
                        out.push(Value::Rec(Rc::new((
                            crate::value::intern(p),
                            cols.iter().enumerate().map(|(j, (n, ws))| (crate::value::intern(n), if i == j { v.clone() } else { ws[0].clone() })).collect(),
                        ))));
                    }
                }
                out
            } else if let Some(en) = g.enums.get(p) {
                let map: HashMap<String, Ty> = en.tparams.iter().cloned().zip(args.iter().cloned()).collect();
                let mut out = vec![];
                for (vn, fs) in &en.variants {
                    let mut cols = vec![];
                    for (n, ft) in fs {
                        cols.push((n.clone(), sub(&subst(ft, &map))?));
                    }
                    let reps = cols.iter().map(|(_, vs)| vs.len()).max().unwrap_or(1).min(if p == OPTION { 4 } else { 2 });
                    for k in 0..reps {
                        out.push(Value::variant(p, vn, cols.iter().map(|(n, vs)| (crate::value::intern(n), vs[k.min(vs.len() - 1)].clone())).collect()));
                    }
                }
                out
            } else {
                return None;
            }
        }
        _ => return None,
    })
}

pub fn check(g: &Globals, modules: &[&Module], root: &Path) -> Vec<Diag> {
    let mut out = vec![];
    let invariant_types: BTreeSet<String> = modules
        .iter()
        .flat_map(|m| m.items.iter().filter_map(move |it| if let Item::Type(t) = it { if t.invariants.is_empty() { None } else { Some(format!("{}.{}", m.path, t.name)) } } else { None }))
        .collect();
    let mut it = Interp::new(g, modules, Caps { test_mode: true, granted: None }, root.to_path_buf());
    for m in modules {
        for item in &m.items {
            let f = match item {
                Item::Fn(f) => f,
                _ => continue,
            };
            let path = format!("{}.{}", m.path, f.name);
            if !f.public || !f.tparams.is_empty() || check::body_has_todo(&f.body) || f.allows.iter().any(|a| a.rule == "boundary") {
                continue;
            }
            let fi = match g.fns.get(&path) {
                Some(fi) => fi,
                None => continue,
            };
            if !fi.effects.is_empty() || fi.params.is_empty() {
                continue;
            }
            let mut cols = vec![];
            let mut ok = true;
            for (n, t, is_mut) in &fi.params {
                if *is_mut {
                    ok = false;
                    break;
                }
                match values(g, t, 0, &invariant_types) {
                    Some(vs) if !vs.is_empty() => cols.push((n.clone(), vs)),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            // base case, then each parameter varied alone
            let mut cases: Vec<Vec<(String, Value)>> = vec![cols.iter().map(|(n, vs)| (n.clone(), vs[0].clone())).collect()];
            for (i, (_, vs)) in cols.iter().enumerate() {
                for v in vs.iter().skip(1) {
                    let mut c = cases[0].clone();
                    c[i].1 = v.clone();
                    cases.push(c);
                }
            }
            cases.truncate(MAX_CASES);
            let mut crash: Option<(String, String, Span, String)> = None;
            let mut fails: Option<(String, String)> = None;
            for c in &cases {
                it.reset_env();
                it.fuel = 300_000;
                let shown = c.iter().map(|(n, v)| format!("{}: {}", n, v.show())).collect::<Vec<_>>().join(", ");
                match it.call_function(&path, c.clone(), f.span) {
                    Ok(_) | Err(Exc::Prop(_)) => {}
                    Err(Exc::Fail(e)) => {
                        let own_pre = e.msg.starts_with("precondition failed") && (e.func.is_empty() || e.func == path) && e.trace.len() <= 1;
                        if own_pre || e.msg.starts_with("step budget") || e.msg.starts_with("time budget") {
                            continue;
                        }
                        if e.msg.starts_with("fail:") {
                            if fails.is_none() {
                                fails = Some((shown, e.msg.clone()));
                            }
                            continue;
                        }
                        crash = Some((shown, e.msg.clone(), e.span, e.func.clone()));
                        break;
                    }
                }
            }
            if let Some((shown, msg, sp, func)) = crash {
                let mut d = Diag::error("E-BOUNDARY", f.span, format!("{}({}) crashes: {}", path, shown, msg))
                    .in_file(&m.file)
                    .symbol(path.clone());
                if !func.is_empty() && func != path {
                    d = d.note(format!("failure inside {} at line {}", func, sp.line));
                } else {
                    d = d.note(format!("at line {}", sp.line));
                }
                out.push(d);
            } else if let Some((shown, msg)) = fails {
                out.push(
                    Diag::warning("W-BOUNDARY-FAIL", f.span, format!("{}({}) stops with `{}`", path, shown, msg))
                        .in_file(&m.file)
                        .symbol(path.clone())
                        .note("intended? a caller cannot recover from `fail`; return an Option/Result, or add a `requires` line for inputs that cannot happen"),
                );
            }
        }
    }
    out
}
