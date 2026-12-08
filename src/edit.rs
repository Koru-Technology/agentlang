//! `agentlang edit`: change one item by name instead of by line numbers or exact text matches.
//!
//!   agentlang edit show PATH          print the item's source
//!   agentlang edit set PATH           replace the item with the text on stdin
//!   agentlang edit add MODULE         append the item(s) on stdin to a module
//!   agentlang edit remove PATH        delete the item
//!
//! PATH is `module.path.name` (a function, type, enum or const) or `module.path."test name"`.
//! The edited file must still parse, or nothing is written. Each change is followed by a check.

use crate::ast::*;
use crate::project;
use serde_json::{json, Value as J};
use std::io::Read;
use std::path::{Path, PathBuf};

fn item_name(it: &Item) -> String {
    match it {
        Item::Fn(f) => f.name.clone(),
        Item::Type(t) => t.name.clone(),
        Item::Enum(e) => e.name.clone(),
        Item::Const(c) => c.name.clone(),
        Item::Test(t) => format!("\"{}\"", t.name),
    }
}

fn split_path(path: &str) -> Option<(String, String)> {
    if let Some(i) = path.find(".\"") {
        return Some((path[..i].to_string(), path[i + 1..].to_string()));
    }
    let i = path.rfind('.')?;
    Some((path[..i].to_string(), path[i + 1..].to_string()))
}

fn stdin_text() -> String {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    s.trim_end().to_string()
}

fn located(proj: &project::Project, path: &str) -> Result<(usize, u32, u32), J> {
    let (module, name) = split_path(path).ok_or_else(|| json!({"error": format!("`{}` is not module.path.item", path)}))?;
    let fi = proj
        .files
        .iter()
        .position(|f| f.module.as_ref().map(|m| m.path == module).unwrap_or(false))
        .ok_or_else(|| json!({"error": format!("no module `{}` (or it does not parse; see agentlang check)", module)}))?;
    let m = proj.files[fi].module.as_ref().unwrap();
    let names: Vec<String> = m.items.iter().map(item_name).collect();
    let it = m.items.iter().find(|i| item_name(i) == name).ok_or_else(|| json!({"error": format!("no item `{}` in {}", name, module), "items": names}))?;
    let (a, b) = it.lines();
    Ok((fi, a, b))
}

fn write_checked(root: &Path, rel: &str, text: &str) -> Result<(), J> {
    let (m, ds) = project::parse_source(rel, text);
    if m.is_none() || ds.iter().any(|d| d.code == "E-SYNTAX" || d.code == "E-FOREIGN-SYNTAX" || d.code == "E-INDENT") {
        return Err(json!({"error": "the edited file would not parse; nothing was written", "diagnostics": ds.iter().map(|d| d.to_json()).collect::<Vec<_>>()}));
    }
    std::fs::write(root.join(rel), text).map_err(|e| json!({"error": e.to_string()}))
}

fn check_summary(root: &Path) -> J {
    match crate::driver::run_check(root, false) {
        Ok(r) => json!({"verdict": r.verdict["verdict"], "diagnostics": r.diags.iter().take(8).map(|d| d.to_json()).collect::<Vec<_>>()}),
        Err(d) => json!({"verdict": "red", "diagnostics": [d.to_json()]}),
    }
}

pub fn cmd(root: &Path, args: &[String]) -> (J, i32) {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("");
    let target = args.get(1).cloned().unwrap_or_default();
    let proj = match project::load(root) {
        Ok(p) => p,
        Err(d) => return (json!({"error": d.to_json()}), 1),
    };
    let lines_of = |fi: usize| -> Vec<String> { proj.files[fi].text.split('\n').map(|s| s.to_string()).collect() };
    match sub {
        "show" => match located(&proj, &target) {
            Ok((fi, a, b)) => {
                let ls = lines_of(fi);
                (json!({"file": proj.files[fi].rel, "from_line": a, "to_line": b, "text": ls[(a - 1) as usize..b as usize].join("\n")}), 0)
            }
            Err(e) => (e, 1),
        },
        "set" | "remove" => match located(&proj, &target) {
            Ok((fi, a, b)) => {
                let mut ls = lines_of(fi);
                let (from, to) = ((a - 1) as usize, b as usize);
                if sub == "set" {
                    let new = stdin_text();
                    if new.trim().is_empty() {
                        return (json!({"error": "no item text on stdin; use `agentlang edit remove` to delete"}), 2);
                    }
                    ls.splice(from..to, new.split('\n').map(|s| s.to_string()));
                } else {
                    let mut to = to;
                    if ls.get(to).map(|l| l.trim().is_empty()).unwrap_or(false) {
                        to += 1;
                    }
                    ls.drain(from..to);
                }
                let rel = proj.files[fi].rel.clone();
                match write_checked(root, &rel, &ls.join("\n")) {
                    Ok(()) => (json!({"edited": rel, "check": check_summary(root)}), 0),
                    Err(e) => (e, 1),
                }
            }
            Err(e) => (e, 1),
        },
        "add" => {
            let fi = match proj.files.iter().position(|f| f.module.as_ref().map(|m| m.path == target).unwrap_or(false)) {
                Some(i) => i,
                None => {
                    // a new dotted module: its file is created with the items
                    let made = match create_new_modules(root, &Some(target.to_string()), "") {
                        Ok(m) if !m.is_empty() => m,
                        _ => return (json!({"error": format!("no module `{}`", target)}), 1),
                    };
                    let rel = made[0].strip_prefix(root).unwrap_or(&made[0]).to_string_lossy().to_string();
                    let text = format!("module {}\n\n{}\n", target, stdin_text().trim_end());
                    return match write_checked(root, &rel, &text) {
                        Ok(()) => (json!({"edited": rel, "created": true, "check": check_summary(root)}), 0),
                        Err(e) => {
                            let _ = std::fs::remove_file(&made[0]);
                            (e, 1)
                        }
                    };
                }
            };
            let new = stdin_text();
            let mut text = proj.files[fi].text.trim_end().to_string();
            text.push_str("\n\n");
            text.push_str(&new);
            text.push('\n');
            let rel = proj.files[fi].rel.clone();
            match write_checked(root, &rel, &text) {
                Ok(()) => (json!({"edited": rel, "check": check_summary(root)}), 0),
                Err(e) => (e, 1),
            }
        }
        _ => (
            json!({"error": "usage: agentlang edit show|set|remove PATH, agentlang edit add MODULE (item text on stdin)", "example": "agentlang edit set app.solution.merge < new_merge.agentlang"}),
            2,
        ),
    }
}

/// What a `put` did: the files written and the items it carried, as `module.name`.
/// words that start an item of a put
const ITEM_WORDS: &[&str] = &["pub", "fn", "def", "type", "enum", "const", "test", "property"];

/// marks a line replacement that removes the line
const DELETED: &str = "\u{0}";

pub struct PutResult {
    /// `module.name` of every item that did not exist before
    pub added: Vec<String>,
    pub files: Vec<String>,
    pub items: Vec<String>,
    /// items of the text that did not parse and were left out, each with its error
    pub rejected: Vec<String>,
}

