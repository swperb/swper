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


Principles every item must keep:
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
- Ten people who aren't developers install it while we watch silently, and ten from the first
  target group (see "Who cares, and how we find out"). Every hesitation becomes a roadmap item.
  A week later: who came back on their own?

**Next month: ship.**
- The notarized build, the launch posts, and an unedited 60-second video of a normal
  person asking a normal question with the Wi-Fi off.
- The phone as a remote, not a second brain: text your own Mac and it texts back (over your own
  Tailscale or Wi-Fi). Works on any phone today.

## Who cares, and how we find out
Most people say they care about privacy and then paste their tax return into a chatbot anyway.
"Runs locally" excites engineers and nobody else. So the pitch leads with the outcome, and
privacy is the reason to believe it:

> **Ask about your own stuff: mail, files, statements. Free, no limits.**
> It's safe to hand over your bank statements because they never leave your computer.

Privacy is what lets swper touch the data that makes it useful. The line that ties it together:
**AI that works for you, not on you.** Much of what people see of the AI buildout (data centers,
job worries, scraped work, slop) feels like something done to them. swper answers what it can:
no data center, none of your data taken, nothing to rent. It doesn't answer everything (its
models were trained on public text like every large model), and we say so rather than claim to
be "the good AI".

Who has a problem only swper solves, ranked by how sharp the pain is:
1. **People who aren't allowed to use cloud AI.** Lawyers, doctors, therapists, accountants,
   government contractors, employees of companies that ban it. Today they go without, or use it
   secretly. *This group pays* (see "How swper makes money").
2. **Developers who hate the bill.** Free, unlimited, works overnight. *This group spreads it:*
   they're the ones family members call for tech help.
3. **People with sensitive personal documents:** statements, medical records, tax returns,
   immigration forms. The exact documents the magic question needs.
4. **People who can't or won't pay every month.** Students, and much of the world outside the
   US and Europe.
5. **People with bad or no internet.**

Where swper wins against the AI built into the operating system: it reads Gmail as well as
Apple Mail, runs on Windows and Linux too, does overnight coding jobs, and shows the exact
email, file or line behind every answer. Apple won't do most of that.

**The test.** "Who cares?" is settled by behavior, not opinions.
- First group: regulated professionals (sharpest pain, and where the paid tier is). Second:
  developers, for word of mouth.
- Put it in front of ten of each, and watch silently.
- **The number that counts: do they come back a week later without being reminded?** Also ask
  "how would you feel if you could no longer use swper?" About 40% "very disappointed" means
  there's something. "Neat" means there isn't yet.
- **The grandma test, measured:** seconds from download to first useful answer, for someone who
  has never heard of swper. Tracked like an eval score, and it only goes down.
- If no group comes back, we learn that before another year of work. If one does, that's who
  the company is built around.

**What keeps people (more than polish, which anyone can copy):** swper knows their stuff (the
file index, skills, decisions and lessons, chat history, and later their machines working
together), so it gets more useful the longer they use it. All of it stays in plain files they
can read, take with them or delete. People stay because it's useful, never because leaving is
hard.

## How swper makes money
The open source playbook: individuals spread it for free; organizations pay for control.
- **Free for people, for good.** No account, no subscription, no ads, no limits, no features
  held back from personal use. This is a principle, not a trial.
- **swper for Business** (the paid tier): fleet installs, admin policies (which connections are
  allowed, which commands may run), local audit logs, a shared model server on the company's
  own network, connections to business systems, and support. Its selling point is the same
  promise: AI that physically can't send company data to anyone.
- **Possible paid conveniences that stay private,** only if people ask for them: for example, an
  end-to-end encrypted relay for reaching your own Mac from your phone, for people who don't
  want to set up Tailscale. Never anything that sees what you ask.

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
- **swper for Business.** Managed installs, admin policies, local audit logs, a shared team model server, support. Personal use stays free. Who it's for and why: "How swper makes money" above.

## How "good enough" is measured
- `tests/run_evals.cjs`: everyday tasks (see [EVAL.md](EVAL.md)).
- Held-out tasks swper never sees while improving itself. Goal for full-time use on a large codebase: swper completes about 8 of 10 changes with passing tests and no hand-holding.
