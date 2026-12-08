# Fix wrong balances in the ledger module

The workspace contains an existing ledger module, `solution`, which reads ledger lines
of the form `DATE,ACCOUNT,AMOUNT` and sums amounts per account in integer cents. Its
functions are documented as follows:

- `parse_amount(text)`: converts a decimal amount to integer cents. Leading and trailing
  whitespace is ignored. The remaining text must be: an optional minus sign `-`, then one
  or more digits `0`-`9`, then optionally a decimal point `.` followed by exactly one or
  two digits. The value is the ordinary decimal value of the text, in cents: `12` is
  1200, `12.5` is 1250, `12.05` is 1205, `-12.34` is -1234. Fails with an error for any
  text that does not match this format (for example ``, `abc`, `+5`, `.5`, `1.`,
  `1.234`, `1.2.3`).
- `format_amount(cents)`: the reverse: `-` for negative amounts, the whole units, a
  `.`, and exactly two digits of cents, e.g. 1205 gives `12.05`, 5 gives `0.05`, -1234
  gives `-12.34`.
- `parse_entry(line)`: splits a line at commas into exactly three fields, each with
  surrounding whitespace removed, and returns an `Entry` record with `date` (text, not
  checked further), `account` (text) and `cents` (the amount parsed with
  `parse_amount`). Fails with an error when there are not exactly three fields, when the
  account is empty, or when the amount is invalid.
- `balances(lines)`: the sum of `cents` per account over all lines. Lines that are empty
  or only whitespace, and lines whose first non-whitespace character is `#`, are skipped.
  Fails with an error if any other line is invalid.
- `balance_report(lines)`: one text line `ACCOUNT: AMOUNT` per account, sorted by
  account name ascending, with the amount written by `format_amount`. Fails whenever
  `balances` does.

## Bug report

> Our month-end balances don't match the bank. Two examples we found: an entry with
> amount `-12.34` changed the balance by -11.66 instead of -12.34, and an entry of
> `3.5` was counted as 3.05.

Fix the module so that it behaves as documented above. Keep all functions and their
names; behaviour that already matches the documentation must not change.
