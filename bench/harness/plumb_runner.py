"""Run hidden benchmark cases against a Plumb workspace.

Usage: python3 -I plumb_runner.py <workspace_dir> <hidden.json> [plumb_binary]

Calls functions of module `app.solution` (or of the modules of the "package" hidden.json names) through `plumb eval --cases` and compares the JSON
results exactly like py_runner.py (same output schema). Also records the final `plumb check`
verdict of the workspace, since a Plumb change counts as done only with a green verdict.
"""
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_PLUMB = os.path.join(HERE, "..", "..", "target", "release", "plumb")
MAX_FAILURES = 20


def load_matches():
    import importlib.util
    spec = importlib.util.spec_from_file_location("py_runner", os.path.join(HERE, "py_runner.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.matches


def normalize(v):
    """Plumb encodes an err Result as {"$error": true, "detail": ...}; compare on $error only."""
    if isinstance(v, dict):
        if v.get("$error") is True:
            return {"$error": True}
        return {k: normalize(x) for k, x in v.items()}
    if isinstance(v, list):
        return [normalize(x) for x in v]
    return v


def main(argv):
    matches = load_matches()
    workspace, hidden = argv[1], argv[2]
    plumb = argv[3] if len(argv) > 3 else DEFAULT_PLUMB
    with open(hidden) as f:
        hj = json.load(f)
    cases = hj["cases"]
    module = hj.get("package") or "app.solution"
    result = {"passed": 0, "total": len(cases), "failures": []}
    try:
        p = subprocess.run([plumb, "eval", workspace, "--cases", hidden, "--module", module],
                           capture_output=True, text=True, timeout=300)
        out = json.loads(p.stdout)
    except subprocess.TimeoutExpired:
        out = {"compile_error": "timeout running cases"}
    except ValueError:
        out = {"compile_error": "bad output: " + p.stdout[:300] + p.stderr[:300]}
    if "results" not in out:
        reason = "compile_error: " + json.dumps(out)[:400]
        result["failures"] = [{"index": 0, "function": None, "reason": reason}]
    else:
        by_index = {r["index"]: r for r in out["results"]}
        for i, case in enumerate(cases):
            r = by_index.get(i, {"runtime_error": "missing"})
            expected = case.get("expect")
            if "runtime_error" in r:
                ok, reason, got = False, "runtime_error: " + r["runtime_error"][:300], None
            else:
                got = normalize(r["value"])
                ok = matches(expected, got)
                reason = None if ok else ("expected_error" if isinstance(expected, dict) and expected.get("$error") else "wrong_result")
            if ok:
                result["passed"] += 1
            elif len(result["failures"]) < MAX_FAILURES:
                result["failures"].append({"index": i, "function": case.get("function"), "reason": reason,
                                           "expected": expected, "got": got})
    try:
        c = subprocess.run([plumb, "check", workspace, "--json"], capture_output=True, text=True, timeout=120)
        v = json.loads(c.stdout)["verdict"]
        result["plumb_verdict"] = v.get("verdict")
        result["plumb_errors"] = v.get("errors")
        result["plumb_codes"] = sorted({d["code"] for d in json.loads(c.stdout).get("diagnostics", [])})
    except Exception as e:  # noqa: BLE001
        result["plumb_verdict"] = "unknown: " + str(e)[:100]
    print(json.dumps(result))


if __name__ == "__main__":
    main(sys.argv)
