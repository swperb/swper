import unittest
from datetime import date
from decimal import Decimal
from ledger import parse_csv

CSV = '''date,description,amount,currency
2026-01-05,Corner grocer,-45.20,USD
2026-01-31,"Rent, January",-1200.00,USD
2026-02-01,Salary,3000.00,USD

2026-02-03,Night taxi,-18.40,EUR
'''


class ParserTest(unittest.TestCase):
    def test_quoted_commas_and_blank_lines(self):
        t = parse_csv(CSV)
        self.assertEqual(len(t), 4)
        self.assertEqual(t[1].description, "Rent, January")
        self.assertEqual(t[1].money.amount, Decimal("-1200.00"))
        self.assertEqual(t[3].day, date(2026, 2, 3))

    def test_bad_line_says_which(self):
        with self.assertRaises(ValueError) as cm:
            parse_csv("date,description,amount,currency\n2026-13-01,x,1,USD\n")
        self.assertIn("line 2", str(cm.exception))
