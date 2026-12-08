//! The standard library surface: types (written in Agentlang) and native function signatures.

/// Std types, in Agentlang syntax. Parsed by the normal parser and registered as std items.
pub const STD_TYPES: &[(&str, &str)] = &[
    (
        "std.option",
        "module std.option\n\npub enum Option[T]:\n    some(value: T)\n    none\n",
    ),
    (
        "std.result",
        "module std.result\n\npub enum Result[T, E]:\n    ok(value: T)\n    err(error: E)\n",
    ),
    (
        "std.text",
        "module std.text\n\npub enum ParseError:\n    invalid(input: Text)\n",
    ),
    (
        "std.list",
        "module std.list\n\npub enum IndexError:\n    out_of_range(index: Int, len: Int)\n\npub type Indexed[T]:\n    index: Int\n    value: T\n",
    ),
    (
        "std.map",
        "module std.map\n\npub type Entry[K, V]:\n    key: K\n    value: V\n",
    ),
    (
        "std.fs",
        "module std.fs\n\npub enum Error:\n    not_found\n    denied\n    other(detail: Text)\n",
    ),
];

/// Opaque std types (no fields, no constructors).
pub const STD_OPAQUE: &[&str] = &["std.html.Html"];

/// Std constants: (path, type, doc).
pub const STD_CONSTS: &[(&str, &str, &str)] = &[
    ("std.float.pi", "Float", "the ratio of a circle's circumference to its diameter"),
    ("std.float.e", "Float", "Euler's number"),
    ("std.int.max_value", "Int", "largest Int (2^63 - 1)"),
    ("std.int.min_value", "Int", "smallest Int (-2^63)"),
];

pub struct StdFn {
    pub path: &'static str,
    pub sig: &'static str,
    pub effects: &'static str,
    pub doc: &'static str,
    /// parameters that must be compile-time text literals
    pub literal: &'static [&'static str],
}

macro_rules! f {
    ($p:expr, $s:expr, $d:expr) => {
        StdFn { path: $p, sig: $s, effects: "{}", doc: $d, literal: &[] }
    };
    ($p:expr, $s:expr, $e:expr, $d:expr) => {
        StdFn { path: $p, sig: $s, effects: $e, doc: $d, literal: &[] }
    };
    ($p:expr, $s:expr, $e:expr, $d:expr, $l:expr) => {
        StdFn { path: $p, sig: $s, effects: $e, doc: $d, literal: $l }
    };
}

