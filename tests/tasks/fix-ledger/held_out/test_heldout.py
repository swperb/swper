import unittest
from decimal import Decimal
from ledger import Money, Rates, parse_csv, monthly_totals, render_report

class Heldout(unittest.TestCase):
    def test_report_in_euros(self):
        csv = 'date,description,amount,currency\n2026-01-05,Corner grocer,-10.00,EUR\n'
        t = monthly_totals(parse_csv(csv), Rates({}), "EUR")
        self.assertIn("10.00 EUR", render_report(t, 2026, 1))
    def test_escaped_quote(self):
        t = parse_csv('date,description,amount,currency\n2026-01-05,"The ""Big"" market",-1.00,USD\n')
        self.assertEqual(t[0].description, 'The "Big" market')
    def test_bad_day_says_which(self):
        with self.assertRaises(ValueError) as cm:
            parse_csv("date,description,amount,currency\n2026-02-30,x,1,USD\n")
        self.assertIn("line 2", str(cm.exception))
    def test_bad_amount_says_which(self):
        with self.assertRaises(ValueError) as cm:
            parse_csv("date,description,amount,currency\n2026-02-03,x,abc,USD\n")
        self.assertIn("line 2", str(cm.exception))
    def test_via_usd_with_inverse_legs(self):
        r = Rates({("USD", "EUR"): Decimal("0.5"), ("GBP", "USD"): Decimal("2")})
        self.assertEqual(r.convert(Money("1", "EUR"), "GBP"), Money("1.00", "GBP"))
    def test_crlf_export(self):
        self.assertEqual(len(parse_csv("date,description,amount,currency\r\n2026-01-05,x,-1.00,USD\r\n")), 1)

if __name__ == "__main__": unittest.main()
