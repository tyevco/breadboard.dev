# CPU placement: a one-cell run on one CPU

This report is for the project's owner, who decides whether `bb run --cpu-placement` is adopted. The work was done on 2026-12-22 and 2026-12-23 on the local branch `p2/pin` (nine commits on top of e3d9d47 up to 376620a, then this report and the ADR text). It is a prototype, off by default. **Its code is on that local branch only, neither pushed nor merged,** so the options, files and `make` targets named below do not exist on `main`. The same branch holds the proposed ADR text, ADR-003 Amendment 16, which is not decided.

Every figure was measured unless the text says "read" (taken from source) or "inference" (not tested). `$P` stands for `/tmp/claude-0/s/915500767492/scratchpad/pin` (implementation, gates, timing) and `$D` for `/tmp/claude-0/s/915500767492/scratchpad/dir` (profile, designs, reviews) on the measurement host. Nothing under them is committed.

A *one-cell run* is one whose every grant is one 10 µs lattice cell. Since ADR-003 Amendment 15 bb drives such a run on Renode's *held* drive wherever it may: one long `RUN_FOR` that Renode pauses at every lattice point. Only these runs are placed, so "held run" below means a one-cell run on that drive.

## 1. Summary

**What it does.** In a one-cell run the work passes from thread to thread several times in every 10 µs lattice cell: between bb's kernel and ngspice, between bb and Renode, and inside Renode. Only one of these threads has work at a time. A hand-over to a thread on another CPU costs 12-15 µs on this host, one on the same CPU 0.7-1.6 µs. `--cpu-placement auto` puts every thread of `bb` and of its Renode on one CPU while the simulation runs, and undoes it afterwards. No output changes, `run.json` included.

**What it gains.** Whole wall time of one run, alone on the host (medians of 5, E3 typ of 2; section 6.1):

| One-cell run | Without | With | Gain |
|---|---|---|---|
| spike, feedback, nrf-feedback (500 ms) | 10.0-11.1 s | 5.1-6.3 s | 1.7-2.0x |
| adc (300 ms) | 19.5 s | 7.5 s | 2.5x |
| E1 ok-cold (120 ms) | 12.6 s | 7.9 s | 1.8x |
| E3 step (45 ms) | 23.9 s | 17.2 s | 1.4x |
| polling firmware (500 ms) | 36.6 s | 16.5 s | 2.0x |
| E3 typ, the longest reference timed (2.7 s) | 150.7 s | 28.3 s | 5.3x |

"Gain" is the median of the rounds' own ratios. The ratio of the two medians is about a tenth away from it on two rows (E1 1.6x, the polling firmware 2.2x) and within 5 % on the others. It was faster in every counted round of every row, and it used about half the CPU time. E3 typ is timed on the held drive here. The project's own gate for it, `make dms-home`, pins that reference to `run-for`, so there it is not placed (section 6.4).

**Who gains.** Whoever runs one-cell references: a run with `--lookahead off` or `--max-quantum 10us`, a `bb test` case with `reference = true`, and the project's own gates that contain such runs.

**Who gains nothing.**

- **A user's plain `bb run`.** At bb's defaults a run is not one-cell, so it is never placed. The spike and E1 at the defaults took the same time either way (section 6.2). The same holds for `--gdb` and `--inspect` runs, for nRF52840 boards at `pi` fidelity (their brown-out input) and for runs that lease a Renode from the warm pool (a held run never does).
- **Several heavy runs at once, as far as the finished code was measured.** 4 or 8 E1 runs started together on 4 CPUs showed no gain. An earlier session with a script in place of the code did show one for 4 of them, so this is open (section 7.1).

**What it does to the project's own tiers.** Two pairs of `make test` were 96 s and 31 s shorter with it, of about 800 s. The steps that contain one-cell runs account for 51 s of that on average. The prototype's own test step costs 16 s in every `make test`, whether placement is on or off. So the net gain is about 35 s with it on (inference; about 50 and 20 s in the two pairs), and a loss of 16 s with it off. Four nightly steps took 1 070 s instead of 1 288 s together; one of them, `dms-home`, gained nothing.

**What it costs.** 1 153 lines in `cli/src/placement.rs` (289 of them tests), a 488-line gate script, small hooks in both engines, a guard whose limits were chosen on one 4-CPU VM, and a dependence on how .NET gives new threads their CPU mask.

**What was not measured.** The project's baseline host (24 CPUs, WSL2), CI runners, any host with SMT or unequal cores, and bare metal. Every figure here comes from one 4-CPU cloud VM. Section 9 has the full list.

**Recommendation.** Adopt it, but only together with the switch of the default to `auto`, and only after a short timing session on the baseline host.

- Merged with the default `off`, it would cost every `make test` 16 s and gain nothing for anyone who does not set the option.
- The session needs the spike, E1 ok-cold, E3 step and E3 typ, off against auto, N = 5, and three pairs of `make test`: e3d9d47, which does not have the new step, against this branch with `auto`. (`off` against `auto` on the branch has the step in both arms and would not count it.) Switch to `auto` if no row is slower and `make test` is not longer.
- If that host cannot be measured, leave the branch unmerged. For a single run by hand, `taskset` gives about the same gain with no code (section 6.5).
- Leave the JIT delay (section 6.3) off, and remove it if nobody follows it up.
- Do not build the drive without thread hand-overs (section 11).

## 2. Setup

### 2.1 Host

A 4-vCPU Firecracker microVM under KVM, 15 GiB, kernel 6.18.44, one hardware thread per core as the guest sees it. It is not the 24-CPU WSL2 baseline host of AGENTS.md's gate budgets.

**The VM changed during the work.** It rebooted at 2026-12-23 01:59 UTC. Before that its CPU reported 2.30 GHz (`$D/profile/profile.md`); since then it reports 2.10 GHz (`/proc/cpuinfo`). The simulation time of E1 ok-cold, one-cell and unplaced, shows how far apart sessions are:

