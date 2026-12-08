from typing import Dict, List, Optional, Union

# An Entry is a dict: {"name": str, "score": int}
Entry = Dict[str, Union[str, int]]


def latest_score(entries: List[Entry], name: str) -> Optional[int]:
    """Score of the last entry for name, or None if there is none."""
    raise NotImplementedError


def average_score(entries: List[Entry], name: str) -> Optional[float]:
    """Mean of all scores for name as a float, or None if there are none."""
    raise NotImplementedError


def score_report(entries: List[Entry], names: List[str]) -> List[str]:
    """One line per name: 'NAME: SCORE' or 'NAME: no score'."""
    raise NotImplementedError
