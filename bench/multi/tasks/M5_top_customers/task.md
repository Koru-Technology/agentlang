# Top customers report

Add `report.top_customers(products, customers, orders, n)`: the `n` customers who spent the most,
as a list of text lines, highest spender first.

- `customers` is a list of customer records (their ids are unique), `orders` a list of orders and
  `n` an integer.
- What a customer spent is the sum of the `total` of their orders, as `orders.totals` computes it,
  over the orders that count as revenue (paid, shipped or delivered: the same rule as
  `report.revenue_by_category`).
- An order whose customer is not in `customers`, or whose totals cannot be computed (any error),
  is skipped.
- Customers without any counted order are left out.
- Sorted by amount spent, highest first; equal amounts by customer id, ascending.
- Each line is the customer's name, a colon, a space and the amount, like `Ann: $33.74`.
- At most `n` lines. An `n` of 0 or less gives an empty list.
