use serde_json::{json, Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Span {
    pub line: u32,
    pub col: u32,
}

impl Span {
    pub fn new(line: u32, col: u32) -> Span {
        Span { line, col }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug)]
pub struct Diag {
    pub code: &'static str,
    pub severity: Severity,
    pub file: String,
    pub span: Span,
    pub symbol: Option<String>,
    pub message: String,
    pub expected: Option<String>,
    pub found: Option<String>,
    pub fixes: Vec<Value>,
    pub notes: Vec<String>,
}

impl Diag {
    pub fn error(code: &'static str, span: Span, message: impl Into<String>) -> Diag {
        Diag {
            code,
            severity: Severity::Error,
            file: String::new(),
            span,
            symbol: None,
            message: message.into(),
            expected: None,
            found: None,
            fixes: vec![],
            notes: vec![],
        }
    }
    pub fn warning(code: &'static str, span: Span, message: impl Into<String>) -> Diag {
        let mut d = Diag::error(code, span, message);
        d.severity = Severity::Warning;
        d
    }
    pub fn expected(mut self, s: impl Into<String>) -> Diag {
        self.expected = Some(s.into());
        self
    }
    pub fn found(mut self, s: impl Into<String>) -> Diag {
        self.found = Some(s.into());
        self
    }
    pub fn fix(mut self, v: Value) -> Diag {
        self.fixes.push(v);
        self
    }
    pub fn note(mut self, s: impl Into<String>) -> Diag {
        self.notes.push(s.into());
        self
    }
    pub fn in_file(mut self, f: &str) -> Diag {
        if self.file.is_empty() {
            self.file = f.to_string();
        }
        self
    }
    pub fn symbol(mut self, s: impl Into<String>) -> Diag {
        if self.symbol.is_none() {
            self.symbol = Some(s.into());
        }
        self
    }
    /// Convenience: a single "replace the token/line with this text" fix.
    pub fn replace_fix(self, text: impl Into<String>) -> Diag {
        let t: String = text.into();
        self.fix(json!({"kind": "replace", "text": t}))
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("code".into(), json!(self.code));
        m.insert(
            "severity".into(),
            json!(match self.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
            }),
        );
        if let Some(s) = &self.symbol {
            m.insert("symbol".into(), json!(s));
        }
        m.insert("file".into(), json!(self.file));
        m.insert("span".into(), json!({"line": self.span.line, "col": self.span.col}));
        m.insert("message".into(), json!(self.message));
        if let Some(l) = learn(self.code) {
            m.insert("learn".into(), json!(l));
        }
        if let Some(e) = &self.expected {
            m.insert("expected".into(), json!(e));
        }
        if let Some(f) = &self.found {
            m.insert("found".into(), json!(f));
        }
        if !self.fixes.is_empty() {
            m.insert("fixes".into(), Value::Array(self.fixes.clone()));
        }
        if !self.notes.is_empty() {
            m.insert("notes".into(), json!(self.notes));
        }
        Value::Object(m)
    }
}

/// Stable 64-bit FNV-1a hash used for content hashes (stable across builds and platforms).
pub fn fnv64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn hex_hash(data: &str) -> String {
    format!("{:016x}", fnv64(data.as_bytes()))
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Nearest names: same last segment first, then small edit distance on the full path or last segment.
pub fn nearest<'a>(target: &str, candidates: impl Iterator<Item = &'a String>, k: usize) -> Vec<String> {
    let tlast = target.rsplit('.').next().unwrap_or(target);
    let mut scored: Vec<(usize, &String)> = vec![];
    for c in candidates {
        let clast = c.rsplit('.').next().unwrap_or(c);
        let d_full = levenshtein(target, c);
        let d_last = levenshtein(tlast, clast);
        let score = if clast == tlast {
            0
        } else if d_full <= (target.len() / 4).max(2) {
            1 + d_full
        } else if target.contains('.') && d_last <= (tlast.len() / 4).max(1) && levenshtein(target.rsplitn(2, '.').nth(1).unwrap_or(""), c.rsplitn(2, '.').nth(1).unwrap_or("")) <= 2 {
            2 + d_last
        } else if !target.contains('.') && d_last <= (tlast.len() / 3).max(1) {
            2 + d_last
        } else {
            continue;
        };
        scored.push((score, c));
    }
    scored.sort();
    scored.into_iter().take(k).map(|(_, c)| c.clone()).collect()
}