/// `agentlang put [MODULE]`: upsert the items on stdin by name, across the whole project. An item whose
/// name exists is replaced where it lives; a new item goes to the module named by the nearest
/// `module X` line above it on stdin (or MODULE, or the module of the item before it, or the only
/// module). Nothing is written unless every changed file still parses.
/// A `module a.b.c` line (or module argument) naming a module that has no file yet creates it:
/// src/a/b/c.agentlang with only its `module` line. The files made are removed if the put fails.
fn create_new_modules(root: &Path, module_arg: &Option<String>, input: &str) -> Result<Vec<PathBuf>, String> {
    let mut wanted: Vec<String> = input.split('\n').filter_map(|l| l.strip_prefix("module ")).map(|r| r.trim().to_string()).collect();
    wanted.extend(module_arg.iter().cloned());
    let mut made = vec![];
    for mp in wanted {
        let valid = mp.contains('.') && mp.split('.').all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
        if !valid || mp == "std" || mp.starts_with("std.") {
            continue;
        }
        let path = root.join("src").join(format!("{}.agentlang", mp.replace('.', "/")));
        if path.exists() {
            continue;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
        }
        std::fs::write(&path, format!("module {}\n", mp)).map_err(|e| format!("cannot create {}: {}", path.display(), e))?;
        made.push(path);
    }
    Ok(made)
}

pub fn put(root: &Path, module_arg: Option<String>, input: &str) -> Result<PutResult, String> {
    let made = create_new_modules(root, &module_arg, input)?;
    let r = put_into(root, module_arg, input);
    if r.is_err() {
        for p in &made {
            let _ = std::fs::remove_file(p);
        }
    }
    r
}

