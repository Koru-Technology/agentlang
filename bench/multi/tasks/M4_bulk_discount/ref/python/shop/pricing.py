"""Prices and discounts."""

from .catalog import find_product
from .money import percent_of

COUPONS = {"WELCOME5": 5, "VIP15": 15}


def line_price(product: dict, qty: int) -> int:
    """price of qty units of a product"""
    return product["price_cents"] * qty


def tier_discount_percent(tier: str) -> int:
    """standard 0, silver 5, gold 10"""
    if tier == "silver":
        return 5
    if tier == "gold":
        return 10
    return 0


def coupon_percent(code: str) -> int:
    """percent off for a coupon code (case and surrounding spaces ignored); "" is 0; unknown codes are a ValueError"""
    c = code.strip().upper()
    if c == "":
        return 0
    if c not in COUPONS:
        raise ValueError("unknown coupon")
    return COUPONS[c]


def lines_subtotal(products: list, lines: list) -> int:
    """sum of the line prices; ValueError for an unknown sku or a quantity below 1"""
    total = 0
    for l in lines:
        p = find_product(products, l["sku"])
        if p is None:
            raise ValueError("unknown sku: " + l["sku"])
        if l["qty"] < 1:
            raise ValueError("bad quantity")
        total += line_price(p, l["qty"])
    return total


def discount_cents(subtotal: int, tier: str, coupon: str) -> int:
    """the larger of the tier discount and the coupon discount (they do not add up)"""
    percent = max(tier_discount_percent(tier), coupon_percent(coupon))
    return percent_of(subtotal, percent)


def bulk_discount_cents(products: list, lines: list) -> int:
    """10% of the line price for every line with a quantity of 10 or more; ValueError for an unknown sku"""
    total = 0
    for l in lines:
        p = find_product(products, l["sku"])
        if p is None:
            raise ValueError("unknown sku: " + l["sku"])
        if l["qty"] >= 10:
            total += percent_of(line_price(p, l["qty"]), 10)
    return total
