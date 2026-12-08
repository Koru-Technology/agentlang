"""Generate hidden cases for the multi-file tasks from the Python reference solutions.

Usage: python3 -I gen_hidden.py  (writes tasks/<task>/hidden.json)
Each task's reference is base/python overlaid with tasks/<task>/ref/python.
"""
import importlib
import itertools
import json
import os
import shutil
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))

P = lambda sku, name, price, cat, w: {"sku": sku, "name": name, "price_cents": price, "category": cat, "weight_grams": w}
L = lambda sku, qty: {"sku": sku, "qty": qty}
C = lambda id, name, tier, region: {"id": id, "name": name, "tier": tier, "region": region}
O = lambda id, cid, lines, status, coupon="": {"id": id, "customer_id": cid, "lines": lines, "status": status, "coupon": coupon}

PRODUCTS = [P("W1", "Widget", 250, "parts", 200), P("G1", "Gadget", 1999, "tools", 1500),
            P("B1", "Bolt box", 4000, "parts", 800), P("H1", "Hammer drill", 12000, "tools", 2500),
            P("S1", "Screw", 3, "parts", 1)]
ANN, BOB, CY, DEE = C("c1", "Ann", "standard", "US"), C("c2", "Bob", "gold", "EU"), C("c3", "Cy", "silver", "UK"), C("c4", "Dee", "standard", "CA")
CUSTOMERS = [ANN, BOB, CY, DEE]
OLD_STATUSES = ["draft", "placed", "paid", "shipped", "delivered", "cancelled"]


def order_set(statuses):
    lines = [[L("W1", 2), L("G1", 1)], [L("B1", 1)], [L("H1", 1)], [L("W1", 12)], [L("G1", 2), L("B1", 3)], [L("S1", 40), L("W1", 1)]]
    out = []
    for i, st in enumerate(statuses):
        c = CUSTOMERS[i % 4]
        out.append(O("o%d" % (i + 1), c["id"], lines[i % len(lines)], st, ["", "WELCOME5", "", "vip15"][i % 4]))
    return out


def m1():
    sts = OLD_STATUSES + ["refunded"]
    cs = []
    for s in sts:
        cs.append(("orders.next_statuses", {"status": s}))
        cs.append(("orders.status_label", {"status": s}))
        cs.append(("orders.is_open", {"status": s}))
    for a in sts:
        for b in sts:
            cs.append(("orders.advance", {"order": O("o1", "c1", [L("W1", 1)], a), "to": b}))
    orders = order_set(["paid", "refunded", "shipped", "refunded", "delivered", "draft", "refunded", "cancelled", "placed"])
    for sub in (orders, orders[:2], [], [O("r", "c1", [L("B1", 2)], "refunded")]):
        cs.append(("report.status_counts", {"orders": sub}))
        cs.append(("report.revenue_by_category", {"products": PRODUCTS, "orders": sub}))
        cs.append(("report.open_order_ids", {"orders": sub}))
    cs.append(("report.order_summary", {"products": PRODUCTS, "customer": ANN, "order": O("o9", "c1", [L("W1", 2)], "refunded")}))
    cs.append(("orders.totals", {"products": PRODUCTS, "customer": ANN, "order": O("o9", "c1", [L("W1", 2)], "refunded")}))
    return cs


def m2():
    cs = []
    for region in ["US", "EU", "UK", "CA", "", "us"]:
        for weight in [0, 1000, 1001, 1500, 1501, 4200]:
            for amount in [0, 9999, 10000, 14999, 15000, 90000]:
                cs.append(("shipping.shipping_cents", {"weight_grams": weight, "subtotal_cents": amount, "region": region}))
    lines = [[L("W1", 2), L("G1", 1)], [L("H1", 1)], [L("H1", 1), L("B1", 1)], [L("B1", 3)], [L("W1", 1)], [L("zz", 1)], []]
    for c in CUSTOMERS:
        for i, ls in enumerate(lines):
            o = O("o%d" % i, c["id"], ls, "paid", "WELCOME5" if i == 2 else "")
            cs.append(("orders.totals", {"products": PRODUCTS, "customer": c, "order": o}))
            if i < 4:
                cs.append(("report.order_summary", {"products": PRODUCTS, "customer": c, "order": o}))
    orders = [O("o%d" % i, "c1", ls, "paid") for i, ls in enumerate(lines)]
    for region in ["US", "EU", "UK", "BR"]:
        cs.append(("report.shipping_by_order", {"products": PRODUCTS, "orders": orders, "region": region}))
    return cs


def m3():
    cs = []
    lines = [[L("W1", 2), L("G1", 1)], [L("B1", 1)], [L("H1", 1), L("W1", 3)], [L("S1", 7)], [L("zz", 1)]]
    for c in CUSTOMERS:
        for ls in lines:
            for coupon in ["", "WELCOME5", "VIP15", "bogus"]:
                cs.append(("report.order_summary", {"products": PRODUCTS, "customer": c, "order": O("o1", c["id"], ls, "placed", coupon)}))
    cs.append(("orders.totals", {"products": PRODUCTS, "customer": BOB, "order": O("o1", "c2", lines[0], "placed", "VIP15")}))
    return cs


