//! `agentlang brief`: everything an agent needs to start, in one reply. The language rules that differ
//! from what a model already knows, the std functions, the project's code, and how to submit. It
//! also records the current behaviour of every finished function, so later checks can show what
//! an edit changed.

use crate::ast::*;
use crate::project;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const RULES: &str = r#"Agentlang is typed Python with these differences:
- Errors are values. A function that can fail is `-> Result[T, Text]`: `return err("why")` or `return ok(value)`. `x = f(a)?` hands an error up to the caller. `int(text)` and `float(text)` return Results. There are no exceptions; never use `fail(...)` for an expected error.
- No None. `Option[T]` is `some(x)` or `none`. `xs[i]`, `m[k]`, `xs.first()`, `xs.last()`, `xs.max()`, `text.find(p)` return Options; `m.get(k, default)` returns the value.
- Read an Option or Result with `match v:` / `case some(x):` / `case none:` (or `case ok(x):` / `case err(e):`), with `.unwrap_or(default)`, or with `?`. Tests: `.is_some()`, `.is_none()`, `.is_ok()`, `.is_err()`.
- No implicit conversions: `n.to_float()`, `x.round()` / `x.floor()` / `x.truncate()` (Float to Int), `str(n)`. `/` is Float division; Int uses `//` and `%`.
- Records and enums: `type Point:` with fields, `enum Shape:` with variants `Circle(radius: Float)`. Fields are read-only: build a new value `Point(x: p.x + 1, y: p.y)`. `match` must cover every variant (`case _:` for the rest); no guards, put an `if` inside the case. No tuples: declare a record.
- Locals: `x = value`, reassigned freely. An empty collection needs its type: `out: List[Int] = []`, `m: Map[Text, Int] = {}`, `seen: Set[Text] = set.new()`. A map literal is written with brackets: `["a": 1, "b": 2]`. Mutation: `out.append(x)`, `out.pop()`, `xs[i] = v`, `m[k] = v`, `seen.add(x)`. `xs.sort()` and `xs.reverse()` return new lists: `xs = xs.sort()`.
- Closures are one expression: `xs.map(fn(x): x * 2)`, `xs.filter(fn(x): x > 0)`, `xs.sort_by(fn(r): r.count)`. Sorting is stable and ascending: for two keys sort by the second key first, then by the first; for descending negate the key (`0 - r.count`) or `.reverse()`.
- Loops: `for x in xs:`, `for i in range(n):`, `for i, x in enumerate(xs):`, `for k, v in m.items():` (key order), `for c in text:`, `while cond:`, `break`, `continue`. Text: `"a" + str(n)`, `f"{name}: {n}"`.
Std methods:
- Text: len split(sep) split() lines() join trim lower upper contains starts_with ends_with replace(from, to) find slice(from, to) chars() is_digit is_alpha repeat(n) pad_left(width, fill) pad_right. `sep.join(parts)`.
- List: len is_empty first last append pop contains index_of slice(from, to) reverse sort sort_by(key) map filter fold(init, f) any all count sum min max enumerate unique flatten.
- Map (key order): get(k) get(k, default) contains_key insert remove keys values items len. Set: set.new() add remove contains len union intersection difference to_list.
- Int, Float: abs min max pow clamp to_float to_text floor ceil round truncate sqrt round_to(digits).
"#;

pub const HOW: &str = r#"How to change code: one command writes and checks. Its text is any mix of these, for any module:
agentlang put <<'END'
...
END
- `@orders:17 new text` replaces line 17 as it was shown (`17| ...`), keeping its indentation; `@orders:17+ text` adds a line after it (repeat for more lines; leading spaces nest it deeper); `@orders:17` deletes it. Change existing code this way; send a whole body only when most of it changes.
- `totals:` and indented lines under it: a new body for that function. Its header, `why` and examples are kept.
- `fn helper(x: Int) -> Int:` and its body: a new function (or `type` / `enum` / `const`); an existing name is replaced.
"#;

