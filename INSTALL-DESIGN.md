# Installing swper: fit the machine, never ask

swper checks the computer itself and picks the model size and context length,
so the person never has to know what "Q4_K_M" means. Like Windows 98 or XP, it publishes a
**minimum** (what runs at all, for small tasks) and a **recommended** setup (what runs it
well), but it never refuses a machine that can technically run it: a smaller machine gets a
smaller model, and is told once, in plain words, that it has the lighter version. Only a
machine with no engine at all (an Intel Mac today) is turned away, calmly, before any download.

| | Mac | PC |
|---|---|---|
| Minimum | Apple Silicon, any memory (2B under 8 GB, 4B at 8–15 GB) | 8 GB of RAM, no GPU needed (4B on the CPU; 2B below 8 GB) |
| Recommended | Apple Silicon, 16 GB or more (9B) | NVIDIA GPU with 8 GB or more, or 16 GB of RAM (9B) |
| Best | Apple Silicon, 64 GB or more (35B-A3B) | NVIDIA GPU with 24 GB or more, such as a 4090 or 5090 (35B-A3B) |

## What is checked

| Check | Mac (v0.1) | Windows (planned) |
|---|---|---|
| Chip / GPU | Apple Silicon required (Metal). On Intel Macs the window opens and explains, instead of macOS's "can't be opened" error. | NVIDIA: dedicated VRAM via `nvidia-smi` or DXGI. AMD and Intel GPUs: Vulkan build. No GPU: CPU fallback, with a warning that it will be slow. |
| Memory | Total unified memory (`hw.memsize`) | System RAM plus dedicated VRAM |
| OS | macOS 13.3+ (enforced by Info.plist) | Windows 10 22H2+ / 11 |
| Disk | Checked by the disk image size (about 9 GB) | Installer checks free space before copying |

## What it picks

From 16 GB up the model is Qwen3.5-9B; only the precision and the context length change.
Below that it is Qwen3.5-4B, or 2B under 8 GB. Above it, from 64 GB on a Mac and 24 GB on an NVIDIA
card, it is Qwen3.5-35B-A3B: a mixture-of-experts model that holds 35B weights but reads only about
3B of them per word, so it writes faster than the 9B while doing better on the evals (EVAL.md). swper takes the best one the machine can run (`desktop/models.json`, picked in `desktop/src/installer.rs`).
A model that's already installed is kept, so nobody downloads another 6–10 GB just because a
better fit exists.

| Machine | Model file | Context | Why |
|---|---|---|---|
| Mac, 96 GB or more | Qwen3.5-35B-A3B Q8_0 (37.8 GB) | 256K | About 45 GB in all (estimated; not yet measured on such a Mac) |
| Mac, 64–95 GB | Qwen3.5-35B-A3B Q8_0 | 128K | About 42 GB in all (estimated); the 4B, then the 9B answer while it downloads |
| Mac, 48–63 GB | Q8_0 (9.8 GB) | 256K | Near the original model's quality; about 18 GB in all |
| Mac, 32–47 GB | Q8_0 | 128K | About 14 GB in all |
| Mac, 24–31 GB | Q6_K (8 GB) | 128K | About 11.5 GB: inside the 16–18 GB budget on a 24 GB Mac |
| Mac, 16–23 GB | Q6_K | 32K | About 8.5 GB, leaving the rest for macOS and apps |
| Mac, 12–15 GB | Qwen3.5-4B IQ4_XS (2.7 GB) | 16K | About 4.3 GB in use (measured 2026-12-20); "the lighter version" note once |
| Mac, 8–11 GB | Qwen3.5-4B IQ4_XS | 8K | Leaves macOS room on an 8 GB Mac; not yet measured on one |
| Mac, under 8 GB | Qwen3.5-2B Q4_K_M (1.4 GB) | 8K | Runs anywhere; simple tasks only. Not yet measured |
| Mac, Intel | — | — | No llama.cpp build for Intel Macs yet: a calm "not yet" screen, no download |
| PC, NVIDIA 48 GB or more | Qwen3.5-35B-A3B Q8_0 (37.8 GB) | 128K | Whole model and context on the GPU |
| PC, NVIDIA 32–47 GB (5090) | Qwen3.5-35B-A3B Q5_K_M (25.9 GB) | 128K | About 29.5 GB on the GPU |
| PC, NVIDIA 24–31 GB (3090, 4090) | Qwen3.5-35B-A3B IQ4_XS (19.7 GB) | 64K | About 22 GB on the GPU, leaving room for the screen |
| PC, NVIDIA 16–23 GB | Q8_0 | 128K | Whole model and context on the GPU |
| PC, NVIDIA 12–15 GB | Q6_K | 64K | Whole model on the GPU |
| PC, NVIDIA 8–11 GB | Q4_K_M (6.2 GB) | 32K | Whole model on the GPU |
| PC, 4–7 GB GPU | Qwen3.5-4B IQ4_XS | 32K | Whole model on the GPU |
| PC, no usable GPU, 16 GB RAM or more | Q4_K_M | 32K–256K, by memory | Works, but slow |
| PC, no usable GPU, 8–15 GB RAM | Qwen3.5-4B IQ4_XS | 8–16K | Slow but private |
| PC, no usable GPU, under 8 GB | Qwen3.5-2B Q4_K_M | 8K | Simple tasks only |

