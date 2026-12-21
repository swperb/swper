"""Exchange rates. A rate (A, B) means 1 A = rate B."""
from .money import Money


class Rates:
    def __init__(self, table):
        self.table = dict(table)

    def convert(self, money, to):
        if money.currency == to:
            return money
        rate = self.table[(money.currency, to)]
        return Money(money.amount * rate, to)