def m4():
    cs = []
    line_sets = [[], [L("W1", 9)], [L("W1", 10)], [L("W1", 11)], [L("W1", 5), L("W1", 5)], [L("S1", 10)], [L("S1", 17)], [L("S1", 150)],
                 [L("G1", 10), L("B1", 2), L("W1", 25)], [L("zz", 10)], [L("zz", 1)], [L("W1", 0)], [L("W1", -3)], [L("W1", 10), L("zz", 1)],
                 [L("B1", 10), L("B1", 10)], [L("H1", 12)]]
    for ls in line_sets:
        cs.append(("pricing.bulk_discount_cents", {"products": PRODUCTS, "lines": ls}))
    cs.append(("pricing.bulk_discount_cents", {"products": [], "lines": []}))
    cs.append(("pricing.bulk_discount_cents", {"products": [], "lines": [L("W1", 1)]}))
    for c in CUSTOMERS:
        for i, ls in enumerate(line_sets):
            for coupon in (["", "VIP15"] if i % 2 == 0 else [""]):
                cs.append(("orders.totals", {"products": PRODUCTS, "customer": c, "order": O("o1", c["id"], ls, "paid", coupon)}))
    for c in (ANN, BOB):
        for ls in (line_sets[2], line_sets[8], line_sets[1]):
            cs.append(("report.order_summary", {"products": PRODUCTS, "customer": c, "order": O("o1", c["id"], ls, "paid")}))
    return cs


def m5():
    cs = []
    orders = order_set(["paid", "shipped", "delivered", "paid", "draft", "paid", "cancelled", "paid", "placed", "shipped", "delivered", "paid"])
    extra = [O("x1", "c9", [L("W1", 1)], "paid"), O("x2", "c1", [L("zz", 1)], "paid"), O("x3", "c2", [], "paid"),
             O("x4", "c3", [L("W1", 1)], "paid", "bogus"), O("x5", "c4", [L("W1", 0)], "shipped")]
    tie = [O("t1", "c3", [L("B1", 1)], "paid"), O("t2", "c1", [L("B1", 1)], "paid")]
    twins = [C("b", "Zed", "standard", "US"), C("a", "Amy", "standard", "US"), C("c", "Moe", "standard", "US")]
    twin_orders = [O("1", "b", [L("W1", 2)], "paid"), O("2", "a", [L("W1", 2)], "paid"), O("3", "c", [L("W1", 1)], "delivered"), O("4", "c", [L("W1", 1)], "shipped")]
    for n in [-1, 0, 1, 2, 3, 4, 10]:
        cs.append(("report.top_customers", {"products": PRODUCTS, "customers": CUSTOMERS, "orders": orders, "n": n}))
        cs.append(("report.top_customers", {"products": PRODUCTS, "customers": twins, "orders": twin_orders, "n": n}))
    for os_ in (orders + extra, extra, [], tie, orders[:3], orders[4:5], extra + tie):
        cs.append(("report.top_customers", {"products": PRODUCTS, "customers": CUSTOMERS, "orders": os_, "n": 5}))
    cs.append(("report.top_customers", {"products": PRODUCTS, "customers": [], "orders": orders, "n": 5}))
    cs.append(("report.top_customers", {"products": PRODUCTS, "customers": [BOB, DEE], "orders": orders, "n": 5}))
    cs.append(("report.top_customers", {"products": PRODUCTS, "customers": list(reversed(CUSTOMERS)), "orders": orders + tie, "n": 3}))
    cs.append(("report.top_customers", {"products": [], "customers": CUSTOMERS, "orders": orders, "n": 5}))
    return cs


TASKS = {"M1_refunded": m1, "M2_region_shipping": m2, "M3_summary_tax": m3, "M4_bulk_discount": m4, "M5_top_customers": m5}


def run(task, cases):
    tmp = tempfile.mkdtemp()
    try:
        shutil.copytree(os.path.join(HERE, "base", "python"), tmp, dirs_exist_ok=True)
        shutil.copytree(os.path.join(HERE, "tasks", task, "ref", "python"), tmp, dirs_exist_ok=True)
        for k in [k for k in sys.modules if k == "shop" or k.startswith("shop.")]:
            del sys.modules[k]
        sys.path.insert(0, tmp)
        out = []
        for fn, args in cases:
            mod, name = fn.split(".")
            f = getattr(importlib.import_module("shop." + mod), name)
            try:
                expect = f(**json.loads(json.dumps(args)))
            except ValueError:
                expect = {"$error": True}
            out.append({"function": fn, "args": args, "expect": expect})
        sys.path.remove(tmp)
        return out
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    for task, gen in TASKS.items():
        cases = run(task, gen())
        with open(os.path.join(HERE, "tasks", task, "hidden.json"), "w") as f:
            f.write('{"package": "shop", "cases": [\n' + ",\n".join("  " + json.dumps(c) for c in cases) + "\n]}\n")
        errs = sum(1 for c in cases if c["expect"] == {"$error": True})
        print(task, len(cases), "cases,", errs, "errors")
