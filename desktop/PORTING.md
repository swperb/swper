# Porting swper to Tauri (Mac, Windows, Linux)

The page (`web/`) talks to its host through one call, `call(op, args)`. The Mac app's host is
`app/main.swift`; this folder is a second host written in Rust with Tauri 2, which uses each
system's own web view (WebKit on macOS, WebView2 on Windows, WebKitGTK on Linux), so the app
stays small and leaves the memory to the model. The same `web/` folder runs in both hosts
unchanged; `web/app.js` picks whichever bridge it finds.

The Swift app stays the shipping Mac app until this host does everything it does.

## Phases

**1. Shell and core (this folder today)**
- Window that loads `web/`, the `swper` bridge command, prefs in a JSON file.
- Hardware check and context size, the model server (start, health, restart, stop, and stopping
  servers left behind by a swper that crashed), using a model already on disk.
- Project tools with the same rules as the Swift host: list, read, write, search, find, the
  locked-down git, and run.
- Open project folder, reopen a folder the person picked before, close it.
- Saved chats: current chat, history (Recents), transcripts.
- Copy, export a chat, save a report, attach a text document.

**2. Install and update**
- First-launch model copy or download with SHA-256 checks, and the small fast-start model.
- Signed updates (Tauri's updater, with its own signing key), the update banner and menu items.
- Overnight jobs (git worktrees, allowed commands, low priority).
- Dev mode (watch `web/`, hold reloads while swper is busy).

**3. Each system's own parts**
- macOS: Spotlight file search, Apple Mail, Calendar (EventKit), the menu bar, Keychain.
- Windows: Windows Search, Outlook calendar and mail where possible, Credential Manager.
- Linux: a file index if one is installed, the system keyring.
- Gmail (loopback sign-in; the token in each system's keyring).
- llama.cpp builds per platform (Metal, CUDA or Vulkan, CPU) and packaging: `.dmg`,
  `.msi`, `.AppImage`/`.deb`, each signed.

## Running it (phase 1)

On a Mac, from the repository:

```
desktop/run-mac.sh
```

It builds the host, wraps it in `build/tauri/swper.app` (so macOS treats it as an app) and opens
it. It uses the model server from the Mac dev build (`build/dev`) unless `SWPER_LLAMA_SERVER` is
set, and the model in swper's models folder unless `SWPER_MODEL` is set. Ctrl-C quits it, and
the model server with it. Both hosts share the same chats, history and models.

The Tauri host doesn't watch `web/` yet: after editing the page, run `desktop/run-mac.sh` again.

Tests for the project tools: `cd desktop && cargo test`.

## Ported so far

Phase 1: start-up and the model server, project tools, project folders (open, reopen from
Recents, close), the current chat, history and transcripts, copy, export, save report, attach a
text file.

Phase 2 so far:
- The model installer (`src/installer.rs`): the model pinned by size and SHA-256 in
  `models.json`; copied from a `.model` folder next to the app or (Mac) the disk image, or
  downloaded from the pinned https address with resume; the optional quick model answers first
  and the page switches to the full one between turns.
- Overnight jobs (`src/jobs.rs`): a git worktree on its own branch, commands at low priority
  (`taskpolicy` on a Mac, `nice` on Linux), the computer kept awake (`caffeinate`,
  `systemd-inhibit`), a commit and a morning report at the end.
- Dev mode (`src/devweb.rs`, `run-mac.sh --dev`): the page is read from `web/` and reloads when
  it changes, held while swper works.
- `projectInfo`: the branch and uncommitted changes for the side panel (both hosts).

- Signed updates (`src/updater.rs`), with swper's own Ed25519 key (`app/update-key.pub`) and
  the same `update.json` as the Mac app. Each system has its own entry, `desktop-<os>-<arch>`
  (for example `desktop-macos-aarch64`), added with
  `swift scripts/update_key.swift add update.json PLATFORM VERSION FILE URL`. Before
  installing it checks the signature, a newer version, the exact size and SHA-256, and on a
  Mac the app's identifier, version, code signature (same team) and Gatekeeper. It then swaps
  in the .app (Mac) or AppImage (Linux), or runs the setup program quietly (Windows), after
  swper quits. Downloads go to `desktop-updates/`, apart from the Mac app's `updates/`.
  Tried end to end on a Mac with a test feed and key (`run-mac.sh` passes `SWPER_UPDATE_*`
  through); the Linux and Windows installs are written but not yet run.

- The menu bar on a Mac (`src/menu.rs`): swper (About, Check for Updates, Update
  Automatically, Hide, Quit), Edit, Chat (New Chat, Open Project Folder, Export, Copy Chat ID,
  side panel, Connections), Window, Help. Windows and Linux have no menu bar, as Claude Desktop
  there; the page answers Ctrl+N, Ctrl+O, Ctrl+Shift+E and Ctrl+. instead.
- Option+Space and the menu-bar item / tray (`src/ambient.rs`, `web/bar.js`): a quick bar
  window on the same page, and one calm status line. New in the Tauri app; the Swift app has
  neither. Built and unit-tested on a Mac; the Windows and Linux tray are written but not yet run.

Phase 3:
- Documents (`src/docs.rs`), for attachments and found files: text, PDF, Word, OpenDocument,
  RTF and web pages. A Mac uses PDFKit and textutil; other systems read .docx and .odt
  themselves and PDF with `pdftotext` when it is installed.
- The person's own files (`src/personal.rs`): Spotlight on a Mac, Windows Search on Windows,
  `plocate` or `locate` on Linux (names only), across the home folder; a file opens only if a
  search returned it.
- Apple Mail: search and read, through Mail's scripting interface, as in the Mac app.
- Tried on a Mac: the menus, and finding and reading a file. Windows Search, Linux locate and
  Apple Mail are written but not yet run.

- The calendar (`src/calendar.rs`): EventKit on a Mac (macOS asks once); Outlook on Windows
  when it is installed (`src/outlook.rs`, its COM interface through PowerShell); otherwise, and
  on Linux, Google Calendar through the Google sign-in.
- Mail: Gmail when it is connected; otherwise Apple Mail on a Mac and Outlook on Windows. A
  message opens only if a search returned it.
- Gmail and Google Calendar (`src/gmail.rs`): sign-in in the person's browser (PKCE, back to
  127.0.0.1), read-only scopes (gmail.readonly; on Windows and Linux also calendar.readonly),
  the lasting token in the system's keyring (`keyring` crate: Keychain, Credential Manager,
  Secret Service) under the Mac app's name, so both share it. Needs `SWPER_GOOGLE_CLIENT_ID`
  at build or run time.