fn put_into(root: &Path, module_arg: Option<String>, input: &str) -> Result<PutResult, String> {
    let mut proj = project::load(root).map_err(|d| d.message)?;
    let hints = place_hints(&proj, input);
    // `example CALL == ?` asks for the result: it is stored as `CALL == CALL` (always true) and
    // filled in with what the call returns once the program checks
    let input: String = input
        .split('\n')
        .map(|l| {
            let t = l.trim_end();
            let body = t.trim_start();
            let body = if body.starts_with('@') { body.split_once(' ').map(|x| x.1.trim_start()).unwrap_or("") } else { body };
            match (body.strip_prefix("example "), t.strip_suffix(" == ?")) {
                (Some(rest), Some(head)) => format!("{} == {}", head, rest.strip_suffix(" == ?").unwrap_or(rest)),
                _ => l.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let input = expand_signatures(&proj, input.trim_end());
    let (input, mut line_edits) = take_line_edits(input.trim_end())?;
    fix_modules(&proj, &mut line_edits);
    let input = hoist_headers(&input);
    // line edits are applied first, in memory: everything else in the put (kept bodies, added
    // cases, whole items) then works on the edited text
    let mut shown_now: Vec<(String, u32, String)> = vec![];
    let mut edited_items: Vec<(String, Option<String>)> = vec![];
    let mut edited_files: std::collections::BTreeSet<usize> = Default::default();
    {
        // per file: plain replacements, and groups of lines added after one line
        let mut per: std::collections::BTreeMap<usize, (Vec<(u32, u32, String)>, Vec<AddGroup>)> = Default::default();
        for e in &line_edits {
            let target = proj
                .files
                .iter()
                .position(|f| f.module.as_ref().map(|m| m.path == e.module || m.path.rsplit('.').next() == Some(e.module.as_str())).unwrap_or(false))
                .ok_or_else(|| format!("no module `{}` for `@{}:{}`", e.module, e.module, e.line))?;
            let f = &proj.files[target];
            let m = f.module.as_ref().unwrap();
            let short = m.path.rsplit('.').next().unwrap_or(&m.path).to_string();
            let old_lines: Vec<String> = f.text.trim_end().split('\n').map(|s| s.to_string()).collect();
            let line = relocate(root, &short, e.line, &old_lines)?;
            if line == 0 || line as usize > old_lines.len() {
                return Err(format!("`@{}:{}`: {} has {} lines; nothing was written", e.module, e.line, f.rel, old_lines.len()));
            }
            let old = &old_lines[(line - 1) as usize];
            let indent = indent_of(old);
            if let Some(it) = m.items.iter().find(|it| it.lines().0 <= line && line <= it.lines().1) {
                edited_items.push((format!("{}.{}", m.path, item_name(it)), if e.insert { None } else { e.first.as_ref().map(|t| t.trim().to_string()) }));
            }
            let entry = per.entry(target).or_default();
            if e.insert {
                let t = match &e.first {
                    Some(t) => t,
                    None => return Err(format!("`@{}:{}+` has no text to add", e.module, e.line)),
                };
                let row = AddLine { lead: indent_of(t), plus: e.plus.max(1) - 1, text: t.trim().to_string(), rest: e.rest.iter().map(|r| r.trim_end().to_string()).collect() };
                match entry.1.iter_mut().find(|g| g.line == line) {
                    Some(g) => g.rows.push(row),
                    None => entry.1.push(AddGroup { line, indent, rows: vec![row] }),
                }
            } else {
                let mut new: Vec<String> = vec![];
                if let Some(t) = &e.first {
                    new.push(format!("{}{}", " ".repeat(indent), t.trim()));
                    shown_now.push((short.clone(), e.line, new[0].clone()));
                }
                new.extend(e.rest.iter().map(|r| r.trim_end().to_string()));
                entry.0.push((line, line, if new.is_empty() { DELETED.to_string() } else { new.join("\n") }));
            }
        }
        for (fi, (replaces, groups)) in per {
            let f = &mut proj.files[fi];
            let base: Vec<String> = f.text.trim_end().split('\n').map(|s| s.to_string()).collect();
            let bad = |ds: &[crate::diag::Diag]| ds.iter().any(|d| d.code == "E-SYNTAX" || d.code == "E-FOREIGN-SYNTAX" || d.code == "E-INDENT");
            let build = |cfg: &[(bool, i32)]| -> String {
                let mut all = replaces.clone();
                for (g, c) in groups.iter().zip(cfg) {
                    all.push((g.line + 1, g.line, g.render(c.0, c.1)));
                }
                let mut lines = base.clone();
                // bottom-up; at one line the replacement goes before the lines added after it
                all.sort_by(|x, y| y.0.cmp(&x.0).then(y.1.cmp(&x.1)));
                for (a, b, body) in all {
                    let new: Vec<String> = if body == DELETED { vec![] } else { body.split('\n').map(|s| s.to_string()).collect() };
                    lines.splice((a - 1) as usize..b as usize, new);
                }
                lines.join("\n") + "\n"
            };
            // the indentation of added lines is read as written (see AddGroup::relative); when
            // the file does not parse that way, the other readings are tried, one group at a time
            let mut cfg: Vec<(bool, i32)> = groups.iter().map(|g| (g.relative(), 0)).collect();
            let mut out = build(&cfg);
            let (mut m, mut ds) = project::parse_source(&f.rel, &out);
            let first_err = ds.first().map(|d| format!("{} line {}: {}", d.code, d.span.line, d.message)).unwrap_or_default();
            let mut rounds = 0;
            while (m.is_none() || bad(&ds)) && rounds < groups.len() {
                rounds += 1;
                let now = ds.first().map(|d| d.span.line).unwrap_or(0);
                let mut best: Option<(u32, Vec<(bool, i32)>)> = None;
                'search: for gi in 0..groups.len() {
                    for rel in [cfg[gi].0, !cfg[gi].0] {
                        for shift in [0, -4, 4, -8] {
                            if (rel, shift) == cfg[gi] {
                                continue;
                            }
                            let mut c = cfg.clone();
                            c[gi] = (rel, shift);
                            let (tm, tds) = project::parse_source(&f.rel, &build(&c));
                            if tm.is_some() && !bad(&tds) {
                                best = Some((u32::MAX, c));
                                break 'search;
                            }
                            let at = tds.first().map(|d| d.span.line).unwrap_or(0);
                            if at > now && best.as_ref().map(|b| at > b.0).unwrap_or(true) {
                                best = Some((at, c));
                            }
                        }
                    }
                }
                match best {
                    Some((_, c)) => cfg = c,
                    None => break,
                }
                out = build(&cfg);
                let again = project::parse_source(&f.rel, &out);
                m = again.0;
                ds = again.1;
            }
            if m.is_none() || bad(&ds) {
                return Err(format!("{} would not parse after the `@` line changes ({}); nothing was written. For a change of several lines send the whole body under `name:` instead", f.rel, first_err));
            }
            f.text = out;
            f.module = m;
            edited_files.insert(fi);
        }
    }
    let input = {
        let ls: Vec<&str> = input.split('\n').collect();
        let mut keep: Vec<&str> = vec![];
        for (i, l) in ls.iter().enumerate() {
            let t = l.trim_end();
            let lone = !line_edits.is_empty() && !l.starts_with(' ') && t.ends_with(':') && t[..t.len() - 1].chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') && t.len() > 1 && ls.get(i + 1).map(|n| !n.starts_with(' ')).unwrap_or(true);
            if !lone {
                keep.push(l);
            }
        }
        keep.join("\n")
    };
    let (expanded, body_owners) = expand_bodies(&proj, &expand_cases(&proj, input.trim_end())?);
    // `module X` lines choose where new items go; they are blanked so that line numbers stay
    let mut markers: Vec<(usize, String)> = vec![];
    let mut body_lines: Vec<String> = vec![];
    for (i, l) in expanded.split('\n').enumerate() {
        if let Some(rest) = l.strip_prefix("module ") {
            markers.push((i, rest.trim().to_string()));
            body_lines.push(String::new());
        } else {
            body_lines.push(l.to_string());
        }
    }
    let syntax = |ds: &[crate::diag::Diag]| ds.iter().any(|d| d.code == "E-SYNTAX" || d.code == "E-FOREIGN-SYNTAX" || d.code == "E-INDENT");
    let mut wrapped = format!("module __put\n\n{}\n", body_lines.join("\n"));
    let (mut pm, mut ds) = project::parse_source("<stdin>", &wrapped);
    let mut rejected: Vec<String> = vec![];
    if pm.is_none() || syntax(&ds) {
        // one item with a syntax error does not hold back the others: every unindented line
        // starts an item, each is parsed alone, and the ones that fail are left out and reported
        let starts: Vec<usize> = body_lines.iter().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.starts_with(' ') && !l.starts_with('\t')).map(|(i, _)| i).collect();
        let mut atomic = starts.len() < 2;
        let mut drop: Vec<(usize, usize, String)> = vec![];
        for (k, &a) in starts.iter().enumerate() {
            let b = starts.get(k + 1).copied().unwrap_or(body_lines.len());
            let chunk = format!("module __put\n\n{}\n", body_lines[a..b].join("\n"));
            let (cm, cds) = project::parse_source("<stdin>", &chunk);
            if cm.is_none() || syntax(&cds) {
                let word = body_lines[a].split(|c: char| c == ' ' || c == '(').next().unwrap_or("");
                if !ITEM_WORDS.contains(&word) {
                    // not the start of an item: the text is broken across items
                    atomic = true;
                }
                let msg = cds.first().map(|d| format!("{} at its line {}: {}", d.code, d.span.line.saturating_sub(2), d.message)).unwrap_or_else(|| "does not parse".into());
                let head: String = body_lines[a].chars().take(70).collect();
                drop.push((a, b, format!("  `{}` {}", head, msg)));
            }
        }
        if !atomic && !drop.is_empty() && drop.len() < starts.len() {
            for (a, b, msg) in drop {
                for l in body_lines.iter_mut().take(b).skip(a) {
                    l.clear();
                }
                rejected.push(msg);
            }
            wrapped = format!("module __put\n\n{}\n", body_lines.join("\n"));
            let again = project::parse_source("<stdin>", &wrapped);
            pm = again.0;
            ds = again.1;
        }
    }
    let pm = match pm {
        Some(m) if !syntax(&ds) => m,
        _ => {
            let d = ds
                .first()
                .map(|d| {
                    let ln = d.span.line.saturating_sub(2) as usize;
                    let src = body_lines.get(ln.saturating_sub(1)).map(|s| s.trim().to_string()).unwrap_or_default();
                    format!("{} at line {} of your text `{}`: {}", d.code, ln, src, d.message)
                })
                .unwrap_or_else(|| "does not parse".into());
            return Err(format!("{}. Nothing was written; send the corrected text again", d));
        }
    };
    if pm.items.is_empty() && line_edits.is_empty() {
        return Err("no items on stdin: give `name:` with a new body, or whole functions, types, enums, consts or tests".into());
    }
    let new_lines: Vec<&str> = wrapped.split('\n').collect();
    let mods: Vec<(usize, &Module)> = proj.files.iter().enumerate().filter_map(|(i, f)| f.module.as_ref().map(|m| (i, m))).collect();
    let find_mod = |name: &str| -> Option<usize> {
        mods.iter().find(|(_, m)| m.path == name || m.path.rsplit('.').next() == Some(name)).map(|x| x.0)
    };
    // file index -> (replacements, appends)
    let mut plan: std::collections::BTreeMap<usize, (Vec<(u32, u32, String)>, Vec<String>)> = Default::default();
    let mut items_put = vec![];
    let mut added: Vec<String> = vec![];
    let mut last_target: Option<usize> = match &module_arg {
        Some(mp) => Some(find_mod(mp).ok_or_else(|| format!("no module `{}`", mp))?),
        None => None,
    };
    // where the existing items of this put live: a new item without a `module` line joins them
    let home: Option<usize> = pm.items.iter().find_map(|it| {
        let n = item_name(it);
        let os: Vec<usize> = mods.iter().filter(|(_, m)| m.items.iter().any(|i| item_name(i) == n)).map(|x| x.0).collect();
        if os.len() == 1 { Some(os[0]) } else { None }
    });
    for it in &pm.items {
        let (a, b) = it.lines();
        let name = item_name(it);
        let text = new_lines[(a - 1) as usize..b as usize].join("\n");
        // the `module` line that governs this item (stdin line i is wrapped line i + 3)
        let marked: Option<usize> = match markers.iter().filter(|(i, _)| i + 3 <= a as usize).last() {
            Some((_, mp)) => Some(find_mod(mp).ok_or_else(|| format!("no module `{}`", mp))?),
            None => None,
        };
        let owners: Vec<usize> = mods.iter().filter(|(_, m)| m.items.iter().any(|i| item_name(i) == name)).map(|x| x.0).collect();
        // a body sent as `name:` belongs to the function it was expanded from, wherever the
        // `module` lines point
        let owned: Option<usize> = body_owners.get(&((a as usize).saturating_sub(3))).and_then(|mp| find_mod(mp));
        // a name that exists in one module is replaced there, wherever the `module` lines point:
        // they place new names
        let unique: Option<usize> = if owners.len() == 1 { Some(owners[0]) } else { None };
        // a `module X` line directly above an item that lives in another module moves it there
        let directly = markers.iter().filter(|(i, _)| i + 3 <= a as usize).last().map(|(i, _)| !pm.items.iter().any(|o| (o.lines().0 as usize) > i + 2 && o.lines().0 < a)).unwrap_or(false);
        let moved_from: Option<usize> = match (marked, unique) {
            (Some(t), Some(u)) if t != u && directly && owned.is_none() => Some(u),
            _ => None,
        };
        if let Some(u) = moved_from {
            let of = &proj.files[u];
            if let Some(old) = of.module.as_ref().and_then(|m| m.items.iter().find(|i| item_name(i) == name)) {
                let (oa, ob) = old.lines();
                plan.entry(u).or_default().0.push((oa, ob, DELETED.to_string()));
            }
        }
        let marked = marked.filter(|t| owners.is_empty() || owners.contains(t) || moved_from.is_some());
        let unique = if moved_from.is_some() { None } else { unique };
        let target = match owned.or(unique).or(marked).or(module_arg.as_ref().and(last_target)) {
            Some(t) => t,
            None => {
                if owners.len() > 1 {
                    return Err(format!("`{}` exists in several modules: put a `module NAME` line above it", name));
                } else if let Some(t) = hints.get(&name).copied().or(last_target).or(home) {
                    t
                } else if mods.len() == 1 {
                    mods[0].0
                } else {
                    return Err(format!("`{}` is new: put a `module NAME` line above it to say where it goes", name));
                }
            }
        };
        if owned.is_none() && unique.is_none() {
            last_target = Some(target);
        }
        let f = &proj.files[target];
        let m = f.module.as_ref().unwrap();
        items_put.push(format!("{}.{}", m.path, name));
        let old_lines: Vec<String> = f.text.trim_end().split('\n').map(|s| s.to_string()).collect();
        let entry = plan.entry(target).or_default();
        match m.items.iter().find(|i| item_name(i) == name) {
            Some(old) => {
                let (oa, ob) = old.lines();
                let mut text = match (old, it) {
                    (Item::Fn(of), Item::Fn(nf)) => carry_headers(&old_lines, of, nf, &text),
                    _ => text,
                };
                // a replacement keeps the old visibility (Python has no `pub`)
                if old.public() && !it.public() {
                    text = format!("pub {}", text);
                }
                let path = format!("{}.{}", m.path, name);
                if let Some((_, Some(t))) = edited_items.iter().find(|(p, t)| *p == path && t.as_ref().map(|t| !text.split('\n').any(|l| l.trim() == t)).unwrap_or(false)) {
                    return Err(format!("`{}` is sent whole and also changed by an `@` line (`{}`): send one or the other", name, t));
                }
                entry.0.push((oa, ob, text));
            }
            None => {
                added.push(format!("{}.{}", m.path.rsplit('.').next().unwrap_or(&m.path), name));
                entry.1.push(text)
            }
        }
    }
    for fi in &edited_files {
        plan.entry(*fi).or_default();
    }
    for (path, _) in &edited_items {
        if !items_put.contains(path) {
            items_put.push(path.clone());
        }
    }
    let mut outputs: Vec<(String, String)> = vec![];
    for (fi, (mut replaces, appends)) in plan {
        let f = &proj.files[fi];
        let mut lines: Vec<String> = f.text.trim_end().split('\n').map(|s| s.to_string()).collect();
        replaces.sort_by(|x, y| y.0.cmp(&x.0).then(y.1.cmp(&x.1)));
        for (a, b, body) in replaces {
            let new: Vec<String> = if body == DELETED { vec![] } else { body.split('\n').map(|s| s.to_string()).collect() };
            lines.splice((a - 1) as usize..b as usize, new);
        }
        for body in appends {
            lines.push(String::new());
            lines.extend(body.split('\n').map(|s| s.to_string()));
        }
        let out = lines.join("\n") + "\n";
        let (m, ds) = project::parse_source(&f.rel, &out);
        if m.is_none() || ds.iter().any(|d| d.code == "E-SYNTAX" || d.code == "E-FOREIGN-SYNTAX" || d.code == "E-INDENT") {
            let d = ds.first().map(|d| format!("{} line {}: {}", d.code, d.span.line, d.message)).unwrap_or_default();
            return Err(format!("{} would not parse after the change ({}); nothing was written", f.rel, d));
        }
        outputs.push((f.rel.clone(), out));
    }
    for (rel, out) in &outputs {
        std::fs::write(root.join(rel), out).map_err(|e| e.to_string())?;
    }
    note_shown(root, &shown_now);
    Ok(PutResult { added, files: outputs.into_iter().map(|x| x.0).collect(), items: items_put, rejected })
}

/// The source of an item by its full path (`shop.report.status_counts`), with file and first line.
pub fn item_source(proj: &project::Project, path: &str) -> Option<(String, u32, String)> {
    let (module, name) = split_path(path)?;
    let f = proj.files.iter().find(|f| f.module.as_ref().map(|m| m.path == module).unwrap_or(false))?;
    let m = f.module.as_ref()?;
    let it = m.items.iter().find(|i| item_name(i) == name)?;
    let (a, b) = it.lines();
    let lines: Vec<&str> = f.text.split('\n').collect();
    Some((f.rel.clone(), a, lines[(a - 1) as usize..(b as usize).min(lines.len())].join("\n")))
}

/// `name:` alone on an unindented line stands for the header of the existing function `name`:
/// the lines under it are its new body. `module.name:` picks the function of that module. A block
/// with only `example` / `why` / `requires` / `ensures` lines keeps the body the function has.
/// Returns the text and, per line index of an expanded header, the module that owns the function.
fn expand_bodies(proj: &project::Project, text: &str) -> (String, std::collections::HashMap<usize, String>) {
    let mut out: Vec<String> = vec![];
    let mut owners = std::collections::HashMap::new();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let t = line.trim_end();
        let name = t.strip_suffix(':').unwrap_or("");
        let is_name = !name.is_empty() && !line.starts_with(' ') && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') && !name.chars().next().unwrap().is_ascii_digit();
        if !is_name {
            out.push(line.to_string());
            continue;
        }
        let bare = name.rsplit('.').next().unwrap_or(name);
        let qual = name.rsplit_once('.').map(|(m, _)| m.rsplit('.').next().unwrap_or(m).to_string());
        let found = proj.files.iter().filter_map(|f| f.module.as_ref().map(|m| (f, m))).filter(|(_, m)| qual.as_ref().map(|q| m.path.rsplit('.').next() == Some(q.as_str())).unwrap_or(true)).find_map(|(f, m)| {
            m.items.iter().find_map(|it| match it {
                Item::Fn(fd) if fd.name == bare => Some((f, m, fd)),
                _ => None,
            })
        });
        let (f, m, fd) = match found {
            Some(x) => x,
            None => {
                out.push(line.to_string());
                continue;
            }
        };
        owners.insert(out.len(), m.path.clone());
        out.push(format!("{}:", crate::printer::fn_header(fd)));
        // the block under it
        let mut has_statement = false;
        let mut j = i;
        while j < lines.len() && (lines[j].starts_with(' ') || lines[j].trim().is_empty()) {
            let w = lines[j].trim_start().split_whitespace().next().unwrap_or("");
            if !w.is_empty() && !matches!(w, "example" | "why" | "requires" | "ensures") {
                has_statement = true;
            }
            j += 1;
        }
        let mut block: Vec<&str> = lines[i..j].to_vec();
        while block.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
            block.pop();
        }
        out.extend(block.iter().map(|l| l.to_string()));
        if !has_statement {
            let src: Vec<&str> = f.text.split('\n').collect();
            for ln in fd.begin_line + 1..=fd.end_line {
                if let Some(l) = src.get((ln - 1) as usize) {
                    out.push(l.to_string());
                }
            }
        }
        i = j;
    }
    (out.join("\n"), owners)
}

