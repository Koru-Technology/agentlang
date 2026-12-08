from typing import Dict, List, Union

# A Comment is a dict: {"author": str, "body": str, "likes": int}
Comment = Dict[str, Union[str, int]]


def render_comments(comments: List[Comment]) -> str:
    """Render comments as an HTML <ul> fragment, most-liked first."""
    raise NotImplementedError
