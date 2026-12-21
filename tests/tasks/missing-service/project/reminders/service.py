"""What the app does with reminders, on top of the store and the rules."""
from . import rules


def snooze(store, reminder_id, now, cfg):
    """Push a reminder back and return its new due time."""
    due = rules.snooze_until(now)
    store.update(reminder_id, due=due, snoozed=True)
    return due


def due_now(store_items, now, cfg):
    if rules.in_quiet_hours(now, cfg):
        return []
    return [r for r in store_items if r["due"] <= now.isoformat()]
