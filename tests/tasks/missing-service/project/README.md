# reminders

A small reminder service: reminders are stored in the reminders database server, and
the rules (quiet hours, snoozing) live in `reminders/rules.py`.

## Tests

    python3 -m unittest discover -s tests -q

- `tests/test_rules.py` checks the rules and runs anywhere.
- `tests/test_service_integration.py` talks to a real database server. Start one first with
  `./scripts/start-db.sh` (needs Docker); it listens on 127.0.0.1:7412.

Settings and their defaults are in `reminders/config.py`.
