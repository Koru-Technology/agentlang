//! Native implementations of std functions. Arguments arrive in declared parameter order;
//! `mut` parameters are modified in place in `a`.

use crate::diag::Span;
use crate::interp::{Exc, Interp};
use crate::value::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

type R<T> = Result<T, Exc>;

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}
fn list(v: Vec<Value>) -> Value {
    Value::List(Rc::new(v))
}
fn texts(v: Vec<String>) -> Value {
    list(v.into_iter().map(|s| Value::text(&s)).collect())
}
fn index_error(i: i64, len: usize) -> Value {
    Value::err(Value::variant("std.list.IndexError", "out_of_range", vec![("index".into(), Value::Int(i)), ("len".into(), Value::Int(len as i64))]))
}
fn parse_error(s: &str) -> Value {
    Value::err(Value::variant("std.text.ParseError", "invalid", vec![("input".into(), Value::text(s))]))
}
fn fs_error(e: &std::io::Error) -> Value {
    let v = match e.kind() {
        std::io::ErrorKind::NotFound => Value::variant("std.fs.Error", "not_found", vec![]),
        std::io::ErrorKind::PermissionDenied => Value::variant("std.fs.Error", "denied", vec![]),
        _ => Value::variant("std.fs.Error", "other", vec![("detail".into(), Value::text(&e.to_string()))]),
    };
    Value::err(v)
}
fn parse_int(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.is_empty() {
        return None;
    }
    let digits = if b[0] == b'-' { &s[1..] } else { s };
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}
fn parse_float(s: &str) -> Option<f64> {
    let t = s.strip_prefix('-').unwrap_or(s);
    if t.is_empty() {
        return None;
    }
    let mut parts = t.splitn(2, '.');
    let a = parts.next().unwrap_or("");
    let b = parts.next();
    if a.is_empty() || !a.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if let Some(b) = b {
        if b.is_empty() || !b.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    s.parse().ok()
}
fn to_int(it: &Interp, f: f64, span: Span) -> R<Value> {
    if !f.is_finite() || f >= 9.223372036854776e18 || f < -9.223372036854776e18 {
        return it.fail(format!("{} does not fit in an Int", crate::printer::fmt_float(f)), span);
    }
    Ok(Value::Int(f as i64))
}
fn html_escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}
fn untrusted_inner(v: &Value) -> Value {
    match v {
        Value::Untrusted(x) => (**x).clone(),
        other => other.clone(),
    }
}