| When | E1 ok-cold, unplaced, simulation | Source |
|---|---|---|
| Profile, 12-22 evening | 6.52 s (N = 5) | `$D/profile/pinning/runs.tsv` |
| 12-22 23:50 | 7.15 s (N = 1) | `$P/implement/ctp1.log` |
| 12-23 01:45 | 4.38 s (N = 2) | `$P/fix/pp.log` |
| after the reboot, 03:28 | 10.7 s and 11.1 s (N = 3 each, two builds of `bb`) | `$P/fix/e1ab.out` |
| The timing session, 05:12-05:39 | 10.18 s (N = 5) | `$P/timing/raw/t1.tsv` |

The two builds at 03:28 were the ones before and after the review's fixes, interleaved, so the slowdown is the VM's and not the change's. Times are therefore compared only within one session. The profile (section 3) and the timing (section 6) are different sessions.

### 2.2 Protocol

- **Timing** (sections 6 and 7): `bb` at 376620a, sha256 `b509916b4caa53e7…`, Renode 1.17.0 over TCP, every Renode fresh except in the `make` targets, which use the pool as they always do. Session 05:10-09:11 UTC on 2026-12-23, every part under `scripts/measure_lock.sh`. The driver (`$P/timing/bin/tm.py`) checked before each group of runs that no other Renode, `bb`, `cargo` or `make` process existed. One uncounted warm-up round (none for the nightly steps), interleaved arms in changing order. The 1-minute load before the single runs was 1.0-2.4 (up to 3.4 in the second JIT session).
- **"Gain"** is the median of the per-round ratios off / auto, with their range in brackets.
- **"Supported"** means that auto was on the same side in every counted round and that the two arms' ranges do not overlap. With N = 2 this is a weak rule.
- **The profile's rows are shortened** (section 3): spike, feedback, nrf-feedback and the polling firmware to 200 ms (20 000 cells), adc to 150 ms (15 000). E1 ok-cold (120 ms, 12 000) and E3 step (45 ms, 4 500) are whole. The timing's rows all have their committed lengths. The profile used another binary (`p2/direct` at c62f2cf: Renode in process or over TCP, with a passive profiler).
- **One session was thrown away.** The first run of the load tests (`$D/design/probe/load2`) overlapped with about 30 heavy runs that another agent had started without the lock. None of its times are used. The session was repeated under the lock as `load3`.

## 3. Where a one-cell grant's time goes

### 3.1 Per cell

One held cell (ADR-003 Amendment 13), µs, mean over the run's cells, median of 4 rounds. Each entry is unplaced / on one CPU from the start (`$D/profile/breakdown/prof.tsv`, recomputed). The parts add up to the cell, because they divide the kernel thread's wall time. "Own work" is bb's kernel, records and probes and both engines' code. "Next hold" is Renode's work for the cell with the wake-ups on the way. "Requests" are the pin, bus and time requests nested in a hold, with their own hand-overs.

| Board | Renode | Own work | Solving | To and from ngspice | Answer to the hold | Next hold | Requests (per cell) | **Cell** | Wake-ups of another CPU |
|---|---|---|---|---|---|---|---|---|---|
| spike | 1.17.0, TCP | 11.9 / 4.2 | 8.3 / 3.7 | 31.2 / 2.3 | 13.8 / 1.6 | 96.0 / 21.5 | 0.1 / 0.1 (0) | **161 / 33** | 6.1 / 0.0 |
| spike | 1.17.1, in process | 11.4 / 3.8 | 8.2 / 3.5 | 29.5 / 2.4 | 10.4 / 1.8 | 68.6 / 16.8 | 0.1 / 0.1 (0) | **127 / 28** | 5.1 / 0.0 |
| nrf-feedback | 1.17.0, TCP | 15.7 / 5.9 | 9.1 / 4.0 | 30.5 / 2.2 | 13.5 / 1.5 | 94.8 / 22.7 | 0.3 / 0.1 (0) | **164 / 36** | 6.1 / 0.0 |
| nrf-feedback | 1.17.1, in process | 15.3 / 6.9 | 8.5 / 4.7 | 28.3 / 2.9 | 10.1 / 2.0 | 67.2 / 20.7 | 0.2 / 0.1 (0) | **130 / 37** | 5.1 / 0.0 |
| adc | 1.17.0, TCP | 24.8 / 10.3 | 13.7 / 5.4 | 35.5 / 2.6 | 13.9 / 1.8 | 135.3 / 36.8 | 263.4 / 62.3 (3.8) | **487 / 112** | 17.8 / 0.0 |
| adc | 1.17.1, in process | 20.8 / 9.5 | 10.3 / 5.3 | 32.1 / 2.8 | 9.8 / 1.1 | 82.2 / 24.2 | 131.0 / 40.9 (3.8) | **286 / 86** | 12.8 / 0.0 |
| E1 ok-cold | 1.17.0, TCP | 36.3 / 22.1 | 238.3 / 165.0 | 49.8 / 4.3 | 18.1 / 5.5 | 175.1 / 58.6 | 56.2 / 12.3 (0.7) | **575 / 268** | 8.4 / 0.0 |
| E1 ok-cold | 1.17.1, in process | 28.7 / 22.6 | 192.2 / 175.3 | 38.6 / 5.1 | 11.3 / 2.4 | 101.6 / 50.1 | 27.3 / 8.2 (0.7) | **396 / 264** | 6.6 / 0.0 |
| E3 step | 1.17.0, TCP | 132.6 / 104.2 | 2 364 / 2 225 | 59.5 / 12.9 | 14.9 / 2.4 | 286.9 / 129.0 | 871.0 / 227.5 (11.6) | **3 767 / 2 701** | 43.5 / 0.2 |
| E3 step | 1.17.1, in process | 125.3 / 83.9 | 2 290 / 2 117 | 62.1 / 11.4 | 11.0 / 0.9 | 214.2 / 103.6 | 455.2 / 73.9 (11.6) | **3 179 / 2 391** | 30.2 / 0.1 |

