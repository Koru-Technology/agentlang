# Parse and format durations

Implement two functions for durations written like `1h30m` or `45s`.

## parse_duration(text)

Returns the duration in whole seconds.

Leading and trailing whitespace of `text` is ignored. What remains must consist of one
or more components written directly after each other, with nothing in between. Each
component is one or more decimal digits (`0`-`9`) immediately followed by a unit letter:

- `h` = hours (3600 seconds)
- `m` = minutes (60 seconds)
- `s` = seconds

Unit letters are lowercase only. Each unit may appear at most once, and units must
appear in the order h, then m, then s (any of them may be omitted). Numbers are not
limited to a clock range (`90m` is valid and is 5400 seconds) and may have leading zeros.

`parse_duration` fails with an error when the text does not follow this format, for
example: empty or whitespace-only text, digits without a unit (`10`), a unit without
digits (`h`), an unknown or uppercase unit (`1d`, `1H`), a sign (`-5s`, `+5s`), a
repeated unit (`1m1m`), units out of order (`1m2h`), or any space or other character
between components (`1h 30m`).

Examples: `1h30m` is 5400, `2h5s` is 7205, `0s` is 0.

## format_duration(seconds)

The inverse, producing the canonical text for a non-negative number of seconds: hours,
then minutes (0-59), then seconds (0-59), each written as the number followed by its unit
letter, without leading zeros, and leaving out every component whose value is zero.
Zero seconds is written `0s`. Hours are not limited (90000 seconds is `25h`).

`format_duration` fails with an error when `seconds` is negative.

Examples: 5400 gives `1h30m`, 3601 gives `1h1s`, 59 gives `59s`.
