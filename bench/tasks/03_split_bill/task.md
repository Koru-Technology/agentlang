# Split a restaurant bill

Implement `split_bill(total_cents, tip_percent, people)`. All money is in integer cents.

`total_cents` is the bill before tip, `tip_percent` is a whole-number percentage, and
`people` is the list of names sharing the bill. The result maps each person's name to the
number of cents that person pays.

1. The tip is `total_cents * tip_percent / 100` cents, rounded to the nearest whole cent;
   an exact half cent is rounded up (so 4.5 cents becomes 5 cents, 4.49 becomes 4).
2. The amount to collect is `total_cents` plus the tip.
3. That amount is divided as evenly as possible: everybody pays the same base share
   (the amount divided by the number of people, rounded down), and the cents left over
   are handed out one cent each to the first people in the list, in list order
   (not alphabetical order). The shares always add up exactly to the amount to collect.

`split_bill` fails with an error when:

- `people` is empty,
- any name is the empty text,
- the same name appears more than once,
- `total_cents` is negative, or
- `tip_percent` is negative.

Example: `split_bill(1000, 0, ["a", "b", "c"])` gives a: 334, b: 333, c: 333.
