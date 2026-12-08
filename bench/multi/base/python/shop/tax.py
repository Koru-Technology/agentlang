"""Sales tax by region."""

from .money import basis_points_of


def tax_rate_bp(region: str) -> int:
    """tax rate in basis points: US 700, EU 2000, UK 1750, anywhere else 0"""
    if region == "US":
        return 700
    if region == "EU":
        return 2000
    if region == "UK":
        return 1750
    return 0


def tax_cents(amount: int, region: str) -> int:
    """tax on an amount"""
    return basis_points_of(amount, tax_rate_bp(region))
