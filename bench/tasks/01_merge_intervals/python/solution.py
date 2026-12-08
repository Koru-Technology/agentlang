from typing import Dict, List

# An Interval is a dict: {"start": int, "end": int}
Interval = Dict[str, int]


def merge_intervals(intervals: List[Interval]) -> List[Interval]:
    """Merge overlapping (or touching) closed intervals; result sorted by start."""
    raise NotImplementedError
