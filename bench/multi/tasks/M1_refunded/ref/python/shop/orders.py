"""Order totals and the status workflow."""

from .pricing import discount_cents, lines_subtotal
from .shipping import order_weight, shipping_cents
from .tax import tax_cents


def totals(products: list, customer: dict, order: dict) -> dict:
    """subtotal, discount, tax (on the discounted amount), shipping and total of an order.

    ValueError for an order without lines, an order of another customer, an unknown sku,
    a bad quantity or an unknown coupon."""
    if not order["lines"]:
        raise ValueError("order has no lines")
    if order["customer_id"] != customer["id"]:
        raise ValueError("order belongs to another customer")
    subtotal = lines_subtotal(products, order["lines"])
    discount = discount_cents(subtotal, customer["tier"], order["coupon"])
    net = subtotal - discount
    tax = tax_cents(net, customer["region"])
    shipping = shipping_cents(order_weight(products, order["lines"]), net)
    return {"subtotal": subtotal, "discount": discount, "tax": tax, "shipping": shipping, "total": net + tax + shipping}


def next_statuses(status: str) -> list:
    """statuses an order can move to from this one"""
    if status == "draft":
        return ["placed", "cancelled"]
    if status == "placed":
        return ["paid", "cancelled"]
    if status == "paid":
        return ["shipped", "cancelled", "refunded"]
    if status == "shipped":
        return ["delivered", "refunded"]
    if status == "delivered":
        return ["refunded"]
    return []


def advance(order: dict, to: str) -> dict:
    """the order with its status changed; ValueError when the move is not allowed"""
    if to not in next_statuses(order["status"]):
        raise ValueError("cannot move from " + order["status"] + " to " + to)
    out = dict(order)
    out["status"] = to
    return out


def status_label(status: str) -> str:
    """the status as shown to customers"""
    labels = {"draft": "Draft", "placed": "Placed", "paid": "Paid", "shipped": "Shipped",
              "delivered": "Delivered", "cancelled": "Cancelled", "refunded": "Refunded"}
    return labels[status]


def is_open(status: str) -> bool:
    """an order is open until it is delivered or cancelled"""
    return status not in ("delivered", "cancelled", "refunded")
