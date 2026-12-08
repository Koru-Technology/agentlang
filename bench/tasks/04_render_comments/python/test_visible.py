from solution import render_comments


def c(author, body, likes):
    return {"author": author, "body": body, "likes": likes}


assert render_comments([]) == "<p>No comments yet.</p>"
assert render_comments([c("ann", "Nice post", 1)]) == "<ul><li><b>ann</b> (1 like): Nice post</li></ul>"
assert render_comments([c("ann", "a", 0), c("bob", " b ", 5), c("cy", "c", 5)]) == (
    "<ul><li><b>bob</b> (5 likes): b</li><li><b>cy</b> (5 likes): c</li>"
    "<li><b>ann</b> (0 likes): a</li></ul>"
)
print("ok")
