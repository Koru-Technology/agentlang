from typing import Dict, List, Union

# A WordCount is a dict: {"word": str, "count": int}
WordCount = Dict[str, Union[str, int]]


def top_words(text: str, n: int) -> List[WordCount]:
    """Return the n most frequent words (runs of ASCII letters), lowercase,
    ordered by count descending then word ascending."""
    raise NotImplementedError