/// A replaced function keeps the old `why`, `requires`, `ensures` and `example` lines for every
/// kind the new text leaves out: send the code, the contracts stay. Examples add up, unless the
/// parameters or the return type changed (the old calls would no longer fit).
/// What an example calls, written so that the stored form and a hand-written form of the same
/// call compare equal: no argument names, no module qualifiers.
fn call_key(e: &Expr) -> String {
    let l = match &e.kind {
        ExprKind::Binary(BinOp::Eq, l, _) => l,
        _ => e,
    };
    let text = crate::printer::Printer::default().expr(l);
    let mut out = String::new();
    let mut word = String::new();
    let cs: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    while i < cs.len() {
        let c = cs[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < cs.len() {
                out.push(cs[i + 1]);
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
        } else if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            if c == '.' && !word.is_empty() && !word.chars().next().unwrap().is_ascii_digit() && cs.get(i + 1).map(|n| n.is_alphabetic() || *n == '_').unwrap_or(false) {
                // a qualifier: keep only what follows
                word.clear();
            } else if c == ':' && cs.get(i + 1) == Some(&' ') {
                // an argument or field name
                word.clear();
                i += 1;
            } else {
                out.push_str(&word);
                word.clear();
                if c == '"' {
                    in_str = true;
                }
                if c != ' ' {
                    out.push(c);
                }
            }
        }
        i += 1;
    }
    out.push_str(&word);
    out
}

