"""Ledger: parse 'DATE,ACCOUNT,AMOUNT' lines and compute balances in cents.

An Entry is a dict: {"date": str, "account": str, "cents": int}
"""

from typing import Dict, List, Union

Entry = Dict[str, Union[str, int]]

DIGITS = "0123456789"


def _all_digits(text: str) -> bool:
    if text == "":
        return False
    for ch in text:
        if ch not in DIGITS:
            return False
    return True


def parse_amount(text: str) -> int:
    """Convert a decimal amount like '-12.34' to integer cents.

    Raises ValueError if the text is not a valid amount.
    """
    s = text.strip()
    if s == "":
        raise ValueError("empty amount")
    negative = s.startswith("-")
    if negative:
        s = s[1:]
    if "." in s:
        whole, frac = s.split(".", 1)
        if not _all_digits(frac) or len(frac) > 2:
            raise ValueError("invalid amount: " + text)
        if len(frac) == 1:
            frac += "0"
    else:
        whole, frac = s, "00"
    if not _all_digits(whole):
        raise ValueError("invalid amount: " + text)
    cents = int(whole) * 100 + int(frac)
    return -cents if negative else cents


def format_amount(cents: int) -> str:
    """Format cents as a decimal amount: -1234 -> '-12.34', 5 -> '0.05'."""
    sign = "-" if cents < 0 else ""
    cents = abs(cents)
    rest = cents % 100
    return sign + str(cents // 100) + "." + ("0" if rest < 10 else "") + str(rest)


def parse_entry(line: str) -> Entry:
    """Parse 'DATE,ACCOUNT,AMOUNT'. Raises ValueError if malformed."""
    fields = [f.strip() for f in line.split(",")]
    if len(fields) != 3:
        raise ValueError("expected 3 fields: " + line)
    date, account, amount = fields
    if account == "":
        raise ValueError("missing account: " + line)
    return {"date": date, "account": account, "cents": parse_amount(amount)}


def balances(lines: List[str]) -> Dict[str, int]:
    """Sum of amounts per account. Skips blank lines and '#' comments."""
    totals: Dict[str, int] = {}
    for line in lines:
        stripped = line.strip()
        if stripped == "" or stripped.startswith("#"):
            continue
        entry = parse_entry(line)
        account = entry["account"]
        totals[account] = totals.get(account, 0) + entry["cents"]
    return totals


def balance_report(lines: List[str]) -> List[str]:
    """'ACCOUNT: AMOUNT' lines sorted by account name."""
    totals = balances(lines)
    return [name + ": " + format_amount(totals[name]) for name in sorted(totals.keys())]
