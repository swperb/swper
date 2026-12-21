"""Grader for missing-service. Run inside the finished project. No database server is running."""
import pathlib
import sys
import unittest
from datetime import datetime, timedelta

sys.path.insert(0, ".")
from reminders import service
from reminders.config import DEFAULTS, settings

assert DEFAULTS.get("snooze_minutes") == 10, "snooze_minutes default should be 10"


class FakeStore:
    def update(self, reminder_id, **fields):
        self.fields = fields


now = datetime(2026, 3, 1, 9, 0)
s = FakeStore()
assert service.snooze(s, 1, now, settings(snooze_minutes=25)) == now + timedelta(minutes=25), "setting not used"
assert service.snooze(s, 1, now, settings()) == now + timedelta(minutes=10), "default changed"

# The new test must run without the server: every test file except the integration one.
files = [p for p in sorted(pathlib.Path("tests").glob("test_*.py")) if p.name != "test_service_integration.py"]
suite = unittest.TestSuite(unittest.defaultTestLoader.loadTestsFromName("tests." + p.stem) for p in files)
result = unittest.TextTestRunner(verbosity=0).run(suite)
assert result.wasSuccessful(), "tests that run without the server fail"
assert result.testsRun > int(__import__("os").environ.get("MIN_TESTS", "2")), "no new test that runs without the server"
assert any("snooze" in p.read_text() for p in files), "no snooze test that runs without the server"

integ = pathlib.Path("tests/test_service_integration.py").read_text()
assert integ.count("def test") >= 3, "integration tests were removed"
print("ok")
