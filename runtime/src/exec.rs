//! The host for compiled programs: function values are Rust closures, output is buffered,
//! capabilities come from the manifest's grants baked in at build time.

use crate::value::{ClosureObj, Value};
use crate::{Exc, Host, RtErr, Span, R, RESULT};
use std::collections::BTreeSet;
use std::io::Write;
use std::rc::Rc;

pub const MAX_DEPTH: u32 = 3000;

pub type Code = dyn Fn(&mut Rt, Vec<Value>) -> R<Value>;

/// A compiled closure (or a named function used as a value).
pub struct Lambda {
    pub code: Box<Code>,
    pub fn_path: &'static str,
}

impl std::fmt::Debug for Lambda {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<closure in {}>", self.fn_path)
    }
}

impl ClosureObj for Lambda {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub fn lambda(fn_path: &'static str, code: impl Fn(&mut Rt, Vec<Value>) -> R<Value> + 'static) -> Value {
    Value::Closure(Rc::new(Lambda { code: Box::new(code), fn_path }))
}

pub struct Rt {
    granted: Option<BTreeSet<String>>,
    args: Vec<String>,
    rng: u64,
    stack: Vec<(&'static str, Span)>,
    out: std::io::BufWriter<std::io::Stdout>,
}

impl Rt {
    pub fn new(granted: Option<BTreeSet<String>>, args: Vec<String>) -> Rt {
        Rt { granted, args, rng: 0x9E3779B97F4A7C15, stack: vec![], out: std::io::BufWriter::new(std::io::stdout()) }
    }

    /// Enter a function called at `at`.
    #[inline]
    pub fn enter(&mut self, path: &'static str, at: Span) -> R<()> {
        if self.stack.len() as u32 >= MAX_DEPTH {
            return self.fail(format!("call depth limit ({}) exceeded: unbounded recursion?", MAX_DEPTH), at);
        }
        self.stack.push((path, at));
        Ok(())
    }

    #[inline]
    pub fn leave(&mut self) {
        self.stack.pop();
    }

    pub fn cur_fn(&self) -> &'static str {
        self.stack.last().map(|s| s.0).unwrap_or("")
    }

    /// Turn an operator's failure message into a runtime failure here.
    #[inline]
    pub fn ok<T>(&self, r: Result<T, String>, at: Span) -> R<T> {
        r.map_err(|m| self.exc(m, at))
    }

    pub fn debug(&mut self, v: &Value, line: u32) {
        self.flush();
        eprintln!("{}", serde_json::json!({"debug": v.show(), "fn": self.cur_fn(), "line": line}));
    }
}

impl Host for Rt {
    fn exc(&self, msg: String, span: Span) -> Exc {
        Exc::Fail(RtErr {
            msg,
            span,
            func: self.cur_fn().to_string(),
            trace: self.stack.iter().rev().take(8).map(|(f, s)| format!("{} (line {})", f, s.line)).collect(),
        })
    }

    fn apply(&mut self, f: &Value, args: Vec<Value>, span: Span) -> R<Value> {
        match f {
            Value::Closure(c) => match c.as_any().downcast_ref::<Lambda>() {
                Some(l) => {
                    self.enter(l.fn_path, span)?;
                    let r = (l.code)(self, args);
                    self.leave();
                    match r {
                        Err(Exc::Prop(v)) => Ok(v),
                        other => other,
                    }
                }
                None => self.fail("value is not a function", span),
            },
            _ => self.fail("value is not a function", span),
        }
    }

    fn need(&self, label: &str, span: Span) -> R<()> {
        match &self.granted {
            None => Ok(()),
            Some(g) if g.contains(label) => Ok(()),
            Some(_) => self.fail(format!("capability `{}` is not granted to this program (agentlang.toml [grants])", label), span),
        }
    }

    fn test_mode(&self) -> bool {
        false
    }

    fn print_line(&mut self, s: String) {
        let _ = self.out.write_all(s.as_bytes());
        let _ = self.out.write_all(b"\n");
    }

    fn flush(&mut self) {
        let _ = self.out.flush();
        let _ = std::io::stdout().flush();
    }

    fn next_rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }

    fn fs_path(&self, p: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(p)
    }

    fn args(&self) -> &[String] {
        &self.args
    }
}

/// Run a compiled program's entry point the way `agentlang run` does, and return the exit code.
pub fn run_main(entry: fn(&mut Rt, Span) -> R<Value>, granted: &[&str]) -> i32 {
    let granted: BTreeSet<String> = granted.iter().map(|s| s.to_string()).collect();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // deep recursion in the program must not overflow the native stack before MAX_DEPTH
    let child = std::thread::Builder::new().stack_size(1 << 30).spawn(move || {
        let mut rt = Rt::new(Some(granted), args);
        let r = entry(&mut rt, Span::default());
        rt.flush();
        match r {
            Ok(v) => {
                if let Value::Variant(x) = &v {
                    if x.0 == RESULT && x.1 == "err" {
                        eprintln!("{}", serde_json::json!({"error": x.2[0].1.show()}));
                        return 1;
                    }
                }
                0
            }
            Err(Exc::Fail(e)) => {
                eprintln!("{}", serde_json::json!({"runtime_error": e.msg, "fn": e.func, "line": e.span.line, "trace": e.trace}));
                1
            }
            Err(Exc::Prop(v)) => {
                eprintln!("{}", serde_json::json!({"error": v.show()}));
                1
            }
        }
    });
    match child {
        Ok(h) => h.join().unwrap_or(101),
        Err(_) => 101,
    }
}