pub const REPLY: &str = r#"The reply is the verdict. `red` lists errors, each with its fix. `green` comes with `probes`: what the code returns for inputs nobody tested. Compare each row with the task: a wrong row is a bug; when all agree the task is done, stop there and do not re-check.
Do not work out expected values yourself: write `example f(x) == ?` (one or two per new function) and compare the result the reply fills in with the task.
If the shell refuses a heredoc, write the text to a file and run `agentlang put FILE`. `agentlang ask std std.text` lists a std module.
"#;

pub const MULTI: &str = r#"- `status_label.case refunded: return "Refunded"` adds a case to that function's match, or replaces it.
"#;

pub const CHANGE: &str = r#"- `shipping_cents(weight: Int, region: Text) -> Int:` (no `fn`) is a new signature for that function, with the changed lines or the whole body under it.
"#;

pub const CHANGE_NOTE: &str = r#"Old examples of functions you change are rewritten to the new results and listed (was ...): check each against the task. An example you send is never rewritten. `agentlang accept` rewrites failed examples of functions you did not send.
"#;

fn sig(it: &Item) -> String {
    match it {
        Item::Fn(f) => crate::printer::fn_header(f),
        Item::Type(t) => format!("type {}({})", t.name, t.fields.iter().map(|f| format!("{}: {}", f.name, crate::printer::type_str(&f.ty))).collect::<Vec<_>>().join(", ")),
        Item::Enum(e) => format!("enum {}: {}", e.name, e.variants.iter().map(|v| v.name.clone()).collect::<Vec<_>>().join(" | ")),
        Item::Const(c) => format!("const {}: {}", c.name, crate::printer::type_str(&c.ty)),
        Item::Test(t) => format!("test \"{}\"", t.name),
    }
}

/// The reference table of a project: who calls each function, where each enum is matched and
/// where each record is built. Keys are full paths; values are `module.function` in short form.
#[derive(Default)]
struct Refs {
    callers: BTreeMap<String, BTreeSet<String>>,
    matched: BTreeMap<String, BTreeSet<String>>,
    built: BTreeMap<String, BTreeSet<String>>,
    /// full path of a function -> full paths of the project functions, records and enums it uses
    uses: BTreeMap<String, BTreeSet<String>>,
}

fn refs(root: &Path) -> Refs {
    let mut r = Refs::default();
    let a = match crate::driver::analyze(root) {
        Ok(a) => a,
        Err(_) => return r,
    };
    for m in a.modules() {
        let short_mod = m.path.rsplit('.').next().unwrap_or(&m.path).to_string();
        for it in &m.items {
            let f = match it {
                Item::Fn(f) => f,
                _ => continue,
            };
            let me = format!("{}.{}", short_mod, f.name);
            let me_full = format!("{}.{}", m.path, f.name);
            let mut paths: Vec<String> = vec![];
            let mut pats: Vec<String> = vec![];
            crate::probe::walk_stmts(
                &f.body,
                &mut |e| {
                    if let ExprKind::Path(p) = &e.kind {
                        paths.push(p.join("."));
                    }
                },
                &mut |p| {
                    if let Pattern::Variant { path, .. } = p {
                        pats.push(path.clone());
                    }
                },
            );
            for p in &paths {
                if p.starts_with("std.") || *p == me_full {
                    continue;
                }
                if a.g.fns.contains_key(p) {
                    r.callers.entry(p.clone()).or_default().insert(me.clone());
                    r.uses.entry(me_full.clone()).or_default().insert(p.clone());
                } else if a.g.consts.contains_key(p) {
                    r.uses.entry(me_full.clone()).or_default().insert(p.clone());
                } else if a.g.records.contains_key(p) {
                    r.built.entry(p.clone()).or_default().insert(me.clone());
                    r.uses.entry(me_full.clone()).or_default().insert(p.clone());
                }
            }
            for p in &pats {
                if let Some((en, _)) = p.rsplit_once('.') {
                    if !en.starts_with("std.") && a.g.enums.contains_key(en) {
                        r.uses.entry(me_full.clone()).or_default().insert(en.to_string());
                        r.matched.entry(en.to_string()).or_default().insert(me.clone());
                    }
                }
            }
            // examples build records too: a new field must be added there as well
            for ex in &f.examples {
                crate::probe::walk_expr(&ex.value, &mut |e| {
                    if let ExprKind::Path(p) = &e.kind {
                        let p = p.join(".");
                        if a.g.records.contains_key(&p) {
                            r.built.entry(p).or_default().insert(format!("{} (examples)", me));
                        } else if a.g.consts.contains_key(&p) {
                            r.uses.entry(me_full.clone()).or_default().insert(p);
                        }
                    }
                });
            }
        }
    }
    r
}