After that, the machine indexer (`desktop/src/indexer.rs`) runs the model the way this computer
can: it records the processor, memory and GPU, lets llama.cpp split the model between GPU and CPU
when the GPU can't hold all of it (`--fit`), halves the context if the model server can't start
with it (and remembers what worked), and times a short prompt to measure real reading and writing
speed. All of it is kept in `machine.json` in swper's data folder, shown in the Environment panel
(hover for the reasons), and done again when the hardware changes.

Graphics memory is read with `nvidia-smi`; other GPUs count as none for now. All the files are
bartowski's quantizations at pinned commits, checked by size and SHA-256 before use.

Measured (2026-12-19): the 9B's context costs about 1 GB per extra 32K tokens, because only
some of its layers keep a growing cache. An Apple Silicon Mac with 24 GB reads a prompt at about 900 tokens a
second and writes about 36 a second, so swper keeps the model server's prompt cache intact: it
trims old tool output rarely and in one deep cut, never a little every step.

The 35B-A3B's context costs less still, about 0.7 GB per 32K: 10 of its 40 layers keep a cache
(2 heads of 256 values each; read from the model file, 2026-12-21).

### Big machines: never wait for the big model

The 35B-A3B is 20–38 GB, so it is never on the disk image and always downloaded. On a machine that
keeps it, the first launch goes 4B → 9B → 35B-A3B: the 4B answers within seconds (or minutes, on a
download install), the 9B takes over between turns once it's in place, and the 35B-A3B takes over
the same way when its download finishes, then the two smaller ones are deleted. If swper quits part
way, the next launch answers with the 9B and carries on with the download. An existing install on
such a machine gets the same: its 9B answers while the 35B-A3B downloads behind it. Nothing new is
on the main screen: the status line says "finishing setup N%" while a download runs, as before,
and the model's name is only under "this computer" in the Environment panel. When both models fit
in memory at once, the new one loads while the old one still answers; otherwise the old one stops
first, which takes a few seconds between turns.

In code: `"big": true` in `desktop/models.json` and `installer::step_for` (PCs), the `big` tier in
`HardwareProfile.fit` and `ModelInstaller` with the `SwperBigModel` Info.plist keys that
`scripts/build_app.sh` writes (Macs).

Not chosen, for now: Qwen3.5-27B (dense; pinned at bartowski `d7b113c4`, Q4_K_M 18.0 GB, Q8_0
29.1 GB) and Qwen3.5-122B-A10B (pinned at `fec8b222`; its Q4_K_M is 77.6 GB in two files, for a
128 GB Mac). The 27B ran at under 1 token a second on the 24 GB build Mac, partly on the processor,
so it couldn't be evaluated there; the 122B doesn't fit at all. Each joins only after passing the
evals, safety evals included, on a machine that holds it. Until then a 128 GB Mac gets the
35B-A3B with 256K of context.

## The whole range: one swper, every machine

