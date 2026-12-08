from solution import merge_intervals


def iv(s, e):
    return {"start": s, "end": e}


assert merge_intervals([]) == []
assert merge_intervals([iv(1, 3), iv(2, 6), iv(8, 10), iv(15, 18)]) == [iv(1, 6), iv(8, 10), iv(15, 18)]
assert merge_intervals([iv(1, 4), iv(4, 5)]) == [iv(1, 5)]
assert merge_intervals([iv(1, 2), iv(3, 4)]) == [iv(1, 2), iv(3, 4)]
print("ok")
