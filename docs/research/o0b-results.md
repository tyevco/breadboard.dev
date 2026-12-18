# Unified engine research, Phase B: the O0b held-drive spike

This is experiment 5 of [the research report](unified-engine.md), run on 2026-12-17. The prototype is on the local branch `p2/o0b` (commits abc0978 and 0a7a735 on top of cde1bb7). It is a spike: nothing in it is merged, and the branch is not pushed. The report measures the drive and states what an adoption would still need. It makes no decision.

**Status (2026-12-18).** The approver adopted O0b and kept the byte-gated one-cell references as the definition of a correct result (ADR-003, decisions 11-13). The design is ADR-003 Amendment 13; later ADR-003 amendments record its steps as implemented.

## 1. Summary

The held drive replaces one-cell `RUN_FOR` stepping with long `RUN_FOR` chunks that Renode itself pauses at every lattice point, through External Control's time-elapsed callback (command 7). On every board it ran on, it gives outputs byte-identical to the `RUN_FOR` drive or to the `RUN_FOR`-made golden, the whole `events.jsonl` included (W2 is refused). It takes 0.33-0.67 ms of wall time off each lattice cell.

Simulation time of the one-cell reference, medians, measured twice under the measurement lock (section 4):

| Board | Cells | Session 1: RUN_FOR / held | Gain | Session 2: RUN_FOR / held | Gain |
|---|---|---|---|---|---|
| spike | 50 000 | 36.78 / 8.81 s | 4.17x | 26.54 / 7.48 s | 3.55x |
| feedback | 50 000 | 38.74 / 9.94 s | 3.90x | 24.49 / 7.78 s | 3.15x |
| nrf-feedback | 50 000 | 35.65 / 10.25 s | 3.48x | 31.24 / 8.79 s | 3.55x |
| feedback_poll | 50 000 | | | 46.73 / 28.61 s | 1.63x |
| adc | 30 000 | 36.73 / 19.74 s | 1.86x | 29.54 / 15.87 s | 1.86x |
| E1 ok-cold | 12 000 | 18.31 / 11.85 s | 1.55x | 17.11 / 9.15 s (N = 9: 17.22 / 10.39 s) | 1.87x (1.66x) |
| E3 step | 4 500 | 26.35 / 23.32 s | 1.13x | 21.23 / 18.70 s | 1.14x |

Every success criterion of the design is met and no kill criterion fires (section 6). The design's log comparison found one new Renode warning at K = 1 and in the noop rung, which section 5 judges benign. The gain is largest where a cell is mostly the per-`RUN_FOR` overhead: the one-cell references with sleeping firmware (spike, feedback, nrf-feedback) gain 3.1-4.2x. It is smaller with busy firmware (the polling firmware, 1.63x) and where ngspice dominates the cell (E3 step, about 1.1x). Two long references were also run once each, outside the measurement protocol: ec-long (150 000 cells) took 149 s with `RUN_FOR` and 88 s held (1.68x), and E3 typ (270 000 cells) took 243 s with `RUN_FOR` and 103 s held (2.35x).

ADR-003 measured a held-sync drive in Phase 0 and rejected it (its "Rejected alternatives" table). Section 9 takes its reasons one by one.

## 2. What was built

`bb run --renode-drive held` (default `run-for`), for one-cell references only. The drive is in `engines/cpu-renode/src/protocol.rs`, `engines/cpu-renode/src/lib.rs` and `cli/src/main.rs` (about 690 added lines, two protocol unit tests among them). The branch also adds `scripts/o0b_perf.sh` and the `make o0b-perf` target (in `MEASURE_TARGETS`), gives `scripts/perf_ab.sh` an opt-in warm-up and alternating order (`PERF_AB_WARMUP`, `PERF_AB_ORDER`; the defaults are unchanged), and adds a row to `site/reference/cli.md`. Nothing under `spec/`, `bbcore/` or `engines/cpu-renode/platforms/` changed, and Renode stays at 1.17.0.

