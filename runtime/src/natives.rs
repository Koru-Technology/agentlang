//! Native implementations of std functions. Arguments arrive in declared parameter order;
//! `mut` parameters are modified in place in `a`.

use crate::value::Value;
use crate::{Exc, Host, Span};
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
fn to_int<H: Host>(it: &H, f: f64, span: Span) -> R<Value> {
    if !f.is_finite() || f >= 9.223372036854776e18 || f < -9.223372036854776e18 {
        return it.fail(format!("{} does not fit in an Int", crate::fmt::fmt_float(f)), span);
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


/// A number for each std function, so compiled programs dispatch without comparing names.
#[allow(non_upper_case_globals)]
pub mod ids {
    pub const std__int__to_float: u16 = 0;
    pub const std__int__to_text: u16 = 1;
    pub const std__int__abs: u16 = 2;
    pub const std__int__min: u16 = 3;
    pub const std__int__max: u16 = 4;
    pub const std__int__clamp: u16 = 5;
    pub const std__int__pow: u16 = 6;
    pub const std__int__sign: u16 = 7;
    pub const std__bool__to_text: u16 = 8;
    pub const std__float__to_text: u16 = 9;
    pub const std__float__floor: u16 = 10;
    pub const std__float__ceil: u16 = 11;
    pub const std__float__round: u16 = 12;
    pub const std__float__truncate: u16 = 13;
    pub const std__float__round_to: u16 = 14;
    pub const std__float__abs: u16 = 15;
    pub const std__float__sqrt: u16 = 16;
    pub const std__float__pow: u16 = 17;
    pub const std__float__min: u16 = 18;
    pub const std__float__max: u16 = 19;
    pub const std__text__len: u16 = 20;
    pub const std__text__is_empty: u16 = 21;
    pub const std__text__chars: u16 = 22;
    pub const std__text__split: u16 = 23;
    pub const std__text__split_whitespace: u16 = 24;
    pub const std__text__lines: u16 = 25;
    pub const std__text__join: u16 = 26;
    pub const std__text__trim: u16 = 27;
    pub const std__text__lower: u16 = 28;
    pub const std__text__upper: u16 = 29;
    pub const std__text__contains: u16 = 30;
    pub const std__text__starts_with: u16 = 31;
    pub const std__text__ends_with: u16 = 32;
    pub const std__text__replace: u16 = 33;
    pub const std__text__find: u16 = 34;
    pub const std__text__count: u16 = 35;
    pub const std__text__slice: u16 = 36;
    pub const std__text__char_at: u16 = 37;
    pub const std__text__repeat: u16 = 38;
    pub const std__text__reverse: u16 = 39;
    pub const std__text__pad_left: u16 = 40;
    pub const std__text__pad_right: u16 = 41;
    pub const std__text__is_digit: u16 = 42;
    pub const std__text__is_alpha: u16 = 43;
    pub const std__text__is_alnum: u16 = 44;
    pub const std__text__is_space: u16 = 45;
    pub const std__text__is_upper: u16 = 46;
    pub const std__text__is_lower: u16 = 47;
    pub const std__text__code_point: u16 = 48;
    pub const std__text__from_code_point: u16 = 49;
    pub const std__text__parse_int: u16 = 50;
    pub const std__text__parse_float: u16 = 51;
    pub const std__list__len: u16 = 52;
    pub const std__list__is_empty: u16 = 53;
    pub const std__list__get: u16 = 54;
    pub const std__list__first: u16 = 55;
    pub const std__list__last: u16 = 56;
    pub const std__list__push: u16 = 57;
    pub const std__list__pop: u16 = 58;
    pub const std__list__set_at: u16 = 59;
    pub const std__list__set: u16 = 60;
    pub const std__list__insert_at: u16 = 61;
    pub const std__list__remove_at: u16 = 62;
    pub const std__list__contains: u16 = 63;
    pub const std__list__index_of: u16 = 64;
    pub const std__list__slice: u16 = 65;
    pub const std__list__reverse: u16 = 66;
    pub const std__list__sort: u16 = 67;
    pub const std__list__sort_by: u16 = 68;
    pub const std__list__map: u16 = 69;
    pub const std__list__filter: u16 = 70;
    pub const std__list__fold: u16 = 71;
    pub const std__list__any: u16 = 72;
    pub const std__list__all: u16 = 73;
    pub const std__list__count: u16 = 74;
    pub const std__list__sum_int: u16 = 75;
    pub const std__list__sum_float: u16 = 76;
    pub const std__list__min_int: u16 = 77;
    pub const std__list__max_int: u16 = 78;
    pub const std__list__min_float: u16 = 79;
    pub const std__list__max_float: u16 = 80;
    pub const std__list__enumerate: u16 = 81;
    pub const std__list__repeat: u16 = 82;
    pub const std__list__range: u16 = 83;
    pub const std__list__unique: u16 = 84;
    pub const std__list__flatten: u16 = 85;
    pub const std__map__new: u16 = 86;
    pub const std__map__len: u16 = 87;
    pub const std__map__get: u16 = 88;
    pub const std__map__get_or: u16 = 89;
    pub const std__map__contains_key: u16 = 90;
    pub const std__map__insert: u16 = 91;
    pub const std__map__remove: u16 = 92;
    pub const std__map__keys: u16 = 93;
    pub const std__map__values: u16 = 94;
    pub const std__map__entries: u16 = 95;
    pub const std__set__new: u16 = 96;
    pub const std__set__from_list: u16 = 97;
    pub const std__set__to_list: u16 = 98;
    pub const std__set__len: u16 = 99;
    pub const std__set__contains: u16 = 100;
    pub const std__set__insert: u16 = 101;
    pub const std__set__remove: u16 = 102;
    pub const std__set__union: u16 = 103;
    pub const std__set__intersection: u16 = 104;
    pub const std__set__difference: u16 = 105;
    pub const std__result__err_text: u16 = 106;
    pub const std__option__unwrap: u16 = 107;
    pub const std__result__unwrap: u16 = 108;
    pub const std__option__is_some: u16 = 109;
    pub const std__option__is_none: u16 = 110;
    pub const std__option__unwrap_or: u16 = 111;
    pub const std__result__is_ok: u16 = 112;
    pub const std__result__is_err: u16 = 113;
    pub const std__result__unwrap_or: u16 = 114;
    pub const std__io__print: u16 = 115;
    pub const std__fs__read_text: u16 = 116;
    pub const std__fs__exists: u16 = 117;
    pub const std__fs__is_dir: u16 = 118;
    pub const std__fs__list_dir: u16 = 119;
    pub const std__fs__make_dir: u16 = 120;
    pub const std__fs__write_text: u16 = 121;
    pub const std__fs__delete: u16 = 122;
    pub const std__proc__exit: u16 = 123;
    pub const std__proc__run: u16 = 124;
    pub const std__clock__now_ms: u16 = 125;
    pub const std__random__int: u16 = 126;
    pub const std__env__get: u16 = 127;
    pub const std__env__args: u16 = 128;
    pub const std__taint__parse_int: u16 = 129;
    pub const std__taint__parse_float: u16 = 130;
    pub const std__taint__validate_chars: u16 = 131;
    pub const std__taint__trust_unchecked: u16 = 132;
    pub const std__taint__map: u16 = 133;
    pub const std__taint__test_input: u16 = 134;
    pub const std__html__escape: u16 = 135;
    pub const std__html__escape_untrusted: u16 = 136;
    pub const std__html__raw: u16 = 137;
    pub const std__html__element: u16 = 138;
    pub const std__html__concat: u16 = 139;
    pub const std__html__render: u16 = 140;
}

pub fn id_of(path: &str) -> Option<u16> {
    Some(match path {
        "std.int.to_float" => ids::std__int__to_float,
        "std.int.to_text" => ids::std__int__to_text,
        "std.int.abs" => ids::std__int__abs,
        "std.int.min" => ids::std__int__min,
        "std.int.max" => ids::std__int__max,
        "std.int.clamp" => ids::std__int__clamp,
        "std.int.pow" => ids::std__int__pow,
        "std.int.sign" => ids::std__int__sign,
        "std.bool.to_text" => ids::std__bool__to_text,
        "std.float.to_text" => ids::std__float__to_text,
        "std.float.floor" => ids::std__float__floor,
        "std.float.ceil" => ids::std__float__ceil,
        "std.float.round" => ids::std__float__round,
        "std.float.truncate" => ids::std__float__truncate,
        "std.float.round_to" => ids::std__float__round_to,
        "std.float.abs" => ids::std__float__abs,
        "std.float.sqrt" => ids::std__float__sqrt,
        "std.float.pow" => ids::std__float__pow,
        "std.float.min" => ids::std__float__min,
        "std.float.max" => ids::std__float__max,
        "std.text.len" => ids::std__text__len,
        "std.text.is_empty" => ids::std__text__is_empty,
        "std.text.chars" => ids::std__text__chars,
        "std.text.split" => ids::std__text__split,
        "std.text.split_whitespace" => ids::std__text__split_whitespace,
        "std.text.lines" => ids::std__text__lines,
        "std.text.join" => ids::std__text__join,
        "std.text.trim" => ids::std__text__trim,
        "std.text.lower" => ids::std__text__lower,
        "std.text.upper" => ids::std__text__upper,
        "std.text.contains" => ids::std__text__contains,
        "std.text.starts_with" => ids::std__text__starts_with,
        "std.text.ends_with" => ids::std__text__ends_with,
        "std.text.replace" => ids::std__text__replace,
        "std.text.find" => ids::std__text__find,
        "std.text.count" => ids::std__text__count,
        "std.text.slice" => ids::std__text__slice,
        "std.text.char_at" => ids::std__text__char_at,
        "std.text.repeat" => ids::std__text__repeat,
        "std.text.reverse" => ids::std__text__reverse,
        "std.text.pad_left" => ids::std__text__pad_left,
        "std.text.pad_right" => ids::std__text__pad_right,
        "std.text.is_digit" => ids::std__text__is_digit,
        "std.text.is_alpha" => ids::std__text__is_alpha,
        "std.text.is_alnum" => ids::std__text__is_alnum,
        "std.text.is_space" => ids::std__text__is_space,
        "std.text.is_upper" => ids::std__text__is_upper,
        "std.text.is_lower" => ids::std__text__is_lower,
        "std.text.code_point" => ids::std__text__code_point,
        "std.text.from_code_point" => ids::std__text__from_code_point,
        "std.text.parse_int" => ids::std__text__parse_int,
        "std.text.parse_float" => ids::std__text__parse_float,
        "std.list.len" => ids::std__list__len,
        "std.list.is_empty" => ids::std__list__is_empty,
        "std.list.get" => ids::std__list__get,
        "std.list.first" => ids::std__list__first,
        "std.list.last" => ids::std__list__last,
        "std.list.push" => ids::std__list__push,
        "std.list.pop" => ids::std__list__pop,
        "std.list.set_at" => ids::std__list__set_at,
        "std.list.set" => ids::std__list__set,
        "std.list.insert_at" => ids::std__list__insert_at,
        "std.list.remove_at" => ids::std__list__remove_at,
        "std.list.contains" => ids::std__list__contains,
        "std.list.index_of" => ids::std__list__index_of,
        "std.list.slice" => ids::std__list__slice,
        "std.list.reverse" => ids::std__list__reverse,
        "std.list.sort" => ids::std__list__sort,
        "std.list.sort_by" => ids::std__list__sort_by,
        "std.list.map" => ids::std__list__map,
        "std.list.filter" => ids::std__list__filter,
        "std.list.fold" => ids::std__list__fold,
        "std.list.any" => ids::std__list__any,
        "std.list.all" => ids::std__list__all,
        "std.list.count" => ids::std__list__count,
        "std.list.sum_int" => ids::std__list__sum_int,
        "std.list.sum_float" => ids::std__list__sum_float,
        "std.list.min_int" => ids::std__list__min_int,
        "std.list.max_int" => ids::std__list__max_int,
        "std.list.min_float" => ids::std__list__min_float,
        "std.list.max_float" => ids::std__list__max_float,
        "std.list.enumerate" => ids::std__list__enumerate,
        "std.list.repeat" => ids::std__list__repeat,
        "std.list.range" => ids::std__list__range,
        "std.list.unique" => ids::std__list__unique,
        "std.list.flatten" => ids::std__list__flatten,
        "std.map.new" => ids::std__map__new,
        "std.map.len" => ids::std__map__len,
        "std.map.get" => ids::std__map__get,
        "std.map.get_or" => ids::std__map__get_or,
        "std.map.contains_key" => ids::std__map__contains_key,
        "std.map.insert" => ids::std__map__insert,
        "std.map.remove" => ids::std__map__remove,
        "std.map.keys" => ids::std__map__keys,
        "std.map.values" => ids::std__map__values,
        "std.map.entries" => ids::std__map__entries,
        "std.set.new" => ids::std__set__new,
        "std.set.from_list" => ids::std__set__from_list,
        "std.set.to_list" => ids::std__set__to_list,
        "std.set.len" => ids::std__set__len,
        "std.set.contains" => ids::std__set__contains,
        "std.set.insert" => ids::std__set__insert,
        "std.set.remove" => ids::std__set__remove,
        "std.set.union" => ids::std__set__union,
        "std.set.intersection" => ids::std__set__intersection,
        "std.set.difference" => ids::std__set__difference,
        "std.result.err_text" => ids::std__result__err_text,
        "std.option.unwrap" => ids::std__option__unwrap,
        "std.result.unwrap" => ids::std__result__unwrap,
        "std.option.is_some" => ids::std__option__is_some,
        "std.option.is_none" => ids::std__option__is_none,
        "std.option.unwrap_or" => ids::std__option__unwrap_or,
        "std.result.is_ok" => ids::std__result__is_ok,
        "std.result.is_err" => ids::std__result__is_err,
        "std.result.unwrap_or" => ids::std__result__unwrap_or,
        "std.io.print" => ids::std__io__print,
        "std.fs.read_text" => ids::std__fs__read_text,
        "std.fs.exists" => ids::std__fs__exists,
        "std.fs.is_dir" => ids::std__fs__is_dir,
        "std.fs.list_dir" => ids::std__fs__list_dir,
        "std.fs.make_dir" => ids::std__fs__make_dir,
        "std.fs.write_text" => ids::std__fs__write_text,
        "std.fs.delete" => ids::std__fs__delete,
        "std.proc.exit" => ids::std__proc__exit,
        "std.proc.run" => ids::std__proc__run,
        "std.clock.now_ms" => ids::std__clock__now_ms,
        "std.random.int" => ids::std__random__int,
        "std.env.get" => ids::std__env__get,
        "std.env.args" => ids::std__env__args,
        "std.taint.parse_int" => ids::std__taint__parse_int,
        "std.taint.parse_float" => ids::std__taint__parse_float,
        "std.taint.validate_chars" => ids::std__taint__validate_chars,
        "std.taint.trust_unchecked" => ids::std__taint__trust_unchecked,
        "std.taint.map" => ids::std__taint__map,
        "std.taint.test_input" => ids::std__taint__test_input,
        "std.html.escape" => ids::std__html__escape,
        "std.html.escape_untrusted" => ids::std__html__escape_untrusted,
        "std.html.raw" => ids::std__html__raw,
        "std.html.element" => ids::std__html__element,
        "std.html.concat" => ids::std__html__concat,
        "std.html.render" => ids::std__html__render,
        _ => return None,
    })
}

/// Call a std function by its path (the interpreter).
pub fn call<H: Host>(it: &mut H, path: &str, a: &mut [Value], span: Span) -> R<Value> {
    match id_of(path) {
        Some(id) => call_id(it, id, path, a, span),
        None => it.fail(format!("std function {} has no native implementation", path), span),
    }
}

pub fn call_id<H: Host>(it: &mut H, id: u16, path: &str, a: &mut [Value], span: Span) -> R<Value> {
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
    let v = match id {
        // ---- int
        ids::std__int__to_float => Value::Float(int!(0) as f64),
        ids::std__int__to_text => Value::text(&int!(0).to_string()),
        ids::std__int__abs => match int!(0).checked_abs() {
            Some(x) => Value::Int(x),
            None => return it.fail("integer overflow in std.int.abs", span),
        },
        ids::std__int__min => Value::Int(int!(0).min(int!(1))),
        ids::std__int__max => Value::Int(int!(0).max(int!(1))),
        ids::std__int__clamp => {
            let (v, lo, hi) = (int!(0), int!(1), int!(2));
            if lo > hi {
                return it.fail("std.int.clamp: low > high", span);
            }
            Value::Int(v.max(lo).min(hi))
        }
        ids::std__int__pow => {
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
        ids::std__int__sign => Value::Int(int!(0).signum()),
        ids::std__bool__to_text => Value::text(if a[0].as_bool() { "true" } else { "false" }),
        // ---- float
        ids::std__float__to_text => Value::text(&crate::fmt::fmt_float(flt!(0))),
        ids::std__float__floor => to_int(it, flt!(0).floor(), span)?,
        ids::std__float__ceil => to_int(it, flt!(0).ceil(), span)?,
        ids::std__float__round => to_int(it, flt!(0).round(), span)?,
        ids::std__float__truncate => to_int(it, flt!(0).trunc(), span)?,
        ids::std__float__round_to => {
            let d = int!(1);
            if !(0..=15).contains(&d) {
                return it.fail("std.float.round_to: digits must be 0..=15", span);
            }
            let m = 10f64.powi(d as i32);
            Value::Float((flt!(0) * m).round() / m)
        }
        ids::std__float__abs => Value::Float(flt!(0).abs()),
        ids::std__float__sqrt => {
            if flt!(0) < 0.0 {
                return it.fail("std.float.sqrt of a negative number", span);
            }
            Value::Float(flt!(0).sqrt())
        }
        ids::std__float__pow => Value::Float(flt!(0).powf(flt!(1))),
        ids::std__float__min => Value::Float(flt!(0).min(flt!(1))),
        ids::std__float__max => Value::Float(flt!(0).max(flt!(1))),
        // ---- text
        ids::std__text__len => Value::Int(a[0].as_text().chars().count() as i64),
        ids::std__text__is_empty => Value::Bool(a[0].as_text().is_empty()),
        ids::std__text__chars => list(a[0].as_text().chars().map(|c| Value::text(&c.to_string())).collect()),
        ids::std__text__split => {
            let sep = txt!(1);
            if sep.is_empty() {
                return it.fail("std.text.split: sep must not be empty (use std.text.chars)", span);
            }
            texts(a[0].as_text().split(sep.as_str()).map(String::from).collect())
        }
        ids::std__text__split_whitespace => texts(a[0].as_text().split_whitespace().map(String::from).collect()),
        ids::std__text__lines => texts(a[0].as_text().lines().map(String::from).collect()),
        ids::std__text__join => {
            let parts: Vec<String> = a[0].as_list().iter().map(|v| v.as_text().to_string()).collect();
            Value::text(&parts.join(a[1].as_text()))
        }
        ids::std__text__trim => Value::text(a[0].as_text().trim()),
        ids::std__text__lower => Value::text(&a[0].as_text().to_lowercase()),
        ids::std__text__upper => Value::text(&a[0].as_text().to_uppercase()),
        ids::std__text__contains => Value::Bool(a[0].as_text().contains(a[1].as_text())),
        ids::std__text__starts_with => Value::Bool(a[0].as_text().starts_with(a[1].as_text())),
        ids::std__text__ends_with => Value::Bool(a[0].as_text().ends_with(a[1].as_text())),
        ids::std__text__replace => {
            if a[1].as_text().is_empty() {
                return it.fail("std.text.replace: from must not be empty", span);
            }
            Value::text(&a[0].as_text().replace(a[1].as_text(), a[2].as_text()))
        }
        ids::std__text__find => {
            let s = a[0].as_text();
            Value::opt(s.find(a[1].as_text()).map(|b| Value::Int(s[..b].chars().count() as i64)))
        }
        ids::std__text__count => {
            if a[1].as_text().is_empty() {
                return it.fail("std.text.count: part must not be empty", span);
            }
            Value::Int(a[0].as_text().matches(a[1].as_text()).count() as i64)
        }
        ids::std__text__slice => {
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
        ids::std__text__char_at => {
            let i = int!(1);
            if i < 0 {
                Value::none()
            } else {
                Value::opt(a[0].as_text().chars().nth(i as usize).map(|c| Value::text(&c.to_string())))
            }
        }
        ids::std__text__repeat => {
            let n = int!(1);
            if n < 0 {
                return it.fail("std.text.repeat: times must be >= 0", span);
            }
            if n as usize * a[0].as_text().len() > 50_000_000 {
                return it.fail("std.text.repeat: result too large", span);
            }
            Value::text(&a[0].as_text().repeat(n as usize))
        }
        ids::std__text__reverse => Value::text(&a[0].as_text().chars().rev().collect::<String>()),
        ids::std__text__pad_left | ids::std__text__pad_right => {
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
        ids::std__text__is_digit => Value::Bool(!a[0].as_text().is_empty() && a[0].as_text().chars().all(|c| c.is_ascii_digit())),
        ids::std__text__is_alpha => Value::Bool(!a[0].as_text().is_empty() && a[0].as_text().chars().all(|c| c.is_alphabetic())),
        ids::std__text__is_alnum => Value::Bool(!a[0].as_text().is_empty() && a[0].as_text().chars().all(|c| c.is_alphanumeric())),
        ids::std__text__is_space => Value::Bool(!a[0].as_text().is_empty() && a[0].as_text().chars().all(|c| c.is_whitespace())),
        ids::std__text__is_upper => {
            let s = a[0].as_text();
            Value::Bool(s.chars().any(|c| c.is_alphabetic()) && !s.chars().any(|c| c.is_lowercase()))
        }
        ids::std__text__is_lower => {
            let s = a[0].as_text();
            Value::Bool(s.chars().any(|c| c.is_alphabetic()) && !s.chars().any(|c| c.is_uppercase()))
        }
        ids::std__text__code_point => {
            let cs = chars(a[0].as_text());
            if cs.len() == 1 {
                Value::some(Value::Int(cs[0] as i64))
            } else {
                Value::none()
            }
        }
        ids::std__text__from_code_point => {
            let c = int!(0);
            Value::opt(u32::try_from(c).ok().and_then(char::from_u32).map(|c| Value::text(&c.to_string())))
        }
        ids::std__text__parse_int => {
            let s = txt!(0);
            match parse_int(&s) {
                Some(i) => Value::ok(Value::Int(i)),
                None => parse_error(&s),
            }
        }
        ids::std__text__parse_float => {
            let s = txt!(0);
            match parse_float(&s) {
                Some(f) => Value::ok(Value::Float(f)),
                None => parse_error(&s),
            }
        }
        // ---- list
        ids::std__list__len => Value::Int(a[0].as_list().len() as i64),
        ids::std__list__is_empty => Value::Bool(a[0].as_list().is_empty()),
        ids::std__list__get => {
            let i = int!(1);
            let xs = a[0].as_list();
            Value::opt(if i >= 0 { xs.get(i as usize).cloned() } else { None })
        }
        ids::std__list__first => Value::opt(a[0].as_list().first().cloned()),
        ids::std__list__last => Value::opt(a[0].as_list().last().cloned()),
        ids::std__list__push => {
            let x = a[1].clone();
            if let Value::List(l) = &mut a[0] {
                Rc::make_mut(l).push(x);
            }
            Value::Unit
        }
        ids::std__list__pop => {
            if let Value::List(l) = &mut a[0] {
                Value::opt(Rc::make_mut(l).pop())
            } else {
                Value::none()
            }
        }
        ids::std__list__set_at => {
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
        ids::std__list__set => {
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
        ids::std__list__insert_at => {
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
        ids::std__list__remove_at => {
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
        ids::std__list__contains => Value::Bool(a[0].as_list().contains(&a[1])),
        ids::std__list__index_of => Value::opt(a[0].as_list().iter().position(|x| *x == a[1]).map(|i| Value::Int(i as i64))),
        ids::std__list__slice => {
            let xs = a[0].as_list();
            let n = xs.len() as i64;
            let from = int!(1).clamp(0, n) as usize;
            let to = int!(2).clamp(0, n) as usize;
            list(if to <= from { vec![] } else { xs[from..to].to_vec() })
        }
        ids::std__list__reverse => list(a[0].as_list().iter().rev().cloned().collect()),
        ids::std__list__sort => {
            let mut v = a[0].as_list().as_ref().clone();
            v.sort();
            list(v)
        }
        ids::std__list__sort_by => {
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
        ids::std__list__map => {
            let xs = lst!(0);
            let f = a[1].clone();
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter() {
                out.push(it.apply(&f, vec![x.clone()], span)?);
            }
            list(out)
        }
        ids::std__list__filter => {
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
        ids::std__list__fold => {
            let xs = lst!(0);
            let mut acc = a[1].clone();
            let f = a[2].clone();
            for x in xs.iter() {
                acc = it.apply(&f, vec![acc, x.clone()], span)?;
            }
            acc
        }
        ids::std__list__any | ids::std__list__all | ids::std__list__count => {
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
        ids::std__list__sum_int => {
            let mut s: i64 = 0;
            for x in a[0].as_list().iter() {
                s = match s.checked_add(x.as_int()) {
                    Some(v) => v,
                    None => return it.fail("integer overflow in std.list.sum_int", span),
                };
            }
            Value::Int(s)
        }
        ids::std__list__sum_float => Value::Float(a[0].as_list().iter().map(|x| x.as_float()).sum()),
        ids::std__list__min_int => Value::opt(a[0].as_list().iter().map(|x| x.as_int()).min().map(Value::Int)),
        ids::std__list__max_int => Value::opt(a[0].as_list().iter().map(|x| x.as_int()).max().map(Value::Int)),
        ids::std__list__min_float => Value::opt(a[0].as_list().iter().map(|x| x.as_float()).reduce(f64::min).map(Value::Float)),
        ids::std__list__max_float => Value::opt(a[0].as_list().iter().map(|x| x.as_float()).reduce(f64::max).map(Value::Float)),
        ids::std__list__enumerate => list(
            a[0].as_list()
                .iter()
                .enumerate()
                .map(|(i, x)| Value::Rec(Rc::new(("std.list.Indexed".into(), vec![("index".into(), Value::Int(i as i64)), ("value".into(), x.clone())]))))
                .collect(),
        ),
        ids::std__list__repeat => {
            let n = int!(1);
            if n < 0 {
                return it.fail("std.list.repeat: times must be >= 0", span);
            }
            if n > 10_000_000 {
                return it.fail("std.list.repeat: too large", span);
            }
            list(vec![a[0].clone(); n as usize])
        }
        ids::std__list__range => {
            let (f, t) = (int!(0), int!(1));
            if t.saturating_sub(f) > 10_000_000 {
                return it.fail("std.list.range: too large", span);
            }
            list((f..t.max(f)).map(Value::Int).collect())
        }
        ids::std__list__unique => {
            let mut seen = BTreeSet::new();
            let mut out = vec![];
            for x in a[0].as_list().iter() {
                if seen.insert(x.clone()) {
                    out.push(x.clone());
                }
            }
            list(out)
        }
        ids::std__list__flatten => {
            let mut out = vec![];
            for x in a[0].as_list().iter() {
                out.extend(x.as_list().iter().cloned());
            }
            list(out)
        }
        // ---- map
        ids::std__map__new => Value::Map(Rc::new(BTreeMap::new())),
        ids::std__map__len => match &a[0] {
            Value::Map(m) => Value::Int(m.len() as i64),
            _ => Value::Int(0),
        },
        ids::std__map__get | ids::std__map__get_or | ids::std__map__contains_key => {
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
        ids::std__map__insert => {
            let (k, v) = (a[1].clone(), a[2].clone());
            if let Value::Map(m) = &mut a[0] {
                Rc::make_mut(m).insert(k, v);
            }
            Value::Unit
        }
        ids::std__map__remove => {
            let k = a[1].clone();
            if let Value::Map(m) = &mut a[0] {
                Rc::make_mut(m).remove(&k);
            }
            Value::Unit
        }
        ids::std__map__keys | ids::std__map__values | ids::std__map__entries => {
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
        ids::std__set__new => Value::Set(Rc::new(BTreeSet::new())),
        ids::std__set__from_list => Value::Set(Rc::new(a[0].as_list().iter().cloned().collect())),
        ids::std__set__to_list | ids::std__set__len | ids::std__set__contains => {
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
        ids::std__set__insert | ids::std__set__remove => {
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
        ids::std__set__union | ids::std__set__intersection | ids::std__set__difference => {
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
        ids::std__result__err_text => match &a[0] {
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
        ids::std__option__unwrap | ids::std__result__unwrap => match &a[0] {
            Value::Variant(v) if v.1 == "some" || v.1 == "ok" => v.2[0].1.clone(),
            Value::Variant(v) if v.1 == "err" => return it.fail(format!("unwrap of err({})", v.2.first().map(|x| x.1.show()).unwrap_or_default()), span),
            _ => return it.fail("unwrap of none", span),
        },
        ids::std__option__is_some | ids::std__option__is_none | ids::std__option__unwrap_or | ids::std__result__is_ok | ids::std__result__is_err | ids::std__result__unwrap_or => {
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
        ids::std__io__print => {
            it.need("log", span)?;
            let s = txt!(0);
            it.print_line(s);
            Value::Unit
        }
        ids::std__fs__read_text | ids::std__fs__exists | ids::std__fs__is_dir | ids::std__fs__list_dir => {
            it.need("fs.read", span)?;
            let p = it.fs_path(&txt!(0));
            if path.ends_with("exists") {
                Value::Bool(p.exists())
            } else if path.ends_with("is_dir") {
                Value::Bool(p.is_dir())
            } else if path.ends_with("list_dir") {
                match std::fs::read_dir(&p) {
                    Ok(rd) => {
                        let mut names: Vec<String> = rd.filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string())).collect();
                        names.sort();
                        Value::ok(texts(names))
                    }
                    Err(e) => fs_error(&e),
                }
            } else {
                match std::fs::read_to_string(&p) {
                    Ok(s) => Value::ok(Value::Untrusted(Rc::new(Value::text(&s)))),
                    Err(e) => fs_error(&e),
                }
            }
        }
        ids::std__fs__make_dir => {
            it.need("fs.write", span)?;
            if it.test_mode() {
                return it.fail(format!("{} is not available while running examples and tests (hermetic test runs)", path), span);
            }
            match std::fs::create_dir_all(it.fs_path(&txt!(0))) {
                Ok(()) => Value::ok(Value::Unit),
                Err(e) => fs_error(&e),
            }
        }
        ids::std__fs__write_text | ids::std__fs__delete => {
            let label = if path.ends_with("delete") { "fs.delete" } else { "fs.write" };
            it.need(label, span)?;
            if it.test_mode() {
                return it.fail(format!("{} is not available while running examples and tests (hermetic test runs)", path), span);
            }
            let p = it.fs_path(&txt!(0));
            let r = if label == "fs.delete" { std::fs::remove_file(&p) } else { std::fs::write(&p, a[1].as_text()) };
            match r {
                Ok(()) => Value::ok(Value::Unit),
                Err(e) => fs_error(&e),
            }
        }
        ids::std__proc__exit => {
            it.need("proc", span)?;
            if it.test_mode() {
                return it.fail("std.proc.exit is not available while running examples and tests", span);
            }
            it.flush();
            std::process::exit(int!(0) as i32);
        }
        ids::std__proc__run => {
            it.need("proc", span)?;
            if it.test_mode() {
                return it.fail("std.proc.run is not available while running examples and tests", span);
            }
            it.flush();
            let args: Vec<String> = a[1].as_list().iter().map(|v| v.as_text().to_string()).collect();
            match std::process::Command::new(txt!(0)).args(&args).status() {
                Ok(st) => Value::ok(Value::Int(st.code().unwrap_or(-1) as i64)),
                Err(e) => fs_error(&e),
            }
        }
        ids::std__clock__now_ms => {
            it.need("clock", span)?;
            if it.test_mode() {
                Value::Int(0)
            } else {
                Value::Int(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0))
            }
        }
        ids::std__random__int => {
            it.need("random", span)?;
            let (lo, hi) = (int!(0), int!(1));
            if hi <= lo {
                return it.fail("std.random.int: high must be greater than low", span);
            }
            let r = it.next_rand();
            Value::Int(lo + (r % ((hi - lo) as u64)) as i64)
        }
        ids::std__env__get => {
            it.need("env", span)?;
            if it.test_mode() {
                Value::none()
            } else {
                Value::opt(std::env::var(a[0].as_text()).ok().map(|s| Value::Untrusted(Rc::new(Value::text(&s)))))
            }
        }
        ids::std__env__args => {
            it.need("env", span)?;
            list(it.args().iter().map(|s| Value::Untrusted(Rc::new(Value::text(s)))).collect())
        }
        // ---- taint
        ids::std__taint__parse_int => {
            let s = untrusted_inner(&a[0]);
            let s = s.as_text().to_string();
            match parse_int(&s) {
                Some(i) => Value::ok(Value::Int(i)),
                None => parse_error(&s),
            }
        }
        ids::std__taint__parse_float => {
            let s = untrusted_inner(&a[0]);
            let s = s.as_text().to_string();
            match parse_float(&s) {
                Some(f) => Value::ok(Value::Float(f)),
                None => parse_error(&s),
            }
        }
        ids::std__taint__validate_chars => {
            let s = untrusted_inner(&a[0]);
            let s = s.as_text().to_string();
            let allowed = txt!(1);
            if s.chars().all(|c| allowed.contains(c)) {
                Value::some(Value::text(&s))
            } else {
                Value::none()
            }
        }
        ids::std__taint__trust_unchecked => untrusted_inner(&a[0]),
        ids::std__taint__map => {
            let inner = untrusted_inner(&a[0]);
            let f = a[1].clone();
            let r = it.apply(&f, vec![inner], span)?;
            Value::Untrusted(Rc::new(r))
        }
        ids::std__taint__test_input => Value::Untrusted(Rc::new(a[0].clone())),
        // ---- html
        ids::std__html__escape => Value::Html(Rc::from(html_escape(a[0].as_text()).as_str())),
        ids::std__html__escape_untrusted => {
            let s = untrusted_inner(&a[0]);
            Value::Html(Rc::from(html_escape(s.as_text()).as_str()))
        }
        ids::std__html__raw => Value::Html(Rc::from(a[0].as_text())),
        ids::std__html__element => {
            let tag = txt!(0);
            Value::Html(Rc::from(format!("<{}>{}</{}>", tag, a[1].as_text(), tag).as_str()))
        }
        ids::std__html__concat => {
            let s: String = a[0].as_list().iter().map(|x| x.as_text().to_string()).collect();
            Value::Html(Rc::from(s.as_str()))
        }
        ids::std__html__render => Value::text(a[0].as_text()),
        _ => return it.fail(format!("std function {} has no native implementation", path), span),
    };
    Ok(v)
}
