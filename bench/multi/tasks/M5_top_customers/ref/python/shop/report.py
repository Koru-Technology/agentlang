"""Text reports."""

from .catalog import find_product
from .model import STATUSES
from .money import format_cents
from .orders import is_open, status_label, totals
from .pricing import line_price
from .shipping import order_weight, shipping_cents
from .tax import tax_cents

REVENUE_STATUSES = ("paid", "shipped", "delivered")


def order_summary(products: list, customer: dict, order: dict) -> str:
    """the order as text, one line per order line and one per amount; ValueError like totals"""
    t = totals(products, customer, order)
    out = ["Order " + order["id"] + " for " + customer["name"] + " (" + status_label(order["status"]) + ")"]
    for l in order["lines"]:
        p = find_product(products, l["sku"])
        out.append("  " + str(l["qty"]) + " x " + p["name"] + " @ " + format_cents(p["price_cents"])
                   + " = " + format_cents(line_price(p, l["qty"])))
    out.append("Subtotal: " + format_cents(t["subtotal"]))
    if t["discount"] > 0:
        out.append("Discount: -" + format_cents(t["discount"]))
    out.append("Tax: " + format_cents(tax_cents(t["subtotal"], customer["region"])))
    out.append("Shipping: " + format_cents(t["shipping"]))
    out.append("Total: " + format_cents(t["total"]))
    return "\n".join(out)


def status_counts(orders: list) -> dict:
    """number of orders per status label, every status present"""
    out = {status_label(s): 0 for s in STATUSES}
    for o in orders:
        out[status_label(o["status"])] += 1
    return out


def revenue_by_category(products: list, orders: list) -> dict:
    """cents sold per product category over paid, shipped and delivered orders (list prices, no discounts)"""
    out = {}
    for o in orders:
        if o["status"] not in REVENUE_STATUSES:
            continue
        for l in o["lines"]:
            p = find_product(products, l["sku"])
            if p is None:
                continue
            out[p["category"]] = out.get(p["category"], 0) + line_price(p, l["qty"])
    return out


def open_order_ids(orders: list) -> list:
    """ids of the open orders, sorted"""
    return sorted(o["id"] for o in orders if is_open(o["status"]))


def shipping_by_order(products: list, orders: list) -> dict:
    """order id -> shipping cost by weight alone (as if nothing were free), for orders whose skus are all known"""
    out = {}
    for o in orders:
        try:
            weight = order_weight(products, o["lines"])
        except ValueError:
            continue
        out[o["id"]] = shipping_cents(weight, 0)
    return out


def top_customers(products: list, customers: list, orders: list, n: int) -> list:
    """the n customers who spent most, as "Name: $12.34" lines, highest first"""
    by_id = {c["id"]: c for c in customers}
    spent = {}
    for o in orders:
        if o["status"] not in REVENUE_STATUSES:
            continue
        c = by_id.get(o["customer_id"])
        if c is None:
            continue
        try:
            t = totals(products, c, o)
        except ValueError:
            continue
        spent[c["id"]] = spent.get(c["id"], 0) + t["total"]
    ranked = sorted(spent, key=lambda cid: (-spent[cid], cid))
    return [by_id[cid]["name"] + ": " + format_cents(spent[cid]) for cid in ranked[:max(n, 0)]]
