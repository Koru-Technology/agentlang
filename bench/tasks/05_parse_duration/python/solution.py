def parse_duration(text: str) -> int:
    """Parse a duration like '1h30m' into seconds. Raises ValueError if malformed."""
    raise NotImplementedError


def format_duration(seconds: int) -> str:
    """Format seconds canonically, e.g. 5400 -> '1h30m', 0 -> '0s'.
    Raises ValueError if seconds is negative."""
    raise NotImplementedError
