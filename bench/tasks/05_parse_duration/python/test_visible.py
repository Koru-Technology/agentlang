from solution import format_duration, parse_duration

assert parse_duration("1h30m") == 5400
assert parse_duration("45s") == 45
assert format_duration(3601) == "1h1s"
try:
    parse_duration("1h 30m")
    assert False, "expected an error"
except ValueError:
    pass
print("ok")
