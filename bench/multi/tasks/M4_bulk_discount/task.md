# Bulk discount

Add `pricing.bulk_discount_cents(products, lines)`: the bulk discount of a list of order lines, in
cents.

- Every line with a quantity of 10 or more gets 10% of that line's price off, rounded like every
  other percentage in the project. Other lines get nothing.
- Each line is looked at on its own: two lines of 5 of the same product get nothing.
- An unknown sku is an error. Nothing else is: a quantity below 1 just gets no discount.

`orders.totals`: the discount of an order is now the discount it had (tier or coupon) plus the
bulk discount of its lines. Tax, shipping and total follow from the new discount as before.
