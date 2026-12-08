from solution import split_bill

assert split_bill(1000, 0, ["a", "b", "c"]) == {"a": 334, "b": 333, "c": 333}
assert split_bill(1000, 15, ["a", "b"]) == {"a": 575, "b": 575}
try:
    split_bill(1000, 10, [])
    assert False, "expected an error"
except ValueError:
    pass
print("ok")
