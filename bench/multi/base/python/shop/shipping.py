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


def shipping_cents(weight_grams: int, subtotal_cents: int) -> int:
    """free from $100.00; otherwise $5.00 plus $1.00 for every started 500 g above the first 1000 g"""
    if subtotal_cents >= FREE_FROM_CENTS:
        return 0
    extra = max(0, weight_grams - INCLUDED_GRAMS)
    steps = (extra + STEP_GRAMS - 1) // STEP_GRAMS
    return BASE_CENTS + steps * STEP_CENTS
