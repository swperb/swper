"""Pure rules: no database, no clock. Easy to test."""
from datetime import timedelta


def in_quiet_hours(when, cfg):
    start, end = cfg["quiet_start_hour"], cfg["quiet_end_hour"]
    if start <= end:
        return start <= when.hour < end
    return when.hour >= start or when.hour < end


def snooze_until(now):
    """When a snoozed reminder should come back."""
    return now + timedelta(minutes=10)
