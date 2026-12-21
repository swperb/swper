"""Bank exports: date,description,amount,currency (a header line first)."""
from datetime import date
from .money import Money


class Transaction:
    def __init__(self, day, description, money):
        self.day, self.description, self.money = day, description, money

    def __repr__(self):
        return f"Transaction({self.day}, {self.description!r}, {self.money!r})"


def parse_csv(text):
    out = []
    for line in text.strip().splitlines()[1:]:
        d, desc, amount, cur = line.split(",")
        y, m, dd = d.split("-")
        out.append(Transaction(date(int(y), int(m), int(dd)), desc, Money(amount, cur)))
    return out