fn carry_headers(old_file: &[String], of: &FnDecl, nf: &FnDecl, body: &str) -> String {
    let same_shape = crate::printer::fn_header(of).trim_start_matches("pub ") == crate::printer::fn_header(nf).trim_start_matches("pub ");
    let mut carry = vec![];
    let new_calls: Vec<String> = nf.examples.iter().map(|e| call_key(&e.value)).collect();
    for ln in of.span.line + 1..=of.begin_line {
        let l = match old_file.get((ln - 1) as usize) {
            Some(l) => l,
            None => continue,
        };
        let w = l.trim_start().split_whitespace().next().unwrap_or("");
        let missing = match w {
            "why" => nf.why.is_none(),
            "requires" => nf.requires.is_empty() && same_shape,
            "ensures" => nf.ensures.is_empty() && same_shape,
            "example" => {
                // an example sent for the same call replaces the old one
                let replaced = of.examples.iter().find(|e| e.span.line == ln).map(|e| new_calls.contains(&call_key(&e.value))).unwrap_or(false);
                same_shape && !replaced && !body.split('\n').any(|b| b.trim() == l.trim())
            }
            _ => false,
        };
        if missing {
            carry.push(l.clone());
        }
    }
    if carry.is_empty() {
        return body.to_string();
    }
    let mut ls: Vec<String> = body.split('\n').map(|x| x.to_string()).collect();
    let at = ((nf.begin_line - nf.span.line) as usize + 1).min(ls.len());
    // keep the docstring-derived `why` (if any) first: insert after the new header lines
    for (k, c) in carry.into_iter().enumerate() {
        ls.insert(at + k, c);
    }
    ls.join("\n")
}

