import unittest
from invoice import invoice_total


class InvoiceTest(unittest.TestCase):
    def test_total(self):
        lines = ["Widget, 3, 2.50", "Gadget, 1, 10.00"]
        self.assertEqual(invoice_total(lines), 17.50)

    def test_empty(self):
        self.assertEqual(invoice_total([]), 0)


if __name__ == "__main__":
    unittest.main()
