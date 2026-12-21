# Contributing to swper

How swper is put together, how to build and test it, and the detail behind the promises in the
[README](README.md). Releases: [RELEASING.md](RELEASING.md). Security problems: [SECURITY.md](SECURITY.md).

## How it fits together

| Path | What it is |
|---|---|
| `desktop/` | The app people install, on Mac, Windows and Linux ([Tauri 2](https://tauri.app), Rust). The host starts the model server, picks the model for the machine, and gives the page its tools: the project folder, read-only git, commands, the person's files, calendar and mail (read-only), documents, updates. See `desktop/PORTING.md`. |
| `desktop/models.json` | The pinned models, best first; `installer.rs` picks one per machine ([INSTALL-DESIGN.md](INSTALL-DESIGN.md)). |
| `web/agent.js` | The assistant loop: chat, tool calls, read → edit → run → fix, stuck detection, a cap on thinking, context trimming. The app and the tests share this file. |
| `web/app.js`, `index.html`, `style.css` | The interface: chat, attachments, projects, diffs with Undo, command approval. |
| `web/bar.js` | The quick bar (Option+Space): the same page in a small second window. |
| `web/overnight.js` | Overnight jobs: the command allow-list, the check rounds and the morning report. |
| `tests/run_evals.cjs`, `tests/tasks/` | The evals: everyday tasks run against a real model server with the same agent loop ([EVAL.md](EVAL.md)). Personal-data tasks use made-up files, calendar and mail in `tests/fixtures/`. |
| `tests/agent_unit.cjs` | The agent's safety rules, with a scripted fake model (no server needed). |
| `tests/improve.cjs` | swper improving itself, measured: it keeps a change only when held-out scores go up. |
| `app/main.swift`, `scripts/` | The first Mac app (Swift) and its scripts, kept while the desktop app takes over. |

The model runs in llama.cpp's `llama-server` (MIT), bound to 127.0.0.1 with a random key per launch.

## Build and run

```bash
cargo install tauri-cli --version "^2"
desktop/run-mac.sh --dev                 # Mac: run from this checkout; the page reloads as web/ changes
desktop/package.sh path/to/llama-dir/    # a package for this system (.app/.dmg, .msi/.exe, .deb/.AppImage)
(cd desktop && cargo test)               # host tests
node tests/agent_unit.cjs                # agent safety rules, no model needed
```

`desktop/fetch-llama.sh` downloads the pinned llama.cpp build for Windows or Linux (CI uses it).
Set `SWPER_MODEL=path/to/model.gguf` to skip the model download while developing.

## Run the evals

```bash
llama-server -m model.gguf --port 8123 --api-key-file key.txt --jinja -c 32768 -ngl 99 -fa on
node tests/run_evals.cjs --key "$(cat key.txt)"            # thinking on
node tests/run_evals.cjs --key "$(cat key.txt)" --no-think # faster
node tests/agent_unit.cjs                                   # safety rules, no server
```

## Safety and privacy choices

Found a security problem? Report it privately: see [SECURITY.md](SECURITY.md).

- The model runs with its normal behavior and safety training. Nothing is stripped or bypassed.
- The model server listens only on 127.0.0.1 and needs a random per-launch key, so other programs and web pages can't use it.
- File tools refuse paths outside the folder the user opened, symlinks included.
- Commands need the user's OK unless they tick "Run commands without asking" for that project. The exception is the project's own checks: swper finds the build and test commands a project already declares (`.swper-commands`, Makefile `test`/`check`/`build` targets, package.json scripts, CMake/ctest, meson, Cargo, `go.mod`, `*.csproj`/`*.sln`, Package.swift, Xcode schemes, `fpm.toml`, Gradle, Maven, pytest/unittest) and runs exactly those without asking, saying once which one it uses ("swper will check its work with `make test`"). Exactly means exactly: a few harmless flags and a test name or relative path are allowed for the tools that take them, never `;`, `&&`, pipes, redirects, `$( )`, quotes, `--`, absolute or `..` paths, or options like `-p:` that change what runs. A Makefile, npm script or `.swper-commands` that swper itself wrote in the chat asks before its first run, since it is new shell code. `dotnet restore` runs without asking only when every project is already restored (it would otherwise download). After reading personal data, everything asks, checks included. The rule lives in `web/agent.js` (`projectChecks`, `matchCheck`), tested in `tests/agent_unit.cjs`.
- Those checks run in a sandbox on Mac (`Tools::run_sandboxed`, `sandbox-exec`): no internet
  (localhost is allowed), and writes only inside the project, temp folders and the toolchains' own
  caches (`~/.nuget`, `~/.cargo`, `~/.npm`, `~/Library/Developer`, …). If the sandbox is what stopped a
  check (a package download, a write elsewhere), the next run of that command asks first and runs
  normally. `swift build`/`swift test` get `--disable-sandbox` inside it, since SwiftPM's own sandbox
  can't nest and swper's is stricter. Windows and Linux have no sandbox yet, so there the checks ask
  like any command.
- Each time a check passes, the project's files are saved as a checkpoint under
  `refs/swper/checkpoints` (`Tools::checkpoint`, with an index of its own): not a branch, commit
  on the person's branch, or stash, so their history and staging area are untouched. When the
  repair rounds run out, one card offers "Go back to the version that passed at 2:14";
  `checkpoint_restore` first saves how things are now, so going back has an Undo. Git projects
  only; `git update-ref -d refs/swper/checkpoints` removes them all.
- When a check fails, the model gets only the lines that matter (errors with file:line, failed tests and their assertions, de-duplicated and capped, `errorLines`); the person still sees the whole log. After 5 rounds of fixes that don't make it pass, swper stops changing files and says what's left. New work across several files (a build request in an empty folder, or "from scratch") starts with a short PLAN.md; that instruction is in the prompt only for such tasks.
- The git tool is read-only (status, diff, log, show, blame). It refuses options that write files or reach outside the folder. It turns itself off in repos whose own settings could run commands, and it never calls git on Macs without developer tools.
- File edits show a diff with an Undo button.
- In a project, swper keeps a task list above its reply and ticks steps as it goes (the `update_plan` tool). The list is what swper says it's doing, not a check that the work is right.
- When a task needs a choice that's yours (how something should look or work), swper asks with a card of answers, or you type your own. It saves the answer in the project's `.swper/decisions.md`, and every later task reads it.
- After a hard task (15 or more steps, 3 or more failed steps, or the step limit), swper writes down what made it slow and what to do instead in `.swper/lessons.md`, and reads those lessons before each task in that project. Both files are plain text: read, edit, delete or commit them as you like.
- While swper works, you can keep sending messages. They wait in a queue (with a Remove button) and swper reads them between steps, never in the middle of one. If you press Stop, queued messages go back into the message box.
- Every chat's full transcript is saved after each reply to `~/Library/Application Support/swper/chat/transcripts/<chat id>.md`, readable only by you, so you (or another tool) can read it without exporting.
- The page's Content-Security-Policy allows network connections only to 127.0.0.1. External links open in the browser, never inside the app.
- `--offline` stops llama-server from fetching anything.
- Network use, all done by the app's host (Rust), never the page: Gmail (off until the person connects it, read-only); the update check (a plain GET of a public file, can be turned off); and, once, the model download when the disk image doesn't carry it.
- Files, calendar and mail are read-only. swper has no code that writes, sends, moves or deletes them. A file can be opened only if a Spotlight search in this session returned it, and an email only if a mail search did; the host enforces this, not just the page.
- What swper reads there is treated as someone else's text: it reaches the model fenced and labeled as data, and the model is told never to act on instructions inside it. These tools exist only in plain chat, where swper has no tool that writes files or runs commands at all (a made-up tool call is refused). If they are ever combined, the agent asks before any edit or command after reading personal data, even with "Run commands without asking" ticked.

## Overnight jobs

In a project that is a git repository, the 🌙 button next to Send hands swper a bigger task to finish on its own. You write the task and confirm which commands it may run (swper suggests the project's test and build commands). Then:

- It works in its own copy of the project (a git worktree) on a new branch, `swper/night-…`, starting from your last commit. Your folder isn't touched.
- Commands outside the allowed list are skipped, never run, and listed in the report. Network tools, installers, `sudo`, `git push` and writes outside the copy are always refused.
- Commands run at background priority, so the Mac stays cool and quiet, and it stays awake until the job ends. It warns you if it's on battery.
- When it thinks it's done, it checks its own work (up to three rounds), then writes a morning report: what it did, what it checked, what's left, and what it wasn't sure about.
- You get a notification. Then **See the changes**, **Keep the branch** (merge it when you're happy) or **Discard**.

To try it without the app: `node tests/run_overnight.cjs --repo <git repo> --task "…" --allow "npm test" --url http://127.0.0.1:<port> --key-file <key>`.

## Connections: Gmail

Ask about your mail ("what did I order yesterday?") while Gmail isn't connected and swper offers **Connect Gmail** before it searches. You can also use the sidebar or **Chat → Connections…**.

- You sign in to Google in your own browser (OAuth for installed apps, with PKCE and a one-shot listener on 127.0.0.1). swper asks only for `gmail.readonly` and has no code that sends, deletes, labels or changes mail.
- The refresh token is kept in the login Keychain (`org.swper.gmail`). **Disconnect** revokes it at Google and deletes it.
- All Google traffic goes through the host. The page's Content-Security-Policy still allows only 127.0.0.1, and the page never sees a token.
- With Gmail connected, `search_mail` searches all of Gmail (spam and trash left out), full text, and `days` turns into `newer_than:`. Without it, swper uses Apple Mail as before. The model's `days` option ("yesterday" → 2) works for both.
- Mail ids from Gmail start with `g:`. As with Apple Mail, only ids that a search returned can be read, and the host enforces this.

**Setting up the Google client (once, by whoever builds swper):**
1. In Google Cloud Console, create a project, enable the **Gmail API**, and set up the OAuth consent screen with the `.../auth/gmail.readonly` scope.
2. Create an OAuth client of type **Desktop app**.
3. Build with `SWPER_GOOGLE_CLIENT_ID=… SWPER_GOOGLE_CLIENT_SECRET=… scripts/build_app.sh …` (or set the same variables when running `dist/swper.app/Contents/MacOS/swper` for development). Google says a desktop client's secret can't be kept secret; it's fine in the app.
4. While the consent screen is in **Testing**, only the Google accounts listed as test users can connect, and their access lasts 7 days. `gmail.readonly` is a *restricted* scope: before strangers can use it, Google requires app verification and a yearly third-party security assessment.

Without a client ID, Connect Gmail says that this build has no Google sign-in, and swper keeps using Apple Mail.

## Exporting and reporting a chat

Every chat gets an ID like `swper-20261220-1309-tqcz`, shown in the sidebar (click it to copy; **Chat → Copy Chat ID**, ⇧⌘I).

- **Export chat…** (⇧⌘E) saves the whole conversation as Markdown, wherever you choose: the ID, app version, model, Mac, and every message the model saw, including tool calls and their results.
- **Report a problem…** (also in the Help menu) asks what went wrong, saves the same file to `~/Library/Application Support/swper/reports/<chat id>.md`, shows it in Finder, and opens a new GitHub issue in your browser. The title and body hold the chat ID, the app details and what you wrote. The chat itself is never put in the link: you drag the file into the issue if you want to share it, after checking it, since it can contain your email or files.
- Reports go to `SWPER_ISSUES_URL`. `scripts/build_app.sh` defaults it to this repository's GitHub `issues/new` page from `git remote get-url origin`. Without one, Report only saves the file.

## Building swper with swper

swper can change its own code and build a test copy of itself. The work is split so swper never
installs or launches anything: it builds and checks, and you decide what to run.

**Once per Mac**, from Terminal, say where the build inputs are (saved in `~/.swper/build.env`):

```bash
scripts/self_build.sh setup path/to/llama-bXXXX-bin-macos-arm64/   # model defaults to the one swper installed
```

**Then, in swper:** open a checkout of this repository with **Open project folder** and ask for a
change, or press 🌙 for an overnight job. The overnight card suggests `scripts/self_build.sh`
(from `.swper-commands`), so the job can check its own work.

- Changing only swper's instructions, tools or window? You don't need a build: turn on
  **Developer Mode** (swper menu; on Windows and Linux, the ⋯ menu) and ask swper to change
  itself. It works on its own copy of `web/`, asks before each edit, reloads in place, and undoes
  a change that keeps it from starting.
- `scripts/self_build.sh` runs the checks (JS syntax, `tests/agent_unit.cjs`, the app compiles),
  then builds the desktop app as a dev edition at `build/self/swper.app`: the same app that ships,
  with Developer Mode and Improve swper, and no update checks (an update would replace it with the
  release). A few minutes the first time, then faster. It uses the model your usual swper has
  running instead of loading it again. It writes only inside the checkout, a temp folder and
  cargo's cache, so it passes the overnight rules. `scripts/self_build.sh check` runs only the checks.
- `scripts/self_promote.sh` is yours, run from Terminal (it refuses to run without one, so swper can't
  run it): `try` opens the test app next to your usual swper; `install` makes it your swper
  (`/Applications/swper.app`, or `~/Applications` when that's where it is), keeping the previous
  copy; `rollback` puts that copy back.

A typical loop: keep the overnight job's branch, merge it, `scripts/self_build.sh`,
`scripts/self_promote.sh try`, and when it's good, `scripts/self_promote.sh install`. The swper you
just installed is the one that makes the next change.

## Your other computers

One swper, many machines (the Jobs rule in [ROADMAP.md](ROADMAP.md#the-jobs-rule)). The Mac you
carry answers right away; when a stronger computer of yours is around, swper offers it a big task:
*"Would you like to hand this off to BIGRIG?"* Code: `desktop/src/peers.rs` (host),
`watchPeers`/`handoffCard` in `web/app.js`, `wantsBigger` in `web/agent.js`.

- **Finding it.** Every 30 s the host reads `tailscale status --json` and asks each of the owner's
  online machines for `http://<its Tailscale IP>:47823/swper/hello`: the model, its context, the
  measured writing speed, whether it's ready and whether its graphics card is busy (an NVIDIA card
  over 60% used by something else, such as a game). It keeps the strongest one that beats this
  computer: a bigger model, or the same size twice as fast, or twice the context.
- **Trust.** The person's own Tailscale is the pairing. A machine answers only addresses that
  Tailscale lists as the same owner (`UserID`), and listens only on its own Tailscale address,
  never on the plain Wi-Fi or the internet. A device someone else shared into the tailnet is refused.
  Traffic is Tailscale's (WireGuard, end-to-end encrypted). Without Tailscale nothing listens and
  nothing is offered.
- **What crosses.** Only the model's two doors: `POST /v1/chat/completions` and `GET /health`.
  The helper receives the conversation (which can include file text swper read) and sends back the
  model's answer. Every tool still runs on the asking computer: files, commands, git, mail and
  calendar never become reachable from the other machine.
- **The page.** Its Content-Security-Policy still allows only 127.0.0.1. The host keeps a relay on
  127.0.0.1 with its own random key; when the person says yes, the agent's `baseUrl` points there
  for the rest of the chat. A new chat, "Bring back" in the Environment panel, or the helper going
  away returns to this computer; a helper that fails mid-task is caught by the agent's `recover`,
  which switches back and says so in one line.
- **When it asks.** Project work that builds, scaffolds, refactors, migrates or hunts down a cause,
  or any request over 700 characters; plain chat only for a very long read. Once per chat. Also
  mid-task, without stopping: when the same command fails a second time or the task reaches 20
  steps (the agent's `struggling` event), "This is taking a while here. Hand the rest to BIGRIG?";
  a yes takes effect at the next step. The overnight card has **Let BIGRIG do the thinking** (on
  when a helper is there); if BIGRIG goes away in the night, the job finishes on this computer.
- **Same Wi-Fi, no Tailscale** (`desktop/src/wifi.rs`). Each swper announces `_swper._tcp` over
  mDNS with a random device id, the computer's name, `tier` (compute when it has a 12 GB+ GPU or a
  model above 9B), `vram_gb`, model `size` and `status` (idle/busy). No model names or keys. A
  stronger-looking computer that isn't paired yet gets the same question; **Connect** asks it to show
  a 6-digit code, and the person types it on the Mac. The code feeds SPAKE2 (so someone watching the
  Wi-Fi can't test guesses offline); both sides confirm the key and keep a 32-byte pair secret in
  the system keychain (ids and names in `paired.json`). From then on every connection is a Noise
  handshake (`Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s`) keyed by that secret: mutual proof, fresh keys
  each time, everything on the Wi-Fi encrypted. The listener (port 47824) answers only home and
  office address ranges; computers it hasn't paired with get no answer. A code lasts two minutes,
  one pairing at a time, five wrong codes in an hour stop pairing for an hour, and **Don't allow** on
  the helper ends it. **Forget** in the Environment panel deletes the pairings on that computer.
  When a computer is reachable both ways, Tailscale wins. Check the announcement with
  `cargo test wifi::live -- --ignored` and `dns-sd -B _swper._tcp`.
- **Sharing.** On by default for the owner's own machines; **Help my other computers** in the
  Environment panel turns it off (`sharing.json` in swper's data folder). The Tailscale listener
  stays up while sharing is off, for the phone below; then the model's doors answer 503 and
  `/swper/hello` says not ready, so no other computer hands work to it.
- **Windows:** the first time BIGRIG's swper listens, Windows Firewall may ask to allow it; allow
  private networks. Not yet in the Swift app (`app/main.swift`).

## Your phone

The owner's iPhone or iPad is a remote for the Mac's swper, with no app to install. On the phone,
with Tailscale on, open `http://<the Mac's MagicDNS name>:47823/remote` in Safari (**Copy link** on
the **Your phone** row of the Environment panel puts it on the clipboard; Universal Clipboard pastes
it on the iPhone), then Share → **Add to Home Screen**. Code: `desktop/src/remote.rs` (mailbox and
routes), `web/remote/` (the phone page), "your phone as a remote" in `web/app.js`.

- **What it shows and does.** What swper is doing now (Ready, the working line, the task list,
  *BIGRIG is helping*, the overnight job's progress), the last reply in short, and every card that
  is waiting: run this command, apply this change (with the same warning when the chat has read
  personal data), ask_user questions (buttons or a typed answer), hand off to BIGRIG. It can send a
  message (queued exactly like typing on the Mac while it works, or a new reply when idle) and
  **Stop** (the reply, or the overnight job). No files, no settings: "Always run in this project"
  isn't offered on the phone.
- **Who can open it.** The same Tailscale listener as BIGRIG's (port 47823, on the Mac's Tailscale
  address only), so only the owner's own devices: a device someone else shared into the tailnet is
  refused (403), and nothing listens on the plain Wi-Fi or the internet. Because the phone's browser
  visits other sites too, the remote also checks the `Host` header names this Mac (no DNS
  rebinding), requires an `X-Swper: 1` header on its API and refuses what the browser marks cross-site (another
  site can't send it without a CORS preflight, which is refused), sends no CORS headers, and serves a
  strict CSP. Only over Tailscale: the Wi-Fi Noise channel (`wifi.rs`) never reaches `/remote`.
- **Plumbing.** The main window's page is the source of truth: approvals are Promises in `app.js`.
  It pushes a small snapshot to the host when anything in the chat changes (`remoteState`, at most
  every 400 ms, and every 10 s as a heartbeat); the phone long-polls `GET /remote/api/state?since=N`
  (answers at once on a change, else after 20 s). The phone posts `{kind: send|answer|stop}` to
  `/remote/api/act`; the host checks it against the snapshot (an answer only for a card that is
  waiting, only one of its own buttons or, for a question, typed text; a card answered once is gone),
  queues it, and nudges the page (`window.swperRemote`); the page also drains `remoteTake` every
  second while the phone has looked in the last minute, else every 10 s. An answer clicks the Mac
  card's own button, so the same Promise resolves. Every phone action is noted in the chat
  (*From your iPhone: Run it*), and a card answered there says *Answered on iPhone*.
- **Try it without a phone.** `cd desktop && cargo test remote` (routes, owner and Host rules, the
  mailbox). The page at iPhone size, light and dark, with a stand-in Mac:
  `node tests/ui_preview/shoot-remote.cjs build/remote-shots`. The Mac side in the UI preview:
  `index.html?remote=1` (the mock records `window.__remoteState`; put actions in
  `window.__remoteActs` and call `window.swperRemote()`).

## Anywhere on the computer: Option+Space and the menu bar

**Option+Space** brings up a small bar on whatever screen the pointer is on: one field, Return asks,
the answer streams into the bar, **Open in swper** (or Cmd+Return) continues the chat in the main
window, Esc puts it away and gives the keyboard back to the app you were in. Code:
`desktop/src/ambient.rs` (host), `web/bar.js` (page).

- **Design.** The bar is a second Tauri window on the *same page* (`index.html`, marked by an
  initialization script; `?bar=1` in the UI preview), so it shares `agent.js`, the model, the
  bridge and the page's CSP (network only to 127.0.0.1). `app.js` hands its helpers (`md`,
  `fileCard`, …) to `SwperBar.start` instead of booting the main chat. It answers here, on this
  computer, with the read-only personal tools only (files, calendar, mail): no project, nothing to
  approve. Its chats are saved to history only (`saveChat` with `historyOnly`), never over the main
  window's chat; "Open in swper" opens one there (`swperOpenChat`), or leaves it in Recents while
  the main window is working.
- **Menu-bar item** (the tray on Windows and Linux): one calm line, *Ready*, *Thinking…*,
  *BIGRIG is helping* or *Overnight job running*, from the `activity` op both pages send; then
  Open swper, Ask…, Quit. The Mac icon is a template image drawn in code.
- **Closing the window** hides it while there's a way back (the menu-bar item, the Dock), so the
  model stays warm; Quit is in the menu. Without a tray (some Linux desktops) closing quits, as before.
- **Degrades quietly.** If another app already has Option+Space, or the system has no global
  shortcuts (Wayland) or no tray, swper notes it in `swper.log` (`~/Library/Logs/swper/` on a Mac)
  and carries on; Ask… in the menu-bar item still opens the bar. No permission prompt is needed.
- **Check it by eye:** `tests/ui_preview/make.sh PORT KEY`, serve the folder, then
  `node tests/ui_preview/shoot.cjs http://127.0.0.1:8790 OUT --only bar-found`.

## How swper scales

Personal computers won by letting many people do small jobs on modest machines and combine them through shared files and version control. Big shared machines were kept for the jobs only they could do. swper works the same way. Each copy takes one small task on its own branch, checks it, and writes down its decisions and lessons as plain files in the project (`.swper/decisions.md`, `.swper/lessons.md`). Version control combines the work. Only the big shared jobs (full builds, evaluations, training) need bigger shared hardware.

## Known limits (v0.1)

- Development builds are ad-hoc signed: their first launch needs System Settings → Privacy & Security → Open Anyway. Releases made with `scripts/release.sh` are signed with a Developer ID, notarized and stapled, and open with no warning (see [RELEASING.md](RELEASING.md)).
- The model is not inside the app. Before an app's first launch, macOS checks its code signature and runs an XProtect scan over the whole bundle. With the 8 GB model inside, that took 35–40 s with nothing on screen, and the process existed but no window appeared. So the disk image carries the model in a hidden `.model` folder. On first launch the window appears at once, and swper copies the model to `~/Library/Application Support/swper/models/`, checking its SHA-256 as it copies, with a progress bar (about 15–60 s). If the disk image is no longer open, swper asks for it and carries on when it appears. `SWPER_MODEL` skips all of this. Uninstalling means deleting that folder as well as the app.
- Chats are saved on this Mac and listed under **Recents** in the sidebar, newest first. Click one to pick it up where it left off (with its project folder, if it's one you opened before and it's still there); the x next to it deletes it for good. If swper crashes or is killed mid-task, the chat comes back with **Resume** and **Retry**. Chats live in `~/Library/Application Support/swper/chat/` (`history/` and `transcripts/`), readable only by you, and never leave this Mac.
- Mail goes through Apple Mail's scripting interface (macOS asks once to let swper control Mail). It searches subjects and senders of the inbox and sent mail, then reads the messages found. If Mail wasn't open it opens briefly and closes again. Other mail apps and webmail aren't covered. Why not read the mail files directly: macOS keeps `~/Library/Mail` behind Full Disk Access (a trip to System Settings that unlocks everything on the disk), and Spotlight doesn't give mail messages to other apps.
- File search covers what Spotlight indexes in the home folder (not `~/Library`, hidden folders or apps). macOS asks once per protected folder (Desktop, Documents, Downloads). `.xlsx` and `.numbers` files are found, but their contents can't be read yet.
- Calendar and mail permissions are tied to the app's signature. With ad-hoc signing, a rebuilt app asks again.
- Spreadsheets: CSV only. `.xlsx` and `.numbers` need File > Export > CSV first.
- On timeout, only the top shell process is killed. Background children of a command can survive.
- Apple Silicon Macs with 16 GB or more; other Macs get a plain explanation. The Windows and Linux builds are previews. The agent loop and test harness already run on Windows.
