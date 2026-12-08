from typing import Dict, List, Union

# A WordCount is a dict: {"word": str, "count": int}
WordCount = Dict[str, Union[str, int]]

LETTERS = "abcdefghijklmnopqrstuvwxyz"


def top_words(text: str, n: int) -> List[WordCount]:
    """Return the n most frequent words (runs of ASCII letters), lowercase,
    ordered by count descending then word ascending."""
    counts: Dict[str, int] = {}
    current = ""
    for ch in text.lower() + " ":
        if ch in LETTERS:
            current += ch
        elif current:
            counts[current] = counts.get(current, 0) + 1
            current = ""
    if n <= 0:
        return []
    ordered = sorted(counts.keys(), key=lambda w: (-counts[w], w))
    return [{"word": w, "count": counts[w]} for w in ordered[:n]]
