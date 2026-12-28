# Spike: what one more JavaScript process costs (pid-kmjn)

2026-12-28. Step 0b of `docs/superpowers/specs/2026-12-28-trusted-side-design.md`, section 6: is a process of its own for
the trusted JavaScript affordable? Measured on the code mode script process the app already has. No app code changed;
the harness is throwaway and is kept, with its logs, in the project's shared files (`spikes/pid-kmjn/`).

## Verdict

**Start and message times are within their limits. Memory is over its limit with 1 MB of code, and a check on a phone
is needed.** With that much code the process adds 22.6 MiB by PSS, over the 20 MB limit, and 18.3 MiB of private
memory, just under it. Keeping the process as designed depends on the trusted code being smaller than that (0.65 MB of
source stayed under by both measures) or on loading it as bytecode costing less, which was not measured. Memory figures
here are in MiB (the system's kB divided by 1024).

With about 1 MB of JavaScript loaded:

| Measure | Limit | Result | Phone check above | Needed? |
|---|---|---|---|---|
| Start, first after the app starts | 300 ms | median 88 ms, slowest 96 ms (16 starts) | 75 ms | yes |
| Start, right after a kill | 300 ms | median 95 ms, slowest 104 ms (20 starts) | 75 ms | yes |
| One event and reply | 5 ms at the median | 0.05 ms back to back, 0.29 ms with 300 ms between events | 1.25 ms | no |
| Memory when idle | 20 MB | PSS 22.6 MiB, private 18.3 MiB | 10 MB | yes |

The phone-check thresholds are the ticket's: over a quarter of the limit for a time, over half for memory.

**Resident size needs a reading.** The ticket says "under 20 MB resident". The process's resident set (RSS) is 91 MiB,
and 78 MiB with no code at all, because Android starts every app process as a copy of one that already holds the
framework, and RSS counts those shared pages in full. PSS (shared pages divided among their users) and private memory
are what the process adds, so they are what is judged here. By RSS the limit could not be met by any app process.

## Size of the code decides memory and start

Generated code, started right after a kill (20 starts each). Memory is one reading, taken 4 to 6 s after the last start.

| Source loaded | PSS | Private | Start, median | Start, slowest |
|---|---|---|---|---|
| None (0.3 KB) | 10.3 MiB | 6.0 MiB | 28 ms | 54 ms |
| 0.65 MB | 18.6 MiB | 14.3 MiB | 64 ms | 91 ms |
| 1 MB | 22.6 MiB | 18.3 MiB | 95 ms | 104 ms |
| 3 MB | 38.3 MiB | 33.9 MiB | 179 ms | 191 ms |

So each MB of source costs about 8 to 13 MiB of memory and 50 to 70 ms of start (measured from the empty script).

How large the trusted side will be is a guess. The Rust that would move first (`broker/`, `ext/`, `mcp/`, `policy/`,
without comments and test modules) is roughly 0.55 MB, and not all of it moves. 1 MB is the cautious case. JavaScript for
the same work need not be the same size. Later steps of
the design move more code, which this table prices.

Beside it, in the same run: the runtime process used 38.6 MiB PSS (34.3 MiB private), the app process about 162 MiB PSS.

## Messages

| Case | Median | Slowest 5% | Worst |
|---|---|---|---|
| About 1 KB event, back to back (1000) | 0.05 ms | 0.09 ms | 1.2 ms |
| About 16 KB event, back to back (1000) | 0.25 ms | 0.38 ms | 1.6 ms |
| About 1 KB event, 300 ms apart (100) | 0.29 ms | 0.44 ms | 0.76 ms |

One round trip is: the host writes a result to the pipe, the script resumes, runs one small generated function over the
event, and calls out again with its answer. An event that needs several kernel services pays this several times.

## How it was measured

- A run.cloud Android emulator (Android 16, x86_64). The app's `dev` variant: the release build's code and libraries,
  not debuggable, signed with the debug key.
- The harness runs in the app process. It starts the isolated `CodemodeService` through `CodemodeClient.spawn`, speaks
  the pipe frames itself, and sends a script of generated functions that then loops on one tool call. Start time is
  from the spawn call to the script's first call, so it includes binding the service and compiling the code.
- "After a kill" unbinds the process and spawns the next one at once.
- Memory is read by the script process itself (`Debug.getMemoryInfo`, `/proc/self/status`), by a thread that samples
  every 2 s; the app and runtime processes do the same. The thread adds a little to every figure and could disturb a
  timing.

## What this does not show

- **A phone's processor.** The emulator runs on a server CPU. A phone is arm64, usually slower, and its idle cores take
  time to wake.
- **A cold phone.** "First after the app starts" was measured 15 s into the app, with its files already in the page
  cache from earlier launches. The first start after an install or a reboot was not measured.
- **Memory pressure.** Whether and when Android kills the process, which is bound below the app's importance
  (`BIND_NOT_PERCEPTIBLE`). The design already checks background kills on a phone (pid-alfp, step 2).
- **The app in the background,** where Android gives processes less CPU. Every run here had the app in the foreground.
- **The real trusted side.** Real code holds data and differs in shape from generated functions. The script is compiled
  from source and runs in code mode's VM, with its prelude. The trusted side would more likely load bytecode, as the
  runtime does, which should start faster and may use less memory; neither was measured.
- **The Rust side of the pipe.** The harness is Kotlin, standing in for the kernel.

## Recommendation

- Keep the design's process of its own.
- Do the phone check with pid-alfp at step 2, when the real process exists in a release build, rather than with a
  special build now. Nothing measured here is close enough to failing on start or messages to hold up step 1.
- At step 2, load the trusted code as stripped bytecode and measure its memory against this table. If it is still over
  20 MB, the limit or the code's size needs a decision.
