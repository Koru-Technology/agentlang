# Agentlang 0.3: reference checker, interpreter and agent toolchain

Agentlang is a statically typed language built for LLM code generation and editing. This repository holds an implementation of the design in *Design for an LLM-Native Programming Language* (Dec 2026): a reference checker and interpreter. It also holds a benchmark that compares LLM coding agents writing Agentlang with the same agents writing Python.

Version 0.2 changes the central bet. In 0.1, the model had to write the strict form. In 0.2 the rule is **write loose, store strict**. Source can look like typed Python. The checker resolves short names, names positional arguments, infers local types, closure signatures and effects, turns method calls into std calls, and declares a variable on its first assignment. `agentlang fix` writes the fully elaborated program back to disk. The safety properties (effects, exhaustive matching, no implicit conversions, Option instead of null, contracts) are unchanged.

Version 0.3 adds a second bet: **the toolchain is the interface**. An agent does not open files. `agentlang brief` gives it the language rules, a reference table of the project and the edit protocol in one reply; `agentlang put` writes, checks and reports in one call. The reply to a put is built for a reader that reads everything and forgets nothing: actual results on inputs nobody tested, what the edit changed, the source of everything the edit broke, and an address for every line that needs fixing. None of this is aimed at people. See "What changed in 0.3".

- `src/`: the `agentlang` toolchain (Rust, about 11k lines; dependencies are serde_json and toml only).
- `docs/AGENTLANG.md`: a longer guide to the language. Agents no longer get it: `agentlang brief` prints the rules they need (about 600 words).
- `examples/geo`: the spec's worked examples.
- `tests/golden.rs`: one regression case per rule (`cargo test`).
- `bench/`: the single-file task suite (`tasks/`), the multi-file tier (`multi/`: a ten-module project in both languages and five change tasks), the harness (`harness/run_bench.py`, `analyze.py`) and results (`results/*.jsonl`).

Build with `cargo build --release`. The binary is `target/release/agentlang`.

## Pipeline

`parse` (indentation syntax, loose forms) → `resolve` (short names, implicit declarations, positional pattern fields, test `covers`) → `check` (types, effects; records an *elaboration* keyed by expression id) → effect fixpoint (a function with no `effects` line gets the effects its body uses, iterated across callers) → `elaborate` (applies the elaboration to the AST) → tests → probes (untested inputs, run and reported) → verdict.

## Commands

