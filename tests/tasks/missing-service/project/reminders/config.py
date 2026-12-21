"""Settings and their defaults. Override any of them with settings(name=value)."""

DEFAULTS = {
    "quiet_start_hour": 22,   # no reminders from 22:00 ...
    "quiet_end_hour": 7,      # ... until 07:00
    "max_open_reminders": 50,
}


def settings(**overrides):
    unknown = set(overrides) - set(DEFAULTS)
    if unknown:
        raise KeyError(f"unknown setting(s): {', '.join(sorted(unknown))}")
    merged = dict(DEFAULTS)
    merged.update(overrides)
    return merged
