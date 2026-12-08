use crate::ast::Expr;
use crate::printer::{fmt_float, quote};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Closure {
    pub params: Vec<String>,
    pub body: Rc<Expr>,
    pub env: Vec<(String, Value)>,
    pub fn_path: String,
}

#[derive(Clone, Debug)]
pub enum Value {
    Unit,
    Int(i64),
    Float(f64),
    Bool(bool),
    Text(Rc<str>),
    List(Rc<Vec<Value>>),
    Map(Rc<BTreeMap<Value, Value>>),
    Set(Rc<BTreeSet<Value>>),
    /// record: type path, fields in declaration order
    Rec(Rc<(String, Vec<(String, Value)>)>),
    /// enum value: enum path, variant, fields in declaration order
    Variant(Rc<(String, String, Vec<(String, Value)>)>),
    Func(Rc<str>),
    Closure(Rc<Closure>),
    Untrusted(Rc<Value>),
    Html(Rc<str>),
}

impl Default for Value {
    fn default() -> Self {
        Value::Unit
    }
}

impl Value {
    fn rank(&self) -> u8 {
        match self {
            Value::Unit => 0,
            Value::Bool(_) => 1,
            Value::Int(_) => 2,
            Value::Float(_) => 3,
            Value::Text(_) => 4,
            Value::List(_) => 5,
            Value::Map(_) => 6,
            Value::Set(_) => 7,
            Value::Rec(_) => 8,
            Value::Variant(_) => 9,
            Value::Func(_) => 10,
            Value::Closure(_) => 11,
            Value::Untrusted(_) => 12,
            Value::Html(_) => 13,
        }
    }
    pub fn text(s: &str) -> Value {
        Value::Text(Rc::from(s))
    }
    pub fn variant(e: &str, v: &str, fields: Vec<(String, Value)>) -> Value {
        Value::Variant(Rc::new((e.to_string(), v.to_string(), fields)))
    }
    pub fn some(v: Value) -> Value {
        Value::variant(crate::types::OPTION, "some", vec![("value".into(), v)])
    }
    pub fn none() -> Value {
        Value::variant(crate::types::OPTION, "none", vec![])
    }
    pub fn ok(v: Value) -> Value {
        Value::variant(crate::types::RESULT, "ok", vec![("value".into(), v)])
    }
    pub fn err(v: Value) -> Value {
        Value::variant(crate::types::RESULT, "err", vec![("error".into(), v)])
    }
    pub fn opt(o: Option<Value>) -> Value {
        match o {
            Some(v) => Value::some(v),
            None => Value::none(),
        }
    }
    pub fn as_int(&self) -> i64 {
        match self {
            Value::Int(i) => *i,
            _ => panic!("expected Int, got {:?}", self),
        }
    }
    pub fn as_float(&self) -> f64 {
        match self {
            Value::Float(f) => *f,
            _ => panic!("expected Float, got {:?}", self),
        }
    }
    pub fn as_bool(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            _ => panic!("expected Bool, got {:?}", self),
        }
    }
    pub fn as_text(&self) -> &str {
        match self {
            Value::Text(s) => s,
            Value::Html(s) => s,
            _ => panic!("expected Text, got {:?}", self),
        }
    }
    pub fn as_list(&self) -> &Rc<Vec<Value>> {
        match self {
            Value::List(l) => l,
            _ => panic!("expected List, got {:?}", self),
        }
    }

    /// Short display for probe tables and traces: short type names, `some(1)`, `ok(2)`, `err("x")`.
    pub fn brief(&self) -> String {
        fn last(p: &str) -> &str {
            p.rsplit('.').next().unwrap_or(p)
        }
        fn fields(fs: &[(String, Value)]) -> String {
            if fs.len() == 1 {
                fs[0].1.brief()
            } else {
                fs.iter().map(|(n, v)| format!("{}: {}", n, v.brief())).collect::<Vec<_>>().join(", ")
            }
        }
        match self {
            Value::List(xs) => format!("[{}]", xs.iter().map(|x| x.brief()).collect::<Vec<_>>().join(", ")),
            Value::Map(m) if m.is_empty() => "{}".into(),
            Value::Map(m) => format!("[{}]", m.iter().map(|(k, v)| format!("{}: {}", k.brief(), v.brief())).collect::<Vec<_>>().join(", ")),
            Value::Set(s) => format!("set([{}])", s.iter().map(|x| x.brief()).collect::<Vec<_>>().join(", ")),
            Value::Rec(r) => format!("{}({})", last(&r.0), fields(&r.1)),
            Value::Variant(v) => {
                if v.2.is_empty() {
                    v.1.to_string()
                } else {
                    format!("{}({})", v.1, fields(&v.2))
                }
            }
            Value::Untrusted(v) => v.brief(),
            other => other.show(),
        }
    }

    /// `brief`, cut to at most `max` characters.
    pub fn brief_cut(&self, max: usize) -> String {
        let s = self.brief();
        if s.chars().count() > max {
            format!("{}…", s.chars().take(max).collect::<String>())
        } else {
            s
        }
    }

    /// Agentlang literal syntax, used in diagnostics.
    pub fn show(&self) -> String {
        match self {
            Value::Unit => "Unit".into(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => fmt_float(*f),
            Value::Bool(b) => b.to_string(),
            Value::Text(s) => quote(s),
            Value::List(xs) => format!("[{}]", xs.iter().map(|x| x.show()).collect::<Vec<_>>().join(", ")),
            Value::Map(m) if m.is_empty() => "{}".into(),
            Value::Map(m) => format!("[{}]", m.iter().map(|(k, v)| format!("{}: {}", k.show(), v.show())).collect::<Vec<_>>().join(", ")),
            Value::Set(s) => format!("std.set.from_list(xs: [{}])", s.iter().map(|x| x.show()).collect::<Vec<_>>().join(", ")),
            Value::Rec(r) => format!("{}({})", r.0, r.1.iter().map(|(n, v)| format!("{}: {}", n, v.show())).collect::<Vec<_>>().join(", ")),
            Value::Variant(v) => {
                if v.2.is_empty() {
                    format!("{}.{}", v.0, v.1)
                } else {
                    format!("{}.{}({})", v.0, v.1, v.2.iter().map(|(n, x)| format!("{}: {}", n, x.show())).collect::<Vec<_>>().join(", "))
                }
            }
            Value::Func(p) => p.to_string(),
            Value::Closure(_) => "<closure>".into(),
            Value::Untrusted(v) => format!("std.taint.test_input(value: {})", v.show()),
            Value::Html(h) => format!("std.html.raw(markup: {})", quote(h)),
        }
    }

    /// JSON encoding used by `agentlang eval` (language-neutral benchmark protocol).
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::{json, Map, Value as J};
        match self {
            Value::Unit => J::Null,
            Value::Int(i) => json!(i),
            Value::Float(f) => serde_json::Number::from_f64(*f).map(J::Number).unwrap_or(J::Null),
            Value::Bool(b) => json!(b),
            Value::Text(s) | Value::Html(s) => json!(s.to_string()),
            Value::List(xs) => J::Array(xs.iter().map(|x| x.to_json()).collect()),
            Value::Set(xs) => J::Array(xs.iter().map(|x| x.to_json()).collect()),
            Value::Map(m) => {
                if m.keys().all(|k| matches!(k, Value::Text(_))) {
                    let mut o = Map::new();
                    for (k, v) in m.iter() {
                        o.insert(k.as_text().to_string(), v.to_json());
                    }
                    J::Object(o)
                } else {
                    J::Array(m.iter().map(|(k, v)| json!([k.to_json(), v.to_json()])).collect())
                }
            }
            Value::Rec(r) => {
                let mut o = Map::new();
                for (n, v) in &r.1 {
                    o.insert(n.clone(), v.to_json());
                }
                J::Object(o)
            }
            Value::Variant(v) => {
                if v.0 == crate::types::OPTION {
                    return if v.1 == "some" { v.2[0].1.to_json() } else { J::Null };
                }
                if v.0 == crate::types::RESULT {
                    return if v.1 == "ok" { v.2[0].1.to_json() } else { json!({"$error": true, "detail": v.2[0].1.show()}) };
                }
                if v.2.is_empty() {
                    return json!(v.1.to_string());
                }
                let mut o = Map::new();
                o.insert("$variant".into(), json!(v.1));
                for (n, x) in &v.2 {
                    o.insert(n.clone(), x.to_json());
                }
                J::Object(o)
            }
            Value::Func(p) => json!(format!("<fn {}>", p)),
            Value::Closure(_) => json!("<closure>"),
            Value::Untrusted(v) => v.to_json(),
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, o: &Value) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Value {}
impl PartialOrd for Value {
    fn partial_cmp(&self, o: &Value) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Value {
    fn cmp(&self, o: &Value) -> Ordering {
        match (self, o) {
            (Value::Unit, Value::Unit) => Ordering::Equal,
            (Value::Int(a), Value::Int(b)) => a.cmp(b),
            (Value::Float(a), Value::Float(b)) => a.total_cmp(b),
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            (Value::Text(a), Value::Text(b)) => a.cmp(b),
            (Value::Html(a), Value::Html(b)) => a.cmp(b),
            (Value::List(a), Value::List(b)) => a.iter().cmp(b.iter()),
            (Value::Map(a), Value::Map(b)) => a.iter().cmp(b.iter()),
            (Value::Set(a), Value::Set(b)) => a.iter().cmp(b.iter()),
            (Value::Rec(a), Value::Rec(b)) => a.0.cmp(&b.0).then_with(|| a.1.iter().map(|x| &x.1).cmp(b.1.iter().map(|x| &x.1))),
            (Value::Variant(a), Value::Variant(b)) => a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.iter().map(|x| &x.1).cmp(b.2.iter().map(|x| &x.1))),
            (Value::Func(a), Value::Func(b)) => a.cmp(b),
            (Value::Untrusted(a), Value::Untrusted(b)) => a.cmp(b),
            (Value::Closure(a), Value::Closure(b)) => (Rc::as_ptr(a) as usize).cmp(&(Rc::as_ptr(b) as usize)),
            (a, b) => a.rank().cmp(&b.rank()),
        }
    }
}
