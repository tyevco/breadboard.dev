# Unified engine research, Phase A: measurements

These measurements were taken on 2026-12-17 at commit 5942ce8. The `bb` used was built with a measurement-only patch, which is not committed. This is Phase A of section 8 of [the research report](unified-engine.md).

Every number comes from one of two places:
- the data appendix [`phase-a-appendix.md`](phase-a-appendix.md), which a script (`appendix.py`) generates from the raw run files;
- the raw files named beside the number.

Four independent checks verified the draft against the raw data:
- a number trace of sections 1-4 and 6;
- a number trace of the TMAX sweep, with a read of the check scripts;
- a re-derivation of section 3 from the raw profiler output;
- a methodology review.

Their corrections are applied below. The report measures what decision point A asks about. It makes no decisions.

## 1. Summary

The boards fall into three classes. A different thing dominates each one.

| Class | Boards | Where the run time goes (defaults) |
|---|---|---|
| Analog-bound | E1, E2 s50 | ngspice 79-84 %, Renode 15-19 % |
| Renode-bound | spike, feedback, nrf-feedback, adc, nrf-saadc, nrf-idd, E3 typ, feedback_poll | Renode 73-88 %, ngspice 9-20 % |
| Stiff, PWM-dense | E3 step | ngspice 57 %, Renode 40 % |

Measured against decision point A:

1. **O1 (analog speculation with rollback).** The stretches it targets are rare on the dial-me-spinner boards. O1 can merge only loop-capped one-cell cells. Their share of the run:

   | Run | Loop-capped share | What it bounds |
   |---|---|---|
   | E1 | 0.47 % | also bounds the CPU's awake share |
   | E2 s50 | 0.90 % | also bounds the CPU's awake share |
   | E3 typ | 0.06 % | only what O1 could merge; its CPU runs unpromised inside `{devices}` quiet grants |
   | E3 step | 63 % | its edges are all hardware-PWM edges, in 59 % of its loop-capped cells |

   E3 step's edges are too dense for a speculative window: Algorithm S would roll back 1 663 of its 2 498 windows. A published PWM output schedule (the O0 promise) might help E3 step; O1 cannot.

   Only two runs have long awake stretches with few edges:
   - `feedback_poll`, a polling test firmware: every cell is awake, with one edge per 2 600 cells;
   - nrf-idd: the CPU is awake in 26 % of the cells. 102 of its 103 watched edges are `#run`'s own wake and sleep transitions.

   By the first rule, this points to **dropping O1** for E1, E2 and E3 at their fast benches. W1's committed co-simulation benches bind U10's `#run` on the dial-me-spinner system and were not run, so the verdict does not cover them.

2. **References.** A one-cell reference costs 6.0x to 42x its default run's simulation time on 7 of the 12 cases. Measured on whole `bb run` commands, which include this VM's fresh Renode start, that is 3.6x to 25.9x. On E3 typ it is 325 s against 10.1 s of simulation.

   The cost is per grant:
   - A one-cell grant takes 750-1 540 µs of wall time on this host, and 5 600 µs on E3 step.
   - Renode's RUN_FOR is 620-1 150 µs of that.
   - On the large decks, ngspice also runs the same solver work about 2.2x slower per iteration in references than at defaults (section 3).

   Phase A measured the cost of each reference run, not the references' share of total verification time. References run in the full gates and the nightly tier, where AGENTS.md says they dominate `dms-home`. They also run in `make test`: `ec-reconnect`, `adc-kicad`, `device-smoke`, `multi-producer` and `nrf-pwm-model`, estimated at 15 % of its step time. By rule 2, this supports **O0b first** where reference time matters.

   The magnitudes depend on the host. On the baseline host's committed cost table, E1 and E2 references cost 3.7x and 3.1x their defaults, against 7.0x and 6.0x here, and a one-cell grant costs 0.28-0.83 ms, against 0.75-1.54 ms here.

