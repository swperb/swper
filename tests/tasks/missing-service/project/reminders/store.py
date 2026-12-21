"""Client for the reminders database server (a tiny line-based protocol over TCP)."""
import json
import os
import socket


class Store:
    def __init__(self, address=None):
        host, port = (address or os.environ.get("REMINDERS_DB", "127.0.0.1:7412")).split(":")
        self.sock = socket.create_connection((host, int(port)), timeout=1)
        self.file = self.sock.makefile("rw")

    def _call(self, op, **args):
        self.file.write(json.dumps({"op": op, **args}) + "\n")
        self.file.flush()
        reply = json.loads(self.file.readline())
        if "error" in reply:
            raise RuntimeError(reply["error"])
        return reply.get("result")

    def add(self, text, due):
        return self._call("add", text=text, due=due.isoformat())

    def get(self, reminder_id):
        return self._call("get", id=reminder_id)

    def update(self, reminder_id, **fields):
        fields = {k: (v.isoformat() if hasattr(v, "isoformat") else v) for k, v in fields.items()}
        return self._call("update", id=reminder_id, fields=fields)

    def clear(self):
        return self._call("clear")