- Packaging (`desktop/package.sh`, settings in `desktop/bundle.json`; needs
  `cargo install tauri-cli --version "^2"`): llama-server and its libraries go inside the
  package (Contents/Resources/llama on a Mac, beside the program on Windows, lib/swper/llama on
  Linux, where server.rs looks). Source paths are rewritten so no folder names (or the username)
  ship. On a Mac it signs with the hardened runtime and `app/swper.entitlements`; without the
  calendar entitlement macOS refuses the calendar without asking. Permission wording is in
  `desktop/Info.plist`.
- Linux and Windows packages (`.github/workflows/desktop.yml`): on GitHub's Linux and Windows
  machines, tests (Linux), then `.deb` + `.AppImage` and `.msi` + setup `.exe` with llama.cpp's
  own prebuilt llama-server (Vulkan; on Windows also the CUDA 12.4 build in `llama/cuda`, which
  runs on NVIDIA GPUs and falls back to Vulkan), pinned by SHA-256 in `desktop/llama.json` and
  checked by `desktop/fetch-llama.sh`. Kept as build artifacts; `release.yml` publishes them on a
  version tag.
- Mac release (`desktop/release-mac.sh`): builds, privacy-scans, signs with Developer ID,
  notarizes and staples (scripts/sign_and_notarize.sh), adds the signed
  `desktop-macos-aarch64` entry to update.json, and makes a notarized disk image in
  `dist/desktop/VERSION/`. Nothing is published.

What has been run: on a Mac, the packaged app (its bundled model server, the calendar after
macOS asks) and the release script with Developer ID signing. Gmail and Google Calendar sign-in,
Outlook, and everything on Windows and Linux are written and type-checked only where this Mac
can (the CI workflow is the first real run there).

## Signing on a Mac

`run-mac.sh` signs the app with an Apple Development certificate when the keychain has one (or
`SWPER_SIGN_IDENTITY`). macOS then remembers what the person allowed, such as reading files in
Documents, across rebuilds; with an ad-hoc signature it asks again after every build.
