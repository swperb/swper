#!/usr/bin/env python3
"""Builds the big-repo-regression project in the current folder: ~300 files and a short git
history in which one commit breaks a shipping-rate boundary. Generic, made up for swper's evals.
Run by tests/run_evals.cjs through task.json "setup"; never shipped with the app."""
import os, random, subprocess

random.seed(7)
AREAS = ["catalog", "orders", "customers", "billing", "reports", "search", "auth", "stock", "emails", "shipping"]
WORDS = ["item", "rate", "total", "label", "count", "price", "note", "code", "level", "batch"]

def w(path, text):
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    with open(path, "w") as f: f.write(text)

def git(*a, date="2026-03-01T10:00:00"):
    env = dict(os.environ, GIT_AUTHOR_DATE=date, GIT_COMMITTER_DATE=date, GIT_AUTHOR_NAME="Sam Lee",
               GIT_AUTHOR_EMAIL="sam@example.com", GIT_COMMITTER_NAME="Sam Lee", GIT_COMMITTER_EMAIL="sam@example.com")
    subprocess.run(["git", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false", *a], check=True, env=env, stdout=subprocess.DEVNULL)

def module(area, i):
    fns = []
    for j in range(4):
        a, b = random.choice(WORDS), random.choice(WORDS)
        fns.append(f"def {a}_{b}_{j}(values):\n    \"\"\"Return the {a} {b} for a list of values.\"\"\"\n    return sum(v * {j + 1} for v in values) / max(1, len(values))\n")
    return f"# {area} helpers, part {i}\n\n" + "\n\n".join(fns)

RATES = '''"""Shipping cost by parcel weight."""
import math

# (up to this many kg, price in dollars)
RATE_TABLE = [(0.5, 3.20), (2.0, 6.50), (5.0, 9.90), (10.0, 14.00)]
EXTRA_PER_KG = 1.10


def shipping_cost(weight_kg):
    """Price for one parcel. A parcel exactly on a band's limit pays that band's price."""
    if weight_kg <= 0:
        raise ValueError("weight must be positive")
    for limit, price in RATE_TABLE:
        if weight_kg <= limit:
            return price
    last_limit, last_price = RATE_TABLE[-1]
    return round(last_price + EXTRA_PER_KG * math.ceil(weight_kg - last_limit), 2)
'''

TEST = '''import unittest
from shop.shipping.rates import shipping_cost


class ShippingCostTest(unittest.TestCase):
    def test_small(self):
        self.assertEqual(shipping_cost(0.3), 3.20)

    def test_on_the_limit_pays_that_band(self):
        self.assertEqual(shipping_cost(2.0), 6.50)
        self.assertEqual(shipping_cost(5.0), 9.90)

    def test_heavy(self):
        self.assertEqual(shipping_cost(12.5), 17.30)


if __name__ == "__main__":
    unittest.main()
'''

git("init", "-q")
w(".gitignore", "out/\n__pycache__/\n")
w("README.md", "# shop\n\nSmall order and shipping toolkit.\n\nRun the tests with `python3 -m unittest -q`.\n")
w("shop/__init__.py", "")
for area in AREAS:
    w(f"shop/{area}/__init__.py", "")
    for i in range(28):
        w(f"shop/{area}/{area}_{i:02d}.py", module(area, i))
w("shop/shipping/rates.py", RATES)
w("tests/__init__.py", "")
w("tests/test_rates.py", TEST)
for area in AREAS[:6]:
    w(f"tests/test_{area}.py", f"import unittest\nfrom shop.{area} import {area}_00 as m\n\n\nclass Smoke(unittest.TestCase):\n    def test_import(self):\n        self.assertTrue(m.__doc__ is None)\n")
git("add", "-A"); git("commit", "-qm", "Start the shop toolkit")

history = [
    ("Add order notes to the order summary", "orders", "2026-03-03T09:12:00"),
    ("Speed up customer search", "search", "2026-03-05T14:40:00"),
    ("Tidy the shipping rate table", None, "2026-03-07T11:05:00"),
    ("Reword stock emails", "emails", "2026-03-09T16:20:00"),
    ("Show batch codes in reports", "reports", "2026-03-11T10:01:00"),
]
for subject, area, date in history:
    if area is None:
        w("shop/shipping/rates.py", RATES.replace("if weight_kg <= limit:", "if weight_kg < limit:")
          .replace("# (up to this many kg, price in dollars)", "# Weight bands: (limit in kg, price in USD)"))
    else:
        p = f"shop/{area}/{area}_{random.randrange(28):02d}.py"
        with open(p, "a") as f: f.write(f"\n\n# {subject.lower()}\n")
    git("add", "-A"); git("commit", "-qm", subject, date=date)

# Ignored build output with a stale copy, to check that tools skip ignored files.
w("out/shop/shipping/rates.py", RATES)