| Command | What it does |
| --- | --- |
| `agentlang brief [WORD...]` | Everything an agent needs to start. The rules that differ from Python, the std method lists, and how to submit. For a small project the code itself; for a large one a map: every item with its line, the functions that call it, where each enum is matched and where each record is built. With words from the task (function, type or module names, or any word), the numbered source of what they name is printed too, followed by the bodies of what that reaches (callers of a named function, functions that match on a named enum or build a named record, and callees when the words do not already name the functions). The map is then focused: in full only what the printed source uses, everything else by name. Also records the current behaviour as the baseline for later probe tables. `brief --write FILE` writes the brief to an agent context file that every later put keeps current. |
| `agentlang put [--accept] [FILE]` | Writes and checks in one call; text on stdin, or from FILE (which is then removed). Forms: `name:` plus body lines replaces a body and keeps the header; a whole `fn`/`type`/`enum`/`const` is added or replaced where it lives (a new item goes next to the nearest existing item in the put, or under a `module NAME` line); `fn.case PATTERN: stmt` adds or replaces an arm of a match; `@module:LINE text` replaces one line, `@module:LINE+ text` adds lines after it, `@module:LINE` deletes it; `name(params) -> T:` without `fn` is a new signature for an existing function, with the example lines and `@` lines that change under it. `example CALL == ?` is filled in with what the call returns. The indentation of added lines is read as written (counted from the addressed line, or absolute, or one level per extra `+`), and when that does not parse the other readings are tried. An item with a syntax error is left out and reported while the rest is written. Old examples of the functions in the put that now give another result are rewritten and listed as was / now; examples sent in the put are never rewritten (`--accept` rewrites those too); old examples that no longer fit a changed signature are removed and listed. The reply is the verdict, the probe table, and the numbered source of every function the change broke. |
| `agentlang show NAME...` | Numbered source of functions, types or whole modules, followed by the signatures and constant values of what they use. |
| `agentlang accept [NAME...]` | Rewrites failed `example CALL == VALUE` lines to the current result and lists each change. |
| `agentlang check [DIR] [--profile release]` | Names, types, effects, taint, limits and hygiene. It then runs every example, test and property (100 generated cases), runs the probes, and in the release profile samples a few mutants per function. In the dev profile, hygiene findings (non-canonical form, unused code, casing, coverage, missing contracts) are warnings. In `release` they are errors. |
| `agentlang fix` | Rewrites files into the stored form: qualified names, named arguments, explicit types and effects. It reports any `#` comment lines it dropped. |
| `agentlang edit show\|set\|remove PATH`, `agentlang edit add MODULE` | Item-level edits by name. New text comes on stdin. The edited file must parse, or nothing is written. A check runs after each edit. |
| `agentlang ask std PREFIX \| signature P \| module P \| callers P \| search W \| similar P \| manifest` | Query service. `ask std` lines include a usage form (`text.split(sep)`). |
| `agentlang eval --expr E \| --call P --args JSON \| --cases FILE` | Evaluates code with test fakes. `--cases` is the protocol the benchmark uses. |
| `agentlang run [-- ARGS]` | Runs `main` with only the capabilities granted in `agentlang.toml`. |
| `agentlang verify [--max-mutants N]` | Slow tier: 1,000 cases per property plus full mutation testing. |
| `agentlang review` | Review view: signatures, contracts, overrides, and the verdict. |
| `agentlang grammar [--gbnf]` | Grammar summary, or a GBNF grammar for constrained decoding with blocks unrolled to depth 6. |
| `agentlang new DIR NAME` | Creates a project scaffold. |

## What changed in 0.3

These are the features aimed at a model rather than a person.

