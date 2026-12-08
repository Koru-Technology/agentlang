//! Name resolution, types, effects, taint, mutation and flow checks. Each function is checked on its own:
//! there is no inference across function boundaries.

use crate::ast::*;
use crate::diag::{nearest, Diag, Span};
use crate::printer::{is_effect_var, Printer};
use crate::stdlib;
use crate::types::*;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug)]
pub struct FnInfo {
    pub path: String,
    pub module: String,
    pub tparams: Vec<String>,
    pub evars: Vec<String>,
    pub params: Vec<(String, Ty, bool)>,
    pub ret: Ty,
    pub effects: EffSet,
    pub public: bool,
    pub is_std: bool,
    pub literal: Vec<String>,
    pub doc: String,
    pub file: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct RecordInfo {
    pub path: String,
    pub module: String,
    pub tparams: Vec<String>,
    pub fields: Vec<(String, Ty)>,
    pub public: bool,
    pub is_std: bool,
    pub opaque: bool,
}

#[derive(Clone, Debug)]
pub struct EnumInfo {
    pub path: String,
    pub module: String,
    pub tparams: Vec<String>,
    pub variants: Vec<(String, Vec<(String, Ty)>)>,
    pub public: bool,
    pub is_std: bool,
}

#[derive(Clone, Debug)]
pub struct ConstInfo {
    pub path: String,
    pub module: String,
    pub ty: Ty,
    pub public: bool,
    pub is_std: bool,
}

#[derive(Default)]
pub struct Globals {
    pub fns: HashMap<String, FnInfo>,
    pub records: HashMap<String, RecordInfo>,
    pub enums: HashMap<String, EnumInfo>,
    pub consts: HashMap<String, ConstInfo>,
    pub roots: BTreeSet<String>,
}

impl Globals {
    pub fn all_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.fns.keys().cloned().collect();
        v.extend(self.records.keys().cloned());
        v.extend(self.enums.keys().cloned());
        v.extend(self.consts.keys().cloned());
        for e in self.enums.values() {
            for (vn, _) in &e.variants {
                v.push(format!("{}.{}", e.path, vn));
            }
        }
        v.sort();
        v
    }
    pub fn type_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.records.keys().cloned().collect();
        v.extend(self.enums.keys().cloned());
        v.sort();
        v
    }
}

/// Per-item facts produced by the checker, used by lints, queries and review views.
#[derive(Default, Clone, Debug)]
pub struct ItemFacts {
    pub refs: BTreeSet<String>,
    pub has_todo: bool,
    pub has_debug: bool,
    pub trust_points: Vec<String>,
    pub errors: usize,
}

/// Loose source made strict: what the checker inferred, applied by `elaborate` before the program
/// runs and written back to the file by `agentlang fix`. Keys are expression ids.
#[derive(Default, Clone, Debug)]
pub struct Elaboration {
    /// whole-expression replacements: methods, builtins, positional arguments, indexing, `+` on Text
    pub rewrites: HashMap<u32, Expr>,
    /// inferred `let` types, keyed by the id of the bound value
    pub let_types: HashMap<u32, TypeExpr>,
    /// inferred loop-variable types, keyed by the id of the iterated expression
    pub for_types: HashMap<u32, TypeExpr>,
    /// inferred closure signatures (parameter types, return type, effects)
    pub closures: HashMap<u32, (Vec<TypeExpr>, TypeExpr, EffectsExpr)>,
    /// `var` bindings that are never reassigned (printed as `let`), keyed by the bound value's id
    pub var_to_let: BTreeSet<u32>,
    /// inferred effects of functions written without an `effects` line, by function path
    pub fn_effects: BTreeMap<String, EffectsExpr>,
    /// `case _:` on an enum match stands for these variants (path, field names), keyed by the
    /// scrutinee's id: the stored form lists them, so a variant added later breaks the match
    pub match_else: HashMap<u32, Vec<(String, Vec<String>)>>,
}

impl Elaboration {
    pub fn extend(&mut self, o: Elaboration) {
        self.rewrites.extend(o.rewrites);
        self.let_types.extend(o.let_types);
        self.for_types.extend(o.for_types);
        self.closures.extend(o.closures);
        self.var_to_let.extend(o.var_to_let);
        self.fn_effects.extend(o.fn_effects);
        self.match_else.extend(o.match_else);
    }
}

#[derive(Default)]
struct ElabRaw {
    rewrites: HashMap<u32, Expr>,
    let_types: Vec<(u32, Ty, Span, String)>,
    for_types: Vec<(u32, Ty, Span, String)>,
    closures: Vec<(u32, Vec<Ty>, Ty, EffSet)>,
    var_to_let: BTreeSet<u32>,
    match_else: HashMap<u32, Vec<(String, Vec<String>)>>,
}

pub fn eff_to_expr(e: &EffSet) -> EffectsExpr {
    let mut items: Vec<String> = e.labels.iter().cloned().collect();
    items.extend(e.vars.iter().filter(|v| !v.starts_with('\'')).cloned());
    EffectsExpr { items }
}

/// A fully known type as source syntax; None while it still contains unknowns.
pub fn ty_to_texpr(t: &Ty) -> Option<TypeExpr> {
    let named = |p: &str, args: Vec<TypeExpr>| TypeExpr::Named { path: p.to_string(), args, span: Span::default() };
    Some(match t {
        Ty::Int => named("Int", vec![]),
        Ty::Float => named("Float", vec![]),
        Ty::Bool => named("Bool", vec![]),
        Ty::Text => named("Text", vec![]),
        Ty::Bytes => named("Bytes", vec![]),
        Ty::Unit => named("Unit", vec![]),
        Ty::List(x) => named("List", vec![ty_to_texpr(x)?]),
        Ty::Set(x) => named("Set", vec![ty_to_texpr(x)?]),
        Ty::Untrusted(x) => named("Untrusted", vec![ty_to_texpr(x)?]),
        Ty::Map(k, v) => named("Map", vec![ty_to_texpr(k)?, ty_to_texpr(v)?]),
        Ty::Named(p, args) => named(p, args.iter().map(ty_to_texpr).collect::<Option<Vec<_>>>()?),
        Ty::Param(n) => named(n, vec![]),
        Ty::Fn(f) => TypeExpr::Fn {
            params: f.params.iter().map(|(n, t)| Some((n.clone(), ty_to_texpr(t)?))).collect::<Option<Vec<_>>>()?,
            ret: Box::new(ty_to_texpr(&f.ret)?),
            effects: eff_to_expr(&f.effects),
            span: Span::default(),
        },
        Ty::Var(_) | Ty::Error => return None,
    })
}

pub struct CheckOutput {
    pub elab: Elaboration,
    pub diags: Vec<Diag>,
    pub facts: BTreeMap<String, ItemFacts>,
    /// item paths whose module has blocking errors (types/names/effects): they are not run
    pub blocked_modules: BTreeSet<String>,
}

// ------------------------------------------------------------------------------------------------
// building the global table

fn snake(s: &str) -> bool {
    let mut cs = s.chars();
    matches!(cs.next(), Some(c) if c.is_ascii_lowercase())
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !s.contains("__")
        && !s.ends_with('_')
}
fn pascal(s: &str) -> bool {
    let mut cs = s.chars();
    matches!(cs.next(), Some(c) if c.is_ascii_uppercase()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}
pub fn to_snake(s: &str) -> String {
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 && !o.ends_with('_') {
                o.push('_');
            }
            o.push(c.to_ascii_lowercase());
        } else if c == '-' {
            o.push('_');
        } else {
            o.push(c);
        }
    }
    o.trim_matches('_').replace("__", "_")
}
pub fn to_pascal(s: &str) -> String {
    s.split('_')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            match c.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

pub struct TypeScope<'a> {
    pub tparams: &'a [String],
}

pub fn resolve_type(g: &Globals, t: &TypeExpr, sc: &TypeScope, evars: &[String]) -> Result<Ty, Diag> {
    match t {
        TypeExpr::Fn { params, ret, effects, span } => {
            let mut ps = vec![];
            for (n, pt) in params {
                ps.push((n.clone(), resolve_type(g, pt, sc, evars)?));
            }
            let r = resolve_type(g, ret, sc, evars)?;
            let e = resolve_effects(effects, evars, *span)?;
            Ok(Ty::Fn(Box::new(FnTy { params: ps, ret: r, effects: e })))
        }
        TypeExpr::Named { path, args, span } => {
            let mut a = vec![];
            for x in args {
                a.push(resolve_type(g, x, sc, evars)?);
            }
            let arity = |n: usize| -> Result<(), Diag> {
                if a.len() != n {
                    Err(Diag::error("E-TYPE-ARITY", *span, format!("`{}` takes {} type argument(s), found {}", path, n, a.len())))
                } else {
                    Ok(())
                }
            };
            let simple = |ty: Ty| -> Result<Ty, Diag> {
                arity(0)?;
                Ok(ty)
            };
            match path.as_str() {
                "Int" => simple(Ty::Int),
                "Float" => simple(Ty::Float),
                "Bool" => simple(Ty::Bool),
                "Text" => simple(Ty::Text),
                "Bytes" => simple(Ty::Bytes),
                "Unit" => simple(Ty::Unit),
                "List" => {
                    arity(1)?;
                    Ok(Ty::List(Box::new(a[0].clone())))
                }
                "Set" => {
                    arity(1)?;
                    Ok(Ty::Set(Box::new(a[0].clone())))
                }
                "Untrusted" => {
                    arity(1)?;
                    Ok(Ty::Untrusted(Box::new(a[0].clone())))
                }
                "Map" => {
                    arity(2)?;
                    Ok(Ty::Map(Box::new(a[0].clone()), Box::new(a[1].clone())))
                }
                p if sc.tparams.iter().any(|t| t == p) => {
                    arity(0)?;
                    Ok(Ty::Param(p.to_string()))
                }
                p => {
                    if let Some(r) = g.records.get(p) {
                        arity(r.tparams.len())?;
                        return Ok(Ty::Named(p.to_string(), a));
                    }
                    if let Some(e) = g.enums.get(p) {
                        arity(e.tparams.len())?;
                        return Ok(Ty::Named(p.to_string(), a));
                    }
                    let mut d = Diag::error("E-TYPE-UNKNOWN", *span, format!("unknown type `{}`", p)).found(p.to_string());
                    if let Some(h) = foreign_type_hint(p) {
                        d = d.note(format!("`{}` is not a Agentlang type; write {}", p, h)).replace_fix(h.to_string());
                    } else {
                        let mut cands = g.type_names();
                        cands.extend(PRIMITIVES.iter().map(|s| s.to_string()));
                        for b in ["List", "Map", "Set", "Untrusted"] {
                            cands.push(b.to_string());
                        }
                        let near = nearest(p, cands.iter(), 3);
                        if !near.is_empty() {
                            d = d.replace_fix(near[0].clone()).note(format!("did you mean: {}", near.join(", ")));
                        }
                        if !p.contains('.') {
                            d = d.note("types declared in modules are written fully qualified, e.g. app.geo.Shape");
                        }
                    }
                    Err(d)
                }
            }
        }
    }
}

pub fn resolve_effects(e: &EffectsExpr, evars: &[String], span: Span) -> Result<EffSet, Diag> {
    let mut s = EffSet::default();
    for it in &e.items {
        if EFFECT_LABELS.contains(&it.as_str()) {
            s.labels.insert(it.clone());
        } else if evars.iter().any(|v| v == it) {
            s.vars.insert(it.clone());
        } else {
            let labels: Vec<String> = EFFECT_LABELS.iter().map(|s| s.to_string()).collect();
            let near = nearest(it, labels.iter(), 3);
            let mut d = Diag::error("E-EFFECT-UNKNOWN", span, format!("unknown effect `{}`", it))
                .note(format!("effect labels are: {}", EFFECT_LABELS.join(", ")));
            if is_effect_var(it) {
                d = d.note(format!("an effect variable must be declared in the function's brackets: fn name[T, {}] ...", it));
            }
            if !near.is_empty() {
                d = d.replace_fix(near[0].clone());
            }
            return Err(d);
        }
    }
    Ok(s)
}

fn split_tparams(tps: &[String]) -> (Vec<String>, Vec<String>) {
    let mut t = vec![];
    let mut e = vec![];
    for p in tps {
        if is_effect_var(p) {
            e.push(p.clone());
        } else {
            t.push(p.clone());
        }
    }
    (t, e)
}

pub fn std_modules() -> Vec<Module> {
    let mut out = vec![];
    for (name, src) in stdlib::STD_TYPES {
        let (m, ds) = crate::project::parse_source(&format!("<{}>", name), src);
        assert!(ds.is_empty(), "std parse error in {}: {:?}", name, ds);
        out.push(m.unwrap());
    }
    out
}

/// Register std + project declarations. Returns diagnostics for declaration-level problems.
pub fn build_globals(modules: &[&Module], std_mods: &[Module]) -> (Globals, Vec<Diag>) {
    let mut g = Globals::default();
    let mut diags = vec![];
    g.roots.insert("std".into());
    for m in modules {
        g.roots.insert(m.path.split('.').next().unwrap_or("").to_string());
    }
    let all: Vec<(&Module, bool)> = std_mods.iter().map(|m| (m, true)).chain(modules.iter().map(|m| (*m, false))).collect();
    // pass 1: type names
    for (m, is_std) in &all {
        for it in &m.items {
            let path = format!("{}.{}", m.path, it.name());
            match it {
                Item::Type(t) => {
                    g.records.insert(
                        path.clone(),
                        RecordInfo { path, module: m.path.clone(), tparams: t.tparams.clone(), fields: vec![], public: t.public, is_std: *is_std, opaque: false },
                    );
                }
                Item::Enum(e) => {
                    g.enums.insert(
                        path.clone(),
                        EnumInfo { path, module: m.path.clone(), tparams: e.tparams.clone(), variants: vec![], public: e.public, is_std: *is_std },
                    );
                }
                _ => {}
            }
        }
    }
    for p in stdlib::STD_OPAQUE {
        let module = p.rsplitn(2, '.').nth(1).unwrap_or("").to_string();
        g.records.insert(
            p.to_string(),
            RecordInfo { path: p.to_string(), module, tparams: vec![], fields: vec![], public: true, is_std: true, opaque: true },
        );
    }
    // pass 2: fields, variants, signatures, consts
    for (m, is_std) in &all {
        let mut seen: HashMap<String, Span> = HashMap::new();
        for it in &m.items {
            if let Item::Test(_) = it {
                continue;
            }
            let name = it.name().to_string();
            if let Some(prev) = seen.get(&name) {
                diags.push(
                    Diag::error("E-DUPLICATE-NAME", it.span(), format!("`{}` is already declared in this module (line {})", name, prev.line)).in_file(&m.file),
                );
            }
            seen.insert(name.clone(), it.span());
            let path = format!("{}.{}", m.path, name);
            let err = |d: Diag| d.in_file(&m.file).symbol(path.clone());
            match it {
                Item::Type(t) => {
                    let sc = TypeScope { tparams: &t.tparams };
                    let mut fields = vec![];
                    for f in &t.fields {
                        match resolve_type(&g, &f.ty, &sc, &[]) {
                            Ok(ty) => fields.push((f.name.clone(), ty)),
                            Err(d) => {
                                diags.push(err(d));
                                fields.push((f.name.clone(), Ty::Error));
                            }
                        }
                    }
                    g.records.get_mut(&path).unwrap().fields = fields;
                }
                Item::Enum(e) => {
                    let sc = TypeScope { tparams: &e.tparams };
                    let mut vs = vec![];
                    for v in &e.variants {
                        let mut fs = vec![];
                        for f in &v.fields {
                            match resolve_type(&g, &f.ty, &sc, &[]) {
                                Ok(ty) => fs.push((f.name.clone(), ty)),
                                Err(d) => {
                                    diags.push(err(d));
                                    fs.push((f.name.clone(), Ty::Error));
                                }
                            }
                        }
                        vs.push((v.name.clone(), fs));
                    }
                    g.enums.get_mut(&path).unwrap().variants = vs;
                }
                Item::Const(c) => {
                    let ty = resolve_type(&g, &c.ty, &TypeScope { tparams: &[] }, &[]).unwrap_or_else(|d| {
                        diags.push(err(d));
                        Ty::Error
                    });
                    g.consts.insert(path.clone(), ConstInfo { path, module: m.path.clone(), ty, public: c.public, is_std: *is_std });
                }
                Item::Fn(f) => {
                    let (tps, evs) = split_tparams(&f.tparams);
                    let sc = TypeScope { tparams: &tps };
                    let mut params = vec![];
                    for p in &f.params {
                        let ty = resolve_type(&g, &p.ty, &sc, &evs).unwrap_or_else(|d| {
                            diags.push(err(d));
                            Ty::Error
                        });
                        params.push((p.name.clone(), ty, p.is_mut));
                    }
                    let ret = resolve_type(&g, &f.ret, &sc, &evs).unwrap_or_else(|d| {
                        diags.push(err(d));
                        Ty::Error
                    });
                    let effects = resolve_effects(&f.effects, &evs, f.effects_span).unwrap_or_else(|d| {
                        diags.push(err(d));
                        EffSet::default()
                    });
                    g.fns.insert(
                        path.clone(),
                        FnInfo {
                            path,
                            module: m.path.clone(),
                            tparams: tps,
                            evars: evs,
                            params,
                            ret,
                            effects,
                            public: f.public,
                            is_std: *is_std,
                            literal: vec![],
                            doc: f.why.clone().unwrap_or_default(),
                            file: m.file.clone(),
                            span: f.span,
                        },
                    );
                }
                Item::Test(_) => {}
            }
        }
    }
    // std native functions and constants
    for sf in stdlib::STD_FNS {
        let (tps_raw, params, ret) = crate::parser::parse_sig_text(sf.sig).unwrap_or_else(|d| panic!("bad std sig {}: {:?}", sf.path, d));
        let (tps, evs) = split_tparams(&tps_raw);
        let sc = TypeScope { tparams: &tps };
        let ps = params
            .iter()
            .map(|p| (p.name.clone(), resolve_type(&g, &p.ty, &sc, &evs).unwrap_or_else(|d| panic!("std {}: {:?}", sf.path, d)), p.is_mut))
            .collect();
        let r = resolve_type(&g, &ret, &sc, &evs).unwrap_or_else(|d| panic!("std {}: {:?}", sf.path, d));
        let eff = resolve_effects(&crate::parser::parse_effects_text(sf.effects).unwrap(), &evs, Span::default()).unwrap();
        let module = sf.path.rsplitn(2, '.').nth(1).unwrap().to_string();
        g.fns.insert(
            sf.path.to_string(),
            FnInfo {
                path: sf.path.to_string(),
                module,
                tparams: tps,
                evars: evs,
                params: ps,
                ret: r,
                effects: eff,
                public: true,
                is_std: true,
                literal: sf.literal.iter().map(|s| s.to_string()).collect(),
                doc: sf.doc.to_string(),
                file: "<std>".into(),
                span: Span::default(),
            },
        );
    }
    for (p, t, _) in stdlib::STD_CONSTS {
        let ty = match *t {
            "Float" => Ty::Float,
            _ => Ty::Int,
        };
        let module = p.rsplitn(2, '.').nth(1).unwrap().to_string();
        g.consts.insert(p.to_string(), ConstInfo { path: p.to_string(), module, ty, public: true, is_std: true });
    }
    (g, diags)
}

