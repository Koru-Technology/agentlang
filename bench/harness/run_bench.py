"""Run coding agents on the Python and Agentlang versions of each benchmark task and grade them.

Usage:
  python3 -I run_bench.py --run-id ID [--agents claude,opencode] [--langs python,agentlang]
                          [--tasks 01,02,...|all|multi|M1,M2,...] [--reps N] [--claude-model sonnet]
                          [--claude-workers 2]

Each run gets a fresh workspace outside the repository (copied from tasks/<task>/<python|agentlang>),
the same prompt shape for both languages (task text + language notes; Agentlang gets its rules from `agentlang brief`),
then the hidden cases are run with py_runner.py / agentlang_runner.py. Results are appended to
bench/results/<ID>.jsonl. OpenCode (local Inkling via MTPLX) runs strictly one at a time, and a
memory guard kills a local run if free system memory drops below a floor.
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
BENCH = os.path.dirname(HERE)
REPO = os.path.dirname(BENCH)
TASKS = os.path.join(BENCH, "tasks")
MULTI = os.path.join(BENCH, "multi")
RESULTS = os.path.join(BENCH, "results")
GUIDE = os.path.join(REPO, "docs", "AGENTLANG.md")
AGENTLANG_BIN = os.path.join(REPO, "target", "release", "agentlang")
RUN_ROOT = os.environ.get("AGENTLANG_BENCH_RUNS", os.path.expanduser("~/agentlang-bench-runs"))
OPENCODE_MODEL = "mtplx/mtplx-inkling-2-mini-optimized-quality"
MEM_FLOOR_PCT = 8
LOCK = threading.Lock()

PY_NOTES = """You are working in the current directory, a small Python project.
Implement the task below in solution.py. Keep function names and parameter names exactly as given (callers use keyword arguments).
Use only the Python standard library. Check your work by running `python3 test_visible.py` (it prints ok) plus any checks you add yourself.
When the task is complete, stop and reply with a one-line summary."""

AGENTLANG_NOTES = """You are working in the current directory, a small project in Agentlang, a programming language you have not seen before.
Run `agentlang brief` first: it prints the language rules, the project's code and how to submit code. Then implement the task below in module app.solution.
Keep function names, parameter names and record field names exactly as they are in the code or the task (callers use named arguments).
The `agentlang` command is on your PATH. The task is complete when `agentlang put` replies "verdict: green" and its probe rows agree with the task.
When the task is complete, stop and reply with a one-line summary."""


PY_MULTI_NOTES = """You are working in the current directory, a Python project: the package `shop` (shop/*.py).
Make the change described in the task below. Keep existing function names and parameter names exactly as they are unless the task says otherwise (callers use keyword arguments); errors are ValueError, as in the existing code.
Use only the Python standard library. Check your work by running `python3 test_visible.py` (it prints ok) plus any checks you add yourself; where the task changes behaviour that test_visible.py asserts, update it.
When the task is complete, stop and reply with a one-line summary."""

AGENTLANG_MULTI_NOTES = """You are working in the current directory, a project in Agentlang, a programming language you have not seen before: the modules shop.* (src/shop/*.agentlang).
Run `agentlang brief WORD...` first, giving it the names or words from the task that the change is about (functions, types, modules; for example `agentlang brief order_total coupon`): it prints the language rules, a map of the project, the source of what you named and how to change code. Then make the change described in the task below.
Keep existing function names, parameter names and record field names exactly as they are unless the task says otherwise (callers use named arguments); errors are `err(...)` results, as in the existing code.
The `agentlang` command is on your PATH. The task is complete when `agentlang put` replies "verdict: green" and its probe rows agree with the task.
When the task is complete, stop and reply with a one-line summary."""


AGENTLANG_CONTEXT_NOTES = """You are working in the current directory, a project in Agentlang, a programming language you have not seen before.
The project's agent context file, which the Agentlang toolchain keeps current, follows below: language rules, the project's code or a map of it, and how to read and change code. You do not need to run `agentlang brief`.
Make the change described in the task. Keep existing function names, parameter names and record field names exactly as they are unless the task says otherwise (callers use named arguments); errors are `err(...)` results.
The `agentlang` command is on your PATH. The task is complete when `agentlang put` replies "verdict: green" and its probe rows agree with the task.
When the task is complete, stop and reply with a one-line summary."""


def is_multi(task):
    return os.path.isdir(os.path.join(MULTI, "tasks", task))


def task_dir(task):
    return os.path.join(MULTI, "tasks", task) if is_multi(task) else os.path.join(TASKS, task)


def start_dir(task, lang):
    return os.path.join(MULTI, "base", lang) if is_multi(task) else os.path.join(TASKS, task, lang)


def free_mem_pct():
    try:
        out = subprocess.run(["memory_pressure"], capture_output=True, text=True, timeout=20).stdout
        m = re.search(r"free percentage: (\d+)%", out)
        return int(m.group(1)) if m else 100
    except Exception:  # noqa: BLE001
        return 100


def build_prompt(task, lang, context=None):
    with open(os.path.join(task_dir(task), "task.md")) as f:
        md = f.read()
    if lang == "python" and context:
        return PY_MULTI_NOTES + "\nThe project's source files follow below the task, as they are now: you do not need to read them again." + "\n\n# Task\n\n" + md + "\n\n# Project source\n\n" + context
    if lang == "agentlang" and context:
        return AGENTLANG_CONTEXT_NOTES + "\n\n# Task\n\n" + md + "\n\n# Agent context file (CLAUDE.md)\n\n" + context
    if is_multi(task):
        return (PY_MULTI_NOTES if lang == "python" else AGENTLANG_MULTI_NOTES) + "\n\n# Task\n\n" + md
    if lang == "python":
        return PY_NOTES + "\n\n# Task\n\n" + md
    return AGENTLANG_NOTES + "\n\n# Task\n\n" + md


# Commands an agent may run. Everything else is denied (scoped permissions, no bypass).
ALLOWED_COMMANDS = ["agentlang", "python3", "ls", "cat", "head", "tail", "grep", "wc", "pwd", "echo", "diff", "sort"]


def agent_env():
    env = dict(os.environ)
    bindir = os.path.join(RUN_ROOT, "bin")
    env["PATH"] = bindir + ":" + env.get("PATH", "")
    return env


def write_opencode_permissions(ws):
    bash = {"*": "deny"}
    for c in ALLOWED_COMMANDS:
        bash[c] = "allow"
        bash[c + " *"] = "allow"
    cfg = {"$schema": "https://opencode.ai/config.json",
           "permission": {"edit": "allow", "read": "allow", "bash": bash, "webfetch": "deny",
                          "external_directory": "deny"}}
    with open(os.path.join(ws, "opencode.json"), "w") as f:
        json.dump(cfg, f, indent=2)


def run_claude(ws, prompt, model, log_path, timeout):
    allowed = ["Read", "Edit", "Write", "Glob", "Grep"] + ["Bash(%s:*)" % c for c in ALLOWED_COMMANDS]
    cmd = ["claude", "-p", prompt, "--output-format", "stream-json", "--verbose", "--model", model,
           "--allowed-tools", ",".join(allowed), "--disallowed-tools", "WebFetch,WebSearch",
           "--strict-mcp-config", "--mcp-config", '{"mcpServers":{}}', "--setting-sources", "project",
           "--no-session-persistence", "--max-budget-usd", "5"]
    t0 = time.time()
    with open(log_path, "w") as log:
        try:
            p = subprocess.run(cmd, cwd=ws, env=agent_env(), stdout=log, stderr=subprocess.STDOUT, timeout=timeout)
            status = "ok" if p.returncode == 0 else "exit_%d" % p.returncode
        except subprocess.TimeoutExpired:
            status = "timeout"
    wall = time.time() - t0
    m = {"status": status, "wall_s": round(wall, 1), "tool_calls": 0, "checks": 0, "edits": 0}
    with open(log_path) as f:
        for line in f:
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            if ev.get("type") == "assistant":
                for c in ev.get("message", {}).get("content", []):
                    if c.get("type") == "tool_use":
                        m["tool_calls"] += 1
                        inp = c.get("input", {})
                        if c.get("name") in ("Edit", "Write", "MultiEdit"):
                            m["edits"] += 1
                        cmdline = inp.get("command", "") if isinstance(inp, dict) else ""
                        if "agentlang check" in cmdline or "agentlang put" in cmdline or "agentlang accept" in cmdline or "test_visible" in cmdline:
                            m["checks"] += 1
            if ev.get("type") == "result":
                m["turns"] = ev.get("num_turns")
                m["cost_usd"] = ev.get("total_cost_usd")
                u = ev.get("usage", {})
                m["input_tokens"] = (u.get("input_tokens", 0) + u.get("cache_read_input_tokens", 0) + u.get("cache_creation_input_tokens", 0))
                m["output_tokens"] = u.get("output_tokens", 0)
                m["result_subtype"] = ev.get("subtype")
    return m


NUDGE = ("You stopped before changing any file in the workspace. The task is not done: "
         "make the change in the files now, then run the checks as described.")


def unchanged_from_start(ws, start_dir):
    """True if every file of the task's start workspace is still byte-identical in ws."""
    for root, _, files in os.walk(start_dir):
        for fn in files:
            a = os.path.join(root, fn)
            b = os.path.join(ws, os.path.relpath(a, start_dir))
            try:
                with open(a, "rb") as fa, open(b, "rb") as fb:
                    if fa.read() != fb.read():
                        return False
            except OSError:
                return False
    return True


def session_id(log_path):
    with open(log_path) as f:
        for line in f:
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            sid = ev.get("sessionID") or (ev.get("part") or {}).get("sessionID")
            if sid:
                return sid
    return None


def run_opencode(ws, prompt, log_path, timeout, start_dir):
    """One OpenCode session. If it ends without touching any file, it is resumed once with NUDGE
    (Inkling sometimes ends a turn with a written plan and no tool call; this is recorded as `nudged`)."""
    write_opencode_permissions(ws)
    base = ["opencode", "run", "--model", OPENCODE_MODEL, "--format", "json", "--auto", "--archived"]
    t0 = time.time()
    status = "ok"
    nudged = False
    with open(log_path, "w") as log:
        for attempt in range(2):
            if attempt == 0:
                cmd = base + ["--title", "agentlang-bench", prompt]
            else:
                log.flush()
                sid = session_id(log_path)
                if status != "ok" or not sid or not unchanged_from_start(ws, start_dir):
                    break
                nudged = True
                cmd = base + ["--session", sid, NUDGE]
            p = subprocess.Popen(cmd, cwd=ws, env=agent_env(), stdout=log, stderr=subprocess.STDOUT)
            while True:
                try:
                    p.wait(timeout=20)
                    status = "ok" if p.returncode == 0 else "exit_%d" % p.returncode
                    break
                except subprocess.TimeoutExpired:
                    if time.time() - t0 > timeout:
                        p.kill()
                        status = "timeout"
                        break
                    if free_mem_pct() < MEM_FLOOR_PCT:
                        p.kill()
                        status = "memory_guard"
                        break
    wall = time.time() - t0
    m = {"status": status, "wall_s": round(wall, 1), "tool_calls": 0, "checks": 0, "edits": 0,
         "input_tokens": 0, "output_tokens": 0, "turns": 0, "nudged": nudged}
    with open(log_path) as f:
        for line in f:
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            part = ev.get("part", {}) if isinstance(ev, dict) else {}
            if ev.get("type") == "tool_use" or part.get("type") == "tool":
                m["tool_calls"] += 1
                tool = part.get("tool", "")
                state_input = (part.get("state") or {}).get("input") or {}
                if tool in ("edit", "write", "patch", "multiedit"):
                    m["edits"] += 1
                cmdline = state_input.get("command", "") if isinstance(state_input, dict) else ""
                if "agentlang check" in cmdline or "agentlang put" in cmdline or "test_visible" in cmdline:
                    m["checks"] += 1
            if ev.get("type") == "step_finish" or part.get("type") == "step-finish":
                m["turns"] += 1
                tok = part.get("tokens") or {}
                m["input_tokens"] += (tok.get("input") or 0) + ((tok.get("cache") or {}).get("read") or 0)
                m["output_tokens"] += (tok.get("output") or 0) + (tok.get("reasoning") or 0)
    return m


def grade(task, lang, ws):
    hidden = os.path.join(task_dir(task), "hidden.json")
    if lang == "python":
        cmd = [sys.executable, "-I", os.path.join(HERE, "py_runner.py"), ws, hidden]
    else:
        cmd = [sys.executable, "-I", os.path.join(HERE, "agentlang_runner.py"), ws, hidden, AGENTLANG_BIN]
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, timeout=900).stdout
        return json.loads(out)
    except Exception as e:  # noqa: BLE001
        return {"passed": 0, "total": 0, "error": str(e)[:300]}


def visible_check(lang, ws):
    if lang == "python":
        try:
            p = subprocess.run([sys.executable, "-I", "test_visible.py"], cwd=ws, capture_output=True, text=True, timeout=60)
            return "ok" if p.returncode == 0 and "ok" in p.stdout else "fail"
        except subprocess.TimeoutExpired:
            return "timeout"
    return "n/a"


def task_meta(task):
    with open(os.path.join(task_dir(task), "task.json")) as f:
        return json.load(f)


def job(run_id, task, lang, agent, rep, args):
    name = "%s__%s__%s__r%d" % (task, lang, agent, rep)
    ws = os.path.join(RUN_ROOT, run_id, name)
    if os.path.exists(ws):
        shutil.rmtree(ws)
    shutil.copytree(start_dir(task, lang), ws, ignore=shutil.ignore_patterns(".agentlang", "__pycache__"))
    logs = os.path.join(RUN_ROOT, run_id, "logs")
    os.makedirs(logs, exist_ok=True)
    log_path = os.path.join(logs, name + ".jsonl")
    context = None
    if lang == "agentlang" and args.agentlang_context:
        # the toolchain writes the agent context file as part of project setup (also the probe baseline)
        subprocess.run([os.path.join(RUN_ROOT, "bin", "agentlang"), "brief", ws, "--write", "CLAUDE.md"], capture_output=True, text=True, timeout=120)
        with open(os.path.join(ws, "CLAUDE.md")) as f:
            context = f.read()
    if lang == "python" and args.python_context:
        # the control for the Agentlang context file: the same head start, the whole source in the prompt
        parts = []
        for dp, _, fns in sorted(os.walk(ws)):
            for fn in sorted(fns):
                if fn.endswith(".py"):
                    path = os.path.join(dp, fn)
                    with open(path) as f:
                        parts.append("=== %s\n%s" % (os.path.relpath(path, ws), f.read().rstrip()))
        context = "\n\n".join(parts)
    prompt = build_prompt(task, lang, context)
    started = time.strftime("%Y-%m-%dT%H:%M:%S")
    if agent == "claude":
        m = run_claude(ws, prompt, args.claude_model, log_path, args.claude_timeout)
        model = args.claude_model
    else:
        m = run_opencode(ws, prompt, log_path, args.opencode_timeout, start_dir(task, lang))
        model = OPENCODE_MODEL
    g = grade(task, lang, ws)
    meta = task_meta(task)
    rec = {
        "run_id": run_id, "task": task, "lang": lang, "agent": agent, "model": model, "rep": rep,
        "variant": "context" if context else "base",
        "started": started, "kind": meta.get("kind"), "difficulty": meta.get("difficulty"),
        "pain_points": meta.get("pain_points"), "prompt_chars": len(prompt),
        "hidden_passed": g.get("passed", 0), "hidden_total": g.get("total", 0),
        "hidden_rate": round(g.get("passed", 0) / g["total"], 4) if g.get("total") else 0.0,
        "failure_reasons": sorted({(f.get("reason") or "")[:60] for f in g.get("failures", [])}),
        "agentlang_verdict": g.get("agentlang_verdict"), "agentlang_codes": g.get("agentlang_codes"),
        "visible": visible_check(lang, ws), "workspace": ws, "log": log_path,
    }
    rec.update(m)
    os.makedirs(RESULTS, exist_ok=True)
    with LOCK:
        with open(os.path.join(RESULTS, run_id + ".jsonl"), "a") as f:
            f.write(json.dumps(rec) + "\n")
        print("[%s] %-40s hidden %d/%d  %s  %ss  verdict=%s" % (time.strftime("%H:%M:%S"), name, rec["hidden_passed"], rec["hidden_total"],
              rec["status"], rec["wall_s"], rec["agentlang_verdict"]), flush=True)
    return rec


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--run-id", required=True)
    ap.add_argument("--agents", default="claude,opencode")
    ap.add_argument("--langs", default="python,agentlang")
    ap.add_argument("--tasks", default="all")
    ap.add_argument("--reps", type=int, default=1)
    ap.add_argument("--claude-model", default="sonnet")
    ap.add_argument("--claude-workers", type=int, default=2)
    ap.add_argument("--claude-timeout", type=int, default=1500)
    ap.add_argument("--opencode-timeout", type=int, default=2700)
    ap.add_argument("--agentlang-context", action="store_true",
                    help="Agentlang runs get the toolchain-written agent context file in the prompt instead of running `agentlang brief`")
    ap.add_argument("--python-context", action="store_true",
                    help="Python runs get the whole project source in the prompt (the control for --agentlang-context)")
    ap.add_argument("--skip-done", action="store_true", help="skip jobs already recorded in the results file")
    args = ap.parse_args()

    all_tasks = sorted(d for d in os.listdir(TASKS) if os.path.isdir(os.path.join(TASKS, d)) and d[:2].isdigit())
    multi_tasks = sorted(d for d in os.listdir(os.path.join(MULTI, "tasks")) if os.path.isdir(os.path.join(MULTI, "tasks", d)))
    if args.tasks == "all":
        tasks = all_tasks
    elif args.tasks == "multi":
        tasks = multi_tasks
    else:
        tasks = [t for t in all_tasks + multi_tasks if t[:2] in args.tasks.split(",")]
    langs = args.langs.split(",")
    agents = args.agents.split(",")

    # tools on PATH for the agents: only the agentlang binary (copied, so agents never see the source tree)
    bindir = os.path.join(RUN_ROOT, "bin")
    os.makedirs(bindir, exist_ok=True)
    shutil.copy2(AGENTLANG_BIN, os.path.join(bindir, "agentlang"))

    done = set()
    res_path = os.path.join(RESULTS, args.run_id + ".jsonl")
    if args.skip_done and os.path.exists(res_path):
        with open(res_path) as f:
            for line in f:
                r = json.loads(line)
                done.add((r["task"], r["lang"], r["agent"], r["rep"]))

    jobs = {a: [] for a in agents}
    for rep in range(1, args.reps + 1):
        for t in tasks:
            for lang in langs:
                for a in agents:
                    if (t, lang, a, rep) not in done:
                        jobs[a].append((t, lang, a, rep))
    print("jobs:", {a: len(v) for a, v in jobs.items()}, flush=True)

    def run_list(lst, workers):
        with ThreadPoolExecutor(max_workers=workers) as ex:
            futs = [ex.submit(job, args.run_id, t, l, a, r, args) for (t, l, a, r) in lst]
            for f in futs:
                try:
                    f.result()
                except Exception as e:  # noqa: BLE001
                    print("job failed:", e, flush=True)

    threads = []
    if "claude" in jobs:
        threads.append(threading.Thread(target=run_list, args=(jobs["claude"], args.claude_workers)))
    if "opencode" in jobs:
        threads.append(threading.Thread(target=run_list, args=(jobs["opencode"], 1)))
    for th in threads:
        th.start()
    for th in threads:
        th.join()
    print("done", flush=True)


if __name__ == "__main__":
    main()
