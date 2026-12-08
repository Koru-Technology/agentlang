# Order tasks by their dependencies

A build plan is a map `deps` from task name to the list of task names that must be
finished before that task can start (its dependencies). Every task in the plan is a key
of the map, possibly with an empty dependency list. A dependency list may name the same
task more than once; that means the same as naming it once.

Text comparisons below are by character code, character by character (so all uppercase
ASCII letters sort before lowercase ones: `B` comes before `a`).

The caller keeps using `deps` after the call, so neither function may change the map
or any of its lists.

## order_tasks(deps)

Returns every task of the plan exactly once, in an order where each task comes after all
of its dependencies. When several tasks could come next (all their dependencies are
already placed), the smallest name among them comes next. This makes the answer unique.

Example: with `build` (no dependencies), `docs` (none), `test` (needs `build`) and
`deploy` (needs `build` and `test`), the order is `build`, `docs`, `test`, `deploy`.

`order_tasks` fails with an error when

- a dependency list names a task that is not a key of `deps`, or
- the dependencies contain a cycle, so that no valid order exists (this includes a task
  depending on itself, and cycles that do not involve every task).

An empty plan gives an empty list.

## blocked_by(deps, task)

Returns, sorted ascending, the names of all tasks that cannot start until `task` is
finished: the tasks that depend on `task` directly, plus the tasks that depend on those,
and so on. Each name appears once, and `task` itself is never included in the result.
This function must also work (and terminate) when the plan contains cycles, and it does
not report an error for them.

`blocked_by` fails with an error when `task` is not a key of `deps`.

Example: in the plan above, `blocked_by(deps, "build")` is `deploy`, `test`.