// ------------------------------------------------------------------------------------------------
// per-function checking context

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Body,
    Requires,
    Ensures,
    Example,
    Test,
    Invariant,
}

#[derive(Clone, Debug)]
struct Local {
    name: String,
    ty: Ty,
    mutable: bool,
    kind: &'static str,
    span: Span,
    used: bool,
    mutated: bool,
    level: u32,
    /// id of the bound value expression (for `let`/`var`), used by elaboration
    decl_id: u32,
}

pub struct Cx<'g> {
    g: &'g Globals,
    module: String,
    file: String,
    symbol: String,
    pub diags: Vec<Diag>,
    subst: Vec<Option<Ty>>,
    eff_bind: HashMap<String, EffSet>,
    next_evar: u32,
    locals: Vec<Local>,
    scopes: Vec<usize>,
    /// every variable the function body assigns for the first time, with its line
    later: Vec<(String, u32)>,
    /// locals of blocks that have ended (name, line): a later use gets a pointed message
    gone: Vec<(String, u32)>,
    /// per `if`/`match` being checked: the names it hands out, and what its branches declared
    want: Vec<(Vec<String>, Vec<(String, Ty, Span)>)>,
    tparams: Vec<String>,
    evars: Vec<String>,
    declared: EffSet,
    allow_all_effects: bool,
    ret: Ty,
    mode: Mode,
    level: u32,
    pub facts: ItemFacts,
    errors_here: usize,
    effects_used: EffSet,
    raw: ElabRaw,
    ret_omitted: bool,
    /// field reads on values whose type was not yet known: (base, field, result, span)
    pending_fields: Vec<(Ty, String, Ty, Span)>,
    loop_depth: u32,
}

const MAX_ERRORS_PER_ITEM: usize = 3;

