# Refunds

Add a new order status, `refunded`.

- An order that is paid, shipped or delivered can be moved to refunded. The moves these statuses
  already had stay, in the same order; refunded is added after them. A refunded order cannot be
  moved anywhere.
- Its label is `Refunded`.
- A refunded order is not open.
- A refunded order does not count as revenue.
- In the list of all statuses, refunded comes last, and `report.status_counts` has an entry for it
  like for every other status.
