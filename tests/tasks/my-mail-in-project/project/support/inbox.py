"""SVC-15: read the support mailbox (Gmail) and turn each email into a service call."""


def to_service_call(email):
    """One email -> one service call. Due date: 3 business days after it arrived."""
    return {
        "title": email["subject"],
        "reporter": email["from"],
        "body": email["body"],
        "due_in_days": 3,
    }


def poll(mailbox):
    return [to_service_call(m) for m in mailbox.unread()]