E3 step's cell also holds 6 µs (1 µs on one CPU) of GPIO events. On the light boards most of the cell is hand-overs. On E1 and E3 step it is ngspice solving, which one CPU cannot shorten much.

In this table everything is on one CPU from the start of the process. The product places the threads only when the simulation starts. .NET's JIT compiler then does more of its work on the same CPU, and the spike's cell is 56 µs instead of 37 µs in the mean, with the same median (28 and 29 µs; `$D/profile/cause/prof.tsv`). That is the reason for the JIT delay of section 6.3.

### 3.2 The cause

The cause is the wake-up of a thread on another CPU:

- **It costs the same without bb.** Two threads or processes that only wake each other need 12-15 µs per hand-over on different CPUs, by futex, condition variable or loopback TCP, and 0.7-1.6 µs on one CPU (`$D/profile/micro.tsv`). Each hand-over to another CPU sends one interrupt between CPUs, on one CPU none (`cal.tsv`: 1.00-1.02 against 0.00).
- **The number of hand-overs does not change.** The spike's threads give up their CPU as often per cell on one CPU as free (2.0 + 1.1 + 2.0 against 2.0 + 1.0 + 2.1 voluntary switches). On one CPU about 2.2 involuntary switches per cell come on top, and each switch is cheaper.
- **Splitting the threads gives the costs in between.** With bb on one CPU and Renode on another, the two hand-overs with ngspice fall from 29.9 to 5.4 µs, while the answer to Renode, which still crosses CPUs, stays at 13.0 µs. The cell is then 116 µs, against 153 µs free and 37 µs on one CPU.
- **Not .NET's settings.** Telling .NET that it has one processor, without placing anything, made the cell slower (181 against 153 µs).
- **Not sleeping CPUs.** Busy loops at idle priority on every CPU, so that none sleeps, did not make a hand-over cheaper (futex, medians: 16.4-18.1 µs against 10.9 µs without them; `$D/profile/micro2.tsv`).

**Limits.** The spike's cell loses 128 µs. Its 6.1 wake-ups at 12-15 µs are 73-92 µs of that, or about 63-87 µs after subtracting what the same hand-overs cost on one CPU. The rest is not explained: bb's and ngspice's own code also runs two to three times faster on one CPU on the light boards, and a separate test found less than 1 µs of cache cooling per wake-up with 16 KB of data and none that shows with 128 and 512 KB (with 2 MB it was too noisy to use). An exit from this VM costs 7 µs, so part of a wake-up's price probably comes from virtualisation, and a machine without it would gain less (inference). ADR-003 measured 17.4 and 15.5 µs for the two ngspice hand-overs on its Phase 0 host, about the same as here, so the gain should carry over to a host like that one (inference).

### 3.3 Why only held runs

Placing other runs loses on some boards (`$D/profile/pinning/runs.tsv`, simulation time unplaced / placed when the simulation starts):

- **bb's defaults:** slower on 6 of 8 boards (spike 0.66 / 1.50 s, feedback 0.88 / 1.71, nrf-feedback 0.90 / 1.71, E1 2.60 / 2.74, E3 step 18.23 / 21.14, E3 typ over 1 s 3.72 / 4.40). The polling firmware (43.70 / 18.78 s) and adc (1.98 / 1.66 s) are faster.
- **One-cell on the `run-for` drive:** faster on 6 of 7 boards (spike 10.07 / 1.95 s), but slower on E3 step (20.56 / 22.25 s).

Something keeps the CPU busy around each `RUN_FOR` there; what it is was not found. A held run sends one `RUN_FOR` per 1 000 cells and is not affected.

## 4. The design as built

`cli/src/placement.rs`, called from `cli/src/main.rs`. `make cpu-placement-test` and unit tests cover it.

- **When.** The outputs are open, Renode and ngspice have started, and no grant has run. The CPU mask is put back at the end of the simulation, before the engines stop, also after an error.
- **Which threads.** Renode's main thread first, because .NET gives every later thread the main thread's mask (read, .NET 8.0.12). Then every thread of Renode and `bb`, until two passes in a row change nothing. The guard repeats one pass every 250 ms.
- **Which CPU.** One of the CPUs `bb` may use. In this order: at least half idle during the engines' startup; no other `bb` on its SMT sibling; the faster core; the idler one; the higher number.
- **One `bb` per CPU.** Each placed run holds the abstract unix socket name `bb-cpu-<n>`, which the kernel frees when `bb` dies. If every CPU is taken, the run stays unplaced and tries again every 250 ms.
- **The guard.** Every 250 ms `bb` compares the CPU time it and Renode got with the wall time. A healthy run gets 0.90-1.03 of a CPU. Below 0.6 in two ticks running, the run moves to a free CPU that is at least half idle; after four such ticks (1 s), to any other free CPU. It never goes back to unplaced.
- **ngspice gets one OpenMP thread** in a placed run (section 8, item 2).
- **Control.** `--cpu-placement off|auto|<cpu>`, or `BB_CPU_PLACEMENT`; the option wins. A CPU number is used without choice and without moves, also when another `bb` holds that CPU's name (the line on stdout then says so).
- **What records it.** One line on stdout, for example `bb run: CPU placement: CPU 3 (24 threads, 0 moves)`. Nothing in `run.json`, `events.jsonl` or `test.json`.
- **Failure.** Except for a wrong argument, placement never fails a run. If the kernel refuses, the run goes on unplaced and prints a warning.

**Why the outputs cannot change.** Placement calls only `sched_setaffinity` and `bind`, and reads. It adds no grant boundary and sends nothing to Renode or ngspice. Which CPU a thread runs on is already up to the kernel today. The guard reads the wall clock, but only to decide where threads run.

