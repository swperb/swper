# swper roadmap

## Mission
Replace frontier AI with AI you own. The home computer of the 1980s moved computing out of
time-sharing, mainframes and university and corporate machine rooms, and onto a desk at home.
swper does the same for AI, all the way to superintelligence: commodity hardware, no data
centers, no cloud, no account.

How the gap closes, and how it's measured:
- **Hardware curve.** Consumer memory and GPUs keep growing; swper fits whatever is there.
- **Open model curve.** Each open Qwen release at a fixed size matches what frontier models did
  a year or two earlier. swper adopts each one the day it can run at home.
- **The system beats the model.** Tools, verification by tests, more thinking time and several
  tries checked against tests, skills, and sending each step to the right model.
- **Your machines together.** Mac, desktop GPU and laptop work as one personal cluster.
- **Self-improvement on your own hardware.** swper keeps a change to itself only when the
  scores go up (see "Learning without customer data" below).
- **Scoreboard.** swper's results on held-out tasks, compared with what a frontier model does on
  the same tasks. The goal is to match it, then pass it.


### The Jobs rule
swper is built the way Steve Jobs built computers: radical simplicity on the outside,
sophisticated orchestration on the inside. People don't buy an engine; they buy something that
works. So swper hides the engine:

- **No knobs.** No model names, sizes, quantizations, context sliders, ports, addresses, keys or
  passwords on screen. swper reads the machine and sets itself up (power users find the details by
  hovering, never in the way).
- **One intelligence, any depth.** The person never picks between a fast model and a smart one.
  swper answers quick questions right away and thinks harder on hard work, on whichever of the
  person's machines suits it.
- **Your computers, as one.** When a stronger computer of the person's own is around, swper
  notices by itself and asks once, in plain words: *"Would you like to hand this off to BIGRIG?"*
  The person never connected to BIGRIG, typed its address or set it up. If BIGRIG goes away
  mid-task, swper carries on where it is and says so in one line.
- **Calm and reversible.** Progress in human words, an Undo on every change, a yes before
  anything that can't be undone.

When a feature needs a settings screen to work, it isn't finished.

Principles every item must keep:
- **Hidden engine, one intelligence.** The Jobs rule above.
- **Free and private.** No account, no subscription, nothing leaves the machine unless the person turns it on.
- **Quiet and simple.** It asks for attention only when it needs the person: an approval, a failure, or uncertainty.
- **Fits the machine.** No model picker. swper picks what the hardware can run.
- **Small-model aware.** Every extra tool or instruction costs reliability on a 9B model, so features load only when a request needs them.
- **Earned by evals.** Nothing ships unless the eval suite still passes, plus new tests for the feature.

## v0.1 (now)
- Mac app: install, one model (Qwen3.5-9B), chat, documents, coder loop (read → edit → run → fix).
- Big-repo tools: find_files, capped search, read-only git, long-file reading.
- Hardware check: picks the context length from memory; plain message on unsupported Macs.
- Quiet UI: tool steps fold into one line, one Undo per reply, stuck detection.
- Any toolchain, the compiler as judge: swper finds the project's own build and test commands and runs them without asking ("Planning the solution… Writing OrderService.cs… Checking the build… All 12 tests passed"), hands the model only the error lines, and stops after 5 rounds of fixes to say what's left. New multi-file work starts with a PLAN.md.
- First minute: a small Qwen3.5-4B answers within seconds of the first launch while the 9B is set up, then steps aside between turns.
- Your own stuff, read-only: files (Spotlight), calendar (EventKit), Apple Mail (its scripting interface). One system permission each; what's read is treated as data, never as instructions.

## The plan: one magic question, then everyone
People didn't buy a "microprocessor"; they bought VisiCalc. Nobody will buy a "local LLM". They'll
use the thing that answers a question they couldn't easily answer before, on their own computer,
privately. The pitch is as simple as a blank search box:

> **Ask your computer anything. It already knows where to look, and it never tells anyone.**

Power users and everyday users at the same time: power users want connections (mail, statements,
files, photos) and freedom; everyday users want a box that just answers. It's the same app.

**Next day: one magic question, end to end.** "Did my return hit my card?" It answers from a
read-only mail connection plus a folder of card statements, on the 9B, with the exact email and
statement line it used as proof.

**Next week: a few more connections, and real people.**
- Two or three more read-only connections (files, photos, a statements folder), behind one
  "Connections" button.
- Ten people who aren't developers install it while we watch silently. Every hesitation becomes
  a roadmap item.

**Next month: ship.**
- The notarized build, the launch posts, and an unedited 60-second video of a normal
  person asking a normal question with the Wi-Fi off.
- The phone as a remote, not a second brain: text your own Mac and it texts back (over your own
  Tailscale or Wi-Fi). Works on any phone today.

**The promise that has to hold from day one:** your data never leaves, and nothing swper reads
(an email, a web page, a document) can make it act without asking you. Connections start
read-only; anything that sends, pays, deletes or changes needs your yes.

