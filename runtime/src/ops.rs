//! Operator semantics: checked Int arithmetic, floored `//` and `%`, ordering, `++`, `?`, fields.
//! Each returns the failure message on error; the caller adds the span and stack.

use crate::value::{Name, Value};
use crate::{OPTION, RESULT};
use std::rc::Rc;

pub type Res = Result<Value, String>;

fn overflow(op: &str) -> String {
    format!("integer overflow in `{}`", op)
}

fn int_op(op: &str, x: i64, y: i64) -> Res {
    let r = match op {
        "+" => x.checked_add(y),
        "-" => x.checked_sub(y),
        "*" => x.checked_mul(y),
        "//" => {
            if y == 0 {
                return Err("division by zero in `div`".into());
            }
            x.checked_div(y).map(|q| if (x % y != 0) && ((x < 0) != (y < 0)) { q - 1 } else { q })
        }
        "%" => {
            if y == 0 {
                return Err("division by zero in `mod`".into());
            }
            x.checked_rem(y).map(|m| if m != 0 && ((m < 0) != (y < 0)) { m + y } else { m })
        }
        _ => None,
    };
    r.map(Value::Int).ok_or_else(|| overflow(op))
}

/// `+ - * / // %` on two Ints or two Floats.
pub fn arith(op: &str, a: Value, b: Value) -> Res {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => int_op(op, x, y),
        (Value::Float(x), Value::Float(y)) => Ok(Value::Float(match op {
            "+" => x + y,
            "-" => x - y,
            "*" => x * y,
            "/" => x / y,
            _ => return Err("bad float op".into()),
        })),
        _ => Err("bad arithmetic operands".into()),
    }
}

pub fn add(a: Value, b: Value) -> Res {
    match (&a, &b) {
        (Value::Int(x), Value::Int(y)) => x.checked_add(*y).map(Value::Int).ok_or_else(|| overflow("+")),
        _ => arith("+", a, b),
    }
}
pub fn sub(a: Value, b: Value) -> Res {
    match (&a, &b) {
        (Value::Int(x), Value::Int(y)) => x.checked_sub(*y).map(Value::Int).ok_or_else(|| overflow("-")),
        _ => arith("-", a, b),
    }
}
pub fn mul(a: Value, b: Value) -> Res {
    arith("*", a, b)
}
pub fn div(a: Value, b: Value) -> Res {
    arith("/", a, b)
}
pub fn idiv(a: Value, b: Value) -> Res {
    arith("//", a, b)
}
pub fn rem(a: Value, b: Value) -> Res {
    arith("%", a, b)
}

/// `< <= > >=`: Floats compare as IEEE numbers (NaN is unordered), everything else by value order.
pub fn order(op: &str, a: &Value, b: &Value) -> bool {
    let o = match (a, b) {
        (Value::Float(x), Value::Float(y)) => x.partial_cmp(y),
        _ => Some(a.cmp(b)),
    };
    match o {
        None => false,
        Some(o) => match op {
            "<" => o.is_lt(),
            "<=" => o.is_le(),
            ">" => o.is_gt(),
            _ => o.is_ge(),
        },
    }
}

pub fn concat(a: Value, b: Value) -> Res {
    match (a, b) {
        (Value::Text(x), Value::Text(y)) => {
            let mut s = String::with_capacity(x.len() + y.len());
            s.push_str(&x);
            s.push_str(&y);
            Ok(Value::Text(Rc::from(s.as_str())))
        }
        (Value::List(x), Value::List(y)) => {
            let mut v = Rc::try_unwrap(x).unwrap_or_else(|x| x.as_ref().clone());
            v.extend(y.iter().cloned());
            Ok(Value::List(Rc::new(v)))
        }
        _ => Err("bad ++".into()),
    }
}

/// Every binary operator but `and`/`or` (which short-circuit and are evaluated by the caller).
pub fn binary(op: &str, a: Value, b: Value) -> Res {
    match op {
        "==" => Ok(Value::Bool(a == b)),
        "!=" => Ok(Value::Bool(a != b)),
        "<" | "<=" | ">" | ">=" => Ok(Value::Bool(order(op, &a, &b))),
        "++" => concat(a, b),
        _ => arith(op, a, b),
    }
}

