from solution import get_page, page_count, page_label

assert page_count(30, 10) == 3
assert page_count(25, 10) == 3
assert get_page(["a", "b", "c", "d", "e", "f", "g"], 3, 3) == ["g"]
assert page_label(2, 3) == "Page 2 of 3"
print("ok")
