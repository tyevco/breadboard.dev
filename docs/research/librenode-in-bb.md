# Unified engine research, Phase D item 12: librenode inside bb, a trial

This trial ran on 2026-12-20 in the worktree `~/src/bb-librenode`, on the local branch `p2/librenode`. The branch is never to be merged. On 2026-12-22 it was pushed, unchanged at 44c0fc2, as [`research/librenode-in-bb`](https://github.com/tyevco/breadboard.dev/tree/research/librenode-in-bb), so its commits named in this report can be fetched: 0754eca, b2e9d47, cdb950a, 4922c3d and 86210cd (the transport, its tests and its fixes), and 331e8c3 and f6d9b41 (earlier versions of this report). The branch was made from 092caf3, then the head of the branch `p2/r1171-trial` (pushed as `research/renode-1.17.1-trial`), so it also holds 24e59b3 and 3afeca8, cited below; 092caf3 is an earlier version of the [1.17.1 trial](renode-1.17.1-trial.md)'s report. Section 2.3 describes the transport. Paths and line numbers in bb's tree that this report cites, "read" ones included, refer to `p2/librenode` at 86210cd. d95a00e, the measurement's benchmark, is on the branch `research/librenode-bench`. CI uses the pinned Renode 1.17.0, so its run of the pushed branch ([51159702504](https://github.com/tyevco/breadboard.dev/actions/runs/51159702504)) fails by design: seven of eight jobs pass, and `test` stops at `dms-vsense-test`, whose four inherited 1.17.1 goldens do not match (the steps after it did not run).

The trial follows [the 1.17.1 measurement](renode-1.17.1.md) ("the measurement") and [the 1.17.1 trial](renode-1.17.1-trial.md) ("the 1.17.1 trial"). The measurement ran librenode, Renode's in-process library, in a bare benchmark. Here bb itself drives Renode 1.17.1 through librenode, as an opt-in second transport beside External Control over TCP. The trial asks three things. Does an in-process run give the same outputs as the TCP run of the same arguments, byte for byte? Which gates pass in process, and why does each failure fail? What does a cell cost in process against TCP inside bb? The report measures and decides nothing.

Every number comes from a raw file named beside it, or from the command given. `$S` stands for the trial's directory `/tmp/claude-0/s/915500767492/scratchpad/lrn`, `$T` for the 1.17.1 trial's, `/tmp/claude-0/s/915500767492/scratchpad/r1171t`, and `$R` for the measurement's, `/tmp/claude-0/s/915500767492/scratchpad/r1171`. All three are scratch directories that exist only on the trial host. Readers of this report cannot see them: nothing under them is committed or published, and a reboot or a cleanup can clear them (section 8). "Read" marks a fact taken from source; "inference" marks a conclusion that no run has tested. "TCP" is bb's External Control transport (Renode a child process connected to bb's listener); "in process" is the new one.

The trial ran in stages: design, design review, implement, code review, gates, timing, report, and a verification with its fixes, then this recheck. A stage's "account" is the summary it returned at its end. The accounts and the two reviews' own texts are not kept as files, so a claim credited to an account cannot be checked from `$S`. `$S/implement/findings-decisions.md` restates the design review's findings with what was done about each; the code review's findings are known from 4922c3d and its probes under `$S/review/`.

## 1. Summary

1. **What was built.** An in-process Renode transport for bb's Renode engine, on Renode 1.17.1 only (section 2.3). `bb run --renode-transport inproc` (hidden from the usage) or `BB_RENODE_TRANSPORT=inproc` selects it; TCP stays the default. bb loads `librenode.so` at run time, runs Renode on a host thread of its own, and passes the same External Control messages as over TCP under `protocol::Client`. Five commits on top of 092caf3 (see the opening), 10 files, +3 618/-62 lines (`git diff --shortstat 092caf3 86210cd`).
2. **The outputs are the same on both transports in every comparison made** (section 4.5). Nothing differed:
   - `make held-equiv`'s set on 1.17.1, run once per transport: 121 of 121 cases the same, 462 files byte for byte, the whole `events.jsonl` included;
   - the 312 runs of the timing sessions (26 pairs, 12 runs each): every run equal to its pair's first counted TCP run;
   - `make ec-long`'s two runs, the failure-path runs, the memory runs, the implement stage's six smoke cases, and the event streams of `make inproc-test`.
3. **Gates in process** (section 4.3). 33 of `make test`'s 36 steps without `cargo-test` pass in process. The three failures are by design: no External Control reconnect in process (`ec-reconnect`), no JIT startup profile (`held-equiv-test`'s `spike-jit`), and `--gdb` refused (`gdb-test`). Of the targeted gates, `partition`, `feedback-open`, `lookahead-inert`, `lookahead-equiv`, `adc-equiv`, `dms-rail` and `dms-vsense` pass. `make dms-home` fails only E3 typ's peak-RSS budget, which counts Renode once Renode is in bb's process. `make held-equiv` fails only `e3-step-ec`'s reconnect check, and `make ec-long` only its reconnect check. `make inspect-api` needs `--gdb`, which is refused.
4. **TCP and 1.17.0 are unchanged where checked** (section 4.2), except that every `bb run`, 1.17.0 included, now reads `BB_RENODE_TRANSPORT` and fails on a non-empty value other than `tcp` or `inproc` (section 2.3). `make test` passes 37 of 37 at the final head on 1.17.0 (with the 1.17.0 goldens) and on 1.17.1 over TCP. On 1.17.0, E1 ok-cold at the defaults and held gives every output file byte for byte as the 1.17.1 trial's bb does. An in-process request on 1.17.0 is refused before any output.
5. **Four transport bugs and one design error were found and fixed** (sections 3.3 and 4.4). Three of the bugs were found after the first commit: a race in the router's error report (a unit test failed 7 of 400 runs), a race in the start-failure path (read, not run), and an empty error text when a session fails in process. Two were found and fixed before it: a design error (bb's signal actions saved too late) and a start race (section 3.3). Only the error text's fix has gate runs on both sides of it, at 4922c3d and 86210cd, with the same results (section 4.3); that the other fixes changed no outputs is inference.
6. **Cost** (section 5; under the lock, Renode fresh on both sides). The ratios below are paired medians (in process / TCP per round), inverted. A difference counts as resolved when every paired round agrees. The held rows ran in two sessions, A1 and A2 (section 5.1):
   - **Held one-cell references:** in process faster on all seven rows, in 10 of 10 rounds each, by 1.19x (feedback and the polling firmware, paired 0.839 and 0.841) to 1.47x (adc, paired 0.682). Per session, by ratios of medians, 1.20-1.45x (A1) and 1.17-1.57x (A2). The held spike cell is 131.8 and 114.4 µs in process against 167.4 and 141.4 µs over TCP (A1, A2). The ratios of the medians pooled over both sessions (section 5.2's table) mix two sessions of different level and are not the headline.
   - **`run-for` one-cell references:** in process faster on six of seven rows in 5 of 5 rounds, by 1.19x (E3 step, paired 0.840) to 1.38x (adc, paired 0.727); nrf-feedback 4 of 5 (paired 0.890). Ratios of medians 1.22x-1.41x on those six (1.19x on nrf-feedback; one session).
   - **bb's defaults:** only adc is resolved (1.18x faster in process, paired 0.851). Engine startup is slower in process in 115 of 130 rounds, by a median 0.40 s, so a short run at the defaults takes longer in process.
   - **Against the benchmark** (inference): bb's held spike cell saves 27.6 µs in process (paired median), about 35 % of the 79.5 µs that the bare benchmark saved (the measurement's per-run means, the statistic that matches bb's per-run averages), so inside bb the in-process transport saves about 52 µs per cell less than in the benchmark (section 5.7).
7. **Memory** (sections 4.7, 5.6). bb's own peak RSS now holds Renode: 386-617 MiB across the timing pairs (medians per pair), against 17-43 MiB for bb over TCP. Against bb plus its Renode child over TCP it is lower in 22 of 26 pairs. On E3 typ it exceeds `make dms-home-rss`'s budget of 403 627 kB, which counts bb alone.
8. **What an adoption would still need** is in section 6: facts, not a verdict.

## 2. Setup

### 2.1 Host, worktree and commits

- **Host.** The measurement's and the 1.17.1 trial's host: 4 vCPUs (`nproc`), Intel Xeon at 2.30 GHz (`/proc/cpuinfo`), 16 087 MB (`free -m`), Linux 6.18.44-fc-v3140 (`uname -r`). It is not AGENTS.md's 24-CPU baseline host.
- **Worktree.** `/root/src/bb-librenode` on `p2/librenode`, made from `/root/src/bb-r1171t` with `WORKTREE_BASE=092caf3 WORKTREE_BRANCH=p2/librenode make worktree TRACK=librenode`. 092caf3 was `p2/r1171-trial`'s head at the time; that branch has a later commit now, a recheck of the 1.17.1 trial report. `git branch --unset-upstream` answered that no upstream was set; `git config --get branch.p2/librenode.remote` prints nothing. `git worktree list` now has 9 entries.
- **`local.mk`.** `CARGO_TARGET_DIR=/root/.cache/bb-target-wt-librenode` and `BB_SCRATCH=/root/.cache/bb-wt-librenode`. No `DMS_REPO`: there is no dial-me-spinner checkout on this host.
- **bb.** Release builds of `/root/.cache/bb-target-wt-librenode/release/bb`: sha256 `5de5010ed91a6a22…` at 86210cd (the final gates and every timing session), `c8a3c7005bdff264…` at 4922c3d (the first gates), `7d4805dfe04d774f…` at cdb950a (the code review's probes). Each gate run through `run_gate.sh` records the hash before and after the run in its `meta.txt`, and each timing session's `meta.txt` records the full hash before and after; none changed within a run or a session. The `make inproc-test` runs (`final-inproc-test/meta.txt`, `fixes/inproc-test/meta.txt`) record no bb hash, and the logs `g5.log`, `g5v2.log`, `g5sig.log` and `g6.log` record it at their start only. The 1.17.1 trial's bb, `/root/.cache/bb-target-wt-r1171t/release/bb`, sha256 `d21d9dae9d72a64e…`, is the TCP reference binary of section 4.2.

| Commit | What | Files |
|---|---|---|
| 0754eca | the transport: `inproc.rs`, the protocol, engine, ngspice and CLI changes, with their unit tests | 8, +2 383/-62 |
| b2e9d47 | the in-process engine tests (`make inproc-test`) | 2, +1 054 |
| cdb950a | the tests remove the workdirs their children keep | 1 |
| 4922c3d | the code review's five findings (section 3.4) | 4, +103/-17 |
| 86210cd | a session that fails in process says why (section 4.4) | 2, +83/-5 |
| 331e8c3, f6d9b41 and this recheck | this file and the status line in [unified-engine.md](unified-engine.md) | 2 |

(`git show --stat` of each commit.)

### 2.2 How each transport and each Renode was selected and checked

| | 1.17.0 | 1.17.1 over TCP | 1.17.1 in process |
|---|---|---|---|
| Launcher | `~/.local/bin/renode` → `/root/.local/opt/renode-1.17.0/renode` (`ls -la`) | `/root/.local/opt/renode-1.17.1/renode` | the same, for `Renode.deps.json` and the install root |
| `Renode.deps.json`, first `"Renode/` key | `"Renode/1.17.0"` | `"Renode/1.17.1"` | `"Renode/1.17.1"` |
| Library | | | `/root/.local/opt/renode-1.17.1/platform-lib/linux-x64/librenode.so`, sha256 `874c41ff27304748…` (`sha256sum`; timing `meta.txt`) |
| Gates | `BB_RENODE`, `RENODE`, `BB_RENODE_TRANSPORT` and `BB_RENODE_POOL` unset | `BB_RENODE` and `RENODE` both set to the 1.17.1 launcher, as two assignments | the same, plus `BB_RENODE_TRANSPORT=inproc` and `POOL=0` |
| Timing | not timed | `bb run --renode <1.17.1> --renode-transport tcp` | `bb run --renode <1.17.1> --renode-transport inproc` |

Which transport and which Renode ran was checked, not assumed:

- **Gates.** `$S/gates/bin/run_gate.sh` writes each gate's `meta.txt`: the variables, the launcher and its resolved path, the `Renode.deps.json` key, the git HEAD, bb's hash and the load. It refuses to start while the measurement lock is held (`flock -n`, read in the script). A sampler (`bin/sampler.py`) records every Renode process's `/proc/<pid>/exe` and, for every bb process, its subcommand and whether it maps `librenode.so`. `meta.txt` summarises it. For example:
  - `f1-maketest-1170-oldgold`: 187 Renode processes, all the 1.17.0 binary; 188 bb processes, none mapping librenode.
  - `f2-maketest-1171`: 186 Renode processes, all 1.17.1; no bb mapped librenode.
  - `h3a-steps-inproc`, the in-process step loop: 38 Renode processes, all 1.17.1, every one from a Renode-only Python model test (15 in `adc-model`, 14 `nrf-power-model`, 6 `nrf-pwm-model`, 3 `nrf-saadc-model`; `steps/*.summary`). 130 bb processes mapped librenode: 129 classed as `bb run` by the sampler and 1 as `bb test`. `bb test` runs each case as a child `bb run` of its own executable (read: `cli/src/test_cmd.rs`, `run_test` and the case's arguments, which start with `run`). The sampler fixes a process's subcommand when it first sees the pid and keeps it while the executable path is unchanged (read: `bin/sampler.py:33-41`), so the one process classed as `bb test` was most likely a child sampled between fork and exec (inference).
  - Every targeted in-process gate (`h3b-*`): 0 Renode processes, and every sampled `bb run` mapped librenode except 2 of `make held-equiv`'s 126. Its 7 refused cases end before any engine starts (inference: the 2 are among them).
- **Timing.** The sampler (`$S/timing/bin/sampler.py`) logged 42 Renode processes in each of sessions A1, A2 and B and 30 in C, all the 1.17.1 binary, each the child of a bb that mapped no librenode. It logged as many in-process bb processes, each mapping the 1.17.1 `librenode.so` (`$S/timing/<session>/procs.txt`, counted with `awk`). Every in-process run's log has `started fresh in process through librenode (pid P, bb's own)`, and no TCP run's log has it (`analyse.py`).
- **The transport's own record.** An in-process run prints one stderr line at engine start: `U1: Renode transport inproc: librenode <path> in this process (the librenode trial; no External Control reconnect, no JIT startup profile, no pool lease)`. Its summary line reads `bb run: renode: started fresh in process through librenode (pid N, bb's own)`. A TCP run prints neither (`$S/gates/g5v2.log`). No `run.json` key records the transport (section 3.2, finding 7).
- **Not changed:** `spec/`, the locks, the `.repl` files, the plugin sources, every golden, every script, the site, `scripts/setup.sh`, `~/.local/bin/renode` and `~/.local/bin/bb`. `git diff --stat 092caf3 86210cd` names 10 files: the seven of section 2.3, the `Makefile` (the `inproc-test` target), and `engines/cpu-renode/Cargo.toml` with `Cargo.lock` (the `libloading` and `libc` dependencies).

### 2.3 The change in one table

| Part | What changed | On TCP and 1.17.0 |
|---|---|---|
| Selection (`cli/src/main.rs`) | `--renode-transport tcp\|inproc`, not in the usage; without the option, `BB_RENODE_TRANSPORT`, read with `var_os` on every `bb run`; the option overrides the variable. Only the CLI reads the variable | Default `tcp`. The variable is read on every run without the option, 1.17.0 included: a non-empty value other than `tcp` or `inproc` (non-UTF-8 included) fails the run; an empty value counts as unset (read: `parse_args_env`; unit test `renode_transport_option_and_variable`) |
| Prechecks | Refused: `--gdb` (so `--inspect`) at argument parsing; after the drive is selected and before the `--out` directory is made, a Renode older than 1.17.1 or of unknown version (by `Renode.deps.json`), no `librenode.so` in the install and a second runtime in the process; a relative `TMPDIR` only at the engine's start (`lib.rs`, `inproc_preconditions`), after `--out` exists. A pool in `BB_RENODE_POOL` is ignored with a note (read) | Not reached |
| Loading (`engines/cpu-renode/src/inproc.rs`, new) | `libloading` at run time: `libstdc++.so.6` with `RTLD_GLOBAL`, then `librenode.so` by absolute path; the DNNE failure callback; `try_preload_runtime`. No link-time dependency and no `build.rs` | A TCP run maps neither library (the samplers above) |
| The host thread T0 (`inproc.rs`) | One thread, `bb-renode-host`, 16 MiB stack, makes every librenode call that is not an answer to a Renode request raised on another thread: `renode_init`, the session's `include`, the endpoint's open, every client request (`RUN_FOR` included), close and quit | |
| The router (`inproc.rs`) | Routes at send time: an answer goes to the inbox of the open Renode request it answers; a client request goes to T0. Ids are kept by the transport (`0x8000 \| n` for Renode's requests). Two Renode requests open on two threads, or a request it cannot place, break the run ("Broken") instead of reordering it. Each callback's Rust work runs under `catch_unwind`; `on_request`'s null-context park, its argument copy and its park after a caught panic are outside it (read: `inproc.rs`, `on_request`) | |
| `protocol.rs` | `enum Stream { Tcp(TcpStream), Inproc(Wire) }` under `Client::send` and `recv`; `Client::inproc` sends its own `CHECK_VERSION`; no message limit in process | The `Tcp` arms are the former bodies (the code review read them line by line) |
| `lib.rs` | `RenodeConfig::transport` (every constructor sets `Tcp`); `Host::InProc`; no listener in process; the in-process plugin loader raises where the TCP one calls `Environment.Exit(3)`; no reconnect; a `Drop` arm that quits an idle Renode or leaves a busy one stopped with its workdir kept | The TCP loader text is unchanged (`git diff 092caf3 86210cd`: `plugin_loader_py`'s body untouched); a unit test pins the in-process text to the TCP text with exactly three edits |
| ngspice (`engines/analog-ngspice/src/lib.rs`) | `init_library()`, called before Renode starts in process | TCP never calls it, so its order is unchanged |
| Process-wide effects | The cwd is set to the workdir around `renode_init` and back, so after `renode_init` the session and the run execute with bb's working directory, where a TCP Renode runs with the Renode root's (`Monitor.SetBasePath`, read); bb passes Renode absolute paths only (`inproc.rs` docs); fd 1 goes into `renode.log` around `renode_init`; bb's SIGINT, SIGTERM, SIGHUP, SIGQUIT and SIGPIPE actions are saved before .NET loads and restored after `renode_init` and after the session; CoreCLR's fault handlers are checked after ngspice starts; `DOTNET_TieredPGO=0` is set in bb's environment | |
| Not in process | `--gdb` and `--inspect` (refused), a pool lease (ignored), the External Control reconnect (`BB_RENODE_EC_MESSAGES` ignored with a note), the JIT startup profile, the `ec_hook` test knob, a relative `TMPDIR` | |
| Tests | Router unit tests against a fake librenode (`inproc/tests.rs`, in `cargo test`); 17 engine tests in `tests/inproc.rs`, each a parent `#[ignore]` test that re-runs its `#[ignore]` `child_` test in a child process (34 test functions; `make inproc-test`, a new target in no tier); CLI parse tests | `make test` and its tiers unchanged |

Sizes at 86210cd (`wc -l`): `inproc.rs` 1 392 lines, `inproc/tests.rs` 539, `tests/inproc.rs` 1 120.

## 3. The design and its reviews

### 3.1 Design

From `$S/design/design.md` (68 486 bytes, 12 sections, 0-11; its Renode citations are to 1.17.1's sources under `$R/src`):

- **The cut is under `Client`'s framing,** at its private `send(id, payload)` and `recv()`. Every request, answer, hold and GPIO event then uses the same code on both transports. A librenode message is the envelope's payload alone, with no id and no size (read: `MessagePayload.cs:90-111`, `InProcessExternalControl.cs:23-26`), so the transport keeps the ids.
- **A host thread, T0, owns librenode.** Read: `renode_external_control_request` runs a request on the calling thread; `RUN_FOR` runs the master time source's loop on the calling thread; the loop's sync phase sends the hold to the handler on that thread. The held drive returns from `advance_to` while Renode is held inside an open `RUN_FOR`, so that `RUN_FOR` must stay open on a thread other than the engine's. T0 mirrors Renode's default-handler thread over TCP, which executes bb's requests and serves bb's nested requests inside a hold. `GPIOPort.SetInput` decides from exactly that (paused, or on the sync-phase thread) whether an input applies at once (read: `GPIOPort.cs:131-162`), so inputs apply at the same instants on both transports (inference beyond that function).
- **The ordering argument.** The engine is synchronous; every Renode request blocks its thread until bb answers (read, both transports); and the sync phase runs only after every slave has reported back (read: `TimeSourceBase.cs:366-378, 459`). So at most one Renode request is open across threads (inference from that code). The router checks it and breaks the run if it fails.
- **Deliberately wrong hold answers** (engine tests only): `InvalidCommand` and `Error` pass through to Renode, which releases the hold and logs the line `check_held_equiv.py` looks for; a wrong id or a second answer breaks the run in process, because ids do not exist there.
- **Loading at run time,** so that bb builds and runs where 1.17.1 is absent (CI) and a TCP run never maps librenode or CoreCLR. 1.17.0's `librenode.so` has no `renode_external_control_*` export (`nm -D`: 0), so 1.17.0 is refused.
- **No reconnect in process.** The reconnect exists for 1.17.0's per-message stack leak in the socket's receive thread, and the in-process endpoint has no socket. A reopened endpoint would also drop GPIO events from the hooks bound to the old one (read: `GPIOPort.cs:258-270`, `InProcessExternalControl.cs:59-77, 168-171`).
- **Memory:** `make dms-home-rss`'s budget counts bb alone, so it was expected to fail in process; the gate was not to be changed.

**What was rejected, and why:**

| Alternative | Why not |
|---|---|
| Call librenode from the engine thread | The held drive returns from `advance_to` with `RUN_FOR` open (design 1.3) |
| Link against librenode (`-lrenode`, an rpath, a `build.rs`) | bb must build and run without 1.17.1; a TCP run must not map .NET (design 2.2) |
| `version::resolve` for the version | It takes an unknown Renode as 1.17.0 with a warning; in process an unknown version must refuse (design 2.2) |
| Renode's `logFile` backend for `renode.log` | Its line has two spaces after the timestamp, which `check_held_equiv.py`'s `STAMP` does not strip (read: `FileBackend.cs:42` with `LogEntry.cs:77-79`, whose timestamp strings end in a space; `check_held_equiv.py:83`) |
| A native log handler replacing Renode's console backend | In the design; dropped after review finding 10: with fd 1 redirected only around `renode_init`, the kept console backend writes TCP's plain lines into `renode.log` |
| A reconnect by reopening the endpoint | It drops GPIO events (above) |
| A JIT startup profile in process | Gathering needs a graceful shutdown of a separate process; a key made for the apphost may not match the in-process host (inference) |
| One receiver shared by T0 and the handlers | Review finding 9: the frame's taker would depend on thread timing; replaced by routing at send time |
| A `run.json` key for the transport | Review finding 7: `bb test` hashes `run.json` into `test.json`, so every output would differ by transport |
| A fake that models Renode's chain lock (code review finding 3, its second option) | Read in 1.17.1's `InProcessExternalControl.SendRequest`: a hold nested in the client's `RUN_FOR` takes no `requestChainLock`, so the lock does not order a hold against an event |
| A spin-then-park channel | Deferred by the design (its section 11, item 1) to a separate change with its own A/B; not built |

**The design's smoke check** (`$S/design/smoke/`, `src/main.rs`, `RESULTS.txt`, `work/`; N = 1 per case, untimed, not under the lock). A small Rust program with the planned architecture (T0, frame channels, nested requests inside holds) ran the spike's blinky on 1.17.1 in `SynchronizedTimers`:
- every hold arrived on T0; the PA5 event at 50 ms arrived on another thread, after the 50 ms hold, in the cell where `run-for` gets it;
- `try_preload_runtime` returned 0 in 0.02-0.06 s and `renode_init` 0 in 1.06-1.35 s;
- the process's cwd moved to the Renode root during `renode_init`; one Renode `[INFO]` line reached stdout without a redirect, none with it;
- a process parked in a hold exited with status 130 on SIGINT and 143 on SIGTERM, 16-27 ms after the signal; `exit(7)` with T0 parked exited 7.

### 3.2 The design review

The review raised 15 findings. The severities below are the design review's own account, which is not kept under `$S`: `$S/implement/findings-decisions.md` records only finding 1's (major). The implement stage checked each finding against the code and the sources and rejected none (that file).

| # | Severity | Finding | What happened |
|---|---|---|---|
| 1 | major | The plugin loader's `bb_fail` calls `Environment.Exit(3)`, which in process ends bb itself, with no error and no outputs | Applied: the in-process loader raises a `BbFail` instead (unit test: no `Environment.Exit` in its text). Any other Renode exit or crash still ends bb's process (section 6) |
| 2 | major | `make held-equiv`'s first line runs CLI tests that look for `started fresh`, which the design's summary line dropped | Applied: the in-process summary keeps `started fresh`. Those 3 tests pass in process (`h3b-held-equiv/run.log`) |
| 3 | major | The planned stall check with a held chunk in flight would be refused at drive selection (`ngspice_stall.sh` runs at the defaults) | Accepted for the gates; that check was not run (section 7) |
| 4 | minor | `held-equiv-test`'s `spike-jit` fails in process by construction | Seen exactly: its only failure (section 4.3) |
| 5 | minor | `ec-long` exits at its reconnect check before its other checks | Its other checks were run by hand and pass (section 4.3) |
| 6 | minor | TCP adc runs reconnect once; registrations and the reconnect line differ | Gate 4 compares the summaries without them (section 4.5); the timing kept the reconnect in TCP's adc rows (section 5.1) |
| 7 | minor | A `run.json` key would make `test.json` differ | Applied: no key |
| 8 | minor | Refusals in engine start would leave `--out` with `deck.cir` | Applied in part: the Renode version, librenode's presence and a second runtime are refused before the directory is made (section 4.2), and `--gdb` at argument parsing; a relative `TMPDIR` is still refused only at engine start, after `--out` exists (read: `cli/src/main.rs`, `lib.rs` `inproc_preconditions`) |
| 9 | minor | A shared receiver makes the frame's taker thread-timing dependent | Applied: routing at send time, with unit tests |
| 10 | minor | The custom log handler is unnecessary once fd 1 is redirected around `renode_init` | Applied: console backend kept; Renode's `Console.Error` goes to bb's stderr in process |
| 11 | minor | TCP plays back a JIT startup profile and in process does not, which may also touch simulation time | Not applied in the timing: the TCP side most likely played back its profile (inference, section 5.1) |
| 12 | minor | A start failure with T0 busy would delete files T0 still reads | Applied: the workdir is kept then |
| 13 | minor | Monitor captures its starting directory at construction | Applied: the cwd is the workdir during `renode_init`, as over TCP |
| 14 | minor | `make test` pre-warms a pool; `make dms-home`'s typ RSS check fails in process | Applied: in-process targets ran with `POOL=0`; the RSS failure is seen (section 4.3) |
| 15 | minor | FFI hazards: (a) a panic across `extern "C"`, (b) the context's lifetime, (c) T0's stack, (d) `renode_pid()` returning bb's pid, (e) tests under a pool | (a), (b), (c) and (e) applied; for (a), `on_request`'s argument copy and its park after a caught panic run outside `catch_unwind` (read). (d) partly: `renode_pid()` keeps its type and returns bb's own pid in process, documented as "never signal it" |

### 3.3 The implementation

- **Built as designed, with the review's changes** (section 2.3; `$S/implement/`).
- **Found by the tests, not in the review:** the design saved bb's signal actions after loading librenode. A probe showed that CoreCLR's runtime start (`try_preload_runtime`) already installs its own SIGINT, SIGQUIT and SIGTERM handlers, and that `renode_init` installs System.Native's for SIGINT and SIGQUIT. The actions are now saved at the top of T0, before anything of .NET loads (`findings-decisions.md`).
- **A start race fixed before the first commit:** T0 now marks itself serving before it reports the start result, so a failed session finds Renode idle and quits it (the implement stage's account).
- **Not built:** the `ToHost` monitor message, Renode's `logFile` backend and a custom log handler.

### 3.4 The code review

The code review read `git diff 092caf3 cdb950a` line by line against 1.17.1's sources and ran probes in `$S/review/`. It found the TCP path unchanged except that every `bb run` now reads `BB_RENODE_TRANSPORT`. Five findings, all applied in 4922c3d:

| # | Severity | Finding | Evidence | What happened |
|---|---|---|---|---|
| F1 | major | `renode_request` registered a Renode request as open, released the lock, then sent its frame. Another thread could report "two Renode requests at once" first | Run: `two_open_requests_on_two_threads_break` failed 7 of 400 runs (`$S/review/two_open.summary.txt`, `two_open.fail.*.log`). The other router tests passed 150 of 150 | The frame is sent under the lock. After the fix 0 of 400 and 0 of 150 (`$S/gates/fixes/loops.meta.txt`) |
| F2 | minor | `Host::abort` could mistake a host thread that was returning after a load failure for a busy one: the failure's reason was then overwritten and the workdir kept | Read only | `PHASE_DONE` counts as returning: join T0, remove the workdir |
| F3 | minor | The jitter test claimed more than it checks: the fake fixes the cross-thread order itself | Read | Renamed `routing_under_jitter`, with that said in its comment (the chain-lock option rejected, section 3.1) |
| F4 | minor | The drop test did not check that the hold stays open and unanswered after the drop | Read | Test-only accessors; the test now sees `OPEN-HOLD 0x8005 on T0 1243; 13 frames to the engine`, the same hold open 500 ms after the drop, and the process exits 0.038 s after the drop (`$S/gates/fixes/inproc-test/drop-nocapture.log`) |
| F5 | minor | A non-UTF-8 `BB_RENODE_TRANSPORT` was taken as unset | Read | Read with `var_os` and refused like any bad value |

The code review's probes (N = 1 each, untimed; `$S/review/*.meta.txt`; that directory also holds the design review's probes):
- In process and over TCP the spike held run maps the same `libcoreclr.so` and `libclrjit.so` of the 1.17.1 install. In process the host is `host/fxr/10.0.15/libhostfxr.so`, and librenode names `../../Renode.runtimeconfig.json`, the TCP child's runtime config (`maps_probe.meta.txt`, `probe-*.maps`). The design review had found the in-process runtime's globalization invariant, as the child's config sets it (`$S/review/icu/`).
- With an empty `BB_CACHE_DIR`, feedback in process compiled the plugin assembly itself and gave TCP's outputs (`coldcachefb.meta.txt`).

## 4. Gates

### 4.1 How they ran

- **One at a time, N = 1, not under the lock,** most through `$S/gates/bin/run_gate.sh`, each into its own directory with `meta.txt`, `run.log` and `procs.txt` (section 2.2). `$S/gates/gate-index.txt` lists most of them. Its `f1-maketest-1170-oldgold` line has no rc or wall, and it has no line for `f1b-e1-okcold`, `f1c-inproc-refused-1170`, `f2-maketest-1171` or `final-inproc-test`, nor for the runs logged in `g5.log`, `g5v2.log` and `g5sig.log`, or for `g6.log`'s memory runs (`g6-memory/`); its two `make dms-home-rss` runs have lines (`g6-dms-home-rss-{inproc,tcp}`). The walls and results of f1, f2, f1b and f1c are in their `meta.txt` (f1b's in each subdirectory) and in `final12.log`, those of `final-inproc-test` in its `meta.txt`, which, like `fixes/inproc-test/meta.txt`, records no bb hash and has no `procs.txt` beside it. Gates never ran while a timing session held the lock: the last gate, `make inproc-test` at 86210cd, ended at 14:25:03 UTC (`final-inproc-test/meta.txt`, in epoch seconds), and the first timing session started at 14:45:44.
- **Two heads.** The gates ran first at 4922c3d (`g5.log` and the directories `g1*` to `g4*`), then again at 86210cd after the fix of section 4.4 (the directories `f*` and `h*`, and `g5v2.log`, `g5sig.log` and `g6.log` with `g6-*`; each log's first line and `gate-index.txt` give the head). This section quotes 86210cd and names 4922c3d where it differs.
- **In process, `make test`'s steps ran as a loop** (`bin/steps_body.sh`): every `TEST_STEPS` step but `cargo-test`, each through `scripts/step_time.sh`, carrying on after a failure, with `POOL=0`. `cargo-test` is left out of the in-process loop. The engine's own tests build `RenodeConfig` with `Transport::Tcp`, but the CLI's integration tests that spawn `bb run` (`cli/tests/jit_profile.rs`, `orphans.rs`, `pool.rs` and `renode_drive.rs`, among others) inherit the environment, and none removes `BB_RENODE_TRANSPORT` (read), so with it set they would run in process. Only `renode_drive.rs`'s three ignored tests ran in process, as the first line of `make held-equiv` (section 4.3); `jit_profile.rs` and `orphans.rs` assume a JIT profile and a Renode child and were not run in process. `cargo-test` ran over TCP in the TCP gates.
- **These times are not measurements.** Several gates ran at a 1-minute load of 4-10.6 left by the gate before (`meta.txt`, `gate-index.txt`).

### 4.2 Controls: 1.17.0, and 1.17.1 over TCP

| Run | Head | Result | Wall | Load before | Raw (`$S/gates/`) |
|---|---|---|---|---|---|
| `make test`, 1.17.0, 24e59b3's 31 goldens | 4922c3d | 37 of 37 | 650.6 s | 0.03 | `g1r-maketest-1170-oldgold/` |
| the same | 86210cd | 37 of 37 | 666.2 s | 0.88 | `f1-maketest-1170-oldgold/` |
| `make test`, 1.17.0, HEAD's goldens | 4922c3d | 18 steps pass, then `dms-vsense-test` fails on its goldens only | 438.2 s | 0.70 | `g1a-maketest-1170/` |
| `make test`, 1.17.1 over TCP, first try | 4922c3d | `cargo-test` fails: `console.rs:151` | 100.2 s | 0.41 | `g2-maketest-1171-try1/` |
| `make test`, 1.17.1 over TCP | 4922c3d | 37 of 37 | 619.7 s | 0.44 | `g2-maketest-1171/` |
| the same | 86210cd | 37 of 37 | 705.6 s | 1.96 | `f2-maketest-1171/` |

- **The 1.17.0 goldens.** The branch carries the 1.17.1 goldens of 3afeca8. For the 1.17.0 control, the 31 files that 3afeca8 changed were checked out from 24e59b3 into the worktree for the run, then restored (`bin/g1r.sh`, `bin/final12.sh`; "31 changed paths" during the run, 0 after). The 1.17.1 trial's control instead ran at 24e59b3 itself, checked out detached (its section 4.2), and the design had planned a `git archive` tree. With HEAD's goldens, `dms-vsense-test` fails exactly on the hashes of s50, s50-none, c5 and c5-none, its assertions as expected (`g1a-maketest-1170/run.log:1675-1682`). The 1.17.1 trial had inferred that `make test` at 3afeca8 fails on 1.17.0 without running it (its section 2.3).
- **Against the 1.17.1 trial's bb on 1.17.0.** E1 ok-cold, 120 ms, at the defaults and at `--max-quantum 10us` (held under `auto`): `deck.cir`, `events.jsonl`, `nets.csv`, `nets.vcd` and `run.json` byte-identical between this bb and the 1.17.1 trial's (`diff -r`; `g1b-e1-okcold/`, `f1b-e1-okcold/`). At 4922c3d both held runs printed the same summary: 12 000 holds, 12 chunks, 1 registration, 0 reconnects (`$S/gates/g1r.log`).
- **The implement stage's 1.17.0 check.** The spike at its defaults with the new bb over TCP gives 24e59b3's 1.17.0 `outputs.sha256` for all three files (`$S/implement/c0-sanity/`).
- **An in-process request on 1.17.0,** by the variable and by the option: exit 1 in 0.0 s, no `--out` directory, no Renode process, librenode not mapped (`g1c-inproc-refused-1170/{env,opt}/`, `f1c-inproc-refused-1170/`). The message: `U10: the in-process Renode transport needs Renode 1.17.1 or later (its librenode exports renode_external_control_*); /root/.local/bin/renode is 1.17.0 (bb run --renode-transport tcp)`.
- **Not run:** the design's byte comparison of this bb against the 1.17.1 trial's bb on 1.17.1 over TCP (its C1.2). On 1.17.1 over TCP the new bb is checked by `make test`'s goldens and by `make held-equiv` over TCP (section 4.5).

### 4.3 In process, per gate (1.17.1)

**`make inproc-test`** at 86210cd: 17 tests, each with its child process, 34 of 34 pass in 83.4 s (`$S/gates/final-inproc-test/`). What they show:
- `refuses_1170`, `refuses_missing_lib`: refused before anything is loaded (neither librenode nor CoreCLR mapped) or written (no workdir).
- `spike_run_for_equals_tcp`, `spike_held_k1000_equals_tcp`, `spike_held_k1_equals_tcp`, `exti_inputs_held_equals_tcp` (sub-cell inputs at chunk and cell boundaries, a cross-check every cell), `nrf_ppi_held_equals_tcp` (a PPI task; meant to exercise GPIO events sent nested in requests, which the test does not trace): the whole event stream, grant records included, equal to the TCP run's. In process the held runs have one registration and no reconnect.
- `ec_messages_ignored`: over 100 ms (10 000 cells) the test requires at least 4 TCP reconnects and none in process, and equal streams (read: `tests/inproc.rs:784-786`; the implement stage's account gives 5 TCP reconnects, a figure its run log does not print).
- `second_engine_refused`, `clean_exit` (no workdir and no `/tmp/renode-<pid>` left), `drop_with_chunk_in_flight` (section 3.4, F4).
- `bad_answer_invalid_command`, `bad_answer_error`: Renode releases the hold and logs the line `check_held_equiv.py` plants. `bad_answer_wrong_id`, `bad_answer_twice`: the transport breaks the run.
- `process_effects`: the cwd and bb's five signal actions unchanged after the start, CoreCLR's fault handlers intact, nothing listening, no Renode line on stdout, and `renode.log`'s warning set equal to the TCP run's.
- `session_failure_names_its_cause` (86210cd).

Earlier runs: 32 of 32 in 84.1 s with the code review's fixes, before they were committed as 4922c3d (`$S/gates/fixes/inproc-test/meta.txt`), and 84.8 s and 87.5 s in the implement stage (`$S/implement/inproc-test2/meta.txt`, `inproc-test3/meta.txt`).

**`make test`'s steps in process** (`h3a-steps-inproc/`, 86210cd, 485.8 s, load 0.80 before; at 4922c3d `g3a-steps-inproc/`, 450.1 s, the same outcome):

| Steps | Result |
|---|---|
| 33 steps: `measure-lock-test` to `docs-sync` but the three below | pass |
| `ec-reconnect` | **fail**, only its reconnect checks: all six legs (adc and feedback held at K = 1000 and K = 100, adc and feedback `run-for`) equal their goldens in every line, and their log checks and the checks' negative controls pass; each leg then fails "no External Control reconnect" (`run.log`, the step's block) |
| `held-equiv-test` | **fail**, only `spike-jit`: `renode-jit holds [], expected exactly one JIT startup profile`; 25 other cases pass, 13 held runs of 26 |
| `gdb-test` | **fail**: every check that runs `--gdb` fails on the refusal; the check of a run without `--gdb` passes |

**Targeted gates in process** (86210cd; 4922c3d's results are the same; walls of both in `gate-index.txt`):

| Gate | Result | Wall | Load before | Notes (`$S/gates/h3b-<gate>/run.log`) |
|---|---|---|---|---|
| `make partition` | PASS | 8.6 s | 4.91 | |
| `make feedback-open` | PASS | 12.9 s | 5.36 | |
| `make lookahead-inert` | PASS | 12.0 s | 5.73 | 50 000 / 50 000 / 117 grants (plugin never, off, on) |
| `make lookahead-equiv` | PASS | 51.0 s | 5.32 | |
| `make adc-equiv` | PASS | 20.7 s | 5.38 | |
| `make dms-rail` | PASS | 101.1 s | 4.03 | 10-run determinism; the `PIN_CNF` audit's negative controls |
| `make dms-vsense` | PASS | 481.4 s | 7.18 | |
| `make dms-home` | FAIL: only `typ: bb's peak RSS 507740 kB > 403627 kB` | 133.1 s | 4.99 | every other check passes: H0-H5 on typ, worst, park and step; each reference equal to its golden; typ 433 grants against 270 000 one-cell; 7.2x less simulation than the reference beside the gate's jobs (13.58 s against 97.72 s; at 4922c3d 10.62 s against 79.43 s, 7.5x); the three negative controls fail exactly their checks; 10-run determinism |
| `make held-equiv` | FAIL: only `e3-step-ec: no External Control reconnect` | 482.8 s | 7.55 | 120 of 121; 76 held runs; the CLI drive tests 3 of 3 |
| `make ec-long` | FAIL: only `the reference never reconnected` | 57.9 s | 8.40 | by hand (`h3b-ec-long/byhand.txt`): `check_adc.py` passes on the reference and on the lookahead run, and `nets.csv`, `nets.vcd` and the non-grant records are identical. The reference ran 150 000 held cells on one endpoint: 1 registration, 0 reconnects |
| `make inspect-api` | FAIL: P0, P1 | 5.0 s | 4.29 | `--gdb is not supported with --renode-transport inproc` |

### 4.4 Every failure, its root cause and class

| Failure | Where | Root cause | Class |
|---|---|---|---|
| `two_open_requests_on_two_threads_break`, 7 of 400 runs | the router's unit tests (in `cargo-test`, on every transport and version) | Code review F1 (section 3.4): the frame was sent after the lock was released | Transport bug in an error path; fixed in 4922c3d; 0 of 400 after |
| `Host::abort` after a load failure | read only | Code review F2 | Transport bug in an error path; fixed in 4922c3d; not run |
| An image Renode cannot load: in process the error read `the session failed (status 1): ` and nothing more | `$S/gates/g5.log:34` (4922c3d) | Read in 1.17.1's source: `Monitor.TryExecuteScript` parses an included script's lines with no writer, so they go to the monitor's default interaction, which librenode leaves on a shell over a `DummyIOSource` (`CommandLineInterface.PrepareShell`); `renode_exec_command_ex` captures only the include's own writer | Transport bug: the error text only. Fixed in 86210cd: `monitor.Interaction` points at a `CommandInteractionEater` during the include; the text goes to `renode.log` and into the error. At 86210cd the error names `Could not load ELF` (`g5v2.log`) |
| bb's signal actions saved too late | the implement stage's probe | CoreCLR installs SIGINT, SIGQUIT and SIGTERM handlers in `try_preload_runtime` | Design error; fixed before the first commit (section 3.3) |
| A start race | the implement stage's account (no raw file keeps it) | T0 reported the start result before it marked itself serving, so a session failing just after the start could find Renode not yet idle | Transport bug; fixed before the first commit: T0 marks itself serving first, so a failed session finds Renode idle and quits it (section 3.3) |
| `ec-reconnect` (6 legs), `ec-long`'s reconnect check, `held-equiv`'s `e3-step-ec` | section 4.3 | No External Control reconnect in process (section 3.1) | By design |
| `held-equiv-test`'s `spike-jit` | section 4.3 | No JIT startup profile in process | By design |
| `gdb-test`, `inspect-api` P0 and P1 | section 4.3 | `--gdb` refused in process | By design |
| `make dms-home`'s typ RSS check | section 4.3 | The budget counts bb's own VmHWM, which now holds Renode (section 4.7) | The gate assumes TCP |
| `make dms-home-rss`'s hash check | `g6-dms-home-rss-{inproc,tcp}/run.log` | `scripts/dms_home.sh:467` runs typ at bb's defaults and then `hashes … typ all`, which compares the whole `events.jsonl` with the one-cell golden; grant records differ by design (read) | Pre-existing; fails over TCP too at this head; not fixed |
| `console.rs:151` `batches_errors_clear_and_log` | `g2-maketest-1171-try1/run.log:401-420` | The 1.17.1 trial's section 4.4: Renode logs asynchronously, so `Clear`'s line can come after the console's sync line | Pre-existing test race; not fixed |
| `dms-vsense-test` on 1.17.0 at HEAD's goldens | `g1a-maketest-1170/` | 3afeca8 regenerated 31 goldens on 1.17.1 | Pre-existing on the branch; the control ran with 24e59b3's goldens |
| TCP: an image Renode cannot load fails only after 120.08 s | `g5v2-failure-paths/A3-notelf-tcp.log` | bb reports `Renode (pid 24588) did not connect to 127.0.0.1:37637 in time`. That Renode's session fails before its `CreateExternalControlClient` line, so bb waits out its startup timeout, is inference | TCP behaviour from before this trial (the transport's TCP path is unchanged, section 3.4); not fixed |
| `scripts/perf_ab.sh` exits 1 with no message on a run without a non-grant record | the timing stage's account of its first smoke runs; no raw file keeps the failing runs (the kept smoke runs, with the lengthened rows of `bin/rows-test.txt`, all passed) | Line 62, `grep -v '"type":"grant"'`, exits 1 under `set -euo pipefail` (line 29) when nothing is left (read) | Pre-existing; not fixed; the smoke rows were lengthened |

No failure in process is attributed to a difference of results between the transports.

### 4.5 Equivalence across transports

**`make held-equiv`'s set, on 1.17.1, run once in process (`h3b-held-equiv`) and once over TCP (`h4-held-equiv-tcp`, PASS, 563.4 s), both with this bb and `POOL=0`.** `bin/cmp_transports.py` compares each case's directories: `nets.csv`, `nets.vcd` and the whole `events.jsonl`, and `run.json` and `deck.cir` where present, byte for byte, and the exit status (`$S/gates/h4-cmp.txt`):
- 121 of 121 cases the same: 76 held, 21 `auto`, 17 `run-for`, 7 refusals (no `--out` on either side, the same exit status);
- 462 files compared, 0 different. They cover the spike, feedback, feedback-open, the polling firmware, adc (with `--verify every`), adc-open, adc-kicad, nrf-feedback, nrf-saadc, nrf-pwm, device-smoke, multi-producer, the bench cases, E1, E1 on the system, E2, E3 (with the project cases), W1, W2 with its brown-out, pi-glue, pi-idd, K = 1 and K = 10 000, and 10-run determinism of feedback, E1 ok-cold and E3 step;
- at 4922c3d the same: 121 of 121 (`g4-cmp.txt`).

**The held summaries** (stderr; `bin/cmp_summaries.py`, `h4-summaries.txt`): 101 identical; 20 differ only in the connection: 18 held runs in `registrations` and `reconnects`, and 2 `run-for` runs (`adc-runfor`, `pi-idd-feedback-auto`), which print no held summary, in their reconnect line; 0 differ in mode, K, holds, chunks, stray or resets. In process every held run has `registrations=1 reconnects=0`. Over TCP the 20 reconnect every 100 000 messages (`e3-step-ec` every 2 000, `BB_RENODE_EC_MESSAGES=2000`), for example `e3-step-ec` 21 times, `e3-park` 10, `e3-typ` 8, `e2-rec` 7, `e2-sag` 5, adc 1, and the spike and feedback at K = 1 once each.

**`make ec-long`** (`h4-ec-long-tcp/`, TCP PASS, 95.2 s, its reference with 9 reconnects): the reference and the lookahead run equal across transports in `nets.csv`, `nets.vcd` and `events.jsonl` (`rerun.log`).

**Also equal across transports:**
- the timing sessions' 312 runs: within each of the 26 pairs, every run (warm-ups included) byte-identical to the pair's first counted TCP run in `nets.csv`, `nets.vcd`, the whole `events.jsonl` and the non-grant records, and for E1 in `run.json` and `deck.cir` (`$S/timing/analysis-all.txt`). These cover the seven one-cell rows held and on `run-for`, and five rows at bb's defaults (section 5);
- the failure-path runs of section 4.6 and the memory runs of section 4.7 (`--out identical across transports`);
- the implement stage's smoke: spike, feedback and E1 ok-cold at the defaults and one-cell held, the whole `--out` directory each, and the same held summary (`$S/implement/smoke/smoke.log`);
- `make inproc-test`'s event streams (section 4.3).

**Not compared:** the design's `bb test examples/dial-me-spinner/tests/e1.toml` row (`test.json` on both transports), and the rows of its matrix at bb's defaults that neither `make held-equiv` nor the timing holds (for example nrf-saadc and nrf-pwm at the defaults). In process those runs pass their steps' checks and goldens (section 4.3).

### 4.6 Failure paths

From `$S/gates/g5v2.log` and `g5sig.log` (86210cd; `g5.log` at 4922c3d), Renode 1.17.1:

| Case | TCP | In process |
|---|---|---|
| The firmware jumps to 0x30000000 mid-run, held one-cell and at the defaults (`fw/abort.elf`) | exit 0 | exit 0; `--out` identical |
| An nRF52840 image on the STM32 (`fw/wrongplat.elf`) | exit 0 | exit 0; `--out` identical |
| An image Renode cannot load (`fw/notelf.elf`) | exit 1 after 120.08 s | exit 1 after 1.94 s, `Could not load ELF` in the error |
| `--gdb` | | refused, exit 1 in 0.05 s, no `--out` |
| `--renode-transport socket` | | refused, exit 1 |
| `BB_RENODE_EC_MESSAGES` set | | exit 0, with `no External Control reconnect; BB_RENODE_EC_MESSAGES ignored` |
| A pool in `BB_RENODE_POOL` (`bb pool run --slots 1`) | | exit 0, with the note; `bb pool: 0 leases` |

**Signals,** bb in its own process group, the spike one-cell held for 3 s (300 000 cells), the signal sent about 5 s into the run (`g5sig.log`; exit status as Python reports it, a negative number for a death by that signal):

| Signal | TCP | In process |
|---|---|---|
| SIGINT to the group, mid-run | died by SIGINT, 0.001 s after it | died by SIGINT, 0.049 s after it |
| SIGINT to bb alone, mid-run | died by SIGINT, 0.001 s | died by SIGINT, 0.027 s |
| SIGTERM to bb, mid-run | died by SIGTERM, 0.001 s | died by SIGTERM, 0.043 s |
| SIGINT to the group 0.034 s into the start, while .NET's handlers are installed (SigCgt had signals 2, 3 and 15) | | died by SIGINT, 0.001 s |

- **Signal masks** (`/proc/<pid>/status`). After the start, bb's caught signals are 7, 11 and 33 over TCP, and 4, 5, 6, 7, 8, 11, 18, 33 and 34 in process. SIGINT (2), SIGQUIT (3) and SIGTERM (15) are no longer caught: they have bb's actions back, the default. The other handlers of CoreCLR and System.Native stay (`g5sig.log`; the D runs of `g5v2.log` show the sequence: signals 2, 3 and 15 caught at 0.05 s and 0.76 s into the start, not at 1.07 s).
- **Over TCP the Renode child** was a zombie 1 s after bb's death in each signal case (AGENTS.md, "No orphans": every Renode is killed on the death of the thread that spawned it).
- **Temporary directories.** On a death by signal mid-run both transports leave `/tmp/bb-renode-<pid>-0` and `/tmp/renode-<pid>` (the six mid-run cases); the in-process SIGINT during the start left only `/tmp/bb-renode-<pid>-0` (`g5sig.log`, `temp_dirs_left`). After a clean run, in process left none, and TCP left Renode's own `/tmp/renode-<renode pid>` each time (`g5v2.log`, "leftover temp dirs").
- **The first signal attempt was void** (`g5v2.log`, part B): a background job of a non-interactive shell ignores SIGINT, so bb finished normally on both transports, and the in-process restore kept the inherited `SIG_IGN`.
- **Working directory** (`/proc/<pid>/cwd`, sampled): in process the cwd was seen at the workdir and at the Renode root during the start, then back at the invocation directory (`g5.log:106`; at 86210cd only the workdir was caught, `g5v2.log`). A relative `--out` landed in the invocation directory on both transports, with identical contents, and nothing landed in the Renode root.
- **Teardown,** from the end of bb's own summary to the process's exit: 0.04-0.05 s over TCP, 0.07-0.10 s in process (`g5.log`, `g5v2.log`, part D).
- **Not run:** an error with a held chunk in flight in a real `bb run` (review finding 3), the in-process plugin loader's failure path, a managed fault inside Renode during a run, and `SynchronizedIO` in process. A held chunk in flight is covered only by `drop_with_chunk_in_flight` (section 3.4).

### 4.7 Memory

From `$S/gates/g6.log` (86210cd, 1.17.1). bb's peak RSS is its own `bb run: peak RSS` line (`VmHWM`), on both sides. The TCP Renode child's `VmHWM` was sampled every 0.05 s, so it is a lower bound. The TCP total is bb's line plus that sample. (`g6.log`'s own totals add the sampled bb `VmHWM` instead: 531 956, 434 984 and 459 148 kB, from 30 224, 22 572 and 24 964 kB.)

| Run | TCP bb | TCP Renode | TCP total | In process (bb) |
|---|---|---|---|---|
| E3 typ at the defaults | 29 972 kB | 501 732 kB | 531 704 kB | 500 504 kB |
| E1 ok-cold at the defaults | 22 636 kB | 412 412 kB | 435 048 kB | 407 348 kB |
| E1 ok-cold held | 24 576 kB | 434 184 kB | 458 760 kB | 455 144 kB |

- **`make dms-home-rss`** (budget 403 627 kB, bb's own VmHWM): in process typ 513 916 kB, FAIL; over TCP bb 30 500 kB, PASS. Both then fail the pre-existing hash check of section 4.4 (`g6-dms-home-rss-{inproc,tcp}/run.log`).
- **Inside `make dms-home` in process:** typ 463 736 kB at 4922c3d and 507 740 kB at 86210cd (`g3b-dms-home`, `h3b-dms-home`).
- The timing sessions' figures are in section 5.6.

## 5. Cost

### 5.1 Method

- **Lock and protocol.** Four sessions ran under `scripts/measure_lock.sh` through `$S/timing/bin/session.sh`, in the 1.17.1 trial's order: A1, B, C, A2, each under its own lock owner (`librenode-timing-<session>-tcp-vs-inproc`). Each pair is `scripts/perf_ab.sh` with `PERF_AB_WARMUP=1` and `PERF_AB_ORDER=alternate`, N = 5 per side per session, after one uncounted warm-up per side.
- **The sides.** A is TCP (`--renode-transport tcp`), B is in process (`--renode-transport inproc`). Both have `--renode-pool off --renode /root/.local/opt/renode-1.17.1/renode`; nothing else differs. `session.sh` unsets `BB_RENODE_POOL`, `BB_RENODE`, `RENODE`, `BB_RENODE_TRANSPORT`, `BB_RENODE_EC_MESSAGES`, `BB_RENODE_HELD_CHUNK`, `BB_RENODE_EMULATION_MODE`, `BB_CACHE_DIR`, `BB_RENODE_JIT_PROFILE`, `BB_RENODE_STOCK_RUNTIME` and `BB_RENODE_IO_TIMEOUT` (read in the script).
- **Rows** (`bin/rows.txt`): the Makefile's `HELD_ROW_*` one-cell rows (spike, feedback, nrf-feedback, adc, E1 ok-cold, E3 step and the polling firmware) and E3 typ (`DMS_HOME_TYP_ARGS`), checked string-equal to the Makefile's expansions by the timing stage. Sessions A1 and A2 add `--renode-drive held` to each one-cell row, B adds `--renode-drive run-for`, and C runs bb's defaults on spike, feedback, adc, E1 ok-cold and E3 typ.
- **The JIT startup profile.** With `BB_RENODE_JIT_PROFILE` unset, every fresh TCP Renode plays back a cached profile or gathers one (read: `JitProfile::for_run`, `lib.rs:1902-1929`). No file under `~/.cache/bb` changed in any session, so no TCP run gathered (inference: each played back a profile). In process there is none. Review finding 11's correction (the profile off on both sides, or a control pair) was not applied, and the design's session TD (startup with the profile off; adc with `BB_RENODE_EC_MESSAGES=0`) was not run.
- **adc's reconnect.** TCP's one-cell adc runs reconnect once each, in A and in B (`registrations=2 … reconnects=1` in the held summaries; `reconnects_A/B [1]/[0]`, `tables.tsv`). In process none does. adc's held and `run-for` rows therefore include one TCP reconnect each. At bb's defaults no run reconnected.
- **Conditions.** Before each of the 26 pairs and once at each session's end, `session.sh` checked that no other Renode, `bb run`, cargo, make or dotnet process ran: 30 `idle check` lines, none waiting (`<session>/session.log`). No file under `~/.cache/bb` changed in any session (`cache-before.txt` equals `cache-after.txt`). bb's sha256 was `5de5010e…` before and after each session; the git HEAD was 86210cd with 0 changed paths (`<session>/meta.txt`).
- **Analysis.** `bin/analyse.py` writes `analysis-all.txt` and `analysis-all.json`, and `bin/tables.py` writes `tables.tsv`. µs per cell = median simulation time / (t_end / 10 µs). A difference counts as resolved when every paired round agrees: 10 of 10 (A1 and A2 pooled) or 5 of 5 (B, C). This is stricter than the 1.17.1 trial's 9 of 10. Cross-pair figures below that the stage's tables do not give were recomputed by `$S/report/bin/recompute.py` from `analysis-all.json`, into `$S/report/recompute.txt`.

| Session | Lock owner | UTC | Wall | 1-minute load before counted runs |
|---|---|---|---|---|
| A1 | `librenode-timing-A1-tcp-vs-inproc` | 14:45:44-15:05:21 | 1 176.7 s | 0.48-1.80 |
| B | `librenode-timing-B-tcp-vs-inproc` | 15:06:21-15:44:05 | 2 263.7 s | 0.63-1.67 |
| C | `librenode-timing-C-tcp-vs-inproc` | 15:45:05-15:49:34 | 269.2 s | 0.43-1.39 |
| A2 | `librenode-timing-A2-tcp-vs-inproc` | 15:50:34-16:08:53 | 1 099.4 s | 0.95-1.73 |

(`<session>/meta.txt`; loads from `recompute.txt`.) All four ended with exit 0, and every pair's `perf_ab.sh` printed PASS (`A1.out`, `B.out`, `C.out`, `A2.out`). Every pair's first counted TCP run equals its golden at HEAD, the 1.17.1 goldens of 3afeca8 (`analysis-all.txt`).

### 5.2 Held one-cell references

From `tables.tsv` and `analysis-all.txt`, "pooled A1 + A2"; N = 10 per side. "Paired" is in process / TCP per round, median [range]. "TCP / in process" is the ratio of the medians pooled over A1 and A2, two sessions whose levels differ; the last column gives each session's own ratio of medians.

| Row (cells) | TCP s (µs/cell) | In process s (µs/cell) | TCP / in process | Paired | In process faster | Saved µs/cell | TCP / in process, A1 / A2 |
|---|---|---|---|---|---|---|---|
| spike (50 000) | 7.29 (145.9) | 6.45 (128.9) | 1.13x | 0.802 [0.656-0.948] | 10/10 | 27.6 | 1.27x / 1.24x |
| feedback (50 000) | 7.62 (152.5) | 6.68 (133.5) | 1.14x | 0.839 [0.805-0.922] | 10/10 | 23.5 | 1.21x / 1.20x |
| nrf-feedback (50 000) | 8.37 (167.3) | 6.64 (132.8) | 1.26x | 0.787 [0.696-0.904] | 10/10 | 36.3 | 1.23x / 1.27x |
| adc (30 000), TCP 1 reconnect | 15.84 (527.8) | 10.30 (343.3) | 1.54x | 0.682 [0.545-0.696] | 10/10 | 173.5 | 1.45x / 1.49x |
| E1 ok-cold (12 000) | 7.23 (602.5) | 5.18 (431.3) | 1.40x | 0.743 [0.545-0.935] | 10/10 | 145.4 | 1.36x / 1.57x |
| E3 step (4 500) | 16.60 (3 690.0) | 13.84 (3 076.7) | 1.20x | 0.828 [0.741-0.907] | 10/10 | 597.8 | 1.23x / 1.33x |
| polling firmware (50 000) | 23.49 (469.9) | 19.66 (393.1) | 1.20x | 0.841 [0.747-0.932] | 10/10 | 73.6 | 1.20x / 1.17x |

- **All seven are resolved.** "Saved" is the paired median of (TCP − in process) / cells.
- **The sessions differ.** The TCP spike cell was 167.4 µs in A1 and 141.4 µs in A2; in process 131.8 and 114.4 µs (`tables.tsv`, "A1 alone", "A2 alone"). The 1.17.1 trial's TCP held spike cell was 145.6 µs (its section 5.2).
- **Which ratio.** Because the levels differ, the pooled ratio of medians falls outside both sessions' own ratios for the spike (1.13x against 1.27x and 1.24x), feedback (1.14x against 1.21x and 1.20x), adc (1.54x against 1.45x and 1.49x) and E3 step (1.20x against 1.23x and 1.33x), because the two sides' pooled medians can lie near different sessions' levels (the spike: TCP 145.9 µs, near A2's 141.4; in process 128.9 µs, near A1's 131.8). The paired medians do not mix levels within a round, so they are the headline: in process faster by 1.19x (feedback and the polling firmware, paired 0.839 and 0.841) to 1.47x (adc, paired 0.682). Per session, by ratios of medians, 1.20-1.45x (A1) and 1.17-1.57x (A2); by paired medians, 1.10-1.46x (A1) and 1.10-1.53x (A2) (`tables.tsv`, "A1 alone" and "A2 alone"). `$S/verify/numbers/recheck.py` recomputes every figure here from the `*.perf.log` files.
- **Every held run** has holds = cells, chunks = cells / 1 000 rounded up (5 for E3 step's 4 500 cells) and `stray=1`; in process `registrations=1 reconnects=0` everywhere, over TCP the same but adc's (`analysis-all.json`, `held`).
- **Total wall,** startup included: in process shorter in 68 of 70 rounds; paired medians 0.736 (adc) to 0.918 (feedback) (`recompute.txt`).

### 5.3 `run-for` one-cell references

From `tables.tsv` and `recompute.txt`, session B; N = 5 per side.

| Row | TCP s (µs/cell) | In process s (µs/cell) | TCP / in process | Paired | In process faster | Saved µs/cell |
|---|---|---|---|---|---|---|
| spike | 30.13 (602.6) | 21.39 (427.8) | 1.41x | 0.747 [0.628-0.836] | 5/5 | 141.2 |
| feedback | 29.12 (582.4) | 23.21 (464.2) | 1.25x | 0.798 [0.672-0.957] | 5/5 | 117.4 |
| nrf-feedback | 27.33 (546.6) | 23.04 (460.8) | 1.19x | 0.890 [0.646-1.020] | 4/5, not resolved | 56.8 |
| adc, TCP 1 reconnect | 27.65 (921.7) | 20.56 (685.3) | 1.34x | 0.727 [0.687-0.745] | 5/5 | 248.0 |
| E1 ok-cold | 14.10 (1 175.0) | 11.26 (938.3) | 1.25x | 0.824 [0.729-0.834] | 5/5 | 200.0 |
| E3 step | 19.96 (4 435.6) | 16.39 (3 642.2) | 1.22x | 0.840 [0.769-0.871] | 5/5 | 711.1 |
| polling firmware | 44.18 (883.6) | 35.40 (708.0) | 1.25x | 0.754 [0.717-0.842] | 5/5 | 206.0 |

- Total wall, startup included: in process shorter in 34 of 35 rounds (`recompute.txt`).
- For context only (another session and the old bb): the 1.17.1 trial's TCP `run-for` spike cell was 521.3 µs (its section 5.2).

### 5.4 bb's defaults

From `tables.tsv` and `recompute.txt`, session C; N = 5 per side; lookahead on, `run-for` under `auto`.

| Row (grants) | TCP sim s (µs/cell) | In process sim s (µs/cell) | In process / TCP | Paired | In process faster |
|---|---|---|---|---|---|
| spike (50) | 0.72 (14.4) | 0.75 (15.0) | 1.042 | 0.987 [0.931-1.188] | 3/5 |
| feedback (117) | 0.81 (16.2) | 0.94 (18.8) | 1.160 | 1.064 [0.918-1.337] | 2/5 |
| adc (1 209) | 1.88 (62.7) | 1.60 (53.3) | 0.851 | 0.851 [0.795-0.915] | **5/5, resolved** |
| E1 ok-cold (71) | 1.83 (152.5) | 2.03 (169.2) | 1.109 | 1.017 [0.957-1.272] | 1/5 |
| E3 typ (433; 270 000 cells) | 5.38 (19.9) | 5.38 (19.9) | 1.000 | 0.913 [0.777-1.070] | 3/5 |

- Only adc is resolved. These runs hold 0.6-6.8 s of simulation (the run lists in `analysis-all.txt`), where bb reports to 0.01 s.
- **Total wall,** startup included: in process shorter in 6 of 25 rounds; paired medians 1.010 (E3 typ) to 1.211 (feedback) (`recompute.txt`). Startup dominates these short runs (section 5.5).

### 5.5 Engine startup

`perf_ab.sh`'s startup column (`startup_s` of bb's summary), over every counted round of the four sessions (`recompute.txt`):
- **In process slower in 115 of 130 rounds;** paired in process / TCP 1.191 [0.763-1.822]; the median paired difference +0.40 s; medians 2.15 s over TCP and 2.51 s in process.
- **Per session,** in process slower in 33 of 35 rounds (A1), 27 of 35 (A2), 31 of 35 (B) and 24 of 25 (C).
- **What each side counts.** Over TCP: Renode's spawn, the connection and the session, most likely with the JIT profile's playback (inference, section 5.1). In process: .NET's load into bb, `renode_init` and the session, with no profile. That the missing profile causes the difference is inference; it was not isolated (section 5.1).
- **Not compared:** a pooled TCP start. A held run never leases, so a held reference starts Renode fresh on either transport (AGENTS.md). bb's defaults over TCP can lease, which the in-process transport cannot (inference that a leased start would then beat the in-process start).

### 5.6 CPU and memory in the timing runs

- **CPU** (user + sys of bb and its children; `tables.tsv`, `recompute.txt`):
  - held (A pooled): in process lower in 69 of 70 rounds; per-row paired medians 0.711 (adc) to 0.900 (feedback);
  - `run-for` (B): lower in 29 of 35 rounds; per-row paired medians 0.792 to 1.043 (nrf-feedback);
  - bb's defaults (C): lower in 19 of 25 rounds.
- **Peak RSS** (`tables.tsv`, `analysis-all.txt`). TCP: bb's own line plus the Renode child's last sampled `VmHWM` (every 0.1 s), a lower bound. In process: the larger of bb's line and the sampler's last read.
  - bb's own peak RSS over TCP: 17 144-44 196 kB per pair (medians); in process 395 592-631 968 kB (`recompute.txt`).
  - In process / TCP total: 0.855-1.082 per pair; in process lower in 22 of 26 pairs (`recompute.txt`). For example the held spike: 451 MiB in process against 519 MiB for bb and Renode over TCP (`tables.tsv` divides kB by 1 024; about 473 MB and 544 MB); E3 typ at the defaults: 503 932 kB against 513 924 kB (medians; in process 448 476-513 936 kB per run, `analysis-all.txt`).

### 5.7 Against the benchmark and the 1.17.1 trial (inference)

These compare across programs, sessions and builds, so every line here is inference.

- **The statistic.** bb's µs per cell is a run's simulation time over its cells, a mean per cell, then the median over runs (section 5.1). The measurement's section 6.3 gives two figures per mode: "Median", the median over runs of each run's median cell, and "Mean", the median over runs of each run's mean cell. The Mean column is the like-for-like one, and the figures below use it. (Its Median column, 8.4 and 85.1 µs held, 111.1 and 277.0 µs `runfor`, sits lower, because a few slow cells raise a run's mean above its median; the measurement's section 6.4 keeps "110 µs median and 184 µs mean" apart.) Both columns pool the measurement's two sessions, so a difference between its in-process and TCP figures is a difference of pooled figures, not a paired one.
- **The held cell.** The bare benchmark's held spike cell was 11.8 µs in process and 91.3 µs over TCP (means), a difference of 79.5 µs (the measurement's section 6.3). Inside bb the held spike cell saves 27.6 µs per cell (the paired median of section 5.2), about 35 % of that. So inside bb the in-process transport saves 79.5 − 27.6 = 51.9 µs per cell less than in the benchmark. (The difference of bb's pooled medians, 145.9 − 128.9 = 17.0 µs, mixes the two sessions' levels, section 5.2, and is not used.)
- **Where bb's own work goes.** bb's held cell is serialised: Renode runs the cell, the hold crosses the transport, bb does its boundary work and answers (read: `held_step`, `lib.rs`, the held drive). The benchmark's means subtracted from bb's figures, session by session (A1, A2), leave 167.4 − 91.3 = 76.1 and 141.4 − 91.3 = 50.1 µs of bb's own work per cell over TCP, and 131.8 − 11.8 = 120.0 and 114.4 − 11.8 = 102.6 µs in process: 43.9 and 52.5 µs more in process, in line with the 51.9 µs above.
- **A candidate cause** (read, not measured): bb hands each hold from T0 to the engine thread and routes the answer back, two channel handoffs per hold and two more per nested request (design section 11, item 1). The benchmark answers inside the callback, on the thread that raised it (read: `d95a00e:tools/research/librenode-bench/src/bin/inproc.rs:64-99`, on the public branch `research/librenode-bench`). No profile, `strace` or futex count was taken.
- **The emulation mode** does not explain it: the measurement's in-process held cells in `SynchronizedTimers` were 8.3, 12.4 and 14.9 µs, each run's median cell, against 8.4 µs by the same statistic in the default mode (three runs of that configuration, not under the lock; the measurement's section 4.5, which says their cost was not measured).
- **`run-for`.** The benchmark's in-process `RUN_FOR` + `GET_TIME` step was 186.0 µs against 464.9 µs over TCP (means), a difference of 278.9 µs (the measurement's section 6.3). bb's spike `run-for` cell saves 141.2 µs (section 5.3), about 51 % of that.
- **Held against `run-for`** within each transport: B's `run-for` medians (µs per cell) over A's held medians, pooled over A1 and A2 (`recompute.txt`) and for each session alone (B's figures over those of `tables.tsv`'s "A1 alone" and "A2 alone"). The pooled held medians carry the mix of A1's and A2's levels that section 5.2 sets aside, and every ratio here also spans two sessions:

| Row | TCP, pooled | TCP, A1 / A2 | In process, pooled | In process, A1 / A2 |
|---|---|---|---|---|
| spike | 4.13x | 3.60x / 4.26x | 3.32x | 3.25x / 3.74x |
| feedback | 3.82x | 3.43x / 4.02x | 3.48x | 3.29x / 3.84x |
| nrf-feedback | 3.27x | 3.03x / 3.40x | 3.47x | 3.14x / 3.65x |
| adc | 1.75x | 1.74x / 1.92x | 2.00x | 1.88x / 2.12x |
| E1 ok-cold | 1.95x | 1.86x / 1.97x | 2.18x | 2.02x / 2.47x |
| E3 step | 1.20x | 1.16x / 1.21x | 1.18x | 1.17x / 1.32x |
| polling firmware | 1.88x | 1.89x / 1.85x | 1.80x | 1.82x / 1.74x |

- **Why the saving per cell varies by row** (adc 173.5 µs, E1 145.4, E3 step 597.8, the polling firmware 73.6, the spike 27.6) was not established. adc's includes TCP's one reconnect per run, whose own cost was not isolated.

## 6. What an adoption would still need

These are facts from the runs and files above, not a decision.

- **Renode 1.17.1 itself.** In-process needs 1.17.1's librenode: 1.17.0's exports no `renode_external_control_*`. So the in-process transport needs everything that section 6 of [the 1.17.1 trial](renode-1.17.1-trial.md) lists for 1.17.1: the ADR AGENTS.md asks for a Renode upgrade, the pin (`platforms::RENODE_VERSION`, `scripts/setup.sh`, `~/.local/bin/renode`, 22 `bb.lock` files), the 31 changed golden directories, the reconnect's three private members, and the `SynchronizedTimers` dependency.
- **The spec.** This trial adds no `run.json` key. The 1.17.1 trial's `options.renode_emulation_mode` and the new meaning of `versions.renode` are still not in `spec/project.md`; `spec/` was not edited. The in-process transport shows only on stderr and in the summary line, so a `run.json` does not say which transport made it.
- **What the in-process transport cannot do here:**
  - `--gdb` and `--inspect`: refused by design. ADR-008 Amendment 8's shutdown order kills Renode before the proxy closes its stub connection, which cannot happen in process (read: the amendment, "Shutdown order"; `inproc.rs`, `GDB_REFUSAL`), and the stub would listen inside bb's process. Whether the proxy could work in process was not designed or tried.
  - The warm pool: every in-process run starts Renode afresh. Renode's External Control client library makes one in-process connection per program, because its disconnect ends Renode (read: 1.17.1's `tools/external_control_client/include/renode_api.h:158-159`; the measurement's section 6.1); that the runtime cannot be started a second time is the benchmark's finding (`d95a00e:tools/research/librenode-bench/README.md:47`). bb refuses a second runtime itself (`inproc.rs`, `RuntimeState`). A pooled TCP start was not compared.
  - The JIT startup profile: skipped. Engine startup was 0.40 s slower in process (section 5.5); whether the missing profile causes the difference was not isolated (session TD was not run).
  - The External Control reconnect: none in process.
- **Gates that assume TCP,** and fail in process for that reason alone: `ec-reconnect`, `ec-long`'s reconnect check, `held-equiv`'s `e3-step-ec`, `held-equiv-test`'s `spike-jit`, `gdb-test`, `inspect-api` (and so `inspect-test`), and the RSS budgets of `make dms-home` and `make dms-home-rss`. `make ec-exposure` and `make pool-equiv` test a listener and a pool that do not exist in process; neither was run in process.
- **Memory.** bb's VmHWM holds Renode in process: 448 476-513 936 kB across the in-process E3 typ runs whose peak RSS was recorded (the four gate runs of section 4.7, 463 736-513 916 kB, and session C's five counted runs, 448 476-513 936 kB, section 5.6), all over the 403 627 kB budget of ADR-015 G2, which counts bb alone.
- **Process-wide effects inside bb** (section 2.3): the cwd changes during `renode_init`, and after it the session and the run execute with bb's working directory, where a TCP Renode runs with the Renode root's (`Monitor.SetBasePath`, read; bb passes absolute paths only, `inproc.rs` docs; a relative path Renode resolved at run time would resolve differently by transport, inference, none seen); CoreCLR keeps its fault and runtime signal handlers in bb's process; `DOTNET_TieredPGO=0` is set in bb's environment; libstdc++ is loaded globally; ngspice is initialised before librenode (the measurement's section 6.5 also allows saving and restoring the signal actions around `ngSpice_Init`), since otherwise a managed fault aborted the process in the measurement's one probe run. Read in the sources and stated in `inproc.rs`'s docs, not triggered by a run here: any Renode crash or `Environment.Exit` now ends bb itself, with no bb error and no flushed outputs.
- **Logs.** In process Renode's `Console.Error` goes to bb's stderr, so `renode.log` checks cannot see it. Renode logs asynchronously; whether `quit` flushes the logger before bb copies `renode.log` was not resolved (the code review's account).
- **The ordering argument** rests on reading (`TimeSourceBase.cs`): at most one Renode request is open across threads. The router breaks a run that violates it rather than reorder it; no run has met a violation. Whether any run raised a GPIO event on T0 nested in a hold or in a bb request was not recorded: no run traced the thread that raised an event (the design's section 11, item 3, did not smoke-check nested events on T0 and left them to the nrf-feedback, `nrf_ppi` and brown-out gates, which do not trace the thread; the 1.17.1 trial's section 6 did not trace them either). That `nrf_ppi_held_equals_tcp`, nrf-feedback, the PPI and UARTE boards and W2's brown-out (on `run-for`) raise such events is inference; those runs are equal across transports.
- **The selection.** `BB_RENODE_TRANSPORT` is read on every `bb run` without `--renode-transport`, 1.17.0 over TCP included; a non-empty value other than `tcp` or `inproc` fails the run, and an empty value counts as unset. `--renode-transport` is hidden from the usage, so `make docs-sync` passes with the site unchanged, and neither the usage nor the site documents the option.
- **An ADR.** AGENTS.md asks for one for a Renode upgrade, and ADR-004 (startup, the pool) and ADR-015 D5 (Renode connects out, bb's listener checks the owner) describe the TCP path that this transport bypasses.
- **The handoff.** The in-process held spike cell inside bb keeps 27.6 µs (paired median) of the benchmark's 79.5 µs transport saving per cell (means), about 35 % (section 5.7, inference). A spin-then-park channel or answering in the callback were not tried.

## 7. Caveats and what was not run

- **Host.** It is not the baseline host, and its run-to-run spread is large: the TCP held spike cell moved 18 % between A1 and A2 (167.4 against 141.4 µs). Only differences on which every paired round agrees are called resolved.
- **The gates are N = 1,** and their times are not measurements (section 4.1).
- **The timing's TCP side most likely played back its JIT startup profile, and the in-process side had none** (section 5.1: no TCP run gathered one, and no run log records a playback; inference). The startup difference, and any effect of the profile on simulation time, are not separated from the transport's.
- **adc's held and `run-for` figures include one TCP reconnect per run** (section 5.1).
- **TCP Renode peak RSS is a lower bound** (sampled `VmHWM`).
- **Not run** (each planned in `$S/design/design.md` sections 8 and 9 unless noted):
  - the byte comparison against the 1.17.1 trial's bb on 1.17.1 over TCP (C1.2);
  - the TCP-against-inproc matrix of bb test's `test.json` and of some defaults rows (I2; section 4.5);
  - `make feedback-determinism`, `make spike-verify-every`, `make bench-gate`, `make assert-gate`, `make bb-test-gate` in process (I3);
  - an error with a held chunk in flight in a real `bb run` (I4.2, review finding 3); the signals were sent to the spike instead of E1 (I4.3);
  - timing session TD (startup without a JIT profile; adc without a TCP reconnect);
  - a pooled TCP comparison; `make pool-equiv`, `make ec-exposure`, `make gdb`, `make inspect-test`, `make stop-view-test` in process;
  - `SynchronizedIO` in process (`BB_RENODE_EMULATION_MODE=off`);
  - the in-process plugin loader's failure path; a managed fault inside Renode during a run;
  - `make cost-table` and `make held-perf` themselves;
  - anything needing `DMS_REPO` (`dms-crosscheck`, `dms-s1`, `pi-spike`, `dms-suite-check`, the `dms-e1-system` cross-check): there is no dial-me-spinner checkout on this host.
- **Departures from the design.** The 1.17.0 control's goldens were checked out into the worktree for the run and restored, not put into a `git archive` tree (section 4.2). The equality matrix was replaced by `make held-equiv`'s set on both transports and the timing pairs (section 4.5).
- **Small open facts:**
  - `g5v2.sh`'s last line counted 1 process matching Renode or bb (`pgrep -fc`); which one was not recorded. The timing stage, after it, found none left.
  - The session error text that bb prints in process carries `\r\n` line ends (2 lines with `\r` in `$S/gates/fix-session-text/notelf-inproc.log`); a TCP `renode.log` holds `\r` too (3 lines in `ok-tcp.logs/U1.renode.log`).
  - On a second hold answer the in-process failure is deterministic, but its message is one of two texts depending on how far Renode got (the implement stage's account).
  - `bb test --pool auto` and `bb pool run` start a pool that in-process runs never lease (`g5v2.log`, case C4, with `bb pool run`: 0 leases).
  - The source of the one `/tmp/renode-<pid>` left by a design smoke run is unknown; `Drop` removes it after `quit`.

## 8. Files

**Committed on `p2/librenode`** (pushed as `research/librenode-in-bb`): the five trial commits of section 2.1, this file, and one status line under item 12 of [unified-engine.md](unified-engine.md) section 8.

**Not committed.** Kept on the trial host only under `$S` = `/tmp/claude-0/s/915500767492/scratchpad/lrn`, a scratch directory that a reboot or a cleanup can clear:

- `design/`: `design.md` (section 3.1) and `smoke/` (`src/main.rs`, `RESULTS.txt`, `meta.txt`, `work/`).
- `review/`: the design review's probes (`icu/`, among them the console and globalization probes) and the code review's (`two_open.*`, the F1 race; `unit_loop.meta.txt`; `maps_probe.*` and `probe-*`; `coldcache*`; `smoke2/`).
- `implement/`: the build, fmt, clippy, docs-sync and unit-test logs; `findings-decisions.md`; `inproc-test*/`; `smoke/` (the six TCP-against-inproc cases), `smoke0/`; `refusals/`; `c0-sanity/`.
- `gates/`:
  - `bin/` (`run_gate.sh`, `sampler.py`, `summ.sh`, `tmake`, `steps_body.sh`, `cmp_transports.py`, `cmp_summaries.py`, `g1.sh`, `g1r.sh`, `g2.sh`, `g3a.sh`, `g3b.sh`, `g3b-all.sh`, `g4.sh`, `g5.sh`, `g5v2.sh`, `g5sig.py`, `g6.sh`, `memrun.py`, `rerun.sh`, `final12.sh`);
  - `gate-index.txt`; `fw/` (`abort.c`, `abort.elf`, `notelf.elf`, `wrongplat.elf`);
  - one directory per gate run, most with `meta.txt`, `run.log` and `procs.txt` (`g1b-e1-okcold` and `f1b-e1-okcold` per subdirectory; section 4.1 names the exceptions): `g1*`, `f1*` (1.17.0), `g2*`, `f2*` (1.17.1 over TCP), `g3*`, `h3*` (in process), `g4-*`, `h4-*` (TCP for the comparison), `g6-*`;
  - `g4-cmp.txt`, `h4-cmp.txt`, `g4-summaries.txt`, `h4-summaries.txt`, `rerun.log`;
  - `g5.log`, `g5v2.log`, `g5sig.log` with `g5-failure-paths/`, `g5v2-failure-paths/`; `g6.log` with `g6-memory/`;
  - `fixes/` (4922c3d: build, unit tests, the router loops, `inproc-test/`), `fix-session-text/` (86210cd), `final-inproc-test/`, `probe-*/`.
- `timing/`:
  - `A1/`, `A2/`, `B/`, `C/`: per row the runs, `*.perf.log`, `session.log`, `meta.txt`, `procs.txt`, the cache lists;
  - `A1.out`, `A2.out`, `B.out`, `C.out`, `driver.log`, `analysis-all.txt`, `analysis-all.json`, `tables.tsv`;
  - `bin/` (`session.sh`, `driver.sh`, `analyse.py`, `tables.py`, `sampler.py`, `rows.txt`, `rows-test.txt`);
  - `smoke-{A,B,C}/` with `smoke-{A,B,C}.out` and `smoketest/`, a script check only.
- `report/`: `bin/recompute.py` and `recompute.txt` (section 5), and the report stage's `make docs-sync` log.
- `verify/`: `numbers/recheck.py`, the verification's recomputation of section 5's figures, per session and pooled, from the `*.perf.log` files; `fix/`: the verification fixes' `make docs-sync` log; `fix2/`: this recheck's `make docs-sync` log, with the published 1.17.1 trial report and `unified-engine.md` as `git show a470e37:` printed them.

The measurement's raw data is under `$R` (the measurement's section 9) and the 1.17.1 trial's under `$T` (its section 8). This trial committed only on its branch. Outside the worktree it wrote only `$S`, its build and scratch directories (`~/.cache/bb-target-wt-librenode`, `~/.cache/bb-wt-librenode`) and bb's caches under `~/.cache/bb`. The Renode pin, `scripts/setup.sh`, `~/.local/bin/renode` and `~/.local/bin/bb` are unchanged.
