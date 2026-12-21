import unittest
from decimal import Decimal
from ledger import Money


class MoneyTest(unittest.TestCase):
    def test_exact_cents(self):
        # 0.1 + 0.2 must be exactly 0.30, and amounts compare as Decimal
        self.assertEqual((Money("0.10", "usd") + Money("0.20", "USD")).amount, Decimal("0.30"))

    def test_rounds_half_up(self):
        self.assertEqual(Money("2.675", "USD").amount, Decimal("2.68"))

    def test_format(self):
        self.assertEqual(Money("-1234.5", "EUR").format(), "-1,234.50 EUR")

    def test_currency_mismatch(self):
        with self.assertRaises(ValueError):
            Money("1", "USD") + Money("1", "EUR")