- **Registration.** bb registers `TIME_ELAPSED_CALLBACK` once per External Control connection, while Renode is paused. Renode accepts every registration and adds one hold per sync point for each, so bb keeps a flag and re-registers only after a reconnect, which creates a new command object.
- **Chunks.** bb sends one `RUN_FOR` of K cells without waiting for its answer (`BB_RENODE_HELD_CHUNK`, default 1000; 0 is the whole run). At each master sync point Renode sends an event and blocks until bb answers it. bb keeps the hold open while the kernel does the cell's exchange: the polls, verify and input writes run as nested requests on Renode's default thread. The next advance answers the hold, and Renode runs one more cell.
- **Message count.** bb sends one ack per cell where it used to send one `RUN_FOR`, plus one `RUN_FOR` per chunk and one registration per connection. At K = 1000 the External Control message count per cell, and Renode's receive-thread leak, are therefore unchanged to within 0.1 %. At K = 1 and in the noop rung bb sends two messages per cell. Reconnects happen only at chunk starts.
- **t = 0.** The first `RUN_FOR` has a zero-length sync phase at t = 0, which produces one hold with ns = 0. bb answers it at once. Every held run had exactly one.
- **The end.** bb answers the last hold and waits for the last chunk's answer, so Renode is paused at the end exactly as after the last `RUN_FOR`. Events from the last exchange's nested requests stay where the `RUN_FOR` drive leaves them.
- **Errors.** By Renode's source, closing the connection while a chunk is in flight would deadlock: `DisposeHandlers` joins the default thread while it holds the lock that the running `RUN_FOR` needs to send its answer. This was not reproduced. `Drop` therefore kills Renode whenever a chunk is in flight, and keeps its work directory. An error in another engine (the scheduler returns before `end_of_run`) takes this path.
- **Fences.** The CLI refuses held mode unless every grant is one lattice cell (`--max-quantum` equal to `--renode-quantum`, or a cyclic board with `--lookahead off`), refuses `--gdb`, and turns the pool off. The engine refuses a multi-cell grant, a brown-out reset inside a hold, and fault injection, and gives no lookahead promise.
- **Test knobs.** `BB_RENODE_HELD_MODE=noop` answers each hold at once, one cell per `RUN_FOR` (rung (b) of the design's bisect ladder; held at K = 1 is rung (c)). `BB_O0B_KEEP_LOG` copies `renode.log`. `BB_O0B_BAD_ACK` corrupts one hold ack (the log check's negative control). `run.json` records `renode_drive` and the two `BB_RENODE_HELD_*` knobs only on held runs.

## 3. Byte identity

Every comparison is of `nets.csv`, `nets.vcd` and the whole `events.jsonl` (grant records included). The six references, ec-reconnect, `--verify every`, analog-first and the polling firmware are compared with both the `RUN_FOR` run of the same board and every line of its committed golden. The spike's golden has no `events.jsonl` line, so its whole-file comparison is against the `RUN_FOR` run only. nrf-idd and nrf-saadc are compared with their goldens, and ec-long, E3 typ and the device board with a `RUN_FOR` run (E3 typ also with its golden).

| What | Boards | Result |
|---|---|---|
| K = 1000, 1, 0 and the noop rung | spike, feedback, adc, nrf-feedback, E1 ok-cold, E3 step | identical |
| ec-reconnect at 2 000 messages, K = 1000 and 100 | feedback, adc | identical; registrations = reconnects + 1 (22-67 reconnects) |
| `--verify every` | spike | identical |
| `--engine-order analog-first` | feedback, adc | identical |
| Polling firmware (`feedback_poll.elf`), K = 1, 1000, 0 | feedback | identical; equal to `tests/golden/feedback` |
| nRF supply current (`pi-idd`), one-cell references | nrf-idd duty, radio, feedback | equal to `tests/golden/pi-idd` |
| E3 typ, 270 000 cells, 8 reconnects | E3 | equal to `tests/golden/dms-home/typ` and to its `RUN_FOR` run |
| ec-long, 150 000 cells, 9 reconnects | adc | identical to the `RUN_FOR` run; `check_adc.py` passes |
| Device board (`tests/device-smoke`, M1 in a loop with the CPU), 200 ms | feedback firmware with `dms/mechanism` | identical; `check_device_smoke.py` passes on both (HOME_N rises at 57.04 ms, PA6 follows) |
| Determinism, 10 runs each, 5 in parallel | feedback, E1, E3 step at K = 1000; E3 step at K = 1 and 0 | one hash per file, equal to the `RUN_FOR` run |

