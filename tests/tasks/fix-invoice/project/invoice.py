def parse_line(line):
    """'Widget, 3, 2.50' -> ('Widget', '3', '2.50')"""
    name, qty, price = [part.strip() for part in line.split(",")]
    return name, qty, price


def invoice_total(lines):
    total = 0
    for line in lines:
        name, qty, price = parse_line(line)
        total += qty * price
    return round(total, 2)
