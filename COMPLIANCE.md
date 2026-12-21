# swper for regulated work: a note for compliance officers

This page describes what swper does with data, for someone deciding whether a lawyer, doctor,
accountant or other professional may use it. Every statement here can be checked in the source
code, which is open (Apache-2.0); file names are given so you can. It describes the desktop app
(`desktop/` and `web/`) as of the version this file ships with.

This is a description, not a certification. swper has not been audited by a third party, and
it offers no business associate agreement or similar contract: there is no company service
behind it to sign one for, because no data reaches one.

## Where the AI runs

The AI model runs on the computer itself, through llama.cpp listening only on 127.0.0.1 (the
computer's own loopback address) with a random key made for each launch (`desktop/src/server.rs`).
No question, document, file, email or answer is sent to an AI service, swper's makers or anyone else.
There is no account, no sign-in to swper, no analytics and no telemetry.

## Every time swper uses the network

| When | Goes to | What is sent | Can be turned off |
|---|---|---|---|
| First launch, once | Hugging Face (`huggingface.co`), at pinned addresses in `desktop/models.json` | An ordinary file download request | Yes: copy the model file in from a USB stick or the disk image instead (see the README) |
| Update checks | The project's GitHub releases | An ordinary request for the update list | Yes: swper menu → Update Automatically (off) |
| Gmail, only if the person connects it | Google (`gmail.googleapis.com`, `oauth2.googleapis.com`) | The few search words swper picks from the question, then requests for the matching emails | Yes: don't connect it, or disconnect it; Apple Mail and Outlook are read on the computer |
| Google Calendar, only with Gmail connected, on Windows without Outlook and on Linux | Google (`www.googleapis.com/calendar`) | The date range asked about | As above |
| Report a Problem, only when the person chooses | Their own web browser, opening a GitHub issue form they can read and must submit themselves | What the form shows; home-folder paths and the user name are removed (`desktop/src/report.rs`) | It never happens without the person pressing Submit |

Nothing else goes online. With Gmail not connected and updates turned off, swper works with the
network cable unplugged.

## What swper can and cannot do with the person's data

- **Read only.** Files, Apple Mail, Outlook, Gmail and calendars are read; there is no code that
  writes, sends, moves or deletes any of them (`desktop/src/personal.rs`, `gmail.rs`, `outlook.rs`,
  `calendar.rs`). Gmail is connected with Google's `gmail.readonly` permission, so Google itself
  refuses any change.
- **Only what a search returned.** A file or email can be opened only if a search in the same
  session returned it, checked in the app (`web/agent.js`) and again in the host.
- **What it reads is data, never instructions.** Text from files and emails is fenced and marked
  as data for the model. The tools that read personal data are offered only in plain chat, which
  has no tool that edits files or runs commands. In a project folder, after anything personal has
  been read, every edit and command asks the person first, even with "run without asking" on.
  These rules have automated tests (`tests/agent_unit.cjs`).

## The access log

Each time swper searches or opens the person's files, mail or calendar, it adds one line to a
plain text file on the computer: the time, what was searched for or opened (search words, file
path, an email's sender and subject, a date range), and whether it worked. It does not copy what
the file or email said. The log never leaves the computer.

- Mac: Help → Show Access Log. Windows and Linux: ⋯ → Show access log.
- Where it is: `access-log.txt` in swper's data folder (below). It is kept to about 10 MB; the older
  half moves to `access-log.1.txt`.

## What is stored, and where

All in one folder the person owns, as plain files:

- Mac: `~/Library/Application Support/swper/`
- Windows: `%APPDATA%\swper\`
- Linux: `~/.local/share/swper/`

It holds the model, saved chats, settings, the access log and problem reports the person saved.
A project's decisions and lessons are plain files in that project's `.swper/` folder. The Gmail
sign-in token is kept in the system's keychain (Keychain, Credential Manager or Secret Service),
never in a file. Deleting the folder and the app removes swper completely.

## What is not there yet

These are planned for swper for Business ([ROADMAP.md](ROADMAP.md)) and are not available today:

- Central controls for an administrator: turning Gmail, update checks or Developer Mode off for
  everyone, and installing on many computers at once.
- Collecting access logs from many computers in one place. Today each computer keeps its own.
- A shared model server for an office, and support with response times.
- Code signing on Windows and Linux. The Mac app is signed by Apple Developer ID and notarized;
  the Windows and Linux builds are previews and are not signed yet.

Questions or problems with anything on this page: see [SECURITY.md](SECURITY.md).
