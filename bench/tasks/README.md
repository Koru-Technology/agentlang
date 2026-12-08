# Benchmark tasks (Python side)

Ten small coding tasks used to compare LLM coding agents writing Python vs. Agentlang.
Each directory holds `task.json` (neutral signature), `task.md` (requirement text given
to the agent), `python/` (starting workspace: `solution.py` + `test_visible.py`),
`reference/solution.py` (correct solution) and `hidden.json` (hidden test cases).

Run hidden tests: `python3 -I bench/harness/py_runner.py <workspace_dir> <task>/hidden.json`

| Task | Kind | Difficulty | Pain points | Summary |
|---|---|---|---|---|
| 01_merge_intervals | greenfield | medium | P4, P10, P20 | Merge overlapping/touching closed intervals; must not sort or edit the caller's list/records. |
| 02_top_words | greenfield | easy | P10, P20 | Top-n words (runs of ASCII letters), count desc then alphabetical; n <= 0 gives empty. |
| 03_split_bill | greenfield | medium | P9, P11, P20 | Split bill + tip in integer cents, half-up tip rounding, leftover cents to first people; errors on bad input. |
| 04_render_comments | greenfield | medium | P29, P4, P20 | Render user-submitted comments as an HTML list (must escape), stable sort by likes, singular "1 like". |
| 05_parse_duration | greenfield | medium | P11, P20, P10 | Parse `1h30m`-style durations strictly (errors) and format seconds canonically. |
| 06_score_lookup | greenfield | easy | P9, P13 | Optional results: latest score / float average, nothing when absent; report must not treat score 0 as missing. |
| 07_task_order | greenfield | hard | P11, P20, P4 | Lexicographically smallest topological order with cycle/unknown-dep errors; transitive dependents with cycles. |
| 08_pager_fix | edit (bug fix) | easy | P9, P10, P13 | Pager module: last partial page unreachable (floor instead of ceiling division in a shared helper). |
| 09_cart_coupon | edit (feature) | medium | P13, P9, P11, P20 | Add coupon checkout to a cart module; reuse the integer half-up `percent_of` helper, shipping after discount. |
| 10_ledger_amounts | edit (bug fix) | hard | P9, P11, P20, P13 | Fix decimal amount parsing (`-12.34`, `3.5`); undescribed but documented cases `-0.75` and `1.` also tested. |

Pain point key: P4 hidden mutation/aliasing, P9 silent semantic traps, P10 off-by-one /
index arithmetic, P11 unhandled errors/edge cases, P13 reuse of an existing helper,
P20 requirement subtlety, P29 injection.

Notes:

- Coverage: expected-error (`result`) cases in 03, 05, 07, 08, 09 and 10;
  `option` results in 06; integer-cents money in 03 and 09, P4 traps in 01, 04, 07,
  P29 trap in 04.
- 04: the spec only says comments are user-submitted and the output goes into a page.
  Hidden inputs use only `<`, `>` and `&` (no quotes), so any standard entity escaping
  (`&lt;`, `&gt;`, `&amp;`) passes; one case checks that a literal `&lt;b&gt;` typed by a
  user is escaped again (`&amp;lt;b&amp;gt;`).
- 03 and 09 include exact half-cent cases where float `round()` (banker's rounding)
  gives a different answer than half-up rounding.
- Edit tasks: the starting module passes the regression cases, so stubs score
  16/20 (08), 8/20 (09), 12/20 (10) rather than 0.
- P31 (accidentally quadratic) is not covered: no task makes it observable through
  output within the per-case timeout.
