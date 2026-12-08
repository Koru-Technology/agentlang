//! Golden tests: each case is a one-module project; we assert the verdict and the diagnostic codes.

use std::path::PathBuf;
use std::process::Command;

fn project(name: &str, src: &str, manifest_extra: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agentlang-golden-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src/app")).unwrap();
    std::fs::write(dir.join("agentlang.toml"), format!("[project]\nname = \"t\"\n\n[grants]\nmain = [\"log\"]\n{}", manifest_extra)).unwrap();
    std::fs::write(dir.join("src/app/m.agentlang"), src).unwrap();
    dir
}

fn agentlang(args: &[&str], dir: &PathBuf) -> serde_json::Value {
    let mut c = Command::new(env!("CARGO_BIN_EXE_agentlang"));
    c.arg(args[0]).arg(dir);
    for a in &args[1..] {
        c.arg(a);
    }
    let out = c.output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("bad json {}: {}", e, String::from_utf8_lossy(&out.stdout)))
}

fn run_check(name: &str, src: &str, extra: &str, release: bool) -> (String, Vec<(String, String)>, serde_json::Value) {
    let dir = project(name, src, extra);
    let v = if release { agentlang(&["check", "--json", "--all", "--profile", "release"], &dir) } else { agentlang(&["check", "--json", "--all"], &dir) };
    let codes = v["diagnostics"].as_array().unwrap().iter().map(|d| (d["code"].as_str().unwrap().to_string(), d["severity"].as_str().unwrap().to_string())).collect();
    let _ = std::fs::remove_dir_all(&dir);
    (v["verdict"]["verdict"].as_str().unwrap().to_string(), codes, v)
}

fn wrap(body: &str) -> String {
    format!("module app.m\n\n{}", body)
}

/// Every wanted code must be present; with no wanted codes the verdict must be green
/// (warnings are allowed).
fn expect_codes(name: &str, src: &str, want: &[&str]) {
    let (verdict, codes, v) = run_check(name, &wrap(src), "", false);
    for w in want {
        assert!(codes.iter().any(|c| c.0 == *w), "{}: expected {} in {:?}\n{}", name, w, codes, serde_json::to_string_pretty(&v).unwrap());
    }
    if want.is_empty() {
        assert_eq!(verdict, "green", "{}: {}", name, serde_json::to_string_pretty(&v).unwrap());
    }
}

fn expect_verdict(name: &str, src: &str, release: bool, verdict: &str) -> Vec<(String, String)> {
    let (got, codes, v) = run_check(name, &wrap(src), "", release);
    assert_eq!(got, verdict, "{}: {}", name, serde_json::to_string_pretty(&v).unwrap());
    codes
}

const AREA: &str = "pub enum Shape:
    circle(radius: Float)
    rect(width: Float, height: Float)

pub fn area(shape: Shape) -> Float:
    why \"layout cost\"
    ensures result >= 0.0
    example area(rect(width: 2.0, height: 3.0)) == 6.0
    example area(circle(0.0)) == 0.0
    match shape:
        case circle(r):
            return std.float.pi * r * r
        case rect(width: w, height: h):
            return (w * h).abs()
";

#[test]
fn green_program() {
    let codes = expect_verdict("green", AREA, true, "green");
    assert!(codes.iter().all(|c| c.1 == "warning"), "{:?}", codes);
}

