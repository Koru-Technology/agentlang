//! Parser for Agentlang 0.2 (indentation-structured). It accepts loose input — omitted local and
//! loop-variable types, omitted `-> Unit` and `effects`, `def`, `elif`/`else if`, `case _`/`else`,
//! `x += 1`, `name=value` arguments, `range(...)` loops, lambdas, `True`/`False` — and builds the
//! same AST as the strict form. The checker infers what was omitted and `agentlang fix` prints the
//! canonical text.

use crate::ast::*;
use crate::diag::{Diag, Span};
use crate::lexer::{is_keyword, Tok, Token};

pub struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
    /// inside an `ensures` line, where `result` names the return value
    in_ensures: bool,
}

type PResult<T> = Result<T, Diag>;

const ITEM_STARTS: &[&str] = &["pub", "fn", "def", "type", "enum", "const", "test", "property"];

/// Default iteration bound for `while` loops written without `bound N`.
pub const DEFAULT_WHILE_BOUND: i64 = 1_000_000;

/// Constructs from other languages at the start of a line, with the targeted message.
fn foreign_line_start(word: &str) -> Option<(&'static str, &'static str)> {
    Some(match word {
        "function" | "func" => ("function keyword from another language", "functions start with `fn` (or `pub fn`): `pub fn name(x: Int) -> Int:`"),
        "class" | "struct" | "interface" => ("class/struct definition", "records are `pub type Name:` with one `field: Type` line each; sum types are `pub enum Name:`"),
        "import" | "from" | "use" | "require" | "include" => ("import statement", "there are no imports: functions in your module are called by name, std functions as `std.list.len(xs)` or as methods (`xs.len()`)"),
        "println" | "console" | "printf" | "puts" => ("print call", "printing is print(text) (effect log); for debugging use debug(value: x)"),
        "switch" => ("`switch`", "use `match expr:` with `case Pattern:` arms"),
        "try" | "catch" | "except" | "finally" | "raise" | "throw" => ("exception syntax", "there are no exceptions: return std.result.Result values (ok(v) / err(e)) and propagate with `?`; unrecoverable: fail(why: \"...\")"),
        "loop" | "goto" => ("`loop`/`goto`", "there is no break/continue: put the loop in a helper function and `return` early, or loop with `while cond:`"),
        "end" | "endif" | "fi" | "done" | "endfor" | "endwhile" => ("block terminator", "blocks end where the indentation returns to the outer level; there are no `end` lines"),
        "then" | "do" | "begin" => ("old block syntax", "blocks open with `:` at the end of the line, e.g. `if c:`, `for x in xs:`"),
        "assert" => ("assert", "use `example` lines on the function or `expect` inside a `test` block; runtime checks are `requires`/`ensures` or fail(why: \"...\")"),
        "with" | "yield" | "async" | "await" | "global" | "nonlocal" => ("unsupported construct", "not part of Agentlang"),
        _ => return None,
    })
}

fn is_simple_start(w: &str) -> bool {
    !matches!(w, "if" | "elif" | "else" | "match" | "case" | "for" | "while")
}

