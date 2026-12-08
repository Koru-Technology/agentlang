use crate::diag::Span;

#[derive(Clone, Debug, PartialEq)]
pub enum TypeExpr {
    /// `Int`, `List[T]`, `app.geo.Shape`, `std.result.Result[T, E]`, or a type parameter `T`.
    Named { path: String, args: Vec<TypeExpr>, span: Span },
    Fn { params: Vec<(String, TypeExpr)>, ret: Box<TypeExpr>, effects: EffectsExpr, span: Span },
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Named { span, .. } | TypeExpr::Fn { span, .. } => *span,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct EffectsExpr {
    /// effect labels (`fs.read`) and effect variables (`e`), in source order
    pub items: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub ty: TypeExpr,
    pub is_mut: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Allow {
    pub rule: String,
    pub why: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Line<T> {
    pub value: T,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FnDecl {
    pub public: bool,
    pub name: String,
    pub tparams: Vec<String>,
    pub params: Vec<Param>,
    pub ret: TypeExpr,
    /// no `-> T` was written (the return type is Unit)
    pub ret_omitted: bool,
    pub why: Option<String>,
    pub allows: Vec<Allow>,
    pub effects: EffectsExpr,
    /// no `effects` line was written: the effects are inferred from the body
    pub effects_inferred: bool,
    pub effects_span: Span,
    pub requires: Vec<Line<Expr>>,
    pub ensures: Vec<Line<Expr>>,
    pub examples: Vec<Line<Expr>>,
    pub body: Vec<Stmt>,
    pub span: Span,
    /// last line of the header sections (the body starts on the next line)
    pub begin_line: u32,
    pub end_line: u32,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TypeDecl {
    pub public: bool,
    pub name: String,
    pub tparams: Vec<String>,
    pub why: Option<String>,
    pub fields: Vec<Field>,
    pub invariants: Vec<Line<Expr>>,
    pub span: Span,
    pub end_line: u32,
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<Field>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct EnumDecl {
    pub public: bool,
    pub name: String,
    pub tparams: Vec<String>,
    pub why: Option<String>,
    pub variants: Vec<Variant>,
    pub span: Span,
    pub end_line: u32,
}

#[derive(Clone, Debug)]
pub struct ConstDecl {
    pub public: bool,
    pub name: String,
    pub ty: TypeExpr,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum TestLine {
    Let { name: String, ty: Option<TypeExpr>, value: Expr, span: Span },
    Expect { expr: Expr, span: Span },
}

#[derive(Clone, Debug)]
pub struct TestDecl {
    pub is_property: bool,
    pub name: String,
    pub covers: Vec<Line<String>>,
    pub foralls: Vec<(String, TypeExpr, Span)>,
    pub lines: Vec<TestLine>,
    pub span: Span,
    pub end_line: u32,
}

#[derive(Clone, Debug)]
pub enum Item {
    Fn(FnDecl),
    Type(TypeDecl),
    Enum(EnumDecl),
    Const(ConstDecl),
    Test(TestDecl),
}

impl Item {
    pub fn name(&self) -> &str {
        match self {
            Item::Fn(f) => &f.name,
            Item::Type(t) => &t.name,
            Item::Enum(e) => &e.name,
            Item::Const(c) => &c.name,
            Item::Test(t) => &t.name,
        }
    }
    pub fn span(&self) -> Span {
        match self {
            Item::Fn(f) => f.span,
            Item::Type(t) => t.span,
            Item::Enum(e) => e.span,
            Item::Const(c) => c.span,
            Item::Test(t) => t.span,
        }
    }
    /// first and last source line of the item
    pub fn lines(&self) -> (u32, u32) {
        match self {
            Item::Fn(f) => (f.span.line, f.end_line),
            Item::Type(t) => (t.span.line, t.end_line),
            Item::Enum(e) => (e.span.line, e.end_line),
            Item::Const(c) => (c.span.line, c.span.line),
            Item::Test(t) => (t.span.line, t.end_line),
        }
    }
    pub fn public(&self) -> bool {
        match self {
            Item::Fn(f) => f.public,
            Item::Type(t) => t.public,
            Item::Enum(e) => e.public,
            Item::Const(c) => c.public,
            Item::Test(_) => false,
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Item::Fn(_) => "fn",
            Item::Type(_) => "type",
            Item::Enum(_) => "enum",
            Item::Const(_) => "const",
            Item::Test(t) => {
                if t.is_property {
                    "property"
                } else {
                    "test"
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Module {
    pub path: String,
    pub file: String,
    pub items: Vec<Item>,
    pub line_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    IntDiv,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Concat,
}

impl BinOp {
    pub fn text(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::IntDiv => "//",
            BinOp::Mod => "%",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "and",
            BinOp::Or => "or",
            BinOp::Concat => "++",
        }
    }
    pub fn prec(self) -> u8 {
        match self {
            BinOp::Or => 1,
            BinOp::And => 2,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 4,
            BinOp::Concat => 5,
            BinOp::Add | BinOp::Sub => 6,
            BinOp::Mul | BinOp::Div | BinOp::IntDiv | BinOp::Mod => 7,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Arg {
    pub name: String,
    pub value: Expr,
    pub is_mut: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Text(String),
    Bool(bool),
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    /// a dotted name: either a local (`x`), a field access on a local (`p.x`), or a qualified global
    Path(Vec<String>),
    /// field access on a non-path expression, e.g. `app.f(x: 1).name`
    Field(Box<Expr>, String),
    Call { callee: Box<Expr>, args: Vec<Arg> },
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Try(Box<Expr>),
    Paren(Box<Expr>),
    Result,
    Old(Box<Expr>),
    /// `fn(x: T) -> U: body`; parameter types, return type and effects may be omitted in source
    /// and are then inferred (and written back by `agentlang fix`)
    Closure { params: Vec<ClosureParam>, ret: Option<TypeExpr>, effects: Option<EffectsExpr>, body: Box<Expr> },
    /// `xs[i]` / `m[k]`: sugar for std.list.get / std.map.get (an Option), elaborated by the checker
    Index(Box<Expr>, Box<Expr>),
    /// `a if cond else b`: (cond, then, else)
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct ClosureParam {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

static NEXT_EXPR_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
    /// unique per parsed node (0 = synthesized); keys the checker's elaboration tables
    pub id: u32,
}

impl Expr {
    pub fn new(kind: ExprKind, span: Span) -> Expr {
        Expr { kind, span, id: NEXT_EXPR_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }
    }
    pub fn synth(kind: ExprKind, span: Span) -> Expr {
        Expr { kind, span, id: 0 }
    }
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Variant { path: String, fields: Vec<(String, String, Span)>, span: Span },
    Int(i64, Span),
    Text(String, Span),
    Bool(bool, Span),
}

#[derive(Clone, Debug)]
pub struct Arm {
    pub pattern: Pattern,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum ForIter {
    Expr(Expr),
    Range { lo: Expr, hi: Expr, inclusive: bool },
}

#[derive(Clone, Debug)]
pub enum StmtKind {
    /// `implicit`: written as a bare first assignment `x = value` (a `var` until shown otherwise)
    Let { name: String, ty: Option<TypeExpr>, value: Expr, mutable: bool, implicit: bool },
    Assign { name: String, value: Expr },
    If { arms: Vec<(Expr, Vec<Stmt>, Span)>, else_body: Option<(Vec<Stmt>, Span)> },
    Match { scrutinee: Expr, arms: Vec<Arm>, else_body: Option<(Vec<Stmt>, Span)> },
    For { var: String, ty: Option<TypeExpr>, iter: ForIter, body: Vec<Stmt> },
    While { cond: Expr, bound: Expr, body: Vec<Stmt> },
    Return(Option<Expr>),
    Expr(Expr),
    Fail(String),
    Ignore { value: Expr, why: String },
    Todo,
    Debug(Expr),
    /// `pass`, `break`, `continue`
    Pass,
    Break,
    Continue,
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
    /// last source line of the statement (for block statements, the `end` line)
    pub end_line: u32,
}

/// Do these statements always leave the block (return, fail, break, continue)?
pub fn diverges(stmts: &[Stmt]) -> bool {
    match stmts.last().map(|s| &s.kind) {
        Some(StmtKind::Return(_)) | Some(StmtKind::Fail(_)) | Some(StmtKind::Break) | Some(StmtKind::Continue) => true,
        Some(StmtKind::If { arms, else_body: Some((eb, _)) }) => arms.iter().all(|a| diverges(&a.1)) && diverges(eb),
        Some(StmtKind::Match { arms, else_body, .. }) => arms.iter().all(|a| diverges(&a.body)) && else_body.as_ref().map(|(b, _)| diverges(b)).unwrap_or(true),
        _ => false,
    }
}

/// The names these statements declare in their own block, including the ones that an
/// `if`/`match` among them hands out (see `exported_of`).
pub fn declares(stmts: &[Stmt]) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for s in stmts {
        if let StmtKind::Let { name, .. } = &s.kind {
            out.insert(name.clone());
        }
        out.extend(exported_of(s));
    }
    out
}

/// A variable first assigned in every branch of an `if`/`else` or `match` (every branch that
/// goes on, not the ones that return) exists after it, as in Python.
pub fn exported_of(s: &Stmt) -> Vec<String> {
    let branches: Vec<&[Stmt]> = match &s.kind {
        StmtKind::If { arms, else_body: Some((eb, _)) } => arms.iter().map(|a| a.1.as_slice()).chain(std::iter::once(eb.as_slice())).collect(),
        StmtKind::Match { arms, else_body, .. } => arms.iter().map(|a| a.body.as_slice()).chain(else_body.iter().map(|(b, _)| b.as_slice())).collect(),
        _ => return vec![],
    };
    let live: Vec<&&[Stmt]> = branches.iter().filter(|b| !diverges(b)).collect();
    if live.is_empty() {
        return vec![];
    }
    let mut set = declares(live[0]);
    for b in &live[1..] {
        let d = declares(b);
        set.retain(|n| d.contains(n));
    }
    set.into_iter().filter(|n| n != "_").collect()
}
