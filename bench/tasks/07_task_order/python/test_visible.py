from solution import blocked_by, order_tasks

plan = {"deploy": ["build", "test"], "test": ["build"], "build": [], "docs": []}
assert order_tasks(plan) == ["build", "docs", "test", "deploy"]
assert blocked_by(plan, "build") == ["deploy", "test"]
try:
    order_tasks({"a": ["b"], "b": ["a"]})
    assert False, "expected an error"
except ValueError:
    pass
print("ok")
