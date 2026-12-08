# Render a comment list

Implement `render_comments(comments)`, which turns a list of `Comment` records into an
HTML fragment for the comments section of a blog post page. Comments are user-submitted.
A `Comment` has an `author` (text), a `body` (text) and `likes` (a whole number, never negative).

Rules:

- Leading and trailing whitespace is removed from each body. A comment whose body is
  empty after that is not shown at all.
- Shown comments are ordered by `likes`, highest first. Comments with equal likes keep
  the order they had in the input list.
- Each shown comment becomes one list item of exactly this shape (no extra spaces or
  newlines):

  `<li><b>AUTHOR</b> (N likes): BODY</li>`

  where AUTHOR is the author, BODY is the trimmed body and N is the number of likes.
  When N is exactly 1 the word is singular: `(1 like)`. Zero is plural: `(0 likes)`.
- The result is `<ul>` followed by all list items (concatenated with nothing between
  them) followed by `</ul>`.
- If no comment is shown, the result is exactly `<p>No comments yet.</p>`.

The caller keeps using its comment list after the call, so the list must be left in its
original order and the records unchanged.

Example: a single comment by `ann` with body `Nice post` and 1 like renders as
`<ul><li><b>ann</b> (1 like): Nice post</li></ul>`.
