# Player score lookup

A score log is a list of `Entry` records, oldest first. Each entry has a player `name`
(text) and a `score` (a whole number, which may be zero or negative). Names are compared
exactly (case-sensitive). Implement three functions.

## latest_score(entries, name)

Returns the score of the last entry in the list whose name is `name`.
Returns nothing when no entry has that name.

## average_score(entries, name)

Returns the arithmetic mean of all scores recorded for `name`, as a floating-point number
(not rounded or truncated: the mean of 1 and 2 is 1.5, the mean of -3 and 2 is -0.5).
Returns nothing when no entry has that name.

## score_report(entries, names)

Returns one line of text per name in `names`, in the same order (a name listed twice
gets two lines). For a player that has a latest score (as defined by `latest_score`)
the line is `NAME: SCORE`, for example `alice: 12` or `bob: 0` or `cy: -3`.
For a player with no entries the line is `NAME: no score`.