3. **TMAX.** Raising ngspice's TMAX from L to 10L keeps every check the plan named passing: `check_dms_rail.py`, `check_dms_vsense.py` and the E3 step tolerances. ngspice's time at 10L, as a share of its time at L:

   | Board | ngspice time | Simulation time, k = 1 → 10 |
   |---|---|---|
   | E1, all four cases | 15-23 % | 2.4-3.3 s → 0.9-1.0 s (whole `bb run` 5.3-6.4 s → 3.2-3.5 s) |
   | E2 s50 | 32 % | 16.3 s → 7.2 s |
   | E3 typ | 18 % | 10.1 s → 8.6 s (Renode-bound) |
   | adc | 62 % | |
   | nrf-saadc | 79 % | |
   | E3 step | 102 % | (its points are the circuit's own) |

   Three caveats:
   - **E1's own VLED golden snapshot** (1 mV / 1 sample, part of `make dms-rail-test`) passes at 5L by 0.08 mV. At 10L it fails on ok-nominal (8.1 mV at 74.3 ms). At 100L it fails on both cases. So rule 3 holds for E1 only if "tolerance checks" means the check scripts. It holds for E2, though E2's evidence rests on one varying net and its 104 SAADC samples.
   - **E3 step fails rule 3.** By the rule's else branch, only a faster solver (O4) helps it.
   - **O1d needs O1a's restore.** The research report costs O1d at "2-3 person-months beyond O1a". Dropping O1 under rule 1 does not drop the restore work if O1d is pursued under rule 3.

4. **Renode's own cost.** On this host, Renode needs 13.3 µs of wall time per 10 µs quantum on the STM32 spike with WFI firmware, or 18.9 µs on busy code. So it reaches at most 0.75x real time at bb's lattice. ADR-003 measured 8-10 µs per sync point, about 1x, on the project's host. At a 1 ms quantum the same firmware runs at 4.8x real time sleeping and 1.4x busy.

   A one-cell RUN_FOR costs much more than its quantum, and the overhead depends on the board:

   | Board and firmware | One-cell RUN_FOR |
   |---|---|
   | Sleeping STM32 boards and nrf-feedback | about 625 µs |
   | Zephyr nRF52840 boards | 780-920 µs |
   | Busy CPU (feedback_poll, E3 step) | 1 100-1 150 µs |
   | A raw loopback round trip, for comparison | 34 µs |

5. **CPU busy fraction.** nrf-idd's CPU is awake in 25.9 % of its cells, which is 24.8 % of the time (`#run`). No E1-E3 run binds `#run`, so theirs is not measured. A `pi` bench without a static-load `replace` would bind it (section 6).

## 2. Setup

**Host.** A 4-vCPU Intel Xeon VM at 2.1 GHz with 16 GB, running Linux 6.18 under Firecracker. This is not the 24-CPU WSL2 host of AGENTS.md's gate budgets.

The slowdown against that host is not uniform. Against the README cost table, simulation times here are 1.0-1.4x on spike, feedback, E1 and E2 at defaults, and 1.5-3.1x on the references and on adc's and nrf-feedback's defaults. The README rows come from earlier commits, so this comparison is indicative. The board classes probably carry over to another host. Per-grant costs and reference ratios do not.

The host's own handoff costs, from `bench/pingpong.c` (medians of 3 runs of 20 000 round trips):
- a thread round trip through a mutex and condvar: 23-29 µs;
- a loopback TCP round trip between processes: 32-35 µs.

**Toolchain.** Renode 1.17.0 and ngspice 42 (`libngspice.so.0.0.9`), from `make setup`. Every run started a fresh Renode (`BB_RENODE_POOL` unset). That start takes 2.1-3.3 s of each `bb run` (median 2.6 s), outside the simulation time. The 1-minute load before each run was 0.8-1.7. An uncounted warm-up of 9 cases came first.

**The patch.** `profile.patch` touches 9 files: `bbcore`, the scheduler, the cli, the two engines and the External Control protocol. It adds two knobs:
- `BB_PROFILE`: counters printed to stderr from `Drop`.
- `BB_NGSPICE_TMAX_CELLS=k`: measurement only. It sets ngspice's TMAX to kL, and the run warns that its outputs are not references.

It touches nothing under `spec/`, no packages and no locks. A verification agent reviewed it adversarially and found no blocking issues. A consistency script checks the counters against each other: the grant counts, the cell and class sums, the RUN_FOR count against the grants, and ngspice's point classes against its own rusage.

The patch is passive:
- All 64 matrix runs with committed hashes passed them with the profile on. The 6 runs of nrf-idd at the fast bench have no hashes.
- The three A/B cases give the same non-grant hash with the profile off, at `counts` and at full.
- The full profile costs 2-6 % of simulation time (appendix A4, N = 3 interleaved), about the run-to-run spread: `feedback_poll` full/off 1.019, E1 1.057, E3 step 1.062.

**Protocol.** Every timed step ran under `scripts/measure_lock.sh`:
- `phase-a-warmup`;
- `phase-a-matrix`;
- `phase-a-tmax-ab` and `phase-a-tmax-ab-2`, which cover the TMAX sweep, the A/B, the handoff calibration and the throughput runs.

The matrix ran 12 cases at defaults and at their gate's one-cell reference, in 3 rounds, interleaved, with medians (the ADR-003 protocol). E3 typ's reference ran once (328 s). In all, the matrix is 70 runs, and every `bb run` exited 0.

## 3. Where the time goes (Phase A item 1)

Shares are of the scheduler's run wall time (the simulation time), medians of 3 (appendix A1).

| Case (defaults) | Run s | Grants | Renode | ngspice | Kernel + output I/O | ngspice points per cell | Forced share of points |
|---|---|---|---|---|---|---|---|
| spike | 0.89 | 50 | 75.8 % | 18.5 % | 5.9 % | 1.01 | 98.6 % |
| feedback | 1.17 | 117 | 73.2 % | 20.4 % | 6.2 % | 1.02 | 98.3 % |
| nrf-feedback | 1.18 | 120 | 74.7 % | 19.9 % | 5.5 % | 1.02 | 98.2 % |
| adc | 2.67 | 1 209 | 87.5 % | 9.2 % | 3.4 % | 1.04 | 96.6 % |
| nrf-saadc | 0.66 | 209 | 83.8 % | 14.5 % | 1.7 % | 2.35 | 42.6 % |
| nrf-idd pi | 2.61 | 1 774 | 79.8 % | 16.2 % | 4.0 % | 1.61 | 62.0 % |
| feedback_poll | 64.40 | 50 000 | 87.2 % | 10.3 % | 2.5 % | 1.02 | 98.3 % |
| E1 ok-cold | 2.62 | 71 | 19.3 % | 79.4 % | 1.3 % | 1.08 | 92.7 % |
| E2 s50 | 15.80 | 732 | 15.2 % | 84.4 % | 0.4 % | 1.19 | 84.3 % |
| E3 typ | 10.10 | 433 | 77.2 % | 18.6 % | 3.3 % | 1.00 | 100 % |
| E3 step | 23.07 | 3 694 | 39.8 % | 57.4 % | 2.7 % | 44.0 | 2.3 % |

How to read the table:
- **The device engine** (M1) is the remainder of each row: 0.9 % on E3 typ and 0.1 % on E3 step. With it, every row sums to 100 %.
- **"Output I/O" includes the engines' sampling for the CSV and VCD probes.** For ngspice that is an interpolation of its history. The profiler does not time those calls, so ngspice's share is understated by an unmeasured part of the 0.2-5.7 % output I/O.
- **"Forced"** counts accepted points whose step was cut or snapped onto a lattice point or the grant end, or limited by TMAX = L. It leaves out cuts onto ramp and table corners, which stay at any TMAX.

What one grant costs, in µs of wall time (run time / grants × each share; appendix A1):

| Case | Mode | Per grant | RUN_FOR | Other External Control | ngspice | Kernel |
|---|---|---|---|---|---|---|
| spike | reference | 754 | 628 | 0 | 99 | 14 |
| feedback | reference | 765 | 631 | 0 | 102 | 18 |
| adc | reference | 1 186 | 634 | 414 | 98 | 20 |
| nrf-saadc | reference | 1 023 | 783 | 79 | 122 | 20 |
| nrf-idd pi | reference | 1 322 | 916 | 188 | 147 | 34 |
| E1 ok-cold | reference | 1 535 | 912 | 89 | 477 | 32 |
| E2 s50 | reference | 1 464 | 789 | 100 | 517 | 35 |
| E3 typ | reference | 1 205 | 823 | 212 | 113 | 28 |
| E3 step | reference | 5 629 | 1 120 | 1 334 | 3 034 | 56 |
| feedback_poll | defaults (all one-cell) | 1 288 | 1 109 | 4 | 133 | 23 |
| E3 step | defaults | 6 246 | 1 145 | 1 310 | 3 585 | 65 |

Read across the table, five things set the price of a lattice cell:

- **RUN_FOR.** A one-cell RUN_FOR costs about 625 µs on the sleeping-CPU boards (spike, feedback, nrf-feedback, adc), 780-920 µs on nrf-saadc, nrf-idd and E1-E3 typ, and 1 100-1 150 µs with a busy CPU (feedback_poll, E3 step). That is 610-1 130 µs beyond the quantum itself (13-19 µs, section 6).
- **Other External Control requests.** In the references, a `gpio_get` costs 72-280 µs and a `sysbus_read` 79-179 µs (appendix A1c; two samples of 4 calls reach 604 and 1 400 µs). A raw loopback round trip costs 34 µs, so most of the cost is Renode's handling, not the transport.
- **The ngspice thread handoff** (release plus return latency) costs 60-210 µs per grant, against the host's 25 µs condvar round trip. The solver-thread time below excludes it.
- **ngspice runs slower when it is interleaved one cell at a time.** E1 and E2 spend 161 and 172 µs of solver-thread time per accepted point at defaults, and 322 µs in their one-cell references. That is about 175-180 µs more per grant (about 20 µs on the spike's deck).
  - **It is not extra work.** The solver computes the same points, rejections and Newton iterations in both modes: 2.06 and 2.12 iterations per point.
  - **Each iteration is slower.** ngspice's device-load time per iteration grows from 49 to 111 µs on E1, and from 52 to 108 µs on E2. That is 140-143 µs of the increase; bb's callback and vector reads add 14 µs. ngspice's own clock is coarse, but it agrees in all three rounds.
  - **The cause is not measured.** The counters cannot separate cache or TLB refill, core migration and frequency.
  - **What follows:** cheaper per-grant bookkeeping would not remove this. Fewer switches, or keeping the solver's core warm, might.
- **The kernel's own work** costs 14-56 µs per one-cell grant, and up to about 330 µs per long grant on E3 typ at defaults, where record collection dominates. It is never more than 3 % of a run.
- **Queries cost little.** Queries take at most 3.1 % of any default run (adc 2.8 %, nrf-idd 2.0-3.1 %, nrf-saadc 2.1 %, the rest at most 1.2 %). A promise read from Renode costs about 0.2-0.6 ms. So a cheaper promise read would gain a few percent at most.

The board classes follow:

- **Analog-bound.** E1 and E2 spend 160-170 µs per point on the main board's deck, and 84-93 % of their points are forced by the lattice. The spike and feedback boards have a forced share of 98 %, but their solver costs about 4 µs per point, so it does not matter there.
- **E3 step is stiff:** 44 points per cell, 2.3 % forced. Its External Control traffic other than RUN_FOR (the PWM ring and the pin reads) costs as much as RUN_FOR itself.
- **E3 typ is limited by Renode's throughput, not its grant count.** It takes only 433 grants, and Renode still takes 77 % of the run: each RUN_FOR averages 15.9 ms of wall time for 6.2 ms simulated, about 25 µs per quantum on the nRF52840.

## 4. Window-ending edge densities (Phase A item 2)

`edges.py` ran on each case's round-1 defaults run, against its one-cell reference (appendix A2 and `run-a/edges/`). Its terms:
- **Watched edges** are CPU outputs that reach the analog scope or a device, plus bound `#` state outputs.
- **Loop-capped cells** are the one-cell grants of a cyclic plan. Each is either awake or part of a Query back-off tail. Telling the two apart needs `#run`, which only nrf-idd binds.
- **Algorithm S** is simulated at W = 10 ms. Its grant-equivalents are its committed windows plus the quiet grants it keeps. Its attempts add the rollbacks.

| Case | Loop-capped cells (share of run) | Watched edges in them | Edges per cell (rho) | Median gap between edge cells | Algorithm S grant-equivalents / attempts, against defaults' grants |
|---|---|---|---|---|---|
| E1 ok-cold | 57 (0.47 %) | 8 | 0.14 | 1 | 27 / 34 vs 71 |
| E2 s50 | 583 (0.90 %) | 104 | 0.18 | 4 | 342 / 446 vs 732 |
| E3 typ | 160 (0.06 %) | 76 | 0.48 | 1 | 373 / 439 vs 433 |
| E3 step | 2 830 (62.9 %) | 1 738, in 1 663 cells | 0.61 | 1 | 3 362 / 5 025 vs 3 694 |
| adc | 908 (3.0 %) | 17 | 0.019 | - | 619 / 636 vs 1 209 |
| nrf-saadc | 163 (5.4 %) | 45 | 0.28 | - | 132 / 172 vs 209 |
| feedback, nrf-feedback | 58-60 (0.12 %) | 19 | 0.32-0.33 | - | 97-99 / 116-118 vs 117-120 |
| nrf-idd pi | 1 723 (34.5 %); awake 1 295 (25.9 %) | 103 | 0.060; awake 0.080 | 24 | 205 / 307 vs 1 774 |
| feedback_poll | 50 000 (100 %) | 19 | 0.00038 | 2 500 | 60 / 79 vs 50 000 |

What the table says:

- **Too little to merge.** On E1, E2, feedback and nrf-feedback, loop-capped cells are under 1 % of the run. A perfect O1 could remove at most those one-cell grants. On E2 that is 583 × 1.46 ms ≈ 0.85 s of its 15.8 s. On E1 it is about 0.09 s of 2.6 s. Both bounds are generous, and smaller on the baseline host.
  - On E1 and E2 the CPU promises in every quiet grant (`{U10}`), so this also bounds the CPU's awake share.
  - E3 typ's 160 cells (0.06 %) bound only what O1 could merge. Its CPU runs unpromised through the `{devices}` quiet grants (269 837 of 270 000 cells), so its awake share is unknown.
- **Too dense to merge.** E3 step's loop-capped stretches carry a watched edge in 59 % of their cells, and 837 of their 881 gaps between edge cells are 1 cell. Speculation would roll back 1 663 of 2 498 windows.
  - All of these edges are hardware-PWM edges: U10.P0.05 (610) and U10.P0.11 (1 122) driving MOT_A_IN2 and MOT_B_IN2.
  - Its 864 quiet grants average 1.9 cells. That fits promises cut at each PWM edge (AGENTS.md, `nrf-pwm-model`: "no lookahead promise past the next PWM edge"), but this is an inference, not a measurement.
  - Under a published PWM output schedule (the research report's O0), these edges would not end windows. About 40 % of E3 step's run is External Control traffic (RUN_FOR 18 %, other requests 21 %).
- **Where O1 would pay.** Only feedback_poll (50 000 grants to 79 attempts) and nrf-idd (1 774 to 307) have long, edge-sparse awake stretches.
  - feedback_poll is a test firmware written never to sleep.
  - nrf-idd has 52 awake stretches, the boot plus 51 wakes, of about 25 cells each. 102 of its 103 watched edges are `#run`'s own rise and fall, and one is `#hfxo`. They are followed by 428 back-off cells, 8.4 per wake.
- **adc's loop-capped cells.** Up to two thirds of the 908 (at most 604) can be Query back-off tails, and at least 304 are awake. The bound comes from replaying the back-off, which reproduces bb's 603 Queries exactly. On nrf-idd, where `#run` gives the truth, the same bound (804) overstated the back-off (428) by 1.9x.
- **E3 typ's whole-run S figure** counts PWM edges that only the device reads, so it is not a meaningful O1 estimate. Its loop-capped row is.

## 5. The forced-point share (Phase A item 3)

The plan named `deck_run` with recorded edges. I used `BB_NGSPICE_TMAX_CELLS=k` instead, because it keeps the real co-simulation: the firmware, the ADC pushes and the bindings. It changes these things:
- ngspice's TMAX becomes kL;
- the solver's clamp lattice becomes kL;
- corner breakpoints are released every kL;
- at L-points where ngspice has no solver point, the ADC value pushed is interpolated linearly between its neighbours;
- `advance_until` and bench tables are refused.

Each case ran once per k (appendix A3). k = 1 is bb as committed, with the knob unset, and every run used the same `bb` binary.

### 5.1 Points and analog time

| Case | Points at k = 1 | k = 5 | k = 10 | k = 100 | ngspice time at k = 10 (x k = 1) | Simulation s, k = 1 → 10 |
|---|---|---|---|---|---|---|
| E1 ok-cold | 12 948 | 0.267 | 0.181 | 0.098 | 0.18 | 2.92 → 0.89 |
| E1 ok-nominal | 12 898 | 0.266 | 0.179 | 0.101 | 0.23 | 2.40 → 0.97 |
| E1 wrong-cold | 12 807 | 0.263 | 0.174 | 0.093 | 0.15 | 3.32 → 0.96 |
| E1 wrong-nominal | 12 819 | 0.264 | 0.176 | 0.093 | 0.17 | 2.75 → 0.91 |
| E2 s50 | 77 127 | 0.333 | 0.250 | 0.184 | 0.32 | 16.26 → 7.19 |
| E2 s50-none | 65 063 | 0.211 | 0.113 | 0.033 | 0.13 | 12.75 → 3.57 |
| E3 typ | 270 093 | 0.203 | 0.102 | 0.025 | 0.18 | 10.10 → 8.61 |
| E3 step | 198 193 | 0.997 | 0.996 | 0.998 | 1.02 | 23.59 → 24.70 |
| spike | 50 711 | 0.212 | 0.114 | 0.025 | 0.15 | 0.93 → 0.72 |
| adc | 31 055 | 0.273 | 0.198 | 0.127 | 0.62 | 2.72 → 2.57 |
| nrf-saadc | 7 047 | 0.684 | 0.638 | 0.606 | 0.79 | 0.65 → 0.57 |

The k = 5, 10 and 100 columns give points as a multiple of k = 1. These are single runs, not medians, and the times include profiling.

The forced share of section 3 predicts the sweep. Where the share is material, the points at k = 10 fell by 83-90 % of it, which is about what a 10x TMAX can remove. On E3 step, at 2.3 % forced, 0.4 % of the points went.

| Case | Forced share | Points removed at k = 10 |
|---|---|---|
| E1 | 92.7 % | 81.9 % |
| E2 s50 | 84.3 % | 75.0 % |
| E3 typ | 100 % | 89.8 % |
| spike | 98.6 % | 88.6 % |
| adc | 96.6 % | 80.2 % |
| nrf-saadc | 42.6 % | 36.2 % |
| E3 step | 2.3 % | 0.4 % |

At k = 100 (TMAX 1 ms) the spike's outputs are identical to k = 1. ADR-003's rejected "raise `--max-quantum` only" broke `check_spike`, but it coarsened Renode's quantum together with TMAX. With the lattice and Renode's quantum kept, TMAX = 1 ms alone leaves the spike unchanged.

### 5.2 What the checks say

Every run at every k passed the checks the sweep ran:
- `check_dms_rail.py` on E1, with the wrong-order firmware failing exactly LSW-3 as required;
- `check_dms_vsense.py` on s50 against s50-none;
- `check_dms_home.py`, with the step tolerances and the typ corner;
- `check_adc.py` and `check_nrf_saadc.py`;
- the spike's `check_spike.py` and `golden.py`.

**One more check was run afterwards, read-only, on the sweep's outputs.** E1's own gate also checks a VLED golden snapshot: `scripts/dms_rail.sh` `snapshots()`, with `golden.py` at 1 mV / 1 sample on ok-cold and ok-nominal. It is part of `make dms-rail-test`.

| k | ok-cold | ok-nominal |
|---|---|---|
| 1 | pass, 0 mV | pass, 0 mV |
| 5 | pass, 0.92 mV | pass, 0.91 mV |
| 10 | pass, 0.70 mV | **fail**, 8.09 mV at 74.3 ms |
| 100 | **fail**, up to about 9.6 mV | **fail** |

The snapshot is sampled at 100 µs, so it sees less than the 10 µs `nets.csv` comparison below.

Apart from grant records, the records were identical to k = 1 on every case and every k, with three exceptions:

| Case | k | Difference |
|---|---|---|
| E2 s50 | 5, 10, 100 | One SAADC sample log line differs by 1 µV (938 111 against 938 112 µV), with the same code. |
| nrf-saadc | 5 | One sample log line differs by 1 µV (2 203 459 against 2 203 460 µV, code 2507). |
| adc | 100 | Six PA6 (code bit 4) edges come exactly one conversion (999 µs) later. |

### 5.3 What the waveforms say

Largest |difference| against k = 1 in `nets.csv` (10 µs samples), over every probed net (appendix A3, `tmax/compare.json`):

| Case | k = 5 | k = 10 | k = 100 |
|---|---|---|---|
| E1, four cases (VLED) | 7.7-11.0 mV | 9.0-14.2 mV | 12.2-23.2 mV |
| E3 step (COILA_L, at a PWM edge, 37.78 ms) | 9.2 mV | 112.8 mV | 202.3 mV |
| adc (ADC_IN) | 0.06 mV | 0.22 mV | 4.3 mV, and PA6 edges moved |
| E2 s50 (VSYS_SENSE, the only varying net) | 0 | 0 | 1 µV |
| nrf-saadc (AIN) | 1 µV | 1 µV | 1 µV |
| spike (LED_A) | 0 | 0 | 0 |

What the waveform differences show:

- **E1's largest differences sit at the knee of each rail ramp,** where VLED reaches its plateau (98-99.8 % of the final value). Along the 10-90 % part of the ramp, k = 5 and k = 10 agree with k = 1 to 0.05 mV, and k = 100 to 3.2 mV.
- **The values the checks read barely move:**
  - At every k, VLED at P0.06's rise reads 2.971510 V on the cold bench and 3.684020 V on the nominal bench, on the settled plateau.
  - At k = 100, the LSW-2 time moves by 2 µs and LSW-3 by at most 0.03 mV.
  - LED-DATA-V4's margin is 0.30 V (cold). The wrong-order LSW-3 failure clears its 0.7 V limit by 28 mV (nominal) and 93 mV (cold).
- **The repository's whole-waveform VLED bounds** are a different matter:
  - the golden snapshot's 1 mV (section 5.2);
  - `make dms-crosscheck`'s 5 mV;
  - `dms-e1-system`'s 10 mV at every 10 µs sample.

  All three are cross-model comparisons, but at k ≥ 5 E1 moves by about their size. `dms-m5b`'s 10 mV applies only at the check instants.
- **`check_adc.py` and the relative part of `check_dms_vsense.py` judge a run against its own waveform,** so they cannot see drift. adc at k = 100 shows it: its code edges moved by a conversion, and the check passed. `check_nrf_saadc.py` is absolute, to 20 µV against an analytic model.
- **E2's waveform evidence is thin.** Five of its six probed nets are constant, and VSYS_SENSE (sampled every 100 µs) swings by under 1 mV. The real evidence is the 104 logged SAADC samples, which agree to 1 µV. Likewise, E3 typ probes no varying analog net: VSYS is constant, and HOME_N switches between 0 and 3.3 V.
- **E3 step passes its tolerances, but gains nothing,** because its points are not forced. Its 113 mV at 10L is a transient of a few samples at one PWM edge: 7 of 45 001 samples differ by more than 10 mV, with an RMS difference of 0.8 mV.

So rule 3's condition ("keeps the tolerance checks and at least halves analog time") holds for E1 and E2 if the tolerance checks are the check scripts the plan named. E1 fails its own 1 mV VLED snapshot at 10L on one of the two benches. Whether a 1-14 mV change at the ramp's knee is acceptable is a re-baselining question for the approver, which the checks do not answer.

## 6. CPU busy fraction and emulator throughput (Phase A item 4)

**Busy fraction.** On nrf-idd the CPU is awake in 1 295 of 5 000 cells (25.9 %) by `#run`, which is 24.8 % of the time, over 51 wakes plus the boot. The other 428 one-cell cells are back-off tails.

E1, E2 and E3 at their fast benches have no `#run`. A `pi` bench binds it unless a `[[load]] replace` removes U10's `supply_load` (spec/project.md section 3.2). W1's committed co-simulation benches (`w1/bench/w1-cosim.toml`, `w1-cosim-budget.toml`) already draw U10's load from `#run`, `#hfxo` and `#saadc`. They were not run here.

**Renode throughput** on the STM32F103 spike board at `--max-quantum 10ms` (appendix A4; medians of 3):

| Firmware | 10 µs quantum (bb's lattice) | 100 µs | 1 ms |
|---|---|---|---|
| blinky (WFI) | 0.75x real time, 13.3 µs per quantum | 2.9x | 4.8x |
| busyloop | 0.53x, 18.9 µs per quantum | 1.1x | 1.4x |

- **Fixed and variable cost.** Fitting wall time per quantum against the quantum's length gives a fixed part of about 11-15 µs per quantum in WFI, and 11-21 µs busy. The variable part is 0.19-0.23 s of wall time per simulated second in WFI, and 0.69-0.79 s busy.
- **On this host, the fixed part alone caps Renode below real time at bb's 10 µs lattice.** ADR-003 measured 8-10 µs per sync point on the project's host, about 1x.
- **The nRF52840 is slower.** E3 typ's RUN_FORs average about 25 µs per quantum.
- **The quantum is not tunable.** It is run configuration: a different quantum changes Renode's results (ADR-003 D2).

Timing `homing.elf` on another emulator (armagnac or rigless, the plan's 1-2 weeks) is not done.

## 7. Caveats

- **The host is not the baseline host.** Section 2 has the comparison. Against the README's cost table, one-cell grants cost 1.5-3.1x more here, and the reference/defaults ratios are 1.0-1.9x larger. The board classes and the qualitative findings are what carry over.
- **Profiling costs 2-6 %** (section 2). It is spread over every engine and does not change the classes.
- **The TMAX knob is a probe, not a design:**
  - Its outputs depend on the grant partition. This is inferred from the clamp to the grant end; no partition-varied TMAX run was made.
  - It refuses `advance_until`, which rules out feedback, nrf-feedback and nrf-idd.
  - It interpolates ADC pushes.
  - It scales ngspice's own TMAX-derived limits (`delmin` = 1e-11 · TMAX and the minimum breakpoint spacing).
  - The TMAX rows are single runs.
- **The forced share is a classification** from ngspice's step proposal and bb's clamp, read only. The sweep confirms it empirically (section 5.1).
- **The edge figures are partly bounds.** Without `#run`, the loop-capped cells are split into awake and back-off only by the replay's bound. `edges.py`'s last fix, the back-off split, was checked by hand and by its tests, not by a second agent review.
- **ngspice's slowdown in references** is measured. Its cause is not.
- **Not run:**
  - E2's other cases (s1, c5, sag);
  - the W1 and W2 boards, including W1's `#run`-bound co-simulation;
  - the pool. Every run was fresh, like the cost table's fresh rows.

## 8. Files

**Committed** with this report, in `docs/research/`:
- [`unified-engine.md`](unified-engine.md): the research report whose section 8 this Phase A follows.
- [`phase-a-appendix.md`](phase-a-appendix.md): the data appendix. Its paths are placeholders: `$SCRATCH` is the measurement directory and `$TARGET` the measurement build's target directory.

**Not committed.** These were kept outside the repository, on the measurement host:
- the measurement patch `profile.patch`, and the worktree it was applied to (detached at 5942ce8);
- the raw data:
  - `run-a/`, the matrix: `runs.tsv`, `host.txt`, `prof.json` and `edges/`;
  - `tmax/`, the sweep: each run's `.log` and `.check.txt`, and `compare.json`;
  - `ab/`, `emu/` and `bench/`;
- the scripts: `run_matrix.sh`, `edges.py`, `prof_agg.py`, `tmax_sweep.sh`, `compare_k.py`, `ab_overhead.sh`, `emu_tput.sh`, `bench/pingpong.c` and `appendix.py`;
- the verification findings, each check with its scripts.

The file names in this report and in the appendix refer to those files. The measurements changed no repository file.
