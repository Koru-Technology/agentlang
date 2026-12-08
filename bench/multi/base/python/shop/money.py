"""Amounts are whole cents."""


def percent_of(cents: int, percent: int) -> int:
    """percent of a non-negative amount, rounded to the nearest cent, halves up"""
    return (cents * percent + 50) // 100


def basis_points_of(cents: int, bp: int) -> int:
    """bp/10000 of a non-negative amount, rounded to the nearest cent, halves up"""
    return (cents * bp + 5000) // 10000


def format_cents(cents: int) -> str:
    """1205 -> "$12.05", -50 -> "-$0.50" """
    sign = "-" if cents < 0 else ""
    c = abs(cents)
    return f"{sign}${c // 100}.{c % 100:02d}"