Every row ran on the committed prototype (abc0978, binary sha256 ddd6ae03..., in `v3` and `v3x`). An earlier matrix on earlier builds, whose binary hashes were not recorded, gave the same results on every row the two share. Before the final matrix existed, an independent verifier recomputed every hash of that earlier matrix and of timing session 1 from the raw files, and ran nrf-saadc held on an earlier build (30 ms, equal to `tests/golden/nrf-saadc`).

## 4. Timing

The protocol is ADR-003's (`scripts/perf_ab.sh`, with the branch's opt-in warm-up and ABBA order in session 2): A (`RUN_FOR`) and B (held, K = 1000) interleaved, N runs of each, medians of the simulation time (the run after engine startup, end of run included), fresh Renode on both sides, under the host measurement lock (`make o0b-perf`). The host is a 4-CPU VM, idle apart from the measurement (load 0.9-1.7). Every B run equalled A's first run in `nets.csv`, `nets.vcd` and the non-grant records, and every A and B run had the same grant count.

- **Session 1** used an earlier build than abc0978, whose binary hash was not recorded. It ran N = 5 with A always before B and no warm-up, and a spike K sweep at N = 3.
- **Session 2** used the committed build (sha256 ddd6ae03...) with one uncounted warm-up, the order alternating ABBA, and N = 5. It added the polling firmware, a spike at K = 100 (N = 3), and E1 again at N = 9.

| Board | Session 1 paired gains | Session 2 paired gains | CPU gain (1 / 2) | Held per cell (1 / 2) | Saving per cell (1 / 2) |
|---|---|---|---|---|---|
| spike | 3.84-4.22 | 3.24-3.70 | 2.04 / 1.80 | 176 / 150 µs | 559 / 381 µs |
| feedback | 3.57-4.16 | 2.81-3.23 | 2.07 / 1.70 | 199 / 156 µs | 576 / 334 µs |
| nrf-feedback | 3.19-3.82 | 3.29-4.13 | 2.02 / 1.78 | 205 / 176 µs | 508 / 449 µs |
| feedback_poll | | 1.45-1.71 | - / 1.47 | - / 572 µs | - / 362 µs |
| adc | 1.82-1.98 | 1.76-1.95 | 1.52 / 1.39 | 658 / 529 µs | 566 / 456 µs |
| E1 ok-cold | 1.49-1.70 | 1.74-2.09 (N = 9: 1.58-1.87) | 1.38 / 1.40 (1.31) | 987 / 762 µs | 538 / 663 µs |
| E3 step | 0.99-1.24 | 1.12-1.26 | 1.14 / 1.12 | 5182 / 4156 µs | 673 / 562 µs |

