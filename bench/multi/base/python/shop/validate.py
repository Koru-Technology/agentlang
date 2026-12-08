"""Parsing order lines typed by staff."""


def parse_line(text: str) -> dict:
    """ "W1 x 3" -> {"sku": "W1", "qty": 3}: a sku, an x (either case) and a quantity, separated by spaces.

    ValueError when there are not exactly these three parts, or the quantity is not a whole
    number of at least 1 written in digits only."""
    parts = text.split()
    if len(parts) != 3 or parts[1].lower() != "x":
        raise ValueError("expected SKU x QTY")
    if not parts[2].isdigit() or int(parts[2]) < 1:
        raise ValueError("bad quantity")
    return {"sku": parts[0], "qty": int(parts[2])}


def parse_lines(text: str) -> list:
    """lines separated by newlines or ";", blank ones skipped; a repeated sku is merged into its first line"""
    out = []
    for raw in text.replace(";", "\n").split("\n"):
        if raw.strip() == "":
            continue
        l = parse_line(raw)
        for existing in out:
            if existing["sku"] == l["sku"]:
                existing["qty"] += l["qty"]
                break
        else:
            out.append(l)
    return out