pub const STD_FNS: &[StdFn] = &[
    // ---- std.int
    f!("std.int.to_float", "(value: Int) -> Float", "exact conversion"),
    f!("std.int.to_text", "(value: Int) -> Text", "decimal text, e.g. \"-42\""),
    f!("std.int.abs", "(value: Int) -> Int", "absolute value (fails on std.int.min)"),
    f!("std.int.min", "(a: Int, b: Int) -> Int", "smaller of two"),
    f!("std.int.max", "(a: Int, b: Int) -> Int", "larger of two"),
    f!("std.int.clamp", "(value: Int, low: Int, high: Int) -> Int", "value limited to low..=high"),
    f!("std.int.pow", "(base: Int, exponent: Int) -> Int", "base^exponent; exponent >= 0; overflow fails"),
    f!("std.int.sign", "(value: Int) -> Int", "-1, 0 or 1"),
    // ---- std.bool
    f!("std.bool.to_text", "(value: Bool) -> Text", "\"true\" or \"false\""),
    // ---- std.float
    f!("std.float.to_text", "(value: Float) -> Text", "shortest decimal text that round-trips, always with a dot: 2.0, 0.1"),
    f!("std.float.floor", "(value: Float) -> Int", "largest Int <= value (fails if out of range)"),
    f!("std.float.ceil", "(value: Float) -> Int", "smallest Int >= value"),
    f!("std.float.round", "(value: Float) -> Int", "nearest Int, halves away from zero (2.5 -> 3, -2.5 -> -3)"),
    f!("std.float.truncate", "(value: Float) -> Int", "drops the fraction (toward zero)"),
    f!("std.float.round_to", "(value: Float, digits: Int) -> Float", "rounded to `digits` decimals, halves away from zero"),
    f!("std.float.abs", "(value: Float) -> Float", "absolute value"),
    f!("std.float.sqrt", "(value: Float) -> Float", "square root (fails on negative input)"),
    f!("std.float.pow", "(base: Float, exponent: Float) -> Float", "base^exponent"),
    f!("std.float.min", "(a: Float, b: Float) -> Float", "smaller of two"),
    f!("std.float.max", "(a: Float, b: Float) -> Float", "larger of two"),
    // ---- std.text (indices count Unicode characters)
    f!("std.text.len", "(text: Text) -> Int", "number of characters"),
    f!("std.text.is_empty", "(text: Text) -> Bool", "true when the text has no characters"),
    f!("std.text.chars", "(text: Text) -> List[Text]", "one-character texts"),
    f!("std.text.split", "(text: Text, sep: Text) -> List[Text]", "split on every occurrence of sep (non-empty); \"a,,b\" -> [\"a\", \"\", \"b\"]"),
    f!("std.text.split_whitespace", "(text: Text) -> List[Text]", "split on runs of whitespace, no empty parts"),
    f!("std.text.lines", "(text: Text) -> List[Text]", "split on \\n; a trailing newline adds no empty line"),
    f!("std.text.join", "(parts: List[Text], sep: Text) -> Text", "parts joined with sep"),
    f!("std.text.trim", "(text: Text) -> Text", "without leading/trailing whitespace"),
    f!("std.text.lower", "(text: Text) -> Text", "lowercase"),
    f!("std.text.upper", "(text: Text) -> Text", "uppercase"),
    f!("std.text.contains", "(text: Text, part: Text) -> Bool", "substring test"),
    f!("std.text.starts_with", "(text: Text, prefix: Text) -> Bool", "prefix test"),
    f!("std.text.ends_with", "(text: Text, suffix: Text) -> Bool", "suffix test"),
    f!("std.text.replace", "(text: Text, from: Text, to: Text) -> Text", "every occurrence of `from` (non-empty) replaced by `to`"),
    f!("std.text.find", "(text: Text, part: Text) -> std.option.Option[Int]", "character index of the first occurrence"),
    f!("std.text.count", "(text: Text, part: Text) -> Int", "non-overlapping occurrences of part (non-empty)"),
    f!("std.text.slice", "(text: Text, from: Int, to: Int) -> Text", "characters from..<to, clamped to the text bounds"),
    f!("std.text.char_at", "(text: Text, index: Int) -> std.option.Option[Text]", "the character at index"),
    f!("std.text.repeat", "(text: Text, times: Int) -> Text", "text repeated (times >= 0)"),
    f!("std.text.reverse", "(text: Text) -> Text", "characters in reverse order"),
    f!("std.text.pad_left", "(text: Text, width: Int, fill: Text) -> Text", "left-padded with the one-character fill up to width"),
    f!("std.text.pad_right", "(text: Text, width: Int, fill: Text) -> Text", "right-padded with the one-character fill up to width"),
    f!("std.text.is_digit", "(text: Text) -> Bool", "non-empty and every character is 0-9"),
    f!("std.text.is_alpha", "(text: Text) -> Bool", "non-empty and every character is a letter"),
    f!("std.text.is_alnum", "(text: Text) -> Bool", "non-empty and every character is a letter or digit"),
    f!("std.text.is_space", "(text: Text) -> Bool", "non-empty and every character is whitespace"),
    f!("std.text.is_upper", "(text: Text) -> Bool", "has a letter and no lowercase letters"),
    f!("std.text.is_lower", "(text: Text) -> Bool", "has a letter and no uppercase letters"),
    f!("std.text.code_point", "(text: Text) -> std.option.Option[Int]", "Unicode code of a one-character text"),
    f!("std.text.from_code_point", "(code: Int) -> std.option.Option[Text]", "one-character text for a Unicode code"),
    f!("std.text.parse_int", "(text: Text) -> std.result.Result[Int, std.text.ParseError]", "decimal integer with optional leading -; no spaces"),
    f!("std.text.parse_float", "(text: Text) -> std.result.Result[Float, std.text.ParseError]", "decimal number such as 2, -0.5, 3.25"),
    // ---- std.list
    f!("std.list.len", "[T] (xs: List[T]) -> Int", "number of elements"),
    f!("std.list.is_empty", "[T] (xs: List[T]) -> Bool", "true when there are no elements"),
    f!("std.list.get", "[T] (xs: List[T], index: Int) -> std.option.Option[T]", "element at index (0-based), none when out of range"),
    f!("std.list.first", "[T] (xs: List[T]) -> std.option.Option[T]", "first element"),
    f!("std.list.last", "[T] (xs: List[T]) -> std.option.Option[T]", "last element"),
    f!("std.list.push", "[T] (target: mut List[T], value: T) -> Unit", "append to the end, in place"),
    f!("std.list.pop", "[T] (target: mut List[T]) -> std.option.Option[T]", "remove and return the last element"),
    f!("std.list.set_at", "[T] (target: mut List[T], index: Int, value: T) -> Unit", "replace the element at index; stops the program when index is out of range (`xs[i] = v`)"),
    f!("std.list.set", "[T] (target: mut List[T], index: Int, value: T) -> std.result.Result[Unit, std.list.IndexError]", "replace the element at index"),
    f!("std.list.remove_at", "[T] (target: mut List[T], index: Int) -> std.option.Option[T]", "remove and return the element at index"),
    f!("std.list.insert_at", "[T] (target: mut List[T], index: Int, value: T) -> std.result.Result[Unit, std.list.IndexError]", "insert before index (index may equal len)"),
    f!("std.list.contains", "[T] (xs: List[T], value: T) -> Bool", "membership by structural equality"),
    f!("std.list.index_of", "[T] (xs: List[T], value: T) -> std.option.Option[Int]", "index of the first equal element"),
    f!("std.list.slice", "[T] (xs: List[T], from: Int, to: Int) -> List[T]", "elements from..<to, clamped to the list bounds"),
    f!("std.list.reverse", "[T] (xs: List[T]) -> List[T]", "a reversed copy"),
    f!("std.list.sort", "[T] (xs: List[T]) -> List[T]", "an ascending sorted copy (stable); T must be ordered: Int, Float, Text, Bool or records/lists of them"),
    f!("std.list.sort_by", "[T, K, e] (xs: List[T], key: fn(x: T) -> K effects {e}) -> List[T]", "{e}", "a stable sorted copy, ascending by key; for descending use a negated key or std.list.reverse"),
    f!("std.list.map", "[T, U, e] (xs: List[T], f: fn(x: T) -> U effects {e}) -> List[U]", "{e}", "f applied to each element"),
    f!("std.list.filter", "[T, e] (xs: List[T], keep: fn(x: T) -> Bool effects {e}) -> List[T]", "{e}", "elements for which keep returns true"),
    f!("std.list.fold", "[T, A, e] (xs: List[T], init: A, f: fn(acc: A, x: T) -> A effects {e}) -> A", "{e}", "left fold"),
    f!("std.list.any", "[T, e] (xs: List[T], pred: fn(x: T) -> Bool effects {e}) -> Bool", "{e}", "true if some element passes"),
    f!("std.list.all", "[T, e] (xs: List[T], pred: fn(x: T) -> Bool effects {e}) -> Bool", "{e}", "true if every element passes (true for empty)"),
    f!("std.list.count", "[T, e] (xs: List[T], pred: fn(x: T) -> Bool effects {e}) -> Int", "{e}", "number of elements that pass"),
    f!("std.list.sum_int", "(xs: List[Int]) -> Int", "sum (0 for empty); overflow fails"),
    f!("std.list.sum_float", "(xs: List[Float]) -> Float", "sum (0.0 for empty)"),
    f!("std.list.min_int", "(xs: List[Int]) -> std.option.Option[Int]", "smallest element, none when empty"),
    f!("std.list.max_int", "(xs: List[Int]) -> std.option.Option[Int]", "largest element, none when empty"),
    f!("std.list.min_float", "(xs: List[Float]) -> std.option.Option[Float]", "smallest element, none when empty"),
    f!("std.list.max_float", "(xs: List[Float]) -> std.option.Option[Float]", "largest element, none when empty"),
    f!("std.list.enumerate", "[T] (xs: List[T]) -> List[std.list.Indexed[T]]", "pairs of index and value, starting at index 0"),
    f!("std.list.repeat", "[T] (value: T, times: Int) -> List[T]", "a list of `times` copies"),
    f!("std.list.range", "(from: Int, to: Int) -> List[Int]", "the integers from..<to (empty if to <= from)"),
    f!("std.list.unique", "[T] (xs: List[T]) -> List[T]", "first occurrence of each distinct element, order kept"),
    f!("std.list.flatten", "[T] (xs: List[List[T]]) -> List[T]", "concatenation of the inner lists"),
    // ---- std.map (ordered by key; iteration order is ascending key order)
    f!("std.map.new", "[K, V] () -> Map[K, V]", "an empty map (or write {} where the type is known)"),
    f!("std.map.len", "[K, V] (m: Map[K, V]) -> Int", "number of entries"),
    f!("std.map.get", "[K, V] (m: Map[K, V], key: K) -> std.option.Option[V]", "value for key"),
    f!("std.map.get_or", "[K, V] (m: Map[K, V], key: K, default: V) -> V", "value for key, or default"),
    f!("std.map.contains_key", "[K, V] (m: Map[K, V], key: K) -> Bool", "key membership"),
    f!("std.map.insert", "[K, V] (target: mut Map[K, V], key: K, value: V) -> Unit", "insert or replace, in place"),
    f!("std.map.remove", "[K, V] (target: mut Map[K, V], key: K) -> Unit", "remove key if present, in place"),
    f!("std.map.keys", "[K, V] (m: Map[K, V]) -> List[K]", "keys in ascending order"),
    f!("std.map.values", "[K, V] (m: Map[K, V]) -> List[V]", "values in ascending key order"),
    f!("std.map.entries", "[K, V] (m: Map[K, V]) -> List[std.map.Entry[K, V]]", "entries (fields key and value) in ascending key order"),
    // ---- std.set (ordered)
    f!("std.set.new", "[T] () -> Set[T]", "an empty set"),
    f!("std.set.from_list", "[T] (xs: List[T]) -> Set[T]", "the distinct elements"),
    f!("std.set.to_list", "[T] (s: Set[T]) -> List[T]", "elements in ascending order"),
    f!("std.set.len", "[T] (s: Set[T]) -> Int", "number of elements"),
    f!("std.set.contains", "[T] (s: Set[T], value: T) -> Bool", "membership"),
    f!("std.set.insert", "[T] (target: mut Set[T], value: T) -> Unit", "add, in place"),
    f!("std.set.remove", "[T] (target: mut Set[T], value: T) -> Unit", "remove, in place"),
    f!("std.set.union", "[T] (a: Set[T], b: Set[T]) -> Set[T]", "elements in a or b"),
    f!("std.set.intersection", "[T] (a: Set[T], b: Set[T]) -> Set[T]", "elements in both"),
    f!("std.set.difference", "[T] (a: Set[T], b: Set[T]) -> Set[T]", "elements in a but not b"),
    // ---- std.option / std.result
    f!("std.option.is_some", "[T] (o: std.option.Option[T]) -> Bool", "true for some"),
    f!("std.option.is_none", "[T] (o: std.option.Option[T]) -> Bool", "true for none"),
    f!("std.option.unwrap", "[T] (o: std.option.Option[T]) -> T", "the value; stops the program on none (prefer match or unwrap_or)"),
    f!("std.result.err_text", "[T, E] (r: std.result.Result[T, E]) -> std.result.Result[T, Text]", "the same result with the error as Text (what `?` does in a function whose errors are Text)"),
    f!("std.result.unwrap", "[T, E] (r: std.result.Result[T, E]) -> T", "the value; stops the program on err (prefer match, ? or unwrap_or)"),
    f!("std.option.unwrap_or", "[T] (o: std.option.Option[T], default: T) -> T", "the value, or default for none"),
    f!("std.result.is_ok", "[T, E] (r: std.result.Result[T, E]) -> Bool", "true for ok"),
    f!("std.result.is_err", "[T, E] (r: std.result.Result[T, E]) -> Bool", "true for err"),
    f!("std.result.unwrap_or", "[T, E] (r: std.result.Result[T, E], default: T) -> T", "the value, or default for err"),
    // ---- effects
    f!("std.io.print", "(text: Text) -> Unit", "{log}", "write a line to standard output"),
    f!("std.fs.read_text", "(path: Text) -> std.result.Result[Untrusted[Text], std.fs.Error]", "{fs.read}", "read a whole file; content is untrusted"),
    f!("std.fs.write_text", "(path: Text, text: Text) -> std.result.Result[Unit, std.fs.Error]", "{fs.write}", "create or replace a file"),
    f!("std.fs.delete", "(path: Text) -> std.result.Result[Unit, std.fs.Error]", "{fs.delete}", "delete a file"),
    f!("std.fs.exists", "(path: Text) -> Bool", "{fs.read}", "whether a file exists"),
    f!("std.fs.is_dir", "(path: Text) -> Bool", "{fs.read}", "whether a directory exists"),
    f!("std.fs.list_dir", "(path: Text) -> std.result.Result[List[Text], std.fs.Error]", "{fs.read}", "names of the entries of a directory, sorted"),
    f!("std.fs.make_dir", "(path: Text) -> std.result.Result[Unit, std.fs.Error]", "{fs.write}", "create a directory and any missing parents (ok if it exists)"),
    f!("std.proc.exit", "(code: Int) -> Unit", "{proc}", "end the program with this exit code"),
    f!("std.proc.run", "(program: Text, args: List[Text]) -> std.result.Result[Int, std.fs.Error]", "{proc}", "run a program (found on PATH) with the same standard streams and wait for its exit code"),
    f!("std.clock.now_ms", "() -> Int", "{clock}", "milliseconds since the Unix epoch (fixed at 0 in tests)"),
    f!("std.random.int", "(low: Int, high: Int) -> Int", "{random}", "uniform in low..<high (fixed seed in tests)"),
    f!("std.env.get", "(name: Text) -> std.option.Option[Untrusted[Text]]", "{env}", "environment variable"),
    f!("std.env.args", "() -> List[Untrusted[Text]]", "{env}", "command-line arguments after the program name"),
    // ---- taint
    f!("std.taint.parse_int", "(value: Untrusted[Text]) -> std.result.Result[Int, std.text.ParseError]", "{}", "validate and parse untrusted text as an Int (sanitizer)"),
    f!("std.taint.parse_float", "(value: Untrusted[Text]) -> std.result.Result[Float, std.text.ParseError]", "{}", "validate and parse untrusted text as a Float (sanitizer)"),
    f!("std.taint.validate_chars", "(value: Untrusted[Text], allowed: Text) -> std.option.Option[Text]", "{}", "the text if every character is in `allowed` (sanitizer)"),
    f!("std.taint.trust_unchecked", "[T] (value: Untrusted[T], why: Text) -> T", "{}", "declare an untrusted value safe without checking; `why` must be a literal; listed in every review", &["why"]),
    f!("std.taint.map", "[T, U] (value: Untrusted[T], f: fn(x: T) -> U effects {}) -> Untrusted[U]", "{}", "apply a pure function to an untrusted value; the result stays untrusted (e.g. trim or lowercase before escaping)"),
    f!("std.taint.test_input", "[T] (value: T) -> Untrusted[T]", "{}", "wrap a value as untrusted (for examples and tests)"),
    // ---- html sink
    f!("std.html.escape", "(text: Text) -> std.html.Html", "{}", "text with & < > \" ' escaped"),
    f!("std.html.escape_untrusted", "(text: Untrusted[Text]) -> std.html.Html", "{}", "untrusted text with & < > \" ' escaped (sanitizer)"),
    f!("std.html.raw", "(markup: Text) -> std.html.Html", "{}", "literal markup; `markup` must be a text literal", &["markup"]),
    f!("std.html.element", "(tag: Text, children: std.html.Html) -> std.html.Html", "{}", "<tag>children</tag>; `tag` must be a text literal", &["tag"]),
    f!("std.html.concat", "(parts: List[std.html.Html]) -> std.html.Html", "{}", "parts in order"),
    f!("std.html.render", "(html: std.html.Html) -> Text", "{}", "the markup text"),
];

pub fn find(path: &str) -> Option<&'static StdFn> {
    STD_FNS.iter().find(|f| f.path == path)
}
