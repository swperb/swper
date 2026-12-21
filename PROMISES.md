# swper's promises: status and work list

For agents working on this repository. The README and ROADMAP make promises to people who use
swper. This file lists each one, says whether the code keeps it today, points to the code that
keeps it, and says what work is left. Checked against the code on 2026-12-21.

Summary: 19 promises. 9 kept, 6 partly kept, 4 plans.

## Rules

- **Don't make a promise the code doesn't keep.** If you add or change a promise in README.md,
  ROADMAP.md or text the app shows, add or update its entry here in the same change.
- **Don't break a kept promise.** A change that touches the code listed under "Evidence" for a
  kept promise must keep it true. If it can't, stop and ask the person; don't change the promise
  to match the code.
- **When you close a gap,** change the entry's status, update its evidence, and add a test or eval
  where the entry asks for one.
- **When you find a promise the code breaks,** mark it here, and fix the wording or the code. Never
  leave the README saying something false.
- Statuses: `kept`, `partly kept`, `plan`.

## Kept today

### P1. "Ask about your mail, files and calendar."
- **Status:** kept
- **Where it's promised:** README opening and "What you can ask".
- **Evidence:** files use the system's own index on every platform: Spotlight, Windows Search,
  plocate or locate (`desktop/src/personal.rs`). Calendar comes from EventKit on a Mac
  (`desktop/src/calendar.rs`), Outlook on Windows (`desktop/src/outlook.rs`), or Gmail's calendar
  scope elsewhere (`desktop/src/gmail.rs`, `scopes()`). Mail comes from Apple Mail
  (`personal.rs`, `search_mail`), Outlook on Windows, or Gmail (`gmail.rs`, `search`).
- **Limit:** on Linux, mail and calendar come only through Gmail.

### P2. "Free, with no limits."
- **Status:** kept
- **Evidence:** no account, licensing or usage-cap code exists. The only limit is the machine.
- **Keep it:** never add a cap, trial or account to personal use (see P16).

### P3. "What you ask, and what it reads to answer, never leaves the machine."
- **Status:** kept, with two exceptions the README lists: the update check and Gmail.
- **Evidence:** the page's Content-Security-Policy allows connections only to 127.0.0.1
  (`web/index.html`, line 5). llama-server runs with `--offline` (`desktop/src/server.rs`). All
  other network use goes through the Rust host: updates (`desktop/src/updater.rs`), the one-time
  model download (`desktop/src/installer.rs`) and Gmail (`desktop/src/gmail.rs`).
- **Keep it:** any new network call is a change to this promise. Add it to the README's privacy
  section, or don't add it.

### P4. "Works with the internet off."
- **Status:** kept once the model is downloaded. Gmail needs the internet.

### P5. "It can read your files, calendar and mail, but never change, send or delete them."
- **Status:** kept
- **Evidence:** the host has no code that writes, sends, moves or deletes personal data. Only
  files and mail ids that a search in this launch returned can be opened (`personal.rs`,
  `found_paths` and `found_mail`). Gmail asks only for `gmail.readonly`. What swper reads reaches
  the model fenced as data (`web/agent.js`, `asData`).
- **Test:** `node tests/agent_unit.cjs` ("only files and emails that a search returned can be read").

### P6. "Nothing swper reads can make it act without asking."
- **Status:** kept
- **Evidence:** personal-data tools exist only in plain chat, which has no tool that edits files or
  runs commands; a made-up tool call is refused (`web/agent.js`). See CONTRIBUTING.md, "Safety and
  privacy choices".
- **Test:** `node tests/agent_unit.cjs`.

### P7. "No model to pick, nothing to set up."
- **Status:** kept
- **Evidence:** `desktop/src/installer.rs` (`pick`) chooses from `desktop/models.json` by memory
  and graphics memory, and the app says once when it's the lighter model. Setup is one system
  permission per data source, plus Gmail for those who want it.