impl<'g> Cx<'g> {
    pub fn new(g: &'g Globals, module: &str, file: &str, symbol: &str) -> Cx<'g> {
        Cx {
            g,
            module: module.to_string(),
            file: file.to_string(),
            symbol: symbol.to_string(),
            diags: vec![],
            subst: vec![],
            eff_bind: HashMap::new(),
            next_evar: 0,
            locals: vec![],
            scopes: vec![],
            want: vec![],
            gone: vec![],
            later: vec![],
            tparams: vec![],
            evars: vec![],
            declared: EffSet::default(),
            allow_all_effects: false,
            ret: Ty::Unit,
            mode: Mode::Body,
            level: 0,
            facts: ItemFacts::default(),
            errors_here: 0,
            effects_used: EffSet::default(),
            raw: ElabRaw::default(),
            ret_omitted: false,
            pending_fields: vec![],
            loop_depth: 0,
        }
    }

    fn report(&mut self, d: Diag) {
        if self.diags.iter().any(|x| x.code == d.code && x.message == d.message) {
            return;
        }
        if d.severity == crate::diag::Severity::Error {
            self.errors_here += 1;
            self.facts.errors += 1;
            if self.errors_here > MAX_ERRORS_PER_ITEM {
                return;
            }
        }
        self.diags.push(d.in_file(&self.file).symbol(self.symbol.clone()));
    }

    // ---------- types & unification
    fn fresh(&mut self) -> Ty {
        self.subst.push(None);
        Ty::Var((self.subst.len() - 1) as u32)
    }
    fn fresh_evar(&mut self) -> String {
        self.next_evar += 1;
        format!("'e{}", self.next_evar)
    }
    pub fn zonk(&self, t: &Ty) -> Ty {
        match t {
            Ty::Var(v) => match &self.subst[*v as usize] {
                Some(x) => self.zonk(x),
                None => t.clone(),
            },
            Ty::List(x) => Ty::List(Box::new(self.zonk(x))),
            Ty::Set(x) => Ty::Set(Box::new(self.zonk(x))),
            Ty::Untrusted(x) => Ty::Untrusted(Box::new(self.zonk(x))),
            Ty::Map(k, v) => Ty::Map(Box::new(self.zonk(k)), Box::new(self.zonk(v))),
            Ty::Named(p, a) => Ty::Named(p.clone(), a.iter().map(|x| self.zonk(x)).collect()),
            Ty::Fn(f) => Ty::Fn(Box::new(FnTy {
                params: f.params.iter().map(|(n, t)| (n.clone(), self.zonk(t))).collect(),
                ret: self.zonk(&f.ret),
                effects: self.zonk_eff(&f.effects),
            })),
            _ => t.clone(),
        }
    }
    fn zonk_eff(&self, e: &EffSet) -> EffSet {
        let mut out = EffSet { labels: e.labels.clone(), vars: BTreeSet::new() };
        for v in &e.vars {
            if v.starts_with('\'') {
                if let Some(b) = self.eff_bind.get(v) {
                    let z = self.zonk_eff(b);
                    out.union(&z);
                } else {
                    out.vars.insert(v.clone());
                }
            } else {
                out.vars.insert(v.clone());
            }
        }
        out
    }
    fn final_eff(&self, e: &EffSet) -> EffSet {
        let mut z = self.zonk_eff(e);
        z.vars.retain(|v| !v.starts_with('\''));
        z
    }

    /// unify `exp` (expected) with `act` (actual). Effects are directional: act ⊆ exp.
    fn unify(&mut self, exp: &Ty, act: &Ty) -> bool {
        let a = self.zonk(exp);
        let b = self.zonk(act);
        match (&a, &b) {
            (Ty::Error, _) | (_, Ty::Error) => true,
            (Ty::Var(x), Ty::Var(y)) if x == y => true,
            (Ty::Var(x), t) | (t, Ty::Var(x)) => {
                self.subst[*x as usize] = Some(t.clone());
                true
            }
            (Ty::List(x), Ty::List(y)) | (Ty::Set(x), Ty::Set(y)) | (Ty::Untrusted(x), Ty::Untrusted(y)) => self.unify(x, y),
            (Ty::Map(k1, v1), Ty::Map(k2, v2)) => self.unify(k1, k2) && self.unify(v1, v2),
            (Ty::Named(p1, a1), Ty::Named(p2, a2)) => {
                p1 == p2 && a1.len() == a2.len() && a1.iter().zip(a2.iter()).all(|(x, y)| self.unify(x, y))
            }
            (Ty::Fn(f1), Ty::Fn(f2)) => {
                if f1.params.len() != f2.params.len() {
                    return false;
                }
                for ((_, x), (_, y)) in f1.params.iter().zip(f2.params.iter()) {
                    if !self.unify(y, x) {
                        return false;
                    }
                }
                if !self.unify(&f1.ret, &f2.ret) {
                    return false;
                }
                self.unify_eff(&f1.effects, &f2.effects)
            }
            (x, y) => x == y,
        }
    }
    fn unify_eff(&mut self, exp: &EffSet, act: &EffSet) -> bool {
        let e = self.zonk_eff(exp);
        let a = self.zonk_eff(act);
        let flex: Option<String> = e.vars.iter().find(|v| v.starts_with('\'')).cloned();
        let mut extra = EffSet::default();
        for l in &a.labels {
            if !e.labels.contains(l) {
                extra.labels.insert(l.clone());
            }
        }
        for v in &a.vars {
            if !e.vars.contains(v) {
                extra.vars.insert(v.clone());
            }
        }
        if extra.is_empty() {
            return true;
        }
        match flex {
            Some(f) => {
                self.eff_bind.entry(f).or_default().union(&extra);
                true
            }
            None => false,
        }
    }

    fn subst_params(&self, t: &Ty, map: &HashMap<String, Ty>, emap: &HashMap<String, String>) -> Ty {
        match t {
            Ty::Param(p) => map.get(p).cloned().unwrap_or_else(|| t.clone()),
            Ty::List(x) => Ty::List(Box::new(self.subst_params(x, map, emap))),
            Ty::Set(x) => Ty::Set(Box::new(self.subst_params(x, map, emap))),
            Ty::Untrusted(x) => Ty::Untrusted(Box::new(self.subst_params(x, map, emap))),
            Ty::Map(k, v) => Ty::Map(Box::new(self.subst_params(k, map, emap)), Box::new(self.subst_params(v, map, emap))),
            Ty::Named(p, a) => Ty::Named(p.clone(), a.iter().map(|x| self.subst_params(x, map, emap)).collect()),
            Ty::Fn(f) => Ty::Fn(Box::new(FnTy {
                params: f.params.iter().map(|(n, t)| (n.clone(), self.subst_params(t, map, emap))).collect(),
                ret: self.subst_params(&f.ret, map, emap),
                effects: subst_eff(&f.effects, emap),
            })),
            _ => t.clone(),
        }
    }

    // ---------- locals
    fn push_scope(&mut self) {
        self.scopes.push(self.locals.len());
    }
    fn pop_scope(&mut self) {
        let start = self.scopes.pop().unwrap_or(0);
        let dropped: Vec<Local> = self.locals.drain(start..).collect();
        for l in dropped {
            if l.kind != "param" {
                self.gone.push((l.name.clone(), l.span.line));
            }
            if let Some((names, got)) = self.want.last_mut() {
                if names.contains(&l.name) {
                    got.push((l.name.clone(), l.ty.clone(), l.span));
                    continue;
                }
            }
            self.check_local_use(&l);
        }
    }
    fn check_local_use(&mut self, l: &Local) {
        if l.name == "_" {
            return;
        }
        if self.facts.has_todo {
            return;
        }
        if !l.used {
            let msg = match l.kind {
                "param" => format!("parameter `{}` is never used", l.name),
                "pattern" => format!("pattern binding `{}` is never used; write `_` for fields you do not need", l.name),
                _ => format!("`{}` is never used", l.name),
            };
            let code = if l.kind == "param" { "E-UNUSED-PARAM" } else { "E-UNUSED-BINDING" };
            let mut d = Diag::error(code, l.span, msg);
            if l.kind == "pattern" {
                d = d.replace_fix("_");
            }
            self.report(d);
        } else if l.mutable && !l.mutated {
            if l.kind == "implicit" {
                self.raw.var_to_let.insert(l.decl_id);
            } else if l.kind == "var" {
                self.raw.var_to_let.insert(l.decl_id);
                self.report(Diag::error("E-VAR-NEVER-REASSIGNED", l.span, format!("`{}` is declared `var` but never reassigned or passed as `mut`", l.name)).replace_fix("let"));
            } else if l.kind == "param" {
                self.report(Diag::error("E-MUT-UNUSED", l.span, format!("parameter `{}` is `mut` but never modified", l.name)));
            }
        }
    }
    fn lookup(&self, name: &str) -> Option<usize> {
        self.locals.iter().rposition(|l| l.name == name)
    }
    fn declare(&mut self, name: &str, ty: Ty, mutable: bool, kind: &'static str, span: Span) {
        if name == "_" {
            return;
        }
        if self.lookup(name).is_some() {
            self.report(Diag::error("E-SHADOW", span, format!("`{}` is already bound in this function; names cannot be rebound (no shadowing)", name)));
        }
        if self.g.roots.contains(name) {
            self.report(Diag::error("E-NAME-RESERVED", span, format!("`{}` is a module root and cannot name a local", name)));
        }
        if !snake(name) {
            self.report(Diag::error("E-CASING", span, format!("`{}` must be snake_case", name)).replace_fix(to_snake(name)));
        }
        if crate::lexer::is_keyword(name) && kind != "field" && name != "result" {
            self.report(Diag::error("E-SYNTAX", span, format!("`{}` is a keyword", name)));
        }
        self.locals.push(Local { name: name.to_string(), ty, mutable, kind, span, used: false, mutated: false, level: self.level, decl_id: 0 });
    }

    // ---------- effects
    fn require_effects(&mut self, eff: &EffSet, span: Span, what: &str) {
        let eff = self.final_eff(eff);
        self.effects_used.union(&eff);
        if self.allow_all_effects {
            return;
        }
        let mut missing = vec![];
        for l in &eff.labels {
            if !self.declared.labels.contains(l) {
                missing.push(l.clone());
            }
        }
        for v in &eff.vars {
            if !self.declared.vars.contains(v) {
                missing.push(v.clone());
            }
        }
        if missing.is_empty() {
            return;
        }
        let ctx = match self.mode {
            Mode::Requires | Mode::Ensures | Mode::Invariant => "contracts must be pure (effects {})",
            _ => "",
        };
        let mut d = Diag::error(
            "E-EFFECT-UNDECLARED",
            span,
            format!("{} requires effects {{{}}} which are not declared", what, missing.join(", ")),
        )
        .expected(format!("effects {}", self.declared.show()))
        .found(format!("{} requires {}", what, eff.show()));
        if !ctx.is_empty() {
            d = d.note(ctx);
        } else {
            for m in &missing {
                d = d.fix(json!({"kind": "add_effect", "effect": m}));
            }
            d = d.fix(json!({"kind": "pass_value", "note": "or move the effectful call to the caller and pass its result in as a parameter"}));
        }
        self.report(d);
    }

    // ---------- diagnostics helpers
    /// An Option used where its value is needed (`queue.pop()`, `xs[i]`, `m[k]` the Python way):
    /// the checker unwraps it and says so. The program stops when the value is none, and the
    /// probes show whether an input can get there.
    fn auto_unwrap(&mut self, exp: &Ty, act: &Ty, e: &Expr) -> bool {
        let tz = self.zonk(act);
        let ez = self.zonk(exp);
        if let Ty::Named(p, args) = &tz {
            let wants_option = matches!(&ez, Ty::Named(q, _) if q == crate::types::OPTION);
            if p == crate::types::OPTION && args.len() == 1 && e.id != 0 && !wants_option && !matches!(ez, Ty::Var(_) | Ty::Error | Ty::Param(_)) && self.unify_quiet(&args[0], &ez) {
                self.force_unwrap(e);
                return true;
            }
        }
        false
    }

    /// `e` (an Option) as the expression `e.unwrap()`, with the notice.
    fn unwrapped(&mut self, e: &Expr) -> Expr {
        let shown = Printer::default().expr(e);
        self.report(Diag::warning("W-AUTO-UNWRAP", e.span, format!("`{}` is an Option, used here as its value: the program stops if it is none", shown)));
        self.facts.refs.insert("std.option.unwrap".to_string());
        let callee = Expr::synth(ExprKind::Path(vec!["std".into(), "option".into(), "unwrap".into()]), e.span);
        let arg = Arg { name: "o".into(), value: e.clone(), is_mut: false, span: e.span };
        Expr::synth(ExprKind::Call { callee: Box::new(callee), args: vec![arg] }, e.span)
    }

    /// Store `e` (an Option) as `e.unwrap()` and say so.
    fn force_unwrap(&mut self, e: &Expr) {
        let mut inner = self.raw.rewrites.get(&e.id).cloned().unwrap_or_else(|| e.clone());
        if let ExprKind::Call { callee, .. } = &inner.kind {
            if matches!(&callee.kind, ExprKind::Path(p) if p.join(".") == "std.option.unwrap") {
                return;
            }
        }
        inner.id = 0;
        let shown = Printer::default().expr(e);
        let callee = Expr::synth(ExprKind::Path(vec!["std".into(), "option".into(), "unwrap".into()]), e.span);
        let arg = Arg { name: "o".into(), value: inner, is_mut: false, span: e.span };
        self.raw.rewrites.insert(e.id, Expr::synth(ExprKind::Call { callee: Box::new(callee), args: vec![arg] }, e.span));
        self.facts.refs.insert("std.option.unwrap".to_string());
        self.report(Diag::warning("W-AUTO-UNWRAP", e.span, format!("`{}` is an Option, used here as its value: the program stops if it is none", shown)));
    }

    fn mismatch(&mut self, exp: &Ty, act: &Ty, e: Option<&Expr>, span: Span) {
        if let Some(e) = e {
            if self.auto_unwrap(exp, act, e) {
                return;
            }
        }
        let exp = self.zonk(exp);
        let act = self.zonk(act);
        if exp.has_error() || act.has_error() {
            return;
        }
        let src = e.map(|e| Printer::default().expr(e)).unwrap_or_default();
        let mut d = Diag::error("E-TYPE", span, format!("expected {}, found {}", exp.show(), act.show()))
            .expected(exp.show())
            .found(act.show());
        match (&exp, &act) {
            (Ty::Float, Ty::Int) => {
                if let Some(Expr { kind: ExprKind::Int(i), .. }) = e {
                    d = d.replace_fix(format!("{}.0", i)).note("Float literals always contain a dot");
                } else {
                    d = d.replace_fix(format!("std.int.to_float(value: {})", src)).note("there are no implicit conversions");
                }
            }
            (Ty::Int, Ty::Float) => {
                d = d.note("there are no implicit conversions: use std.float.round / std.float.floor / std.float.ceil / std.float.truncate (value: x) -> Int");
            }
            (Ty::Text, Ty::Int) => {
                d = d.replace_fix(format!("std.int.to_text(value: {})", src));
            }
            (Ty::Text, Ty::Float) => {
                d = d.replace_fix(format!("std.float.to_text(value: {})", src));
            }
            (x, Ty::Untrusted(inner)) if **inner == *x || matches!(x, Ty::Var(_)) => {
                d.code = "E-TAINT";
                d.message = format!("untrusted value used where {} is required", exp.show());
                d = d
                    .note("Untrusted[T] values must pass a sanitizer: std.taint.parse_int, std.taint.parse_float, std.taint.validate_chars, std.html.escape_untrusted")
                    .note("or, if the value is known safe, std.taint.trust_unchecked(value: v, why: \"literal reason\") which is listed in review");
            }
            (Ty::Named(p, _), _) if p == OPTION && !matches!(&act, Ty::Named(q, _) if q == OPTION) => {
                d = d.replace_fix(format!("std.option.Option.some(value: {})", src));
            }
            (_, Ty::Named(p, _)) if p == OPTION => {
                d = d.note("the value is an Option: `match` it with case std.option.Option.some(value: v) / case std.option.Option.none, or use std.option.unwrap_or(o: x, default: d)");
            }
            (_, Ty::Named(p, _)) if p == RESULT => {
                d = d.note("the value is a Result: propagate the error with `?` (the function must return a Result with the same error type) or `match` it");
            }
            _ => {}
        }
        self.report(d);
    }

    fn expect_ty(&mut self, exp: &Ty, act: &Ty, e: &Expr) {
        if !self.unify(exp, act) {
            self.mismatch(exp, act, Some(e), e.span);
        }
    }

    /// Zonk what this item inferred into source types; unknowns become E-TYPE-ANNOTATION.
    fn resolve_pending_fields(&mut self) {
        for _ in 0..4 {
            let pending = std::mem::take(&mut self.pending_fields);
            if pending.is_empty() {
                return;
            }
            let n = pending.len();
            let mut still = vec![];
            for (base, f, r, span) in pending {
                if matches!(self.zonk(&base), Ty::Var(_)) {
                    still.push((base, f, r, span));
                    continue;
                }
                let ft = self.field_of(&base, &f, span);
                if !ft.has_error() && !self.unify(&ft, &r) {
                    let (a, b) = (self.zonk(&ft), self.zonk(&r));
                    self.report(Diag::error("E-TYPE", span, format!("field `{}` is {}, but it is used as {}", f, a.show(), b.show())));
                }
            }
            if still.len() == n {
                for (_, f, _, span) in still {
                    self.report(
                        Diag::error("E-TYPE-ANNOTATION", span, format!("the type of this value is never determined, so field `{}` cannot be looked up", f))
                            .note("declare the type where the value is created, e.g. `out: List[Point] = []`, or annotate the closure parameter `fn(p: Point): p.x`"),
                    );
                }
                return;
            }
            self.pending_fields = still;
        }
    }

    pub fn finish_elab(&mut self) -> Elaboration {
        self.resolve_pending_fields();
        let raw = std::mem::take(&mut self.raw);
        let mut out = Elaboration { rewrites: raw.rewrites, var_to_let: raw.var_to_let, match_else: raw.match_else, ..Default::default() };
        for (table, list) in [(0, raw.let_types), (1, raw.for_types)] {
            for (id, t, span, name) in list {
                let z = self.zonk(&t);
                if z.has_error() {
                    continue;
                }
                match ty_to_texpr(&z) {
                    Some(te) => {
                        if table == 0 {
                            out.let_types.insert(id, te);
                        } else {
                            out.for_types.insert(id, te);
                        }
                    }
                    None => self.report(
                        Diag::error("E-TYPE-ANNOTATION", span, format!("cannot infer the type of `{}` ({} so far); write it, e.g. `let {}: List[Int] = []`", name, z.show(), name))
                            .note("an empty list or map needs its element type when nothing later fixes it"),
                    ),
                }
            }
        }
        for (id, ps, r, e) in raw.closures {
            let ps: Option<Vec<TypeExpr>> = ps.iter().map(|t| ty_to_texpr(&self.zonk(t))).collect();
            let r = ty_to_texpr(&self.zonk(&r));
            let e = self.zonk_eff(&e);
            if let (Some(ps), Some(r)) = (ps, r) {
                out.closures.insert(id, (ps, r, eff_to_expr(&e)));
            }
        }
        out
    }

    pub fn check_expr(&mut self, e: &Expr, exp: &Ty) -> Ty {
        let t = self.expr(e, Some(exp));
        if self.auto_unwrap(exp, &t, e) {
            return self.zonk(exp);
        }
        self.expect_ty(exp, &t, e);
        self.zonk(&t)
    }

    /// Every item of the project can be used from every module: `pub` is kept in the syntax but
    /// decides nothing (the map shows all items, and a refused name only costs a round trip).
    fn visible(&self, _module: &str, _public: bool) -> bool {
        true
    }

    fn private_err(&mut self, path: &str, span: Span) {
        self.report(Diag::error("E-PRIVATE", span, format!("`{}` is not `pub` and is declared in another module", path)));
    }

    // ---------- expressions
    pub fn expr(&mut self, e: &Expr, exp: Option<&Ty>) -> Ty {
        let exp_z = exp.map(|t| self.zonk(t));
        match &e.kind {
            ExprKind::Int(_) => Ty::Int,
            ExprKind::Float(_) => Ty::Float,
            ExprKind::Text(_) => Ty::Text,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::List(items) => {
                let elem = match &exp_z {
                    Some(Ty::List(t)) => (**t).clone(),
                    _ => self.fresh(),
                };
                for it in items {
                    self.check_expr(it, &elem);
                }
                Ty::List(Box::new(self.zonk(&elem)))
            }
            ExprKind::Map(items) => {
                let (k, v) = match &exp_z {
                    Some(Ty::Map(k, v)) => ((**k).clone(), (**v).clone()),
                    _ => (self.fresh(), self.fresh()),
                };
                for (a, b) in items {
                    self.check_expr(a, &k);
                    self.check_expr(b, &v);
                }
                Ty::Map(Box::new(self.zonk(&k)), Box::new(self.zonk(&v)))
            }
            ExprKind::Paren(x) => self.expr(x, exp),
            ExprKind::Path(segs) => self.path_value(segs, e.span, exp_z.as_ref()),
            ExprKind::Field(b, f) => {
                let bt = self.expr(b, None);
                // `xs[i].name`: the field of the value inside an Option
                if let Ty::Named(p, targs) = self.zonk(&bt) {
                    if p == crate::types::OPTION && targs.len() == 1 && b.id != 0 && matches!(&targs[0], Ty::Named(q, _) if self.g.records.contains_key(q)) {
                        self.force_unwrap(b);
                        return self.field_of(&targs[0], f, e.span);
                    }
                }
                self.field_of(&bt, f, e.span)
            }
            ExprKind::Call { callee, args } => self.call(callee, args, e.span, exp_z.as_ref(), e.id),
            ExprKind::Binary(op, l, r) => self.binary(*op, l, r, e.span, e.id),
            ExprKind::Index(b, i) => self.index(b, i, e.span, e.id),
            ExprKind::Cond(c, a, b) => {
                self.check_expr(c, &Ty::Bool);
                let t = self.expr(a, exp);
                self.check_expr(b, &t);
                t
            }
            ExprKind::Not(x) => {
                self.check_expr(x, &Ty::Bool);
                Ty::Bool
            }
            ExprKind::Neg(x) => {
                let t = self.expr(x, None);
                let t = self.zonk(&t);
                if !t.is_numeric() && t != Ty::Error {
                    self.report(Diag::error("E-TYPE", e.span, format!("`-` needs Int or Float, found {}", t.show())));
                    return Ty::Error;
                }
                t
            }
            ExprKind::Try(x) => self.try_expr(x, e.span, e.id),
            ExprKind::Result => {
                if self.mode != Mode::Ensures {
                    self.report(Diag::error("E-CONTRACT", e.span, "`result` is only available in `ensures` lines"));
                    return Ty::Error;
                }
                self.ret.clone()
            }
            ExprKind::Old(x) => {
                if self.mode != Mode::Ensures {
                    self.report(Diag::error("E-CONTRACT", e.span, "`old(...)` is only available in `ensures` lines"));
                    return Ty::Error;
                }
                self.expr(x, exp)
            }
            ExprKind::Closure { params, ret, effects, body } => self.closure(params, ret.as_ref(), effects.as_ref(), body, e.span, exp_z.as_ref(), e.id),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn closure(&mut self, params: &[ClosureParam], ret: Option<&TypeExpr>, effects: Option<&EffectsExpr>, body: &Expr, span: Span, exp: Option<&Ty>, id: u32) -> Ty {
        let sc_t = self.tparams.clone();
        let sc = TypeScope { tparams: &sc_t };
        let expected = match exp {
            Some(Ty::Fn(f)) => Some((**f).clone()),
            _ => None,
        };
        if let Some(f) = &expected {
            if f.params.len() != params.len() {
                self.report(Diag::error("E-CLOSURE", span, format!("the function value here takes {} parameter(s), the closure has {}", f.params.len(), params.len())));
            }
        }
        let mut inferred = false;
        let mut ps = vec![];
        for (i, p) in params.iter().enumerate() {
            let t = match &p.ty {
                Some(te) => match resolve_type(self.g, te, &sc, &self.evars) {
                    Ok(t) => t,
                    Err(d) => {
                        self.report(d);
                        Ty::Error
                    }
                },
                None => {
                    inferred = true;
                    match expected.as_ref().and_then(|f| f.params.get(i)) {
                        Some((_, t)) => t.clone(),
                        None => self.fresh(),
                    }
                }
            };
            if let Some((_, et)) = expected.as_ref().and_then(|f| f.params.get(i)) {
                if p.ty.is_some() && !self.unify(et, &t) {
                    self.mismatch(et, &t, None, p.span);
                }
            }
            ps.push((p.name.clone(), t));
        }
        let rt = match ret {
            Some(te) => match resolve_type(self.g, te, &sc, &self.evars) {
                Ok(t) => t,
                Err(d) => {
                    self.report(d);
                    Ty::Error
                }
            },
            None => {
                inferred = true;
                match &expected {
                    Some(f) => f.ret.clone(),
                    None => self.fresh(),
                }
            }
        };
        let declared_eff = match effects {
            Some(ex) => Some(match resolve_effects(ex, &self.evars, span) {
                Ok(x) => x,
                Err(d) => {
                    self.report(d);
                    EffSet::default()
                }
            }),
            None => {
                inferred = true;
                None
            }
        };
        let saved_decl = std::mem::replace(&mut self.declared, declared_eff.clone().unwrap_or_default());
        let saved_all = self.allow_all_effects;
        let saved_used = std::mem::take(&mut self.effects_used);
        self.allow_all_effects = declared_eff.is_none();
        self.level += 1;
        self.push_scope();
        for (i, p) in params.iter().enumerate() {
            self.declare(&p.name, ps[i].1.clone(), false, "param", p.span);
        }
        self.check_expr(body, &rt);
        self.pop_scope();
        self.level -= 1;
        let used = std::mem::replace(&mut self.effects_used, saved_used);
        self.declared = saved_decl;
        self.allow_all_effects = saved_all;
        let eff = declared_eff.unwrap_or(used);
        if inferred {
            self.raw.closures.push((id, ps.iter().map(|(_, t)| t.clone()).collect(), rt.clone(), eff.clone()));
        }
        Ty::Fn(Box::new(FnTy { params: ps, ret: rt, effects: eff }))
    }

    fn use_local(&mut self, idx: usize, span: Span) -> Ty {
        self.locals[idx].used = true;
        let l = &self.locals[idx];
        self.locals[idx].ty.clone()
    }

    fn field_of(&mut self, t: &Ty, f: &str, span: Span) -> Ty {
        let t = self.zonk(t);
        match &t {
            Ty::Error => Ty::Error,
            Ty::Named(p, args) => {
                if let Some(r) = self.g.records.get(p) {
                    if let Some((_, ft)) = r.fields.iter().find(|(n, _)| n == f) {
                        let map: HashMap<String, Ty> = r.tparams.iter().cloned().zip(args.iter().cloned()).collect();
                        return self.subst_params(ft, &map, &HashMap::new());
                    }
                    let names: Vec<String> = r.fields.iter().map(|(n, _)| n.clone()).collect();
                    let near = nearest(f, names.iter(), 2);
                    let mut d = Diag::error("E-FIELD-UNKNOWN", span, format!("type {} has no field `{}`; fields are: {}", p, f, names.join(", ")));
                    if !near.is_empty() {
                        d = d.replace_fix(near[0].clone());
                    }
                    self.report(d);
                    return Ty::Error;
                }
                if self.g.enums.contains_key(p) {
                    self.report(Diag::error("E-FIELD-UNKNOWN", span, format!("{} is an enum; use `match` to read variant fields", p)));
                    return Ty::Error;
                }
                self.report(Diag::error("E-FIELD-UNKNOWN", span, format!("{} has no fields", p)));
                Ty::Error
            }
            Ty::Var(_) => {
                // resolved once the rest of the item has been checked
                let r = self.fresh();
                self.pending_fields.push((t.clone(), f.to_string(), r.clone(), span));
                r
            }
            other => {
                let hint = method_hint(other, f, "x");
                let mut d = Diag::error("E-FIELD-UNKNOWN", span, format!("{} has no field `{}`", other.show(), f));
                if let Some(h) = hint {
                    d = d.note(h);
                }
                self.report(d);
                Ty::Error
            }
        }
    }

    fn unknown_name(&mut self, segs: &[String], span: Span) {
        let full = segs.join(".");
        if segs.len() == 1 {
            let n = &segs[0];
            if let Some((_, line)) = self.gone.iter().rev().find(|(g, _)| g == n) {
                let d = Diag::error("E-NAME-UNKNOWN", span, format!("`{}` has no value here: it is first assigned inside a block (line {}) that does not always run. Give it a value before that block", n, line));
                self.report(d);
                return;
            }
            if let Some((_, line)) = self.later.iter().find(|(g, l)| g == n && *l > span.line) {
                let d = Diag::error("E-NAME-UNKNOWN", span, format!("`{}` is used here before it has a value: it is assigned on line {}, below this line. Put that line above this one", n, line));
                self.report(d);
                return;
            }
            let mut d = Diag::error("E-NAME-UNKNOWN", span, format!("unknown name `{}`", n)).found(n.clone());
            if let Some(h) = foreign_value_hint(n) {
                d = d.note(format!("`{}` is not Agentlang; use {}", n, h));
                self.report(d);
                return;
            }
            // same-module or project item used without qualification
            let suffix = format!(".{}", n);
            let mut quals: Vec<String> = self.g.all_names().into_iter().filter(|p| p.ends_with(&suffix)).collect();
            quals.sort_by_key(|p| (!p.starts_with(&self.module), p.starts_with("std."), p.len()));
            if !quals.is_empty() {
                d = d
                    .note("there are no imports and no unqualified references: write the full path")
                    .replace_fix(quals[0].clone());
                if quals.len() > 1 {
                    d = d.note(format!("candidates: {}", quals.iter().take(4).cloned().collect::<Vec<_>>().join(", ")));
                }
            } else {
                let names: Vec<String> = self.locals.iter().map(|l| l.name.clone()).collect();
                let near = nearest(n, names.iter(), 2);
                if !near.is_empty() {
                    d = d.replace_fix(near[0].clone());
                }
            }
            self.report(d);
            return;
        }
        let all = self.g.all_names();
        let near = nearest(&full, all.iter(), 3);
        let mut d = Diag::error("E-NAME-UNKNOWN", span, format!("unknown name `{}`", full)).found(full.clone());
        if !near.is_empty() {
            d = d.replace_fix(near[0].clone()).note(format!("did you mean: {}", near.join(", ")));
        }
        let module = segs[..segs.len() - 1].join(".");
        if module.starts_with("std.") || module == "std" {
            d = d.note(format!("list the API with `agentlang ask std {}`", module));
        }
        self.report(d);
    }

    /// A path used as a value (not called).
    fn path_value(&mut self, segs: &[String], span: Span, exp: Option<&Ty>) -> Ty {
        if let Some(idx) = self.lookup(&segs[0]) {
            let mut t = self.use_local(idx, span);
            for f in &segs[1..] {
                t = self.field_of(&t, f, span);
            }
            return t;
        }
        let full = segs.join(".");
        if let Some(c) = self.g.consts.get(&full) {
            let (m, p, t) = (c.module.clone(), c.public, c.ty.clone());
            if !self.visible(&m, p) {
                self.private_err(&full, span);
            }
            self.facts.refs.insert(full);
            return t;
        }
        if let Some(fi) = self.g.fns.get(&full).cloned() {
            if !self.visible(&fi.module, fi.public) {
                self.private_err(&full, span);
            }
            self.facts.refs.insert(full.clone());
            let (params, ret, eff) = self.instantiate(&fi);
            return Ty::Fn(Box::new(FnTy { params: params.into_iter().map(|(n, t, _)| (n, t)).collect(), ret, effects: eff }));
        }
        if segs.len() >= 2 {
            let ep = segs[..segs.len() - 1].join(".");
            let vn = &segs[segs.len() - 1];
            if let Some(en) = self.g.enums.get(&ep).cloned() {
                if !self.visible(&en.module, en.public) {
                    self.private_err(&ep, span);
                }
                self.facts.refs.insert(ep.clone());
                match en.variants.iter().find(|(n, _)| n == vn) {
                    Some((_, fields)) if fields.is_empty() => {
                        let args: Vec<Ty> = en.tparams.iter().map(|_| self.fresh()).collect();
                        let t = Ty::Named(ep.clone(), args);
                        if let Some(x) = exp {
                            let _ = self.unify(x, &t);
                        }
                        return self.zonk(&t);
                    }
                    Some((_, fields)) => {
                        let fs = fields.iter().map(|(n, t)| format!("{}: {}", n, t.show())).collect::<Vec<_>>().join(", ");
                        self.report(Diag::error("E-VARIANT-ARGS", span, format!("variant `{}` has fields; construct it with {}({})", full, full, fs)));
                        return Ty::Error;
                    }
                    None => {
                        let names: Vec<String> = en.variants.iter().map(|(n, _)| n.clone()).collect();
                        let near = nearest(vn, names.iter(), 2);
                        let mut d = Diag::error("E-NAME-UNKNOWN", span, format!("enum {} has no variant `{}`; variants are: {}", ep, vn, names.join(", ")));
                        if !near.is_empty() {
                            d = d.replace_fix(format!("{}.{}", ep, near[0]));
                        }
                        self.report(d);
                        return Ty::Error;
                    }
                }
            }
        }
        // a constant followed by field reads
        if let Some(k) = self.const_prefix(segs) {
            let head = segs[..k].join(".");
            self.facts.refs.insert(head.clone());
            let mut t = self.g.consts[&head].ty.clone();
            for f in &segs[k..] {
                t = self.field_of(&t, f, span);
            }
            return t;
        }
        if self.g.records.contains_key(&full) || self.g.enums.contains_key(&full) {
            self.report(Diag::error("E-TYPE-AS-VALUE", span, format!("`{}` is a type, not a value; construct a record with {}(field: value, ...)", full, full)));
            return Ty::Error;
        }
        // a field access on a qualified value, e.g. a const record (not supported) — or an unknown name
        self.unknown_name(segs, span);
        Ty::Error
    }

    /// The length of the longest proper prefix of `segs` that names a constant.
    fn const_prefix(&self, segs: &[String]) -> Option<usize> {
        (1..segs.len()).rev().find(|k| self.g.consts.contains_key(&segs[..*k].join(".")))
    }

    fn instantiate(&mut self, fi: &FnInfo) -> (Vec<(String, Ty, bool)>, Ty, EffSet) {
        let map: HashMap<String, Ty> = fi.tparams.iter().map(|t| (t.clone(), self.fresh())).collect();
        let emap: HashMap<String, String> = fi.evars.iter().map(|v| (v.clone(), self.fresh_evar())).collect();
        let ps = fi.params.iter().map(|(n, t, m)| (n.clone(), self.subst_params(t, &map, &emap), *m)).collect();
        let r = self.subst_params(&fi.ret, &map, &emap);
        let e = subst_eff(&fi.effects, &emap);
        (ps, r, e)
    }

    /// Checks arguments against parameters. Positional arguments take the parameters not named
    /// explicitly, in order, and a `mut` parameter marks its argument `mut`; when either happens the
    /// fully named argument list is returned for elaboration.
    fn check_args(&mut self, what: &str, params: &[(String, Ty, bool)], args: &[Arg], span: Span, literal: &[String]) -> Option<Vec<Arg>> {
        let explicit: BTreeSet<String> = args.iter().filter(|a| !a.name.is_empty()).map(|a| a.name.clone()).collect();
        let mut free = params.iter().filter(|(n, _, _)| !explicit.contains(n));
        let mut changed = false;
        let mut named: Vec<Arg> = vec![];
        for a in args {
            if a.name.is_empty() {
                match free.next() {
                    Some((n, _, m)) => {
                        changed = true;
                        named.push(Arg { name: n.clone(), value: a.value.clone(), is_mut: a.is_mut || *m, span: a.span });
                    }
                    None => {
                        self.report(Diag::error(
                            "E-ARG-COUNT",
                            a.span,
                            format!(
                                "too many arguments: {} takes ({})",
                                what,
                                params.iter().map(|(n, t, m)| format!("{}: {}{}", n, if *m { "mut " } else { "" }, t.show())).collect::<Vec<_>>().join(", ")
                            ),
                        ));
                        for a in args {
                            self.expr(&a.value, None);
                        }
                        return None;
                    }
                }
            } else {
                let pm = params.iter().find(|(n, _, _)| *n == a.name).map(|x| x.2).unwrap_or(a.is_mut);
                if pm != a.is_mut {
                    changed = true;
                }
                named.push(Arg { name: a.name.clone(), value: a.value.clone(), is_mut: pm, span: a.span });
            }
        }
        // canonical order: the parameters' order
        let pos = |n: &str| params.iter().position(|(p, _, _)| p == n).unwrap_or(usize::MAX);
        let mut ordered = named.clone();
        ordered.sort_by_key(|a| pos(&a.name));
        if ordered.iter().map(|a| &a.name).ne(named.iter().map(|a| &a.name)) {
            changed = true;
        }
        let args: &[Arg] = &ordered;
        let mut seen = BTreeSet::new();
        for a in args {
            if !seen.insert(a.name.clone()) {
                self.report(Diag::error("E-ARG-DUPLICATE", a.span, format!("argument `{}` given twice", a.name)));
                continue;
            }
            match params.iter().find(|(n, _, _)| *n == a.name) {
                None => {
                    let names: Vec<String> = params.iter().map(|(n, _, _)| n.clone()).collect();
                    let near = nearest(&a.name, names.iter(), 1);
                    let mut d = Diag::error(
                        "E-ARG-UNKNOWN",
                        a.span,
                        format!("{} has no parameter `{}`; parameters are: {}", what, a.name, names.join(", ")),
                    );
                    if !near.is_empty() {
                        d = d.replace_fix(near[0].clone());
                    }
                    self.report(d);
                    self.expr(&a.value, None);
                }
                Some((n, t, m)) => {
                    let t = t.clone();
                    if a.is_mut {
                        match &a.value.kind {
                            ExprKind::Path(p) if p.len() == 1 => {
                                if let Some(idx) = self.lookup(&p[0]) {
                                    if !self.locals[idx].mutable {
                                        let nm = p[0].clone();
                                        self.report(Diag::error("E-ASSIGN-IMMUTABLE", a.span, format!("`{}` is not mutable; declare it with `var`", nm)).replace_fix("var"));
                                    }
                                    if self.locals[idx].level < self.level {
                                        self.report(Diag::error("E-CAPTURE-MUT", a.span, "a closure cannot mutate captured values"));
                                    }
                                    self.locals[idx].mutated = true;
                                }
                            }
                            _ => {
                                self.report(Diag::error("E-MUT-ARG", a.span, "a `mut` argument must be the name of a `var` local or a `mut` parameter"));
                            }
                        }
                    }
                    if literal.contains(n) && !matches!(a.value.kind, ExprKind::Text(_)) {
                        self.report(
                            Diag::error("E-TAINT-SINK", a.span, format!("`{}` of {} must be a text literal written in the source", n, what))
                                .note("dynamic text cannot reach this sink; build markup from std.html.escape / escape_untrusted / element / concat"),
                        );
                    }
                    let vt = self.expr(&a.value, Some(&t));
                    if !self.unify(&t, &vt) {
                        self.mismatch(&t, &vt, Some(&a.value), a.value.span);
                    }
                    let _ = n;
                }
            }
        }
        let missing: Vec<String> = params.iter().filter(|(n, _, _)| !seen.contains(n)).map(|(n, t, _)| format!("{}: {}", n, t.show())).collect();
        if !missing.is_empty() {
            self.report(Diag::error("E-ARG-MISSING", span, format!("{} is missing argument(s): {}", what, missing.join(", "))).note("there are no default arguments"));
        }
        if changed {
            Some(ordered)
        } else {
            None
        }
    }

    fn record_call(&mut self, id: u32, callee: Expr, args: Vec<Arg>, span: Span) {
        if id != 0 {
            self.raw.rewrites.insert(id, Expr::synth(ExprKind::Call { callee: Box::new(callee), args }, span));
        }
    }

    fn call(&mut self, callee: &Expr, args: &[Arg], span: Span, exp: Option<&Ty>, id: u32) -> Ty {
        let segs = match &callee.kind {
            ExprKind::Path(s) => s.clone(),
            ExprKind::Field(base, m) => {
                let bt = self.expr(base, None);
                let bz = self.zonk(&bt);
                if self.has_field(&bz, m) {
                    let ct = self.field_of(&bz, m, span);
                    return self.call_value(&ct, callee, args, span, "the function value", id);
                }
                return self.method_call(base, &bz, m, args, span, exp, id);
            }
            _ => {
                let ct = self.expr(callee, None);
                return self.call_value(&ct, callee, args, span, "the function value", id);
            }
        };
        // local function value, field holding a function, or a method call on a local
        if let Some(idx) = self.lookup(&segs[0]) {
            if segs.len() == 1 {
                let t = self.use_local(idx, span);
                return self.call_value(&t, callee, args, span, &segs[0], id);
            }
            let last = segs[segs.len() - 1].clone();
            let recv_segs = segs[..segs.len() - 1].to_vec();
            let rt = self.path_value(&recv_segs, callee.span, None);
            let rz = self.zonk(&rt);
            if self.has_field(&rz, &last) {
                let ft = self.field_of(&rz, &last, span);
                return self.call_value(&ft, callee, args, span, &segs.join("."), id);
            }
            let recv = Expr::synth(ExprKind::Path(recv_segs), callee.span);
            return self.method_call(&recv, &rz, &last, args, span, exp, id);
        }
        // a method or function-valued field of a constant: `words.contains(w)`
        let recv_is_const = segs.len() >= 2 && !self.g.fns.contains_key(&segs.join(".")) && {
            let recv = &segs[..segs.len() - 1];
            self.g.consts.contains_key(&recv.join(".")) || self.const_prefix(recv).is_some()
        };
        if recv_is_const {
            let last = segs[segs.len() - 1].clone();
            let recv_segs = segs[..segs.len() - 1].to_vec();
            let rt = self.path_value(&recv_segs, callee.span, None);
            let rz = self.zonk(&rt);
            if self.has_field(&rz, &last) {
                let ft = self.field_of(&rz, &last, span);
                return self.call_value(&ft, callee, args, span, &segs.join("."), id);
            }
            let recv = Expr::synth(ExprKind::Path(recv_segs), callee.span);
            return self.method_call(&recv, &rz, &last, args, span, exp, id);
        }
        if segs.len() == 1 && !self.g.fns.contains_key(&segs[0]) {
            if let Some(t) = self.builtin_call(&segs[0], args, span, exp, id) {
                return t;
            }
        }
        let full = segs.join(".");
        if let Some(fi) = self.g.fns.get(&full).cloned() {
            if !self.visible(&fi.module, fi.public) {
                self.private_err(&full, span);
            }
            self.facts.refs.insert(full.clone());
            let (params, ret, eff) = self.instantiate(&fi);
            if let Some(x) = exp {
                // use the expected type to resolve generics such as std.map.new()
                let mut probe = ret.clone();
                if let Ty::Var(_) = self.zonk(&probe) {
                    probe = ret.clone();
                }
                let _ = self.unify_quiet(x, &probe);
            }
            if let Some(named) = self.check_args(&full, &params, args, span, &fi.literal) {
                self.record_call(id, callee.clone(), named, span);
            }
            self.require_effects(&eff, span, &format!("call to {}", full));
            if full == "std.taint.trust_unchecked" {
                let why = args.iter().find(|a| a.name == "why").map(|a| Printer::default().expr(&a.value)).unwrap_or_default();
                self.facts.trust_points.push(format!("line {}: {}", span.line, why));
            }
            return self.zonk(&ret);
        }
        if let Some(r) = self.g.records.get(&full).cloned() {
            if r.opaque {
                self.report(Diag::error("E-OPAQUE", span, format!("{} cannot be constructed directly; see `agentlang ask std {}`", full, r.module)));
                return Ty::Error;
            }
            if !self.visible(&r.module, r.public) {
                self.private_err(&full, span);
            }
            self.facts.refs.insert(full.clone());
            let map: HashMap<String, Ty> = r.tparams.iter().map(|t| (t.clone(), self.fresh())).collect();
            let params: Vec<(String, Ty, bool)> = r.fields.iter().map(|(n, t)| (n.clone(), self.subst_params(t, &map, &HashMap::new()), false)).collect();
            let t = Ty::Named(full.clone(), r.tparams.iter().map(|tp| map[tp].clone()).collect());
            if let Some(x) = exp {
                self.unify_quiet(x, &t);
            }
            if let Some(named) = self.check_args(&full, &params, args, span, &[]) {
                self.record_call(id, callee.clone(), named, span);
            }
            return self.zonk(&t);
        }
        if segs.len() >= 2 {
            let ep = segs[..segs.len() - 1].join(".");
            let vn = segs[segs.len() - 1].clone();
            if let Some(en) = self.g.enums.get(&ep).cloned() {
                if !self.visible(&en.module, en.public) {
                    self.private_err(&ep, span);
                }
                self.facts.refs.insert(ep.clone());
                let map: HashMap<String, Ty> = en.tparams.iter().map(|t| (t.clone(), self.fresh())).collect();
                let t = Ty::Named(ep.clone(), en.tparams.iter().map(|tp| map[tp].clone()).collect());
                if let Some(x) = exp {
                    self.unify_quiet(x, &t);
                }
                match en.variants.iter().find(|(n, _)| *n == vn) {
                    Some((_, fields)) => {
                        if fields.is_empty() {
                            self.report(Diag::error("E-VARIANT-ARGS", span, format!("variant `{}` has no fields: write it without parentheses", full)).replace_fix(full.clone()));
                            return Ty::Error;
                        }
                        let params: Vec<(String, Ty, bool)> = fields.iter().map(|(n, t)| (n.clone(), self.subst_params(t, &map, &HashMap::new()), false)).collect();
                        if let Some(named) = self.check_args(&full, &params, args, span, &[]) {
                            self.record_call(id, callee.clone(), named, span);
                        }
                        return self.zonk(&t);
                    }
                    None => {
                        let names: Vec<String> = en.variants.iter().map(|(n, _)| n.clone()).collect();
                        let near = nearest(&vn, names.iter(), 2);
                        let mut d = Diag::error("E-NAME-UNKNOWN", span, format!("enum {} has no variant `{}`; variants are: {}", ep, vn, names.join(", ")));
                        if !near.is_empty() {
                            d = d.replace_fix(format!("{}.{}", ep, near[0]));
                        }
                        self.report(d);
                        return Ty::Error;
                    }
                }
            }
        }
        self.unknown_name(&segs, span);
        for a in args {
            self.expr(&a.value, None);
        }
        Ty::Error
    }

    fn has_field(&self, t: &Ty, f: &str) -> bool {
        match t {
            Ty::Named(p, _) => self.g.records.get(p).map(|r| r.fields.iter().any(|(n, _)| n == f)).unwrap_or(false),
            _ => false,
        }
    }

    /// `recv.m(args)`: the function `m` of the receiver type's module, with the receiver passed as
    /// the first parameter of a matching type (Python/JS names are accepted for std functions).
    #[allow(clippy::too_many_arguments)]
    fn method_call(&mut self, recv: &Expr, rt: &Ty, m: &str, args: &[Arg], span: Span, exp: Option<&Ty>, id: u32) -> Ty {
        let rt = self.zonk(rt);
        if rt.has_error() {
            for a in args {
                self.expr(&a.value, None);
            }
            return Ty::Error;
        }
        let path = match method_target(self.g, &rt, m, args.len()) {
            Some(p) => p,
            None => {
                // `parts[1].lower()`: the method belongs to the value inside an Option
                if let Ty::Named(p, targs) = &rt {
                    if p == crate::types::OPTION && targs.len() == 1 && method_target(self.g, &targs[0], m, args.len()).is_some() {
                        let wrapped = self.unwrapped(recv);
                        let inner = targs[0].clone();
                        return self.method_call(&wrapped, &inner, m, args, span, exp, id);
                    }
                }
                // `orders.status_label(s)` where a local is also called `orders`: the module's function
                if let ExprKind::Path(segs) = &recv.kind {
                    if segs.len() == 1 {
                        let suffix = format!(".{}.{}", segs[0], m);
                        let hits: Vec<String> = self.g.fns.keys().filter(|k| !k.starts_with("std.") && k.ends_with(&suffix)).cloned().collect();
                        if hits.len() == 1 {
                            let callee = Expr::synth(ExprKind::Path(hits[0].split('.').map(|x| x.to_string()).collect()), span);
                            let t = self.call(&callee, args, span, exp, id);
                            // the call must be stored with the module path even when its arguments
                            // needed no change: as written it would read a field of the local
                            if id != 0 && !self.raw.rewrites.contains_key(&id) {
                                self.record_call(id, callee, args.to_vec(), span);
                            }
                            return t;
                        }
                    }
                }
                let module = type_module(&rt);
                let mut avail: Vec<String> = self.g.fns.values().filter(|f| Some(f.module.as_str()) == module.as_deref()).map(|f| f.path.rsplit('.').next().unwrap().to_string()).collect();
                avail.sort();
                let near = nearest(m, avail.iter(), 2);
                let mut d = Diag::error("E-METHOD-UNKNOWN", span, format!("{} has no function `{}`", rt.show(), m));
                if let Some(md) = &module {
                    d = d.note(format!("functions for {}: {} (see `agentlang ask {}`)", rt.show(), avail.join(", "), md));
                }
                if !near.is_empty() {
                    d = d.replace_fix(near[0].clone());
                }
                self.report(d);
                for a in args {
                    self.expr(&a.value, None);
                }
                return Ty::Error;
            }
        };
        let fi = self.g.fns.get(&path).cloned().expect("method target exists");
        if !self.visible(&fi.module, fi.public) {
            self.private_err(&path, span);
        }
        self.facts.refs.insert(path.clone());
        let (params, ret, eff) = self.instantiate(&fi);
        // the receiver fills the first parameter whose type matches it
        let ri = (0..params.len()).find(|i| self.unify_quiet(&params[*i].1, &rt)).unwrap_or(0);
        if params.is_empty() {
            self.report(Diag::error("E-METHOD-UNKNOWN", span, format!("{} takes no arguments; call it as {}()", path, path)));
            return Ty::Error;
        }
        let (rn, rpt, rm) = params[ri].clone();
        if !self.unify(&rpt, &rt) {
            self.mismatch(&rpt, &rt, Some(recv), recv.span);
        }
        let recv_arg = Arg { name: rn.clone(), value: recv.clone(), is_mut: rm, span: recv.span };
        if rm {
            self.check_mut_target(&recv_arg);
        }
        let rest: Vec<(String, Ty, bool)> = params.iter().enumerate().filter(|(i, _)| *i != ri).map(|(_, p)| p.clone()).collect();
        if let Some(x) = exp {
            let _ = self.unify_quiet(x, &ret);
        }
        let named = self.check_args(&path, &rest, args, span, &fi.literal).unwrap_or_else(|| args.to_vec());
        self.require_effects(&eff, span, &format!("call to {}", path));
        let mut all = vec![recv_arg];
        all.extend(named);
        let pos = |n: &str| params.iter().position(|(p, _, _)| p == n).unwrap_or(usize::MAX);
        all.sort_by_key(|a| pos(&a.name));
        let callee = Expr::synth(ExprKind::Path(path.split('.').map(|x| x.to_string()).collect()), span);
        self.record_call(id, callee, all, span);
        self.zonk(&ret)
    }

    fn check_mut_target(&mut self, a: &Arg) {
        match &a.value.kind {
            ExprKind::Path(p) if p.len() == 1 => {
                if let Some(idx) = self.lookup(&p[0]) {
                    if !self.locals[idx].mutable {
                        let nm = p[0].clone();
                        self.report(Diag::error("E-ASSIGN-IMMUTABLE", a.span, format!("`{}` is modified here but is not mutable; declare it with `var`", nm)).replace_fix("var"));
                    }
                    if self.locals[idx].level < self.level {
                        self.report(Diag::error("E-CAPTURE-MUT", a.span, "a closure cannot mutate captured values"));
                    }
                    self.locals[idx].mutated = true;
                }
            }
            _ => {
                self.report(Diag::error("E-MUT-ARG", a.span, "this call modifies its argument, which must be the name of a `var` local or a `mut` parameter"));
            }
        }
    }

    /// Familiar free functions: len, str, abs, sum, min, max, sorted, reversed, print, range, float, int.
    fn builtin_call(&mut self, name: &str, args: &[Arg], span: Span, exp: Option<&Ty>, id: u32) -> Option<Ty> {
        let method = match name {
            "len" | "abs" | "sum" | "min" | "max" | "sorted" | "reversed" | "str" | "float" | "int" | "print" | "range" => name,
            _ => return None,
        };
        if args.is_empty() {
            self.report(Diag::error("E-ARG-MISSING", span, format!("`{}` needs an argument", name)));
            return Some(Ty::Error);
        }
        if method == "print" {
            let callee = Expr::synth(ExprKind::Path(vec!["std".into(), "io".into(), "print".into()]), span);
            return Some(self.call(&callee, args, span, exp, id).clone()).map(|t| {
                if let Some(x) = self.raw.rewrites.get(&id) {
                    let _ = x;
                } else {
                    let named: Vec<Arg> = args.iter().map(|a| Arg { name: "text".into(), ..a.clone() }).collect();
                    self.record_call(id, callee.clone(), named, span);
                }
                t
            });
        }
        if method == "range" {
            let callee = Expr::synth(ExprKind::Path(vec!["std".into(), "list".into(), "range".into()]), span);
            let mut a2 = args.to_vec();
            if a2.len() == 1 {
                a2.insert(0, Arg { name: String::new(), value: Expr::synth(ExprKind::Int(0), span), is_mut: false, span });
            }
            let t = self.call(&callee, &a2, span, exp, 0);
            let named: Vec<Arg> = a2.iter().zip(["from", "to"]).map(|(a, n)| Arg { name: n.into(), ..a.clone() }).collect();
            self.record_call(id, callee, named, span);
            return Some(t);
        }
        let mut recv = args[0].value.clone();
        let mut rt = self.expr(&recv, None);
        // `int(parts[2])`: the builtin applies to the value inside an Option
        if let Ty::Named(p, targs) = self.zonk(&rt) {
            if p == crate::types::OPTION && targs.len() == 1 && !matches!(targs[0], Ty::Var(_)) {
                recv = self.unwrapped(&recv);
                rt = targs[0].clone();
            }
        }
        let is_text = matches!(self.zonk(&rt), Ty::Text);
        if method == "str" && is_text && args.len() == 1 {
            // str(text) is the text itself
            let same = self.raw.rewrites.get(&recv.id).cloned().unwrap_or_else(|| recv.clone());
            self.raw.rewrites.insert(id, same);
            return Some(Ty::Text);
        }
        let m = match method {
            "sorted" => "sort",
            "reversed" => "reverse",
            "str" => "to_text",
            "float" if is_text => "parse_float",
            "int" if is_text => "parse_int",
            "float" => "to_float",
            "int" => "truncate",
            x => x,
        };
        Some(self.method_call(&recv, &rt, m, &args[1..], span, exp, id))
    }

    /// `xs[i]` and `m[k]`: an Option, like std.list.get / std.map.get.
    fn index(&mut self, b: &Expr, i: &Expr, span: Span, id: u32) -> Ty {
        let bt = self.expr(b, None);
        let bz = self.zonk(&bt);
        let (path, p0, p1, out) = match &bz {
            Ty::List(el) => {
                self.check_expr(i, &Ty::Int);
                ("std.list.get", "xs", "index", Ty::option((**el).clone()))
            }
            Ty::Map(k, v) => {
                let k = (**k).clone();
                self.check_expr(i, &k);
                ("std.map.get", "m", "key", Ty::option((**v).clone()))
            }
            Ty::Error => {
                self.expr(i, None);
                return Ty::Error;
            }
            Ty::Text => {
                self.expr(i, None);
                self.report(Diag::error("E-TYPE", span, "Text is not indexed; use std.text.char_at(text: t, index: i), which returns an Option"));
                return Ty::Error;
            }
            other => {
                self.expr(i, None);
                self.report(Diag::error("E-TYPE", span, format!("{} cannot be indexed; only List and Map can", other.show())));
                return Ty::Error;
            }
        };
        self.facts.refs.insert(path.to_string());
        let callee = Expr::synth(ExprKind::Path(path.split('.').map(|x| x.to_string()).collect()), span);
        let args = vec![
            Arg { name: p0.into(), value: b.clone(), is_mut: false, span: b.span },
            Arg { name: p1.into(), value: i.clone(), is_mut: false, span: i.span },
        ];
        self.record_call(id, callee, args, span);
        out
    }

    fn unify_quiet(&mut self, a: &Ty, b: &Ty) -> bool {
        let saved = self.subst.clone();
        let saved_e = self.eff_bind.clone();
        if self.unify(a, b) {
            true
        } else {
            self.subst = saved;
            self.eff_bind = saved_e;
            false
        }
    }

    fn call_value(&mut self, t: &Ty, callee: &Expr, args: &[Arg], span: Span, what: &str, id: u32) -> Ty {
        let t = self.zonk(t);
        match t {
            Ty::Fn(f) => {
                let params: Vec<(String, Ty, bool)> = f.params.iter().map(|(n, t)| (n.clone(), t.clone(), false)).collect();
                let given: Vec<&str> = args.iter().map(|a| a.name.as_str()).collect();
                let want: Vec<&str> = f.params.iter().map(|(n, _)| n.as_str()).collect();
                if given.len() == want.len() && given != want && !given.iter().any(|g| g.is_empty()) {
                    let mut sorted_given = given.clone();
                    sorted_given.sort();
                    let mut sorted_want = want.clone();
                    sorted_want.sort();
                    if sorted_given == sorted_want {
                        self.report(Diag::error("E-ARG-ORDER", span, format!("arguments to a function value follow its type's parameter order: {}", want.join(", "))));
                    }
                }
                if let Some(named) = self.check_args(what, &params, args, span, &[]) {
                    self.record_call(id, callee.clone(), named, span);
                }
                self.require_effects(&f.effects, span, &format!("call to {}", what));
                f.ret.clone()
            }
            Ty::Error => Ty::Error,
            other => {
                self.report(Diag::error("E-TYPE", span, format!("`{}` has type {} and cannot be called", what, other.show())));
                Ty::Error
            }
        }
    }

    fn try_expr(&mut self, x: &Expr, span: Span, id: u32) -> Ty {
        let t = self.expr(x, None);
        let t = self.zonk(&t);
        let ret = self.zonk(&self.ret.clone());
        match (&t, &ret) {
            (Ty::Error, _) => Ty::Error,
            (Ty::Named(p, a), Ty::Named(rp, ra)) if p == RESULT && rp == RESULT => {
                let a1 = self.zonk(&a[1]);
                if matches!(self.zonk(&ra[1]), Ty::Text) && !matches!(a1, Ty::Text | Ty::Var(_)) {
                    // errors become Text when the function's errors are Text: `int(s)?`
                    if id != 0 {
                        let conv = Expr::synth(
                            ExprKind::Call {
                                callee: Box::new(Expr::synth(ExprKind::Path(vec!["std".into(), "result".into(), "err_text".into()]), span)),
                                args: vec![Arg { name: "r".into(), value: x.clone(), is_mut: false, span }],
                            },
                            span,
                        );
                        self.raw.rewrites.insert(id, Expr::synth(ExprKind::Try(Box::new(conv)), span));
                    }
                    self.facts.refs.insert("std.result.err_text".into());
                    return a[0].clone();
                }
                if !self.unify(&ra[1], &a[1]) {
                    self.report(
                        Diag::error(
                            "E-TRY-ERROR-TYPE",
                            span,
                            format!("`?` propagates error type {} but the function returns errors of type {}", self.zonk(&a[1]).show(), self.zonk(&ra[1]).show()),
                        )
                        .note("the error types must match exactly: `match` the value and wrap the error in your own error variant"),
                    );
                }
                a[0].clone()
            }
            (Ty::Named(p, a), Ty::Named(rp, _)) if p == OPTION && rp == OPTION => a[0].clone(),
            (Ty::Named(p, _), _) if p == RESULT || p == OPTION => {
                let what = if p == RESULT { "Result" } else { "Option" };
                self.report(
                    Diag::error("E-TRY-CONTEXT", span, format!("`?` on a {} needs the enclosing function to return a {} too; it returns {}", what, what, ret.show()))
                        .note("use `match` to handle both cases here"),
                );
                Ty::Error
            }
            _ => {
                self.report(Diag::error("E-TYPE", span, format!("`?` needs a std.result.Result or std.option.Option, found {}", t.show())));
                Ty::Error
            }
        }
    }

    fn binary(&mut self, op: BinOp, l: &Expr, r: &Expr, span: Span, id: u32) -> Ty {
        use BinOp::*;
        match op {
            And | Or => {
                self.check_expr(l, &Ty::Bool);
                self.check_expr(r, &Ty::Bool);
                Ty::Bool
            }
            Add | Sub | Mul | Div | IntDiv | Mod => {
                let lt = self.expr(l, None);
                let mut lt = self.zonk(&lt);
                if op == Add && matches!(lt, Ty::Text | Ty::List(_)) {
                    // `+` on Text or List is concatenation; written back as `++`
                    if id != 0 {
                        self.raw.rewrites.insert(id, Expr::synth(ExprKind::Binary(Concat, Box::new(l.clone()), Box::new(r.clone())), span));
                    }
                    return self.concat_rest(&lt, l, r, span);
                }
                let rt = self.expr(r, Some(&lt));
                let rt = self.zonk(&rt);
                if lt.has_error() || rt.has_error() {
                    return Ty::Error;
                }
                if let Ty::Var(_) = lt {
                    let _ = self.unify(&lt, &rt);
                    lt = self.zonk(&lt);
                }
                if lt != rt {
                    if lt.is_numeric() && rt.is_numeric() {
                        let (bad, which) = if lt == Ty::Int { (l, "left") } else { (r, "right") };
                        let txt = Printer::default().expr(bad);
                        let fix = if let ExprKind::Int(i) = bad.kind { format!("{}.0", i) } else { format!("std.int.to_float(value: {})", txt) };
                        self.report(
                            Diag::error("E-TYPE", span, format!("`{}` needs both sides of the same type; found {} and {}", op.text(), lt.show(), rt.show()))
                                .note(format!("no implicit conversion: convert the {} side", which))
                                .replace_fix(fix),
                        );
                    } else {
                        self.mismatch(&lt, &rt, Some(r), r.span);
                    }
                    return Ty::Error;
                }
                match op {
                    Div if lt == Ty::Int => {
                        self.report(
                            Diag::error("E-INT-DIVISION", span, "`/` is defined only on Float; integer division is `//` (floored) and remainder is `%`")
                                .replace_fix("//")
                                .note("for a Float result convert first: std.int.to_float(value: a) / std.int.to_float(value: b)"),
                        );
                        Ty::Error
                    }
                    IntDiv | Mod if lt != Ty::Int => {
                        self.report(Diag::error("E-TYPE", span, format!("`{}` is defined only on Int; found {}", op.text(), lt.show())));
                        Ty::Error
                    }
                    _ if !lt.is_numeric() => {
                        self.report(Diag::error("E-TYPE", span, format!("`{}` needs Int or Float, found {}", op.text(), lt.show())));
                        Ty::Error
                    }
                    _ => lt,
                }
            }
            Concat => {
                let lt = self.expr(l, None);
                let lt = self.zonk(&lt);
                self.concat_rest(&lt, l, r, span)
            }
            Eq | Ne | Lt | Le | Gt | Ge => {
                let lt = self.expr(l, None);
                let lt = self.zonk(&lt);
                let rt = self.expr(r, Some(&lt));
                if !self.unify(&lt, &rt) {
                    let (a, b) = (self.zonk(&lt), self.zonk(&rt));
                    if a.is_numeric() && b.is_numeric() {
                        let bad = if a == Ty::Int { l } else { r };
                        let fix = if let ExprKind::Int(i) = bad.kind { format!("{}.0", i) } else { format!("std.int.to_float(value: {})", Printer::default().expr(bad)) };
                        self.report(Diag::error("E-TYPE", span, format!("cannot compare {} with {}", a.show(), b.show())).replace_fix(fix));
                    } else {
                        self.mismatch(&lt, &rt, Some(r), r.span);
                    }
                    return Ty::Bool;
                }
                let t = self.zonk(&lt);
                if t.has_fn() {
                    self.report(Diag::error("E-TYPE", span, "functions cannot be compared"));
                } else if matches!(t, Ty::Untrusted(_)) {
                    self.report(Diag::error("E-TAINT", span, "untrusted values cannot be compared; sanitize first"));
                } else if matches!(op, Lt | Le | Gt | Ge) && !matches!(t, Ty::Int | Ty::Float | Ty::Text | Ty::Error | Ty::Var(_)) {
                    self.report(Diag::error("E-TYPE", span, format!("`{}` is defined on Int, Float and Text, found {}", op.text(), t.show())));
                }
                Ty::Bool
            }
        }
    }

    fn concat_rest(&mut self, lt: &Ty, l: &Expr, r: &Expr, span: Span) -> Ty {
                let lt = lt.clone();
                match &lt {
                    Ty::Text | Ty::List(_) | Ty::Var(_) => {
                        let rt = self.expr(r, Some(&lt));
                        if !self.unify(&lt, &rt) {
                            self.mismatch(&lt, &rt, Some(r), r.span);
                        }
                        self.zonk(&lt)
                    }
                    Ty::Error => Ty::Error,
                    other => {
                        let mut d = Diag::error("E-TYPE", span, format!("`++` concatenates Text or List, found {}", other.show()));
                        if *other == Ty::Int {
                            d = d.replace_fix(format!("std.int.to_text(value: {})", Printer::default().expr(l)));
                        }
                        self.report(d);
                        Ty::Error
                    }
                }
    }

    // ---------- statements; returns true when the statement never completes normally
    fn block(&mut self, stmts: &[Stmt]) -> bool {
        self.push_scope();
        let mut div = false;
        for s in stmts {
            if div {
                self.report(Diag::error("E-UNREACHABLE", s.span, "unreachable statement: the previous statement always returns or fails").fix(json!({"kind": "delete_line", "line": s.span.line})));
                break;
            }
            div = self.stmt(s);
        }
        self.pop_scope();
        div
    }

    fn stmt(&mut self, s: &Stmt) -> bool {
        let names = exported_of(s);
        if names.is_empty() {
            return self.stmt_inner(s);
        }
        // a variable first assigned in every branch lives on after the `if`/`match`
        self.want.push((names.clone(), vec![]));
        let d = self.stmt_inner(s);
        let (_, got) = self.want.pop().unwrap_or_default();
        for n in names {
            let tys: Vec<&(String, Ty, Span)> = got.iter().filter(|g| g.0 == n).collect();
            if let Some(first) = tys.first() {
                for t in &tys[1..] {
                    let (a, b) = (first.1.clone(), t.1.clone());
                    if !self.unify_quiet(&a, &b) {
                        let (a, b) = (self.zonk(&a), self.zonk(&b));
                        self.report(Diag::error("E-TYPE", t.2, format!("`{}` is {} in one branch and {} in another; a variable has one type", n, a.show(), b.show())));
                    }
                }
                let ty = first.1.clone();
                self.locals.push(Local { name: n, ty, mutable: true, kind: "implicit", span: s.span, used: true, mutated: true, level: self.level, decl_id: 0 });
            }
        }
        d
    }

    fn stmt_inner(&mut self, s: &Stmt) -> bool {
        match &s.kind {
            StmtKind::Let { name, ty, value, mutable, implicit } => {
                let t = match ty {
                    Some(te) => {
                        let sc_t = self.tparams.clone();
                        let t = match resolve_type(self.g, te, &TypeScope { tparams: &sc_t }, &self.evars) {
                            Ok(t) => t,
                            Err(d) => {
                                self.report(d);
                                Ty::Error
                            }
                        };
                        self.check_expr(value, &t);
                        t
                    }
                    None => {
                        let t = self.expr(value, None);
                        if self.zonk(&t) == Ty::Unit {
                            self.report(Diag::error("E-TYPE", s.span, format!("`{}` would hold Unit: the call returns nothing; call it on its own line", name)));
                        }
                        self.raw.let_types.push((value.id, t.clone(), s.span, name.clone()));
                        t
                    }
                };
                self.declare(name, t, *mutable, if *implicit { "implicit" } else if *mutable { "var" } else { "let" }, s.span);
                if let Some(l) = self.locals.last_mut() {
                    if l.name == *name {
                        l.decl_id = value.id;
                    }
                }
                false
            }
            StmtKind::Assign { name, value } => {
                match self.lookup(name) {
                    None => {
                        self.unknown_name(&[name.clone()], s.span);
                        self.expr(value, None);
                    }
                    Some(idx) => {
                        let l = self.locals[idx].clone();
                        if !l.mutable {
                            let fix = if l.kind == "let" { "declare it with `var` instead of `let`" } else { "copy it into a `var`" };
                            self.report(Diag::error("E-ASSIGN-IMMUTABLE", s.span, format!("`{}` is immutable; {}", name, fix)));
                        }
                        if l.level < self.level {
                            self.report(Diag::error("E-CAPTURE-MUT", s.span, "a closure cannot assign captured values"));
                        }
                        self.locals[idx].mutated = true;
                        self.check_expr(value, &l.ty);
                    }
                }
                false
            }
            StmtKind::If { arms, else_body } => {
                let mut all = true;
                for (c, b, _) in arms {
                    self.check_expr(c, &Ty::Bool);
                    let d = self.block(b);
                    all &= d;
                }
                match else_body {
                    Some((b, _)) => {
                        let d = self.block(b);
                        all && d
                    }
                    None => false,
                }
            }
            StmtKind::Match { scrutinee, arms, else_body } => self.match_stmt(scrutinee, arms, else_body.as_ref(), s.span),
            StmtKind::For { var, ty, iter, body } => {
                let sc_t = self.tparams.clone();
                let vt = match ty {
                    Some(te) => match resolve_type(self.g, te, &TypeScope { tparams: &sc_t }, &self.evars) {
                        Ok(t) => t,
                        Err(d) => {
                            self.report(d);
                            Ty::Error
                        }
                    },
                    None => match iter {
                        ForIter::Range { .. } => Ty::Int,
                        ForIter::Expr(e) => {
                            let v = self.fresh();
                            self.raw.for_types.push((e.id, v.clone(), s.span, var.clone()));
                            v
                        }
                    },
                };
                match iter {
                    ForIter::Range { lo, hi, .. } => {
                        self.check_expr(lo, &Ty::Int);
                        self.check_expr(hi, &Ty::Int);
                        if vt != Ty::Int && vt != Ty::Error {
                            self.report(Diag::error("E-TYPE", s.span, format!("a range yields Int, but the loop variable is declared {}", vt.show())).replace_fix("Int"));
                        }
                    }
                    ForIter::Expr(e) => {
                        let it = self.expr(e, None);
                        let it = self.zonk(&it);
                        match &it {
                            Ty::List(el) | Ty::Set(el) => {
                                if !self.unify(&vt, el) {
                                    let elz = self.zonk(el);
                                    self.report(
                                        Diag::error("E-TYPE", s.span, format!("loop variable `{}` is declared {} but the elements are {}", var, vt.show(), elz.show()))
                                            .replace_fix(elz.show()),
                                    );
                                }
                            }
                            Ty::Map(k, _) => {
                                // Python semantics: a map yields its keys (in key order)
                                if !self.unify(&vt, k) {
                                    let kz = self.zonk(k);
                                    self.report(Diag::error("E-TYPE", s.span, format!("loop variable `{}` is declared {} but the map keys are {}", var, vt.show(), kz.show())).replace_fix(kz.show()));
                                }
                            }
                            Ty::Text => {
                                // Python semantics: text yields one-character Texts
                                if !self.unify(&vt, &Ty::Text) {
                                    self.report(Diag::error("E-TYPE", s.span, format!("loop variable `{}` over Text is a one-character Text", var)).replace_fix("Text"));
                                }
                            }
                            Ty::Int => {
                                self.report(Diag::error("E-TYPE", e.span, "an Int is not iterable: write a range such as 0..<n"));
                            }
                            Ty::Error => {}
                            other => {
                                self.report(Diag::error("E-TYPE", e.span, format!("cannot iterate over {}", other.show())));
                            }
                        }
                    }
                }
                self.push_scope();
                self.declare(var, vt, false, "for", s.span);
                self.loop_depth += 1;
                self.block(body);
                self.loop_depth -= 1;
                self.pop_scope();
                false
            }
            StmtKind::While { cond, bound, body } => {
                self.check_expr(cond, &Ty::Bool);
                self.check_expr(bound, &Ty::Int);
                self.loop_depth += 1;
                self.block(body);
                self.loop_depth -= 1;
                false
            }
            StmtKind::Pass => false,
            StmtKind::Break | StmtKind::Continue => {
                if self.loop_depth == 0 {
                    let w = if matches!(s.kind, StmtKind::Break) { "break" } else { "continue" };
                    self.report(Diag::error("E-SYNTAX", s.span, format!("`{}` outside a loop", w)));
                }
                true
            }
            StmtKind::Return(e) => {
                let ret = self.ret.clone();
                match e {
                    None => {
                        if ret != Ty::Unit {
                            self.report(Diag::error("E-TYPE", s.span, format!("`return` without a value in a function returning {}", ret.show())));
                        }
                    }
                    Some(x) => {
                        if ret == Ty::Unit && self.ret_omitted {
                            let t = self.expr(x, None);
                            let t = self.zonk(&t);
                            self.report(
                                Diag::error("E-RETURN-TYPE", s.span, format!("this returns {} but the function header has no `-> Type`", t.show()))
                                    .fix(json!({"kind": "add_return_type", "text": format!(" -> {}", t.show())}))
                                    .note("write the return type after the parameters: `fn name(x: Int) -> Int:`"),
                            );
                        } else if ret == Ty::Unit {
                            self.report(Diag::error("E-TYPE", s.span, "this function returns Unit: write a bare `return`"));
                        } else {
                            self.check_expr(x, &ret);
                        }
                    }
                }
                true
            }
            StmtKind::Expr(e) => {
                let is_call = matches!(&e.kind, ExprKind::Call { .. }) || matches!(&e.kind, ExprKind::Try(x) if matches!(x.kind, ExprKind::Call{..}));
                let t = self.expr(e, None);
                let t = self.zonk(&t);
                if !is_call {
                    self.report(Diag::error("E-SYNTAX", s.span, "an expression on its own line must be a call; did you mean `return`, `let` or an assignment?"));
                } else if t != Ty::Unit && !t.has_error() && !(discardable_call(e) && !matches!(&t, Ty::Named(p, _) if p == RESULT)) {
                    let src = Printer::default().expr(e);
                    let code = if matches!(&t, Ty::Named(p, _) if p == RESULT) { "E-RESULT-DROPPED" } else { "E-UNUSED-RESULT" };
                    self.report(
                        Diag::error(code, s.span, format!("the value of type {} is discarded", t.show()))
                            .fix(json!({"kind": "replace", "text": format!("let name: {} = {}", t.show(), src)}))
                            .fix(json!({"kind": "replace", "text": format!("ignore(value: {}, why: \"...\")", src)})),
                    );
                }
                false
            }
            StmtKind::Fail(why) => {
                if why.trim().is_empty() {
                    self.report(Diag::error("E-WHY-EMPTY", s.span, "fail needs a reason"));
                }
                true
            }
            StmtKind::Ignore { value, why } => {
                let t = self.expr(value, None);
                if self.zonk(&t) == Ty::Unit {
                    self.report(Diag::error("E-SYNTAX", s.span, "nothing to ignore: the value is Unit; call it directly"));
                }
                if why.trim().is_empty() {
                    self.report(Diag::error("E-WHY-EMPTY", s.span, "ignore needs a reason"));
                }
                false
            }
            StmtKind::Todo => {
                self.facts.has_todo = true;
                true
            }
            StmtKind::Debug(e) => {
                self.facts.has_debug = true;
                self.expr(e, None);
                false
            }
        }
    }

    fn match_stmt(&mut self, scrutinee: &Expr, arms: &[Arm], else_body: Option<&(Vec<Stmt>, Span)>, span: Span) -> bool {
        let st = self.expr(scrutinee, None);
        let st = self.zonk(&st);
        let mut all_div = true;
        match &st {
            Ty::Error => {
                for a in arms {
                    self.push_scope();
                    if let Pattern::Variant { fields, .. } = &a.pattern {
                        for (_, b, sp) in fields {
                            self.declare(b, Ty::Error, false, "pattern", *sp);
                            if let Some(i) = self.lookup(b) {
                                self.locals[i].used = true;
                            }
                        }
                    }
                    self.block(&a.body);
                    self.pop_scope();
                }
                if let Some((b, _)) = else_body {
                    self.block(b);
                }
                return false;
            }
            Ty::Named(ep, targs) if self.g.enums.contains_key(ep) => {
                let en = self.g.enums[ep].clone();
                let map: HashMap<String, Ty> = en.tparams.iter().cloned().zip(targs.iter().cloned()).collect();
                let mut covered: BTreeSet<String> = BTreeSet::new();
                for a in arms {
                    self.push_scope();
                    match &a.pattern {
                        Pattern::Variant { path, fields, span: psp } => {
                            let (pp, vn) = match path.rsplit_once('.') {
                                Some((x, y)) => (x.to_string(), y.to_string()),
                                None => (String::new(), path.clone()),
                            };
                            let variant = en.variants.iter().find(|(n, _)| *n == vn).cloned();
                            if pp != *ep || variant.is_none() {
                                let mut d = Diag::error("E-PATTERN", *psp, format!("`{}` is not a variant of {}", path, ep))
                                    .note(format!("variants are: {}", en.variants.iter().map(|(n, _)| format!("{}.{}", ep, n)).collect::<Vec<_>>().join(", ")));
                                if variant.is_some() {
                                    d = d.replace_fix(format!("{}.{}", ep, vn)).note("patterns are fully qualified");
                                }
                                self.report(d);
                                for (_, b, sp) in fields {
                                    self.declare(b, Ty::Error, false, "pattern", *sp);
                                    if let Some(i) = self.lookup(b) {
                                        self.locals[i].used = true;
                                    }
                                }
                            } else {
                                let (_, vfields) = variant.unwrap();
                                if !covered.insert(vn.clone()) {
                                    self.report(Diag::error("E-MATCH-DUPLICATE", *psp, format!("variant `{}` is matched twice", vn)));
                                }
                                let names: Vec<&String> = fields.iter().map(|(f, _, _)| f).collect();
                                let want: Vec<&String> = vfields.iter().map(|(f, _)| f).collect();
                                if names != want {
                                    let canon = if vfields.is_empty() {
                                        format!("{}.{}", ep, vn)
                                    } else {
                                        format!("{}.{}({})", ep, vn, vfields.iter().map(|(f, _)| format!("{}: {}", f, f)).collect::<Vec<_>>().join(", "))
                                    };
                                    self.report(
                                        Diag::error("E-PATTERN", *psp, "a variant pattern lists every field, by name, in declaration order (use `_` for unused fields)").replace_fix(canon),
                                    );
                                    for (_, b, sp) in fields {
                                        self.declare(b, Ty::Error, false, "pattern", *sp);
                                        if let Some(i) = self.lookup(b) {
                                            self.locals[i].used = true;
                                        }
                                    }
                                } else {
                                    for ((_, b, sp), (_, ft)) in fields.iter().zip(vfields.iter()) {
                                        let t = self.subst_params(ft, &map, &HashMap::new());
                                        self.declare(b, t, false, "pattern", *sp);
                                    }
                                }
                            }
                        }
                        other => {
                            self.report(Diag::error("E-PATTERN", pat_span(other), format!("expected a variant of {}", ep)));
                        }
                    }
                    let d = self.block(&a.body);
                    all_div &= d;
                    self.pop_scope();
                }
                if let Some((b, _)) = else_body {
                    // `case _:` covers the variants not listed; the stored form names each of them
                    let rest: Vec<(String, Vec<String>)> =
                        en.variants.iter().filter(|(n, _)| !covered.contains(n)).map(|(n, fs)| (format!("{}.{}", ep, n), fs.iter().map(|f| f.0.clone()).collect())).collect();
                    self.raw.match_else.insert(scrutinee.id, rest);
                    let d = self.block(b);
                    return all_div && d;
                }
                let missing: Vec<&(String, Vec<(String, Ty)>)> = en.variants.iter().filter(|(n, _)| !covered.contains(n)).collect();
                if !missing.is_empty() {
                    let lines: Vec<String> = missing
                        .iter()
                        .map(|(n, fs)| {
                            if fs.is_empty() {
                                format!("case {}:", n)
                            } else {
                                format!("case {}({}):", n, fs.iter().map(|(f, _)| f.clone()).collect::<Vec<_>>().join(", "))
                            }
                        })
                        .collect();
                    self.report(
                        Diag::error("E-MATCH-NONEXHAUSTIVE", span, format!("match on {} does not handle: {}", ep, missing.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>().join(", ")))
                            .fix(json!({"kind": "add_arms", "text": lines.join("\n")})),
                    );
                    return all_div;
                }
                all_div
            }
            Ty::Bool | Ty::Int | Ty::Text => {
                let mut seen_t = false;
                let mut seen_f = false;
                let mut seen_vals: BTreeSet<String> = BTreeSet::new();
                for a in arms {
                    let ok = match (&a.pattern, &st) {
                        (Pattern::Bool(b, _), Ty::Bool) => {
                            if *b {
                                seen_t = true
                            } else {
                                seen_f = true
                            }
                            true
                        }
                        (Pattern::Int(i, _), Ty::Int) => {
                            if !seen_vals.insert(i.to_string()) {
                                self.report(Diag::error("E-MATCH-DUPLICATE", a.span, "duplicate case"));
                            }
                            true
                        }
                        (Pattern::Text(t, _), Ty::Text) => {
                            if !seen_vals.insert(t.clone()) {
                                self.report(Diag::error("E-MATCH-DUPLICATE", a.span, "duplicate case"));
                            }
                            true
                        }
                        _ => false,
                    };
                    if !ok {
                        self.report(Diag::error("E-PATTERN", pat_span(&a.pattern), format!("pattern does not match the scrutinee type {}", st.show())));
                    }
                    self.push_scope();
                    let d = self.block(&a.body);
                    all_div &= d;
                    self.pop_scope();
                }
                let exhaustive = st == Ty::Bool && seen_t && seen_f;
                match else_body {
                    Some((b, esp)) => {
                        if exhaustive {
                            self.report(Diag::error("E-UNREACHABLE", *esp, "the else arm is unreachable"));
                        }
                        let d = self.block(b);
                        all_div && d
                    }
                    None => {
                        if !exhaustive {
                            self.report(Diag::error("E-MATCH-NONEXHAUSTIVE", span, format!("a match on {} needs an `else` arm", st.show())).fix(json!({"kind": "add_arms", "text": "else"})));
                            return false;
                        }
                        all_div
                    }
                }
            }
            other => {
                self.report(Diag::error("E-PATTERN", span, format!("cannot match on {}; match works on enums, Bool, Int and Text", other.show())));
                false
            }
        }
    }
}

fn pat_span(p: &Pattern) -> Span {
    match p {
        Pattern::Variant { span, .. } | Pattern::Int(_, span) | Pattern::Text(_, span) | Pattern::Bool(_, span) => *span,
    }
}

fn subst_eff(e: &EffSet, emap: &HashMap<String, String>) -> EffSet {
    EffSet { labels: e.labels.clone(), vars: e.vars.iter().map(|v| emap.get(v).cloned().unwrap_or_else(|| v.clone())).collect() }
}

/// Suggest the std function for a foreign method call such as `xs.len()`.
pub fn method_hint(t: &Ty, m: &str, recv: &str) -> Option<String> {
    let (module, arg) = match t {
        Ty::List(_) => ("std.list", "xs"),
        Ty::Text => ("std.text", "text"),
        Ty::Map(_, _) => ("std.map", "m"),
        Ty::Set(_) => ("std.set", "s"),
        Ty::Named(p, _) if p == OPTION => ("std.option", "o"),
        Ty::Named(p, _) if p == RESULT => ("std.result", "r"),
        Ty::Int => ("std.int", "value"),
        Ty::Float => ("std.float", "value"),
        _ => return None,
    };
    let alias = match (module, m) {
        ("std.list", "append") | ("std.list", "add") => "push",
        ("std.list", "length") | ("std.list", "size") | ("std.text", "length") | ("std.text", "size") => "len",
        ("std.text", "strip") | ("std.text", "trim_start") => "trim",
        ("std.text", "to_lowercase") | ("std.text", "lowercase") | ("std.text", "toLowerCase") => "lower",
        ("std.text", "to_uppercase") | ("std.text", "uppercase") | ("std.text", "toUpperCase") => "upper",
        ("std.text", "startswith") | ("std.text", "startsWith") => "starts_with",
        ("std.text", "endswith") | ("std.text", "endsWith") => "ends_with",
        ("std.map", "contains") | ("std.map", "has") | ("std.map", "contains_key") => "contains_key",
        ("std.option", "unwrap_or_default") | ("std.option", "get_or") => "unwrap_or",
        ("std.int", "to_string") | ("std.float", "to_string") => "to_text",
        _ => m,
    };
    let path = format!("{}.{}", module, alias);
    if stdlib::find(&path).is_some() {
        let first_mut = path.ends_with("push") || path.ends_with("insert") || path.ends_with("remove") || path.ends_with("pop");
        if first_mut {
            return Some(format!("use {}(target: mut {}, ...)", path, recv));
        }
        return Some(format!("use {}({}: {}, ...)", path, arg, recv).replace(", ...)", if stdlib::find(&path).map(|f| f.sig.matches(':').count() <= 1).unwrap_or(false) { ")" } else { ", ...)" }));
    }
    Some(format!("there are no methods; see `agentlang ask std {}` for the functions on this type", module))
}

/// The std module (or project module) whose functions take values of this type.
pub fn type_module(t: &Ty) -> Option<String> {
    Some(match t {
        Ty::Int => "std.int".into(),
        Ty::Float => "std.float".into(),
        Ty::Bool => "std.bool".into(),
        Ty::Text => "std.text".into(),
        Ty::List(_) => "std.list".into(),
        Ty::Map(_, _) => "std.map".into(),
        Ty::Set(_) => "std.set".into(),
        Ty::Untrusted(_) => "std.taint".into(),
        Ty::Named(p, _) if p == OPTION => "std.option".into(),
        Ty::Named(p, _) if p == RESULT => "std.result".into(),
        Ty::Named(p, _) => p.rsplitn(2, '.').nth(1)?.to_string(),
        _ => return None,
    })
}

/// Resolve `recv.m(...)` to a function path. Python/JS spellings of std functions are accepted.
/// Calls whose value may be dropped: removing from a collection (`xs.pop()`, `m.remove(k)`).
fn discardable_call(e: &Expr) -> bool {
    if let ExprKind::Call { callee, .. } = &e.kind {
        let name = match &callee.kind {
            ExprKind::Path(p) => p.last().cloned().unwrap_or_default(),
            ExprKind::Field(_, n) => n.clone(),
            _ => String::new(),
        };
        return matches!(name.as_str(), "pop" | "remove" | "remove_at" | "discard" | "delete" | "pop_front");
    }
    false
}

pub fn method_target(g: &Globals, t: &Ty, m: &str, nargs: usize) -> Option<String> {
    let module = type_module(t)?;
    if module == "std.list" && m == "join" && matches!(t, Ty::List(e) if matches!(**e, Ty::Text)) {
        return Some("std.text.join".into());
    }
    let elem = match t {
        Ty::List(e) => Some((**e).clone()),
        _ => None,
    };
    let num = |base: &str| -> String {
        match &elem {
            Some(Ty::Float) => format!("{}_float", base),
            _ => format!("{}_int", base),
        }
    };
    let name: String = match (module.as_str(), m) {
        (_, "length" | "size") => "len".into(),
        ("std.text", "strip") => "trim".into(),
        ("std.text", "lowercase" | "to_lower" | "toLowerCase" | "lower_case") => "lower".into(),
        ("std.text", "uppercase" | "to_upper" | "toUpperCase" | "upper_case") => "upper".into(),
        ("std.text", "startswith" | "startsWith") => "starts_with".into(),
        ("std.text", "endswith" | "endsWith") => "ends_with".into(),
        ("std.text", "includes") => "contains".into(),
        ("std.text", "isdigit") => "is_digit".into(),
        ("std.text", "isalpha") => "is_alpha".into(),
        ("std.text", "isalnum") => "is_alnum".into(),
        ("std.text", "isspace") => "is_space".into(),
        ("std.text", "isupper") => "is_upper".into(),
        ("std.text", "islower") => "is_lower".into(),
        ("std.text", "splitlines") => "lines".into(),
        ("std.text", "split") if nargs == 0 => "split_whitespace".into(),
        ("std.text", "index" | "indexOf") => "find".into(),
        ("std.text", "rjust" | "padStart") => "pad_left".into(),
        ("std.text", "ljust" | "padEnd") => "pad_right".into(),
        ("std.list", "append") => "push".into(),
        ("std.list", "__setitem") => "set_at".into(),
        ("std.map", "__setitem") => "insert".into(),
        ("std.list", "insert") => "insert_at".into(),
        ("std.list", "includes") => "contains".into(),
        ("std.list", "index" | "indexOf") => "index_of".into(),
        ("std.list", "sorted") => "sort".into(),
        ("std.list", "reversed") => "reverse".into(),
        ("std.list", "reduce") => "fold".into(),
        ("std.list", "sum") => num("sum"),
        ("std.list", "min") => num("min"),
        ("std.list", "max") => num("max"),
        ("std.map", "get") if nargs == 2 => "get_or".into(),
        ("std.map", "has" | "containsKey" | "contains" | "has_key") => "contains_key".into(),
        ("std.map", "items") => "entries".into(),
        ("std.map", "set" | "put") => "insert".into(),
        ("std.map", "pop" | "delete") => "remove".into(),
        ("std.set", "add") => "insert".into(),
        ("std.set", "has") => "contains".into(),
        ("std.set", "discard" | "delete") => "remove".into(),
        ("std.set", "list" | "tolist") => "to_list".into(),
        ("std.option" | "std.result", "unwrap_or_default" | "get_or" | "or_else") => "unwrap_or".into(),
        ("std.int" | "std.float" | "std.bool", "str" | "to_string" | "toString") => "to_text".into(),
        (_, x) => x.to_string(),
    };
    let path = format!("{}.{}", module, name);
    if g.fns.contains_key(&path) {
        return Some(path);
    }
    // a std function in another module whose first parameter is this kind of value
    // (`untrusted.escape_untrusted()` is std.html.escape_untrusted)
    let suffix = format!(".{}", name);
    let mut found: Option<String> = None;
    for (p, fi) in g.fns.iter() {
        if p.starts_with("std.") && p.ends_with(&suffix) && p.matches('.').count() == 2 {
            if let Some((_, pt, _)) = fi.params.first() {
                let same = match (pt, t) {
                    (Ty::Named(a, _), Ty::Named(b, _)) => a == b,
                    (Ty::Param(_), _) | (Ty::Var(_), _) => false,
                    (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
                };
                if same {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(p.clone());
                }
            }
        }
    }
    found
}

// ------------------------------------------------------------------------------------------------
// checking items

/// Every first assignment in these statements (name, line), blocks included.
fn lets_of(stmts: &[Stmt], out: &mut Vec<(String, u32)>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Let { name, .. } => out.push((name.clone(), s.span.line)),
            StmtKind::If { arms, else_body } => {
                for (_, b, _) in arms {
                    lets_of(b, out);
                }
                if let Some((b, _)) = else_body {
                    lets_of(b, out);
                }
            }
            StmtKind::Match { arms, else_body, .. } => {
                for a in arms {
                    lets_of(&a.body, out);
                }
                if let Some((b, _)) = else_body {
                    lets_of(b, out);
                }
            }
            StmtKind::For { body, .. } | StmtKind::While { body, .. } => lets_of(body, out),
            _ => {}
        }
    }
}

pub fn check_fn(g: &Globals, m: &Module, f: &FnDecl) -> (Vec<Diag>, ItemFacts, EffSet, Elaboration) {
    let path = format!("{}.{}", m.path, f.name);
    let fi = g.fns.get(&path).cloned();
    let mut cx = Cx::new(g, &m.path, &m.file, &path.to_string());
    let fi = match fi {
        Some(x) => x,
        None => return (cx.diags, cx.facts, EffSet::default(), Elaboration::default()),
    };
    cx.facts.has_todo = body_has_todo(&f.body);
    lets_of(&f.body, &mut cx.later);
    let (tps, evs) = split_tparams(&f.tparams);
    cx.tparams = tps.clone();
    cx.evars = evs.clone();
    cx.declared = fi.effects.clone();
    cx.ret = fi.ret.clone();
    cx.ret_omitted = f.ret_omitted;
    // no `effects` line: every effect is allowed and the ones used become the function's effects
    cx.allow_all_effects = f.effects_inferred;
    // names & casing
    if !snake(&f.name) {
        cx.report(Diag::error("E-CASING", f.span, format!("function `{}` must be snake_case", f.name)).replace_fix(to_snake(&f.name)));
    }
    for t in &tps {
        if !pascal(t) {
            cx.report(Diag::error("E-CASING", f.span, format!("type parameter `{}` must be PascalCase (e.g. T, Key)", t)));
        }
    }
    let mut seen_p = BTreeSet::new();
    for p in &f.params {
        if !seen_p.insert(p.name.clone()) {
            cx.report(Diag::error("E-DUPLICATE-NAME", p.span, format!("parameter `{}` appears twice", p.name)));
        }
    }
    // contracts
    cx.push_scope();
    for (i, p) in f.params.iter().enumerate() {
        cx.declare(&p.name, fi.params[i].1.clone(), p.is_mut, "param", p.span);
    }
    let pure = EffSet::default();
    for r in &f.requires {
        cx.mode = Mode::Requires;
        let saved = std::mem::replace(&mut cx.declared, pure.clone());
        let saved_all = std::mem::replace(&mut cx.allow_all_effects, false);
        cx.check_expr(&r.value, &Ty::Bool);
        cx.declared = saved;
        cx.allow_all_effects = saved_all;
    }
    for r in &f.ensures {
        cx.mode = Mode::Ensures;
        let saved = std::mem::replace(&mut cx.declared, pure.clone());
        let saved_all = std::mem::replace(&mut cx.allow_all_effects, false);
        cx.check_expr(&r.value, &Ty::Bool);
        cx.declared = saved;
        cx.allow_all_effects = saved_all;
    }
    // reset "used" so contracts alone do not count as uses... (they do count: a contract reads the param)
    cx.mode = Mode::Body;
    let diverges = cx.block(&f.body);
    if !diverges && fi.ret != Ty::Unit && !fi.ret.has_error() {
        cx.report(
            Diag::error("E-MISSING-RETURN", Span::new(f.end_line, 1), format!("function `{}` returns {} but control can reach `end fn` without `return`", f.name, fi.ret.show()))
                .note("every path must end in `return value` or `fail(why: \"...\")`; the last expression is not returned implicitly"),
        );
    }
    cx.pop_scope();
    // effects declared but never used (only labels; effect variables are part of the signature)
    let used = cx.effects_used.clone();
    let inferred_eff = if f.effects_inferred {
        let mut e = EffSet::default();
        e.labels = used.labels.clone();
        e.vars = used.vars.iter().filter(|v| evs.contains(v)).cloned().collect();
        Some(e)
    } else {
        None
    };
    for l in fi.effects.labels.iter().filter(|_| !f.effects_inferred) {
        if !used.labels.contains(l) && !cx.facts.has_todo && fi.effects.labels.len() > 0 {
            cx.diags.push(
                Diag::warning("W-EFFECT-UNUSED", f.effects_span, format!("effect `{}` is declared but nothing in the body needs it", l))
                    .in_file(&m.file)
                    .symbol(path.to_string()),
            );
        }
    }
    // examples
    for ex in &f.examples {
        let mut ecx = Cx::new(g, &m.path, &m.file, &path.to_string());
        ecx.mode = Mode::Example;
        ecx.allow_all_effects = true;
        ecx.check_expr(&ex.value, &Ty::Bool);
        assertion_strength(&mut ecx, &ex.value, ex.span, None);
        let el = ecx.finish_elab();
        cx.raw.rewrites.extend(el.rewrites);
        cx.facts.refs.extend(ecx.facts.refs.iter().cloned());
        cx.diags.extend(ecx.diags);
    }
    let mut elab = cx.finish_elab();
    let eff = match inferred_eff {
        Some(e) => {
            elab.fn_effects.insert(path.clone(), eff_to_expr(&e));
            e
        }
        None => fi.effects.clone(),
    };
    (cx.diags, cx.facts, eff, elab)
}

pub fn body_has_todo(b: &[Stmt]) -> bool {
    b.iter().any(|s| match &s.kind {
        StmtKind::Todo => true,
        StmtKind::If { arms, else_body } => arms.iter().any(|(_, b, _)| body_has_todo(b)) || else_body.as_ref().map(|(b, _)| body_has_todo(b)).unwrap_or(false),
        StmtKind::Match { arms, else_body, .. } => arms.iter().any(|a| body_has_todo(&a.body)) || else_body.as_ref().map(|(b, _)| body_has_todo(b)).unwrap_or(false),
        StmtKind::For { body, .. } | StmtKind::While { body, .. } => body_has_todo(body),
        _ => false,
    })
}

/// An assertion compares against a literal (S18), and a property may not put the covered function on both sides.
fn is_literal_expr(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Text(_) | ExprKind::Bool(_) => true,
        ExprKind::List(xs) => xs.iter().all(is_literal_expr),
        ExprKind::Map(xs) => xs.iter().all(|(k, v)| is_literal_expr(k) && is_literal_expr(v)),
        ExprKind::Paren(x) => is_literal_expr(x),
        // enum variants / record constructors with literal fields; std.taint.test_input of a literal
        ExprKind::Path(p) => p.len() >= 3 && p[0] != "" && p.last().map(|l| l.chars().next().map(|c| c.is_ascii_lowercase()).unwrap_or(false)).unwrap_or(false) && p[p.len() - 2].chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false),
        ExprKind::Call { callee, args } => {
            let ok_callee = match &callee.kind {
                ExprKind::Path(p) => {
                    let n = p.len();
                    // Type(…) or Enum.variant(…)
                    (n >= 2 && p[n - 1].chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false))
                        || (n >= 3 && p[n - 2].chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false))
                        || p.join(".") == "std.taint.test_input"
                }
                _ => false,
            };
            ok_callee && args.iter().all(|a| is_literal_expr(&a.value))
        }
        _ => false,
    }
}