#[test]
fn loose_python_shaped_input_is_accepted() {
    expect_codes(
        "loose",
        "enum Op:
    Add(n: Int)
    Reset

def apply(ops: list[Op], start: int) -> int:
    \"\"\"fold the operations\"\"\"
    total = start
    for op in ops:
        match op:
            case Add(n):
                total += n
            case Reset:
                total = 0
    return total

def counts(words: list[str]) -> dict[str, int]:
    m = {}
    for w in words:
        m[w] = m.get(w, 0) + 1
    return m

def label(xs: List[Int]) -> str:
    out = []
    for i, x in enumerate(xs):
        if x % 2 == 0 && i > 0:
            out.append(str(x))
    return ', '.join(out) + '!'

def keys(m: Map[Text, Int]) -> List[Text]:
    res: List[Text] = []
    for k, _ in m.items():
        res.append(k.upper())
    return sorted(res)

test \"loose\":
    expect apply([Add(2), Reset, Add(3)], 1) == 3
    expect counts([\"a\", \"b\", \"a\"]) == {\"a\": 2, \"b\": 1}
    expect label([2, 4, 6]) == \"4, 6!\"
    expect keys({\"b\": 1, \"a\": 2}) == [\"A\", \"B\"]
",
        &[],
    );
}

#[test]
fn foreign_syntax_still_explained() {
    expect_codes("arrow", "pub fn f(a: Int) -> Int:\n    example f(1) == 1\n    return match a { _ => a }\n", &["E-FOREIGN-SYNTAX"]);
    expect_codes("semicolon", "pub fn f(a: Int) -> Int:\n    example f(1) == 1\n    return a;\n", &["E-FOREIGN-SYNTAX"]);
}

#[test]
fn integer_division_and_conversion() {
    expect_codes("intdiv", "pub fn f(a: Int, b: Int) -> Int:\n    example f(4, 2) == 2\n    return a / b\n", &["E-INT-DIVISION"]);
    expect_codes("mixed", "pub fn f(a: Int) -> Float:\n    example f(4) == 2.0\n    return a * 0.5\n", &["E-TYPE"]);
}

#[test]
fn exhaustive_match() {
    let src = AREA.replace("        case rect(width: w, height: h):\n            return (w * h).abs()\n", "");
    expect_codes("nonexhaustive", &src, &["E-MATCH-NONEXHAUSTIVE"]);
}

#[test]
fn effects_are_checked_or_inferred() {
    expect_codes("effects", "pub fn f(p: Text) -> Bool:\n    effects {}\n    example f(\"x\") == false\n    return std.fs.exists(path: p)\n", &["E-EFFECT-UNDECLARED"]);
    // without an `effects` line the effects are inferred, through callers too
    let dir = project("infer", &wrap("fn g(p: Text) -> Bool:\n    return std.fs.exists(path: p)\n\npub fn f(p: Text) -> Bool:\n    return g(p)\n"), "");
    agentlang(&["fix"], &dir);
    let text = std::fs::read_to_string(dir.join("src/app/m.agentlang")).unwrap();
    assert_eq!(text.matches("effects {fs.read}").count(), 2, "{}", text);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hygiene_warns_in_dev_and_blocks_in_release() {
    let src = "pub fn f(a: Int) -> Int:\n    example f(1) == 1\n    let b: Int = 2\n    var c: Int = 3\n    return a + c - 3\n";
    let codes = expect_verdict("hyg-dev", src, false, "green");
    assert!(codes.iter().any(|c| c.0 == "E-UNUSED-BINDING" && c.1 == "warning"), "{:?}", codes);
    let codes = expect_verdict("hyg-rel", src, true, "red");
    assert!(codes.iter().any(|c| c.0 == "E-VAR-NEVER-REASSIGNED" && c.1 == "error"), "{:?}", codes);
}

#[test]
fn branch_coverage() {
    expect_codes("coverage", "pub fn f(a: Int) -> Int:\n    example f(1) == 1\n    if a < 0:\n        return 0\n    return a\n", &["E-UNCOVERED-BRANCH"]);
}

#[test]
fn examples_run() {
    expect_codes("failing", "pub fn f(a: Int) -> Int:\n    example f(1) == 2\n    return a\n", &["E-EXAMPLE-FAILED"]);
    expect_codes("overflow", "pub fn f(a: Int) -> Int:\n    example f(9223372036854775807) == 0\n    return a + 1\n", &["E-EXAMPLE-FAILED"]);
    expect_codes("bound", "pub fn f(a: Int) -> Int:\n    example f(1) == 1\n    i = 0\n    while true bound 10:\n        i += 1\n    return a\n", &["E-EXAMPLE-FAILED"]);
    expect_codes("requires", "pub fn f(a: Int) -> Int:\n    requires a > 0\n    example f(0) == 0\n    return a\n", &["E-EXAMPLE-FAILED"]);
}

#[test]
fn boundary_inputs_find_crashes() {
    expect_codes("avg", "pub fn avg(xs: List[Int]) -> Int:\n    example avg([2, 4]) == 3\n    return sum(xs) // len(xs)\n", &["E-BOUNDARY"]);
    expect_codes("ensures", "pub fn f(n: Int) -> Int:\n    ensures result >= 0\n    example f(2) == 2\n    return n\n", &["E-BOUNDARY"]);
    // a `requires` line excludes inputs that cannot happen
    expect_codes("guarded", "pub fn avg(xs: List[Int]) -> Int:\n    requires len(xs) > 0\n    ensures result <= max(xs).unwrap_or(0)\n    example avg([2, 4]) == 3\n    return sum(xs) // len(xs)\n", &[]);
}

#[test]
fn taint() {
    expect_codes("taint", "pub fn f(u: Untrusted[Text]) -> Text:\n    example f(std.taint.test_input(\"a\")) == \"a\"\n    return u\n", &["E-TAINT"]);
    expect_codes("sink", "pub fn f(t: Text) -> Text:\n    example f(\"a\") == \"a\"\n    return std.html.render(html: std.html.raw(markup: t))\n", &["E-TAINT-SINK"]);
    expect_codes(
        "escape",
        "pub fn f(u: Untrusted[Text]) -> Text:\n    ensures len(result) >= 9\n    example f(std.taint.test_input(\"<b>\")) == \"<li>&lt;b&gt;</li>\"\n    return std.html.render(html: std.html.element(tag: \"li\", children: std.html.escape_untrusted(text: u)))\n",
        &[],
    );
}

#[test]
fn canonical_form_is_a_release_rule() {
    let src = "pub fn f(a: Int) -> Int:\n    ensures result == a\n    example f(1) == 1\n    return (a)\n";
    let codes = expect_verdict("canon-dev", src, false, "green");
    assert!(codes.iter().any(|c| c.0 == "W-NONCANONICAL"), "{:?}", codes);
    let codes = expect_verdict("canon-rel", src, true, "red");
    assert!(codes.iter().any(|c| c.0 == "E-NONCANONICAL"), "{:?}", codes);
}

#[test]
fn fix_writes_the_stored_form() {
    let dir = project(
        "fix",
        &wrap("def total(words: list[str]) -> int:\n    # count letters\n    n = 0\n    for w in words:\n        n += len(w)\n    return n\n\ntest \"t\":\n    expect total([\"ab\", \"c\"]) == 3\n"),
        "",
    );
    let out = agentlang(&["fix"], &dir);
    assert_eq!(out["rewritten"][0]["comments_dropped_at_lines"][0], 4, "{}", out);
    let text = std::fs::read_to_string(dir.join("src/app/m.agentlang")).unwrap();
    for want in ["fn total(words: List[Text]) -> Int:", "    n = 0\n", "for w in words:", "n = n + w.len()", "expect total([\"ab\", \"c\"]) == 3"] {
        assert!(text.contains(want), "missing `{}` in\n{}", want, text);
    }
    let v = agentlang(&["check", "--json", "--profile", "release"], &dir);
    let codes: Vec<&str> = v["diagnostics"].as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap()).collect();
    assert!(!codes.contains(&"E-NONCANONICAL"), "{:?}", codes);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn weak_assert_and_untested() {
    expect_codes("weak", "pub fn f(a: Int) -> Int:\n    example f(1) == f(1)\n    return a\n", &["E-WEAK-ASSERT"]);
    expect_codes("untested", "pub fn f(a: Int) -> Int:\n    return a\n", &["E-UNTESTED"]);
}

#[test]
fn result_propagation() {
    // `?` turns any error into Text when the function's errors are Text
    expect_codes("try-text", "pub fn f(t: Text) -> Result[Int, Text]:\n    example f(\"1\") == ok(1)\n    example f(\"x\") == err(\"not a number: \\\"x\\\"\")\n    n = int(t)?\n    return ok(n)\n", &[]);
    // other error types must match
    expect_codes(
        "try-type",
        "pub enum Bad:\n    Wrong\n\npub fn f(t: Text) -> Result[Int, Bad]:\n    example f(\"1\") == ok(1)\n    n = int(t)?\n    return ok(n)\n",
        &["E-TRY-ERROR-TYPE"],
    );
    expect_codes("dropped", "pub fn f(t: Text) -> Int:\n    example f(\"1\") == 1\n    std.text.parse_int(text: t)\n    return 1\n", &["E-RESULT-DROPPED"]);
}

#[test]
fn mutation_is_explicit() {
    // a callee cannot change the caller's list; `mut` copies back
    expect_codes(
        "mut",
        "pub fn f(xs: List[Int]) -> List[Int]:
    ensures len(result) >= len(xs)
    example f([1]) == [1, 9]
    ys = xs
    add(mut ys)
    zs = copy_and_add(ys)
    return ys + zs.slice(99, 99)

fn add(target: mut List[Int]):
    target.append(9)

fn copy_and_add(xs: List[Int]) -> List[Int]:
    local = xs
    local.append(5)
    return local
",
        &[],
    );
}

#[test]
fn limits_and_duplicates() {
    expect_codes("params", "pub fn f(a: Int, b: Int, c: Int, d: Int, e: Int, g: Int) -> Int:\n    example f(1, 1, 1, 1, 1, 1) == 6\n    return a + b + c + d + e + g\n", &["E-LIMIT"]);
    let body = "    total = 0\n    for x in xs:\n        if x > 0:\n            total += x * 2\n        else:\n            total -= x\n    return total\n";
    let src = format!(
        "pub fn f(xs: List[Int]) -> Int:\n    example f([1, -1]) == 3\n{}\npub fn g(ys: List[Int]) -> Int:\n    example g([1, -1]) == 3\n{}",
        body,
        body.replace("xs", "ys").replace("total", "acc")
    );
    expect_codes("dup", &src, &["E-DUPLICATE-BODY"]);
}

#[test]
fn glossary() {
    let (_, codes, _) = run_check("glossary", &wrap("pub fn user_count(n: Int) -> Int:\n    example user_count(1) == 1\n    return n\n"), "\n[glossary]\ncustomer = \"a paying account; never 'user' or 'client'\"\n", false);
    assert!(codes.iter().any(|c| c.0 == "E-GLOSSARY"), "{:?}", codes);
}

#[test]
fn properties_find_counterexamples() {
    expect_codes(
        "property",
        "pub fn twice(n: Int) -> Int:
    example twice(2) == 4
    if n > 50:
        return n
    return n * 2

property \"twice is even\":
    forall n: Int
    expect twice(n) % 2 == 0
",
        &["E-TEST-FAILED"],
    );
}

#[test]
fn mut_arg_and_plain_arg_read_the_same_value() {
    // ordinary arguments are evaluated before `mut` arguments are moved out of their locals
    expect_codes(
        "mutorder",
        "fn push_len(target: mut List[Int], n: Int):
    target.append(n)

pub fn grow(k: Int) -> List[Int]:
    ensures len(result) == 3
    example grow(1) == [1, 2, 1]
    xs = [1, 2]
    push_len(mut xs, len(xs) - k)
    return xs
",
        &[],
    );
}

#[test]
fn result_is_contextual() {
    // `result` is the return value inside `ensures` and an ordinary name elsewhere
    expect_codes("result", "pub fn f(a: Int) -> Int:\n    ensures result == a\n    example f(1) == 1\n    result = a\n    return result\n", &[]);
}

#[test]
fn conditional_expression_and_closure_capture() {
    expect_codes(
        "ternary",
        "pub fn f(xs: List[Int], ys: List[Int]) -> List[Int]:\n    example f([1, 2, 3], [2]) == [1, 3]\n    seen = set.new()\n    for y in ys:\n        seen.add(y)\n    return xs.filter(lambda x: not seen.contains(x)) if len(ys) > 0 else xs\n",
        &[],
    );
}

#[test]
fn taint_map_keeps_values_untrusted() {
    expect_codes(
        "taintmap",
        "pub fn show(name: Untrusted[Text]) -> Text:
    ensures len(result) >= 0
    example show(std.taint.test_input(\"  <b> \")) == \"&lt;b&gt;\"
    clean = std.taint.map(name, fn(x): x.trim())
    return std.html.render(html: std.html.escape_untrusted(text: clean))
",
        &[],
    );
    expect_codes("taintmap-leak", "pub fn show(name: Untrusted[Text]) -> Text:\n    example show(std.taint.test_input(\"a\")) == \"a\"\n    return std.taint.map(name, fn(x): x.trim())\n", &["E-TAINT"]);
}

#[test]
fn clarifying_parens_are_canonical() {
    let body = |e: &str| format!("pub fn f(a: Int, b: Int) -> Int:\n    ensures result >= 0\n    example f(a: 7, b: 3) == 1\n    return {}\n", e);
    let canon = |name: &str, e: &str| -> bool {
        let (_, codes, _) = run_check(name, &wrap(&body(e)), "", true);
        !codes.iter().any(|c| c.0 == "E-NONCANONICAL")
    };
    assert!(canon("parens-kept", "(a * b) % 4"));
    assert!(!canon("parens-missing", "a * b % 4"));
}

#[test]
fn edit_replaces_one_item() {
    let dir = project("edit", &wrap("pub fn f(a: Int) -> Int:\n    example f(1) == 2\n    return a\n\npub fn g(a: Int) -> Int:\n    example g(1) == 1\n    return a\n"), "");
    let show = agentlang(&["edit", "show", "app.m.f"], &dir);
    assert_eq!(show["from_line"], 3, "{}", show);
    let mut c = Command::new(env!("CARGO_BIN_EXE_agentlang"));
    c.arg("edit").arg(&dir).arg("set").arg("app.m.f").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(b"pub fn f(a: Int) -> Int:\n    example f(1) == 2\n    return a * 2\n").unwrap();
    let out: serde_json::Value = serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(out["check"]["verdict"], "green", "{}", out);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Run a command that replies in text, with optional stdin.
fn agentlang_text(args: &[&str], dir: &PathBuf, stdin: Option<&str>) -> String {
    let mut c = Command::new(env!("CARGO_BIN_EXE_agentlang"));
    c.arg(args[0]).arg(dir);
    for a in &args[1..] {
        c.arg(a);
    }
    c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(stdin.unwrap_or("").as_bytes()).unwrap();
    String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).to_string()
}

const HALVE: &str = "pub fn halve(text: Text) -> Result[Int, Text]:
    why \"half of an even whole number written as text\"
    example halve(\"10\") == ok(5)
    n = int(text.trim())?
    if n % 2 != 0:
        return err(\"odd\")
    return ok(n // 2)
";

#[test]
fn probes_show_untested_behaviour_and_what_an_edit_changed() {
    let dir = project("probes", &wrap(HALVE), "");
    let v = agentlang(&["check", "--json"], &dir);
    assert_eq!(v["verdict"]["verdict"], "green", "{}", v);
    let rows = v["verdict"]["probes"][0]["rows"].as_array().unwrap().clone();
    assert!(rows.iter().any(|r| r["args"] == "\"\"" && r["result"].as_str().unwrap().starts_with("err(")), "{:?}", rows);
    assert!(rows.iter().any(|r| r["result"].as_str().unwrap().starts_with("ok(")), "{:?}", rows);
    // a new body: the reply marks every probe whose result changed
    let out = agentlang_text(&["put"], &dir, Some("halve:\n    n = int(text.trim())?\n    return ok(n // 2)\n"));
    assert!(out.contains("verdict: green"), "{}", out);
    assert!(out.contains("(was err(\"odd\"))"), "{}", out);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn put_takes_a_body_and_keeps_the_header() {
    let dir = project("putbody", &wrap("pub fn f(a: Int) -> Int:\n    why \"twice a\"\n    example f(1) == 2\n    todo\n"), "");
    let out = agentlang_text(&["put"], &dir, Some("f:\n    example f(3) == 6\n    return a * 2\nfn helper(x: Int) -> Int:\n    return x\n"));
    assert!(out.contains("verdict: green"), "{}", out);
    let src = std::fs::read_to_string(dir.join("src/app/m.agentlang")).unwrap();
    assert!(src.contains("pub fn f(a: Int) -> Int:") && src.contains("why \"twice a\""), "{}", src);
    assert!(src.contains("example f(1) == 2") && src.contains("example f(3) == 6"), "{}", src);
    assert!(src.contains("fn helper(x: Int) -> Int:"), "{}", src);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_example_comes_with_a_trace() {
    let dir = project("trace", &wrap("pub fn total(xs: List[Int]) -> Int:\n    example total([1, 2]) == 3\n    sum = 0\n    for x in xs:\n        sum = x\n    return sum\n"), "");
    let out = agentlang_text(&["check"], &dir, None);
    assert!(out.contains("verdict: red") && out.contains("total([1, 2]) returned 2, expected 3"), "{}", out);
    assert!(out.contains("trace of this example") && out.contains("for x = 2") && out.contains("return 2"), "{}", out);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn brief_is_rules_code_and_how_to_submit() {
    let dir = project("brief", &wrap("pub fn f(a: Int) -> Int:\n    example f(1) == 2\n    todo\n"), "");
    let out = agentlang_text(&["brief"], &dir, None);
    assert!(out.contains("Agentlang is typed Python") && out.contains("=== src/app/m.agentlang") && out.contains("agentlang put <<"), "{}", out);
    assert!(out.contains("Now: verdict: spec"), "{}", out);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn loops_break_continue_and_f_strings() {
    expect_codes(
        "reflex2",
        "pub fn firsts(m: Map[Text, Int], word: Text) -> Text:
    why \"keys up to the first negative value, then the letters of word\"
    example firsts({\"a\": 1, \"b\": -1, \"c\": 2}, \"hi\") == \"a:1 h i\"
    out = \"\"
    for k in m:
        v = m.get(k, 0)
        if v < 0:
            break
        out += f\"{k}:{v}\"
    for c in word:
        if c == \" \":
            continue
        out += f\" {c}\"
    return out
",
        &[],
    );
    expect_codes("break-outside", "pub fn f(a: Int) -> Int:\n    example f(1) == 1\n    break\n    return a\n", &["E-SYNTAX"]);
}

#[test]
fn methods_reach_std_functions_in_other_modules() {
    expect_codes(
        "xmethod",
        "pub fn show(name: Untrusted[Text]) -> Text:
    why \"a name made safe for HTML\"
    example show(std.taint.test_input(value: \"<b>\")) == \"&lt;b&gt;\"
    return name.escape_untrusted().render()
",
        &[],
    );
}

#[test]
fn a_variable_assigned_in_every_branch_lives_on() {
    expect_codes(
        "branchvar",
        "pub enum Kind:
    small
    big(n: Int)

pub fn base(region: Text, kind: Kind) -> Int:
    example base(\"US\", Kind.small) == 6
    example base(\"EU\", Kind.big(2)) == 11
    example base(\"JP\", Kind.small) == 16
    if region == \"US\":
        cents = 5
    elif region == \"EU\":
        cents = 9
    else:
        cents = 15
    match kind:
        case small:
            extra = 1
        case big(n):
            extra = n
    cents = cents + extra
    return cents
",
        &[],
    );
    // only some paths assign it: said plainly
    let (_, _, v) = run_check("loopvar", &wrap("pub fn last_of(xs: List[Int]) -> Int:\n    example last_of([1]) == 1\n    for x in xs:\n        last = x\n    return last\n"), "", false);
    let text = v.to_string();
    assert!(text.contains("E-NAME-UNKNOWN") && text.contains("Give it a value before that block"), "{}", text);
    expect_codes("branchtype", "pub fn f(n: Int) -> Text:\n    example f(1) == \"1\"\n    if n > 0:\n        v = 1\n    else:\n        v = \"x\"\n    return str(v)\n", &["E-TYPE"]);
}

const PRICE: &str = "pub fn price(n: Int) -> Int:
    why \"price of n items\"
    example price(1) == 10
    example price(3) == 30
    total = n * 10
    return total
";

#[test]
fn added_lines_are_indented_as_the_author_means() {
    // spaces counted from the addressed line, a second `+` for one level, or the indentation itself
    for (k, put) in ["@m:7+ if n >= 3:\n@m:7+     total = total - 5\n", "@m:7+ if n >= 3:\n@m:7++ total = total - 5\n", "@m:7+     if n >= 3:\n@m:7+         total = total - 5\n"].iter().enumerate() {
        let dir = project(&format!("addlines{}", k), &wrap(PRICE), "");
        let out = agentlang_text(&["put"], &dir, Some(put));
        // the old example of the changed function is rewritten and listed, not an error
        assert!(out.contains("verdict: green") && out.contains("changed:") && out.contains("(was 30)"), "{}: {}", put, out);
        let src = std::fs::read_to_string(dir.join("src/app/m.agentlang")).unwrap();
        assert!(src.contains("example price(3) == 25") && src.contains("    if n >= 3:\n        total = total - 5"), "{}", src);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn examples_in_a_put_are_expectations_or_questions() {
    // an example the author sends is never rewritten
    let dir = project("sentexample", &wrap(PRICE), "");
    let out = agentlang_text(&["put"], &dir, Some("price:\n    example price(2) == 21\n"));
    assert!(out.contains("verdict: red") && out.contains("returned 20, expected 21"), "{}", out);
    // `== ?` is filled in, also on a line edit; an example after the code is moved to the head
    let out = agentlang_text(&["put"], &dir, Some("price:\n    total = n * 10\n    return total\n    example price(2) == ?\n@m:5 example price(4) == ?\n"));
    assert!(out.contains("verdict: green") && out.contains("filled:"), "{}", out);
    let src = std::fs::read_to_string(dir.join("src/app/m.agentlang")).unwrap();
    assert!(src.contains("example price(2) == 20") && src.contains("example price(4) == 40"), "{}", src);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_signature_takes_examples_and_line_edits_together() {
    let dir = project("sigmix", &wrap(PRICE), "");
    let out = agentlang_text(&["put"], &dir, Some("price(n: Int, unit: Int) -> Int:\n    example price(2, 7) == ?\n    @m:7 total = n * unit\n"));
    assert!(out.contains("verdict: green") && out.contains("filled:"), "{}", out);
    let src = std::fs::read_to_string(dir.join("src/app/m.agentlang")).unwrap();
    assert!(src.contains("unit: Int") && src.contains("== 14") && src.contains("why \"price of n items\"") && !src.contains("== 30"), "{}", src);
    let _ = std::fs::remove_dir_all(&dir);
    // the header alone: old examples that no longer fit are removed and reported
    let dir = project("sigonly", &wrap(PRICE), "");
    let out = agentlang_text(&["put"], &dir, Some("price(n: Int, unit: Int) -> Int:\n    @m:7 total = n * unit\n"));
    assert!(out.contains("removed:") && !out.contains("E-ARG"), "{}", out);
    let _ = std::fs::remove_dir_all(&dir);
}