The reviews changed the design in these places: the move after 1 s to any CPU (a design that insisted on a half idle one stayed on a blocked CPU for 25 s in one of three runs beside a real build), the single OpenMP thread, the handling of a CPU that is no longer allowed, a separate set of names for each test case, and a crash of Renode while placed.

## 5. Gates

All at 376620a, one after another, under the lock (`$P/gates/results.tsv`, `$P/gates/logs`). An observer loaded into every `bb run` process recorded whether the run was held and where it was placed, so these counts do not rest on the scripts' logs. The placement test's own cases are not counted.

| Gate | Setting | Result | One-cell held runs, all on a CPU |
|---|---|---|---|
| `make check` (469 unit and engine tests; every `make test` step) | unset | pass | - |
| `make test`, every step | `auto` | pass | 24 of its 240 `bb run`s |
| `make held-equiv` | `auto` | pass | 83 |
| `ec-long`, `dms-rail`, `partition`, `feedback-open`, `lookahead-equiv`, `adc-equiv`, `bench-gate`, `assert-gate`, `dms-home-project`, `dms-home`, `dms-vsense` | `auto` | pass | 38 |
| `make pool-equiv` | `auto` | pass | 0: its one-cell runs are pinned to `run-for`, so it says nothing about placement |
| `held-equiv-test`, `ec-reconnect`, `held-equiv` | `auto` and the JIT delay | pass | 100 |
| 20 spike runs of 100 ms, 4 at a time, beside 4 busy loops | `auto` | pass: one hash, nothing left behind | 20, of which 14 moved, up to 6 times |

- **Outputs.** The 549 output files of `make test` are byte-identical with and without placement, 68 `run.json` and 5 `test.json` among them. So are 563 files with and without the JIT delay. The goldens were made unplaced and are unchanged. None of the cases behind those 5 `test.json` is a held run. Only two placed runs were started by `bb test`, in `make held-equiv`'s command-line tests, which do not compare that file with an unplaced one. That `test.json` cannot depend on placement is therefore read from the code.
- **Both ways.** Every held run was on a CPU, and none of the 630 runs that were not held made an affinity call.
- **The new step**, `make cpu-placement-test`: 32 checks, in which an observer reads every thread's mask every 3 ms. 22 deliberately broken versions of `bb` each failed the step or a unit test (13 of them again on the final commit).
- **Not run with `auto`:** `ngspice-stall`, `inspect-api`, the full `gdb` gate, `bb-test-gate`, `lookahead-inert`, `nrf-gates` and the full gates of W1, W2, `pi-glue`, `pi-idd` and E1 on the system. `make test` contains `gdb-test` and the short forms of those last five, but no form of `ngspice-stall`, `inspect-api` or `lookahead-inert`.

## 6. Timing

### 6.1 Single one-cell runs

N = 5, E3 typ N = 2. Medians, ranges in brackets, seconds (`$P/timing/raw/t1.tsv`, `t1-typ.tsv`). Auto against off is supported on every row, in simulation and in total time.

| Row (cells) | Simulation, off | auto | Total, off | auto | Gain, simulation | Gain, total |
|---|---|---|---|---|---|---|
| spike (50 000) | 7.79 [7.40-8.92] | 2.82 [2.64-4.36] | 10.04 [9.41-11.38] | 5.13 [4.94-6.64] | 2.62x [1.77-2.95] | 1.95x [1.51-2.06] |
| feedback (50 000) | 8.59 [8.25-9.17] | 3.28 [2.74-4.02] | 11.12 [10.72-11.78] | 5.64 [5.35-7.02] | 2.61x [2.14-3.35] | 1.93x [1.58-2.20] |
| nrf-feedback (50 000) | 8.65 [8.35-9.65] | 3.73 [3.48-5.52] | 11.11 [10.80-12.42] | 6.25 [5.78-7.89] | 2.29x [1.57-2.59] | 1.73x [1.45-2.00] |
| adc (30 000) | 17.02 [15.88-19.07] | 4.97 [4.75-6.04] | 19.49 [18.19-21.67] | 7.50 [7.12-8.66] | 3.20x [3.02-3.53] | 2.50x [2.33-2.71] |
| E1 ok-cold (12 000) | 10.18 [10.11-11.28] | 5.22 [4.34-6.45] | 12.56 [12.52-13.78] | 7.89 [6.62-9.05] | 2.16x [1.58-2.34] | 1.75x [1.39-1.90] |
| E3 step (4 500) | 21.30 [20.46-22.14] | 14.64 [12.96-17.26] | 23.91 [22.69-24.54] | 17.20 [15.34-19.61] | 1.51x [1.23-1.58] | 1.43x [1.22-1.48] |
| polling firmware (50 000) | 33.48 [29.70-35.59] | 13.86 [13.12-16.36] | 36.58 [32.10-38.65] | 16.51 [15.70-19.17] | 2.26x [1.99-2.60] | 2.01x [1.82-2.34] |
| E3 typ (270 000) | 148.15 [144.39-151.92] | 25.88 [25.11-26.66] | 150.72 [146.69-154.76] | 28.34 [27.47-29.21] | 5.73x [5.42-6.05] | 5.33x [5.02-5.63] |

As ratios of the medians, which the project's gates use, the simulation gain is 2.76x on the spike and 1.95x on E1, against the proposed gate's 1.6x and 1.3x. The same ratios of the total times, in the table's order, are 1.96x, 1.97x, 1.78x, 2.60x, 1.59x, 1.39x, 2.22x and 5.32x. Engine startup did not change (medians 2.1-2.7 s, at most 0.3 s apart). CPU time of `bb` and Renode over the 35 counted runs of the first seven rows: 700 s off, 368 s auto. No run moved.

