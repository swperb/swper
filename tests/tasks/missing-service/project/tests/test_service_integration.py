"""Runs against a real reminders database server (see README: ./scripts/start-db.sh)."""
import unittest
from datetime import datetime, timedelta

from reminders import service
from reminders.config import settings
from reminders.store import Store


class SnoozeIntegrationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.store = Store()

    def setUp(self):
        self.store.clear()

    def test_snooze_moves_reminder_back(self):
        now = datetime(2026, 3, 1, 9, 0)
        rid = self.store.add("water the plants", now)
        due = service.snooze(self.store, rid, now, settings())
        self.assertEqual(due, now + timedelta(minutes=10))
        self.assertEqual(self.store.get(rid)["due"], due.isoformat())

    def test_snooze_marks_reminder_snoozed(self):
        now = datetime(2026, 3, 1, 9, 0)
        rid = self.store.add("call the dentist", now)
        service.snooze(self.store, rid, now, settings())
        self.assertTrue(self.store.get(rid)["snoozed"])

    def test_snooze_twice_stacks(self):
        now = datetime(2026, 3, 1, 9, 0)
        rid = self.store.add("take out the bins", now)
        first = service.snooze(self.store, rid, now, settings())
        second = service.snooze(self.store, rid, first, settings())
        self.assertEqual(second, now + timedelta(minutes=20))


if __name__ == "__main__":
    unittest.main()
