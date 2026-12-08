from solution import checkout_label, checkout_total, format_cents, subtotal


def item(sku, unit, qty):
    return {"sku": sku, "unit_cents": unit, "qty": qty}


assert subtotal([item("a", 250, 3), item("b", 100, 1)]) == 850
assert format_cents(1205) == "$12.05"
assert checkout_total([item("a", 1002, 1)], "SAVE25") == 1250
assert checkout_label([item("a", 6000, 1)], "save10") == "Total: $54.00"
print("ok")
