"""Pager: split a list of items into numbered pages (1-based)."""

from typing import List


def page_count(total_items: int, page_size: int) -> int:
    """Number of pages needed for total_items items, page_size per page.

    Raises ValueError if page_size < 1 or total_items < 0.
    """
    if page_size < 1:
        raise ValueError("page_size must be at least 1")
    if total_items < 0:
        raise ValueError("total_items must not be negative")
    return (total_items + page_size - 1) // page_size


def get_page(items: List[str], page_size: int, page: int) -> List[str]:
    """Items shown on the given 1-based page.

    Raises ValueError if page is out of range. Page 1 of an empty list is
    valid and empty.
    """
    total = page_count(len(items), page_size)
    if page < 1 or page > max(total, 1):
        raise ValueError("page out of range")
    start = (page - 1) * page_size
    return items[start:start + page_size]


def page_label(page: int, total_pages: int) -> str:
    """'Page P of T', or 'No pages' when there are none."""
    if total_pages == 0:
        return "No pages"
    return "Page " + str(page) + " of " + str(total_pages)


def page_numbers(current: int, total_pages: int, window: int) -> List[int]:
    """Page numbers for a navigation bar: current +/- window, clipped to 1..total_pages."""
    first = max(1, current - window)
    last = min(total_pages, current + window)
    return list(range(first, last + 1))


def nav_summary(items: List[str], page_size: int, page: int) -> str:
    """'Showing F-L of N' for the given page, 'Showing 0 of 0' when empty.

    Raises ValueError in the same cases as get_page.
    """
    shown = get_page(items, page_size, page)
    if len(shown) == 0:
        return "Showing 0 of " + str(len(items))
    first = (page - 1) * page_size + 1
    last = first + len(shown) - 1
    return "Showing " + str(first) + "-" + str(last) + " of " + str(len(items))