fn mentions(e: &Expr, path: &str) -> bool {
    match &e.kind {
        ExprKind::Path(p) => p.join(".") == path,
        ExprKind::Call { callee, args } => mentions(callee, path) || args.iter().any(|a| mentions(&a.value, path)),
        ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => mentions(a, path) || mentions(b, path),
        ExprKind::Cond(c, a, b) => mentions(c, path) || mentions(a, path) || mentions(b, path),
        ExprKind::Not(x) | ExprKind::Neg(x) | ExprKind::Try(x) | ExprKind::Paren(x) | ExprKind::Old(x) => mentions(x, path),
        ExprKind::Field(x, _) => mentions(x, path),
        ExprKind::List(xs) => xs.iter().any(|x| mentions(x, path)),
        ExprKind::Map(xs) => xs.iter().any(|(a, b)| mentions(a, path) || mentions(b, path)),
        ExprKind::Closure { body, .. } => mentions(body, path),
        _ => false,
    }
}

fn assertion_strength(cx: &mut Cx, e: &Expr, span: Span, property_covers: Option<&[String]>) {
    if let Some(covers) = property_covers {
        if let ExprKind::Binary(BinOp::Eq, l, r) = &e.kind {
            for c in covers {
                if mentions(l, c) && mentions(r, c) {
                    cx.report(Diag::error("E-WEAK-ASSERT", span, format!("`{}` appears on both sides of the comparison; the assertion cannot fail by construction", c)));
                }
            }
        }
        return;
    }
    match &e.kind {
        ExprKind::Binary(BinOp::Eq, l, r) => {
            if !is_literal_expr(l) && !is_literal_expr(r) {
                cx.report(
                    Diag::error("E-WEAK-ASSERT", span, "an example or expect compares against a literal value: `call(...) == <literal>`")
                        .note("for relationships between computed values, write a `property` block"),
                );
            }
        }
        _ => {
            cx.report(
                Diag::error("E-WEAK-ASSERT", span, "an example or expect must be an `==` comparison with a literal on one side")
                    .note("for a Bool result write `... == true` or `... == false`"),
            );
        }
    }
}

