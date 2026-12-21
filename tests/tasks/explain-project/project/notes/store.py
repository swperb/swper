import json
import os


class NoteStore:
    def __init__(self, path):
        self.path = path

    def all(self):
        if not os.path.exists(self.path):
            return []
        with open(self.path) as f:
            return json.load(f)

    def add(self, text):
        notes = self.all()
        notes.append(text)
        with open(self.path, "w") as f:
            json.dump(notes, f)
