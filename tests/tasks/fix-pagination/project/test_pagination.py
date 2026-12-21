import unittest
from pagination import page_items, page_count


class PaginationTest(unittest.TestCase):
    def test_first_page(self):
        self.assertEqual(page_items(list(range(25)), 1), list(range(10)))

    def test_last_page(self):
        self.assertEqual(page_items(list(range(25)), 3), [20, 21, 22, 23, 24])

    def test_page_count(self):
        self.assertEqual(page_count(25), 3)
        self.assertEqual(page_count(20), 2)
        self.assertEqual(page_count(0), 0)


if __name__ == "__main__":
    unittest.main()