### P8. "Developers: no per-token cost; an overnight job with a morning report."
- **Status:** kept
- **Evidence:** `web/overnight.js` (allow list, refused commands, check rounds, report). Jobs run
  in their own git worktree. See CONTRIBUTING.md, "Overnight jobs".
- **Test:** `node tests/run_overnight.cjs`.

### P9. "Your history lives in plain files you can read, take with you or delete."
- **Status:** kept
- **Evidence:** chats in `~/Library/Application Support/swper/chat/` (`desktop/src/chats.rs`);
  `.swper/decisions.md` and `.swper/lessons.md` in each project.

## Partly kept

### P10. "Shows you exactly where it found it."
- **Status:** partly kept: files yes, mail no.
- **Evidence:** a file named in an answer gets a card below it (`web/app.js`, `foundCards` and
  `fileCard`). There is no card for an email: the answer only describes it.
- **Work:** add a mail card, like the file card, for an email named in the answer: sender,
  subject, date, and a way to open it in Apple Mail, Outlook or Gmail. The README's refund example
  ("Here's the email") depends on this.
- **Done when:** a mail eval in `tests/tasks/` (for example `my-mail-refund`) checks that the email
  used is shown, and a UI preview shows the card.

### P11. "Ask about your statements."
- **Status:** partly kept
- **Evidence:** statement files are found by file search. PDFs with a text layer are read
  (`desktop/src/docs.rs`). `.xlsx`, `.numbers` and scanned PDFs are not read.
- **Work, in order:**
  1. Read `.xlsx` and `.numbers` directly (already on the roadmap for v0.2).
  2. The roadmap's "one magic question": "Did my return hit my card?" answered from a mail
     connection plus a folder of card statements, showing the email and the statement line.
- **Done when:** an eval with made-up statements in `tests/fixtures/` passes on the 9B, and the
  answer shows both sources.

### P12. "Nothing leaves the computer," with Gmail connected.
- **Status:** partly kept
- **Evidence:** with Gmail connected, search terms made from the person's question are sent to
  Google (`gmail.rs`, `search`). The question and the answer stay on the machine.
- **Work:** say plainly in the README's privacy section that Gmail searches go to Google.
  Optionally, show it in the app when a search goes to Google (the person hasn't decided).

### P13. "Safe for lawyers, doctors and accountants."
- **Status:** partly kept
- **Evidence:** nothing is sent to an AI service (P3). Missing: audit logs, admin controls, and a
  document a compliance officer can review.
- **Work:** a plain-language data-handling document listing every network call and what's stored
  where. The rest is the business tier (P17).

### P14. "For people with slow or no internet."
- **Status:** partly kept
- **Evidence:** the first launch still downloads 1.4 to 10 GB unless the disk image carries the
  model. GitHub release files are capped at 2 GB.
- **Work:** a way to get the model without a fast connection, for example a full disk image hosted
  elsewhere, or copying the model from another computer.

### P15. "Runs on Windows and Linux too."
- **Status:** partly kept: both are previews and neither is code-signed.
- **Work:** Windows code signing; then remove "preview" from the README.

## Plans

### P16. "Free for people, for good, with no features held back."
- **Status:** plan (a commitment). Kept by never adding a paywall, account, ads or limits to
  personal use. Any change that would break it needs the person's decision.

### P17. "swper for Business."
- **Status:** plan, not built. Fleet installs, admin policies, local audit logs, a shared model
  server, business connections, support. See ROADMAP.md, "How swper makes money".

### P18. "The grandma test, measured in seconds."
- **Status:** plan, not measured.
- **Work:** a repeatable measurement of seconds from opening the download to the first useful
  answer on a clean machine, recorded with each release (for example in RELEASING.md).

### P19. "People come back a week later."
- **Status:** plan. A test of whether people care, not a feature. Answered only by the
  twenty-person test in ROADMAP.md. Agents can't close this one.

## What to do first
1. P12: the README sentence about Gmail searches (minutes).
2. P10: the mail card (small).
3. P11: the refund-to-statement answer (the biggest, and the one the pitch leads with).
