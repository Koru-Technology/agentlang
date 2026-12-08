# Shipping by region

Shipping cost now depends on the customer's region.

`shipping.shipping_cents` gets a third parameter, `region` (text), after the two it has:

- `US`: as it is now. Base price $5.00, free when the amount is $100.00 or more.
- `EU` and `UK`: base price $9.00, free when the amount is $150.00 or more.
- any other region: base price $15.00, never free.

The weight rule is the same everywhere: $1.00 on top of the base price for every started 500 g
above the first 1000 g.

`orders.totals` uses the region of the customer.

`report.shipping_by_order` gets a third parameter, `region` (text), after the two it has, and
reports the cost for that region (still by weight alone, as if nothing were free).
