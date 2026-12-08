UNITS = ["h", "m", "s"]
UNIT_SECONDS = {"h": 3600, "m": 60, "s": 1}
DIGITS = "0123456789"


def parse_duration(text: str) -> int:
    """Parse a duration like '1h30m' into seconds. Raises ValueError if malformed."""
    s = text.strip()
    if s == "":
        raise ValueError("empty duration")
    total = 0
    digits = ""
    next_unit = 0  # index into UNITS of the earliest unit still allowed
    for ch in s:
        if ch in DIGITS:
            digits += ch
        elif ch in UNIT_SECONDS:
            if digits == "":
                raise ValueError("unit without a number")
            idx = UNITS.index(ch)
            if idx < next_unit:
                raise ValueError("unit repeated or out of order")
            total += int(digits) * UNIT_SECONDS[ch]
            digits = ""
            next_unit = idx + 1
        else:
            raise ValueError("unexpected character: " + ch)
    if digits != "":
        raise ValueError("number without a unit")
    return total


def format_duration(seconds: int) -> str:
    """Format seconds canonically, e.g. 5400 -> '1h30m', 0 -> '0s'.
    Raises ValueError if seconds is negative."""
    if seconds < 0:
        raise ValueError("negative duration")
    if seconds == 0:
        return "0s"
    h = seconds // 3600
    m = (seconds % 3600) // 60
    s = seconds % 60
    out = ""
    if h > 0:
        out += str(h) + "h"
    if m > 0:
        out += str(m) + "m"
    if s > 0:
        out += str(s) + "s"
    return out