1. **Probes.** After a green check the compiler invents inputs no example covers (changes to the example inputs one field at a time, the code's own literals ±1, edge values of each type, every value of a small enum), runs them, and prints `input -> actual result`. Rows are chosen for new code paths, new kinds of result and new kinds of input. The model compares rows with the task instead of writing tests. A crash is `E-BOUNDARY`.
2. **Behaviour drift.** The first results seen for each input are kept. After an edit, a row whose result changed is marked `(was …)`, with only the changed part of a long value shown. This covers functions the edit did not touch.
3. **One call per step.** `brief` then `put`: three turns for a task that takes five with files and a test command.
4. **Traces.** A failed example is run again with tracing and the reply lists what each executed line bound or decided.
5. **Silent repairs with a notice.** An Option used as its value is stored as `.unwrap()` (`W-AUTO-UNWRAP`); `case _:` on an enum is stored as one arm per remaining variant; names from other modules resolve without imports.
6. **Reference table and `show`.** Lookup by name, not by file: who calls what, where an enum is matched, what a function uses.
7. **Ripple edits.** A change that breaks other functions returns their numbered source in the same reply. A fix is one `@module:LINE` line or one `fn.case` line.
8. **Accepting intended changes.** Old examples of the functions a put changes are rewritten to the new results and listed as was / now, so the model confirms a list instead of retyping expectations. `agentlang accept` does the same for functions the put did not send.
9. **No visibility errors.** `pub` is accepted and decides nothing.
10. **Task-aware brief.** `agentlang brief WORD...` answers with the rules, the map and the source the task is about in one call.
11. **Forgiving edits.** A put is read the way models write it: example lines after the code, several `@module:LINE+` lines with relative or absolute indentation, a new signature mixed with line edits, new helpers without a `module` line. What can be decided from the project is decided, and the reply says what was done.
12. **Branch-assigned variables.** A variable first assigned in every branch of an `if`/`else` or `match` exists after it. One assigned only inside a loop or a lone `if` gets an error that says to give it a value before the block.
13. **Map literals with brackets.** `["a": 1, "b": 2]` (empty: `{}`), because agent shells refuse heredocs that contain `{"`.

## What changed from 0.1

1. **Syntax:** Python-shaped. Blocks use `:` and indentation; there are `elif`, `case _:`, `#` comments, `def`, docstrings, `&&`/`||`/`!`, `+=`, single quotes and `True`/`False`. Ids are gone.
2. **Loose input, strict storage:** short names, positional arguments, untyped `let`/`for`/closures, implicit declarations, methods with Python/JS aliases (`s.strip()`, `xs.append(x)`, `m.items()`), builtins (`len`, `sum`, `sorted`, `str`, `int`, `range`, …), `xs[i]`/`m[k]` (Option), `xs[i] = v`, `m[k] += 1`, `for k, v in m.items()`, `for i, x in enumerate(xs)`, `name: T = value`, `+` on Text and List, and inferred `covers`. Field reads on values whose type isn't known yet are resolved after the rest of the function is checked.
3. **Teaching in the diagnostics:** each diagnostic code carries a one-line `learn` rule with an example. The guide shrank from about 2,000 words to about 1,100.
4. **Blocking split:** only correctness blocks in dev, which means syntax, types, effects, failing examples and tests, and boundary crashes. Hygiene blocks in `release`.
5. **Bug finding without being asked:** boundary inputs (`""`, `"1."`, `0`, `-1`, `[]`, `none`, …) run against every public pure function. A crash or a violated `ensures` is `E-BOUNDARY`, reported with the input. The check also runs a mutation sample (`W-MUTANT-SURVIVED`) and an `E-NO-CONTRACT` nudge toward `ensures` lines.
6. **Item-level editing and constrained decoding:** `agentlang edit` and `agentlang grammar --gbnf`. The GBNF output has been checked for undefined rules, but not yet against llama.cpp.

## Design-solution status

| ID | Solution | Status |
| --- | --- | --- |
| S1 | No globals or inheritance; qualified names; declared effects | Stored form is fully qualified. Effects are declared, or inferred and written back by `fix` |
| S4 | Immutable by default; explicit `mut` across calls | Done. A local is `var` only if it is reassigned or mutated. Value semantics with copy-on-write |
| S6 | Targeted errors for foreign syntax | Narrowed. Most familiar forms are now accepted; `=>`, `::`, `;`, `**`, braces and slices still get targeted errors |
| S8 | One canonical form | The printer defines it. It is enforced in `release` and written by `fix` |
| S9–S11 | No truthiness or null; Option indexing; Result and `?`; exhaustive match | Done |
| S13–S17 | Duplicates, casing, glossary, limits, unused code, tested exports, branch coverage | Done. Warnings in dev, errors in release |
| S18–S20 | Assertion rules, verdict objects, spec-first `todo` | Done |
| S23, S27, S29 | Effects for clock and random; grants sandbox; taint types | Done in the interpreter. No WASI, SQL or shell sinks |
| §10 | Contracts | Checked at runtime, and exercised automatically by boundary inputs. No SMT |
| S12, S21, S24–S26, S28, S30, S31 | Lockfile, incremental hashing, rename-by-id, scopes, dependency allowlist, concurrency | Not implemented |
| Backend | WebAssembly / Rust emission | Tree-walking interpreter only |

## Deviations from the draft

- Variants may be snake_case or PascalCase.
- `div`/`mod` are written `//` and `%` (floored, as in Python).
- `while` without `bound` gets a default bound of 1,000,000 iterations.
- `.unwrap()` exists and stops the program on none/err. Boundary inputs make its crash cases visible.
- Closures are single expressions.
- Constants may be records, variants and lists of earlier constants (used as shared example inputs), not only literals.
- `enum E: a | b | c` and `type P(x: Int, y: Int)` are accepted as one-line forms.
- `result` is reserved for `ensures`.
