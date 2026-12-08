# Fix a bug in the pager module

The workspace contains an existing pager module, `solution`, used to split a list of
items into numbered pages (page numbers start at 1). Its functions are documented as
follows:

- `page_count(total_items, page_size)`: the number of pages needed to show
  `total_items` items with at most `page_size` items per page (0 for no items). Fails
  with an error when `page_size` is less than 1 or `total_items` is negative.
- `get_page(items, page_size, page)`: the items shown on page number `page`, in their
  original order. Fails with an error when `page` is less than 1 or greater than the
  number of pages; as a special case, page 1 of an empty list is valid and is empty.
  Also fails when `page_size` is less than 1.
- `page_label(page, total_pages)`: `Page P of T`, or `No pages` when `total_pages` is 0.
- `page_numbers(current, total_pages, window)`: the page numbers to show in a navigation
  bar: from `current - window` to `current + window`, clipped to the range 1 to
  `total_pages`, ascending.
- `nav_summary(items, page_size, page)`: `Showing F-L of N`, where F and L are the
  1-based positions of the first and last item on the page and N is the total number of
  items; `Showing 0 of 0` for page 1 of an empty list. Fails with an error in the same
  situations as `get_page`.

## Bug report

> With 25 items and 10 items per page, the navigation on page 2 says "Page 2 of 2", and
> trying to open page 3 reports an error, so the last five items can never be seen.
> With 30 items everything looks fine.

Fix the module so that it behaves as documented above. Keep all functions and their
names; behaviour that already matches the documentation must not change.