impl<'a> Parser<'a> {
    pub fn new(toks: &'a [Token]) -> Parser<'a> {
        Parser { toks, pos: 0, in_ensures: false }
    }

    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }
    fn peek_at(&self, n: usize) -> &Tok {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i].tok
    }
    fn span(&self) -> Span {
        self.toks[self.pos].span
    }
    /// Line of the last consumed non-layout token.
    fn last_line(&self) -> u32 {
        let mut i = self.pos;
        while i > 0 {
            i -= 1;
            match self.toks[i].tok {
                Tok::Newline | Tok::Indent | Tok::Dedent => continue,
                _ => return self.toks[i].span.line,
            }
        }
        1
    }
    fn advance(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Sym(x) if *x == s)
    }
    fn is_sym_at(&self, n: usize, s: &str) -> bool {
        matches!(self.peek_at(n), Tok::Sym(x) if *x == s)
    }
    fn is_word(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Ident(x) if x == s)
    }
    fn is_word_at(&self, n: usize, s: &str) -> bool {
        matches!(self.peek_at(n), Tok::Ident(x) if x == s)
    }
    fn describe(t: &Tok) -> String {
        match t {
            Tok::Ident(s) => format!("`{}`", s),
            Tok::Int(i) => format!("`{}`", i),
            Tok::Float(f) => format!("`{}`", f),
            Tok::Text(s) => format!("\"{}\"", s),
            Tok::FStr(_) => "an f-string".into(),
            Tok::Sym(s) => format!("`{}`", s),
            Tok::Newline => "end of line".into(),
            Tok::Indent => "an indented block".into(),
            Tok::Dedent => "the end of the block".into(),
            Tok::Eof => "end of file".into(),
        }
    }
    fn err_expected(&self, what: &str) -> Diag {
        let t = self.peek();
        let mut d = Diag::error("E-SYNTAX", self.span(), format!("expected {}, found {}", what, Self::describe(t)))
            .expected(what.to_string())
            .found(Self::describe(t));
        match t {
            Tok::Sym("{") if what.contains(':') => d = d.note("blocks are not braces: end the line with `:` and indent the block by 4 spaces"),
            Tok::Ident(w) if w == "if" => d = d.note("there are no conditional expressions: use an `if` statement that assigns a `var` or returns"),
            Tok::Ident(w) if w == "then" || w == "do" => d = d.replace_fix(":"),
            Tok::Ident(w) if w == "for" => d = d.note("no comprehensions: use a `for` loop, or xs.map(fn(x): ...) / xs.filter(fn(x): ...)"),
            Tok::Sym("=") if what.contains(':') => d = d.note("equality is `==`"),
            _ => {}
        }
        d
    }
    fn expect_sym(&mut self, s: &str) -> PResult<Span> {
        if self.is_sym(s) {
            Ok(self.advance().span)
        } else {
            Err(self.err_expected(&format!("`{}`", s)))
        }
    }
    fn expect_word(&mut self, s: &str) -> PResult<Span> {
        if self.is_word(s) {
            Ok(self.advance().span)
        } else {
            Err(self.err_expected(&format!("`{}`", s)))
        }
    }
    fn ident(&mut self, what: &str) -> PResult<(String, Span)> {
        match self.peek().clone() {
            Tok::Ident(s) => {
                let sp = self.advance().span;
                Ok((s, sp))
            }
            _ => Err(self.err_expected(what)),
        }
    }
    fn plain_ident(&mut self, what: &str) -> PResult<(String, Span)> {
        let (s, sp) = self.ident(what)?;
        if is_keyword(&s) && s != "result" && s != "why" {
            return Err(Diag::error("E-SYNTAX", sp, format!("`{}` is a keyword and cannot be used as {}", s, what)));
        }
        Ok((s, sp))
    }
    fn end_line(&mut self) -> PResult<()> {
        match self.peek() {
            Tok::Newline => {
                self.advance();
                Ok(())
            }
            Tok::Eof | Tok::Dedent => Ok(()),
            _ => Err(self.err_expected("end of line (one statement per line)")),
        }
    }
    fn skip_newlines(&mut self) {
        while matches!(self.peek(), Tok::Newline) {
            self.advance();
        }
    }
    fn text_lit(&mut self, what: &str) -> PResult<String> {
        match self.peek().clone() {
            Tok::Text(s) => {
                self.advance();
                Ok(s)
            }
            _ => Err(self.err_expected(what)),
        }
    }
    /// Old-style `id:abc123` after an item name: accepted and dropped (ids are gone in 0.2).
    fn skip_legacy_id(&mut self) {
        if self.is_word("id") && self.is_sym_at(1, ":") && matches!(self.peek_at(2), Tok::Ident(_)) {
            self.advance();
            self.advance();
            self.advance();
        }
    }

    /// Skip to the next line that starts a top-level item at column 1.
    fn recover(&mut self) {
        loop {
            let t = &self.toks[self.pos];
            match &t.tok {
                Tok::Eof => return,
                Tok::Ident(w) if t.span.col == 1 && ITEM_STARTS.contains(&w.as_str()) && self.pos > 0 && matches!(self.toks[self.pos - 1].tok, Tok::Newline | Tok::Dedent) => return,
                _ => {
                    self.advance();
                }
            }
        }
    }

    pub fn parse_module(&mut self, file: &str) -> (Option<Module>, Vec<Diag>) {
        let mut diags = vec![];
        self.skip_newlines();
        if !self.is_word("module") {
            let d = Diag::error("E-SYNTAX", self.span(), "the first line of a file must be `module <path>`, matching the file location").expected("module ...");
            return (None, vec![d]);
        }
        self.advance();
        let path = match self.dotted("module path") {
            Ok((p, _)) => p,
            Err(d) => return (None, vec![d]),
        };
        if let Err(d) = self.end_line() {
            return (None, vec![d]);
        }
        let mut items = vec![];
        loop {
            self.skip_newlines();
            match self.peek() {
                Tok::Eof => break,
                Tok::Dedent => {
                    self.advance();
                    continue;
                }
                Tok::Indent => {
                    diags.push(Diag::error("E-INDENT", self.span(), "unexpected indentation: top-level items start at column 1"));
                    self.advance();
                    self.recover();
                    continue;
                }
                _ => {}
            }
            match self.parse_item() {
                Ok(it) => items.push(it),
                Err(d) => {
                    diags.push(d);
                    self.recover();
                }
            }
        }
        let line_count = self.toks.last().map(|t| t.span.line as usize).unwrap_or(0).saturating_sub(1);
        (Some(Module { path, file: file.to_string(), items, line_count }), diags)
    }

    fn dotted(&mut self, what: &str) -> PResult<(String, Span)> {
        let (mut s, sp) = self.ident(what)?;
        while self.is_sym(".") {
            self.advance();
            let (n, _) = self.ident(what)?;
            s.push('.');
            s.push_str(&n);
        }
        Ok((s, sp))
    }

    fn parse_tparams(&mut self) -> PResult<Vec<String>> {
        let mut v = vec![];
        if self.is_sym("[") {
            self.advance();
            loop {
                let (n, _) = self.ident("type parameter")?;
                v.push(n);
                if self.is_sym(",") {
                    self.advance();
                    continue;
                }
                self.expect_sym("]")?;
                break;
            }
        }
        Ok(v)
    }

    /// `:` NEWLINE INDENT — the start of an indented block.
    fn open_block(&mut self, what: &str) -> PResult<()> {
        if !self.is_sym(":") {
            let mut d = self.err_expected(&format!("`:` at the end of the {} line", what));
            if self.is_word("then") || self.is_word("do") || self.is_sym("{") {
                d = d.replace_fix(":");
            }
            return Err(d);
        }
        self.advance();
        if !matches!(self.peek(), Tok::Newline) {
            return Err(self.err_expected("end of line after `:` (the block goes on the following lines, indented)"));
        }
        self.advance();
        self.skip_newlines();
        if !matches!(self.peek(), Tok::Indent) {
            return Err(Diag::error("E-INDENT", self.span(), format!("expected an indented block after the {} line", what)).note("indent the block by 4 spaces"));
        }
        self.advance();
        Ok(())
    }

    /// Consume the Dedent closing a block (or accept end of file).
    fn close_block(&mut self) {
        self.skip_newlines();
        if matches!(self.peek(), Tok::Dedent) {
            self.advance();
        }
    }

    fn at_block_end(&self) -> bool {
        matches!(self.peek(), Tok::Dedent | Tok::Eof)
    }

    fn parse_item(&mut self) -> PResult<Item> {
        let start = self.span();
        let public = if self.is_word("pub") {
            self.advance();
            true
        } else {
            false
        };
        let word = match self.peek() {
            Tok::Ident(w) => w.clone(),
            _ => return Err(self.err_expected("an item: fn, type, enum, const, test or property")),
        };
        match word.as_str() {
            "fn" | "def" => Ok(Item::Fn(self.parse_fn(public, start)?)),
            "type" => Ok(Item::Type(self.parse_type_decl(public, start)?)),
            "enum" => Ok(Item::Enum(self.parse_enum(public, start)?)),
            "const" => Ok(Item::Const(self.parse_const(public, start)?)),
            "test" | "property" if !public => Ok(Item::Test(self.parse_test(word == "property", start)?)),
            "let" | "var" => Err(Diag::error("E-SYNTAX", self.span(), "no module-level variables: only `const name: T = literal` is allowed at the top level")),
            w => {
                if let Some((found, msg)) = foreign_line_start(w) {
                    Err(Diag::error("E-FOREIGN-SYNTAX", self.span(), msg.to_string()).found(found.to_string()))
                } else {
                    Err(self.err_expected("an item: fn, type, enum, const, test or property"))
                }
            }
        }
    }

    fn parse_fn(&mut self, public: bool, start: Span) -> PResult<FnDecl> {
        self.advance(); // fn / def
        let (name, _) = self.plain_ident("function name")?;
        let tparams = self.parse_tparams()?;
        self.skip_legacy_id();
        let params = self.parse_params()?;
        let (ret, ret_omitted) = if self.is_sym("->") {
            self.advance();
            (self.parse_type()?, false)
        } else {
            (TypeExpr::Named { path: "Unit".into(), args: vec![], span: start }, true)
        };
        let mut f = FnDecl {
            public,
            name: name.clone(),
            tparams,
            params,
            ret,
            ret_omitted,
            why: None,
            allows: vec![],
            effects: EffectsExpr::default(),
            effects_inferred: true,
            effects_span: start,
            requires: vec![],
            ensures: vec![],
            examples: vec![],
            body: vec![],
            span: start,
            begin_line: start.line,
            end_line: start.line,
        };
        // effects may also be written on the header line: `fn f() -> Unit effects {log}:`
        if self.is_word("effects") {
            let sp = self.span();
            self.advance();
            f.effects = self.parse_effects()?;
            f.effects_inferred = false;
            f.effects_span = sp;
        }
        self.open_block(&format!("`fn {}`", name))?;
        // header sections (any order on input; the canonical order is restored by `agentlang fix`)
        let mut first = true;
        loop {
            self.skip_newlines();
            let sp = self.span();
            if let Tok::Text(doc) = self.peek().clone() {
                if first && matches!(self.peek_at(1), Tok::Newline | Tok::Dedent) {
                    // a docstring-style first line becomes `why`
                    self.advance();
                    f.why = Some(doc);
                    f.begin_line = sp.line;
                    self.end_line()?;
                    first = false;
                    continue;
                }
            }
            first = false;
            let w = match self.peek() {
                Tok::Ident(w) => w.clone(),
                _ => break,
            };
            match w.as_str() {
                "why" if !self.is_sym_at(1, "=") => {
                    self.advance();
                    f.why = Some(self.text_lit("a text literal after `why`")?);
                }
                "allow" => {
                    self.advance();
                    let (rule, rsp) = self.dotted("a rule name such as limit.nesting or contract")?;
                    self.expect_word("why")?;
                    let why = self.text_lit("a reason text")?;
                    f.allows.push(Allow { rule, why, span: rsp });
                }
                "effects" => {
                    self.advance();
                    f.effects_span = sp;
                    f.effects = self.parse_effects()?;
                    f.effects_inferred = false;
                }
                "requires" => {
                    self.advance();
                    let e = self.parse_expr()?;
                    f.requires.push(Line { value: e, span: sp });
                }
                "ensures" => {
                    self.advance();
                    self.in_ensures = true;
                    let e = self.parse_expr();
                    self.in_ensures = false;
                    let e = e?;
                    f.ensures.push(Line { value: e, span: sp });
                }
                "example" => {
                    self.advance();
                    let e = self.parse_expr()?;
                    f.examples.push(Line { value: e, span: sp });
                }
                _ => break,
            }
            f.begin_line = self.last_line();
            self.end_line()?;
        }
        f.body = self.parse_stmts()?;
        f.end_line = self.last_line().max(f.begin_line);
        self.close_block();
        Ok(f)
    }

    fn parse_params(&mut self) -> PResult<Vec<Param>> {
        self.expect_sym("(")?;
        let mut ps = vec![];
        if self.is_sym(")") {
            self.advance();
            return Ok(ps);
        }
        loop {
            let sp = self.span();
            if self.is_word("mut") {
                return Err(Diag::error("E-SYNTAX", sp, "`mut` goes before the type: `target: mut List[Int]`"));
            }
            let (name, _) = self.plain_ident("parameter name")?;
            if !self.is_sym(":") {
                return Err(self.err_expected(&format!("`: Type` after parameter `{}` (parameters always state their type)", name)));
            }
            self.advance();
            let is_mut = if self.is_word("mut") {
                self.advance();
                true
            } else {
                false
            };
            let ty = self.parse_type()?;
            if self.is_sym("=") {
                return Err(Diag::error("E-SYNTAX", self.span(), "there are no default arguments"));
            }
            ps.push(Param { name, ty, is_mut, span: sp });
            if self.is_sym(",") {
                self.advance();
                if self.is_sym(")") {
                    self.advance();
                    break;
                }
                continue;
            }
            self.expect_sym(")")?;
            break;
        }
        Ok(ps)
    }

    /// `{a, b}` or a bare list `a, b` (to the end of the line).
    fn parse_effects(&mut self) -> PResult<EffectsExpr> {
        let mut items = vec![];
        let braced = self.is_sym("{");
        if braced {
            self.advance();
            if self.is_sym("}") {
                self.advance();
                return Ok(EffectsExpr { items });
            }
        }
        loop {
            let (n, _) = self.dotted("an effect label such as fs.read or log")?;
            items.push(n);
            if self.is_sym(",") {
                self.advance();
                continue;
            }
            break;
        }
        if braced {
            self.expect_sym("}")?;
        }
        Ok(EffectsExpr { items })
    }

    pub fn parse_type(&mut self) -> PResult<TypeExpr> {
        let sp = self.span();
        if self.is_word("fn") {
            self.advance();
            self.expect_sym("(")?;
            let mut params = vec![];
            if !self.is_sym(")") {
                loop {
                    let (n, _) = self.plain_ident("parameter name in function type")?;
                    self.expect_sym(":")?;
                    let t = self.parse_type()?;
                    params.push((n, t));
                    if self.is_sym(",") {
                        self.advance();
                        continue;
                    }
                    break;
                }
            }
            self.expect_sym(")")?;
            self.expect_sym("->")?;
            let ret = self.parse_type()?;
            let effects = if self.is_word("effects") {
                self.advance();
                self.parse_effects()?
            } else {
                EffectsExpr::default()
            };
            return Ok(TypeExpr::Fn { params, ret: Box::new(ret), effects, span: sp });
        }
        if self.is_sym("(") {
            return Err(Diag::error("E-SYNTAX", sp, "there are no tuple types; declare a record with `pub type Name:`"));
        }
        let (path, _) = self.dotted("a type")?;
        let mut args = vec![];
        if self.is_sym("[") {
            self.advance();
            loop {
                args.push(self.parse_type()?);
                if self.is_sym(",") {
                    self.advance();
                    continue;
                }
                self.expect_sym("]")?;
                break;
            }
        } else if self.is_sym("<") {
            return Err(Diag::error("E-FOREIGN-SYNTAX", self.span(), "type arguments use square brackets: List[Int], Map[Text, Int]"));
        }
        Ok(TypeExpr::Named { path, args, span: sp })
    }

    fn parse_type_decl(&mut self, public: bool, start: Span) -> PResult<TypeDecl> {
        self.expect_word("type")?;
        let (name, _) = self.plain_ident("type name")?;
        let tparams = self.parse_tparams()?;
        self.skip_legacy_id();
        // one-line form: `type Point(x: Int, y: Int)`
        if self.is_sym("(") {
            self.advance();
            let mut fields = vec![];
            loop {
                let sp = self.span();
                let (fname, _) = self.ident("field name")?;
                self.expect_sym(":")?;
                let ty = self.parse_type()?;
                fields.push(Field { name: fname, ty, span: sp });
                if self.is_sym(",") {
                    self.advance();
                    if !self.is_sym(")") {
                        continue;
                    }
                }
                self.expect_sym(")")?;
                break;
            }
            let end_line = self.last_line();
            self.end_line()?;
            return Ok(TypeDecl { public, name, tparams, why: None, fields, invariants: vec![], span: start, end_line });
        }
        self.open_block(&format!("`type {}`", name))?;
        let mut why = None;
        let mut fields = vec![];
        let mut invariants = vec![];
        loop {
            self.skip_newlines();
            if self.at_block_end() {
                break;
            }
            let sp = self.span();
            if self.is_word("why") && !self.is_sym_at(1, ":") {
                self.advance();
                why = Some(self.text_lit("reason text")?);
                self.end_line()?;
                continue;
            }
            if self.is_word("invariant") {
                self.advance();
                let e = self.parse_expr()?;
                invariants.push(Line { value: e, span: sp });
                self.end_line()?;
                continue;
            }
            let (fname, _) = self.ident("field name")?;
            self.expect_sym(":")?;
            let ty = self.parse_type()?;
            fields.push(Field { name: fname, ty, span: sp });
            self.end_line()?;
        }
        let end_line = self.last_line();
        self.close_block();
        Ok(TypeDecl { public, name, tparams, why, fields, invariants, span: start, end_line })
    }

    fn parse_enum(&mut self, public: bool, start: Span) -> PResult<EnumDecl> {
        self.expect_word("enum")?;
        let (name, _) = self.plain_ident("enum name")?;
        let tparams = self.parse_tparams()?;
        self.skip_legacy_id();
        let mut why = None;
        let mut variants = vec![];
        // one-line form: `enum Status: draft | paid | Failed(reason: Text)`
        if self.is_sym(":") && !matches!(self.peek_at(1), Tok::Newline) {
            self.advance();
            loop {
                let sp = self.span();
                let (vname, _) = self.plain_ident("variant name")?;
                let mut fields = vec![];
                if self.is_sym("(") {
                    self.advance();
                    loop {
                        let fsp = self.span();
                        let (fname, _) = self.ident("variant field name")?;
                        self.expect_sym(":")?;
                        let ty = self.parse_type()?;
                        fields.push(Field { name: fname, ty, span: fsp });
                        if self.is_sym(",") {
                            self.advance();
                            continue;
                        }
                        self.expect_sym(")")?;
                        break;
                    }
                }
                variants.push(Variant { name: vname, fields, span: sp });
                if self.is_sym("|") {
                    self.advance();
                    continue;
                }
                break;
            }
            let end_line = self.last_line();
            self.end_line()?;
            return Ok(EnumDecl { public, name, tparams, why, variants, span: start, end_line });
        }
        self.open_block(&format!("`enum {}`", name))?;
        loop {
            self.skip_newlines();
            if self.at_block_end() {
                break;
            }
            let sp = self.span();
            if self.is_word("why") && matches!(self.peek_at(1), Tok::Text(_)) {
                self.advance();
                why = Some(self.text_lit("reason text")?);
                self.end_line()?;
                continue;
            }
            let (vname, _) = self.plain_ident("variant name")?;
            let mut fields = vec![];
            if self.is_sym("(") {
                self.advance();
                loop {
                    let fsp = self.span();
                    let (fname, _) = self.ident("variant field name")?;
                    self.expect_sym(":")?;
                    let ty = self.parse_type()?;
                    fields.push(Field { name: fname, ty, span: fsp });
                    if self.is_sym(",") {
                        self.advance();
                        continue;
                    }
                    self.expect_sym(")")?;
                    break;
                }
            }
            variants.push(Variant { name: vname, fields, span: sp });
            self.end_line()?;
        }
        let end_line = self.last_line();
        self.close_block();
        Ok(EnumDecl { public, name, tparams, why, variants, span: start, end_line })
    }

    fn parse_const(&mut self, public: bool, start: Span) -> PResult<ConstDecl> {
        self.expect_word("const")?;
        let (name, _) = self.plain_ident("constant name")?;
        self.skip_legacy_id();
        if !self.is_sym(":") {
            return Err(self.err_expected("`: Type` (constants state their type: `const fee: Int = 499`)"));
        }
        self.advance();
        let ty = self.parse_type()?;
        self.expect_sym("=")?;
        let value = self.parse_expr()?;
        self.end_line()?;
        Ok(ConstDecl { public, name, ty, value, span: start })
    }

    fn parse_test(&mut self, is_property: bool, start: Span) -> PResult<TestDecl> {
        self.advance();
        let name = self.text_lit("a test name in double quotes")?;
        self.skip_legacy_id();
        self.open_block(if is_property { "property" } else { "test" })?;
        let mut covers = vec![];
        let mut foralls = vec![];
        let mut lines = vec![];
        loop {
            self.skip_newlines();
            if self.at_block_end() {
                break;
            }
            let sp = self.span();
            if self.is_word("covers") {
                self.advance();
                let (p, _) = self.dotted("the covered function's name")?;
                covers.push(Line { value: p, span: sp });
                self.end_line()?;
                continue;
            }
            if self.is_word("forall") {
                if !is_property {
                    return Err(Diag::error("E-SYNTAX", sp, "`forall` is only allowed in a `property` block"));
                }
                self.advance();
                let (n, _) = self.plain_ident("variable name")?;
                self.expect_sym(":")?;
                let t = self.parse_type()?;
                foralls.push((n, t, sp));
                self.end_line()?;
                continue;
            }
            if self.is_word("let") {
                self.advance();
                let (n, _) = self.plain_ident("binding name")?;
                let ty = if self.is_sym(":") {
                    self.advance();
                    Some(self.parse_type()?)
                } else {
                    None
                };
                self.expect_sym("=")?;
                let value = self.parse_expr()?;
                lines.push(TestLine::Let { name: n, ty, value, span: sp });
                self.end_line()?;
                continue;
            }
            if self.is_word("expect") || self.is_word("assert") {
                self.advance();
                let e = self.parse_expr()?;
                lines.push(TestLine::Expect { expr: e, span: sp });
                self.end_line()?;
                continue;
            }
            return Err(self.err_expected("a test line: covers, forall, let or expect"));
        }
        let end_line = self.last_line();
        self.close_block();
        Ok(TestDecl { is_property, name, covers, foralls, lines, span: start, end_line })
    }

    // ---------------- statements ----------------

    /// Statements until the end of the current indented block (the Dedent is not consumed).
    fn parse_stmts(&mut self) -> PResult<Vec<Stmt>> {
        let mut out = vec![];
        loop {
            self.skip_newlines();
            if self.at_block_end() {
                return Ok(out);
            }
            if matches!(self.peek(), Tok::Indent) {
                return Err(Diag::error("E-INDENT", self.span(), "unexpected indentation: this line is indented further than the block it is in"));
            }
            if let Tok::Ident(w) = self.peek() {
                if w == "elif" || w == "else" || w == "case" {
                    let w = w.clone();
                    return Err(Diag::error("E-SYNTAX", self.span(), format!("`{}` here does not continue an `if`/`match` at the same indentation", w)));
                }
            }
            out.push(self.parse_stmt()?);
        }
    }

    /// `:` then an indented block, or a single simple statement on the same line.
    fn parse_block(&mut self, what: &str) -> PResult<Vec<Stmt>> {
        if self.is_sym(":") && !matches!(self.peek_at(1), Tok::Newline) {
            self.advance();
            if let Tok::Ident(w) = self.peek() {
                if !is_simple_start(w) {
                    return Err(self.err_expected("a simple statement (a nested block goes on its own indented lines)"));
                }
            }
            let s = self.parse_stmt()?;
            return Ok(vec![s]);
        }
        self.open_block(what)?;
        let b = self.parse_stmts()?;
        self.close_block();
        Ok(b)
    }

    fn parse_stmt(&mut self) -> PResult<Stmt> {
        let sp = self.span();
        let w = match self.peek() {
            Tok::Ident(w) => w.clone(),
            _ => String::new(),
        };
        if let Some((found, msg)) = foreign_line_start(&w) {
            // a local that happens to be called `done`, `end`, `loop`... is fine
            let used_as_name = ["=", "(", ".", "[", "+=", "-=", "*=", ","].iter().any(|t| self.is_sym_at(1, t)) || (self.is_sym_at(1, ":") && !matches!(self.peek_at(2), Tok::Newline));
            if !used_as_name {
                return Err(Diag::error("E-FOREIGN-SYNTAX", sp, msg.to_string()).found(found.to_string()));
            }
        }
        let kind = match w.as_str() {
            "let" | "var" | "const" => {
                self.advance();
                let mut mutable = w == "var";
                if self.is_word("mut") {
                    self.advance();
                    mutable = true;
                }
                let (name, nsp) = self.plain_ident("binding name")?;
                let _ = nsp;
                let ty = if self.is_sym(":") {
                    self.advance();
                    Some(self.parse_type()?)
                } else {
                    None
                };
                if !self.is_sym("=") {
                    return Err(self.err_expected("`= value` (bindings are always initialized)"));
                }
                self.advance();
                let value = self.parse_expr()?;
                self.end_line()?;
                StmtKind::Let { name, ty, value, mutable, implicit: false }
            }
            "fn" | "def" => {
                return Err(Diag::error("E-SYNTAX", sp, "functions are declared at the top level of the module, not inside another function").note("for a function value use a closure: `let f = fn(x: Int): x + 1`"));
            }
            "if" => return self.parse_if(sp),
            "match" => return self.parse_match(sp),
            "for" => return self.parse_for(sp),
            "while" => return self.parse_while(sp),
            "return" => {
                self.advance();
                if matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::Dedent) {
                    self.end_line()?;
                    StmtKind::Return(None)
                } else {
                    let e = self.parse_expr()?;
                    self.end_line()?;
                    StmtKind::Return(Some(e))
                }
            }
            "pass" | "break" | "continue" if matches!(self.peek_at(1), Tok::Newline | Tok::Dedent | Tok::Eof) => {
                self.advance();
                match w.as_str() {
                    "pass" => StmtKind::Pass,
                    "break" => StmtKind::Break,
                    _ => StmtKind::Continue,
                }
            }
            "todo" if !self.is_sym_at(1, "=") => {
                self.advance();
                if self.is_sym("(") {
                    // todo("...") — the note is dropped
                    let _ = self.parse_args()?;
                }
                self.end_line()?;
                StmtKind::Todo
            }
            "fail" if self.is_sym_at(1, "(") => {
                self.advance();
                let args = self.parse_args()?;
                let why = match args.as_slice() {
                    [a] if a.name.is_empty() || a.name == "why" => match &a.value.kind {
                        ExprKind::Text(t) => t.clone(),
                        _ => return Err(Diag::error("E-SYNTAX", a.span, "fail takes a text literal: fail(why: \"...\")")),
                    },
                    _ => return Err(Diag::error("E-SYNTAX", sp, "fail takes one reason: fail(why: \"...\")")),
                };
                self.end_line()?;
                StmtKind::Fail(why)
            }
            "ignore" if self.is_sym_at(1, "(") => {
                self.advance();
                let args = self.parse_args()?;
                let mut value = None;
                let mut why = None;
                for (i, a) in args.iter().enumerate() {
                    let n = if a.name.is_empty() {
                        if i == 0 {
                            "value"
                        } else {
                            "why"
                        }
                    } else {
                        a.name.as_str()
                    };
                    match n {
                        "value" => value = Some(a.value.clone()),
                        "why" => match &a.value.kind {
                            ExprKind::Text(t) => why = Some(t.clone()),
                            _ => return Err(Diag::error("E-SYNTAX", a.span, "the reason is a text literal")),
                        },
                        _ => return Err(Diag::error("E-SYNTAX", a.span, "ignore takes value and why")),
                    }
                }
                let (value, why) = match (value, why) {
                    (Some(v), Some(w)) => (v, w),
                    _ => return Err(Diag::error("E-SYNTAX", sp, "write ignore(value: expr, why: \"reason the result does not matter\")")),
                };
                self.end_line()?;
                StmtKind::Ignore { value, why }
            }
            "debug" if self.is_sym_at(1, "(") => {
                self.advance();
                let args = self.parse_args()?;
                if args.len() != 1 {
                    return Err(Diag::error("E-SYNTAX", sp, "debug takes one value: debug(value: x)"));
                }
                self.end_line()?;
                StmtKind::Debug(args[0].value.clone())
            }
            _ => {
                // assignment `name = expr`, `name += expr`, or an expression statement
                if let Tok::Ident(n) = self.peek().clone() {
                    let n_ok = !is_keyword(&n) || n == "result";
                    if n_ok && self.is_sym_at(1, ":") {
                        // `name: T = value`
                        self.advance();
                        self.advance();
                        let ty = self.parse_type()?;
                        if !self.is_sym("=") {
                            return Err(Diag::error("E-SYNTAX", self.span(), format!("a declaration needs a value: `{}: T = value`", n)));
                        }
                        self.advance();
                        let value = self.parse_expr()?;
                        self.end_line()?;
                        return Ok(Stmt { kind: StmtKind::Let { name: n, ty: Some(ty), value, mutable: true, implicit: true }, span: sp, end_line: sp.line });
                    }
                    if n_ok {
                        let op = match self.peek_at(1) {
                            Tok::Sym("=") => Some(None),
                            Tok::Sym("+=") => Some(Some(BinOp::Add)),
                            Tok::Sym("-=") => Some(Some(BinOp::Sub)),
                            Tok::Sym("*=") => Some(Some(BinOp::Mul)),
                            Tok::Sym("/=") => Some(Some(BinOp::Div)),
                            _ => None,
                        };
                        if let Some(op) = op {
                            let nsp = self.advance().span;
                            self.advance();
                            let rhs = self.parse_expr()?;
                            let value = match op {
                                None => rhs,
                                Some(op) => Expr::new(ExprKind::Binary(op, Box::new(Expr::new(ExprKind::Path(vec![n.clone()]), nsp)), Box::new(rhs)), nsp),
                            };
                            self.end_line()?;
                            return Ok(Stmt { kind: StmtKind::Assign { name: n, value }, span: sp, end_line: sp.line });
                        }
                    }
                    if self.is_sym_at(1, ".") && self.field_assign_ahead() {
                        return Err(Diag::error("E-SYNTAX", sp, "fields cannot be assigned; build a new record: `p = Point(x: 1.0, y: p.y)`"));
                    }
                }
                let e = self.parse_expr()?;
                let op = match self.peek() {
                    Tok::Sym("=") => Some(None),
                    Tok::Sym("+=") => Some(Some(BinOp::Add)),
                    Tok::Sym("-=") => Some(Some(BinOp::Sub)),
                    Tok::Sym("*=") => Some(Some(BinOp::Mul)),
                    Tok::Sym("/=") => Some(Some(BinOp::Div)),
                    _ => None,
                };
                if let Some(op) = op {
                    // `xs[i] = v` / `m[k] = v` / `m[k] += v`: a call that changes the collection
                    if let ExprKind::Index(base, key) = &e.kind {
                        if let ExprKind::Path(p) = &base.kind {
                            if p.len() == 1 {
                                let asp = self.advance().span;
                                let rhs = self.parse_expr()?;
                                let value = match op {
                                    None => rhs,
                                    Some(op) => {
                                        let cur = Expr::new(ExprKind::Call { callee: Box::new(Expr::new(ExprKind::Field(Box::new(e.clone()), "unwrap".into()), asp)), args: vec![] }, asp);
                                        Expr::new(ExprKind::Binary(op, Box::new(cur), Box::new(rhs)), asp)
                                    }
                                };
                                self.end_line()?;
                                let mut callee_path = p.clone();
                                callee_path.push("__setitem".into());
                                let call = Expr::new(
                                    ExprKind::Call {
                                        callee: Box::new(Expr::new(ExprKind::Path(callee_path), base.span)),
                                        args: vec![
                                            Arg { name: String::new(), value: (**key).clone(), is_mut: false, span: key.span },
                                            Arg { name: String::new(), value, is_mut: false, span: asp },
                                        ],
                                    },
                                    sp,
                                );
                                return Ok(Stmt { kind: StmtKind::Expr(call), span: sp, end_line: self.last_line() });
                            }
                        }
                    }
                    return Err(Diag::error("E-SYNTAX", self.span(), "only a local name or `local[key]` can be assigned: `name = value`, `xs[i] = value`"));
                }
                self.end_line()?;
                StmtKind::Expr(e)
            }
        };
        Ok(Stmt { kind, span: sp, end_line: self.last_line() })
    }

    fn field_assign_ahead(&self) -> bool {
        let mut i = 0;
        loop {
            match self.peek_at(i) {
                Tok::Ident(_) => {}
                _ => return false,
            }
            i += 1;
            match self.peek_at(i) {
                Tok::Sym(".") => i += 1,
                Tok::Sym("=") | Tok::Sym("+=") | Tok::Sym("-=") => return true,
                _ => return false,
            }
        }
    }

    fn parse_if(&mut self, sp: Span) -> PResult<Stmt> {
        self.advance();
        let mut arms = vec![];
        let cond = self.parse_expr()?;
        let body = self.parse_block("`if`")?;
        arms.push((cond, body, sp));
        let mut else_body = None;
        loop {
            self.skip_newlines();
            let esp = self.span();
            if self.is_word("elif") || (self.is_word("else") && self.is_word_at(1, "if")) {
                if self.is_word("else") {
                    self.advance();
                }
                self.advance();
                let c = self.parse_expr()?;
                let b = self.parse_block("`elif`")?;
                arms.push((c, b, esp));
                continue;
            }
            if self.is_word("else") {
                self.advance();
                let b = self.parse_block("`else`")?;
                else_body = Some((b, esp));
            }
            break;
        }
        Ok(Stmt { kind: StmtKind::If { arms, else_body }, span: sp, end_line: self.last_line() })
    }

    fn parse_match(&mut self, sp: Span) -> PResult<Stmt> {
        self.advance();
        let scrutinee = self.parse_expr()?;
        self.open_block("`match`")?;
        let mut arms = vec![];
        let mut else_body = None;
        loop {
            self.skip_newlines();
            if self.at_block_end() {
                break;
            }
            let asp = self.span();
            let is_wild = (self.is_word("case") && self.is_word_at(1, "_") && self.is_sym_at(2, ":")) || self.is_word("else");
            if is_wild {
                if else_body.is_some() {
                    return Err(Diag::error("E-SYNTAX", asp, "a match has at most one `case _:` arm"));
                }
                if self.is_word("case") {
                    self.advance();
                }
                self.advance();
                let body = self.parse_block("`case _`")?;
                else_body = Some((body, asp));
                continue;
            }
            if self.is_word("case") {
                if else_body.is_some() {
                    return Err(Diag::error("E-SYNTAX", asp, "`case _:` must be the last arm"));
                }
                self.advance();
                let pattern = self.parse_pattern()?;
                if self.is_word("if") {
                    return Err(Diag::error("E-SYNTAX", self.span(), "no guards on case arms: test the condition with `if` inside the arm"));
                }
                let body = self.parse_block("`case`")?;
                arms.push(Arm { pattern, body, span: asp });
                continue;
            }
            return Err(self.err_expected("`case Pattern:` (each arm of a match starts with `case`)"));
        }
        self.close_block();
        if arms.is_empty() {
            return Err(Diag::error("E-SYNTAX", sp, "a match needs `case Pattern:` arms"));
        }
        Ok(Stmt { kind: StmtKind::Match { scrutinee, arms, else_body }, span: sp, end_line: self.last_line() })
    }

    fn parse_pattern(&mut self) -> PResult<Pattern> {
        let sp = self.span();
        match self.peek().clone() {
            Tok::Int(i) => {
                self.advance();
                Ok(Pattern::Int(i, sp))
            }
            Tok::Sym("-") => {
                self.advance();
                if let Tok::Int(i) = self.peek().clone() {
                    self.advance();
                    Ok(Pattern::Int(-i, sp))
                } else {
                    Err(self.err_expected("an integer"))
                }
            }
            Tok::Text(s) => {
                self.advance();
                Ok(Pattern::Text(s, sp))
            }
            Tok::Ident(w) if matches!(w.as_str(), "true" | "false" | "True" | "False") => {
                self.advance();
                Ok(Pattern::Bool(w.eq_ignore_ascii_case("true"), sp))
            }
            Tok::Ident(_) => {
                let (path, _) = self.dotted("a variant such as Shape.circle or some")?;
                let mut fields = vec![];
                if self.is_sym("(") {
                    self.advance();
                    loop {
                        let fsp = self.span();
                        let (first, _) = self.ident("binding name")?;
                        if self.is_sym(":") || self.is_sym("=") {
                            self.advance();
                            let (bind, _) = self.ident("binding name or _")?;
                            fields.push((first, bind, fsp));
                        } else {
                            if self.is_sym("(") {
                                return Err(Diag::error("E-SYNTAX", self.span(), "no nested patterns: bind the field to a name and `match` it inside the arm"));
                            }
                            fields.push((String::new(), first, fsp));
                        }
                        if self.is_sym(",") {
                            self.advance();
                            continue;
                        }
                        self.expect_sym(")")?;
                        break;
                    }
                }
                Ok(Pattern::Variant { path, fields, span: sp })
            }
            _ => Err(self.err_expected("a pattern: a variant (e.g. Shape.circle(radius: r)), an Int, a Text or a Bool literal")),
        }
    }

    fn parse_for(&mut self, sp: Span) -> PResult<Stmt> {
        self.advance();
        let (mut var, vsp) = self.plain_ident("loop variable")?;
        let mut pair: Option<(String, String)> = None;
        if self.is_sym(",") {
            self.advance();
            let (second, _) = self.plain_ident("loop variable")?;
            pair = Some((var.clone(), second));
        }
        let ty = if self.is_sym(":") {
            self.advance();
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect_word("in")?;
        let iter = if self.is_word("range") && self.is_sym_at(1, "(") {
            let rsp = self.span();
            self.advance();
            let args = self.parse_args()?;
            match args.len() {
                1 => ForIter::Range { lo: Expr::new(ExprKind::Int(0), rsp), hi: args[0].value.clone(), inclusive: false },
                2 => ForIter::Range { lo: args[0].value.clone(), hi: args[1].value.clone(), inclusive: false },
                _ => return Err(Diag::error("E-SYNTAX", rsp, "range takes (end) or (start, end); there is no step: use `while`")),
            }
        } else {
            let lo = self.parse_expr()?;
            if self.is_sym("..<") || self.is_sym("..=") {
                let inclusive = self.is_sym("..=");
                self.advance();
                let hi = self.parse_expr()?;
                ForIter::Range { lo, hi, inclusive }
            } else {
                ForIter::Expr(lo)
            }
        };
        let mut iter = iter;
        let mut body = self.parse_block("`for`")?;
        if let Some((a, b)) = pair {
            // `for k, v in m.items()` and `for i, x in enumerate(xs)`: one loop variable, two lets
            let (fa, fb, name) = match &mut iter {
                ForIter::Expr(e) => match pair_kind(e) {
                    Some(k) => k,
                    None => return Err(Diag::error("E-SYNTAX", vsp, "two loop variables work with `m.items()` (key, value) and `enumerate(xs)` (index, value)")),
                },
                ForIter::Range { .. } => return Err(Diag::error("E-SYNTAX", vsp, "a range loop has one variable")),
            };
            var = name.to_string();
            let mut lets = vec![];
            for (n, f) in [(a, fa), (b, fb)] {
                if n == "_" {
                    continue;
                }
                let value = Expr::new(ExprKind::Path(vec![var.clone(), f.to_string()]), vsp);
                lets.push(Stmt { kind: StmtKind::Let { name: n, ty: None, value, mutable: false, implicit: false }, span: vsp, end_line: vsp.line });
            }
            lets.extend(body);
            body = lets;
        }
        Ok(Stmt { kind: StmtKind::For { var, ty, iter, body }, span: sp, end_line: self.last_line() })
    }

    fn parse_while(&mut self, sp: Span) -> PResult<Stmt> {
        self.advance();
        let cond = self.parse_expr()?;
        let bound = if self.is_word("bound") {
            self.advance();
            self.parse_expr()?
        } else {
            Expr::new(ExprKind::Int(DEFAULT_WHILE_BOUND), sp)
        };
        let body = self.parse_block("`while`")?;
        Ok(Stmt { kind: StmtKind::While { cond, bound, body }, span: sp, end_line: self.last_line() })
    }

    // ---------------- expressions ----------------

    pub fn parse_expr(&mut self) -> PResult<Expr> {
        let e = self.parse_bin(1)?;
        if self.is_word("if") {
            // `a if cond else b`
            self.advance();
            let c = self.parse_bin(1)?;
            if !self.is_word("else") {
                return Err(Diag::error("E-SYNTAX", self.span(), "a conditional expression needs `else`: `a if cond else b`"));
            }
            self.advance();
            let b = self.parse_expr()?;
            let sp = e.span;
            return Ok(Expr::new(ExprKind::Cond(Box::new(c), Box::new(e), Box::new(b)), sp));
        }
        Ok(e)
    }

    fn peek_binop(&self) -> Option<BinOp> {
        Some(match self.peek() {
            Tok::Sym("+") => BinOp::Add,
            Tok::Sym("-") => BinOp::Sub,
            Tok::Sym("*") => BinOp::Mul,
            Tok::Sym("/") => BinOp::Div,
            Tok::Sym("//") => BinOp::IntDiv,
            Tok::Sym("%") => BinOp::Mod,
            Tok::Sym("==") => BinOp::Eq,
            Tok::Sym("!=") => BinOp::Ne,
            Tok::Sym("<") => BinOp::Lt,
            Tok::Sym("<=") => BinOp::Le,
            Tok::Sym(">") => BinOp::Gt,
            Tok::Sym(">=") => BinOp::Ge,
            Tok::Sym("++") => BinOp::Concat,
            Tok::Sym("&&") => BinOp::And,
            Tok::Sym("||") => BinOp::Or,
            Tok::Ident(w) if w == "and" => BinOp::And,
            Tok::Ident(w) if w == "or" => BinOp::Or,
            Tok::Ident(w) if w == "div" => BinOp::IntDiv,
            Tok::Ident(w) if w == "mod" => BinOp::Mod,
            _ => return None,
        })
    }

    fn parse_bin(&mut self, min_prec: u8) -> PResult<Expr> {
        let mut lhs = self.parse_unary(min_prec)?;
        loop {
            let op = match self.peek_binop() {
                Some(op) if op.prec() >= min_prec => op,
                _ => {
                    if self.is_word("is") {
                        return Err(Diag::error("E-FOREIGN-SYNTAX", self.span(), "`is` is Python; compare with `==` (and `is not` with `!=`)").replace_fix("=="));
                    }
                    if self.is_word("in") && min_prec <= 4 {
                        return Err(Diag::error("E-SYNTAX", self.span(), "no `in` operator: use xs.contains(x), m.contains_key(k) or text.contains(part)"));
                    }
                    return Ok(lhs);
                }
            };
            self.advance();
            let rhs = self.parse_bin(op.prec() + 1)?;
            if op.prec() == 4 {
                if let Some(op2) = self.peek_binop() {
                    if op2.prec() == 4 {
                        return Err(Diag::error("E-SYNTAX", self.span(), "comparisons do not chain: write `a < b and b < c`"));
                    }
                }
            }
            let lsp = lhs.span;
            lhs = Expr::new(ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)), lsp);
        }
    }

    fn parse_unary(&mut self, min_prec: u8) -> PResult<Expr> {
        let sp = self.span();
        if self.is_word("not") || self.is_sym("!") {
            self.advance();
            let e = self.parse_bin(3.max(min_prec))?;
            return Ok(Expr::new(ExprKind::Not(Box::new(e)), sp));
        }
        if self.is_sym("-") {
            self.advance();
            let e = self.parse_unary(8)?;
            return Ok(match e.kind {
                ExprKind::Int(i) => Expr::new(ExprKind::Int(-i), sp),
                ExprKind::Float(f) => Expr::new(ExprKind::Float(-f), sp),
                k => Expr::new(ExprKind::Neg(Box::new(Expr::new(k, e.span))), sp),
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> PResult<Expr> {
        let mut e = self.parse_primary()?;
        loop {
            if self.is_sym("(") {
                let args = self.parse_args()?;
                let sp = e.span;
                e = Expr::new(ExprKind::Call { callee: Box::new(e), args }, sp);
                continue;
            }
            if self.is_sym("?") {
                self.advance();
                let sp = e.span;
                e = Expr::new(ExprKind::Try(Box::new(e)), sp);
                continue;
            }
            if self.is_sym(".") {
                self.advance();
                let (f, _) = self.ident("field or function name")?;
                let sp = e.span;
                let id = e.id;
                e = match e.kind {
                    ExprKind::Path(mut p) => {
                        p.push(f);
                        Expr { kind: ExprKind::Path(p), span: sp, id }
                    }
                    k => Expr::new(ExprKind::Field(Box::new(Expr { kind: k, span: sp, id }), f), sp),
                };
                continue;
            }
            if self.is_sym("[") {
                self.advance();
                if self.is_sym(":") || self.is_sym("]") {
                    return Err(Diag::error("E-SYNTAX", self.span(), "no slice syntax: use xs.slice(from, to) or text.slice(from, to)"));
                }
                let idx = self.parse_expr()?;
                if self.is_sym(":") {
                    return Err(Diag::error("E-SYNTAX", self.span(), "no slice syntax: use xs.slice(from, to) or text.slice(from, to)"));
                }
                self.expect_sym("]")?;
                let sp = e.span;
                e = Expr::new(ExprKind::Index(Box::new(e), Box::new(idx)), sp);
                continue;
            }
            return Ok(e);
        }
    }

    fn parse_args(&mut self) -> PResult<Vec<Arg>> {
        self.expect_sym("(")?;
        let mut args = vec![];
        if self.is_sym(")") {
            self.advance();
            return Ok(args);
        }
        loop {
            let sp = self.span();
            let named = matches!(self.peek(), Tok::Ident(_)) && (self.is_sym_at(1, ":") || self.is_sym_at(1, "="));
            if named {
                let (name, _) = self.ident("argument name")?;
                self.advance();
                let is_mut = if self.is_word("mut") {
                    self.advance();
                    true
                } else {
                    false
                };
                let value = self.parse_expr()?;
                args.push(Arg { name, value, is_mut, span: sp });
            } else {
                let is_mut = if self.is_word("mut") {
                    self.advance();
                    true
                } else {
                    false
                };
                let value = self.parse_expr()?;
                args.push(Arg { name: String::new(), value, is_mut, span: sp });
            }
            if self.is_sym(",") {
                self.advance();
                if self.is_sym(")") {
                    self.advance();
                    break;
                }
                continue;
            }
            self.expect_sym(")")?;
            break;
        }
        Ok(args)
    }

    /// `fn(x: T, y) -> U effects {..}: body` or `lambda x, y: body`.
    fn parse_closure(&mut self, lambda: bool) -> PResult<ExprKind> {
        self.advance();
        let mut params = vec![];
        if lambda {
            while !self.is_sym(":") {
                let (n, sp) = self.plain_ident("lambda parameter")?;
                params.push(ClosureParam { name: n, ty: None, span: sp });
                if self.is_sym(",") {
                    self.advance();
                } else {
                    break;
                }
            }
        } else {
            self.expect_sym("(")?;
            while !self.is_sym(")") {
                let (n, sp) = self.plain_ident("closure parameter")?;
                let ty = if self.is_sym(":") {
                    self.advance();
                    Some(self.parse_type()?)
                } else {
                    None
                };
                params.push(ClosureParam { name: n, ty, span: sp });
                if self.is_sym(",") {
                    self.advance();
                } else {
                    break;
                }
            }
            self.expect_sym(")")?;
        }
        let ret = if self.is_sym("->") {
            self.advance();
            Some(self.parse_type()?)
        } else {
            None
        };
        let effects = if self.is_word("effects") {
            self.advance();
            Some(self.parse_effects()?)
        } else {
            None
        };
        if !self.is_sym(":") {
            return Err(self.err_expected("`:` and the closure's result expression, e.g. fn(x: Int): x + 1"));
        }
        self.advance();
        let body = self.parse_expr()?;
        Ok(ExprKind::Closure { params, ret, effects, body: Box::new(body) })
    }

    fn parse_primary(&mut self) -> PResult<Expr> {
        let sp = self.span();
        let t = self.peek().clone();
        let kind = match t {
            Tok::Int(i) => {
                self.advance();
                ExprKind::Int(i)
            }
            Tok::Float(f) => {
                self.advance();
                ExprKind::Float(f)
            }
            Tok::Text(s) => {
                self.advance();
                ExprKind::Text(s)
            }
            Tok::FStr(parts) => {
                // f"a{x}b" is "a" + str(x) + "b"
                self.advance();
                let mut acc: Option<Expr> = None;
                for (is_expr, text) in parts {
                    let piece = if is_expr {
                        let mut inner = parse_expr_text(&text).map_err(|mut d| {
                            d.span = sp;
                            d
                        })?;
                        inner.span = sp;
                        let callee = Expr::new(ExprKind::Path(vec!["str".into()]), sp);
                        Expr::new(ExprKind::Call { callee: Box::new(callee), args: vec![Arg { name: String::new(), value: inner, is_mut: false, span: sp }] }, sp)
                    } else {
                        Expr::new(ExprKind::Text(text), sp)
                    };
                    acc = Some(match acc {
                        None => piece,
                        Some(a) => Expr::new(ExprKind::Binary(BinOp::Concat, Box::new(a), Box::new(piece)), sp),
                    });
                }
                match acc {
                    Some(e) => e.kind,
                    None => ExprKind::Text(String::new()),
                }
            }
            Tok::Sym("(") => {
                self.advance();
                let e = self.parse_expr()?;
                if self.is_sym(",") {
                    return Err(Diag::error("E-SYNTAX", self.span(), "there are no tuples; declare a record type"));
                }
                self.expect_sym(")")?;
                ExprKind::Paren(Box::new(e))
            }
            Tok::Sym("[") => {
                self.advance();
                let mut items = vec![];
                // `["a": 1, "b": 2]` is a map (the form a shell heredoc lets through: `{"` is not);
                // `[:]` is the empty one
                if self.is_sym(":") && self.is_sym_at(1, "]") {
                    self.advance();
                    self.advance();
                    return Ok(Expr::new(ExprKind::Map(vec![]), sp));
                }
                let mut pairs: Vec<(Expr, Expr)> = vec![];
                while !self.is_sym("]") {
                    let first = self.parse_expr()?;
                    if self.is_sym(":") && items.is_empty() {
                        self.advance();
                        let v = self.parse_expr()?;
                        pairs.push((first, v));
                        if self.is_sym(",") {
                            self.advance();
                            continue;
                        }
                        break;
                    }
                    if !pairs.is_empty() {
                        return Err(Diag::error("E-SYNTAX", self.span(), "a map literal has `key: value` in every place: [\"a\": 1, \"b\": 2]"));
                    }
                    items.push(first);
                    if self.is_word("for") {
                        return Err(Diag::error("E-FOREIGN-SYNTAX", self.span(), "no list comprehensions: use a `for` loop with xs.push(x), or xs.map(fn(x): ...) / xs.filter(fn(x): ...)"));
                    }
                    if self.is_sym(",") {
                        self.advance();
                        continue;
                    }
                    break;
                }
                self.expect_sym("]")?;
                if !pairs.is_empty() {
                    ExprKind::Map(pairs)
                } else {
                    ExprKind::List(items)
                }
            }
            Tok::Sym("{") => {
                self.advance();
                let mut items = vec![];
                while !self.is_sym("}") {
                    let k = self.parse_expr()?;
                    if self.is_sym(",") || self.is_sym("}") {
                        return Err(Diag::error("E-SYNTAX", self.span(), "no set literals: use std.set.from_list(xs: [...])"));
                    }
                    self.expect_sym(":")?;
                    let v = self.parse_expr()?;
                    items.push((k, v));
                    if self.is_sym(",") {
                        self.advance();
                        continue;
                    }
                    break;
                }
                self.expect_sym("}")?;
                ExprKind::Map(items)
            }
            Tok::Ident(w) => match w.as_str() {
                "true" | "false" | "True" | "False" => {
                    self.advance();
                    ExprKind::Bool(w.eq_ignore_ascii_case("true"))
                }
                "result" if self.in_ensures => {
                    self.advance();
                    ExprKind::Result
                }
                "old" => {
                    self.advance();
                    self.expect_sym("(")?;
                    let e = self.parse_expr()?;
                    self.expect_sym(")")?;
                    ExprKind::Old(Box::new(e))
                }
                "fn" => self.parse_closure(false)?,
                "lambda" => self.parse_closure(true)?,
                "if" => {
                    return Err(Diag::error("E-SYNTAX", sp, "`if` is a statement, not an expression (no ternary): assign a `var` in each branch, or return"));
                }
                "match" => {
                    return Err(Diag::error("E-SYNTAX", sp, "`match` is a statement, not an expression: `return` or assign a `var` inside each case"));
                }
                _ if is_keyword(&w) && w != "result" => {
                    return Err(self.err_expected("an expression"));
                }
                _ => {
                    self.advance();
                    ExprKind::Path(vec![w])
                }
            },
            _ => return Err(self.err_expected("an expression")),
        };
        Ok(Expr::new(kind, sp))
    }
}

/// Parse a standalone expression (used by `agentlang eval --expr`).
pub fn parse_expr_text(src: &str) -> Result<Expr, Diag> {
    let toks = crate::lexer::lex(src)?;
    let mut p = Parser::new(&toks);
    let e = p.parse_expr()?;
    p.skip_newlines();
    if !matches!(p.peek(), Tok::Eof) {
        return Err(p.err_expected("end of expression"));
    }
    Ok(e)
}

/// Parse a std function header fragment: `[T, e] (xs: List[T]) -> Int`
pub fn parse_sig_text(src: &str) -> Result<(Vec<String>, Vec<Param>, TypeExpr), Diag> {
    let toks = crate::lexer::lex(src)?;
    let mut p = Parser::new(&toks);
    let tps = p.parse_tparams()?;
    let params = p.parse_params()?;
    p.expect_sym("->")?;
    let ret = p.parse_type()?;
    Ok((tps, params, ret))
}

pub fn parse_effects_text(src: &str) -> Result<EffectsExpr, Diag> {
    let toks = crate::lexer::lex(src)?;
    let mut p = Parser::new(&toks);
    p.parse_effects()
}

/// Which two-variable loop this is; rewrites `enumerate(xs)` / `m.items()` to the method forms.
fn pair_kind(e: &mut Expr) -> Option<(&'static str, &'static str, &'static str)> {
    if let ExprKind::Call { callee, args } = &mut e.kind {
        // enumerate(xs) -> xs.enumerate()
        if let ExprKind::Path(p) = &callee.kind {
            if p.len() == 1 && p[0] == "enumerate" && args.len() == 1 {
                let recv = args.remove(0).value;
                let sp = callee.span;
                **callee = Expr::new(ExprKind::Field(Box::new(recv), "enumerate".into()), sp);
                return Some(("index", "value", "item"));
            }
            match p.last().map(|s| s.as_str()) {
                Some("enumerate") => return Some(("index", "value", "item")),
                Some("items") | Some("entries") => return Some(("key", "value", "entry")),
                _ => {}
            }
        }
        if let ExprKind::Field(_, m) = &callee.kind {
            match m.as_str() {
                "enumerate" => return Some(("index", "value", "item")),
                "items" | "entries" => return Some(("key", "value", "entry")),
                _ => {}
            }
        }
    }
    None
}
