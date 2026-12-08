"""Shopping cart helpers. All money values are integer cents.

An Item is a dict: {"sku": str, "unit_cents": int, "qty": int}
"""

from typing import Dict, List, Union

Item = Dict[str, Union[str, int]]

FREE_SHIPPING_FROM = 5000
SHIPPING_FEE = 499


def line_total(item: Item) -> int:
    """Price of one cart line: unit price times quantity."""
    return item["unit_cents"] * item["qty"]


def subtotal(items: List[Item]) -> int:
    """Sum of all line totals."""
    total = 0
    for item in items:
        total += line_total(item)
    return total


def percent_of(cents: int, percent: int) -> int:
    """percent% of a non-negative amount, rounded to the nearest cent, halves up.

    Uses integer arithmetic only, so 25% of 1002 is exactly 250.5 -> 251.
    """
    return (cents * percent + 50) // 100


def format_cents(cents: int) -> str:
    """Format cents as dollars: 1205 -> '$12.05', -50 -> '-$0.50'."""
    sign = "-" if cents < 0 else ""
    cents = abs(cents)
    dollars = cents // 100
    rest = cents % 100
    return sign + "$" + str(dollars) + "." + ("0" if rest < 10 else "") + str(rest)


def shipping_cents(subtotal_cents: int) -> int:
    """Flat shipping fee, waived for orders of FREE_SHIPPING_FROM cents or more."""
    if subtotal_cents >= FREE_SHIPPING_FROM:
        return 0
    return SHIPPING_FEE


PERCENT_COUPONS = {"SAVE10": 10, "SAVE25": 25}


def checkout_total(items: List[Item], coupon: str) -> int:
    """Amount to pay after applying a coupon and shipping.

    Raises ValueError for an empty cart, invalid items, or an unknown coupon.
    """
    if not items:
        raise ValueError("empty cart")
    for item in items:
        if item["qty"] < 1 or item["unit_cents"] < 0:
            raise ValueError("invalid item: " + str(item["sku"]))
    code = coupon.strip().upper()
    sub = subtotal(items)
    discount = 0
    free_shipping = False
    if code == "":
        pass
    elif code in PERCENT_COUPONS:
        discount = percent_of(sub, PERCENT_COUPONS[code])
    elif code == "TAKE5":
        discount = min(500, sub)
    elif code == "FREESHIP":
        free_shipping = True
    else:
        raise ValueError("unknown coupon: " + coupon)
    discounted = sub - discount
    shipping = 0 if free_shipping else shipping_cents(discounted)
    return discounted + shipping


def checkout_label(items: List[Item], coupon: str) -> str:
    """'Total: $X.YY' for checkout_total. Raises ValueError when it does."""
    return "Total: " + format_cents(checkout_total(items, coupon))