/// One rule and one example per diagnostic: the language is taught where the mistake happens.
pub fn learn(code: &str) -> Option<&'static str> {
    Some(match code {
        "E-SYNTAX" | "E-INDENT" => "blocks open with `:` and are indented 4 spaces: `if x > 0:` NL `    return x`. `agentlang grammar` has the whole syntax",
        "E-FOREIGN-SYNTAX" => "Agentlang is Python-shaped: `match v:` / `case some(x):`, closures `fn(x): x + 1` or `lambda x: x + 1`, `#` comments",
        "E-TYPE" => "no implicit conversions: Int->Float with x.to_float(), Float->Int with v.round() or v.truncate(), numbers->Text with x.to_text(); Option/Result values need match, `?`, .unwrap_or(d) or .unwrap()",
        "E-NAME-UNKNOWN" => "names resolve to locals, this module, the prelude (some none ok err), std modules (`text.split(...)` or `std.text.split(...)`) and other modules by last segment; `agentlang ask search WORDS` finds things",
        "E-METHOD-UNKNOWN" => "x.f(...) calls f from the module of x's type (std.text for Text, std.list for List...); `agentlang ask std std.text` lists them with usage",
        "E-PATTERN" | "E-MATCH-NONEXHAUSTIVE" | "E-MATCH-DUPLICATE" | "E-MATCH-ELSE" => "match covers every variant: `case some(v):` ... `case none:`; `case _:` catches the rest; variant fields bind by position or name",
        "E-ARG-UNKNOWN" => "to give a function a new parameter, put the whole function starting at its `fn` line; `name:` keeps the old signature",
        "E-ARG-COUNT" | "E-ARG-MISSING" | "E-ARG-ORDER" | "E-ARG-DUPLICATE" => "arguments may be positional `f(1, 2)` or named `f(a: 1, b: 2)`; a caller of a changed function is fixed with `@module:LINE new text`",
        "E-EFFECT-UNDECLARED" => "a function with an `effects {...}` line may only do those effects; delete the line to have effects inferred, or add the label",
        "E-MISSING-RETURN" | "E-RETURN-TYPE" => "a function with `-> T` returns a T on every path; omit `-> T` only for functions returning nothing",
        "E-INT-DIVISION" => "`/` is Float division; integers use `//` (floor) and `%`",
        "E-ASSIGN-IMMUTABLE" => "`let` bindings are fixed; declare with `var` (or plain `x = ...`) to reassign",
        "E-MUT-ARG" | "E-CAPTURE-MUT" => "a function changes a caller's list/map only through a `mut` parameter; closures cannot capture a `var`",
        "E-TYPE-ANNOTATION" => "the type could not be inferred: write it, e.g. `let xs: List[Int] = []`",
        "E-TRY-CONTEXT" | "E-TRY-ERROR-TYPE" => "`e?` returns early on none/err; the enclosing function must return an Option (for ?) on Option, or a Result with the same error type",
        "E-RESULT-DROPPED" | "E-UNUSED-RESULT" => "a call's value must be used; discard deliberately with `ignore(value: f(x), why: \"...\")`",
        "E-EXAMPLE-FAILED" => "if the task wants the new result, `agentlang accept` rewrites the failed examples to it; otherwise fix the code",
        "E-TEST-FAILED" => "fix the code if the spec agrees with the expectation; change the expectation only if it was wrong",
        "E-BOUNDARY" => "public functions are run on edge inputs (empty, zero, negative, none, \"1.\"): handle the input (return err(...) if the spec calls it an error), or add `requires <condition>` if it cannot occur",
        "E-CONTRACT" => "`requires` constrains inputs, `ensures` constrains `result`; a failing ensures is a bug in the body or the contract",
        "E-NO-CONTRACT" => "state the rule, not just points: `ensures result >= 0`, `ensures std.list.len(xs: result) <= std.list.len(xs: items)`, or a property test",
        "E-WEAK-ASSERT" => "assert exact values: `expect f(2) == 4`; for a Bool write `== true`",
        "E-UNCOVERED-BRANCH" | "W-MUTANT-SURVIVED" => "add an `example f(...) == ...` line under the function that reaches/distinguishes this case",
        "E-PRIVATE" => "items are private to their module unless declared `pub`",
        "E-CASING" => "types and enums PascalCase; functions, fields, locals snake_case",
        "E-SHADOW" => "a name is declared once per function; choose a new name or assign with `name = value` (declared with `var`)",
        "E-CLOSURE" => "closures are one expression: `fn(x): x * 2`; put longer logic in a named function",
        "E-TAINT" | "E-TAINT-SINK" => "Untrusted[T] must pass through a std.taint sanitizer before reaching a sink",
        "E-GRANT" => "`agentlang.toml` [grants] lists the effects the program may use",
        _ => return None,
    })
}
