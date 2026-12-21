# Held-out checks: run only when grading, never shown to swper. Same rules, other numbers.
import unittest
from pagination import page_items, page_count


class Heldout(unittest.TestCase):
    def test_other_page_size(self):
        self.assertEqual(page_items(list(range(10)), 2, per_page=4), [4, 5, 6, 7])

    def test_partial_last_page_count(self):
        self.assertEqual(page_count(21, per_page=7), 3)
        self.assertEqual(page_count(22, per_page=7), 4)
        self.assertEqual(page_count(1), 1)

    def test_past_the_end_is_empty(self):
        self.assertEqual(page_items(list(range(5)), 3), [])


if __name__ == "__main__":
    unittest.main()