pub fn check_test(g: &Globals, m: &Module, t: &TestDecl) -> (Vec<Diag>, ItemFacts, Elaboration) {
    let sym = format!("{}.\"{}\"", m.path, t.name);
    let mut cx = Cx::new(g, &m.path, &m.file, &sym);
    cx.mode = Mode::Test;
    cx.allow_all_effects = true;
    let mut covers = vec![];
    for c in &t.covers {
        if !g.fns.contains_key(&c.value) {
            let all: Vec<String> = g.fns.keys().cloned().collect();
            let near = nearest(&c.value, all.iter(), 2);
            let mut d = Diag::error("E-COVERS", c.span, format!("`covers {}` does not name a function", c.value));
            if !near.is_empty() {
                d = d.replace_fix(format!("covers {}", near[0]));
            }
            cx.report(d);
        } else if !c.value.starts_with(&format!("{}.", m.path)) || c.value[m.path.len() + 1..].contains('.') {
            cx.report(Diag::error("E-COVERS", c.span, "a test lives in the same module as the function it covers"));
        }
        covers.push(c.value.clone());
        cx.facts.refs.insert(c.value.clone());
    }
    if t.covers.is_empty() {
        cx.report(Diag::error("E-COVERS", t.span, "a test names the function it covers: add `covers module.path.function` as its first line"));
    }
    cx.push_scope();
    for (n, ty, sp) in &t.foralls {
        match resolve_type(g, ty, &TypeScope { tparams: &[] }, &[]) {
            Ok(tt) => {
                if tt.has_fn() {
                    cx.report(Diag::error("E-PROPERTY", *sp, "cannot generate function values"));
                }
                cx.declare(n, tt, false, "let", *sp)
            }
            Err(d) => {
                cx.report(d);
                cx.declare(n, Ty::Error, false, "let", *sp);
            }
        }
    }
    let mut n_expect = 0;
    for l in &t.lines {
        match l {
            TestLine::Let { name, ty, value, span } => {
                let tt = match ty {
                    Some(te) => {
                        let tt = match resolve_type(g, te, &TypeScope { tparams: &[] }, &[]) {
                            Ok(x) => x,
                            Err(d) => {
                                cx.report(d);
                                Ty::Error
                            }
                        };
                        cx.check_expr(value, &tt);
                        tt
                    }
                    None => {
                        let tt = cx.expr(value, None);
                        cx.raw.let_types.push((value.id, tt.clone(), *span, name.clone()));
                        tt
                    }
                };
                cx.declare(name, tt, false, "let", *span);
            }
            TestLine::Expect { expr, span } => {
                n_expect += 1;
                cx.check_expr(expr, &Ty::Bool);
                assertion_strength(&mut cx, expr, *span, if t.is_property { Some(&covers) } else { None });
            }
        }
    }
    if n_expect == 0 {
        cx.report(Diag::error("E-TEST-EMPTY", t.span, "a test needs at least one `expect` line"));
    }
    cx.pop_scope();
    let el = cx.finish_elab();
    (cx.diags, cx.facts, el)
}

