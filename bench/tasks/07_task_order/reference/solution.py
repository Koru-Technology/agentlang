from typing import Dict, List


def order_tasks(deps: Dict[str, List[str]]) -> List[str]:
    """Dependency order of all tasks; ties broken by smallest name.
    Raises ValueError on unknown dependencies or cycles."""
    remaining: Dict[str, set] = {}
    for task, needs in deps.items():
        for d in needs:
            if d not in deps:
                raise ValueError("unknown dependency: " + d)
        remaining[task] = set(needs)
    order: List[str] = []
    placed = set()
    while len(order) < len(deps):
        ready = sorted(t for t in deps if t not in placed and not remaining[t])
        if not ready:
            raise ValueError("dependency cycle")
        nxt = ready[0]
        order.append(nxt)
        placed.add(nxt)
        for t in remaining:
            remaining[t].discard(nxt)
    return order


def blocked_by(deps: Dict[str, List[str]], task: str) -> List[str]:
    """Sorted names of all tasks that transitively depend on task (excluding task).
    Raises ValueError if task is not in deps."""
    if task not in deps:
        raise ValueError("unknown task: " + task)
    found = set()
    frontier = [task]
    while frontier:
        current = frontier.pop()
        for t, needs in deps.items():
            if current in needs and t not in found and t != task:
                found.add(t)
                frontier.append(t)
    return sorted(found)