The north star is personal superintelligence that scales down. The same swper fits itself to
whatever it lands on, the way the same Windows ran on a family PC and an office workstation.
The system around the model (outline, notes, tests as proof, stuck detection, distilled small
models) is what carries quality down to small machines.

| Tier | Example | Model (today) | Context | Role |
|---|---|---|---|---|
| Server | Several large-memory boxes on a home or office network | The biggest open Qwen that fits, split across boxes | 256K+ | Serves the others; teaches the small models (distillation) |
| Workstation | Desktop with a 24–32 GB GPU (4090, 5090), or a Mac with 64 GB or more | Qwen3.5-35B-A3B | 64K–256K | Fastest single machine |
| Laptop | Apple Silicon Mac, 16 GB or more | Qwen3.5-9B Q6_K | 128K | The everyday machine |
| Laptop with a small GPU | 8 GB of VRAM | Qwen3.5-9B Q4_K_M | 32K | Whole model on the GPU |
| Older PC or Mac | 8–16 GB RAM, no usable GPU | Qwen3.5-4B, or 2B under 8 GB | 8–16K | Finding files, writing, simple questions; slow but private |

When several of these are on the same network, a small machine can borrow a bigger one's model
(see ROADMAP: your devices together), but every tier must work alone.

### Data-center GPUs (H100 and up): the team model server, not a laptop row

An H100 (80 GB), H200 or a box of them is not a computer someone sits at, so it gets no row in the
tables above and swper doesn't pick a model for it the way it does for a Mac or a PC. It's the
roadmap's **shared team model server**: one machine on a company or home network that serves the
model to everyone's swper, with per-device keys and nothing leaving the network.

- **What runs on it.** The same rule as everywhere: a pinned Qwen that has passed the evals and the
  safety evals. An 80 GB card holds the 35B-A3B Q8_0 (37.8 GB) with room for many people's
  context at once; the 122B-A10B Q4_K_M (77.6 GB) needs two 80 GB cards or one 141 GB card. Neither
  the 122B nor the server's own numbers (many people at once, not one) are measured yet.
- **What it changes for the person.** Nothing on screen. Their swper keeps its own model, picked
  from the tables above, and works alone when the server can't be reached (on a train, at home);
  when it can, hard steps can go to the bigger model.
- **What it needs that a laptop doesn't.** Sharing time between people (one queue, several
  requests at once), a key per device that an admin can revoke, a local log of who used it, and
  limits on context per person. It starts from the same pinned `llama-server`; a server built for
  many users at once (vLLM, for example) is an option to measure, not a default.

This is planned work (ROADMAP: shared team model server, swper for Business), not part of v0.1.

## Packaging

- **Mac:** one disk image: the app (34 MB) plus the Q6_K file and a small Qwen3.5-4B (IQ4_XS, 2.7 GB) in a hidden folder next to it. The window opens at once. The first launch copies the 4B (checksum-checked, a few seconds) and answers with it, copies the 9B behind it, and switches between turns; then the 4B is deleted. The status line shows "finishing setup N%" meanwhile, nothing more. The context length is picked at launch from the table. Everything is in the box, and it works offline from the first launch.
- **Mac release download (scripts/release.sh):** the same app, notarized, in a disk image of about 35 MB (GitHub release files are capped at 2 GB). The first launch downloads the 4B first (2.7 GB) and answers with it, then the 9B behind it, each once from a pinned Hugging Face commit, resumable, kept only if its size and SHA-256 match Info.plist. Macs under 16 GB download only the model they keep (4B or 2B); Macs with 64 GB or more then download the 35B-A3B (37.8 GB) behind the 9B and switch to it the same way. Then it works offline. Updates replace the app only; the model stays.
- **Windows (planned):** one installer. It reads the GPU, then copies the matching model file. A full offline installer would carry both files (about 14 GB). A small installer would download the one it needs from Hugging Face, check its checksum, and never go online again. Undecided: the trade-off is a bigger download against a one-time internet connection.

## Overrides, for tinkerers

`SWPER_MODEL=/path/to/file.gguf` and `SWPER_CTX=16384` override what swper picked. Hobbyists can always look behind the curtain, but no one has to.
