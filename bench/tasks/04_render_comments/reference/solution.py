from typing import Dict, List, Union

# A Comment is a dict: {"author": str, "body": str, "likes": int}
Comment = Dict[str, Union[str, int]]


def escape_html(text: str) -> str:
    return (text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
            .replace('"', "&quot;").replace("'", "&#39;"))


def render_comments(comments: List[Comment]) -> str:
    """Render comments as an HTML <ul> fragment, most-liked first."""
    shown = [c for c in comments if c["body"].strip() != ""]
    if not shown:
        return "<p>No comments yet.</p>"
    shown = sorted(shown, key=lambda c: -c["likes"])  # sorted() is stable
    items = []
    for c in shown:
        likes = c["likes"]
        word = "like" if likes == 1 else "likes"
        items.append("<li><b>" + escape_html(c["author"]) + "</b> (" + str(likes) + " " + word
                     + "): " + escape_html(c["body"].strip()) + "</li>")
    return "<ul>" + "".join(items) + "</ul>"