fn listed(label: &str, names: Option<&BTreeSet<String>>) -> String {
    match names {
        Some(ns) if !ns.is_empty() => {
            let v: Vec<&String> = ns.iter().filter(|n| n.strip_suffix(" (examples)").map(|b| !ns.contains(b)).unwrap_or(true)).collect();
            let shown: Vec<String> = v.iter().take(10).map(|s| s.to_string()).collect();
            let more = if v.len() > 10 { format!(" +{}", v.len() - 10) } else { String::new() };
            format!("  {} {}{}", label, shown.join(", "), more)
        }
        _ => String::new(),
    }
}

/// What the words of a `agentlang brief WORD...` call point at, as names for `show`: an item or
/// module with that name; for an enum also the functions that match on it, for a record the
/// functions that build it (a change to either reaches them); failing that, the functions
/// whose name, or else whose source, contains the word. Returns the names within a size
/// budget and the ones left out.
/// Is `module.name` inside a module that `full` names whole?
fn out_has_module(full: &[String], name: &str) -> bool {
    name.rsplit_once('.').map(|(q, _)| full.iter().any(|f| f == q)).unwrap_or(false)
}

struct Picked {
    /// printed whole
    full: Vec<String>,
    /// what the named items reach (callers, functions that match on a named enum or build a
    /// named record, callees): printed without their header lines
    callees: Vec<String>,
    /// matched but not printed
    left: Vec<String>,
}