pub fn call(it: &mut Interp, path: &str, a: &mut Vec<Value>, span: Span) -> R<Value> {
    macro_rules! int {
        ($i:expr) => {
            a[$i].as_int()
        };
    }
    macro_rules! flt {
        ($i:expr) => {
            a[$i].as_float()
        };
    }
    macro_rules! txt {
        ($i:expr) => {
            a[$i].as_text().to_string()
        };
    }
    macro_rules! lst {
        ($i:expr) => {
            a[$i].as_list().clone()
        };
    }
    let v = match path {
        // ---- int
        "std.int.to_float" => Value::Float(int!(0) as f64),
        "std.int.to_text" => Value::text(&int!(0).to_string()),
        "std.int.abs" => match int!(0).checked_abs() {
            Some(x) => Value::Int(x),
            None => return it.fail("integer overflow in std.int.abs", span),
        },
        "std.int.min" => Value::Int(int!(0).min(int!(1))),
        "std.int.max" => Value::Int(int!(0).max(int!(1))),
        "std.int.clamp" => {
            let (v, lo, hi) = (int!(0), int!(1), int!(2));
            if lo > hi {
                return it.fail("std.int.clamp: low > high", span);
            }
            Value::Int(v.max(lo).min(hi))
        }
        "std.int.pow" => {
            let (b, e) = (int!(0), int!(1));
            if e < 0 {
                return it.fail("std.int.pow: negative exponent", span);
            }
            let mut r: i64 = 1;
            for _ in 0..e {
                r = match r.checked_mul(b) {
                    Some(x) => x,
                    None => return it.fail("integer overflow in std.int.pow", span),
                };
                if r == 0 || r == 1 && b == 1 {
                    break;
                }
            }
            Value::Int(r)
        }
        "std.int.sign" => Value::Int(int!(0).signum()),
        // ---- float
        "std.float.to_text" => Value::text(&crate::printer::fmt_float(flt!(0))),
        "std.float.floor" => to_int(it, flt!(0).floor(), span)?,
        "std.float.ceil" => to_int(it, flt!(0).ceil(), span)?,
        "std.float.round" => to_int(it, flt!(0).round(), span)?,
        "std.float.truncate" => to_int(it, flt!(0).trunc(), span)?,
        "std.float.round_to" => {
            let d = int!(1);
            if !(0..=15).contains(&d) {
                return it.fail("std.float.round_to: digits must be 0..=15", span);
            }
            let m = 10f64.powi(d as i32);
            Value::Float((flt!(0) * m).round() / m)
        }
        "std.float.abs" => Value::Float(flt!(0).abs()),
        "std.float.sqrt" => {
            if flt!(0) < 0.0 {
                return it.fail("std.float.sqrt of a negative number", span);
            }
            Value::Float(flt!(0).sqrt())
        }
        "std.float.pow" => Value::Float(flt!(0).powf(flt!(1))),
        "std.float.min" => Value::Float(flt!(0).min(flt!(1))),
        "std.float.max" => Value::Float(flt!(0).max(flt!(1))),
        // ---- text
        "std.text.len" => Value::Int(a[0].as_text().chars().count() as i64),
        "std.text.is_empty" => Value::Bool(a[0].as_text().is_empty()),
        "std.text.chars" => list(a[0].as_text().chars().map(|c| Value::text(&c.to_string())).collect()),
        "std.text.split" => {
            let sep = txt!(1);
            if sep.is_empty() {
                return it.fail("std.text.split: sep must not be empty (use std.text.chars)", span);
            }
            texts(a[0].as_text().split(sep.as_str()).map(String::from).collect())
        }
        "std.text.split_whitespace" => texts(a[0].as_text().split_whitespace().map(String::from).collect()),
        "std.text.lines" => texts(a[0].as_text().lines().map(String::from).collect()),
        "std.text.join" => {
            let parts: Vec<String> = a[0].as_list().iter().map(|v| v.as_text().to_string()).collect();
            Value::text(&parts.join(a[1].as_text()))
        }
        "std.text.trim" => Value::text(a[0].as_text().trim()),
        "std.text.lower" => Value::text(&a[0].as_text().to_lowercase()),
        "std.text.upper" => Value::text(&a[0].as_text().to_uppercase()),
        "std.text.contains" => Value::Bool(a[0].as_text().contains(a[1].as_text())),
        "std.text.starts_with" => Value::Bool(a[0].as_text().starts_with(a[1].as_text())),
        "std.text.ends_with" => Value::Bool(a[0].as_text().ends_with(a[1].as_text())),
        "std.text.replace" => {
            if a[1].as_text().is_empty() {
                return it.fail("std.text.replace: from must not be empty", span);
            }
            Value::text(&a[0].as_text().replace(a[1].as_text(), a[2].as_text()))
        }
        "std.text.find" => {
            let s = a[0].as_text();
            Value::opt(s.find(a[1].as_text()).map(|b| Value::Int(s[..b].chars().count() as i64)))
        }
        "std.text.count" => {
            if a[1].as_text().is_empty() {
                return it.fail("std.text.count: part must not be empty", span);
            }
            Value::Int(a[0].as_text().matches(a[1].as_text()).count() as i64)
        }
        "std.text.slice" => {
            let cs = chars(a[0].as_text());
            let n = cs.len() as i64;
            let from = int!(1).clamp(0, n) as usize;
            let to = int!(2).clamp(0, n) as usize;
            if to <= from {
                Value::text("")
            } else {
                Value::text(&cs[from..to].iter().collect::<String>())
            }
        }
        "std.text.char_at" => {
            let i = int!(1);
            if i < 0 {
                Value::none()
            } else {
                Value::opt(a[0].as_text().chars().nth(i as usize).map(|c| Value::text(&c.to_string())))
            }
        }
        "std.text.repeat" => {
            let n = int!(1);
            if n < 0 {
                return it.fail("std.text.repeat: times must be >= 0", span);
            }
            if n as usize * a[0].as_text().len() > 50_000_000 {
                return it.fail("std.text.repeat: result too large", span);
            }
            Value::text(&a[0].as_text().repeat(n as usize))
        }
        "std.text.reverse" => Value::text(&a[0].as_text().chars().rev().collect::<String>()),
        "std.text.pad_left" | "std.text.pad_right" => {
            let s = txt!(0);
            let w = int!(1);
            let fill = chars(a[2].as_text());
            if fill.len() != 1 {
                return it.fail(format!("{}: fill must be exactly one character", path), span);
            }
            let n = s.chars().count() as i64;
            if n >= w {
                Value::text(&s)
            } else {
                let pad: String = std::iter::repeat(fill[0]).take((w - n) as usize).collect();
                if path.ends_with("left") {
                    Value::text(&(pad + &s))
                } else {
                    Value::text(&(s + &pad))
                }
            }
        }
        "std.text.is_digit" => Value::Bool(!a[0].as_text().is_empty() && a[0].as_text().chars().all(|c| c.is_ascii_digit())),
        "std.text.is_alpha" => Value::Bool(!a[0].as_text().is_empty() && a[0].as_text().chars().all(|c| c.is_alphabetic())),
        "std.text.is_alnum" => Value::Bool(!a[0].as_text().is_empty() && a[0].as_text().chars().all(|c| c.is_alphanumeric())),
        "std.text.is_space" => Value::Bool(!a[0].as_text().is_empty() && a[0].as_text().chars().all(|c| c.is_whitespace())),
        "std.text.is_upper" => {
            let s = a[0].as_text();
            Value::Bool(s.chars().any(|c| c.is_alphabetic()) && !s.chars().any(|c| c.is_lowercase()))
        }
        "std.text.is_lower" => {
            let s = a[0].as_text();
            Value::Bool(s.chars().any(|c| c.is_alphabetic()) && !s.chars().any(|c| c.is_uppercase()))
        }
        "std.text.code_point" => {
            let cs = chars(a[0].as_text());
            if cs.len() == 1 {
                Value::some(Value::Int(cs[0] as i64))
            } else {
                Value::none()
            }
        }
        "std.text.from_code_point" => {
            let c = int!(0);
            Value::opt(u32::try_from(c).ok().and_then(char::from_u32).map(|c| Value::text(&c.to_string())))
        }
        "std.text.parse_int" => {
            let s = txt!(0);
            match parse_int(&s) {
                Some(i) => Value::ok(Value::Int(i)),
                None => parse_error(&s),
            }
        }
        "std.text.parse_float" => {
            let s = txt!(0);
            match parse_float(&s) {
                Some(f) => Value::ok(Value::Float(f)),
                None => parse_error(&s),
            }
        }
        // ---- list
        "std.list.len" => Value::Int(a[0].as_list().len() as i64),
        "std.list.is_empty" => Value::Bool(a[0].as_list().is_empty()),
        "std.list.get" => {
            let i = int!(1);
            let xs = a[0].as_list();
            Value::opt(if i >= 0 { xs.get(i as usize).cloned() } else { None })
        }
        "std.list.first" => Value::opt(a[0].as_list().first().cloned()),
        "std.list.last" => Value::opt(a[0].as_list().last().cloned()),
        "std.list.push" => {
            let x = a[1].clone();
            if let Value::List(l) = &mut a[0] {
                Rc::make_mut(l).push(x);
            }
            Value::Unit
        }
        "std.list.pop" => {
            if let Value::List(l) = &mut a[0] {
                Value::opt(Rc::make_mut(l).pop())
            } else {
                Value::none()
            }
        }
        "std.list.set_at" => {
            let i = int!(1);
            let x = a[2].clone();
            if let Value::List(l) = &mut a[0] {
                let len = l.len();
                if i < 0 || i as usize >= len {
                    return it.fail(format!("index {} out of range for a list of length {}", i, len), span);
                }
                Rc::make_mut(l)[i as usize] = x;
            }
            Value::Unit
        }
        "std.list.set" => {
            let i = int!(1);
            let x = a[2].clone();
            if let Value::List(l) = &mut a[0] {
                let len = l.len();
                if i < 0 || i as usize >= len {
                    index_error(i, len)
                } else {
                    Rc::make_mut(l)[i as usize] = x;
                    Value::ok(Value::Unit)
                }
            } else {
                Value::Unit
            }
        }
        "std.list.insert_at" => {
            let i = int!(1);
            let x = a[2].clone();
            if let Value::List(l) = &mut a[0] {
                let len = l.len();
                if i < 0 || i as usize > len {
                    index_error(i, len)
                } else {
                    Rc::make_mut(l).insert(i as usize, x);
                    Value::ok(Value::Unit)
                }
            } else {
                Value::Unit
            }
        }
        "std.list.remove_at" => {
            let i = int!(1);
            if let Value::List(l) = &mut a[0] {
                if i < 0 || i as usize >= l.len() {
                    Value::none()
                } else {
                    Value::some(Rc::make_mut(l).remove(i as usize))
                }
            } else {
                Value::none()
            }
        }
        "std.list.contains" => Value::Bool(a[0].as_list().contains(&a[1])),
        "std.list.index_of" => Value::opt(a[0].as_list().iter().position(|x| *x == a[1]).map(|i| Value::Int(i as i64))),
        "std.list.slice" => {
            let xs = a[0].as_list();
            let n = xs.len() as i64;
            let from = int!(1).clamp(0, n) as usize;
            let to = int!(2).clamp(0, n) as usize;
            list(if to <= from { vec![] } else { xs[from..to].to_vec() })
        }
        "std.list.reverse" => list(a[0].as_list().iter().rev().cloned().collect()),
        "std.list.sort" => {
            let mut v = a[0].as_list().as_ref().clone();
            v.sort();
            list(v)
        }
        "std.list.sort_by" => {
            let xs = lst!(0);
            let f = a[1].clone();
            let mut keyed = vec![];
            for (i, x) in xs.iter().enumerate() {
                let k = it.apply(&f, vec![x.clone()], span)?;
                keyed.push((k, i, x.clone()));
            }
            keyed.sort_by(|p, q| p.0.cmp(&q.0).then(p.1.cmp(&q.1)));
            list(keyed.into_iter().map(|t| t.2).collect())
        }
        "std.list.map" => {
            let xs = lst!(0);
            let f = a[1].clone();
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter() {
                out.push(it.apply(&f, vec![x.clone()], span)?);
            }
            list(out)
        }
        "std.list.filter" => {
            let xs = lst!(0);
            let f = a[1].clone();
            let mut out = vec![];
            for x in xs.iter() {
                if it.apply(&f, vec![x.clone()], span)?.as_bool() {
                    out.push(x.clone());
                }
            }
            list(out)
        }
        "std.list.fold" => {
            let xs = lst!(0);
            let mut acc = a[1].clone();
            let f = a[2].clone();
            for x in xs.iter() {
                acc = it.apply(&f, vec![acc, x.clone()], span)?;
            }
            acc
        }
        "std.list.any" | "std.list.all" | "std.list.count" => {
            let xs = lst!(0);
            let f = a[1].clone();
            let mut n = 0i64;
            for x in xs.iter() {
                let b = it.apply(&f, vec![x.clone()], span)?.as_bool();
                if b {
                    n += 1;
                    if path == "std.list.any" {
                        return Ok(Value::Bool(true));
                    }
                } else if path == "std.list.all" {
                    return Ok(Value::Bool(false));
                }
            }
            match path {
                "std.list.any" => Value::Bool(false),
                "std.list.all" => Value::Bool(true),
                _ => Value::Int(n),
            }
        }
        "std.list.sum_int" => {
            let mut s: i64 = 0;
            for x in a[0].as_list().iter() {
                s = match s.checked_add(x.as_int()) {
                    Some(v) => v,
                    None => return it.fail("integer overflow in std.list.sum_int", span),
                };
            }
            Value::Int(s)
        }
        "std.list.sum_float" => Value::Float(a[0].as_list().iter().map(|x| x.as_float()).sum()),
        "std.list.min_int" => Value::opt(a[0].as_list().iter().map(|x| x.as_int()).min().map(Value::Int)),
        "std.list.max_int" => Value::opt(a[0].as_list().iter().map(|x| x.as_int()).max().map(Value::Int)),
        "std.list.min_float" => Value::opt(a[0].as_list().iter().map(|x| x.as_float()).reduce(f64::min).map(Value::Float)),
        "std.list.max_float" => Value::opt(a[0].as_list().iter().map(|x| x.as_float()).reduce(f64::max).map(Value::Float)),
        "std.list.enumerate" => list(
            a[0].as_list()
                .iter()
                .enumerate()
                .map(|(i, x)| Value::Rec(Rc::new(("std.list.Indexed".into(), vec![("index".into(), Value::Int(i as i64)), ("value".into(), x.clone())]))))
                .collect(),
        ),
        "std.list.repeat" => {
            let n = int!(1);
            if n < 0 {
                return it.fail("std.list.repeat: times must be >= 0", span);
            }
            if n > 10_000_000 {
                return it.fail("std.list.repeat: too large", span);
            }
            list(vec![a[0].clone(); n as usize])
        }
        "std.list.range" => {
            let (f, t) = (int!(0), int!(1));
            if t.saturating_sub(f) > 10_000_000 {
                return it.fail("std.list.range: too large", span);
            }
            list((f..t.max(f)).map(Value::Int).collect())
        }
        "std.list.unique" => {
            let mut seen = BTreeSet::new();
            let mut out = vec![];
            for x in a[0].as_list().iter() {
                if seen.insert(x.clone()) {
                    out.push(x.clone());
                }
            }
            list(out)
        }
        "std.list.flatten" => {
            let mut out = vec![];
            for x in a[0].as_list().iter() {
                out.extend(x.as_list().iter().cloned());
            }
            list(out)
        }
        // ---- map
        "std.map.new" => Value::Map(Rc::new(BTreeMap::new())),
        "std.map.len" => match &a[0] {
            Value::Map(m) => Value::Int(m.len() as i64),
            _ => Value::Int(0),
        },
        "std.map.get" | "std.map.get_or" | "std.map.contains_key" => {
            let m = match &a[0] {
                Value::Map(m) => m.clone(),
                _ => Rc::new(BTreeMap::new()),
            };
            let got = m.get(&a[1]).cloned();
            match path {
                "std.map.get" => Value::opt(got),
                "std.map.get_or" => got.unwrap_or_else(|| a[2].clone()),
                _ => Value::Bool(got.is_some()),
            }
        }
        "std.map.insert" => {
            let (k, v) = (a[1].clone(), a[2].clone());
            if let Value::Map(m) = &mut a[0] {
                Rc::make_mut(m).insert(k, v);
            }
            Value::Unit
        }
        "std.map.remove" => {
            let k = a[1].clone();
            if let Value::Map(m) = &mut a[0] {
                Rc::make_mut(m).remove(&k);
            }
            Value::Unit
        }
        "std.map.keys" | "std.map.values" | "std.map.entries" => {
            let m = match &a[0] {
                Value::Map(m) => m.clone(),
                _ => Rc::new(BTreeMap::new()),
            };
            match path {
                "std.map.keys" => list(m.keys().cloned().collect()),
                "std.map.values" => list(m.values().cloned().collect()),
                _ => list(
                    m.iter()
                        .map(|(k, v)| Value::Rec(Rc::new(("std.map.Entry".into(), vec![("key".into(), k.clone()), ("value".into(), v.clone())]))))
                        .collect(),
                ),
            }
        }
        // ---- set
        "std.set.new" => Value::Set(Rc::new(BTreeSet::new())),
        "std.set.from_list" => Value::Set(Rc::new(a[0].as_list().iter().cloned().collect())),
        "std.set.to_list" | "std.set.len" | "std.set.contains" => {
            let s = match &a[0] {
                Value::Set(s) => s.clone(),
                _ => Rc::new(BTreeSet::new()),
            };
            match path {
                "std.set.to_list" => list(s.iter().cloned().collect()),
                "std.set.len" => Value::Int(s.len() as i64),
                _ => Value::Bool(s.contains(&a[1])),
            }
        }
        "std.set.insert" | "std.set.remove" => {
            let x = a[1].clone();
            if let Value::Set(s) = &mut a[0] {
                if path.ends_with("insert") {
                    Rc::make_mut(s).insert(x);
                } else {
                    Rc::make_mut(s).remove(&x);
                }
            }
            Value::Unit
        }
        "std.set.union" | "std.set.intersection" | "std.set.difference" => {
            let (x, y) = match (&a[0], &a[1]) {
                (Value::Set(x), Value::Set(y)) => (x.clone(), y.clone()),
                _ => return it.fail("bad set", span),
            };
            let r: BTreeSet<Value> = match path {
                "std.set.union" => x.union(&y).cloned().collect(),
                "std.set.intersection" => x.intersection(&y).cloned().collect(),
                _ => x.difference(&y).cloned().collect(),
            };
            Value::Set(Rc::new(r))
        }
        // ---- option / result
        "std.result.err_text" => match &a[0] {
            Value::Variant(v) if v.1 == "err" => {
                let e = v.2.first().map(|x| x.1.clone()).unwrap_or(Value::Unit);
                let msg = match &e {
                    Value::Text(t) => t.to_string(),
                    Value::Variant(ev) if ev.0 == "std.text.ParseError" => format!("not a number: {}", ev.2.first().map(|x| x.1.show()).unwrap_or_default()),
                    other => other.show(),
                };
                Value::err(Value::text(&msg))
            }
            other => other.clone(),
        },
        "std.option.unwrap" | "std.result.unwrap" => match &a[0] {
            Value::Variant(v) if v.1 == "some" || v.1 == "ok" => v.2[0].1.clone(),
            Value::Variant(v) if v.1 == "err" => return it.fail(format!("unwrap of err({})", v.2.first().map(|x| x.1.show()).unwrap_or_default()), span),
            _ => return it.fail("unwrap of none", span),
        },
        "std.option.is_some" | "std.option.is_none" | "std.option.unwrap_or" | "std.result.is_ok" | "std.result.is_err" | "std.result.unwrap_or" => {
            let (tag, inner) = match &a[0] {
                Value::Variant(v) => (v.1.clone(), v.2.first().map(|x| x.1.clone())),
                _ => return it.fail("bad option/result", span),
            };
            match path {
                "std.option.is_some" => Value::Bool(tag == "some"),
                "std.option.is_none" => Value::Bool(tag == "none"),
                "std.result.is_ok" => Value::Bool(tag == "ok"),
                "std.result.is_err" => Value::Bool(tag == "err"),
                _ => {
                    if tag == "some" || tag == "ok" {
                        inner.unwrap()
                    } else {
                        a[1].clone()
                    }
                }
            }
        }
        // ---- effects
        "std.io.print" => {
            it.need("log", span)?;
            let s = txt!(0);
            if it.caps.test_mode {
                it.out.push(s);
            } else {
                println!("{}", s);
            }
            Value::Unit
        }
        "std.fs.read_text" | "std.fs.exists" => {
            it.need("fs.read", span)?;
            let p = it.root.join(txt!(0));
            if path.ends_with("exists") {
                Value::Bool(p.exists())
            } else {
                match std::fs::read_to_string(&p) {
                    Ok(s) => Value::ok(Value::Untrusted(Rc::new(Value::text(&s)))),
                    Err(e) => fs_error(&e),
                }
            }
        }
        "std.fs.write_text" | "std.fs.delete" => {
            let label = if path.ends_with("delete") { "fs.delete" } else { "fs.write" };
            it.need(label, span)?;
            if it.caps.test_mode {
                return it.fail(format!("{} is not available while running examples and tests (hermetic test runs)", path), span);
            }
            let p = it.root.join(txt!(0));
            let r = if label == "fs.delete" { std::fs::remove_file(&p) } else { std::fs::write(&p, a[1].as_text()) };
            match r {
                Ok(()) => Value::ok(Value::Unit),
                Err(e) => fs_error(&e),
            }
        }
        "std.clock.now_ms" => {
            it.need("clock", span)?;
            if it.caps.test_mode {
                Value::Int(0)
            } else {
                Value::Int(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0))
            }
        }
        "std.random.int" => {
            it.need("random", span)?;
            let (lo, hi) = (int!(0), int!(1));
            if hi <= lo {
                return it.fail("std.random.int: high must be greater than low", span);
            }
            let r = it.next_rand();
            Value::Int(lo + (r % ((hi - lo) as u64)) as i64)
        }
        "std.env.get" => {
            it.need("env", span)?;
            if it.caps.test_mode {
                Value::none()
            } else {
                Value::opt(std::env::var(a[0].as_text()).ok().map(|s| Value::Untrusted(Rc::new(Value::text(&s)))))
            }
        }
        "std.env.args" => {
            it.need("env", span)?;
            list(it.test_args.iter().map(|s| Value::Untrusted(Rc::new(Value::text(s)))).collect())
        }
        // ---- taint
        "std.taint.parse_int" => {
            let s = untrusted_inner(&a[0]);
            let s = s.as_text().to_string();
            match parse_int(&s) {
                Some(i) => Value::ok(Value::Int(i)),
                None => parse_error(&s),
            }
        }
        "std.taint.parse_float" => {
            let s = untrusted_inner(&a[0]);
            let s = s.as_text().to_string();
            match parse_float(&s) {
                Some(f) => Value::ok(Value::Float(f)),
                None => parse_error(&s),
            }
        }
        "std.taint.validate_chars" => {
            let s = untrusted_inner(&a[0]);
            let s = s.as_text().to_string();
            let allowed = txt!(1);
            if s.chars().all(|c| allowed.contains(c)) {
                Value::some(Value::text(&s))
            } else {
                Value::none()
            }
        }
        "std.taint.trust_unchecked" => untrusted_inner(&a[0]),
        "std.taint.map" => {
            let inner = untrusted_inner(&a[0]);
            let f = a[1].clone();
            let r = it.apply(&f, vec![inner], span)?;
            Value::Untrusted(Rc::new(r))
        }
        "std.taint.test_input" => Value::Untrusted(Rc::new(a[0].clone())),
        // ---- html
        "std.html.escape" => Value::Html(Rc::from(html_escape(a[0].as_text()).as_str())),
        "std.html.escape_untrusted" => {
            let s = untrusted_inner(&a[0]);
            Value::Html(Rc::from(html_escape(s.as_text()).as_str()))
        }
        "std.html.raw" => Value::Html(Rc::from(a[0].as_text())),
        "std.html.element" => {
            let tag = txt!(0);
            Value::Html(Rc::from(format!("<{}>{}</{}>", tag, a[1].as_text(), tag).as_str()))
        }
        "std.html.concat" => {
            let s: String = a[0].as_list().iter().map(|x| x.as_text().to_string()).collect();
            Value::Html(Rc::from(s.as_str()))
        }
        "std.html.render" => Value::text(a[0].as_text()),
        _ => return it.fail(format!("std function {} has no native implementation", path), span),
    };
    Ok(v)
}