What the numbers say:
- **The two sessions disagree on absolute times.** Session 2's medians were 7-37 % lower with `RUN_FOR` (feedback 38.7 s, then 24.5 s) and 14-23 % lower held. The cause is not known: the host, the run order, the warm-up and the build all changed between the sessions. The gains moved less, though by up to 0.75 between sessions (feedback, 3.90x then 3.15x), and within session 2 E1 gave 1.87x at N = 5 and 1.66x at N = 9. Only adc and E3 step repeated within 0.01x.
- **The saving is per cell, but not constant.** It is 0.33-0.67 ms per cell across boards and sessions. By the source, it is the per-`RUN_FOR` work that the held drive skips inside a chunk: `PauseAll`, `InnerStartAll` and the CPU thread's exit and restart. The K sweep agrees in direction (more chunks, less saving). This attribution was not measured directly.
- **The held drive uses spare cores.** Its CPU gain (1.1-2.1x, user and system time of the whole run, engine startup included) is below its total wall gain on every board except E3 step, where the two are equal within 0.02. Held runs use more than one core on the light boards (CPU time 1.3-1.5 times the total wall time), `RUN_FOR` 0.8-0.95 times. On a loaded host the wall gain may move toward the CPU gain; that was not measured.
- **E1 meets the 1.5x criterion** in all three measurements (medians 1.55x, 1.87x, 1.66x). One of its 19 paired runs (session 1, round 1) was below 1.5x.
- **E3 step's saving is resolved in session 2** (every paired run 1.12x or more). In session 1 one round was 0.99x.
- **K.** On the spike, K = 0 (4.00x) and K = 1000 (4.17x) are equal within noise in session 1. K = 100 took about 12 % more held time than K = 1000 in session 2 (8.37 s against 7.48 s, N = 3). K = 1 is slower than `RUN_FOR` (0.82x): it adds a hold to every `RUN_FOR` and saves nothing.
- **Against the design's estimates:** spike class 1.8-2.7x expected, 3.1-4.2x measured; E1 1.7-2.0x expected, 1.55-1.87x measured; adc 1.4-1.7x expected, 1.86x measured; E3 step 1.2x expected, 1.13-1.14x measured.

## 5. Health checks

- **Renode's logs.** Every held run's `renode.log` was kept: the final matrix has 59 held logs and 39 `RUN_FOR` logs, and the re-runs on the committed build 34 held logs and two `RUN_FOR` logs. No External Control error appears in any of them. The warning and error lines of each held log equal those of its `RUN_FOR` log on all six boards, with one exception: Renode's `Thread has been woken up 2 times, verify your condition`.
- **That warning is benign, and both drives produce it.** It is a log-only diagnostic in `MonitorCondition.Wait` (renode-infrastructure `Main/Utilities/MonitorCondition.cs:70-73`): after it logs, the wait returns exactly as after one wake. Renode's `TimeHandle` waits on six such conditions (`Main/Time/TimeHandle.cs:119-124`), and the line names neither the thread nor the condition. By elimination in the source it is most likely the CPU thread's wait for a time grant, when the thread outlives a `RUN_FOR` boundary. Nothing that decides results depends on that wait's wake count: the grant, the instruction budget and the order of delayed actions all come from the master time source.
  - The held K = 1 rung widens the window, so it shows the warning most: 7-63 per run, 124 over the six K = 1 runs.
  - The noop rung showed it once each on feedback, adc and nrf-feedback.
  - Of the 64 held runs at K = 0 and K = 1000 on the committed build, two showed it once each (E3 typ, 270 000 cells, and one of the 30 parallel determinism runs).
  - The `RUN_FOR` drive shows it too: once in nine serial runs, and 0-10 times per run with five sets of runs in parallel.
  - Every run that logged it was byte-identical.
- **Negative control.** `BB_O0B_BAD_ACK=100:invalid` answers one hold with InvalidCommand. On all six boards Renode logged one `[ERROR] bb: Command TimeElapsedCallback is not supported by the connected external` per connection, the log comparison failed naming that line, and the outputs stayed byte-identical. The `error` and wrong-id variants, run on the spike only, were caught the same way. Renode releases a hold on the first response its internal handler receives, whatever the response's type or id, so a wrong ack shows only in `renode.log` (an id with bit 15 set would instead hang Renode until bb's I/O timeout). A mistyped knob does not fire, and the control script requires the knob's own marker, so a typo cannot pass silently.
- **Refusals.** A non-one-cell run, `--gdb` and an unknown drive are refused before any output is written. A W2 bench is refused by the engine only when its first brown-out arrives, mid-run, after the outputs have started. An earlier version admitted a cyclic board with `--lookahead on` and the plugin off, and the engine then refused it mid-run. The CLI now tests the kernel's own lookahead flag, and the committed build refuses that case before writing anything (`v3x`).
- **Error path.** An ngspice watchdog error in the first cell, with a chunk in flight and a fresh cache (the JIT profile gather), ended in 3.2 s with Renode killed, no orphan process and the work directory kept.

