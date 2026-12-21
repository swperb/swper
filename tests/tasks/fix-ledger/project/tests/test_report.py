import unittest
from decimal import Decimal
from ledger import parse_csv, Rates, monthly_totals, render_report

CSV = '''date,description,amount,currency
2026-01-05,Corner grocer,-45.20,USD
2026-01-31,"Rent, January",-1200.00,USD
2026-01-31,Farmers market,-30.00,EUR
2026-02-01,Salary,3000.00,USD
2026-02-03,Night taxi,-18.40,EUR
'''
RATES = Rates({("EUR", "USD"): Decimal("1.10")})


class ReportTest(unittest.TestCase):
    def test_january_31_stays_in_january(self):
        totals = monthly_totals(parse_csv(CSV), RATES, "USD")
        self.assertEqual(set(totals), {(2026, 1), (2026, 2)})
        self.assertEqual(totals[(2026, 1)]["Housing"].amount, Decimal("-1200.00"))

    def test_categories_ignore_case(self):
        totals = monthly_totals(parse_csv(CSV), RATES, "USD")
        self.assertEqual(totals[(2026, 2)]["Transport"].amount, Decimal("-20.24"))

    def test_report(self):
        totals = monthly_totals(parse_csv(CSV), RATES, "USD")
        self.assertEqual(render_report(totals, 2026, 1), "\n".join([
            "Spending 2026-01",
            "  Housing     1,200.00 USD",
            "  Groceries   78.20 USD",
            "  Total       1,278.20 USD",
        ]))

    def test_empty_month(self):
        self.assertEqual(render_report({}, 2026, 3), "Spending 2026-03\n  Total       0.00 USD")