pub fn check_type_decl(g: &Globals, m: &Module, t: &TypeDecl) -> (Vec<Diag>, ItemFacts) {
    let path = format!("{}.{}", m.path, t.name);
    let mut cx = Cx::new(g, &m.path, &m.file, &path.to_string());
    if !pascal(&t.name) {
        cx.report(Diag::error("E-CASING", t.span, format!("type `{}` must be PascalCase", t.name)).replace_fix(to_pascal(&t.name)));
    }
    let mut seen = BTreeSet::new();
    for f in &t.fields {
        if !snake(&f.name) {
            cx.report(Diag::error("E-CASING", f.span, format!("field `{}` must be snake_case", f.name)).replace_fix(to_snake(&f.name)));
        }
        if !seen.insert(f.name.clone()) {
            cx.report(Diag::error("E-DUPLICATE-NAME", f.span, format!("field `{}` appears twice", f.name)));
        }
        collect_type_refs(&f.ty, &mut cx.facts.refs);
    }
    if t.fields.is_empty() {
        cx.report(Diag::error("E-TYPE-EMPTY", t.span, "a record needs at least one field"));
    }
    if let Some(r) = g.records.get(&path) {
        cx.mode = Mode::Invariant;
        cx.push_scope();
        for (n, ft) in r.fields.clone() {
            cx.declare(&n, ft, false, "field", t.span);
            let i = cx.lookup(&n).unwrap();
            cx.locals[i].used = true;
        }
        for inv in &t.invariants {
            cx.check_expr(&inv.value, &Ty::Bool);
        }
        cx.pop_scope();
    }
    (cx.diags, cx.facts)
}

