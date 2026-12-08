from typing import Dict, List

# An Interval is a dict: {"start": int, "end": int}
Interval = Dict[str, int]


def merge_intervals(intervals: List[Interval]) -> List[Interval]:
    """Merge overlapping (or touching) closed intervals; result sorted by start."""
    ordered = sorted(intervals, key=lambda iv: iv["start"])
    merged: List[Interval] = []
    for iv in ordered:
        if merged and iv["start"] <= merged[-1]["end"]:
            if iv["end"] > merged[-1]["end"]:
                merged[-1]["end"] = iv["end"]
        else:
            merged.append({"start": iv["start"], "end": iv["end"]})
    return merged
