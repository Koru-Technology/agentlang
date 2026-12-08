# Merge overlapping intervals

Implement `merge_intervals(intervals)`.

An `Interval` record has two integer fields, `start` and `end`, and stands for the
closed range from `start` to `end`, both ends included. Every input interval
satisfies `start <= end`; an interval may have `start == end`. Values may be negative.

`merge_intervals` returns a new list in which every group of overlapping intervals
has been replaced by a single interval covering exactly the union of the group.

- Two intervals overlap when they share at least one point. Intervals that merely
  touch at an end point (for example 1..4 and 4..5) DO overlap and are merged into
  1..5. Intervals with a gap between them (for example 1..2 and 3..4) are NOT merged.
- Merging is transitive: if A overlaps B and B overlaps C, all three become one interval.
- An interval completely contained in another is absorbed by it.
- The input may be in any order and may contain duplicates.
- The result is sorted by `start`, ascending, and no two intervals in it overlap.
- An empty input gives an empty result.

The caller keeps using its original list (and the interval records in it) after the
call, so `merge_intervals` must leave the input list and its records exactly as they were.

Example: intervals 1..3, 2..6, 8..10, 15..18 merge into 1..6, 8..10, 15..18.