fn resolve(proj: &project::Project, r: &Refs, words: &[String]) -> Picked {
    let short = |path: &str| path.rsplit('.').next().unwrap_or(path).to_string();
    let mods: Vec<(&project::SourceFile, &Module)> = proj.files.iter().filter_map(|f| f.module.as_ref().map(|m| (f, m))).collect();
    let mut cands: Vec<String> = vec![];
    // second in line: the callers of a function named exactly, and the functions it calls
    let mut callees: Vec<String> = vec![];
    let mut ripple: Vec<String> = vec![];
    let mut exact_fns = 0;
    let mut mentions: Vec<String> = vec![];
    let fn_paths: BTreeSet<String> = mods.iter().flat_map(|(_, m)| m.items.iter().filter(|it| matches!(it, Item::Fn(_))).map(move |it| format!("{}.{}", m.path, it.name()))).collect();
    for w in words {
        let lw = w.to_lowercase();
        let last = short(&lw);
        let qual = lw.rsplit_once('.').map(|(m, _)| short(m));
        let mut found = false;
        for (_, m) in &mods {
            let ms = short(&m.path);
            if qual.is_none() && ms.to_lowercase() == last {
                cands.push(ms.clone());
                found = true;
            }
            if qual.as_ref().map(|q| ms.to_lowercase() != *q).unwrap_or(false) {
                continue;
            }
            for it in &m.items {
                if matches!(it, Item::Test(_)) || it.name().to_lowercase() != last {
                    continue;
                }
                found = true;
                let full = format!("{}.{}", m.path, it.name());
                cands.push(format!("{}.{}", ms, it.name()));
                let more = match it {
                    Item::Enum(_) => r.matched.get(&full),
                    Item::Type(_) => r.built.get(&full),
                    _ => None,
                };
                for n in more.into_iter().flatten().filter(|n| !n.contains(' ')) {
                    ripple.push(n.clone());
                }
                if let Item::Fn(_) = it {
                    exact_fns += 1;
                    // callers: a changed signature reaches them
                    for c in r.callers.get(&full).into_iter().flatten().filter(|n| !n.contains(' ')) {
                        ripple.push(c.clone());
                    }
                    for u in r.uses.get(&full).into_iter().flatten().filter(|u| fn_paths.contains(*u)) {
                        let (um, un) = u.rsplit_once('.').unwrap_or(("", u));
                        callees.push(format!("{}.{}", short(um), un));
                    }
                }
            }
        }
        if found || lw.len() < 3 {
            continue;
        }
        let fns = || mods.iter().flat_map(|(f, m)| m.items.iter().filter(|it| matches!(it, Item::Fn(_))).map(move |it| (*f, *m, it)));
        let by_name: Vec<String> = fns().filter(|(_, _, it)| it.name().to_lowercase().contains(&lw)).map(|(_, m, it)| format!("{}.{}", short(&m.path), it.name())).collect();
        if by_name.is_empty() {
            // a word found only inside functions: they are named, not printed
            mentions.extend(
                fns()
                    .filter(|(f, _, it)| {
                        let (a, b) = it.lines();
                        f.text.lines().skip((a - 1) as usize).take((b + 1 - a) as usize).any(|l| l.to_lowercase().contains(&lw))
                    })
                    .map(|(_, m, it)| format!("{}.{}", short(&m.path), it.name())),
            );
        }
        cands.extend(by_name.into_iter().take(6));
    }
    let size = |name: &str| -> usize {
        let (q, last) = match name.rsplit_once('.') {
            Some((q, l)) => (Some(q.to_string()), l.to_string()),
            None => (None, name.to_string()),
        };
        mods.iter()
            .find_map(|(f, m)| match &q {
                None if short(&m.path) == last => Some(f.text.lines().count()),
                Some(q) if short(&m.path) == *q => m.items.iter().find(|it| it.name() == last).map(|it| (it.lines().1 + 1 - it.lines().0) as usize),
                _ => None,
            })
            .unwrap_or(0)
    };
    let mut out = Picked { full: vec![], callees: vec![], left: vec![] };
    let mut budget: usize = 200;
    for c in cands {
        if out.full.contains(&c) || out.left.contains(&c) {
            continue;
        }
        let n = size(&c);
        if n <= budget {
            budget -= n;
            out.full.push(c);
        } else {
            out.left.push(c);
        }
    }
    // nothing has the words in its name: the functions that mention them are the best guess
    if out.full.is_empty() {
        for c in mentions.iter().take(4) {
            if !out.full.contains(c) {
                out.full.push(c.clone());
            }
        }
    }
    let whole_module = |c: &str| out_has_module(&out.full, c);
    let mut budget: usize = 120;
    for c in ripple {
        if out.full.contains(&c) || out.callees.contains(&c) || whole_module(&c) {
            continue;
        }
        let n = size(&c);
        if n <= budget {
            budget -= n;
            out.callees.push(c);
        } else if !out.left.contains(&c) {
            out.left.push(c);
        }
    }
    // callee bodies help a search; an author who names the functions knows where to go
    if exact_fns < 2 {
        let mut budget: usize = 70;
        for c in callees {
            if out.full.contains(&c) || out.callees.contains(&c) || out_has_module(&out.full, &c) {
                continue;
            }
            let n = size(&c);
            if n <= budget {
                budget -= n;
                out.callees.push(c);
            }
        }
    }
    for c in mentions {
        if !out.full.contains(&c) && !out.callees.contains(&c) && !out.left.contains(&c) {
            out.left.push(c);
        }
    }
    out
}