## 6. The design's criteria

| Criterion | Result |
|---|---|
| All six identical at K = 1, 1000 and 0 | met |
| ec-reconnect identical, registrations = reconnects + 1 | met |
| 10-run determinism | met |
| Spike class at least 2.0x | met: 3.15-4.17x |
| E1 at least 1.5x | met: 1.55x, 1.87x, 1.66x (one of 19 paired runs below) |
| Log check of design section 7.1 (no new warning or error against the `RUN_FOR` log) | met at K = 1000 and 0; at K = 1 and in the noop rung only Renode's `Thread has been woken up` warning is new (section 5) |
| Kill: an inherent byte difference | none |
| Kill: a hang or External Control error | none (the negative control shows the check can fail) |
| Kill: nondeterminism | none |
| Kill: needs a plugin, Renode or `spec/` change beyond the `spec/time-grant.md` wording | none (the wording change is in section 9) |

## 7. Open questions of the design

- **9.1 Does the hold itself perturb anything?** Not in the outputs: the noop rung (registration plus an immediate answer) is byte-identical on all six. It does add Renode's `Thread has been woken up` warning on some boards (section 5).
- **9.2 What do nested requests cost?** This was not measured directly. The saving per cell is no smaller on adc and E1, which send host-port reads and writes as nested requests, than on the spike. The saving moves by up to 0.24 ms per cell between sessions on one board, so this only rules out a change in their cost larger than about that.
- **9.3 Is removing the per-cell pause invisible on a busy CPU?** Yes on E3 step and the polling firmware, at K = 1, 1000 and 0.
- **9.4 Does `bb_nrf52_state.cs`'s `SyncEntry` hold?** Yes: the nrf-idd references, with their `#run` edges, equal their goldens.
- **9.5 What does the hold cost?** This was not measured directly. The held per-cell time on the spike (150-176 µs, everything included) bounds it.
- **9.6 Is the t = 0 hold the only stray one?** Yes, in every held run.
- **9.7 Does a K = 0 run grow Renode's memory?** In one sampled run of each, no more than with `RUN_FOR`. Renode's peak RSS over a 500 ms spike was 618 MB with `RUN_FOR`, and 485 MB (K = 0) and 486 MB (K = 1000) held. Over ec-long it was 655 MB against 443 MB.
- **9.8 Delayed-action order at a boundary.** In the held drive, bb's boundary work runs before the stock delayed actions due at that lattice point. With `RUN_FOR` it runs after them (design D4). The actions were not counted. E1 and E3 (Zephyr, with the UART's deferred interrupt enable) are byte-identical at every K tried (1, 1000, 0 and the noop rung), so on these boards the order change is invisible. A board with UART RX or PPI deferrals would need its own comparison.
- **9.9 Can a lease run held?** Not tried: held mode turns the pool off.

## 8. Limits

