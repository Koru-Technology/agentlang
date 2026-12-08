"""Stock is a dict sku -> units on hand."""


def available(stock: dict, sku: str) -> int:
    """units on hand, 0 for an unknown sku"""
    return stock.get(sku, 0)


def wanted(lines: list) -> dict:
    """total quantity per sku over all lines"""
    out = {}
    for l in lines:
        out[l["sku"]] = out.get(l["sku"], 0) + l["qty"]
    return out


def shortages(stock: dict, lines: list) -> list:
    """skus (sorted) whose total wanted quantity exceeds the stock"""
    need = wanted(lines)
    return sorted(sku for sku, qty in need.items() if qty > available(stock, sku))


def reserve(stock: dict, lines: list) -> dict:
    """the stock after taking the lines out; ValueError when anything is short"""
    short = shortages(stock, lines)
    if short:
        raise ValueError("not enough stock: " + ", ".join(short))
    out = dict(stock)
    for sku, qty in wanted(lines).items():
        out[sku] = out[sku] - qty
    return out