pub fn text(root: &Path, words: &[String]) -> Result<String, String> {
    let proj = project::load(root).map_err(|d| d.message)?;
    let mut out = String::from(RULES);
    // rules for features only some projects use
    if proj.files.iter().any(|f| f.text.contains("Untrusted[")) {
        out.push_str("- `Untrusted[Text]` is user input, not Text. `u.escape_untrusted().render()` gives its text with & < > \" ' escaped for HTML; `u.map(fn(t): t.trim())` changes it and keeps it untrusted. Examples make one with `std.taint.test_input(value: \"x\")`.\n");
    }
    let total: usize = proj.files.iter().map(|f| f.text.lines().count()).sum();
    let many = proj.files.len() > 1;
    if many {
        out.push_str("- Modules: there are no imports. A name from another module is written `module.name` (`money.format_cents(x)`, `model.Order`); a bare name also works when only one module has it.\n");
    }
    if total <= 400 {
        out.push_str("\nProject code:\n");
        for f in &proj.files {
            out.push_str(&format!("=== {}\n{}\n", f.rel, f.text.trim_end()));
        }
    } else {
        // a large project: the reference table, and in full only what is unfinished. With words
        // from the task, the modules they do not reach are listed by name only
        let r = refs(root);
        let short = |path: &str| path.rsplit('.').next().unwrap_or(path).to_string();
        let found = if words.is_empty() { Picked { full: vec![], callees: vec![], left: vec![] } } else { resolve(&proj, &r, words) };
        let (picked, left) = (found.full.clone(), found.left.clone());
        let focus = !picked.is_empty();
        let mut involved: BTreeSet<String> = BTreeSet::new();
        let mut used: BTreeSet<String> = BTreeSet::new();
        let mut printed: BTreeSet<String> = BTreeSet::new();
        // the map gives in full what the fully printed source uses: the functions and constants
        // it names, and the types that appear in it
        let type_names: Vec<(String, String)> = proj
            .files
            .iter()
            .filter_map(|f| f.module.as_ref())
            .flat_map(|m| m.items.iter().filter(|it| matches!(it, Item::Type(_) | Item::Enum(_))).map(move |it| (it.name().to_string(), format!("{}.{}", m.path, it.name()))))
            .collect();
        let is_id = |c: char| c.is_alphanumeric() || c == '_';
        let mentions = |text: &str, name: &str| text.match_indices(name).any(|(k, _)| !text[..k].chars().next_back().map(is_id).unwrap_or(false) && !text[k + name.len()..].chars().next().map(is_id).unwrap_or(false));
        for (k, p) in picked.iter().chain(found.callees.iter()).enumerate() {
            let is_full = k < picked.len();
            for f in &proj.files {
                let m = match &f.module {
                    Some(m) => m,
                    None => continue,
                };
                let items: Vec<&Item> = match p.rsplit_once('.') {
                    Some((q, n)) if short(&m.path) == q => m.items.iter().filter(|it| it.name() == n).collect(),
                    None if short(&m.path) == *p => {
                        involved.insert(m.path.clone());
                        m.items.iter().collect()
                    }
                    _ => vec![],
                };
                for it in items {
                    let full = format!("{}.{}", m.path, it.name());
                    if is_full {
                        used.extend(r.uses.get(&full).into_iter().flatten().cloned());
                        let (a, b) = it.lines();
                        let text: String = f.text.lines().skip((a - 1) as usize).take((b + 1 - a) as usize).collect::<Vec<_>>().join("\n");
                        for (n, path) in &type_names {
                            if mentions(&text, n) {
                                used.insert(path.clone());
                            }
                        }
                    }
                    printed.insert(full);
                }
            }
        }
        if focus {
            out.push_str("\nProject map. In full: what the source below uses (line, signature, `<-` callers, where an enum is matched, where a record is built). By name: everything else; `agentlang show NAME...` prints the numbered source of any function, type or module.\n");
        } else {
            out.push_str("\nProject map: items with their line, `<-` the functions that call them, where an enum is matched and where a record is built. `agentlang show NAME...` prints the numbered source of functions, types or whole modules.\n");
        }
        for f in &proj.files {
            let lines: Vec<&str> = f.text.lines().collect();
            if let Some(m) = &f.module {
                let whole = !focus;
                let _ = &involved;
                let mut full_rows = String::new();
                let mut names_only: Vec<String> = vec![];
                for it in &m.items {
                    let (a, b) = it.lines();
                    let full = format!("{}.{}", m.path, it.name());
                    let unfinished = matches!(it, Item::Fn(fd) if crate::check::body_has_todo(&fd.body));
                    if unfinished {
                        full_rows.push_str(&lines[(a - 1) as usize..(b as usize).min(lines.len())].join("\n"));
                        full_rows.push('\n');
                        continue;
                    }
                    if matches!(it, Item::Test(_)) {
                        continue;
                    }
                    if !whole && (!used.contains(&full) || printed.contains(&full)) {
                        names_only.push(it.name().to_string());
                        continue;
                    }
                    let tail = match it {
                        Item::Fn(_) => listed("<-", r.callers.get(&full)),
                        Item::Enum(_) => listed("matched in:", r.matched.get(&full)),
                        Item::Type(_) => listed("built in:", r.built.get(&full)),
                        _ => String::new(),
                    };
                    if let Item::Const(_) = it {
                        // a constant is its value: shown whole, a long one in a focused map by type
                        let l = lines[(a - 1) as usize].trim_start_matches("pub ");
                        match l.split_once(" = ") {
                            Some((head, _)) if focus && l.len() > 90 => full_rows.push_str(&format!("{} {} = ...\n", a, head)),
                            _ => full_rows.push_str(&format!("{} {}\n", a, l)),
                        }
                    } else {
                        full_rows.push_str(&format!("{} {}{}\n", a, sig(it), tail));
                    }
                }
                if full_rows.is_empty() && !names_only.is_empty() {
                    out.push_str(&format!("=== {}: {}\n", m.path, names_only.join(", ")));
                } else {
                    out.push_str(&format!("=== {} ({})\n{}", m.path, f.rel, full_rows));
                    if !names_only.is_empty() {
                        out.push_str(&format!("also: {}\n", names_only.join(", ")));
                    }
                }
            }
        }
        let _ = std::fs::create_dir_all(root.join(".agentlang"));
        let _ = std::fs::write(root.join(".agentlang/briefed"), "map");
        if !words.is_empty() {
            if picked.is_empty() {
                out.push_str("\nNothing in the project has a name with the words you gave; `agentlang show NAME...` prints source by the names in the map.\n");
            } else {
                out.push_str("\nSource of what you named, with line numbers:\n");
                out.push_str(&show_with(root, &picked, false, false)?);
                if !found.callees.is_empty() {
                    out.push_str("What that reaches: callers, functions that match or build what you named, callees (bodies only):\n");
                    out.push_str(&show_with(root, &found.callees, false, true)?);
                }
                if !left.is_empty() {
                    out.push_str(&format!("Also matching, not printed: {}\n", left.join(", ")));
                }
            }
        }
    }
    out.push('\n');
    out.push_str(HOW);
    // only a project with finished code has behaviour that a task can change
    let finished = proj.files.iter().filter_map(|f| f.module.as_ref()).flat_map(|m| m.items.iter()).any(|it| matches!(it, Item::Fn(fd) if !crate::check::body_has_todo(&fd.body) && !fd.examples.is_empty()));
    if many {
        out.push_str(MULTI);
    }
    if finished {
        out.push_str(CHANGE);
    }
    out.push_str(REPLY);
    if finished {
        out.push_str(CHANGE_NOTE);
    }
    Ok(out)
}

