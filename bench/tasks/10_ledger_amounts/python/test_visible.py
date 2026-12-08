from solution import balances, format_amount, parse_amount

assert parse_amount("12.34") == 1234
assert parse_amount("-12.34") == -1234
assert parse_amount("3.5") == 350
assert format_amount(-1234) == "-12.34"
assert balances(["2024-01-01,cash,10", "# comment", "2024-01-02,cash,-2.5"]) == {"cash": 750}
print("ok")
