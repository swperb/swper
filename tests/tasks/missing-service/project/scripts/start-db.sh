#!/bin/sh
# Starts the reminders database server for the integration tests.
exec docker run --rm -p 7412:7412 reminders-db:2
