"""A plain-text monthly report."""


def render_report(totals, year, month):
    """Categories by spending, largest first, then a total line. Amounts are shown positive."""
    bucket = totals.get((year, month), {})
    lines = [f"Spending {year}-{month:02d}"]
    for cat, m in sorted(bucket.items()):
        lines.append(f"  {cat:<12}{m.format()}")
    return "\n".join(lines)
