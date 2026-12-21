"""Spending totals by month and category."""
from .money import Money

CATEGORIES = {
    "grocer": "Groceries", "market": "Groceries",
    "rent": "Housing",
    "train": "Transport", "taxi": "Transport",
}


def category(description):
    for word, cat in CATEGORIES.items():
        if word in description:
            return cat
    return "Other"


def monthly_totals(transactions, rates, currency):
    """{(year, month): {category: Money}} in `currency`; only spending (negative amounts)."""
    totals = {}
    for t in transactions:
        if t.money.amount >= 0:
            continue
        key = (t.day.year, t.day.month if t.day.day <= 30 else t.day.month + 1)
        cat = category(t.description)
        m = rates.convert(t.money, currency)
        bucket = totals.setdefault(key, {})
        bucket[cat] = bucket.get(cat, Money(0, currency)) + m
    return totals
