//! Literal syntax for values: floats and quoted texts, as the printer writes them.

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