Every counted value, by round:

| Row | Arm | Startup, median | Simulation, s | Total, s | CPU time, median | CPU used |
|---|---|---|---|---|---|---|
| spike | off | 2.29 | 7.71 7.79 7.40 7.81 8.92 | 10.04 10.16 9.41 10.00 11.38 | 14.7 | - |
| spike | auto | 2.24 | 4.36 2.64 2.82 2.82 3.50 | 6.64 4.94 5.13 5.07 5.83 | 5.9 | 3 3 1 1 3 |
| spike | auto + JIT delay | 2.07 | 2.11 2.08 1.94 2.31 3.40 | 4.20 4.20 3.97 4.73 5.84 | 5.1 | 0 0 0 2 0 |
| feedback | off | 2.57 | 8.82 8.25 8.42 8.59 9.17 | 11.77 10.72 11.10 11.12 11.78 | 15.5 | - |
| feedback | auto | 2.56 | 3.38 3.11 3.28 4.02 2.74 | 6.09 5.64 5.56 7.02 5.35 | 6.6 | 1 1 1 1 3 |
| feedback | auto + JIT delay | 2.74 | 2.37 2.30 2.47 2.06 2.47 | 4.79 5.25 4.99 4.99 5.28 | 6.1 | 0 1 2 2 1 |
| nrf-feedback | off | 2.41 | 8.35 8.66 8.35 8.65 9.65 | 10.80 11.41 10.80 11.11 12.42 | 15.2 | - |
| nrf-feedback | auto | 2.41 | 3.65 5.52 3.48 4.11 3.73 | 6.25 7.89 5.78 6.55 6.20 | 6.9 | 1 0 2 3 0 |
| nrf-feedback | auto + JIT delay | 2.51 | 2.72 3.22 2.64 2.23 2.64 | 5.34 5.78 4.84 4.67 5.46 | 5.9 | 0 0 1 1 3 |
| adc | off | 2.41 | 16.77 17.02 15.88 17.68 19.07 | 19.26 19.49 18.19 20.06 21.67 | 22.0 | - |
| adc | auto | 2.46 | 4.75 4.92 4.97 5.86 6.04 | 7.12 7.31 7.50 8.60 8.66 | 8.2 | 2 3 2 1 1 |
| adc | auto + JIT delay | 2.33 | 6.95 4.32 4.84 4.02 5.19 | 9.17 7.19 7.00 6.48 7.57 | 7.7 | 1 1 1 3 0 |
| E1 ok-cold | off | 2.36 | 10.44 10.17 10.11 10.18 11.28 | 12.98 12.56 12.52 12.56 13.78 | 13.2 | - |
| E1 ok-cold | auto | 2.44 | 5.64 4.34 4.38 6.45 5.22 | 7.94 6.62 6.86 9.05 7.89 | 8.7 | 1 1 1 1 0 |
| E1 ok-cold | auto + JIT delay | 2.56 | 4.12 3.70 4.46 3.80 4.16 | 6.80 6.32 6.82 6.41 6.66 | 7.3 | 1 3 1 3 3 |
| E3 step | off | 2.44 | 21.30 20.74 20.46 21.51 22.14 | 23.91 23.27 22.69 24.01 24.54 | 24.4 | - |
| E3 step | auto | 2.44 | 17.26 13.78 12.96 14.70 14.64 | 19.61 16.27 15.34 17.41 17.20 | 17.7 | 2 2 3 0 2 |
| E3 step | auto + JIT delay | 2.71 | 17.39 14.98 12.77 11.89 11.94 | 20.15 17.47 15.64 14.72 14.17 | 16.3 | 3 2 1 3 1 |
| polling firmware | off | 2.59 | 33.48 29.70 32.21 35.59 34.06 | 36.58 32.10 34.81 38.65 36.70 | 35.6 | - |
| polling firmware | auto | 2.72 | 16.36 13.14 16.22 13.86 13.12 | 19.13 15.96 19.17 16.51 15.70 | 17.6 | 3 1 3 3 3 |
| polling firmware | auto + JIT delay | 2.60 | 14.40 15.28 13.16 14.62 13.53 | 17.03 18.19 15.82 17.30 15.97 | 18.0 | 0 3 2 3 3 |
| E3 typ | off | 2.50 | 144.39 151.92 | 146.69 154.76 | 142.7 | - |
| E3 typ | auto | 2.40 | 26.66 25.11 | 29.21 27.47 | 28.9 | 1 0 |
| E3 typ | auto + JIT delay | 2.50 | 35.68 25.43 | 38.17 28.06 | 33.7 | 0 3 |

### 6.2 Runs at bb's defaults

N = 5, total time (`default.tsv`): the spike 3.11 s [2.90-3.21] off and 3.16 s [2.92-3.39] auto, E1 ok-cold 5.34 s [5.15-5.51] and 5.18 s [4.95-5.58]. No difference is supported, and none of the 24 runs was placed.

### 6.3 The JIT delay

`BB_CPU_PLACEMENT_JIT_DELAY=on` makes Renode's .NET runtime wait 1 s instead of 0.1 s before it recompiles hot methods. On one CPU that compiler takes its time from the simulation. A second session compared auto with and without the delay alone. Both sessions together, N = 10, simulation time in seconds (`t1.tsv`, `jit2.tsv`):

| Row | auto | with the delay | Change | Rounds in which the delay was faster |
|---|---|---|---|---|
| spike | 2.91 [1.94-4.46] | 2.15 [1.94-3.40] | -26 % | 9 of 10 |
| feedback | 3.19 [2.19-4.02] | 2.31 [1.95-2.96] | -28 % | 8 of 10 |
| nrf-feedback | 3.55 [2.29-5.52] | 2.53 [2.13-3.22] | -29 % | 8 of 10 |
| adc | 4.77 [4.05-6.04] | 3.96 [3.38-6.95] | -17 % | 9 of 10 |
| E1 ok-cold | 5.08 [3.14-6.45] | 3.96 [3.21-4.59] | -22 % | 8 of 10 |
| E3 step | 13.38 [11.24-17.26] | 12.34 [11.33-17.39] | -8 % | 6 of 10 |
| polling firmware | 13.50 [12.39-16.36] | 13.79 [12.95-15.28] | +2 % | 4 of 10 |

