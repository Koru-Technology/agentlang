use crate::ast::Module;
use crate::diag::{Diag, Span};
use crate::lexer;
use crate::parser::Parser;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default, Clone, Debug)]
pub struct Manifest {
    pub name: String,
    pub grants: BTreeMap<String, Vec<String>>,
    /// preferred word -> banned synonyms
    pub glossary: BTreeMap<String, (String, Vec<String>)>,
    pub decisions: Vec<(String, String)>,
    pub rules_off: Vec<String>,
    pub raw: String,
}

pub struct SourceFile {
    pub rel: String,
    pub text: String,
    pub module: Option<Module>,
}

pub struct Project {
    pub root: PathBuf,
    pub manifest: Manifest,
    pub files: Vec<SourceFile>,
    pub diags: Vec<Diag>,
}

pub fn find_root(start: &Path) -> Option<PathBuf> {
    let mut cur = start.canonicalize().ok()?;
    loop {
        if cur.join("agentlang.toml").exists() {
            return Some(cur);
        }
        if !cur.pop() {
            return None;
        }
    }
}

fn banned_words(desc: &str) -> Vec<String> {
    // words in single quotes after "never", e.g. "a paying account; never 'user' or 'client'"
    let mut out = vec![];
    if let Some(idx) = desc.find("never") {
        let rest = &desc[idx..];
        let parts: Vec<&str> = rest.split('\'').collect();
        for (i, p) in parts.iter().enumerate() {
            if i % 2 == 1 && !p.trim().is_empty() {
                out.push(p.trim().to_lowercase());
            }
        }
    }
    out
}

pub fn load_manifest(root: &Path) -> Result<Manifest, Diag> {
    let raw = std::fs::read_to_string(root.join("agentlang.toml"))
        .map_err(|e| Diag::error("E-MANIFEST", Span::default(), format!("cannot read agentlang.toml: {}", e)))?;
    let v: toml::Value = raw
        .parse()
        .map_err(|e| Diag::error("E-MANIFEST", Span::default(), format!("agentlang.toml is not valid TOML: {}", e)).in_file("agentlang.toml"))?;
    let mut m = Manifest { raw: raw.clone(), ..Default::default() };
    if let Some(p) = v.get("project") {
        m.name = p.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    }
    if let Some(g) = v.get("grants").and_then(|x| x.as_table()) {
        for (k, val) in g {
            let list = val.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            m.grants.insert(k.clone(), list);
        }
    }
    if let Some(g) = v.get("glossary").and_then(|x| x.as_table()) {
        for (k, val) in g {
            let d = val.as_str().unwrap_or("").to_string();
            let banned = banned_words(&d);
            m.glossary.insert(k.clone(), (d, banned));
        }
    }
    if let Some(ds) = v.get("decisions").and_then(|x| x.as_array()) {
        for d in ds {
            m.decisions.push((
                d.get("date").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                d.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            ));
        }
    }
    if let Some(r) = v.get("rules").and_then(|x| x.get("off")).and_then(|x| x.as_array()) {
        m.rules_off = r.iter().filter_map(|x| x.as_str().map(String::from)).collect();
    }
    Ok(m)
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                collect_files(&p, out);
            } else if p.extension().map(|e| e == "agentlang").unwrap_or(false) {
                out.push(p);
            }
        }
    }
}

pub fn parse_source(rel: &str, text: &str) -> (Option<Module>, Vec<Diag>) {
    match lexer::lex(text) {
        Err(d) => (None, vec![d.in_file(rel)]),
        Ok(toks) => {
            let mut p = Parser::new(&toks);
            let (m, ds) = p.parse_module(rel);
            (m, ds.into_iter().map(|d| d.in_file(rel)).collect())
        }
    }
}

pub fn load(root: &Path) -> Result<Project, Diag> {
    let manifest = load_manifest(root)?;
    let mut paths = vec![];
    collect_files(&root.join("src"), &mut paths);
    let mut files = vec![];
    let mut diags = vec![];
    for p in paths {
        let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().to_string();
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => {
                diags.push(Diag::error("E-IO", Span::default(), format!("cannot read: {}", e)).in_file(&rel));
                continue;
            }
        };
        let (module, ds) = parse_source(&rel, &text);
        diags.extend(ds);
        if let Some(m) = &module {
            // module path must match the file location: src/app/stats.agentlang <-> app.stats
            let expected: String = rel
                .trim_start_matches("src/")
                .trim_end_matches(".agentlang")
                .replace('/', ".");
            if m.path != expected {
                diags.push(
                    Diag::error("E-MODULE-PATH", Span::new(1, 1), format!("module `{}` is declared in a file whose location says `{}`", m.path, expected))
                        .in_file(&rel)
                        .replace_fix(format!("module {}", expected)),
                );
            }
            if m.path == "std" || m.path.starts_with("std.") {
                diags.push(Diag::error("E-MODULE-PATH", Span::new(1, 1), "the `std` namespace is reserved").in_file(&rel));
            }
        }
        files.push(SourceFile { rel, text, module });
    }
    if files.is_empty() {
        diags.push(Diag::error("E-PROJECT", Span::default(), "no .agentlang files under src/").in_file("src"));
    }
    Ok(Project { root: root.to_path_buf(), manifest, files, diags })
}
