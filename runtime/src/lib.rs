//! The Agentlang runtime: the value model, the std natives and the semantics of operators.
//! The interpreter and compiled programs both run on it, so the two cannot drift apart.

pub mod exec;
pub mod fmt;
pub mod natives;
pub mod ops;
pub mod value;

pub use value::Value;

pub const OPTION: &str = "std.option.Option";
pub const RESULT: &str = "std.result.Result";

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

#[derive(Clone, Debug)]
pub struct RtErr {
    pub msg: String,
    pub span: Span,
    pub func: String,
    pub trace: Vec<String>,
}

pub enum Exc {
    Fail(RtErr),
    /// `?` propagation: the value to return from the current function
    Prop(Value),
}

pub type R<T> = Result<T, Exc>;

/// What a running program provides to the natives: failures with a stack, calls of function
/// values, capabilities, output and randomness.
pub trait Host {
    /// A runtime failure at this span, with the current function and stack.
    fn exc(&self, msg: String, span: Span) -> Exc;
    fn apply(&mut self, f: &Value, args: Vec<Value>, span: Span) -> R<Value>;
    fn need(&self, label: &str, span: Span) -> R<()>;
    /// Examples and tests: hermetic (fixed clock, no environment, no writes).
    fn test_mode(&self) -> bool;
    fn print_line(&mut self, s: String);
    /// Write buffered output (before the process exits or hands over its streams).
    fn flush(&mut self) {}
    fn next_rand(&mut self) -> u64;
    fn fs_path(&self, p: &str) -> std::path::PathBuf;
    fn args(&self) -> &[String];

    fn fail<T>(&self, msg: impl Into<String>, span: Span) -> R<T>
    where
        Self: Sized,
    {
        Err(self.exc(msg.into(), span))
    }
}
