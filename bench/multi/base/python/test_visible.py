from shop import catalog, inventory, money, orders, pricing, report, shipping, tax, validate
from shop.model import customer, line, order, product

PRODUCTS = [
    product("W1", "Widget", 250, "parts", 200),
    product("G1", "Gadget", 1999, "tools", 1500),
    product("B1", "Bolt box", 4000, "parts", 800),
]
ANN = customer("c1", "Ann", "standard", "US")
BOB = customer("c2", "Bob", "gold", "EU")


def raises(f, *args):
    try:
        f(*args)
    except ValueError:
        return True
    return False


assert money.percent_of(1002, 25) == 251
assert money.format_cents(-50) == "-$0.50"
assert catalog.find_product(PRODUCTS, "G1")["name"] == "Gadget"
assert catalog.find_product(PRODUCTS, "zz") is None
assert [p["sku"] for p in catalog.in_category(PRODUCTS, "parts")] == ["B1", "W1"]
assert [p["sku"] for p in catalog.search(PRODUCTS, " GET ")] == ["G1", "W1"]
assert inventory.shortages({"W1": 2}, [line("W1", 2), line("W1", 1), line("G1", 1)]) == ["G1", "W1"]
assert inventory.reserve({"W1": 5}, [line("W1", 2)]) == {"W1": 3}
assert raises(inventory.reserve, {"W1": 1}, [line("W1", 2)])
assert pricing.coupon_percent(" vip15 ") == 15
assert raises(pricing.coupon_percent, "nope")
assert pricing.discount_cents(1000, "gold", "WELCOME5") == 100
assert tax.tax_cents(1000, "UK") == 175
assert shipping.shipping_cents(1000, 500) == 500
assert shipping.shipping_cents(1001, 500) == 600
assert shipping.shipping_cents(5000, 10000) == 0

o1 = order("o1", "c1", [line("W1", 2), line("G1", 1)], "paid", "")
assert orders.totals(PRODUCTS, ANN, o1) == {"subtotal": 2499, "discount": 0, "tax": 175, "shipping": 700, "total": 3374}
assert raises(orders.totals, PRODUCTS, BOB, o1)
assert orders.next_statuses("paid") == ["shipped", "cancelled"]
assert orders.advance(o1, "shipped")["status"] == "shipped"
assert raises(orders.advance, o1, "delivered")
assert orders.status_label("shipped") == "Shipped"

assert report.order_summary(PRODUCTS, ANN, o1) == "\n".join([
    "Order o1 for Ann (Paid)",
    "  2 x Widget @ $2.50 = $5.00",
    "  1 x Gadget @ $19.99 = $19.99",
    "Subtotal: $24.99",
    "Tax: $1.75",
    "Shipping: $7.00",
    "Total: $33.74",
])
o2 = order("o2", "c2", [line("B1", 1)], "draft", "")
assert report.status_counts([o1, o2])["Paid"] == 1
assert report.revenue_by_category(PRODUCTS, [o1, o2]) == {"parts": 500, "tools": 1999}
assert report.open_order_ids([o2, o1]) == ["o1", "o2"]
assert report.shipping_by_order(PRODUCTS, [o1, o2]) == {"o1": 700, "o2": 500}
assert validate.parse_line(" W1  X 3 ") == {"sku": "W1", "qty": 3}
assert raises(validate.parse_line, "W1 x 0")
assert validate.parse_lines("W1 x 1; G1 x 2\nW1 x 4") == [{"sku": "W1", "qty": 5}, {"sku": "G1", "qty": 2}]
print("ok")
