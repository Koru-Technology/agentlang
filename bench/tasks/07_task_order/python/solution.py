from typing import Dict, List


def order_tasks(deps: Dict[str, List[str]]) -> List[str]:
    """Dependency order of all tasks; ties broken by smallest name.
    Raises ValueError on unknown dependencies or cycles."""
    raise NotImplementedError


def blocked_by(deps: Dict[str, List[str]], task: str) -> List[str]:
    """Sorted names of all tasks that transitively depend on task (excluding task).
    Raises ValueError if task is not in deps."""
    raise NotImplementedError