- **One-cell references only.** Default runs with lookahead take long grants and already avoid most per-cell cost. The held drive speeds up the references that the gates compare against.
- **K = 0 has no reconnect.** Reconnects happen only at chunk starts, so a K = 0 run must fit in one connection. ec-long at K = 0 stopped at bb's 400 000-message limit, as expected. K bounds how far a connection runs past the reconnect threshold to one chunk's messages. At K = 1000 that is a few thousand.
- **Fresh Renode only.** The comparison in section 4 is fresh against fresh. Held runs cannot lease from the pool yet, so a pooled `RUN_FOR` reference saves its startup (about 2 s) and a held one does not. Against a pooled `RUN_FOR` reference, the held drive gains its simulation-time saving minus about 2 s: about 0.5-1 s on E3 step and about 4.5-6 s on E1.
- **Not covered.** The drive was not run on the W2 brown-out boards (refused), with `--gdb` (refused), on the pool, or on these committed one-cell references: E2 vsense, the nRF PWM board, W1 (the POWER model's `#pofwarn` input), the bench engine's playback into MCU inputs (`make bench-gate`), `make multi-producer`, `make pi-glue` (`#oe` outputs), E1 on the system, E3 worst and park, the E3 project cases and `adc-kicad`.
- **One host.** All timings come from one 4-CPU VM, whose simulation times moved by up to 37 % between the two sessions.

## 9. What an adoption would need

ADR-003 rejected a held-sync Renode drive ("Rejected alternatives": 2.3-3.4x faster in one-cell lockstep). Its reasons, and where this spike stands on each:
- **"The callback can never be unregistered, so every later sync point costs 150-200 µs."** Within one run this does not matter: a held run is one-cell throughout and never takes a long grant. It could matter for the pool, if a Renode process kept the registration into its next lease. Between leases the pool ends the External Control session and clears the machine, which should drop the registration with its command object, but that was not tested. Held runs therefore stay off the pool until `make pool-equiv` shows that a lease after a held lease is unaffected.
- **"Long grants in held mode took 7.5-10 s."** Not applicable: the drive refuses anything but one-cell grants.
- **"Incompatible with D4/D5" (lookahead promises).** Fenced: the drive gives no promise and runs only where the kernel takes no promise.
- **"Rests on undocumented nested-request behaviour."** Still true. The spike's answer is evidence, not documentation: byte identity on every board above, at every K tried, and a log check with a working negative control. Renode stays pinned at 1.17.0.

What an adoption would still need:
- An ADR-003 amendment, and new wording for `spec/time-grant.md` ("What engines MUST NOT do": for Renode "only `RunFor` calls that each end on a lattice point at or before `g`"; a held chunk ends after `g`) and for the matching entry in AGENTS.md's "Known bad ideas".
- A gate: the one-cell references of the committed boards, held against `RUN_FOR`, byte for byte, with ec-reconnect at a small K (100), and each held run's `renode.log` checked for External Control errors and compared with the `RUN_FOR` log, because a wrong ack changes no output and shows only there.
- The held gate joins the gates a Renode upgrade must pass (AGENTS.md, "Rules"), because the drive relies on `TimeElapsedCallbackCommand`, nested requests and the way Renode pairs responses.
- Rules for new boards and models. A model reached by a nested request must not call `ExecuteInNearestSyncedState(..., executeImmediately: true)` or `ObtainPausedState`. A board with a stock delayed action at a lattice point (UART RX, PPI) needs its own byte comparison, because bb's boundary work now runs before such actions (design D4, D9).
- A decision for what the drive refuses: W2 (brown-out) and `--gdb` runs keep the `RUN_FOR` drive.
- `make pool-equiv` with held configurations, then held leases.
- A cost-table row with the ADR-003 protocol, and the `make test` saving measured, since `make test` runs its references on a warm pool.
- The `make test` steps that run one-cell references would switch to the held drive.

## 10. Files

**Committed** with this report: this file, in `docs/research/`.

**Not committed.** These were kept outside the repository, on the measurement host:
- the prototype, on the local branch `p2/o0b` (commits abc0978 and 0a7a735 on top of cde1bb7), in its own worktree;
- the design (with its review log), the harness scripts (`run_refs.sh`, `check.py`, `logset.sh`, `matrix.sh`, `matrix2.sh`, `extra.sh`, `nrf_idd.sh`, `negctl.sh`) and the verifiers' notes;
- the raw runs: the earlier matrix, the final matrix (`v3`) and the re-runs on the committed build (`v3x`), each with its summary;
- the timings: `o0b-perf` (session 1), `o0b-perf-v3` (session 2) and `o0b-perf-e1n9`, each case with its `results.tsv`.

The file and directory names in this report refer to those files.