pub fn check_enum_decl(g: &Globals, m: &Module, e: &EnumDecl) -> (Vec<Diag>, ItemFacts) {
    let path = format!("{}.{}", m.path, e.name);
    let mut cx = Cx::new(g, &m.path, &m.file, &path.to_string());
    if !pascal(&e.name) {
        cx.report(Diag::error("E-CASING", e.span, format!("enum `{}` must be PascalCase", e.name)).replace_fix(to_pascal(&e.name)));
    }
    let mut seen = BTreeSet::new();
    for v in &e.variants {
        if !snake(&v.name) && !pascal(&v.name) {
            cx.report(Diag::error("E-CASING", v.span, format!("variant `{}` must be snake_case or PascalCase", v.name)).replace_fix(to_snake(&v.name)));
        }
        if !seen.insert(v.name.clone()) {
            cx.report(Diag::error("E-DUPLICATE-NAME", v.span, format!("variant `{}` appears twice", v.name)));
        }
        for f in &v.fields {
            collect_type_refs(&f.ty, &mut cx.facts.refs);
        }
    }
    if e.variants.is_empty() {
        cx.report(Diag::error("E-TYPE-EMPTY", e.span, "an enum needs at least one variant"));
    }
    (cx.diags, cx.facts)
}

pub fn check_const(g: &Globals, m: &Module, c: &ConstDecl) -> (Vec<Diag>, ItemFacts) {
    let path = format!("{}.{}", m.path, c.name);
    let mut cx = Cx::new(g, &m.path, &m.file, &path.to_string());
    if !snake(&c.name) {
        cx.report(Diag::error("E-CASING", c.span, format!("constant `{}` must be snake_case", c.name)).replace_fix(to_snake(&c.name)));
    }
    if let Some(ci) = g.consts.get(&path) {
        let t = ci.ty.clone();
        cx.check_expr(&c.value, &t);
        // a value written out: literals, records and variants of them, and other constants
        // (which must come earlier, so no constant can refer to itself)
        let mut bad = false;
        let earlier: Vec<String> = m.items.iter().take_while(|it| !matches!(it, Item::Const(x) if x.name == c.name)).filter_map(|it| if let Item::Const(x) = it { Some(format!("{}.{}", m.path, x.name)) } else { None }).collect();
        crate::probe::walk_expr(&c.value, &mut |e| match &e.kind {
            ExprKind::Path(p) => {
                let full = p.join(".");
                if g.consts.get(&full).map(|k| k.module == m.path && !earlier.contains(&full)).unwrap_or(false) {
                    bad = true;
                }
            }
            ExprKind::Call { callee, .. } => {
                if let ExprKind::Path(p) = &callee.kind {
                    let full = p.join(".");
                    if g.fns.contains_key(&full) && full != "std.taint.test_input" {
                        bad = true;
                    }
                }
            }
            ExprKind::Try(_) => bad = true,
            _ => {}
        });
        if bad {
            cx.report(Diag::error("E-CONST", c.span, "a constant's value is written out: literals, records, variants and constants declared above it in the module; no function calls"));
        }
    }
    (cx.diags, cx.facts)
}

