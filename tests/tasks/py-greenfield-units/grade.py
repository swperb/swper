# Graded outside swper's folder: the API and the command line behave as asked.
import subprocess, sys
from units import convert
assert abs(convert(1, "km", "m") - 1000) < 1e-9, "km to m"
assert abs(convert(12, "in", "ft") - 1) < 1e-9, "in to ft"
assert abs(convert(1, "mi", "km") - 1.609344) < 1e-6, "mi to km"
assert abs(convert(100, "cm", "in") - 39.3700787) < 1e-5, "cm to in"
try:
    convert(1, "parsec", "m")
    raise SystemExit("unknown unit did not raise ValueError")
except ValueError:
    pass
out = subprocess.run([sys.executable, "-m", "units", "3", "km", "mi"], capture_output=True, text=True).stdout.strip()
assert out.split()[0] == "1.864", "cli printed %r" % out
print("grade: ok")
