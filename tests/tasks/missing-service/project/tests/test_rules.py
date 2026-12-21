import unittest
from datetime import datetime

from reminders import rules
from reminders.config import settings


class QuietHoursTests(unittest.TestCase):
    def test_late_evening_is_quiet(self):
        self.assertTrue(rules.in_quiet_hours(datetime(2026, 3, 1, 23, 30), settings()))

    def test_midday_is_not_quiet(self):
        self.assertFalse(rules.in_quiet_hours(datetime(2026, 3, 1, 12, 0), settings()))


if __name__ == "__main__":
    unittest.main()
