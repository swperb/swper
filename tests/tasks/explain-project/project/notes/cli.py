import sys
from notes.store import NoteStore


def main(argv):
    store = NoteStore("notes.json")
    if len(argv) >= 2 and argv[0] == "add":
        store.add(" ".join(argv[1:]))
    elif argv and argv[0] == "list":
        for i, note in enumerate(store.all(), 1):
            print(i, note)
    else:
        print("usage: notes add TEXT | notes list")


if __name__ == "__main__":
    main(sys.argv[1:])
