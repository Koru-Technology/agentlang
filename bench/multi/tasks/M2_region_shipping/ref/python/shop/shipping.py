"""Shipping cost by weight."""

from .catalog import find_product

FREE_FROM_CENTS = 10000
BASE_CENTS = 500
STEP_GRAMS = 500
STEP_CENTS = 100
INCLUDED_GRAMS = 1000


def order_weight(products: list, lines: list) -> int:
    """total weight in grams; ValueError for an unknown sku"""
    total = 0
    for l in lines:
        p = find_product(products, l["sku"])
        if p is None:
            raise ValueError("unknown sku: " + l["sku"])
        total += p["weight_grams"] * l["qty"]
    return total


def shipping_cents(weight_grams: int, subtotal_cents: int, region: str) -> int:
    """base price plus $1.00 for every started 500 g above the first 1000 g; base and free limit depend on the region"""
    if region == "US":
        base, free_from = 500, 10000
    elif region in ("EU", "UK"):
        base, free_from = 900, 15000
    else:
        base, free_from = 1500, None
    if free_from is not None and subtotal_cents >= free_from:
        return 0
    extra = max(0, weight_grams - INCLUDED_GRAMS)
    steps = (extra + STEP_GRAMS - 1) // STEP_GRAMS
    return base + steps * STEP_CENTS
