"""Records are plain dicts with exactly these keys.

product:  {"sku": str, "name": str, "price_cents": int, "category": str, "weight_grams": int}
line:     {"sku": str, "qty": int}
customer: {"id": str, "name": str, "tier": str, "region": str}
order:    {"id": str, "customer_id": str, "lines": [line], "status": str, "coupon": str}
totals:   {"subtotal": int, "discount": int, "tax": int, "shipping": int, "total": int}
"""

STATUSES = ["draft", "placed", "paid", "shipped", "delivered", "cancelled", "refunded"]
TIERS = ["standard", "silver", "gold"]


def product(sku: str, name: str, price_cents: int, category: str, weight_grams: int) -> dict:
    return {"sku": sku, "name": name, "price_cents": price_cents, "category": category, "weight_grams": weight_grams}


def line(sku: str, qty: int) -> dict:
    return {"sku": sku, "qty": qty}


def customer(id: str, name: str, tier: str, region: str) -> dict:
    return {"id": id, "name": name, "tier": tier, "region": region}


def order(id: str, customer_id: str, lines: list, status: str, coupon: str) -> dict:
    return {"id": id, "customer_id": customer_id, "lines": lines, "status": status, "coupon": coupon}
