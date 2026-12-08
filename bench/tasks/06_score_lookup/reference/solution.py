from typing import Dict, List, Optional, Union

# An Entry is a dict: {"name": str, "score": int}
Entry = Dict[str, Union[str, int]]


def latest_score(entries: List[Entry], name: str) -> Optional[int]:
    """Score of the last entry for name, or None if there is none."""
    result = None
    for entry in entries:
        if entry["name"] == name:
            result = entry["score"]
    return result


def average_score(entries: List[Entry], name: str) -> Optional[float]:
    """Mean of all scores for name as a float, or None if there are none."""
    total = 0
    count = 0
    for entry in entries:
        if entry["name"] == name:
            total += entry["score"]
            count += 1
    if count == 0:
        return None
    return total / count


def score_report(entries: List[Entry], names: List[str]) -> List[str]:
    """One line per name: 'NAME: SCORE' or 'NAME: no score'."""
    lines = []
    for name in names:
        score = latest_score(entries, name)
        if score is None:
            lines.append(name + ": no score")
        else:
            lines.append(name + ": " + str(score))
    return lines
