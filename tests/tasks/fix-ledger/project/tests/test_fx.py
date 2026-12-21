import unittest
from decimal import Decimal
from ledger import Money, Rates


class FxTest(unittest.TestCase):
    rates = Rates({("EUR", "USD"): Decimal("1.10"), ("USD", "GBP"): Decimal("0.80")})

    def test_direct(self):
        self.assertEqual(self.rates.convert(Money("10", "EUR"), "USD"), Money("11.00", "USD"))

    def test_inverse(self):
        # Only EUR->USD is known: USD->EUR uses its inverse. 11 / 1.10 = 10.00
        self.assertEqual(self.rates.convert(Money("11", "USD"), "EUR"), Money("10.00", "EUR"))

    def test_via_usd(self):
        # EUR->GBP isn't known: go through USD. 10 EUR = 11 USD = 8.80 GBP
        self.assertEqual(self.rates.convert(Money("10", "EUR"), "GBP"), Money("8.80", "GBP"))

    def test_unknown(self):
        with self.assertRaises(KeyError):
            self.rates.convert(Money("1", "JPY"), "USD")
