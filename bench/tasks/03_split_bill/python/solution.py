from typing import Dict, List


def split_bill(total_cents: int, tip_percent: int, people: List[str]) -> Dict[str, int]:
    """Split total_cents plus a tip (rounded half up to the cent) among people.
    Leftover cents go to the first people in list order.
    Raises ValueError on invalid input."""
    raise NotImplementedError
