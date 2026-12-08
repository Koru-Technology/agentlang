# Most frequent words

Implement `top_words(text, n)`, which returns the `n` most frequent words in `text`
as a list of `WordCount` records (`word`: the word, `count`: how many times it occurs).

Rules:

- A word is a maximal run of consecutive ASCII letters (`a`-`z`, `A`-`Z`). Every other
  character (spaces, digits, punctuation, apostrophes, hyphens, newlines, tabs, ...)
  separates words. So `don't` is the two words `don` and `t`, and `abc123def` is the
  two words `abc` and `def`.
- Words are counted case-insensitively and reported in lowercase.
- The result is ordered by count, highest first. Words with equal counts are ordered
  alphabetically (ascending).
- The result contains at most `n` records. If there are fewer distinct words than `n`,
  all of them are returned. If `n` is zero or negative, the result is empty.
- Text with no words gives an empty result.

Example: `top_words("the cat and the hat", 2)` gives `the` (2) and then `and` (1).
