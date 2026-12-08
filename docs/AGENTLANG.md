# Agentlang: guide for coding agents

Agentlang is typed Python with stricter rules: every type is checked, there is no `None` (use Option), and errors are values (Result). Write it as you would write typed Python. `agentlang check` lists anything it doesn't accept, with a fix and a one-line rule.

## Workflow

1. `agentlang brief WORD...` prints the rules, the project (its code, or a map of it when it is large), the numbered source of what the words name, and the edit protocol. Give it the function, type or module names the task is about.
2. `agentlang put <<'END' ... END` writes and checks in one call. Send `name:` and body lines to replace a body, a whole `fn` to add one, `fn.case PATTERN: stmt` to add or replace a match arm, `@module:LINE text` to replace one line, `@module:LINE+ text` to add lines after it, or `name(params) -> T:` (no `fn`) with the changed lines under it for a new signature. Write `example CALL == ?` and the reply fills in the result. `agentlang show NAME` prints numbered source.
3. The reply is the verdict. `red` lists errors as `file:line:col CODE message` with the line under its `@module:LINE` address and a `fix:`. `green` comes with a probe table: actual results on untested inputs, and `(was …)` on rows an edit changed. Compare the rows with the task; when they agree, the work is done.
4. When a task changes what existing code returns, the old examples of the functions in the put are rewritten and listed as was / now; compare the list with the task. `agentlang accept` does the same for functions the put did not send. Examples you send are never rewritten.
5. `agentlang ask std std.text` (also `std.list`, `std.map`, `std.set`, `std.int`, `std.float`, `std.option`, `std.result`) lists functions with their usage.

## Example

```
module app.solution

pub type Run:
    value: Int
    count: Int

pub enum Shape:
    Circle(radius: Float)
    Rect(w: Float, h: Float)

pub fn area(s: Shape) -> Float:
    why "area of a shape"
    example area(Rect(2.0, 3.0)) == 6.0
    match s:
        case Circle(r):
            return 3.14159 * r * r
        case Rect(w, h):
            return w * h

pub fn runs(xs: List[Int]) -> List[Run]:
    why "run-length encoding: equal neighbours collapse into one Run"
    example runs([]) == []
    example runs([7, 7, 2]) == [Run(value: 7, count: 2), Run(value: 2, count: 1)]
    out: List[Run] = []
    for x in xs:
        match out.last():
            case some(prev):
                if prev.value == x:
                    out.pop()
                    out.append(Run(value: x, count: prev.count + 1))
                else:
                    out.append(Run(value: x, count: 1))
            case none:
                out.append(Run(value: x, count: 1))
    return out

pub fn parse_age(text: Text) -> Result[Int, Text]:
    why "a whole number of years, 0 to 150"
    example parse_age(" 42 ") == ok(42)
    example parse_age("x").is_err() == true
    n = int(text.trim())?
    if n < 0 or n > 150:
        return err("age out of range")
    return ok(n)

test "runs keep order":
    expect runs([1, 2, 1]).len() == 3
```

## Rules that differ from Python

- **Errors are values.** When the task says a function fails or returns an error for some inputs, declare `-> Result[T, Text]`, `return err("reason")` for those inputs and `return ok(value)` otherwise. Inside such a function, `e?` returns the error early. `int(text)` and `float(text)` return Results. Never use `fail(...)` for an expected error: it stops the whole program.
- **No None.** Use `Option[T]` with `some(x)` and `none`. `xs[i]`, `m[k]`, `m.get(k)`, `xs.first()`, `xs.last()`, `xs.max()` and `text.find(p)` return Options. Read them with `match`, `.unwrap_or(default)`, or `?`. `m.get(k, default)` returns the value directly.
- **No implicit conversions.** Use `n.to_float()`; `x.round()`, `x.floor()`, `x.truncate()` (Float to Int); `str(n)` / `n.to_text()`. `/` is Float division; Int uses `//` and `%`. `+` joins Text and lists.
- **Records and enums.** Fields are read-only, so build a new value: `Point(x: p.x + 1, y: p.y)`. `match` must cover every variant (`case _:` covers the rest). There are no guards: put an `if` inside the case.
- **Mutation.** Locals can be reassigned and mutated: `total += x`, `out.append(x)`, `xs[i] = v`, `m[k] = v`, `out.pop()`. A function changes a caller's list or map only through a `mut` parameter: `fn add(xs: mut List[Int])`, called as `add(mut items)`.
- **Declarations.** `x = value`. An empty collection needs its type: `seen: Set[Text] = set.new()`, `out: List[Run] = []`, `m: Map[Text, Int] = {}`. A map literal uses brackets: `["a": 1, "b": 2]`. A variable first assigned in every branch of an `if`/`else` or `match` exists after it; one assigned only in a loop or a lone `if` needs a value before the block.
- **Functions.** Parameter types are required; write `-> T` unless nothing is returned. Header lines go first in the body: `why`, `requires <cond>`, `ensures <cond using result>`, `example`. Task functions are `pub`.
- **Closures** are one expression: `xs.map(fn(x): x * 2)`, `xs.filter(lambda x: x > 0)`, `xs.sort_by(fn(r): r.count)`.
- **Loops.** `for x in xs:`, `for i in range(n):`, `for i, x in enumerate(xs):`, `for k, v in m.items():`, `for c in text:`, `while cond:`, `break`, `continue`. `f"{name}: {n}"` builds text.

## Std at a glance

- Text: `len split(sep) split() lines() join trim lower upper contains starts_with ends_with replace(from, to) find slice(from, to) chars() is_digit is_alpha repeat pad_left(width, fill) pad_right`. Join works either way round: `parts.join(sep)` or `sep.join(parts)`.
- List: `len is_empty first last append pop contains index_of slice(from, to) reverse sort sort_by(key) map filter fold(init, f) any all count sum min max enumerate unique flatten`.
- Map (iterates in key order): `get(k) get(k, default) contains_key insert remove keys values items len`.
- Set: `set.new() add remove contains len union intersection difference to_list`.
- Int and Float: `abs min max pow clamp to_float to_text floor ceil round truncate sqrt`. Also `round_to(digits)`.