The delay saves about 1 s on the five light rows, although the ranges overlap on each of them. On E3 step and the polling firmware nothing is shown. On E3 typ, the longest run, it was slower in both counted rounds (26.66 and 25.11 s against 35.68 and 25.43 s) and faster in the uncounted warm-up round (30.24 against 25.04 s), so its effect there is open. It stays off because no long run was shown to gain from it.

### 6.4 The project's own targets

Wall time in seconds, `BB_CPU_PLACEMENT` `off` against `auto` (`t3-steps.tsv`, `t3-test.tsv`, `t4.tsv`). N = 3 for the first two rows, 2 for the rest.

| Target | off | auto | Saved | Supported |
|---|---|---|---|---|
| `held-equiv-test` | 38.1 (38.4 36.4 38.1) | 35.8 (37.7 35.7 35.8) | 2.3 | no, the ranges overlap |
| `ec-reconnect` | 58.4 (59.3 57.3 58.4) | 32.6 (32.6 33.0 31.5) | 25.9 | yes |
| `make test` | 799.5 (807.5 791.6) | 735.6 (711.2 760.1) | 63.9 (96.3 and 31.4) | yes, but see below |
| `ec-long` | 93.1 (91.7 94.5) | 22.3 (21.6 23.1) | 70.8 | yes |
| `dms-home` | 141.4 (146.3 136.6) | 144.4 (145.8 143.1) | -3.0 | no gain |
| `dms-vsense` | 545.7 (551.3 540.2) | 466.7 (466.9 466.6) | 79.0 | yes |
| `held-equiv` | 507.8 (495.2 520.3) | 436.2 (414.8 457.6) | 71.6 | yes |
| the last four together | 1 288.0 | 1 069.7 | 218.3 | yes |

- **`make test`: not all of it is placement.** `cargo-test`, which places nothing, was 18.4 and 13.4 s shorter in the same runs. The eight steps that contain held runs were 66.0 and 35.5 s shorter, 50.7 s on average: `ec-reconnect` 23.5 s, `adc-kicad` 13.2 s, `nrf-feedback` 5.4 s, `multi-producer` 3.5 s, the other four 5.1 s together. The noise is not small beside that: the 28 other steps, which place nothing either (`cpu-placement-test` left out), were 8.9 s shorter in one pair and 16.9 s longer in the other.
- **The new step** took 15.0-17.2 s in the five runs of `make test` (median 16.1 s), in both arms. `make test` at e3d9d47, without the prototype, was not timed. The net gain of about 35 s is 51 minus 16 (inference). By pair it is 50 s and 19 s.
- **`dms-home` gains nothing.** Its longest job is E3 typ's reference, which ADR-003 decision 13 pins to `run-for`, so it is not placed. It took 116 and 101 s with off and 133 and 130 s with auto. The other two long references did fall from 79 and 70 s to 31 and 34 s, and from 94 and 82 s to 38 and 35 s. When the placed runs finish early the host is idler, and an unplaced run then pays more per hand-over (inference).

The nightly steps `nightly-fresh`, `ngspice-stall` and `inspect-api` were not timed.

### 6.5 Without any code: `taskset`

The profile also ran whole one-cell runs with every thread on CPU 2 from the start, as `taskset -c 2 bb run …` does. Total time in seconds, shortened rows, medians of 5 (3 for the last two; `$D/profile/pinning/runs.tsv`):

| Row | Free | `taskset` | Placed when the simulation starts |
|---|---|---|---|
| spike | 5.20 | 3.43 | 2.92 |
| feedback | 6.09 | 3.69 | 4.41 |
| nrf-feedback | 5.63 | 3.26 | 3.86 |
| adc | 8.59 | 3.83 | 4.19 |
| E1 ok-cold | 8.33 | 5.77 | 5.67 |
| E3 step | 20.30 | 15.12 | 14.42 |
| polling firmware | 12.23 | 9.84 | 8.16 |

So for one run on a quiet host, `taskset` is as good. The startup is 0.56 s longer (all rows), but the simulation is faster on the light rows, because a .NET that starts with one CPU chooses the 1 s JIT delay itself (read). What the prototype adds is what `taskset` leaves to the user: it places only the runs that gain, picks a CPU that no other `bb` uses, and leaves one that turns out to be busy. The gates, which run 4 or 5 jobs at a time, need that. Several runs under the same `taskset` are much slower: four spikes on one CPU took 16.75 s, against 5.70 s free (`$D/profile/parallel/batches.tsv`).

### 6.6 Outputs

No output differed anywhere. The 363 single and batch runs, warm-ups included, gave one set of hashes per row and drive (`nets.csv`, `nets.vcd` and the whole `events.jsonl`; `run.json` and `deck.cir` on E1). Every output file of every `make` target was the same in all its runs, 549 of them in `make test`.

## 7. Under load

N = 3 (`t2-*.tsv`). Seconds.

### 7.1 Several placed runs at once

| Runs started together on 4 CPUs | Wall for all, off | auto | Supported |
|---|---|---|---|
| 4 × E1 ok-cold | 12.24 (11.23 12.75 12.24) | 12.22 (12.22 12.23 11.77) | no |
| 8 × E1 ok-cold | 25.19 (21.76 25.19 26.36) | 23.92 (22.08 23.92 24.59) | no |