/// `fn_name.case PATTERN: statement` (or with an indented block under it) sets one arm of the
/// matches of `fn_name` that switch on that variant's enum: added when missing, replaced when there. The directive becomes the
/// whole function, so the rest of `put` treats it as a replacement.
fn expand_cases(proj: &project::Project, text: &str) -> Result<String, String> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut kept: Vec<String> = vec![];
    // function name -> (pattern, body lines)
    let mut wanted: Vec<(String, Vec<(String, Vec<String>)>)> = vec![];
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let at = if l.starts_with(' ') { None } else { l.find(".case ") };
        let head_ok = at.map(|k| !l[..k].is_empty() && l[..k].chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')).unwrap_or(false);
        if !head_ok {
            kept.push(l.to_string());
            i += 1;
            continue;
        }
        let k = at.unwrap();
        let name = l[..k].rsplit('.').next().unwrap_or("").to_string();
        let rest = &l[k + 6..];
        // the pattern ends at the first colon outside parentheses
        let mut depth = 0;
        let mut cut = None;
        for (j, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                ':' if depth == 0 => {
                    cut = Some(j);
                    break;
                }
                _ => {}
            }
        }
        let cut = cut.ok_or_else(|| format!("`{}`: write `{}.case PATTERN: statement`", l.trim(), name))?;
        let pattern = rest[..cut].trim().to_string();
        let mut body: Vec<String> = vec![];
        let inline = rest[cut + 1..].trim();
        i += 1;
        if !inline.is_empty() {
            body.push(inline.to_string());
        } else {
            let mut block: Vec<&str> = vec![];
            while i < lines.len() && (lines[i].starts_with(' ') || lines[i].trim().is_empty()) {
                block.push(lines[i]);
                i += 1;
            }
            while block.last().map(|b| b.trim().is_empty()).unwrap_or(false) {
                block.pop();
            }
            let base = block.iter().filter(|b| !b.trim().is_empty()).map(|b| b.len() - b.trim_start().len()).min().unwrap_or(0);
            body = block.iter().map(|b| if b.len() >= base { b[base..].to_string() } else { String::new() }).collect();
        }
        if body.is_empty() {
            return Err(format!("`{}.case {}` has no statement", name, pattern));
        }
        match wanted.iter_mut().find(|w| w.0 == name) {
            Some(w) => w.1.push((pattern, body)),
            None => wanted.push((name, vec![(pattern, body)])),
        }
    }
    if wanted.is_empty() {
        return Ok(text.to_string());
    }
    // variant name -> the variant sets of the enums that have it
    let enums: Vec<Vec<String>> = proj
        .files
        .iter()
        .filter_map(|f| f.module.as_ref())
        .flat_map(|m| m.items.iter())
        .filter_map(|it| if let Item::Enum(e) = it { Some(e.variants.iter().map(|v| v.name.clone()).collect()) } else { None })
        .collect();
    fn matches_in<'s>(stmts: &'s [Stmt], out: &mut Vec<&'s Stmt>) {
        for s in stmts {
            match &s.kind {
                StmtKind::Match { arms, else_body, .. } => {
                    out.push(s);
                    for a in arms {
                        matches_in(&a.body, out);
                    }
                    if let Some((b, _)) = else_body {
                        matches_in(b, out);
                    }
                }
                StmtKind::If { arms, else_body } => {
                    for (_, b, _) in arms {
                        matches_in(b, out);
                    }
                    if let Some((b, _)) = else_body {
                        matches_in(b, out);
                    }
                }
                StmtKind::For { body, .. } | StmtKind::While { body, .. } => matches_in(body, out),
                _ => {}
            }
        }
    }
    fn last_line(stmts: &[Stmt]) -> u32 {
        stmts.last().map(|s| s.end_line.max(s.span.line)).unwrap_or(0)
    }
    for (name, cases) in wanted {
        let (file, fd) = proj
            .files
            .iter()
            .filter_map(|f| f.module.as_ref().map(|m| (f, m)))
            .find_map(|(f, m)| m.items.iter().find_map(|it| if let Item::Fn(fd) = it { if fd.name == name { Some((f, fd)) } else { None } } else { None }))
            .ok_or_else(|| format!("no function `{}` for `{}.case`", name, name))?;
        let src: Vec<&str> = file.text.split('\n').collect();
        let mut found: Vec<&Stmt> = vec![];
        matches_in(&fd.body, &mut found);
        // (first line replaced, last line replaced, text); an insertion replaces no line
        let mut edits: Vec<(u32, u32, Vec<String>)> = vec![];
        for (pattern, body) in &cases {
            let variant = pattern.split('(').next().unwrap_or("").trim().rsplit('.').next().unwrap_or("").to_string();
            // a variant no enum has yet is being added by this same put: any enum may be its home
            let mut sets: Vec<&Vec<String>> = enums.iter().filter(|vs| vs.contains(&variant)).collect();
            if sets.is_empty() {
                sets = enums.iter().collect();
            }
            let mut hit = false;
            for s in &found {
                if let StmtKind::Match { arms, .. } = &s.kind {
                    let lasts: Vec<String> = arms
                        .iter()
                        .filter_map(|a| if let Pattern::Variant { path, .. } = &a.pattern { Some(path.rsplit('.').next().unwrap_or("").to_string()) } else { None })
                        .collect();
                    if lasts.len() != arms.len() || lasts.is_empty() {
                        continue;
                    }
                    if !sets.iter().any(|vs| lasts.iter().all(|l| vs.contains(l))) {
                        continue;
                    }
                    let first = &arms[0];
                    let case_line = src.get((first.span.line - 1) as usize).copied().unwrap_or("");
                    let indent = &case_line[..case_line.len() - case_line.trim_start().len()];
                    let mut text = vec![format!("{}case {}:", indent, pattern)];
                    text.extend(body.iter().map(|b| if b.trim().is_empty() { String::new() } else { format!("{}    {}", indent, b) }));
                    match lasts.iter().position(|l| *l == variant) {
                        // the match has this case already: it is replaced
                        Some(k) => {
                            let arm = &arms[k];
                            edits.push((arm.span.line, last_line(&arm.body).max(arm.span.line), text));
                        }
                        None => {
                            let after = arms.iter().map(|a| last_line(&a.body).max(a.span.line)).max().unwrap_or(s.span.line);
                            edits.push((after + 1, after, text));
                        }
                    }
                    hit = true;
                }
            }
            if !hit {
                return Err(format!("`{}` has no match on the enum of `{}`; send the function's whole body as `{}:` instead", name, pattern, name));
            }
        }
        let (a, b) = (fd.span.line, fd.end_line);
        let mut out: Vec<String> = src[(a - 1) as usize..(b as usize).min(src.len())].iter().map(|s| s.to_string()).collect();
        // bottom-up, and for one place in the order given
        let mut order: Vec<usize> = (0..edits.len()).collect();
        order.sort_by(|x, y| edits[*y].0.cmp(&edits[*x].0).then(y.cmp(x)));
        for i in order {
            let (from, to, text) = edits[i].clone();
            let lo = ((from - a) as usize).min(out.len());
            let hi = ((to + 1 - a) as usize).min(out.len()).max(lo);
            out.splice(lo..hi, text);
        }
        kept.push(out.join("\n"));
    }
    Ok(kept.join("\n"))
}

// ------------------------------------------------------------------- line edits

/// One `@module:LINE` directive of a put.
pub struct LineEdit {
    pub module: String,
    pub line: u32,
    pub insert: bool,
    /// number of `+` after the line number: each one past the first is one more level of indentation
    pub plus: u32,
    /// first line, to be given the indentation of the addressed line (None: nothing on the directive line)
    pub first: Option<String>,
    /// lines that followed, indented: taken as written
    pub rest: Vec<String>,
}

/// `@report.order_summary:17` (module.function) addresses line 17 of module report: an address
/// that names no module is cut back, segment by segment, to one that does.
fn fix_modules(proj: &project::Project, edits: &mut [LineEdit]) {
    let known = |name: &str| proj.files.iter().filter_map(|f| f.module.as_ref()).any(|m| m.path == name || m.path.rsplit('.').next() == Some(name));
    for e in edits.iter_mut() {
        let mut name = e.module.clone();
        while !known(&name) {
            match name.rsplit_once('.') {
                Some((head, _)) => name = head.to_string(),
                None => break,
            }
        }
        if known(&name) {
            e.module = name;
        }
    }
}

/// One line added by `@module:LINE+ text`.
struct AddLine {
    /// spaces written before the text
    lead: usize,
    /// extra `+` signs: levels of indentation
    plus: u32,
    text: String,
    rest: Vec<String>,
}

/// The lines added after one line of a file, in the order they were written.
struct AddGroup {
    line: u32,
    /// indentation of the line they follow
    indent: usize,
    rows: Vec<AddLine>,
}

impl AddGroup {
    /// How the spaces before the added texts are meant: when some line has none, they count
    /// from the indentation of the addressed line; when every line has some, they are the
    /// indentation itself.
    fn relative(&self) -> bool {
        self.rows.iter().any(|r| r.lead == 0)
    }
    fn render(&self, relative: bool, shift: i32) -> String {
        let mut out: Vec<String> = vec![];
        for r in &self.rows {
            let own = r.lead as i32 + 4 * r.plus as i32;
            let n = if relative { self.indent as i32 + own } else { own } + shift;
            out.push(format!("{}{}", " ".repeat(n.max(0) as usize), r.text));
            out.extend(r.rest.iter().cloned());
        }
        out.join("
")
    }
}

/// Split the `@module:LINE text` directives off a put. `@m:17 text` replaces line 17 (keeping its
/// indentation), `@m:17` alone deletes it, `@m:17+ text` adds a line after it. Indented lines
/// under a directive belong to it and are taken as written.
fn take_line_edits(input: &str) -> Result<(String, Vec<LineEdit>), String> {
    let mut kept: Vec<&str> = vec![];
    let mut edits: Vec<LineEdit> = vec![];
    let lines: Vec<&str> = input.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        // a directive written inside a `name:` block (indented) is a directive all the same
        let l = raw.trim_start();
        let indented = l.len() != raw.len();
        let looks = l.starts_with('@') && l[1..].split(' ').next().map(|a| a.rsplit_once(':').map(|(m, n)| !m.is_empty() && n.trim_end_matches('+').parse::<u32>().is_ok()).unwrap_or(false)).unwrap_or(false);
        if !l.starts_with('@') || (indented && !looks) {
            kept.push(raw);
            i += 1;
            continue;
        }
        let (addr, text) = match l[1..].find(' ') {
            Some(k) => (&l[1..1 + k], &l[2 + k..]),
            None => (&l[1..], ""),
        };
        let bad = || format!("`{}`: write `@module:LINE new text` (the address as it was shown)", l.trim());
        let (module, num) = addr.rsplit_once(':').ok_or_else(bad)?;

        let insert = num.ends_with('+');
        let line: u32 = num.trim_end_matches('+').parse().map_err(|_| bad())?;
        // `@m:17 | text` copies the form in which the line was shown
        let text = text.strip_prefix("| ").unwrap_or(text);
        i += 1;
        let mut rest = vec![];
        while !indented && i < lines.len() && lines[i].starts_with(' ') && !lines[i].trim_start().starts_with('@') {
            rest.push(lines[i].to_string());
            i += 1;
        }
        let plus = num.chars().rev().take_while(|c| *c == '+').count() as u32;
        edits.push(LineEdit { module: module.to_string(), line, insert, plus, first: if text.trim().is_empty() { None } else { Some(text.to_string()) }, rest });
    }
    Ok((kept.join("\n"), edits))
}