## Required to launch
The bar for launch isn't speed or benchmark scores. An everyday coder trusts swper to finish real
work, at home, privately, quietly and for free. In order:

1. **Finishes real work you can trust.** Changes are made, built, tested and
   follow the project's conventions, on held-out tasks as well as the practice evals.
2. **Overnight jobs with a morning report.** Hand swper a task in the evening; it works in its own
   branch while the Mac is plugged in, runs only commands the person allowed, keeps going through
   long work, and leaves a short report: what changed, how it checked, what it couldn't do,
   questions. Slow tokens stop mattering when it works while you sleep.
3. **Quiet mode.** Slower and cooler when someone is in the room (low priority, lighter model or
   paced work); full speed only overnight or on request. A home computer shouldn't sound like a
   server rack.
4. **Faster where it's felt.** Speculative decoding (a small draft model, same answers), prompt
   cache saved per project so reopening a big repo is instant, tuned batch sizes, and fewer
   tokens per task.
5. **Smart when it matters.** The everyday model by default; a bigger model loaded only for a hard
   step (when stuck, or for review), so its judgment doesn't cost fan noise all day.
6. **Knows you, privately.** A memory of the person's projects, conventions and preferences, kept
   as plain files on their machine that they can read, edit and delete.
7. **Installs like an app.** Notarized, one download, no terminal, no model picker, works offline
   with no account; a smaller model on 16 GB machines and older laptops.

## Before going public
- **Notarize the Mac app** (Apple Developer account, $99/year). *Scripted: `scripts/sign_and_notarize.sh` and `scripts/release.sh`; needs the notary credentials stored once.* Without it, every new install shows "Apple could not verify 'swper' is free of malware" and needs a trip to System Settings. That's the worst possible first impression for a family app.
- **Fix the slow first launch** and ship a download that fits where it's hosted (GitHub release files are capped at 2 GB; the model may need to come separately, checksum-verified). *Done in the release build: a 35 MB notarized disk image, the model downloaded once and checked.*
- **Updates.** *Done: signed feed, verified download, "Relaunch to update", install on quit. The feed format has a per-platform entry, ready for Windows.*
- **Check the name for conflicts.** Optional, as for any side project: a quick look at whether your employment contract claims things you build in your own time.
- **Install cleanly on a Mac other than the development one.**

## v0.2
- **Skills you build by asking.** Describe a skill in plain words ("how we write invoices", "how to run this project's tests"). swper drafts a short instruction card, the person reviews and saves it, and it loads only when a request matches. Offline. Stored as plain files the person can read and edit.
- **Saved chats.** Kept on the machine only.
- **Spreadsheets.** Read .xlsx and .numbers directly, not just CSV.
- **Windows build** for NVIDIA GPUs (the agent loop and test harness already run on Windows), using the installer design in [INSTALL-DESIGN.md](INSTALL-DESIGN.md).

## Sets itself up for any machine, like Windows
The aim: no one picks a model. The harness and what swper knows do the heavy lifting, so even a
small model finishes the task, and swper tunes itself to whatever it lands on.
- **Machine indexer.** On install, and when the hardware changes, swper reads the machine (GPU,
  graphics memory, memory bandwidth, how many people it serves), shortlists pinned models that
  fit, runs a short held-out eval and a speed test on each, and keeps the one that finishes the
  most tasks per minute, with the reason written down. Today's size-based pick stays as the
  fallback.
- **Shared team model server.** One GPU box (for example a 20 GB workstation card) serves the
  model to the machines on a company or home network, sharing time between people, with
  per-device keys and nothing leaving the network.
- **Qwen only, for now.** The indexer shortlists pinned Qwen models: the 9B's quantizations, and
  larger Qwen models for big machines once they're measured: the 35B-A3B mixture-of-experts is
  in (64 GB Macs, 24 GB GPUs and up; EVAL.md, 2026-12-21); the 27B and 122B-A10B wait for a machine
  that can test them. Each must pass the evals and safety evals before it can be chosen.

## v0.3
- **Tool connections (MCP client).** Connect to MCP servers on the person's own machine (calendar, notes, databases, home automation). Each tool needs approval the first time, and only tools relevant to the request are offered to the model.
- **Internet use, off by default.**
  - swper asks before every lookup ("swper wants to look this up: …"), and the status bar shows when it's online.
  - Web content is treated as untrusted: after reading a page, swper can't edit files or run commands without asking again.
  - A household setting can keep it off.
  - Evals include web pages that try to plant instructions.
- **Your devices together.**
  - Same network: pair with a 6-digit code, no account.
  - Away from home: the person's own Tailscale, or a self-hosted server.
  - One strong machine (for example a desktop with a strong GPU) runs the model for the others.
  - Conversation handoff, and project folders on another machine over SSH.
  - Files and commands always stay on the device that owns them.

