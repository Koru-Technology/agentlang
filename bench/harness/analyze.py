"""Summarize a benchmark run: python3 analyze.py bench/results/<run_id>.jsonl [more.jsonl ...]

Prints a Markdown report: per agent and language (solve rate, hidden-case rate, time, turns,
tokens, cost), a per-task grid, a paired Agentlang-minus-Python comparison with a bootstrap interval
over tasks, and the Agentlang diagnostics left in failed workspaces.
"""
import collections
import json
import random
import statistics
import sys


def load(paths):
    rows = []
    for p in paths:
        with open(p) as f:
            rows += [json.loads(line) for line in f if line.strip()]
    return rows


def solved(r):
    return r["hidden_total"] > 0 and r["hidden_passed"] == r["hidden_total"]


def med(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None


def mean(xs):
    xs = [x for x in xs if x is not None]
    return sum(xs) / len(xs) if xs else None


def fmt(x, nd=1):
    if x is None:
        return "–"
    if isinstance(x, float):
        return ("%." + str(nd) + "f") % x
    return str(x)


def boot_ci(task_deltas, n=10000, seed=7):
    """95% bootstrap interval of the mean per-task difference (tasks resampled)."""
    rng = random.Random(seed)
    ts = list(task_deltas)
    if not ts:
        return (None, None)
    means = sorted(sum(rng.choice(ts) for _ in ts) / len(ts) for _ in range(n))
    return (means[int(0.025 * n)], means[int(0.975 * n)])


def main(paths):
    rows = load(paths)
    out = []
    agents = sorted({r["agent"] for r in rows})
    langs = ["python", "agentlang"]
    tasks = sorted({r["task"] for r in rows})

    out.append("## Summary by agent and language\n")
    out.append("| Agent | Lang | Runs | Solved (all hidden cases) | Mean hidden-case rate | Agentlang green | Median wall s | Median turns | Median input tok | Median output tok | Mean cost $ | Nudged |")
    out.append("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
    for a in agents:
        for l in langs:
            rs = [r for r in rows if r["agent"] == a and r["lang"] == l]
            if not rs:
                continue
            green = sum(1 for r in rs if r.get("agentlang_verdict") == "green") if l == "agentlang" else None
            out.append("| %s | %s | %d | %d (%.0f%%) | %.1f%% | %s | %s | %s | %s | %s | %s | %d |" % (
                a, l, len(rs), sum(map(solved, rs)), 100 * sum(map(solved, rs)) / len(rs),
                100 * mean([r["hidden_rate"] for r in rs]),
                "–" if green is None else "%d/%d" % (green, len(rs)),
                fmt(med([r["wall_s"] for r in rs])), fmt(med([r.get("turns") for r in rs]), 0),
                fmt(med([r.get("input_tokens") for r in rs]), 0), fmt(med([r.get("output_tokens") for r in rs]), 0),
                fmt(mean([r.get("cost_usd") for r in rs]), 3), sum(1 for r in rs if r.get("nudged"))))

    out.append("\n## Solve rate per task (solved / runs)\n")
    head = "| Task | " + " | ".join("%s %s" % (a, l) for a in agents for l in langs) + " |"
    out.append(head)
    out.append("|" + " --- |" * (1 + len(agents) * len(langs)))
    for t in tasks:
        cells = []
        for a in agents:
            for l in langs:
                rs = [r for r in rows if r["task"] == t and r["agent"] == a and r["lang"] == l]
                cells.append("%d/%d" % (sum(map(solved, rs)), len(rs)) if rs else "–")
        out.append("| %s | %s |" % (t, " | ".join(cells)))

    out.append("\n## Paired comparison: Agentlang minus Python, per task, then averaged\n")
    out.append("Each task gets the difference in solve rate and in mean hidden-case rate; the interval resamples tasks (95% bootstrap).\n")
    out.append("| Agent | Δ solve rate | 95% CI | Δ hidden-case rate | 95% CI | Median wall ratio (Agentlang/Python) | Median tokens ratio |")
    out.append("| --- | --- | --- | --- | --- | --- | --- |")
    for a in agents:
        ds, dh, wr, tr = [], [], [], []
        for t in tasks:
            py = [r for r in rows if r["task"] == t and r["agent"] == a and r["lang"] == "python"]
            pl = [r for r in rows if r["task"] == t and r["agent"] == a and r["lang"] == "agentlang"]
            if not py or not pl:
                continue
            ds.append(mean([solved(r) for r in pl]) - mean([solved(r) for r in py]))
            dh.append(mean([r["hidden_rate"] for r in pl]) - mean([r["hidden_rate"] for r in py]))
            wp, wy = med([r["wall_s"] for r in pl]), med([r["wall_s"] for r in py])
            if wp and wy:
                wr.append(wp / wy)
            tp, ty = med([r.get("input_tokens") for r in pl]), med([r.get("input_tokens") for r in py])
            if tp and ty:
                tr.append(tp / ty)
        if not ds:
            continue
        lo, hi = boot_ci(ds)
        lo2, hi2 = boot_ci(dh)
        out.append("| %s | %+.1f pts | [%+.1f, %+.1f] | %+.1f pts | [%+.1f, %+.1f] | %.2f× | %.2f× |" % (
            a, 100 * mean(ds), 100 * lo, 100 * hi, 100 * mean(dh), 100 * lo2, 100 * hi2, med(wr) or 0, med(tr) or 0))

    out.append("\n## By task kind\n")
    out.append("| Agent | Kind | Python solved | Agentlang solved |")
    out.append("| --- | --- | --- | --- |")
    kinds = sorted({r.get("kind") or "?" for r in rows})
    for a in agents:
        for k in kinds:
            cell = []
            for l in langs:
                rs = [r for r in rows if r["agent"] == a and r["lang"] == l and (r.get("kind") or "?") == k]
                cell.append("%d/%d" % (sum(map(solved, rs)), len(rs)) if rs else "–")
            out.append("| %s | %s | %s | %s |" % (a, k, cell[0], cell[1]))

    out.append("\n## Unsolved runs\n")
    out.append("| Run | Hidden | Status | Agentlang verdict / codes | Failure reasons |")
    out.append("| --- | --- | --- | --- | --- |")
    for r in sorted(rows, key=lambda r: (r["agent"], r["task"], r["lang"], r["rep"])):
        if solved(r):
            continue
        codes = collections.Counter(r.get("agentlang_codes") or [])
        pv = ("%s %s" % (r.get("agentlang_verdict"), ", ".join("%s×%d" % kv for kv in codes.most_common(4)))) if r["lang"] == "agentlang" else "–"
        out.append("| %s %s %s r%d | %d/%d | %s%s | %s | %s |" % (
            r["agent"], r["task"], r["lang"], r["rep"], r["hidden_passed"], r["hidden_total"], r["status"],
            " (nudged)" if r.get("nudged") else "", pv, "; ".join(r.get("failure_reasons") or [])[:120]))
    print("\n".join(out))


if __name__ == "__main__":
    main(sys.argv[1:])
