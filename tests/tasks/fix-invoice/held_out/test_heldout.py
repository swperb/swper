# Held-out checks: run only when grading, never shown to swper. Same rules, other numbers.
import unittest
from invoice import invoice_total


class Heldout(unittest.TestCase):
    def test_many_lines(self):
        self.assertAlmostEqual(invoice_total(["A, 10, 0.10", "B, 2, 0.35", "C, 0, 99.99"]), 1.70)

    def test_spaces_around_numbers(self):
        self.assertAlmostEqual(invoice_total(["Bolt,  4 ,  1.25 "]), 5.00)


if __name__ == "__main__":
    unittest.main()
