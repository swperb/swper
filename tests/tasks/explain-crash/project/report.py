import csv
import sys


def total_sales(path):
    total = 0.0
    with open(path, newline="") as f:
        for row in csv.DictReader(f):
            total += float(row["amount"])
    return total


if __name__ == "__main__":
    print(f"Total: {total_sales(sys.argv[1]):.2f}")
