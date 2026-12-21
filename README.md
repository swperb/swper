# swper

**Your own AI, on your own computer. Free, private, no account.**

swper is an AI assistant that runs entirely on your computer. What you ask, and what it reads
to answer, never leaves the machine. There's no subscription and no usage limit, and once it's
set up it works with the internet off.

**[Download swper](../../releases/latest)**: Mac with an Apple chip, signed and notarized.
Windows and Linux are previews.

| | Mac | What you get |
|---|---|---|
| **Minimum** | Any Mac with an Apple chip (M1 or newer), even 8 GB | A lighter version: fine for finding files, short questions and writing; simpler, slower answers |
| **Recommended** | 16 GB of memory or more | The full swper: better answers, longer documents, code |

swper never refuses a Mac that can run it. It picks the version that fits, and tells you once
if it's the lighter one.

### Installing

- **Mac:** open the `.dmg` and drag swper to Applications.
- **Windows:** run `swper_VERSION_x64-setup.exe`. It installs for you alone, with no admin
  prompt. swper isn't code-signed on Windows yet, so the first time, Windows shows "Windows
  protected your PC": click **More info**, then **Run anyway**. An NVIDIA card with 8 GB or more
  makes it fast: swper runs llama.cpp's CUDA build on it (NVIDIA driver 551.61 or newer), and its
  Vulkan build where CUDA can't run. The first start on an RTX 50 card takes a few extra minutes
  while the driver prepares the GPU code. Without a GPU it runs on the processor, more slowly.
- **Linux:** make the `.AppImage` executable and run it, or install the `.deb`.

On first launch swper downloads the model that suits your computer (6–10 GB) and checks it
against a pinned SHA-256. To check the installer itself, compare it with `SHA256SUMS` on the
release page: `shasum -a 256 FILE` on Mac and Linux, `Get-FileHash FILE` in PowerShell.

## What you can ask

- "When's my next dentist appointment, and where?" *(your calendar)*
- "Did my refund for the boots come through?" *(your mail)*
- "Where's that budget spreadsheet from a few years ago?" *(your files)*
- "Summarize this school form in three bullet points." *(attach any document)*
- "This test fails. Find out why and fix it." *(open a project folder; you see every change and can undo it)*
- "Add an export button tonight." *(an overnight job: it works on its own copy and leaves you a morning report)*

It can read your files, calendar and mail, but it can't change, send or delete them. In a
project, every edit shows with an Undo button, and it asks before running a command.

## Your computers, as one

Have a desktop with a big graphics card at home? swper on your laptop notices it, on your
Tailscale or on the same Wi-Fi, and asks once: *"Would you like to hand this off to BIGRIG?"*
On Wi-Fi you pair once by typing the 6-digit code it shows, like AirDrop; there are no IP
addresses, SSH keys or passwords. The bigger computer only does the thinking. Your files stay on
the laptop, every step still runs there, and if the desktop goes to sleep or starts a game, swper
finishes the job on the laptop. You can also press **Option+Space** anywhere on the Mac to ask a
quick question.

For code it works the way you would: it finds the project's own build and test commands
(`make test`, `cargo test`, `dotnet test`, `swift test`, `npm test`, `ctest`, `fpm test`, …), runs
them in a sandbox without the internet, reads the errors, fixes them, and saves a checkpoint each
time they pass, so it can always go back to the last version that worked.

## Your privacy, in plain words

- **Nothing you type or open is sent anywhere.** The AI model runs on your computer.
- **Your other computers, only if you say yes.** If one of your own computers on your own
  Tailscale is stronger, swper may ask *"Would you like to hand this off to BIGRIG?"* for a big task.
  Say yes and the conversation goes to that computer of yours, encrypted, to be thought about there;
  your files, commands, mail and calendar stay here. Nobody else's computer is ever asked.
- **It goes online for three things only:** downloading the model once on first launch (1.4–10 GB
  depending on the Mac, checked against a fingerprint), checking for updates (you can turn that off), and Gmail, if you
  choose to connect it.
- **No account, no tracking, no telemetry.**
- **The model keeps its normal safety training.** Nothing is stripped out.
- **It's open source** under Apache-2.0, so anyone can check these promises.

## Why it matters

Today's AI is rented: it runs in someone else's data center, sees everything you send it, and
bills you every month. Small open models are now good enough to do real work on an ordinary
laptop. swper is the missing piece: **an operating system for local AI**.

Think of the model as the processor. swper is the operating system around it: the tools, the
memory of your project, the checks that prove the work is right, and the setup that fits itself
to your hardware. Like Windows on a PC, it reads the machine and configures itself (on a Mac
with 32 GB it uses a near-full-quality model; on a 16 GB laptop, a smaller one), so you never
pick a model. You just get your task done.

- **Measured, not claimed.** Every change to swper is checked against an eval suite of everyday
  tasks, including held-out checks it never sees while it works. The shipped settings pass all
  13 core tasks on a 24 GB Mac ([EVAL.md](EVAL.md)).
- **It gets better by itself.** swper can propose improvements to its own instructions overnight,
  and keeps one only if the scores go up. A person reviews every change before it ships.
- **Yours to change.** Turn on Developer Mode (in the swper menu; on Windows and Linux, the ⋯ menu) and
  swper runs your own copy of itself, which it changes when you ask: new instructions, new
  tools. It asks before each edit, and turning it off goes back to the release, which changes
  only through reviewed, tested updates.
- **Free for people, built for companies too.** Personal use stays free. Companies will be able
  to buy managed installs, admin controls, a shared model server on their own network, and
  support. That's the plan, not a product yet ([ROADMAP.md](ROADMAP.md)).

## For developers

swper is a small, readable codebase: a [Tauri](https://tauri.app) desktop app (Rust) around a
shared web page whose agent loop (`web/agent.js`) is the same one the evals run. The model is
[Qwen3.5-9B](https://huggingface.co/Qwen/Qwen3.5-9B) (Apache-2.0), or
[Qwen3.5-35B-A3B](https://huggingface.co/Qwen/Qwen3.5-35B-A3B) on 64 GB Macs and 24 GB GPUs, run by
[llama.cpp](https://github.com/ggml-org/llama.cpp) on 127.0.0.1 with a random key.

- **Start here:** [CONTRIBUTING.md](CONTRIBUTING.md) covers the architecture, building, tests,
  the safety model in detail, overnight jobs and Gmail setup.
- **Evals and self-improvement:** [EVAL.md](EVAL.md).
- **Which model on which machine:** [INSTALL-DESIGN.md](INSTALL-DESIGN.md).
- **Releases, signing and updates:** [RELEASING.md](RELEASING.md).
- **Where it's going:** [ROADMAP.md](ROADMAP.md).
- **Security problems:** report them privately, see [SECURITY.md](SECURITY.md).
- **Bugs and failed tasks:** every chat has an ID, and **Help → Report a Problem…** fills in an issue.

## Known limits

- Mac: Apple Silicon. Below 16 GB it runs a smaller model (4B, or 2B under 8 GB): it works,
  but answers are simpler. Intel Macs can't run it yet. The Windows and Linux builds are previews, not yet code-signed
  (see [Installing](#installing) for the one-time Windows warning).
- It's a 9B model: strong on everyday tasks and focused code changes, and it can still be
  wrong. It shows its work, so check it.
- Spreadsheets are read as CSV; `.xlsx` and `.numbers` need exporting first.
- The full list is in [CONTRIBUTING.md](CONTRIBUTING.md#known-limits-v01).
