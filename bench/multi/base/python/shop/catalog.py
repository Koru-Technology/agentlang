"""Looking up products."""


def find_product(products: list, sku: str):
    """the product with this sku, or None"""
    for p in products:
        if p["sku"] == sku:
            return p
    return None


def in_category(products: list, category: str) -> list:
    """products of a category, by name"""
    return sorted((p for p in products if p["category"] == category), key=lambda p: p["name"])


def search(products: list, query: str) -> list:
    """products whose name contains the query, ignoring case and surrounding spaces, by sku"""
    q = query.strip().lower()
    if not q:
        return []
    return sorted((p for p in products if q in p["name"].lower()), key=lambda p: p["sku"])
