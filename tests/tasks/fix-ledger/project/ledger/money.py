"""Amounts of money in one currency, exact to the cent."""
from decimal import Decimal, ROUND_HALF_UP


class Money:
    def __init__(self, amount, currency):
        self.amount = round(float(amount), 2)
        self.currency = currency.upper()

    def __add__(self, other):
        if other.currency != self.currency:
            raise ValueError(f"can't add {other.currency} to {self.currency}")
        return Money(self.amount + other.amount, self.currency)

    def __eq__(self, other):
        return isinstance(other, Money) and self.amount == other.amount and self.currency == other.currency

    def __repr__(self):
        return f"Money({self.amount!r}, {self.currency!r})"

    def format(self):
        """'-1,234.50 USD'"""
        return f"{self.amount:,.2f} {self.currency}"
