from typing import Dict, List


def split_bill(total_cents: int, tip_percent: int, people: List[str]) -> Dict[str, int]:
    """Split total_cents plus a tip (rounded half up to the cent) among people.
    Leftover cents go to the first people in list order.
    Raises ValueError on invalid input."""
    if not people:
        raise ValueError("no people")
    if total_cents < 0:
        raise ValueError("negative total")
    if tip_percent < 0:
        raise ValueError("negative tip")
    seen = set()
    for name in people:
        if name == "":
            raise ValueError("empty name")
        if name in seen:
            raise ValueError("duplicate name: " + name)
        seen.add(name)
    tip = (total_cents * tip_percent + 50) // 100
    amount = total_cents + tip
    base = amount // len(people)
    extra = amount % len(people)
    result: Dict[str, int] = {}
    for i, name in enumerate(people):
        result[name] = base + (1 if i < extra else 0)
    return result