/// `agentlang show NAME...`: the source of the named items (a function, type, enum, or a whole
/// module), each followed by the signatures of the project items it uses, so one reply is
/// enough to edit it.
pub fn show(root: &Path, names: &[String]) -> Result<String, String> {
    // after a brief with the project map, the signatures of what the code uses are already known
    show_with(root, names, !root.join(".agentlang/briefed").exists(), false)
}

/// `slim`: functions without their `why` / `example` lines, and no closing hint.
fn show_with(root: &Path, names: &[String], with_uses: bool, slim: bool) -> Result<String, String> {
    let proj = project::load(root).map_err(|d| d.message)?;
    let r = refs(root);
    let mut out = String::new();
    let mut shown: BTreeSet<String> = BTreeSet::new();
    let mut wanted_uses: Vec<String> = vec![];
    let mut rows: Vec<(String, u32, String)> = vec![];
    let short = |path: &str| path.rsplit('.').next().unwrap_or(path).to_string();
    for name in names {
        let last = short(name);
        let qual = name.rsplit_once('.').map(|(m, _)| short(m));
        let mut hit = false;
        for f in &proj.files {
            let m = match &f.module {
                Some(m) => m,
                None => continue,
            };
            let lines: Vec<&str> = f.text.lines().collect();
            // a module name shows the whole file
            if qual.is_none() && short(&m.path) == last && !m.items.iter().any(|it| it.name() == last) {
                out.push_str(&format!("=== {}\n", short(&m.path)));
                for (k, l) in lines.iter().enumerate() {
                    out.push_str(&format!("{}| {}\n", k + 1, l));
                    rows.push((short(&m.path), k as u32 + 1, l.to_string()));
                }
                for it in &m.items {
                    shown.insert(format!("{}.{}", m.path, it.name()));
                }
                hit = true;
                continue;
            }
            if let Some(q) = &qual {
                if short(&m.path) != *q {
                    continue;
                }
            }
            for it in &m.items {
                if it.name() != last || matches!(it, Item::Test(_)) {
                    continue;
                }
                let full = format!("{}.{}", m.path, it.name());
                if !shown.insert(full.clone()) {
                    hit = true;
                    continue;
                }
                let (a, b) = it.lines();
                let m_short = short(&m.path);
                out.push_str(&format!("=== {}.{}\n", m_short, it.name()));
                let (h0, h1) = match it {
                    Item::Fn(fd) if slim => (fd.span.line + 1, fd.begin_line),
                    _ => (1, 0),
                };
                for n in a..=b.min(lines.len() as u32) {
                    if n >= h0 && n <= h1 {
                        continue;
                    }
                    let l = lines[(n - 1) as usize];
                    out.push_str(&format!("{}| {}\n", n, l));
                    rows.push((m_short.clone(), n, l.to_string()));
                }
                let tail = match it {
                    Item::Fn(_) => listed("called by:", r.callers.get(&full)),
                    Item::Enum(_) => listed("matched in:", r.matched.get(&full)),
                    Item::Type(_) => listed("built in:", r.built.get(&full)),
                    _ => String::new(),
                };
                if !tail.is_empty() && !slim {
                    out.push_str(&format!("{}\n", tail.trim_start()));
                }
                if let Some(u) = r.uses.get(&full) {
                    wanted_uses.extend(u.iter().cloned());
                }
                hit = true;
            }
        }
        if !hit {
            out.push_str(&format!("=== {}: no item or module with that name\n", name));
        }
    }
    // what the shown code uses, as signatures
    let mut uses: Vec<String> = vec![];
    for f in &proj.files {
        if let Some(m) = &f.module {
            for it in &m.items {
                let full = format!("{}.{}", m.path, it.name());
                if wanted_uses.contains(&full) && !shown.contains(&full) {
                    if let Item::Const(_) = it {
                        let l = f.text.lines().nth((it.lines().0 - 1) as usize).unwrap_or("");
                        uses.push(format!("{}.{}", short(&m.path), l.trim_start_matches("pub ").trim_start_matches("const ")));
                        continue;
                    }
                    uses.push(format!("{}.{}  @{}:{}", short(&m.path), sig(it).trim_start_matches("pub ").replacen("fn ", "", 1), f.rel, it.lines().0));
                }
            }
        }
    }
    crate::edit::note_shown(root, &rows);
    if let Some((m, n, _)) = rows.iter().find(|r| !slim && !r.2.trim().is_empty() && r.2.starts_with(' ')) {
        out.push_str(&format!("To change these, put only the lines that change: `@{}:{} new text` (not the whole body).\n", m, n));
    }
    if with_uses && !uses.is_empty() {
        out.push_str("uses:\n");
        for u in uses {
            out.push_str(&format!("  {}\n", u));
        }
    }
    Ok(out)
}