pub fn neg(v: Value) -> Res {
    match v {
        Value::Int(i) => i.checked_neg().map(Value::Int).ok_or_else(|| "integer overflow in negation".to_string()),
        Value::Float(f) => Ok(Value::Float(-f)),
        _ => Err("bad negation".into()),
    }
}

pub fn not(v: &Value) -> Value {
    Value::Bool(!v.as_bool())
}

/// `x?`: Ok(inner) for ok/some, Err(Ok(v)) to return v from the function, Err(Err(msg)) otherwise.
pub fn try_op(v: Value) -> Result<Value, Result<Value, String>> {
    if let Value::Variant(var) = &v {
        if var.0 == RESULT {
            if var.1 == "ok" {
                return Ok(var.2[0].1.clone());
            }
            return Err(Ok(v));
        }
        if var.0 == OPTION {
            if var.1 == "some" {
                return Ok(var.2[0].1.clone());
            }
            return Err(Ok(v));
        }
    }
    Err(Err("`?` on a value that is not a Result or Option".into()))
}

pub fn field(v: &Value, f: &str) -> Res {
    match v {
        Value::Rec(r) => match r.1.iter().find(|(n, _)| *n == f) {
            Some((_, x)) => Ok(x.clone()),
            None => Err(format!("no field {}", f)),
        },
        _ => Err(format!("no field {} on {}", f, v.show())),
    }
}

/// The items a `for` loop visits.
pub fn items(coll: &Value) -> Result<Vec<Value>, String> {
    Ok(match coll {
        Value::List(xs) => xs.as_ref().clone(),
        Value::Set(xs) => xs.iter().cloned().collect(),
        Value::Map(m) => m.keys().cloned().collect(),
        Value::Text(t) => t.chars().map(|c| Value::text(&c.to_string())).collect(),
        _ => return Err("not iterable".into()),
    })
}

/// The fields of `v` if it is variant `vn` of enum `ep`.
pub fn variant_fields<'a>(v: &'a Value, ep: &str, vn: &str) -> Option<&'a [(Name, Value)]> {
    match v {
        Value::Variant(x) if x.0 == ep && x.1 == vn => Some(&x.2),
        _ => None,
    }
}

pub fn record(path: Name, fields: Vec<(Name, Value)>) -> Value {
    Value::Rec(Rc::new((path, fields)))
}

/// A map literal: entries in source order, a later key replacing an earlier one.
pub fn map_of(entries: Vec<(Value, Value)>) -> Value {
    let mut m = std::collections::BTreeMap::new();
    for (k, v) in entries {
        m.insert(k, v);
    }
    Value::Map(Rc::new(m))
}

#[inline]
pub fn eqv(a: &Value, b: &Value) -> bool {
    a == b
}

/// `x = T(a: v, b: x.b, ...)`: the record in `target` with some fields replaced, in place when
/// `target` holds the only reference to a `T` (otherwise a fresh `T` read field by field).
pub fn update<const N: usize>(target: &mut Value, path: Name, names: &[Name], ups: [(Name, Value); N]) -> Result<(), String> {
    if let Value::Rec(r) = target {
        if r.0 == path && r.1.len() == names.len() && r.1.iter().zip(names.iter()).all(|(f, n)| f.0 == *n) {
            let r = Rc::make_mut(r);
            for (n, v) in ups {
                if let Some(slot) = r.1.iter_mut().find(|(k, _)| *k == n) {
                    slot.1 = v;
                }
            }
            return Ok(());
        }
    }
    let mut ups: Vec<(Name, Value)> = ups.into_iter().collect();
    let mut fields = Vec::with_capacity(names.len());
    for n in names {
        let v = match ups.iter().position(|(k, _)| k == n) {
            Some(i) => ups.swap_remove(i).1,
            None => field(target, n)?,
        };
        fields.push((*n, v));
    }
    *target = record(path, fields);
    Ok(())
}
