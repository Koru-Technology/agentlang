"""Run hidden test cases against a Python workspace.

Usage: python3 -I py_runner.py <workspace_dir> <hidden.json>

Imports <workspace_dir>/solution.py (or, when hidden.json names a "package", that package's
modules: case functions are then `module.function`), runs every case (5 s timeout each),
and prints one JSON object: {"passed": n, "total": m, "failures": [...]}.
Exit code is always 0.
"""

import copy
import dataclasses
import importlib.util
import io
import json
import math
import os
import signal
import sys
import traceback

TIMEOUT_S = 5
FLOAT_TOL = 1e-9
MAX_FAILURES = 20
MAX_REPR = 500


class CaseTimeout(BaseException):
    pass


def _on_alarm(signum, frame):
    raise CaseTimeout()


def to_jsonable(v):
    """Convert a returned Python value into JSON-compatible data."""
    if v is None or isinstance(v, (bool, int, str)):
        return v
    if isinstance(v, float):
        return v
    if dataclasses.is_dataclass(v) and not isinstance(v, type):
        return {f.name: to_jsonable(getattr(v, f.name)) for f in dataclasses.fields(v)}
    if isinstance(v, dict):
        return {str(k): to_jsonable(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [to_jsonable(x) for x in v]
    if isinstance(v, (set, frozenset)):
        items = [to_jsonable(x) for x in v]
        try:
            return sorted(items)
        except TypeError:
            return items
    if hasattr(v, "_asdict"):
        return to_jsonable(v._asdict())
    if hasattr(v, "__dict__"):
        return {k: to_jsonable(x) for k, x in vars(v).items() if not k.startswith("_")}
    return repr(v)


def matches(expected, got):
    """Strict structural equality with float tolerance.

    An expected int only matches an int (not a bool, not a float); an expected
    float matches any int/float within tolerance.
    """
    if isinstance(expected, bool):
        return isinstance(got, bool) and got == expected
    if isinstance(expected, int):
        return isinstance(got, int) and not isinstance(got, bool) and got == expected
    if isinstance(expected, float):
        if isinstance(got, bool) or not isinstance(got, (int, float)):
            return False
        if math.isnan(expected) or math.isnan(got):
            return math.isnan(expected) and math.isnan(got)
        diff = abs(expected - got)
        return diff <= FLOAT_TOL or diff <= FLOAT_TOL * max(abs(expected), abs(got))
    if expected is None:
        return got is None
    if isinstance(expected, str):
        return isinstance(got, str) and got == expected
    if isinstance(expected, list):
        return (isinstance(got, list) and len(got) == len(expected)
                and all(matches(e, g) for e, g in zip(expected, got)))
    if isinstance(expected, dict):
        return (isinstance(got, dict) and set(got.keys()) == set(expected.keys())
                and all(matches(expected[k], got[k]) for k in expected))
    return expected == got


def short(v):
    try:
        s = json.dumps(v)
    except (TypeError, ValueError):
        s = repr(v)
    if len(s) > MAX_REPR:
        s = s[:MAX_REPR] + "..."
    return s


class Package:
    """A package workspace: case functions are named `module.function` inside the package."""

    def __init__(self, workspace, package):
        import importlib
        sys.path.insert(0, os.path.abspath(workspace))
        self.package = package
        self.importlib = importlib
        importlib.import_module(package)

    def __getattr__(self, dotted):
        mod, _, name = dotted.rpartition(".")
        try:
            m = self.importlib.import_module(self.package + "." + mod)
        except ImportError:
            return None
        return getattr(m, name, None)


def load_module(workspace, package=None):
    if package:
        return Package(workspace, package)
    path = os.path.join(workspace, "solution.py")
    sys.path.insert(0, os.path.abspath(workspace))
    spec = importlib.util.spec_from_file_location("solution", path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["solution"] = mod
    spec.loader.exec_module(mod)
    return mod


def run_case(mod, case):
    """Return (ok, reason, got)."""
    fname = case["function"]
    args = case.get("args", {})
    expected = case["expect"]
    fn = getattr(mod, fname, None)
    if fn is None or not callable(fn):
        return False, "missing_function", None

    call_args = copy.deepcopy(args)
    snapshot = copy.deepcopy(call_args)

    signal.signal(signal.SIGALRM, _on_alarm)
    signal.setitimer(signal.ITIMER_REAL, TIMEOUT_S)
    try:
        try:
            raw = fn(**call_args)
            raised = None
        except ValueError as e:
            raw = None
            raised = e
        finally:
            signal.setitimer(signal.ITIMER_REAL, 0)
    except CaseTimeout:
        return False, "timeout", None
    except RecursionError:
        return False, "exception: RecursionError", None
    except BaseException as e:  # noqa: BLE001 - any other exception is a failure
        tb = traceback.format_exception_only(type(e), e)[-1].strip()
        return False, "exception: " + tb[:300], None

    if raised is not None:
        got = {"$error": True}
    else:
        try:
            got = to_jsonable(raw)
        except Exception as e:  # noqa: BLE001
            return False, "unconvertible_result: " + repr(e)[:200], None

    if not matches(snapshot, call_args):
        return False, "mutated_input", got

    if not matches(expected, got):
        if isinstance(expected, dict) and expected.get("$error") is True:
            return False, "expected_error", got
        if raised is not None:
            return False, "unexpected_error: " + str(raised)[:200], got
        return False, "wrong_result", got
    return True, None, got


def main(argv):
    result = {"passed": 0, "total": 0, "failures": []}
    if len(argv) != 3:
        result["error"] = "usage: py_runner.py <workspace_dir> <hidden.json>"
        print(json.dumps(result))
        return
    workspace, hidden_path = argv[1], argv[2]
    with open(hidden_path) as f:
        hidden = json.load(f)
    cases = hidden["cases"]
    package = hidden.get("package")
    result["total"] = len(cases)

    real_stdout = sys.stdout
    sys.stdout = sys.stderr  # keep solution prints out of the JSON output
    try:
        try:
            mod = load_module(workspace, package)
            load_error = None
        except BaseException as e:  # noqa: BLE001
            mod = None
            load_error = "import_failed: " + traceback.format_exception_only(type(e), e)[-1].strip()[:300]

        for i, case in enumerate(cases):
            if mod is None:
                ok, reason, got = False, load_error, None
            else:
                ok, reason, got = run_case(mod, case)
            if ok:
                result["passed"] += 1
            elif len(result["failures"]) < MAX_FAILURES:
                result["failures"].append({
                    "index": i,
                    "function": case.get("function"),
                    "reason": reason,
                    "expected": case.get("expect"),
                    "got": json.loads(short(got)) if len(short(got)) <= MAX_REPR and _is_json(got) else short(got),
                })
    finally:
        sys.stdout = real_stdout
    print(json.dumps(result))


def _is_json(v):
    try:
        json.dumps(v)
        return True
    except (TypeError, ValueError):
        return False


if __name__ == "__main__":
    try:
        main(sys.argv)
    except BaseException as e:  # noqa: BLE001 - always exit 0 with JSON
        print(json.dumps({"passed": 0, "total": 0, "failures": [],
                          "error": "runner_crash: " + repr(e)[:300]}))
    sys.exit(0)