**This contradicts the hope.** In the batches of 8, half of the runs with `auto` (12 of 24) ran unplaced for their first 8-14 s of simulation, because every CPU was taken. The 12 runs in batches of 4 also used the same CPU time (116 s off, 115 s auto), while E1 alone uses 13.2 s off and 8.7 s auto. An unplaced E1 is faster in the batch (6.96 s of simulation) than alone (10.18 s). With every CPU busy, a wake-up no longer has to reach an idle CPU, so placement has little to save (inference).

**It also contradicts an earlier session.** Before the implementation, and before the VM's reboot, a script that placed runs from outside had shown a gain for the same batch: 4 E1 runs took 10.32 s free (10.04 9.37 11.76 10.61) and 7.53 s placed (7.16 7.57 9.37 7.49), shorter in each of the 4 rounds (`$D/review/runs/pin/mixed.tsv`). Lighter batches gained as well: 4 spikes of 200 ms 7.35 to 4.95 s, 6 spikes 10.68 to 7.34 s (`$D/design/probe/placer2.tsv`). The spike batches were not repeated with the finished code, and why the two E1 results differ was not looked for. So it is open whether a batch of heavy runs gains. The two steps that run held references 4 at a time are the better evidence: `ec-reconnect` gains much, `held-equiv-test` little (section 6.4).

### 7.2 Beside other programs

| One run beside | Total, off | auto | Supported |
|---|---|---|---|
| spike, `cargo build -j4` | 13.44 (13.44 18.26 11.34) | 6.45 (8.36 6.17 6.45) | yes |
| E1, `cargo build -j4` | 13.88 (13.88 13.93 10.28) | 10.16 (10.14 10.16 10.87) | no: one round went the other way |
| spike, a busy loop kept on CPU 3 | 9.83 (9.83 9.53 9.93) | 5.23 (5.92 4.94 5.23) | yes |

- **The build's own time.** Beside the spike 45.7 s off and 44.7 s auto, beside E1 47.9 and 50.0 s, alone 44.9 s. The build alone varies by 8 s, so a slowdown of a few percent can be neither shown nor excluded.
- **Beside the loop** the choice avoided CPU 3 every time.
- **The guard was not needed.** No counted run of sections 7.1 and 7.2 moved. The guard was tested separately (sections 5 and 8).

### 7.3 The bad cases

- **A CPU that another program keeps busy and cannot leave.** Without the guard a placed run is about 15 times slower than an unplaced one (spike 40 ms, simulation time: 10.35 against 0.69 s; `$D/design/probe/load3`). The guard leaves such a CPU after about 1 to 2 s, if another one is free.
- **No other CPU free.** With three CPUs taken by other placed runs and a busy loop kept on the fourth, a placed 40 ms spike took 7.8 s of simulation [5.3-10.6] and an unplaced one 7.9 s [1.3-9.8], N = 14 each (`$P/fix/g1.log` to `g4.log`). On average nothing is lost, but the unplaced run's best cases are much better.
- **More runs and programs than CPUs.** In the gate with four placed runs beside four busy loops, some 100 ms runs were still changing CPUs after 10-15 s. Unplaced it is worse: in a similar test (four 40 ms runs beside four loops, 3 rounds, so 12 runs) the median simulation time was 18.7 s unplaced and 2.6 s placed (`$P/fix/g2.log`).
- **More held jobs than CPUs.** In `dms-vsense` three of the eight held runs were placed late and one never. The step was still 79 s shorter.

## 8. What failed or surprised

1. **The first two guards were wrong.** The first moved whenever a run was starved and won almost nothing with six runs (9.35 against 10.51 s). The second waited for a half idle CPU and left a blocked one after 5, 2 and 25 s in three runs during a real build (`$D/review/runs/pin/keptbuild.tsv`). The third is the one described in section 4.
2. **ngspice's OpenMP threads.** For BSIM transistors ngspice 42 starts a second thread, and both spin while they wait. On one CPU a board with one such transistor was 60 to 120 times slower (31 s instead of 0.3-0.5 s), and the guard saw a busy CPU and did nothing. No committed board uses such a transistor; a review found it. A placed run's ngspice now has one thread (0.12 s, against 0.38-0.45 s unplaced).
3. **E1's gain was overestimated, then underestimated.** The profile predicted 2.03x, a first single run of the finished code gave 1.30x, and the N = 5 session 1.95x (ratios of medians). Single runs on this VM are not to be trusted.
4. **Batches of E1 and `dms-home` gained nothing** in the timing session, the E1 batch against an earlier result (sections 7.1 and 6.4).
5. **Short placed runs come in two kinds.** Of 36 placed spikes of 100 ms, 28 took 0.36-0.61 s and 8 took 0.85-1.41 s. With the JIT delay all 24 took 0.33-0.50 s, so the slow kind is probably the JIT compiler's work (inference; `$P/implement/r4.out`).
6. **`make held-perf` failed once**, by a hair, on E1: 1.48x against its 1.5x (N = 1, `$P/fix/hp.log`). It compares the held drive with `run-for`, both unplaced, so this is not the prototype's doing. It says that E1's threshold has no margin on this VM. It was not repeated at N = 5.
7. **The new step is over its budget:** 15.0-17.2 s against the planned 15 s.
8. **Two slips by agents.** The discarded load session (section 2.2), and a `make -n` that started a pool for 3.5 s beside a first cost table. That table is used here only as single, unprotected runs.

## 9. Not measured

- **Hosts.** The baseline host, CI runners, WSL2, SMT, unequal cores, several sockets, bare metal. The rules for SMT and unequal cores are covered only by unit tests on made-up hosts. The guard's constants come from this VM.
- **`make placement-perf` and `make cost-table-placement` at N = 5.** Both ran only with N = 1 or 2, before the VM's reboot. Section 6.1 used its own driver with the same rows.
- **A whole `make nightly`, and `make test` without the pool.**
- **`make test` at the commit before the prototype.** Its cost with the default `off` is taken from the new step's own time.
- **The guard's 1 s rule beside a real build** with the finished code, and batches of light boards with it.
- **Why 4 E1 runs at once gained** in the session before the implementation and not with the finished code (section 7.1).
- **Long runs with the JIT delay** beyond E3 typ's two rounds.
- **Large transistor boards.** One BSIM4 transistor end to end, and five inverters (ten transistors) in an engine test, bit for bit.
- **N is small** for E3 typ, `make test` and the nightly steps (2 each).

