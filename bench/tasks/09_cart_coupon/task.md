# Add coupon checkout to the cart module

The workspace contains an existing shopping-cart module, `solution`. All money is in
integer cents. An `Item` record has `sku` (text), `unit_cents` (price of one unit) and
`qty` (number of units). The module already provides:

- `line_total(item)`: `unit_cents * qty`.
- `subtotal(items)`: the sum of the line totals (0 for no items).
- `percent_of(cents, percent)`: `percent` percent of a non-negative amount `cents`,
  rounded to the nearest cent, with an exact half cent rounded up.
- `format_cents(cents)`: money as text, e.g. `$12.05`, `$0.07`, `-$0.50`.
- `shipping_cents(subtotal_cents)`: 0 when the amount is 5000 or more, otherwise 499.

Keep these functions working exactly as they do now, and add two new functions.

## checkout_total(items, coupon)

Returns the amount the customer pays, in cents:

1. Start from the subtotal of the items.
2. Apply the coupon to get a discount:
   - empty coupon text: no discount;
   - `SAVE10`: a discount of 10 percent of the subtotal;
   - `SAVE25`: a discount of 25 percent of the subtotal;
   - `TAKE5`: a discount of 500 cents, but never more than the subtotal;
   - `FREESHIP`: no discount, but shipping is free (see step 3).

   Percentages are computed and rounded exactly like `percent_of` does. Coupon codes
   are matched ignoring upper/lower case and ignoring leading and trailing spaces
   (`save10` and ` Save10 ` both mean `SAVE10`; a coupon of only spaces means no coupon).
3. The discounted amount is the subtotal minus the discount. Shipping is
   `shipping_cents` of the discounted amount (not of the original subtotal), or 0 with
   the `FREESHIP` coupon.
4. The result is the discounted amount plus shipping.

`checkout_total` fails with an error when the item list is empty, when any item has a
`qty` less than 1 or a negative `unit_cents`, or when the coupon is not one of the codes
above.

Example: one item of 1002 cents with coupon `SAVE25`: the discount is 251 (250.5 rounded
up), the discounted amount is 751, shipping is 499, so the total is 1250.

## checkout_label(items, coupon)

Returns `Total: ` followed by the `checkout_total` formatted like `format_cents` does,
for example `Total: $12.50`. Fails with an error whenever `checkout_total` would.
