#!/usr/bin/env python3
"""Builds the big-repo-feature project in the current folder: a made-up weather-station tool with
~350 files, three modules of ~3,000 lines each (too big to read whole in a 32K context), and a
feature that has to be threaded through four files. Generic, written for swper's evals.
Run by tests/run_evals.cjs through task.json "setup"; never shipped with the app."""
import os, random, subprocess

random.seed(11)
WORDS = ["wind", "rain", "gust", "dew", "cloud", "pressure", "humidity", "sun", "snow", "storm", "fog", "hail"]
VERBS = ["average", "smooth", "peak", "trend", "spread", "median", "total", "delta"]

def w(path, text):
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    with open(path, "w") as f: f.write(text)

def git(*a):
    env = dict(os.environ, GIT_AUTHOR_DATE="2026-04-02T09:00:00", GIT_COMMITTER_DATE="2026-04-02T09:00:00",
               GIT_AUTHOR_NAME="Ana Ruiz", GIT_AUTHOR_EMAIL="ana@example.com",
               GIT_COMMITTER_NAME="Ana Ruiz", GIT_COMMITTER_EMAIL="ana@example.com")
    subprocess.run(["git", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false", *a],
                   check=True, env=env, stdout=subprocess.DEVNULL)

def filler(n, prefix):
    """n small, plausible helper functions."""
    out = []
    for i in range(n):
        a, v = random.choice(WORDS), random.choice(VERBS)
        k = random.randint(2, 9)
        out.append(
            f"def {prefix}_{v}_{a}_{i}(readings, window={k}):\n"
            f"    \"\"\"Return the {v} of {a} over the last {k} readings.\"\"\"\n"
            f"    values = [r.get('{a}', 0.0) for r in readings[-window:]]\n"
            f"    if not values:\n"
            f"        return 0.0\n"
            f"    return round(sum(values) / len(values) * {k / 10:.1f}, 3)\n")
    return "\n\n".join(out)

# --- the four files the feature touches -------------------------------------------------------

DEFAULTS = '''"""Default settings for the station tool. Values here can be overridden from the command line."""

DEFAULTS = {
    "units": "metric",
    "storm_gust_kmh": 75.0,
    "heat_warning_c": 35.0,
    "fog_visibility_m": 200.0,
    "report_title": "Station report",
}


def settings(**overrides):
    """Defaults with any given overrides applied."""
    s = dict(DEFAULTS)
    s.update({k: v for k, v in overrides.items() if v is not None})
    return s
'''

ANALYSIS_ALERTS = '''

# ---- alerts --------------------------------------------------------------------------------

def storm_alert(reading, settings):
    """True when a gust reaches the storm level."""
    return reading.get("gust", 0.0) >= settings["storm_gust_kmh"]


def heat_alert(reading, settings):
    """True when the temperature reaches the heat warning level."""
    return reading.get("temp", 0.0) >= settings["heat_warning_c"]


def frost_alert(reading, settings):
    """True when frost is likely: the temperature is at or below freezing."""
    return reading.get("temp", 99.0) <= 0.0


def alerts_for(reading, settings):
    """Names of the alerts that fire for one reading."""
    names = []
    if storm_alert(reading, settings):
        names.append("storm")
    if heat_alert(reading, settings):
        names.append("heat")
    if frost_alert(reading, settings):
        names.append("frost")
    return names

'''

REPORT_CORE = '''

# ---- the report ----------------------------------------------------------------------------

from weather import analysis


def alert_line(reading, settings):
    names = analysis.alerts_for(reading, settings)
    if not names:
        return None
    return f"{reading['time']}  {', '.join(n.upper() + ' WARNING' for n in names)}  ({reading['temp']:.1f} C)"


def build_report(readings, settings):
    lines = [settings["report_title"], "=" * len(settings["report_title"])]
    for r in readings:
        line = alert_line(r, settings)
        if line:
            lines.append(line)
    if len(lines) == 2:
        lines.append("No warnings.")
    return "\\n".join(lines)

'''

CLI = '''"""Command line: python3 cli.py [options] readings.csv"""
import argparse
import csv
import sys

from config.defaults import settings
from weather.report import build_report


def load(path):
    with open(path, newline="") as f:
        return [{"time": row["time"], "temp": float(row["temp"]), "gust": float(row["gust"])} for row in csv.DictReader(f)]


def main(argv=None):
    p = argparse.ArgumentParser(description="Print warnings for a day of station readings.")
    p.add_argument("readings")
    p.add_argument("--storm-gust", type=float, dest="storm_gust_kmh", help="gust (km/h) that counts as a storm")
    p.add_argument("--heat-warning", type=float, dest="heat_warning_c", help="temperature (C) for a heat warning")
    p.add_argument("--title", dest="report_title")
    a = p.parse_args(argv)
    s = settings(storm_gust_kmh=a.storm_gust_kmh, heat_warning_c=a.heat_warning_c, report_title=a.report_title)
    print(build_report(load(a.readings), s))


if __name__ == "__main__":
    sys.exit(main())
'''

TESTS = '''import unittest

from config.defaults import settings
from weather import analysis
from weather.report import build_report


class AlertTests(unittest.TestCase):
    def test_storm(self):
        self.assertTrue(analysis.storm_alert({"gust": 80.0}, settings()))
        self.assertFalse(analysis.storm_alert({"gust": 40.0}, settings()))

    def test_heat(self):
        self.assertTrue(analysis.heat_alert({"temp": 36.0}, settings()))

    def test_frost_at_freezing(self):
        self.assertTrue(analysis.frost_alert({"temp": 0.0}, settings()))
        self.assertFalse(analysis.frost_alert({"temp": 1.5}, settings()))

    def test_report_without_warnings(self):
        out = build_report([{"time": "08:00", "temp": 12.0, "gust": 10.0}], settings())
        self.assertIn("No warnings.", out)


if __name__ == "__main__":
    unittest.main()
'''

SAMPLE = "time,temp,gust\n05:00,1.5,12\n06:00,-0.5,20\n12:00,18.0,85\n15:00,36.2,30\n21:00,2.5,8\n"

# --- assemble ---------------------------------------------------------------------------------

def big(header, n_before, middle, n_after, prefix):
    return header + filler(n_before, prefix + "a") + middle + filler(n_after, prefix + "b") + "\n"

w("config/__init__.py", "")
w("config/defaults.py", DEFAULTS)
w("weather/__init__.py", "")
w("weather/analysis.py", big('"""Analysis of station readings: hundreds of small helpers, then the alert rules."""\n\n', 230, ANALYSIS_ALERTS, 200, "an"))
w("weather/report.py", big('"""Text reports for a day of readings."""\n\n', 260, REPORT_CORE, 180, "rp"))
w("weather/history.py", big('"""Long-term history helpers."""\n\n', 450, "\n", 0, "hi"))
w("cli.py", CLI)
w("tests/__init__.py", "")
w("tests/test_alerts.py", TESTS)
w("data/sample.csv", SAMPLE)
w("README.md", "# Station tool\n\nPrints storm, heat and frost warnings for a day of weather-station readings.\n\n"
  "    python3 cli.py data/sample.csv\n\nSettings live in `config/defaults.py`; some can be changed with command-line options.\n")
for i in range(330):
    area = random.choice(["sensors", "calibration", "exports", "plots", "units", "stations", "archive"])
    w(f"weather/{area}/part_{i:03d}.py", f'"""{area} helpers, part {i}."""\n\n' + filler(4, f"{area[:3]}{i}"))
for area in ["sensors", "calibration", "exports", "plots", "units", "stations", "archive"]:
    w(f"weather/{area}/__init__.py", "")

git("init", "-q")
git("add", "-A")
git("commit", "-q", "-m", "Station tool: alerts, reports, history")