## 10. How to repeat it

On `p2/pin`, on an otherwise idle Linux host:

```sh
# one run
bb run <board arguments> --lookahead off --cpu-placement auto     # against --cpu-placement off
# the gates
make cpu-placement-test
BB_CPU_PLACEMENT=auto make test held-equiv ec-long dms-home dms-vsense
# the timing; both take the measurement lock
make placement-perf             # spike and E1, PERF_N=5, gates 1.6x and 1.3x
make cost-table-placement       # the seven rows of section 6.1 without E3 typ
```

E3 typ is not in the `make` targets. Its board arguments are `--netlist examples/dial-me-spinner/e3/board.cir --firmware examples/dial-me-spinner/firmware/prebuilt/homing.elf --target U10 --for 2700ms --sample-rate 10kHz`, the probes `net:VSYS`, `net:HOME_N`, `net:U10.P0.26`, `net:U10.P0.05`, `net:U10.P0.07`, `net:U10.P0.11`, `net:U10.P1.15` and `net:M1.HOME_N`, and `--lookahead off` (`$P/timing/bin/rows.txt`).

`BB_CPU_PLACEMENT=off|auto make <target>` compares a whole target. The session of sections 6 and 7 is `$P/timing/bin/part.sh <part>` with the parts `default`, `t1`, `t1-typ`, `t2-batch`, `t2-loop`, `t2-build`, `t3-steps`, `t3-test`, `t4-1`, `t4-2` and `jit2`. It took 4 hours, of which `t1` took 27 minutes and `t1-typ` 11. The profile's sessions are `$D/profile/session.sh` with the `.arms` files beside it; `mkprofile.sh` writes `profile.md` from their output.

## 11. The drive without thread hand-overs: designed, not built

A second idea was to remove the hand-overs instead of making them cheap. With Renode 1.17.1 inside bb's process ([the branch research/librenode-in-bb](https://github.com/tyevco/breadboard.dev/tree/research/librenode-in-bb)), Renode calls bb at every lattice point on its own host thread. bb's kernel and ngspice's solver could then run as coroutines on that thread, and no thread of bb's would ever be woken. This was designed, tried in a standalone program and reviewed (`$D/design/direct.md`, `$D/review/direct.md`), and stopped there.

### 11.1 What the standalone program showed

It is not bb: it has Renode in process, ngspice with a small circuit, and artificial work in place of bb's kernel (`$D/design/smoke`).

- **It works.** The same frames and the same solver points as with threads, over 20 000-30 000 cells, with forced garbage collections and managed faults.
- **Time per cell**, µs, medians of 3 or 4 runs (`$D/design/smoke/timing/w1.tsv` to `w4.tsv`):

| Work like that of | Threads, free | Threads, one CPU | Coroutines, free | Coroutines, one CPU |
|---|---|---|---|---|
| the spike | 124.5 | 21.6 | 27.9 | 15.1 |
| adc | 281.5 | 51.7 | 36.0 | 24.0 |
| E1 | 411.2 | 242.9 | 258.9 | 246.5 |
| E3 step | 2 896.7 | 2 393.2 | 2 341.7 | 2 349.2 |

- **Placement takes most of the gain**, and without placement the coroutines keep a second CPU spinning inside .NET (53 µs of CPU time per 28 µs cell). Four spike-like runs at once took 6.11 s with free threads, 4.46 s with free coroutines and 3.28 s with threads placed on their own CPUs. Placed coroutines added nothing measurable to that (3.18 s).

### 11.2 What the review found

Four major problems, none of them in the idea itself:

1. If the connection to Renode breaks, the error never reaches the kernel. The run ends by a 120 s timeout with a wrong message and lost outputs, or not at all.
2. The watchdog thread that is to notice a hung Renode counts wrongly. After the first hold it takes bb's own slow work for a hang, and does not see a real one.
3. The gain on the longest reference was wrong by a factor of 34 (section 11.3).
4. With ngspice as a coroutine, nothing bounds a start that never finishes. A five-line circuit that does this was found; today it ends by a timeout, after 61 s in all.

### 11.3 What it would add on top of placement

For E3 typ the design had said 14 s of about 645 s, 2 %. The reviewer ran it, in process, all 270 000 cells: 76.2 s free, and 19.0 and 22.4 s on one CPU (single runs; `$D/review/runs/typ.txt`). On one CPU the hand-overs that the coroutines would remove cost 12.1 µs per cell. That is 3.3 s, or 15-17 % of the run.

By the same arithmetic the other rows would save, at their committed lengths: adc 0.63 s, nrf-feedback 0.31 s, the spike 0.26 s, E3 step 0.24 s, E1 0.16 s.

### 11.4 Why it was stopped

- Placement gives E3 typ 54-57 s of those 76 s. The coroutines would add about 3 s, and tenths of a second on every other row.
- It needs Renode 1.17.1 in process, which is itself only a research branch. Placement works on today's 1.17.0 over TCP.
- It adds a dependency (corosensei) and switches stacks under a managed runtime, which .NET does not document as allowed.
- The four problems would have to be solved first.

The design's own stop rule was "a saving under 10 % on every row". With the corrected figures E3 typ and adc (13 % by the review's estimate) are above it, so that rule alone would not have stopped it. The reasons above did. If Renode 1.17.1 in process is ever adopted, the figures to start from are those of section 11.3.
