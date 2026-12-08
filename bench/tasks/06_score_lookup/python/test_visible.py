from solution import average_score, latest_score, score_report


def e(name, score):
    return {"name": name, "score": score}


log = [e("a", 5), e("b", 3), e("a", 7)]
assert latest_score(log, "a") == 7
assert latest_score(log, "zz") is None
assert average_score(log, "a") == 6.0
assert score_report(log, ["b", "c"]) == ["b: 3", "c: no score"]
print("ok")
