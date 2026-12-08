from solution import top_words

assert top_words("the cat and the hat", 2) == [{"word": "the", "count": 2}, {"word": "and", "count": 1}]
assert top_words("", 3) == []
assert top_words("Hello, hello! HELLO?", 5) == [{"word": "hello", "count": 3}]
print("ok")