fn seen_path(root: &Path) -> std::path::PathBuf {
    root.join(".agentlang").join("seen.json")
}

/// Remember the lines that were shown with a number: (module short name, line, text). A later
/// `@module:LINE` is checked against this, so an address from an older listing still finds its
/// line after the file has shifted, or fails instead of changing another line.
pub fn note_shown(root: &Path, rows: &[(String, u32, String)]) {
    if rows.is_empty() {
        return;
    }
    let mut j: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(seen_path(root)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    for (m, l, t) in rows {
        j.insert(format!("{}:{}", m, l), json!(t.trim()));
    }
    let _ = std::fs::create_dir_all(root.join(".agentlang"));
    let _ = std::fs::write(seen_path(root), serde_json::Value::Object(j).to_string());
}

fn relocate(root: &Path, module: &str, line: u32, lines: &[String]) -> Result<u32, String> {
    let j: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(seen_path(root)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let shown = match j.get(&format!("{}:{}", module, line)).and_then(|v| v.as_str()) {
        Some(t) => t.to_string(),
        None => return Ok(line),
    };
    if lines.get((line as usize).wrapping_sub(1)).map(|c| c.trim() == shown).unwrap_or(false) {
        return Ok(line);
    }
    let hits: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| l.trim() == shown).map(|(i, _)| i + 1).collect();
    if hits.len() == 1 {
        Ok(hits[0] as u32)
    } else {
        Err(format!("line {} of {} is no longer the line that was shown (`{}`): the file changed since. `agentlang show NAME` gives the current lines; nothing was written", line, module, shown))
    }
}

/// `name(params) -> T:` (no `fn`) for a function that exists is its new signature. With a body
/// under it, it is the whole function; with only `@module:LINE` lines (or nothing) under it, the
/// header line alone is replaced and the body stays.
fn expand_signatures(proj: &project::Project, text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out: Vec<String> = vec![];
    let head_word = |n: &str| ["example ", "why ", "requires ", "ensures "].iter().any(|w| n.trim_start().starts_with(w));
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        i += 1;
        let t = l.trim_end();
        let open = t.find('(');
        let is_sig = !l.starts_with(' ') && !l.starts_with('@') && t.ends_with(':') && open.map(|k| k > 0 && t[..k].chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')).unwrap_or(false);
        if !is_sig {
            out.push(l.to_string());
            continue;
        }
        let k = open.unwrap();
        let name = &t[..k];
        let bare = name.rsplit('.').next().unwrap_or(name);
        let qual = name.rsplit_once('.').map(|(m, _)| m.rsplit('.').next().unwrap_or(m).to_string());
        let found = proj.files.iter().filter_map(|f| f.module.as_ref().map(|m| (f, m))).filter(|(_, m)| qual.as_ref().map(|q| m.path.rsplit('.').next() == Some(q.as_str())).unwrap_or(true)).find_map(|(f, m)| {
            m.items.iter().find_map(|it| match it {
                Item::Fn(fd) if fd.name == bare => Some((f, m, fd)),
                _ => None,
            })
        });
        let (f, m, fd) = match found {
            Some(x) => x,
            None => {
                out.push(l.to_string());
                continue;
            }
        };
        let end = i + lines[i..].iter().take_while(|n| n.starts_with(' ') || n.trim().is_empty()).count();
        let block = &lines[i..end];
        let has_body = block.iter().any(|n| !n.trim().is_empty() && !n.trim_start().starts_with('@') && !head_word(n));
        let heads: Vec<&str> = block.iter().filter(|n| !n.trim_start().starts_with('@') && head_word(n)).cloned().collect();
        let mshort = m.path.rsplit('.').next().unwrap_or(&m.path).to_string();
        let header = format!("{}fn {}{}", if fd.public { "pub " } else { "" }, bare, &t[k..]);
        if has_body {
            out.push(header);
            continue;
        }
        if heads.is_empty() {
            out.push(format!("@{}:{} {}", mshort, fd.span.line, header));
            continue;
        }
        // new header lines and `@` lines, no statements: the function is put together here from
        // the new signature, those header lines and the old body with the `@` lines applied
        let edits = match take_line_edits(&block.join("\n")) {
            Ok((_, mut e)) => {
                fix_modules(proj, &mut e);
                e
            }
            Err(_) => {
                out.push(header);
                continue;
            }
        };
        let src: Vec<&str> = f.text.split('\n').collect();
        let mut head_lines: Vec<String> = heads.iter().map(|h| format!("    {}", h.trim())).collect();
        // (original line number or 0 for an added line, text; None = deleted)
        let mut body: Vec<(u32, Option<String>)> = (fd.begin_line + 1..=fd.end_line).filter_map(|n| src.get((n - 1) as usize).map(|x| (n, Some(x.to_string())))).collect();
        let mut outside: Vec<String> = vec![];
        for e in edits {
            let mine = e.module == mshort || e.module == m.path;
            let at = body.iter().position(|(n, _)| *n == e.line);
            match at {
                Some(idx) if mine => {
                    let old = src.get((e.line - 1) as usize).copied().unwrap_or("");
                    let indent = &old[..indent_of(old)];
                    if e.insert {
                        if let Some(t) = &e.first {
                            let text = if t.starts_with(' ') { t.trim_end().to_string() } else { format!("{}{}", indent, t.trim()) };
                            let mut pos = idx + 1;
                            while pos < body.len() && body[pos].0 == 0 {
                                pos += 1;
                            }
                            body.insert(pos, (0, Some(text)));
                        }
                    } else {
                        body[idx].1 = e.first.as_ref().map(|t| format!("{}{}", indent, t.trim()));
                    }
                }
                _ if mine && e.line > fd.span.line && e.line <= fd.begin_line => {
                    // an old header line: its new text joins the new header lines
                    if let Some(t) = &e.first {
                        head_lines.push(format!("    {}", t.trim()));
                    }
                }
                _ if mine && e.line == fd.span.line => {}
                _ => outside.push(format!("@{}:{}{}{}", e.module, e.line, "+".repeat(e.plus as usize), e.first.as_ref().map(|t| format!(" {}", t)).unwrap_or_default())),
            }
        }
        out.push(header);
        out.extend(head_lines);
        out.extend(body.into_iter().filter_map(|(_, t)| t));
        out.extend(outside);
        i = end;
    }
    out.join("\n")
}

fn indent_of(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

/// `example` / `why` / `requires` / `ensures` lines written after the first statement of a
/// function are moved up to its head, where the grammar wants them.
fn hoist_headers(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        out.push(l.to_string());
        i += 1;
        if l.starts_with(' ') || !l.trim_end().ends_with(':') {
            continue;
        }
        let mut j = i;
        while j < lines.len() && (lines[j].starts_with(' ') || lines[j].trim().is_empty()) {
            j += 1;
        }
        let block = &lines[i..j];
        let base = match block.iter().find(|b| !b.trim().is_empty()) {
            Some(b) => indent_of(b),
            None => continue,
        };
        let is_head = |b: &str| {
            let t = b.trim_start();
            indent_of(b) == base && ["example ", "why ", "requires ", "ensures "].iter().any(|w| t.starts_with(w) && !t[w.len()..].trim_start().starts_with('='))
        };
        let mut head: Vec<&str> = vec![];
        let mut body: Vec<&str> = vec![];
        let mut late = false;
        let mut k = 0;
        while k < block.len() {
            let b = block[k];
            k += 1;
            if is_head(b) {
                late = late || body.iter().any(|x| !x.trim().is_empty());
                head.push(b);
                while k < block.len() && !block[k].trim().is_empty() && indent_of(block[k]) > base {
                    head.push(block[k]);
                    k += 1;
                }
            } else {
                body.push(b);
            }
        }
        if late {
            out.extend(head.iter().map(|x| x.to_string()));
            out.extend(body.iter().map(|x| x.to_string()));
            i = j;
        }
    }
    out.join("\n")
}

/// Where a new item goes when no `module` line says: the module of the nearest thing in the put
/// that already has a home (an `@module:LINE`, a `name:` block, a `.case`, a known item), the
/// next one below it or else the last one above. Keyed by the new item's name.
fn place_hints(proj: &project::Project, text: &str) -> std::collections::HashMap<String, usize> {
    let mods: Vec<(usize, &Module)> = proj.files.iter().enumerate().filter_map(|(i, f)| f.module.as_ref().map(|m| (i, m))).collect();
    let find_mod = |name: &str| mods.iter().find(|(_, m)| m.path == name || m.path.rsplit('.').next() == Some(name)).map(|x| x.0);
    let owners = |name: &str| -> Vec<usize> { mods.iter().filter(|(_, m)| m.items.iter().any(|i| item_name(i) == name)).map(|x| x.0).collect() };
    let mut anchors: Vec<(usize, usize)> = vec![];
    let mut news: Vec<(usize, String)> = vec![];
    for (i, raw) in text.split('\n').enumerate() {
        let l = raw.trim_start();
        if let Some(rest) = l.strip_prefix('@') {
            if let Some(t) = rest.split(' ').next().and_then(|a| a.rsplit_once(':')).and_then(|(m, _)| find_mod(m)) {
                anchors.push((i, t));
            }
            continue;
        }
        if raw.starts_with(' ') || l.is_empty() {
            continue;
        }
        if let Some(m) = l.strip_prefix("module ") {
            if let Some(t) = find_mod(m.trim()) {
                anchors.push((i, t));
            }
            continue;
        }
        let body = l.strip_prefix("pub ").unwrap_or(l);
        let ident = |s: &str| -> String { s.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect() };
        if let Some(rest) = ["fn ", "type ", "enum ", "const "].iter().find_map(|w| body.strip_prefix(w)) {
            let name = ident(rest);
            let os = owners(&name);
            match os.len() {
                0 => news.push((i, name)),
                1 => anchors.push((i, os[0])),
                _ => {}
            }
            continue;
        }
        // `name:`, `module.name:`, `name(params) -> T:`, `module.name.case ...`
        let path: String = body.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.').collect();
        let path = path.strip_suffix(".case").unwrap_or(&path);
        let (qual, bare) = match path.rsplit_once('.') {
            Some((q, b)) => (Some(q.rsplit('.').next().unwrap_or(q)), b),
            None => (None, path),
        };
        match qual.and_then(|q| find_mod(q)) {
            Some(t) => anchors.push((i, t)),
            None => {
                let os = owners(bare);
                if os.len() == 1 {
                    anchors.push((i, os[0]));
                }
            }
        }
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let is_id = |c: char| c.is_alphanumeric() || c == '_';
    // every `word(` of a line, with the word before a dot in front of it (if any)
    let calls = |l: &str| -> Vec<(Option<String>, String)> {
        let cs: Vec<char> = l.chars().collect();
        let mut out = vec![];
        for (k, c) in cs.iter().enumerate() {
            if *c != '(' || k == 0 || !is_id(cs[k - 1]) {
                continue;
            }
            let mut a = k;
            while a > 0 && is_id(cs[a - 1]) {
                a -= 1;
            }
            let word: String = cs[a..k].iter().collect();
            let qual = if a > 1 && cs[a - 1] == '.' {
                let mut q = a - 1;
                while q > 0 && is_id(cs[q - 1]) {
                    q -= 1;
                }
                Some(cs[q..a - 1].iter().collect::<String>())
            } else {
                None
            };
            out.push((qual, word));
        }
        out
    };
    let fn_owner = |name: &str| -> Option<usize> {
        let os: Vec<usize> = mods.iter().filter(|(_, m)| m.items.iter().any(|i| matches!(i, Item::Fn(_)) && item_name(i) == name)).map(|x| x.0).collect();
        if os.len() == 1 { Some(os[0]) } else { None }
    };
    let strong: Vec<(usize, String, Option<usize>)> = news
        .into_iter()
        .map(|(i, name)| {
            let t = (|| -> Option<usize> {
            // 1. the put itself calls it as `module.name(`
            for l in &lines {
                for (q, w) in calls(l) {
                    if w == name {
                        if let Some(t) = q.as_deref().and_then(|q| find_mod(q)) {
                            return Some(t);
                        }
                    }
                }
            }
            // 2. its own body calls functions of one module by their bare names
            let mut votes: std::collections::BTreeMap<usize, usize> = Default::default();
            for l in lines[i + 1..].iter().take_while(|l| l.starts_with(' ') || l.trim().is_empty()) {
                if l.trim_start().starts_with("example ") {
                    continue;
                }
                for (q, w) in calls(l) {
                    if q.is_none() {
                        if let Some(t) = fn_owner(&w) {
                            *votes.entry(t).or_default() += 1;
                        }
                    }
                }
            }
            votes.iter().max_by_key(|(_, n)| **n).map(|(t, _)| *t)
            })();
            (i, name, t)
        })
        .collect();
    // 3. next to its neighbour in the put: an item that has a home, or a new one placed above
    let mut all = anchors.clone();
    all.extend(strong.iter().filter_map(|(i, _, t)| t.map(|t| (*i, t))));
    all.sort();
    strong
        .into_iter()
        .filter_map(|(i, name, t)| {
            let t = t.or_else(|| all.iter().find(|(a, _)| *a > i).or_else(|| all.iter().rev().find(|(a, _)| *a < i)).map(|x| x.1))?;
            Some((name, t))
        })
        .collect()
}