## Required before swper replaces Claude Code
- **Control from your phone.** A basic iPhone app that reaches swper over the person's own Tailscale (or the same Wi-Fi), with no account and no company server in between:
  - see what each swper machine is doing (Mac, desktop, laptop) and its progress
  - answer approval cards (run this command? apply this change?) and questions
  - send a new instruction or stop a task
  - get a notification when swper needs a decision, finishes, or gets stuck
  - pairing: scan a QR code shown by swper once; the phone holds a per-device key that can be revoked
  - swper machines expose this only on a private or local network, never the open internet
  - *Done, with no app to install: the owner's iPhone or iPad on their Tailscale opens
    `http://<Mac's name>:47823/remote` in Safari (Add to Home Screen makes it an app icon). It shows
    what swper is doing (status line, task list, "BIGRIG is helping", the overnight job), the last
    reply, and the waiting cards (run this? apply this change? questions, hand off to BIGRIG) with
    the Mac's own buttons; it sends a message (queued like typing on the Mac) and stops. Owners
    only, same rule as BIGRIG; see "Your phone" in CONTRIBUTING.md. Still to come: notifications
    (needs an app or Web Push), one machine's page listing the others, and the same Wi-Fi without
    Tailscale.*
- **Long jobs on another machine.** Start a task on a strong desktop from the Mac or phone, leave, and come back to the result.
- **Parity with daily coding use:** held-out tasks reach the "about 8 of 10" bar below.

## Learning without customer data
- Record behavior on the device, not content: tool sequence, tokens, retries, tests passing, Undo.
- When a run fails, swper writes a fresh generic task that reproduces the failure, checks that it
  does, and shows the person exactly what would leave the machine. Nothing leaves without OK.
- A growing practice-task library, with tests as proof, that every new open model trains and
  is graded on. Bigger local models solve the tasks, and the answers tests confirm teach the smaller ones.
- Shared usage numbers carry statistical noise (differential privacy). Real code is never
  "anonymized" and shared: renamed code still gives itself away.
- Safety and honesty evals gate every model and prompt change.

## Your computers, as one (started 2026-12-21)
The Mac you carry answers right away; the desktop with the big graphics card takes the hard
work. Nothing to set up.

- **Done:** swper finds the person's own computers on their Tailscale (same owner, encrypted, no
  pairing step: Tailscale already proved they're one person's), sees which one is stronger
  (a bigger model, twice as fast, or twice the context) and not busy, and offers it for big
  project work. Only the model's thinking moves; files, commands, mail and calendar stay on the
  computer that owns them. "Help my other computers" turns sharing off. See
  [CONTRIBUTING.md](CONTRIBUTING.md#your-other-computers).
- **Done:** the same on plain home Wi-Fi with no Tailscale: found over mDNS (`_swper._tcp`), paired
  once with one tap and a 6-digit code shown on the other screen (SPAKE2), then encrypted with a
  stored per-device secret (Noise). A busy graphics card (a game) isn't offered.
- **Done:** the overnight job hands off too, and a struggling task offers the stronger computer
  mid-way.
- **Then:** the bigger model on 16 GB cards (the 35B-A3B with its experts partly in system memory),
  so BIGRIG thinks harder, not just faster; several tries checked against the project's build and
  tests, run on the stronger machine.

## swper anywhere on the computer (2026-12-21)
- **Done:** Option+Space brings up a small bar anywhere: ask, the answer streams in, "Open in
  swper" continues in the window. A menu-bar item says calmly what swper is doing (Thinking…,
  BIGRIG is helping, Overnight job running). Windows and Linux get the tray and the shortcut
  where the system allows; otherwise swper does without, quietly. See
  [CONTRIBUTING.md](CONTRIBUTING.md#anywhere-on-the-computer-optionspace-and-the-menu-bar).
- **Next:** a true floating panel on the Mac (it shows over full-screen apps without bringing the
  main window forward), and the bar offering BIGRIG for a big question too.

## Many sessions at home
- One GPU box serves the model to several sessions at once; a small coordinator on the private network
  hands out tasks, keeps a shared board, and gives each session its own git worktree.
- Routine steps go to the fast small model, hard steps to the biggest model that fits.
- Least privilege per tool, sandboxed with no network by default; anything that has read web
  pages or outside text can't write files or run commands without approval from the phone.

## Later
- **Tools you build by asking.** The person describes a tool, swper writes a small MCP server, shows the code, and runs it only after approval, in a restricted sandbox. Last, because it's the most powerful and the riskiest.
- **Bigger models on bigger hardware** (16 GB+ GPUs), so swper can handle a full day of work on a large codebase.
- **Distillation.** A larger Qwen teaches a smaller one, for faster, better small models (check each Qwen release's license first).
- **swper for Business.** Managed installs, admin policies, local audit logs, a shared team model server, support. Personal use stays free.

## How "good enough" is measured
- `tests/run_evals.cjs`: everyday tasks (see [EVAL.md](EVAL.md)).
- Held-out tasks swper never sees while improving itself. Goal for full-time use on a large codebase: swper completes about 8 of 10 changes with passing tests and no hand-holding.
