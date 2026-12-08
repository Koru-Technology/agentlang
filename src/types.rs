use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct EffSet {
    pub labels: BTreeSet<String>,
    /// effect variables (rigid ones are the enclosing function's `e`; flexible ones start with `'`)
    pub vars: BTreeSet<String>,
}

impl EffSet {
    pub fn is_empty(&self) -> bool {
        self.labels.is_empty() && self.vars.is_empty()
    }
    pub fn union(&mut self, o: &EffSet) {
        self.labels.extend(o.labels.iter().cloned());
        self.vars.extend(o.vars.iter().cloned());
    }
    pub fn show(&self) -> String {
        let mut v: Vec<String> = self.labels.iter().cloned().collect();
        v.extend(self.vars.iter().cloned());
        format!("{{{}}}", v.join(", "))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FnTy {
    pub params: Vec<(String, Ty)>,
    pub ret: Ty,
    pub effects: EffSet,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Int,
    Float,
    Bool,
    Text,
    Bytes,
    Unit,
    List(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Set(Box<Ty>),
    Untrusted(Box<Ty>),
    /// records, enums and opaque std types, with type arguments
    Named(String, Vec<Ty>),
    Fn(Box<FnTy>),
    /// a type parameter of the enclosing generic function (rigid)
    Param(String),
    /// unification variable
    Var(u32),
    /// poison: an error was already reported
    Error,
}

pub const OPTION: &str = "std.option.Option";
pub const RESULT: &str = "std.result.Result";

impl Ty {
    pub fn option(t: Ty) -> Ty {
        Ty::Named(OPTION.into(), vec![t])
    }
    pub fn result(t: Ty, e: Ty) -> Ty {
        Ty::Named(RESULT.into(), vec![t, e])
    }
    pub fn show(&self) -> String {
        match self {
            Ty::Int => "Int".into(),
            Ty::Float => "Float".into(),
            Ty::Bool => "Bool".into(),
            Ty::Text => "Text".into(),
            Ty::Bytes => "Bytes".into(),
            Ty::Unit => "Unit".into(),
            Ty::List(t) => format!("List[{}]", t.show()),
            Ty::Map(k, v) => format!("Map[{}, {}]", k.show(), v.show()),
            Ty::Set(t) => format!("Set[{}]", t.show()),
            Ty::Untrusted(t) => format!("Untrusted[{}]", t.show()),
            Ty::Named(p, args) => {
                if args.is_empty() {
                    p.clone()
                } else {
                    format!("{}[{}]", p, args.iter().map(|a| a.show()).collect::<Vec<_>>().join(", "))
                }
            }
            Ty::Fn(f) => format!(
                "fn({}) -> {} effects {}",
                f.params.iter().map(|(n, t)| format!("{}: {}", n, t.show())).collect::<Vec<_>>().join(", "),
                f.ret.show(),
                f.effects.show()
            ),
            Ty::Param(p) => p.clone(),
            Ty::Var(_) => "_".into(),
            Ty::Error => "?".into(),
        }
    }
    pub fn has_error(&self) -> bool {
        match self {
            Ty::Error => true,
            Ty::List(t) | Ty::Set(t) | Ty::Untrusted(t) => t.has_error(),
            Ty::Map(k, v) => k.has_error() || v.has_error(),
            Ty::Named(_, a) => a.iter().any(|x| x.has_error()),
            Ty::Fn(f) => f.ret.has_error() || f.params.iter().any(|(_, t)| t.has_error()),
            _ => false,
        }
    }
    pub fn has_fn(&self) -> bool {
        match self {
            Ty::Fn(_) => true,
            Ty::List(t) | Ty::Set(t) | Ty::Untrusted(t) => t.has_fn(),
            Ty::Map(k, v) => k.has_fn() || v.has_fn(),
            Ty::Named(_, a) => a.iter().any(|x| x.has_fn()),
            _ => false,
        }
    }
    pub fn is_numeric(&self) -> bool {
        matches!(self, Ty::Int | Ty::Float)
    }
}

pub const EFFECT_LABELS: &[&str] = &[
    "fs.read", "fs.write", "fs.delete", "net.out", "net.in", "proc", "clock", "random", "env", "log", "db.read", "db.write", "ffi",
];

pub const PRIMITIVES: &[&str] = &["Int", "Float", "Bool", "Text", "Bytes", "Unit"];

/// Foreign type names with the Agentlang spelling.
pub fn foreign_type_hint(name: &str) -> Option<&'static str> {
    Some(match name {
        "int" | "i32" | "i64" | "u32" | "u64" | "usize" | "isize" | "Integer" | "long" | "number" => "Int",
        "float" | "f32" | "f64" | "double" | "Double" | "Number" => "Float",
        "bool" | "boolean" | "Boolean" => "Bool",
        "str" | "string" | "String" | "&str" | "char" | "Char" => "Text",
        "Vec" | "list" | "Array" | "array" | "ArrayList" | "Sequence" => "List[T]",
        "dict" | "HashMap" | "Dict" | "BTreeMap" | "Record" | "object" | "Object" => "Map[K, V]",
        "set" | "HashSet" | "BTreeSet" => "Set[T]",
        "Option" | "Optional" | "Maybe" => "std.option.Option[T]",
        "Result" | "Either" => "std.result.Result[T, E]",
        "None" | "void" | "()" | "NoneType" | "null" | "Void" => "Unit",
        _ => return None,
    })
}

/// Foreign value names (functions/constants) with the Agentlang spelling.
pub fn foreign_value_hint(name: &str) -> Option<&'static str> {
    Some(match name {
        "None" | "null" | "nil" | "undefined" | "Nothing" => "std.option.Option.none (there is no null)",
        "Some" => "std.option.Option.some(value: x)",
        "Ok" => "std.result.Result.ok(value: x)",
        "Err" => "std.result.Result.err(error: e)",
        "True" | "TRUE" => "true",
        "False" | "FALSE" => "false",
        "len" | "length" | "size" | "count" => "std.list.len(xs: xs) or std.text.len(text: t) or std.map.len(m: m)",
        "print" | "println" | "printf" | "console" => "std.io.print(text: t) (needs effects {log}) or debug(value: x) in dev",
        "str" | "to_string" | "toString" | "String" => "std.int.to_text(value: n) or std.float.to_text(value: f)",
        "int" | "parseInt" | "parse" => "std.text.parse_int(text: t) -> std.result.Result[Int, std.text.ParseError]",
        "float" | "parseFloat" => "std.text.parse_float(text: t) or std.int.to_float(value: n)",
        "range" => "a range in a for loop: for i: Int in 0..<n do",
        "sorted" | "sort" => "std.list.sort(xs: xs) or std.list.sort_by(xs: xs, key: f)",
        "sum" => "std.list.sum_int(xs: xs) or std.list.sum_float(xs: xs)",
        "min" | "max" => "std.int.min(a: x, b: y) / std.list.min_int(xs: xs) (returns Option)",
        "abs" => "std.int.abs(value: n) or std.float.abs(value: f)",
        "append" | "push" => "std.list.push(target: mut xs, value: v)",
        "map" | "filter" | "reduce" | "fold" => "std.list.map / std.list.filter / std.list.fold with fn(x: T) -> U effects {} return ... end fn",
        "self" | "this" => "there are no methods or objects: pass the value as a named parameter",
        "new" => "construct records with their full name: app.mod.Point(x: 1.0, y: 2.0)",
        "join" => "std.text.join(parts: xs, sep: \",\")",
        "split" => "std.text.split(text: t, sep: \",\")",
        "enumerate" => "std.list.enumerate(xs: xs) -> List[std.list.Indexed[T]] with fields index and value",
        "zip" => "a for loop over 0..<n with std.list.get",
        "isinstance" | "type" | "typeof" => "there is no reflection: use an enum and `match`",
        _ => return None,
    })
}
