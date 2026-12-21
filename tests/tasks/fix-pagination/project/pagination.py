def page_items(items, page, per_page=10):
    """Return the items on a 1-based page number."""
    if page < 1:
        raise ValueError("page starts at 1")
    start = page * per_page
    end = start + per_page
    return items[start:end]


def page_count(total, per_page=10):
    return total // per_page