pub fn collect_type_refs(t: &TypeExpr, out: &mut BTreeSet<String>) {
    match t {
        TypeExpr::Named { path, args, .. } => {
            if path.contains('.') {
                out.insert(path.clone());
            }
            for a in args {
                collect_type_refs(a, out);
            }
        }
        TypeExpr::Fn { params, ret, .. } => {
            for (_, p) in params {
                collect_type_refs(p, out);
            }
            collect_type_refs(ret, out);
        }
    }
}

/// Check a standalone expression (for `agentlang eval --expr`), with every effect allowed.
pub fn check_standalone_expr(g: &Globals, e: &Expr) -> (Ty, Vec<Diag>) {
    let mut cx = Cx::new(g, "<eval>", "<eval>", "<eval>");
    cx.mode = Mode::Test;
    cx.allow_all_effects = true;
    let t = cx.expr(e, None);
    let t = cx.zonk(&t);
    (t, cx.diags)
}

pub fn check_project(g: &Globals, modules: &[&Module]) -> CheckOutput {
    let mut elab = Elaboration::default();
    let mut diags = vec![];
    let mut facts = BTreeMap::new();
    let mut blocked = BTreeSet::new();
    for m in modules {
        for it in &m.items {
            let path = format!("{}.{}", m.path, it.name());
            let (ds, mut fx) = match it {
                Item::Fn(f) => {
                    let (d, mut fx, _, el) = check_fn(g, m, f);
                    elab.extend(el);
                    for p in &f.params {
                        collect_type_refs(&p.ty, &mut fx.refs);
                    }
                    collect_type_refs(&f.ret, &mut fx.refs);
                    (d, fx)
                }
                Item::Test(t) => {
                    let (d, fx, el) = check_test(g, m, t);
                    elab.extend(el);
                    (d, fx)
                }
                Item::Type(t) => check_type_decl(g, m, t),
                Item::Enum(e) => check_enum_decl(g, m, e),
                Item::Const(c) => check_const(g, m, c),
            };
            if ds.iter().any(|d| d.severity == crate::diag::Severity::Error && is_blocking(d.code)) {
                blocked.insert(m.path.clone());
            }
            fx.refs.remove(&path);
            let key = if let Item::Test(t) = it { format!("{}.\"{}\"", m.path, t.name) } else { path };
            facts.insert(key, fx);
            diags.extend(ds);
        }
    }
    CheckOutput { elab, diags, facts, blocked_modules: blocked }
}

/// Errors that make running code unsafe (the interpreter assumes well-typed programs).
pub fn is_blocking(code: &str) -> bool {
    !matches!(
        code,
        "E-NONCANONICAL"
            | "E-UNUSED-BINDING"
            | "E-UNUSED-PARAM"
            | "E-UNUSED-ITEM"
            | "E-VAR-NEVER-REASSIGNED"
            | "E-MUT-UNUSED"
            | "E-CASING"
            | "E-WEAK-ASSERT"
            | "E-UNTESTED"
            | "E-LIMIT"
            | "E-DUPLICATE-BODY"
            | "E-GLOSSARY"
            | "E-UNREACHABLE"
            | "E-WHY-EMPTY"
            | "E-COVERS"
            | "E-TEST-EMPTY"
            | "E-DEBUG"
            | "E-TODO"
            | "E-NO-CONTRACT"
            | "E-UNCOVERED-BRANCH"
    )
}

/// Diagnostics about style and test hygiene: warnings in the dev profile, errors in release.
pub fn is_hygiene(code: &str) -> bool {
    !is_blocking(code) && !matches!(code, "E-DEBUG" | "E-TODO")
}
