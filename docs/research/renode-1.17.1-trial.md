# Unified engine research, Phase D item 12: bb on Renode 1.17.1, a trial

This trial ran on 2026-12-20 in the worktree `~/src/bb-r1171t`, on the local branch `p2/r1171-trial`. The trial's design (section 3.1) keeps that branch out of main: its title says "never merged". On 2026-12-22 it was pushed, unchanged at abe9211, as [`research/renode-1.17.1-trial`](https://github.com/tyevco/breadboard.dev/tree/research/renode-1.17.1-trial), so its commits named in this report can be fetched: 39511ae (the patch), 24e59b3 (a test fix), 3afeca8 (the 1.17.1 goldens), 5251782 (the merge of the measurement report), and 984ebfd and 092caf3 (earlier versions of this report). 2293344 (an earlier form of 3afeca8) is on no branch and cannot be fetched. Section 2.3 describes the patch. Only e3d9d47, the trial's base, is on main. CI uses the pinned Renode 1.17.0, so its run of the pushed branch ([51159702457](https://github.com/tyevco/breadboard.dev/actions/runs/51159702457)) fails by design: seven of eight jobs pass, and `test` stops at `dms-vsense-test`, whose four 1.17.1 goldens do not match (the steps after it did not run).

The trial follows [the 1.17.1 measurement](renode-1.17.1.md) ("the measurement"), which found four causes of failure on Renode 1.17.1. This report refers to them by number (the measurement's section 1):

1. The reconnect: the private `RestartConnection` that bb calls by reflection is gone.
2. Deferred GPIO events: 1.17.1 sends a pin change at the next synced state, not from the pin hook.
3. The boot WFE: 1.17.1 fixes the NVIC's SEVONPEND handling, so a WFE that slept on 1.17.0 during the Zephyr boot now falls through. This shifts the boot and changes results.
4. The server-mode listener: 1.17.1 keeps its listening socket open after `Accept`.

The trial asks three things. With bb's reconnect replaced and Renode's `SynchronizedTimers` emulation mode set, do bb's held drive and gates work on 1.17.1? What differs from 1.17.0, and why? What does a cell cost? Renode stays pinned at 1.17.0 (section 2.2). The report measures and makes no decisions.

Every number comes from a raw file named beside it, or from the command given. `$T` stands for the trial's directory `/tmp/claude-0/s/915500767492/scratchpad/r1171t` and `$R` for the measurement's, `/tmp/claude-0/s/915500767492/scratchpad/r1171`. Both are scratch directories on the trial host. Readers of this report cannot see them: nothing under them is committed or published, and a reboot or a cleanup can clear them (section 8). "Read" marks a fact taken from source; "inference" marks a conclusion that no run has tested.

The trial ran in stages: design (with a review), implement, gates, timing, report, and a verification with its fixes, then a recheck. A stage's "account" is the summary it returned at its end. The accounts and the design review's findings are not kept as files, so a claim credited to an account cannot be checked from `$T`. Each gate run has a directory under `$T/gates/` whose name holds the Renode version it ran (`1170`, `1171` or `both`). By prefix: s1 and s1r are the 1.17.0 controls, s2 is 1.17.0 with the `SynchronizedTimers` mode forced, s3 is 1.17.1 against the committed goldens, s4 is 1.17.1 with the 1.17.1 goldens, and s4n is the SEVONPEND control (section 8 lists them all). A "step loop" runs every `make test` step and carries on after a failure (section 4.1).

## 1. Summary

1. **bb runs on 1.17.1 with the patch.** On 1.17.1 the patch (commit 39511ae) detects the Renode release, writes `emulation Mode SynchronizedTimers` into the session, restarts the External Control client through other private members, lifts the client's 400 000-message limit, and records the release and the mode in `run.json` and on stderr (section 2.3). With it, 30 of the 37 `make test` steps pass on 1.17.1 against the committed goldens; the measurement had 22 (section 4.3). The 7 failures:
   - six steps fail only their golden hashes, by the measurement's cause 3 (the boot WFE);
   - `cargo-test` fails one test, `console.rs` `batches_errors_clear_and_log`. The cause is a race in that test, which also fails on 1.17.0 when run alone under 8 busy loops (section 4.4).

   With the goldens regenerated on 1.17.1 (commit 3afeca8), all 37 steps pass on 1.17.1, in 680.6 s.
2. **The held drive works on 1.17.1 in `SynchronizedTimers`.** These pass on 1.17.1:
   - `held.rs`: 7 of 7, where the measurement had 6 failing;
   - `held-equiv-test` and `ec-reconnect`;
   - `make held-equiv`: 76 held runs of 121, after the goldens and one test fix. All 121 of its rows are the same on 1.17.1 as on 1.17.0 once wall times are removed. Each row has the same drive. The 76 held rows also have the same registrations and reconnects; the `run-for` and `auto` rows print no reconnect count. The 7 refusals are refused on both versions;
   - `lookahead-inert`, `lookahead-equiv`, `adc-equiv`, `ec-long`, `gdb-test`, `inspect-api` and `dms-wfw-test`.

   With `--no-fail-fast`, `cargo test` passes 473 tests and fails none. The 18 tests that failed in the measurement pass, the brown-out and PPI tests among them (section 4.4).
3. **On 1.17.0 the patch changed nothing that was checked** (section 4.2):
   - `make test` (37 of 37) and `make held-equiv` pass against the committed goldens, both at 39511ae and at 24e59b3;
   - an E1 ok-cold run gives every output file byte for byte as main's bb does, `run.json` and `deck.cir` included;
   - `ec-reconnect`'s six reconnect counts equal main's;
   - with `SynchronizedTimers` forced on 1.17.0, the 37 steps still pass against the committed goldens.
4. **What differs from 1.17.0 is the results of the Zephyr nRF52840 boards.** 31 golden directories change: every golden directory of those boards except E1 at `fast`'s four (`dms-rail`). In each, the first differing non-grant record lies within the first 0.74 ms (735.125 µs in E3, earlier elsewhere). It fits cause 3's shift of the boot (section 4.6). Later differences are larger in places:
   - In E3 step the motor nets differ by up to 108.2 mV, but by more than 10 mV only in 8 of the 9 samples from 37.774 to 37.782 ms (37.781 ms: 6.3 mV), and by at most 6.8 mV elsewhere. In five of the six E3 directories exactly four non-grant records move, all at or before 800.625 µs: two UART lines 1 µs earlier, and MOT_NSLEEP's rise (`U10.P1.15`) with M1's log 0.625 µs earlier, onto the 800 µs lattice point (the measurement's reading: the 1 µs shift moves the write's slice onto the lattice point). Park moves a fifth, its UART log line `homing: brake 3.12 ms`, 0.125 µs earlier at 2.95 s. Every later pin edge is identical.
   - In E2 sag and rec, an LED data edge comes 34.25 µs earlier.

   Why E2's later shifts take those sizes was not established by a run (section 4.6 gives an inference). Nor was it traced why E3 step's motor nets differ by up to 108.2 mV in those 8 samples, between pin edges that are identical on both versions, or why park's brake line moves. The gates stage's SEVONPEND control does not settle these: its images never get past the boot WFE on either version (section 4.6).
5. **Cost** (section 5; under the lock, N = 10 or 5 per side):
   - **Held against `run-for` on 1.17.1:** 3.58x on the spike, 3.13x feedback, 3.07x nrf-feedback, 1.98x E1 ok-cold, 1.92x the polling firmware and 1.84x adc, each in 10 of 10 rounds. E3 step: 1.10x, 8 of 10, not resolved.
   - **Held on 1.17.1 against held on 1.17.0:**
     - no resolved difference on the spike, feedback, nrf-feedback, adc and E1 (ratios of medians 0.91-1.01);
     - 1.17.1 cheaper on the polling firmware (0.86x, 5 of 5);
     - 1.17.1 cheaper on E3 step (0.94x, 5 of 5), whose results differ by cause 3.
   - **bb's defaults:** no resolved difference on any of five rows. By medians 1.17.1 took 1.24x the time on the spike and 1.21x on feedback; it was faster in only 1 of 5 rounds on each.
6. **What an adoption would still need** (section 6):
   - The reconnect still reflects on three private Renode members.
   - `run.json` gains a key that `spec/project.md` does not define.
   - A Renode without `Renode.deps.json` is taken as 1.17.0.

   Section 6 lists the rest. These are facts, not a verdict.

## 2. Setup

### 2.1 Host, worktree and commits

- **Host.** The measurement's host (its section 2.1): 4 vCPUs (`nproc`), Intel Xeon at 2.30 GHz (`/proc/cpuinfo`), 15 GiB (`free -g`), Linux 6.18.44-fc-v3140 (`uname -r`). It is not AGENTS.md's 24-CPU baseline host.
- **Worktree.** `/root/src/bb-r1171t` on `p2/r1171-trial`, made from origin/main at e3d9d47 with `WORKTREE_BASE=origin/main WORKTREE_BRANCH=p2/r1171-trial make worktree TRACK=r1171t` (`$T/design/design.md` section 0). Its upstream is unset and it is locked. The trial made no worktree but its own: `git worktree list` had 8 entries at the end of the trial. The ninth it lists now was made afterwards by other work.
- **`local.mk`.** `CARGO_TARGET_DIR=/root/.cache/bb-target-wt-r1171t` and `BB_SCRATCH=/root/.cache/bb-wt-r1171t`. No `DMS_REPO`: there is no dial-me-spinner checkout on this host.
- **bb.** One release build, `/root/.cache/bb-target-wt-r1171t/release/bb`, sha256 `d21d9dae9d72a64e…`. It had the same hash before and after every gate (`$T/gates/*/meta.txt`, lines "bb" and "bb after") and every timing session (`$T/timing/*/session.log`).

| Commit | What | Files |
|---|---|---|
| 39511ae | the trial patch | 7, +777/-21 |
| 24e59b3 | `cli/tests/renode_drive.rs` reads the new `run.json` key (section 4.4) | 1 |
| 3afeca8 | the goldens regenerated on 1.17.1 | 31 `outputs.sha256` files |
| 5251782 | merge of `claude/quirky-bell-m0bl9s`: the measurement report and its status line (docs only), so that this report can link to it | 2 |
| 984ebfd, 092caf3 and this recheck | this file and its status line in [unified-engine.md](unified-engine.md), then the verification's fixes and this recheck's | 2 |

3afeca8 was first committed as 2293344, on top of 39511ae. It was then replayed onto 24e59b3, so that the 1.17.0 control could run at a commit with the fix and the committed goldens. `git diff --stat 2293344 3afeca8` shows only `cli/tests/renode_drive.rs`. Four gate runs on 1.17.1 ran at 2293344 (`git HEAD` in their `meta.txt`): `make dms-rail`, `make dms-home` and `make dms-vsense` (section 4.5), and the first, failed `make held-equiv` (section 4.4).

### 2.2 How each Renode was selected

| | 1.17.0 | 1.17.1 |
|---|---|---|
| Launcher | `/root/.local/opt/renode-1.17.0/renode`, the target of `~/.local/bin/renode` (`ls -la`) | `/root/.local/opt/renode-1.17.1/renode` |
| Runtime (the measurement's section 2.2) | .NET 8.0.12 | .NET 10.0.15, server GC |
| `Renode.deps.json`, first `"Renode/` key | `"Renode/1.17.0"` | `"Renode/1.17.1"` |
| Gates | `BB_RENODE` and `RENODE` unset, so `~/.local/bin/renode` | `BB_RENODE` and `RENODE` both set to the 1.17.1 launcher, as two assignments |
| Timing | `bb run --renode <1.17.0 launcher>`, every Renode variable unset | `bb run --renode <1.17.1 launcher>` |

Which Renode ran was checked, not assumed:

- **Gates.** Each gate's `meta.txt` records the variables, the launcher and its resolved path, and the `Renode.deps.json` key. A sampler logged `/proc/<pid>/exe` of every Renode process every 2 s (`renode-procs.txt`). Each 1.17.0 gate sampled only the 1.17.0 binary, and each 1.17.1 gate only the 1.17.1 binary. The exception is the SEVONPEND control (`s4n-nosev-both`), which ran both versions by design (`run_nosev.sh` sets `BB_RENODE` per run) and sampled 14 processes of each. Examples: 184 processes in the first 1.17.0 `make test`, 130 in the first 1.17.1 step loop, 188 in the last.
- **Timing.** The sampler logged 84 Renode processes in each of sessions A1, A2 and B, and 60 in C. Each run's `renode: started fresh (pid N)` line matched its sampled binary (`$T/timing/analysis.txt`, checked by `bin/analyse.py`).
- **The patch's own record.** Every 1.17.1 run prints `Renode 1.17.1 (bb is pinned to 1.17.0): emulation Mode SynchronizedTimers` on stderr. A default 1.17.0 run prints no such line:
  - `analyse.py` checks every timing log for it;
  - `$T/gates/s1-maketest-1170/run.log` has no `emulation Mode` line; the `run.log` of the first and the last 1.17.1 step loop have 20 each.

  A 1.17.1 project run's `run.json` records `versions.renode` `"1.17.1"` and `options.renode_emulation_mode` `"SynchronizedTimers"` (`$T/implement/e1/trial-1171/run.json`).
- **Not changed:**
  - `platforms::RENODE_VERSION`;
  - the 22 `bb.lock` files that record `engine_version = "1.17.0"`;
  - `scripts/setup.sh` (`RENODE_VERSION="1.17.0"`);
  - the `~/.local/bin/renode` link and `~/.local/bin/bb`.

  Outside `tests/golden/`, `git diff --name-only e3d9d47 3afeca8` names only the eight files of 39511ae and 24e59b3.

### 2.3 The patch in one table

| Part | What changed | Why | On 1.17.0 |
|---|---|---|---|
| Version (`engines/cpu-renode/src/version.rs`, new) | The release is read from `Renode.deps.json` beside the canonical launcher: its first `"Renode/x.y.z"` key, at line 10 in both installs. No process is spawned and nothing is cached. Every 1.17.1 behaviour below applies from 1.17.1 on | The Mode line must be in the session before Renode starts, so the version is needed before the session is written | It detects 1.17.0, so every branch below takes main's path. A launcher without the file is taken as 1.17.0, with a warning |
| Emulation mode (`lib.rs`) | `emulation Mode SynchronizedTimers` goes after `SetGlobalAdvanceImmediately` in `session.resc`. The knob is `BB_RENODE_EMULATION_MODE`: `auto` (default), `off`, `SynchronizedTimers` or `SynchronizedIO`. Any other value fails the engine's start | Cause 2: 1.17.1 sends a GPIO event from the pin hook only in this mode (1.17.1 `GPIOPort.cs:236-256`, read; the measurement's section 4.5) | No line under `auto` |
| Reconnect (`ec.rs`, `lib.rs`, `manager.rs`) | `RECONNECT_PY_STATE` sets the disposed client's private `state` back to `Unconnected` and calls its private `StartConnection`, on the same object. It restarts only an object whose private `state` reads `Disposed` and whose `disposeCancelationTokenSource` is already cleared, and it sets `state` to the enum's value 0, `Unconnected` (1.17.1 `ExternalControlSocket.cs:452-457`, read). `reconnect_py(version)` picks it for the engine, the pool's pre-warm and a lease's `RECONNECT` | Cause 1: `RestartConnection` is gone | `RECONNECT_PY`, byte for byte (unit test `reconnect_command_by_version`) |
| Message limit (`protocol.rs`) | `Client::set_message_limit`. The engine lifts the limit on 1.17.1 for every connection it opens. The reconnect threshold stays 100 000 | 1.17.1 allocates the receive header once (`ExternalControlSocket.cs:321-323`, read). Inference: the stack leak that the limit guards against is gone. No run passed 524 000 messages on one connection (section 3.1) | 400 000, as before |
| `run.json` (`cli/src/main.rs`) | `versions.renode` is the detected release. `options.renode_emulation_mode` is written only when the session got a Mode line | The measurement found `run.json` recording 1.17.0 on 1.17.1 runs (its section 2.2) | `"1.17.0"`, no new key |
| stderr | One line when the release is not 1.17.0 or a Mode line was written | Board-file runs write no `run.json` | No line |
| `tests/console.rs` | The listener assertion branched by version. Two new tests: the mode set, read back and reset by `Clear`; the client reconnect done as the engine and the pool do it | Cause 4, and checks the patch relies on | The old assertion |
| `cli/tests/renode_drive.rs` (24e59b3) | Expects `renode_emulation_mode` after `renode_drive` when the `run-for` run's `run.json` has it | The new key sorts between `renode_drive` and `renode_quantum_fs` | The old assertion |
| Goldens (3afeca8) | 31 files rewritten on 1.17.1 | Cause 3 | **Not unchanged.** 1.17.0's references equal the old goldens (section 4.6), so `make test` at 3afeca8 fails on 1.17.0 (inference from those hashes; not run) |

Not changed:
- the locks, the Makefile and every script;
- `spec/`, the `.repl` files and the plugin sources;
- the Python model tests, which write their own sessions and get no Mode line.

## 3. The patch's design and its review

### 3.1 Design

From `$T/design/design.md`:

- **The version comes from a file.** `renode --version` starts .NET once per launcher (inference: about a second). Asking Renode over External Control comes too late, because the Mode line precedes the connection.
- **The mode is in every session bb writes.**
  - A pool lease runs `Clear`, then the same `session.resc` (`manager.rs:938` on this branch, `:931` at e3d9d47, read), so a leased run gets the same mode as a fresh one.
  - `Clear` makes a new `Emulation`, whose mode starts at `SynchronizedIO` (1.17.1 `EmulationManager.cs:98-101`, read). The new console test `emulation_mode_is_set_and_cleared` checks this on both versions.
  - Two sessions are not changed: the pool's pre-warm (five cells of a `wfi` loop, no edge) and the Python model tests.
- **What else the mode changes** (read):
  - In both versions `Machine.HandleTimeDomainEvent` then runs handlers at once. bb's `.repl` files, plugins and session use no caller of it.
  - `TranslationCPU.OnGPIO` interrupts the CPU's sleeper. The sleeper waits only with `AdvanceImmediately` off, and bb sets it on.

  Inference: neither changes bb's runs. The 37 steps on 1.17.0 with the mode forced pass against the committed goldens (section 4.2), which fits.
- **The reconnect: three options.**
  - **B, chosen:** restart the same object. bb keeps `Client::reverse` and the lease protocol, and registers no GPIO event again.
  - **A, the fallback:** a new public client per reconnect, with GPIO events registered again. It was never needed: B worked in every run.
  - **C, no reconnect on 1.17.1:** rejected for the trial, though the design calls it "the likely end state if the trial's long-connection run passes" (its section 5), a run that was not made. It would have left `ec-reconnect`, `ec-exposure`, the pool's pre-warm check and the reconnect tests failing or branched.
- **The 1.17.0 proofs planned.** `make check` on 1.17.0, and seven runs whose whole `--out` directories are byte-compared with main's bb (design section 8). Only one of the seven, E1 ok-cold, was byte-compared. The others' outputs are covered by their goldens (section 4.2).
- **Departures in later stages.**
  - The design kept the 1.17.1 goldens off the branch, as a scratch patch of a disposable tree (its section 9, stage D). The gates stage instead regenerated them in the trial worktree and committed them (3afeca8).
  - Not run:
    - the long-connection run on 1.17.1 (`BB_RENODE_EC_MESSAGES=0`, past 524 000 messages on one connection) and its 1.17.0 negative control;
    - the `BB_RENODE_EMULATION_MODE=off` control on 1.17.1;
    - `make gdb`, `make stop-view-test`, `make ngspice-stall`, and `make ec-exposure` as its own target (its test passed inside `cargo-test`);
    - the design's stage B: `make lookahead-inert lookahead-equiv adc-equiv` on 1.17.0 with `BB_RENODE_EMULATION_MODE=SynchronizedTimers` (design section 9);
    - the design's stage C: `make plugin-scope` on 1.17.1;
    - the design's stage D: boot traces of the images that have none (W1, W2, `homing`, `vsense_50ms`: "an image without a trace gets one by the same method");
    - the `run-for` cost, 1.17.0 against 1.17.1 with the mode (design section 10, item 1; section 5.2 gives only a cross-session comparison);
    - the mode's own cost on 1.17.0 (design section 10, item 3).

    None of these has a gate directory under `$T/gates/` or a timing session under `$T/timing/` (the sessions are A1 and A2, `run-for` against held on 1.17.1; B, held on both versions; C, bb's defaults on both versions).

### 3.2 The design review

The review raised ten findings. They were passed to the implement stage in its task and are not kept as a file; the table restates them. The implement stage confirmed all ten against the files and rejected none (its account).

| # | Severity | Finding | What happened |
|---|---|---|---|
| 1 | major | Making the golden overlay with `git worktree add` would register a ninth worktree in `/home/user/breadboard.dev/.git` | No worktree was made. The goldens were regenerated in the trial worktree and committed (3afeca8). `git worktree list` had 8 entries at the end of the trial |
| 2 | minor | `BB_RENODE=RENODE=<path>` gives one variable a wrong value, so the Python model tests would run on 1.17.0 | Both variables were set separately in every 1.17.1 gate (`meta.txt`) |
| 3 | minor | No run supported the claim that `bb_wfw_test.py` passes on 1.17.1 | `make dms-wfw-test` ran on 1.17.1, its own session without a Mode line: PASS, 24 runs, 25.6 s (`$T/gates/s3x-1171-dms-wfw-test/`) |
| 4 | minor | Cause 3 also moves `site/public/plots`, `examples/dial-me-spinner/asserts/e2` and `scripts/ngspice_stall.sh`'s fixed instants | Not run; open (section 6) |
| 5 | minor | The attribution rule must allow for lattice-applied, instruction-stamped and `#run` records | Applied in section 4.6 |
| 6 | minor | `ec::ec_threads` assumes .NET 10 names the threads | `external_control_client_reconnects` asserts 2 `ExternalControl*` threads while connected and 0 after disposal (`console.rs:329-348`). It passes on 1.17.1 (`$T/implement/console-1171.log`). The patch also restarts only an object whose handlers are gone |
| 7 | minor | IronPython's `int()` on a private enum was never run | The state is compared by name, `ToString() == 'Disposed'`, and a unit test pins the command |
| 8 | minor | On 1.17.0 the mode reaches only the sleeper; its cost on 1.17.1 needs its own A/B | Neither was run; open |
| 9 | minor | The comparison with main's bb would read another worktree's packages | Both binaries ran with `BB_FIRST_PARTY_PACKAGES=/root/src/bb-r1171t/packages` in the E1 comparison (the implement stage's account) |
| 10 | minor | `options.renode_emulation_mode` is not in `spec/project.md` section 6 | Recorded in 39511ae's message; open for an adoption |

## 4. Gates

### 4.1 How they ran

- **One gate at a time, N = 1,** through `$T/gates/bin/run_gate.sh`. Each gate has a directory under `$T/gates/` with three files:
  - `meta.txt`: start, end, wall time, exit code, the 1-minute load before, the variables, the launcher, the `Renode.deps.json` key, the git HEAD and bb's sha256;
  - `run.log`;
  - `renode-procs.txt`.
- **No overlap with timing.** The gates stage checked the measurement lock before each run (its account). The last gate ended at 07:11:12 UTC and the first timing session started at 07:20:30 (`s4f-steps-1171-head/meta.txt`, `$T/timing/A1/session.log`).
- **Two kinds of `make test` run.**
  - `make test` itself (s1, s1r) stops at its first failing step.
  - The step loop ran the other four: `bin/steps_body.sh` runs `make firmware bb`, then every `TEST_STEPS` step inside one `bb pool run --slots 5`, carrying on after a failure.
- **These times are not measurements.**

### 4.2 The 1.17.0 controls

| Run | Commit | Result | Wall | Load before | Raw (`$T/gates/`) |
|---|---|---|---|---|---|
| `make test` | 39511ae | 37 of 37 | 630.6 s | 0.39 | `s1-maketest-1170/` |
| `make held-equiv` | 39511ae | PASS, 76 held of 121 runs | 474.9 s | 2.50 | `s1-heldequiv-1170/` |
| `make test` | 24e59b3 | 37 of 37 | 574.9 s | 7.50 | `s1r-maketest-1170/` |
| `make held-equiv` | 24e59b3 | PASS | 436.4 s | 3.03 | `s1r-heldequiv-1170/` |
| step loop, `BB_RENODE_EMULATION_MODE=SynchronizedTimers` | 39511ae | 37 of 37 | 633.8 s | 0.59 | `s2-steps-1170-synctimers/` |

For s1r, 24e59b3 was checked out detached in the worktree: that commit holds the test fix and the committed goldens.

- **Against main's bb.** Both bbs ran an E1 ok-cold run (40 ms, `--max-quantum 10us`, held under `auto`, `--renode-pool off`). One was main's release bb at e3d9d47 (sha256 `7dc5e3c80949b867…`), the other the trial's. `deck.cir`, `events.jsonl`, `nets.csv`, `nets.vcd` and `run.json` are byte-identical (`cmp`, `$T/implement/e1/main-1170` and `trial-1170`).
- **The same reconnects.** `ec-reconnect`'s six legs reconnected 22 times (adc held, K = 1000), 24 (feedback held, K = 1000), 67 (adc held, K = 100), 24 (feedback held, K = 100), 86 (adc `run-for`) and 25 (feedback `run-for`). The counts are the same in each of these:
  - main's bb on 1.17.0 (`$R/gates/r1170/make-test.log`);
  - the trial on 1.17.0, with and without the mode (s1, s2);
  - the trial on 1.17.1 (s3, s4f).
- **The mode on 1.17.0.** In s2 the Mode line reached bb's runs. `run.log` has 20 stderr lines `Renode 1.17.0 (bb is pinned to 1.17.0): emulation Mode SynchronizedTimers`. By the stage's account, all 68 `run.json` files of the loop carried the key. They are listed in `run-json-list.txt`; the files themselves were overwritten by later loops and not re-read here. The Python model tests write their own sessions and got no line.

### 4.3 `make test` on 1.17.1, per step

The trial's loops are `$T/gates/s3-steps-1171/` (39511ae, the committed goldens) and `s4f-steps-1171-head/` (3afeca8, the 1.17.1 goldens). The measurement's loop is `$R/gates/r1171/`, with main's bb. The table lists the steps that failed in any of them; the other 22 steps pass in all three.

| Step | Measurement (cause) | Trial, committed goldens | Trial at 3afeca8 |
|---|---|---|---|
| `cargo-test` | fail (1) | **fail** 82.2 s: `console.rs` race (section 4.4) | pass 223.6 s |
| `nrf-feedback` | fail (2) | pass 12.0 s | pass 11.8 s |
| `nrf-saadc-model` | fail (2) | pass 20.6 s | pass 18.8 s |
| `nrf-pwm-model` | fail (2) | pass 57.7 s | pass 57.6 s |
| `device-smoke` | fail (2) | pass 11.5 s | pass 12.8 s |
| `multi-producer` | fail (2) | pass 15.8 s | pass 15.2 s |
| `adc-kicad` | fail (2, then 1) | pass 22.7 s | pass 22.3 s |
| `ec-reconnect` | fail (2, 1) | pass 55.2 s | pass 58.4 s |
| `held-equiv-test` | fail (2) | pass 36.8 s | pass 35.7 s |
| `dms-vsense-test` | fail (3) | **fail** 15.4 s: golden only | pass 18.1 s |
| `dms-home-test` | fail (3) | **fail** 18.5 s: golden only | pass 20.0 s |
| `pi-glue-test` | fail (3) | **fail** 3.5 s: golden only | pass 4.3 s |
| `dms-e1-system-test` | fail (3) | **fail** 3.8 s: golden only | pass 3.0 s |
| `dms-w1-test` | fail (3) | **fail** 2.7 s: golden only | pass 2.3 s |
| `dms-w2-test` | fail (2, 3) | **fail** 6.6 s: golden only | pass 5.3 s |

- **Loop totals.** The committed-goldens loop: 30 of 37 in 551.3 s, load 1.08 before. The 1.17.1-goldens loops: 37 of 37 in 673.8 s on the uncommitted tree (`s4-steps-1171-newgold/`, load 0.81) and in 680.6 s at 3afeca8 (load 1.20).
- **"Golden only."** By the gates stage's reading of the logs, each such step's checks, assertions, analog-first runs and `same_as` cases pass, and only the hash against the golden fails. For example, `bb test: FAIL s50: 14/14 assertions as expected; golden FAILED` (`s3-steps-1171/run.log:1398`). In `dms-w2-test`, the old rule's brown-out and reboot pass `check_dms_w2.py` (`:2838-2848`). In the measurement, W2's run failed bb's verify after the brown-out's reset.
- **The pool.** It leased in every 1.17.1 loop: 171 leases (165 kept, 6 discarded, 0 leaked listeners) at 3afeca8, against 171 (165, 6, 0) in the first 1.17.0 `make test` (the last `bb pool:` line of each `run.log`). In the measurement's 1.17.1 loop it made 0 leases. The committed-goldens loop made 99, because `cargo-test` stopped at its first failing test binary.

### 4.4 `cargo test` on 1.17.1, and the failures' root causes

**`cargo test` with `--no-fail-fast` on 1.17.1** (`$T/gates/s3-cargo-nff-1171/run.log`, 191.1 s):
- **Totals.** 473 tests passed, 0 failed, 8 ignored, over 52 `test result` lines. 473 is the measurement's 444 passing and 18 failing, plus the patch's 11 new tests: 7 in `version.rs`, `reconnect_command_by_version`, `message_limit_can_be_lifted`, and 2 in `console.rs` (`git diff e3d9d47 39511ae | grep -c '^+.*#\[test\]'`).
- **The pool.** It made 89 leases (83 kept, 6 discarded, 0 leaked listeners). The measurement's run made 0.
- **The measurement's 18 failing tests now pass:**

| Binary | Tests | Measurement's cause |
|---|---|---|
| `engines/cpu-renode/tests/held.rs` | 6 of 7 (all 7 pass) | 2; `held_runtime_refusals` 1 |
| `engines/cpu-renode/tests/ec_exposure.rs` | `foreign_clients_are_refused_fresh_and_pooled` | 1 |
| `engines/cpu-renode/tests/pool.rs` | all 5 | 1 |
| `cli/tests/pool.rs` | `pool_start_status_stop_and_pooled_run` | 1 |
| `engines/cpu-renode/tests/blinky.rs` | `reconnecting_external_control_changes_nothing` | 1 |
| `engines/cpu-renode/tests/nrf52840.rs` | `nrf_bor_failed_reset_is_discarded`, `nrf_bor_hold_and_release`, `nrf_ppi_hop_is_deterministic_and_equivalent` (11 pass, 1 ignored) | 1; 2 (`run-for`'s verify after a reset or a PPI pin change) |
| `engines/cpu-renode/tests/console.rs` | `external_control_relisten_and_clear` (4 of 4 pass) | 4 |

`lookahead.rs` passes 11 tests with 1 ignored, and `held_drop.rs` passes its one test.

**Every failure on 1.17.1, its root cause and class:**

| Failure | Where | Root cause | Class |
|---|---|---|---|
| `console.rs:151`, `batches_errors_clear_and_log`: `assert!(out.contains("x: Disposed"))` | `cargo-test` in the committed-goldens loop (`s3-steps-1171/run.log:388-408`) | Renode logs asynchronously by default in both versions: `use-synchronous-logging` defaults to false (1.17.1 `Logger.cs:825`, 1.17.0 `:823`), and a log entry is queued unless logging is synchronous (1.17.1 `:597`). So `Clear`'s "x: Disposed." line (1.17.1 `Machine.cs:118`, 1.17.0 `:119`) can arrive after the console's sync line. The assertion is unchanged from e3d9d47 (its line 125). Repeated runs of the test alone: 0 of 30 failed on 1.17.1 idle; 16 of 30 failed on 1.17.1 and 19 of 30 on 1.17.0 with 8 busy loops (`s3-console-repeat-1171/`, `s3-console-loaded-1171/`, `s3-console-loaded-1170/`) | A race in a test that predates the trial; not 1.17.1's; left unfixed |
| Six steps' golden hashes | section 4.3 | Cause 3 (section 4.6) | A change of results |
| `make pool-equiv`: 45 `does not match` lines | `s3t-1171-pool-equiv/run.log` | Cause 3: 15 configurations of the Zephyr nRF52840 boards, each fresh and in both rounds, against the committed goldens. 82 leases by one Renode process, 0 `differs from the fresh run`, 0 `was not leased` | A change of results; the pool itself passes |
| `make held-equiv` first run, `cli/tests/renode_drive.rs:335` `project_run_json_names_the_held_drive_only` | `s4g-1171-held-equiv/run.log:36` (12.1 s, at 2293344) | The test expected `"renode_drive"` directly before `"renode_quantum_fs"` in canonical `run.json`; the patch's new key sorts between them | The patch's own; fixed by 24e59b3. Its three ignored tests pass on both versions: as an uncommitted change on 39511ae (`fix-renode-drive-117{0,1}/run.log`), and inside `make held-equiv` at 24e59b3 on 1.17.0 (`s1r-heldequiv-1170`) and at 3afeca8 on 1.17.1 (`s4g-1171-held-equiv-2`) |

No failure on 1.17.1 is attributed to causes 1, 2 or 4.

### 4.5 The other gates on 1.17.1

| Gate | Commit | Result | Wall | Load before | Notes (`$T/gates/<dir>/run.log`) |
|---|---|---|---|---|---|
| `make held-equiv-test` | 39511ae | PASS | 29.3 s | 15.06 | 13 held runs of 26 |
| `make ec-reconnect` | 39511ae | PASS | 51.6 s | 11.73 | each leg equal to its golden in every line, `renode.log` checks and their negative controls pass; reconnects as in section 4.2 |
| `make lookahead-inert` | 39511ae | PASS | 16.9 s | 8.32 | 50 000 / 50 000 / 117 grants (plugin never, off, on) |
| `make lookahead-equiv` | 39511ae | PASS | 64.7 s | 9.16 | |
| `make adc-equiv` | 39511ae | PASS | 29.2 s | 6.10 | |
| `make ec-long` | 39511ae | PASS | 85.8 s | 7.76 | reference 150 000 grants, 9 reconnects; the log does not say which drive (AGENTS.md: held under `auto`) |
| `make gdb-test` | 39511ae | PASS | 57.7 s | 3.25 | |
| `make inspect-api` | 39511ae | PASS | 38.2 s | 2.09 | |
| `make pool-equiv` | 39511ae | FAIL, goldens only | 1188.3 s | 4.83 | section 4.4 |
| `make dms-wfw-test` | 39511ae | PASS | 25.6 s | 0.12 | 24 runs, the model test's own session |
| `make dms-rail` | 2293344 | PASS | 59.0 s | 7.04 | |
| `make dms-home` | 2293344 | PASS | 133.3 s | 4.72 | typ: 433 grants against 270 000 one-cell, 9.9x less simulation beside the gate's jobs; peak RSS 30 896 kB |
| `make dms-vsense` | 2293344 | PASS | 458.4 s | 7.37 | |
| `make held-equiv` | 3afeca8 | PASS, 76 held of 121 runs | 528.3 s | 8.46 | `s4g-1171-held-equiv-2/` |

- **`make held-equiv` on 1.17.1, at 3afeca8.** Every held run equals its `run-for`-made golden in every line. Among them:
  - E3 typ held with 8 reconnects at the production threshold;
  - E3 step at K = 100 with `BB_RENODE_EC_MESSAGES=2000`, 21 reconnects;
  - the E2 and E3 cases with UART log records;
  - W2 under `auto` on `run-for`, equal to the 1.17.1 goldens.

  Each `renode.log` check and the check's negative controls pass. All 121 rows (76 held, 21 `auto`, which all ran `run-for`, 17 `run-for` and 7 refusals; lines 160-280 of each `run.log`) have the same drive as in the 1.17.0 control at 39511ae, the refusals included. The 76 held rows also have the same `reg=` and `rec=`; the other rows print no reconnect count. With the wall times removed, lines 160-284 (the rows, the three determinism lines and the log-check line) of `s1-heldequiv-1170/run.log` and `s4g-1171-held-equiv-2/run.log` are identical (`diff`).
- **E3 typ's peak RSS.** bb's 30 896 kB in `make dms-home` falls within the 30 504-31 208 kB of the 12 E3 typ runs of timing session C, on both versions (`$T/timing/C/e3-typ/*.log`).

### 4.6 The regenerated goldens (cause 3)

**How.** On 1.17.1 (both variables set; `$T/gates/s4u-1171-*/`), at 39511ae, the targets below ran. Every reference ran on the `run-for` drive (`DRIVE_RUN_FOR`), in the mode.

| Target | Wall |
|---|---|
| `golden-update` (with `dms-rail-update` and `dms-vsense-update`) | 961.1 s |
| `nrf-saadc-update` | 9.4 s |
| `pi-glue-update` | 18.8 s |
| `pi-idd-update` | 39.7 s |
| `dms-e1-system-update` | 31.3 s |
| `bench-update` | 75.9 s |
| `dms-w1-update` | 17.4 s |
| `dms-w2-update` | 33.9 s |
| `dms-home-update` | 197.4 s |

**What changed** (`git diff --name-only 24e59b3 3afeca8`; `$T/gates/s4-goldens.diff`). 31 `outputs.sha256` files changed, 110 lines changed in all:

| Board | Directories |
|---|---|
| `dms-e1-system` | `ok-cold`, `ok-nominal` |
| `dms-home` | `step`, `project-step`, `typ`, `project-typ`, `worst`, `park` |
| `dms-vsense` | `s50`, `s50-none`, `c5`, `c5-none`, `s1`, `s1-none`, `sag`, `rec` |
| `dms-w1` | `rule`, `blank4`, `off`, `margin`, `margin-off`, `cosim`, `cosim-budget`, `collapse` |
| `dms-w2` | `old`, `old-200`, `rule`, `rule-200` |
| `pi-glue` | `ok-cold`, `wrong-cold`, `ioh-cold` |

- **Which hashes changed.** In 22 directories all four lines changed (`nets.csv`, `events.jsonl`, `nets.vcd`, non-grant records). In 4, `nets.csv` is identical: E3 typ, worst, park and project-typ. In 5, only `events.jsonl` and the non-grant records changed: the three E2 `-none` cases, W2 old and old-200.
- **Unchanged:** the spike, feedback, feedback-open, adc, adc-open, adc-kicad, nrf-feedback, nrf-saadc, pi-idd, the bench and `dms-rail` (E1 at `fast`).
- **Against the measurement.** These are exactly its 18 changed directories plus the 13 it did not run, so its lower bound is the count.

**First difference per directory** (`$T/gates/step5/summary.tsv`, `first-diffs.md`). Two reference runs were compared for each directory:
- the 1.17.0 reference, from `make held-equiv` on 1.17.0, which equals the old golden;
- the 1.17.1 reference, from the update run, which equals the new golden.

All 31 report both equalities.

| Directories | First moved non-grant records, 1.17.0 → 1.17.1 | First `nets.csv` difference | Largest analog difference |
|---|---|---|---|
| `pi-glue` (3), `dms-e1-system` (2) | `U10.#run` fall 93.078125 µs → first fall at 144.8125 µs; `U10.P0.06#oe` rise 130 → 120 µs (+1 fs) | 100 µs | 0.061 mV (+3V3) |
| `dms-w1` rule, blank4, off, margin, margin-off, collapse | `U10.P1.04#oe` 140 → 130 µs; `#pofen`, `#pofthr0-3` 150.5 → 148.0 µs (146.875 µs in off and margin-off); the boot UART line 2.5 µs earlier (3.5 µs in off and margin-off) | 0.14-3.24 ms | 0.003-0.059 mV |
| `dms-w1` cosim, cosim-budget | `U10.#run`'s first fall 107.453125 → 210.59375 µs (cosim); `U10.P1.04#oe` 140 → 130 µs | 110 µs | 1.90 mV (VSYS at 210 µs) |
| `dms-vsense` s50, c5, s1, sag, rec | `U10.P0.02#smp` 177.25 → 173.75 µs | 200-300 µs | s50, s1 0.061 mV; c5 0.605 mV; sag and rec: LED_DIN_MCU 3 299 mV at 30.6 ms, VLED 15.3 mV at 2.8 ms, VSYS 1.08 mV |
| `dms-vsense` `-none` (3) | first `saadc sample` log 217.25 → 213.75 µs | identical | none |
| `dms-home` (6) | uart0 `homing:` line 735.125 → 734.125 µs; `U10.P1.15` rise 800.625 → 800.000000001 µs (VCD's first change) | step, project-step 802 µs; others identical | step 108.2 mV (MOT_A_OUT1 at 37.776 ms; more than 10 mV only in 8 samples, 37.774-37.782 ms; 6.77 mV elsewhere); project-step 6.15 mV |
| `dms-w2` old, old-200 | boot UART line 207.875 → 199.125 µs | identical | none |
| `dms-w2` rule, rule-200 | `U10.P0.06#oe` rise 140 → 130 µs; boot UART line 207.875 → 199.125 µs | 3.19 ms | 0.030 mV |

The moved records are read from the two references themselves: `$T/gates/s1-heldequiv-1170/out/held-equiv/<case>/events.jsonl` for 1.17.0 and `$T/gates/s4u-1171-out/<target>/<case>-ref/events.jsonl` for 1.17.1. `first-diffs.md` names the first pair that differs by position. In `pi-glue` and `dms-e1-system` that pair is 1.17.0's `#run` fall against 1.17.1's `U10.P1.04#oe` at 120 µs; that `#oe` record is at 120 µs on both versions.

**Against the review's attribution rule** (finding 5):

- **Records timed by firmware instructions** shift by about the image's 1.17.0 boot-WFE sleep, as measured by the measurement's Renode-only traces (its section 4.4):

  | Image | Records | Shift | Traced sleep |
  |---|---|---|---|
  | `vsense` (s1, s1-none, c5, c5-none, sag, rec) and `vsense_50ms` (s50, s50-none) | `#smp`, the SAADC log | 3.50 µs | 3.48 µs (`vsense` only; `vsense_50ms` has no trace) |
  | `homing_step` (step, project-step) and `homing` (typ, worst, park, project-typ) | the two UART lines | 1.000 µs | 1.02 µs (`homing_step` only) |
  | W2 images | the boot UART line (two in old: the boot and the reboot) | 8.75 µs | the measurement's inference from the same records |
  | W1 images | the UART line; `#pofen` and `#pofthr0-3` | 2.5 µs each (on the blanking-off builds, off and margin-off: the UART line 3.5 µs, `#pofen` and `#pofthr0-3` 3.625 µs) | no trace |

  In W1, `#pofwarn`, which the comparator in ngspice drives into the CPU, moves by at most 40.6 ns: in off its rise comes 16.2 ns later (4 492.957 → 4 492.974 µs) and its fall 40.6 ns earlier.
- **Lattice-applied `#oe` records.** One `#oe` record per board moves one lattice cell earlier: W1's `P1.04#oe` 140 → 130 µs, W2 rule's `P0.06#oe` 140 → 130 µs, and pi-glue's and E1 on the system's `P0.06#oe` 130 → 120 µs. The others stay: W1's `P0.06#oe` at 140 µs, W2 rule's `P1.04#oe` at 130 µs and `P1.02#oe` at 140 µs, pi-glue's and E1 on the system's `P1.04#oe` at 120 µs. W2 old moves none. Inference: a PIN_CNF write crosses a lattice point when the boot shifts, or does not.
- **`#run`:** the fall that starts 1.17.0's boot sleep (93.078125 µs for `led_rail`, 107.453125 µs for the W1 cosimulation's image) is gone. On 1.17.1 the first fall comes later (144.8125 and 210.59375 µs).
  - On 1.17.0 that fall is the only `#run` record until the next wake: the rise at 30.17575 ms in pi-glue and E1 on the system, and at 1.22925 ms in W1 cosim. In between, the CPU acts: it sets `U10.P1.04` at 130 µs in pi-glue and E1 on the system, and in W1 cosim writes POFCON (`#pofen` and `#pofthr0-3` at 150.5 µs) and the boot UART line at 199.625 µs. The measurement's trace shows 1.17.0 executing from 100 µs (its section 4.4). So 1.17.0's `#run` reports the rest of the boot as sleep, and 1.17.1's reports it as run up to its first fall.
  - The larger analog differences lie in that window. In W1 cosim, VSYS and +3V3 differ by more than 0.1 mV only between 110 and 280 µs. In cosim-budget, whose window is the same, VSYS also does so between 3.37 and 4.28 ms, after the window (92 samples of main:VSYS, at most 0.136 mV at 4.22 ms). In pi-glue and E1 on the system the largest difference is on +3V3, 0.061 mV, at 140 µs in pi-glue and at 100 µs in E1 on the system, and none exceeds 0.01 mV after 140 µs (`nets.csv` of the two references; `$T/fix/csvwin.py`, `$T/fix/recheck/rows.py`).
  - The `idd` view draws `i_run` (6.072 mA) times `V(run)` (`deck.cir` of the pi-glue and E1-system references, `X_bb_idd_U10` and `X_bb_idd_main_U10`, read). Inference: over the window it draws run current on 1.17.1 and sleep current on 1.17.0, so on these boards the 1.17.1 result follows the CPU's state more closely.
- **Analog columns** first differ at or after the first moved record in every directory.
- **MCU output edges do not follow the sleep alone:**
  - E3's `U10.P1.15` (MOT_NSLEEP) moves 0.625 µs, 800.625 → 800.000000001 µs, onto the 800 µs lattice point. The measurement reads this as the 1 µs boot shift moving the nSLEEP write's slice onto that lattice point (its section 4.4). In five of the six E3 directories it is one of exactly four moved non-grant records. Park moves a fifth, its UART log line `homing: brake 3.12 ms`, 0.125 µs earlier at 2.95 s (2 951 693.25 → 2 951 693.125 µs); why was not traced. Every later pin edge is identical. E3 step's motor nets differ by more than 10 mV only in 8 samples, the 9 from 37.774 to 37.782 ms except 37.781 ms (6.3 mV there), which lie between four MCU output edges (`U10.P0.05`, `P0.07`, `P0.11` and `P0.26` falling at 37.772875 ms) and MOT_NSLEEP's fall at 37.782375 ms, all identical on the two versions. Why those samples differ by up to 108.2 mV was not traced.
  - E2 sag's and rec's `U10.P1.04` moves 8.375 µs, 530.000000001 → 521.625 µs (the two references);
  - E2 sag's and rec's `U10.P0.06` (LED data) moves 34.25 µs, 30.610000000001 → 30.57575 ms. That edge is the 3.3 V difference above (`nosev/runs/e2-sag-117{0,1}-orig/events.jsonl`, sag at bb's defaults).

  On 1.17.0 both E2 edges sit 1 fs after a lattice point (530 µs, 30.61 ms); on 1.17.1 neither does. Each 1.17.0 time is the first lattice point after the 1.17.1 time plus the 3.5 µs boot shift (`P1.04`: 521.625 + 3.5 = 525.125 → 530 µs), or for `P0.06` plus a further 30.5 µs (30.57575 ms + 3.5 µs + 30.5 µs = 30.60975 → 30.61 ms). The UART line after it (`vsense: n=0`) moves exactly 30.5 µs, 30.6925 → 30.662 ms. The shed edges are identical on both versions (`P1.04` and `P0.06` falling at 4 000.48025 ms in sag, at 1 000.48025 ms in rec, and rec's restore at 2 000.48025 and 2 030.54525 ms). The mechanism was not established by a run. Inference: on 1.17.0 the CPU reaches these writes only at a sync point, as after a WFE that sleeps to the next sync point (cause 3 beyond the boot; the measurement's section 4.4: "on 1.17.0 that WFE sleeps to the next 10 µs sync point"), and the extra 30.5 µs fits one more RTC-timed wait of about one 32 768 Hz tick.
- **Assertions.** Every assertion's outcome is the same on both versions, in all 33 `assert` records of the 31 reference pairs. Values change slightly in W1 (`pof-dip` by 2.1 ns in rule and blank4 and by 16.2 ns in off, `flash-vcc` by 1 µV in rule, `margin` by 24 µV) and in W2 rule and rule-200 (`vcc` by 13 µV, 3 227 598 → 3 227 585 µV).

**The SEVONPEND control** (`$T/gates/s4n-nosev-both/`, `nosev/`; 28 runs, 517.1 s) ran seven boards at bb's defaults on both versions: E1 on the system, E2 s50 and sag, E3 step, W1 rule, W2 rule and W2 old. Each ran with its committed image and with a copy whose `z_arm_cpu_idle_init` sets no SEVONPEND (`patch_nosev.py`: `movs r2,#16` → `#0`).
- **Committed images:** the two versions differ on every board, except that W2 old differs only in its non-grant records.
- **Cleared images:** the two versions are byte-identical in `nets.csv`, `nets.vcd` and the non-grant records.
- **But the cleared images never get past the boot WFE, on either version.** Their runs hold 1 to 7 non-grant records and no MCU output edge. In E1 on the system, `U10.#run` falls at 93.078125 µs and never rises. In the project runs (E1 on the system, E2 s50 and sag, W1 rule, W2 rule and W2 old) the PIN_CNF audit at the end reports the bound outputs left as inputs. E3 step's run, a board file, holds only M1's parameter log. W1 rule's `cue-held`, `pof-dip` and `flash-vcc` fail (its `no-reset` passes), and so do W2 old's four assertions. W2 rule's three assertions (`no-reset`, `vcc` at 3 297 250 µV, `oled-off`) pass, because a CPU that never configures its outputs also meets them (`grep -v '"type":"grant"'` on each `events.jsonl`, the same on both versions). The committed images produce 9 to 1 748 non-grant records.

So the control shows only that the versions agree on a CPU that sleeps from the boot WFE on. It does not show that the later differences (E3's motor nets, E2's 34.25 µs) follow SEVONPEND alone (for E3, see the measurement's reading above). The gates stage's account says the whole version difference follows SEVONPEND; that reading is corrected here. The attribution of the boot shift rests on the measurement's trace and on the first differences above. A control that removes the boot sleep but lets the firmware run (for example, the boot `wfe` replaced by a `nop`, run on both versions) was not made.

## 5. Cost

### 5.1 Method

- **Lock and protocol.** Four sessions ran under `scripts/measure_lock.sh` through `$T/timing/bin/session.sh`. Each pair is `scripts/perf_ab.sh` with `PERF_AB_WARMUP=1` and `PERF_AB_ORDER=alternate`, N = 5 per side per session, after one uncounted warm-up per side.
- **Comparison A** goes through `scripts/held_perf.sh`, one call per row. It adds the check that each held run equals its `run-for` run in the whole `events.jsonl`, and the drive check.
- **Fresh Renode, version by argument.** Every Renode was fresh (`--renode-pool off`). `BB_RENODE_POOL`, `BB_RENODE`, `RENODE`, `BB_RENODE_EMULATION_MODE`, `BB_RENODE_EC_MESSAGES` and the other knobs were unset, so the version was chosen only by `bb run --renode`.
- **Rows.** Comparisons A and B: the Makefile's seven `HELD_ROW_*` one-cell rows (`bin/rows.txt`). Comparison C: five rows, the spike, feedback, adc, E1 ok-cold and E3 typ (`DMS_HOME_TYP_ARGS`).
- **Conditions.** Before each of the 26 pairs (7 + 7 + 5 + 7), and once at each session's end, `session.sh` checked that no other Renode, `bb run`, cargo, make or dotnet process ran: 30 `idle check` lines, none of which had to wait (no `waiting` line in any `session.log`). No file under `~/.cache/bb` changed in any session (`cache-before.txt` equals `cache-after.txt`), so no plugin compiled and no JIT profile was gathered inside a timed run. bb's sha256 was the same at each session's start and end.
- **adc's reconnects.** The patch keeps the 100 000-message threshold, so every one-cell adc run of comparisons A and B reconnected once: 1.17.1 on both drives (A) and both versions held (B). No 1.17.0 `run-for` adc run was timed. Each run's log has `U1: External Control reconnected 1 times`, and the held runs' summaries say `registrations=2 stray=1 reconnects=1` (`A1/adc/adc/A-1.log` for the reconnect line, `A1/adc/adc/B-1.log` for the held summary; 36 logs counted over A1, A2 and B: all 36 have the reconnect line, the 24 held ones the summary). The A and B figures for adc include one reconnect on both sides, unlike the measurement's, which had none. At bb's defaults adc did not reconnect.
- **Analysis.** `bin/analyse.py` writes `analysis.txt` and `analysis.json`, and `bin/tables.py` writes `tables.tsv`. µs per cell = median simulation time / (t_end / 10 µs). A difference counts as resolved when at least 9 of 10 paired rounds agree (A, both sessions pooled), or 5 of 5 (B and C), as in the measurement.

| Session | Lock owner | Comparison | UTC | 1-minute load before counted runs |
|---|---|---|---|---|
| A1 | `r1171t-timing-A1-1.17.1-runfor-vs-held` | A | 07:20:30-07:48:37 | 0.92-1.56 |
| B | `r1171t-timing-B-held-1.17.0-vs-1.17.1` | B | 07:53:48-08:13:36 | 0.30-1.93 |
| C | `r1171t-timing-C-defaults-1.17.0-vs-1.17.1` | C | 08:17:48-08:22:09 | 0.19-1.38 |
| A2 | `r1171t-timing-A2-1.17.1-runfor-vs-held` | A, repeated | 08:25:55-08:53:49 | 0.56-1.62 |

### 5.2 Held against `run-for` on 1.17.1

From `$T/timing/tables.tsv` and `analysis.txt`, "pooled A1 + A2"; N = 10 per drive.

| Row (cells) | `run-for` s (µs/cell) | held s (µs/cell) | Gain | Paired held / `run-for`, median [range] | Held faster | A1 / A2 gain |
|---|---|---|---|---|---|---|
| spike (50 000) | 26.07 (521.3) | 7.28 (145.6) | 3.58x | 0.292 [0.239-0.305] | 10/10 | 3.39 / 3.82 |
| feedback (50 000) | 24.30 (486.1) | 7.76 (155.2) | 3.13x | 0.336 [0.262-0.434] | 10/10 | 3.04 / 3.10 |
| nrf-feedback (50 000) | 25.21 (504.3) | 8.20 (164.1) | 3.07x | 0.325 [0.281-0.370] | 10/10 | 3.15 / 3.20 |
| adc (30 000), 1 reconnect per run | 27.91 (930.3) | 15.15 (505.0) | 1.84x | 0.561 [0.500-0.607] | 10/10 | 1.79 / 1.92 |
| E1 ok-cold (12 000) | 13.04 (1 086.2) | 6.58 (547.9) | 1.98x | 0.509 [0.444-0.576] | 10/10 | 1.92 / 2.01 |
| E3 step (4 500) | 18.34 (4 076.7) | 16.66 (3 703.3) | 1.10x | 0.889 [0.770-1.014] | 8/10, not resolved | 1.06 / 1.13 |
| polling firmware (50 000) | 37.34 (746.9) | 19.41 (388.3) | 1.92x | 0.528 [0.422-0.703] | 10/10 | 1.82 / 1.93 |

- **Outputs.** `held_perf.sh` printed `held-perf: PASS (every held run equal to its run-for run, events.jsonl included)` for all 14 row runs (`A1.out`, `A2.out`). Within each pair, all 6 runs of a side (warm-up included) are byte-identical. Every run equals its golden at 3afeca8.
- **CPU** (user + sys of bb and its children), ratio of medians held / `run-for`, per session: 0.57-0.81 on every row except E3 step, which is 0.97-1.02.
- **`make held-perf`'s thresholds.** It asks for at least 2.0x on the spike and 1.5x on E1 ok-cold (AGENTS.md). These medians are 3.58x and 1.98x. `make held-perf` itself was not run.
- **For context only** (across sessions and bb builds; inference):
  - The measurement's 1.17.0 `run-for` cost (its section 5.2, N = 10, bb at e3d9d47), divided by this held 1.17.0 cost (section 5.3), gives: spike 2.96x, feedback 3.16x, nrf-feedback 3.28x, adc 1.69x (the measurement's adc had no reconnect), E1 1.72x, E3 step 0.97x, the polling firmware 1.50x. AGENTS.md records `make held-perf` on 1.17.0 at 2.51x (spike) and 2.20x (E1).
  - Beside the measurement's 1.17.1 `run-for` cost (default mode, main's bb), this session's 1.17.1 `run-for` µs per cell are: spike 521 against 512, feedback 486 against 498, nrf-feedback 504 against 561, adc 930 (one reconnect) against 992 (none), E1 1 086 against 1 137, E3 step 4 077 against 3 674, the polling firmware 747 against 740. These are different sessions, so the mode's own cost is not isolated.

### 5.3 Held on 1.17.0 against held on 1.17.1, whole runs

From `tables.tsv` and `analysis.txt`, "B"; N = 5 per version, one session.

| Row | 1.17.0 s (µs/cell) | 1.17.1 s (µs/cell) | Ratio of medians | Paired 1.17.1 / 1.17.0, median [range] | 1.17.1 faster | Outputs |
|---|---|---|---|---|---|---|
| spike | 7.43 (148.6) | 7.50 (150.0) | 1.009 | 0.960 [0.865-1.054] | 3/5 | identical, whole `events.jsonl` |
| feedback | 7.25 (145.0) | 7.27 (145.4) | 1.003 | 1.003 [0.866-1.119] | 2/5 | identical |
| nrf-feedback | 7.68 (153.6) | 7.01 (140.2) | 0.913 | 0.935 [0.815-1.045] | 3/5 | identical |
| adc, 1 reconnect per run | 16.07 (535.7) | 16.19 (539.7) | 1.007 | 1.036 [0.956-1.179] | 1/5 | identical |
| E1 ok-cold | 6.65 (554.2) | 6.36 (530.0) | 0.956 | 0.952 [0.876-1.019] | 3/5 | identical |
| E3 step | 17.20 (3 822.2) | 16.19 (3 597.8) | 0.941 | 0.924 [0.835-0.981] | **5/5** | **differ in all four files** (cause 3); each equals its own version's golden |
| polling firmware | 25.23 (504.6) | 21.62 (432.4) | 0.857 | 0.863 [0.805-0.897] | **5/5** | identical |

- **Goldens and drives.** Each version's outputs equal that version's golden: 24e59b3 for 1.17.0, 3afeca8 for 1.17.1. `perf_ab.sh`'s only FAILs in this session are E3 step's version comparisons (`B.out`). Every run took t_end / 10 µs grants.
- **CPU,** ratio of medians 1.17.1 / 1.17.0: 0.905 (the polling firmware) to 1.091 (adc) and 1.089 (the spike).
- **Against the measurement.** It could compare held runs only over their edge-free first 49 ms, where only the polling firmware's 0.77x was resolved (its section 5.3). Over whole runs, only the polling firmware's 0.86x and E3 step's 0.94x are resolved, and E3 step's results differ.

### 5.4 bb's defaults on both versions

Lookahead on, `run-for` under `auto`. From `tables.tsv` and `analysis.txt`, "C"; N = 5 per version, one session.

| Row (grants, equal on both) | 1.17.0 sim s | 1.17.1 sim s | Ratio of medians | Paired, median [range] | 1.17.1 faster | Outputs |
|---|---|---|---|---|---|---|
| spike (50) | 0.58 | 0.72 | 1.241 | 1.143 [0.889-1.339] | 1/5 | identical, whole `events.jsonl` |
| feedback (117) | 0.77 | 0.93 | 1.208 | 1.107 [0.896-1.426] | 1/5 | identical |
| adc (1 209) | 1.84 | 1.84 | 1.000 | 1.059 [0.714-1.129] | 2/5 | identical |
| E1 ok-cold (71) | 1.84 | 1.90 | 1.033 | 1.028 [0.826-1.193] | 1/5 | identical |
| E3 typ (433) | 6.65 | 6.31 | 0.949 | 0.934 [0.800-1.003] | 4/5 | `nets.vcd`, `events.jsonl` and the non-grant records differ (cause 3); `nets.csv` identical |

- **Grant records.** "Identical" includes the whole `events.jsonl`, so the grant records match across versions on four rows. Inference from those records: the lookahead promises are the same on both versions.
- **None resolved.** No difference is resolved. The runs are short, 0.56-7.20 s of simulation, so bb's 0.01 s reporting step is 0.1-1.8 % of a run.
- **CPU,** ratio of medians 1.17.1 / 1.17.0: adc 1.165, E1 1.227, feedback 1.195, the spike 1.137, E3 typ 1.030.
- **Engine startup,** 1.17.1 / 1.17.0, paired over every counted round of B and C: 1.17.1 slower in 37 of 60, median 1.081 [0.731-1.635]. Not resolved (recomputed from the `perf-ab: run` lines of `B/*.perf.log` and `C/*.perf.log`).

## 6. What an adoption would still need

These are facts from the runs and files above, not a decision.

- **An ADR.** AGENTS.md ("Rules") says a Renode upgrade needs an ADR and must pass `make lookahead-inert`, `make lookahead-equiv`, `make adc-equiv` and the gate firmware in `engines/cpu-renode/tests/lookahead.rs`. For the held drive it adds the held engine tests in `cargo-test`, `make held-equiv-test`, `make ec-reconnect`'s held legs and `make held-equiv`, with their `renode.log` check. On 1.17.1 with the patch, every one of these passed in the trial (sections 4.4, 4.5). The held drive on 1.17.1 then depends on Renode's `SynchronizedTimers` mode. This rests on the source (1.17.1 `GPIOPort.cs:236-256`, read) and on the measurement's held failures on 1.17.1 without the mode (its section 4.3, main's bb); the trial's own `off` control was not run. ADR-003 Amendment 13 does not list this dependency.
- **The spec.**
  - `options.renode_emulation_mode` is not in `spec/project.md` section 6 (`bb-run/0`).
  - `versions.renode` would change meaning, from the pin to the release that ran.
  - AGENTS.md: no change to `spec/` without an ADR.
- **The pin.** These hold 1.17.0 today:
  - `platforms::RENODE_VERSION`;
  - `scripts/setup.sh` (`RENODE_VERSION="1.17.0"`), which `.github/actions/bb-setup` reads to cache the Renode tarball;
  - the `~/.local/bin/renode` link;
  - 22 `bb.lock` files (`engine_version = "1.17.0"`), which `bb run` compares for drift (design section 1, read). Moving the pin means `make locks` and a reviewed diff (AGENTS.md).
- **The reconnect.**
  - Option B still reflects on three private members: `state`, `disposeCancelationTokenSource` and `StartConnection`. That is the kind of dependency that broke at 1.17.1 (cause 1).
  - Option C (no reconnect from 1.17.1 on) would need the long-connection run that was not made: one connection on 1.17.1 past 524 000 messages, with its 1.17.0 negative control. The stack-leak fix is still read from source only.
  - C would also leave `ec-reconnect`, `ec-exposure`, the pool's pre-warm check and the reconnect tests to be branched (design section 5).
- **The results.**
  - 31 golden directories change (section 4.6). AGENTS.md: "a change to an equivalence reference is a change to results and needs a reason".
  - Not regenerated or checked on 1.17.1, though they derive from the changed runs (review finding 4):
    - `site/public/plots` (`make docs-plots-check`: E2 s50, s50-none, sag and rec, and E3 typ and step, are drawn there);
    - `examples/dial-me-spinner/asserts/e2` (`scripts/dms_asserts.py`, checked by `make assert-gate`);
    - `scripts/ngspice_stall.sh`'s fixed instants (77.43 ms, the `--for` run, the 502.47 ms negative control; its board runs `homing_step.elf`).
  - E2's later shifts (34.25 µs and 8.375 µs) were not explained by a run (section 4.6 gives an inference). In E3 only four early records move (five in park, the fifth a UART log line at 2.95 s; the measurement reads MOT_NSLEEP's move as the boot shift). Why E3 step's motor nets then differ by up to 108.2 mV in 8 samples at 37.78 ms was not traced; park's brake-line move of 0.125 µs at 2.95 s was not traced either.
  - Every assertion's outcome is the same on both versions in the 31 reference pairs; a few values change by nanoseconds or microvolts (section 4.6).
- **The pool.**
  - On 1.17.1 the pool pre-warms and leases with option B. In `make pool-equiv` every pooled run was leased, 82 by one process, and equal to its fresh run. Its only failures were the old goldens. It was not re-run against the 1.17.1 goldens; inference: it would pass.
  - `Clear` resets the mode, and each lease sets it again (`emulation_mode_is_set_and_cleared` on both versions; `manager.rs:938` at 39511ae, `:931` at e3d9d47, read).
- **Gates not run on 1.17.1:**
  - `make gdb` (the full gate), `make stop-view-test`, `make inspect-test`;
  - `make plugin-scope` (it passed on 1.17.1 in the measurement; the patch adds no plugin source);
  - the full `make dms-w1`, `make dms-w2`, `make dms-e1-system` (its cross-check needs `DMS_REPO`), `make pi-glue`, `make pi-idd` and `make bench-gate`;
  - `make assert-gate`, `make bb-test-gate`, `make docs-plots-check`, `make ngspice-stall`;
  - `make nightly` as a whole, including `nightly-fresh` (`make test POOL=0`);
  - the other CI PR-tier gates (`.github/workflows/ci.yml`): `make spike-verify-every`, `make partition`, `make feedback-open`, `make feedback-determinism`, and `make vcd-check` with `make demo` (`golden-update` rewrote the partition hashes unchanged, from one run each);
  - `make held-perf` and `make cost-table`;
  - the other targets of the Makefile's `MEASURE_TARGETS` (the measurement lock): the gates `make perf`, `make lookahead-perf`, `make lookahead-startup`, `make startup-perf`, `make pool-perf`, `make jit-profile-stress` (.NET 10's JIT profiles), `make bench-perf`, `make dms-home-g0` and `make pi-oe-cost`, and the report-only targets, among them `make nrf-costs`, `make pi-idd-cost`, `make bb-test-cost` and the `cost-table-*` targets;
  - `make dms-home-project` (its `project-step` and `project-typ` goldens changed; its project-route comparison and `--seed 2` negative control), `make lattice-check`, `make adc-determinism`, `make registry-gate` and `make vscode-test`;
  - `make baseline` on the baseline host, for the gate budgets.
- **The measurement's open points of its section 4.5:**
  - *bb on 1.17.1 in `SynchronizedTimers`*: closed on 1.17.1 by the gates of sections 4.3-4.5. Still open on 1.17.0 with the mode: only `make test`'s goldens were checked there (section 4.2). The nightly tier's goldens and `make lookahead-inert lookahead-equiv adc-equiv` were not run there (section 3.1).
  - *The `run-for` half of cause 2* (verify after the brown-out's reset and after a PPI pin change): closed. `nrf_bor_hold_and_release`, `nrf_bor_failed_reset_is_discarded` and `nrf_ppi_hop_is_deterministic_and_equivalent` pass on 1.17.1. So do W2 old's checks in `dms-w2-test` and W2's runs in `make held-equiv`.
  - *The deferral's reason in this mode* (an event sent nested in a request): exercised by the W2 brown-out, the PPI tests and the UARTE boards (E2, E3, W1, W2), with no hang and no I/O timeout. Whether any pin change was sent nested in a bb request or a hold answer was not traced.
  - *Pool resets of the mode*: closed. `Clear` resets it (the console test on both versions), and `make pool-equiv`'s leased runs equal their fresh runs.
  - *Inputs from the host world* (a button, a terminal, a connector), which this mode applies at once on the caller's thread: still open. bb's boards use none (the measurement, read). `lookahead.rs`'s PTY test passes on 1.17.1.
  - *Whether later Renode versions keep this behaviour*: still open.
- **Also open:**
  - The mode's own cost: on 1.17.1, `run-for` with the mode against `BB_RENODE_EMULATION_MODE=off`; on 1.17.0, the mode forced against the default.
  - The `off` control on 1.17.1, which would show that the mode is what fixes cause 2's held failures in bb.
  - Whether the Python model tests should set the mode on 1.17.1. They pass without it (`adc-model`, `nrf-saadc-model`, `nrf-power-model`, `nrf-pwm-model`, `dms-wfw-test`).
  - A Renode without `Renode.deps.json` beside its launcher gets 1.17.0's behaviour, with a warning (read: `version.rs`). Inference, not run: a 1.17.1 install laid out that way, for example a source build, would fail as in the measurement.
- **Not the upgrade's, but in its way:** the `console.rs` race (section 4.4) can fail `make test`. On 1.17.1 it ran within four `cargo test` runs of the workspace: it failed in one (the committed-goldens loop, s3, load 1.08 before) and passed in the other three (s4, s4f, the `--no-fail-fast` run). It passed in the three 1.17.0 runs of `make test`'s steps (s1, s1r, s2), in the implement stage's runs on both versions (`$T/implement/cargo-test-1170.log`, `console-117{0,1}.log`), and in 30 of 30 runs alone on idle 1.17.1. Run alone under 8 busy loops, it failed 16 of 30 times on 1.17.1 and 19 of 30 on 1.17.0.

## 7. Caveats and what was not run

- **Host.** It is not the baseline host, and its run-to-run spread is large. For example, the polling firmware's `run-for` ran 27.12-45.09 s within session A2 (`analysis.txt`). Only differences that 9 of 10, or 5 of 5, paired rounds agree on are called resolved.
- **The gates are N = 1,** and their times are not measurements (section 4.1). Several ran at a 1-minute load of 6-15 left by the run before (`meta.txt`).
- **The E3 rows** (step in B, typ in C) compare runs with different results. Their version ratios mix a change of cost with the boot-path change.
- **adc's figures in A and B include one reconnect** on both sides; the measurement's had none (section 5.1).
- **The 1.17.0 byte comparison with main's bb** covers one run, E1 ok-cold (section 4.2). The other planned runs are covered only by their goldens. Their reconnect counts are covered in part: `ec-reconnect`'s six counts equal main's bb's (`$R/gates/r1170/make-test.log`), but `make held-equiv`'s counts (for example E3 step at K = 100, 21 reconnects) were compared only between this bb on 1.17.0 and on 1.17.1, not with main's bb, which ran no `make held-equiv` under `$R`.
- **The 68 `run.json` files of the 1.17.0 mode loop** were not re-read here (section 4.2).
- **The SEVONPEND control is degenerate** (section 4.6). The cause of E2's later, larger shifts is not established by a run, nor why E3 step's motor nets differ in 8 samples at 37.78 ms; park's brake-line move of 0.125 µs at 2.95 s was not traced either.
- **Corrections to the earlier stages' accounts,** each re-checked against the raw files:
  - The gates stage read its SEVONPEND control as showing that "the whole version difference follows SEVONPEND" for the seven boards, including E2's 34.25 µs. The cleared images stop at the boot WFE on both versions, so the control does not show that (section 4.6).
  - The gates stage gave every directory except E3 step, W1 cosim and E2 sag and rec "at most 0.61 mV". E3 project-step reaches 6.15 mV (`step5/summary.tsv`), and E2 sag and rec also differ by 15.3 mV on VLED.
  - The first differing record of `pi-glue` and `dms-e1-system` is a position-wise pair (`step5/first-diffs.md`). The records that move are `U10.#run`'s first fall and `U10.P0.06#oe` (section 4.6), as the measurement said; `U10.P1.04#oe` stays at 120 µs.
- **Not run:** the gates listed in section 6, the long-connection run, the `off` control, the planned runs listed in section 3.1 (among them the `run-for` cost of 1.17.0 against 1.17.1 and the mode's own cost), a `DOTNET_gcServer=0` A/B, and anything needing `DMS_REPO`.
- **Earlier versions of this report** (commits 984ebfd and 092caf3 on the trial branch) were each checked against `$T`. This version carries both checks' corrections (scripts in `$T/fix/` and `$T/fix/recheck/`).

## 8. Files

**Committed on the branch `p2/r1171-trial`, pushed as `research/renode-1.17.1-trial`:**
- the patch (39511ae), the test fix (24e59b3) and the 1.17.1 goldens (3afeca8);
- the merge of the measurement report (5251782);
- this file, and one status line under item 12 of [unified-engine.md](unified-engine.md) section 8.

**Not committed.** Kept on the trial host under `$T` = `/tmp/claude-0/s/915500767492/scratchpad/r1171t`, a scratch directory that a reboot or a cleanup can clear:

- `design/design.md`: the design (section 3.1).
- `implement/`:
  - the build, fmt and clippy logs;
  - `cargo-test-1170.log`, `console-117{0,1}.log`, `engine-smoke-1171.log`, `pool-1171.log`;
  - `e1/`, the E1 ok-cold runs of main's bb and the trial's bb on 1.17.0 and of the trial's on 1.17.1;
  - `commit-msg.txt`.
- `gates/`:
  - `bin/` (`run_gate.sh`, `steps_body.sh`, `steps_loop.sh`, `targets_seq.sh`, `tmake`, `cargo-nff`, `sampler.sh`, `console_repeat.sh`, `console_loaded.sh`, `renode_drive_test.sh`, `first_diff.py`, `step5.sh`, `cmp_runs.py`);
  - `fix-{clippy,fmt}.log`, `fix-commit-msg.txt` and `s4-commit-msg.txt`;
  - one directory per gate run, each with `meta.txt`, `run.log` and `renode-procs.txt`:
    - `s1-*` and `s1r-*`: the 1.17.0 controls;
    - `s2-*`: 1.17.0 with the mode;
    - `s3-*`: 1.17.1, committed goldens;
    - `s3-cargo-nff-1171`: `cargo test --no-fail-fast`;
    - `s3-console-*`: the race;
    - `s3t-1171-*` and `s3x-1171-dms-wfw-test`: the other gates;
    - `s4u-1171-*`: the golden updates, with their outputs in `s4u-1171-out`;
    - `s4-*` and `s4f-*`: 1.17.1, 1.17.1 goldens;
    - `s4g-1171-*`: the full gates;
    - `s4n-nosev-both` with `nosev/`: the SEVONPEND control, its patched images and runs;
    - `fix-renode-drive-117{0,1}`: the test fix's runs;
  - `step-table.tsv`, `s4-goldens.diff`, `s4-goldens.stat`, and `step5/` (`summary.tsv`, `first-diffs.md`, `old-goldens/`).
- `timing/`:
  - `A1/`, `A2/`, `B/`, `C/`: per row, the runs, `*.perf.log`, `session.log`, `renode-procs.txt`, the cache lists;
  - `A1.out`, `A2.out`, `B.out`, `C.out`, `analysis.txt`, `analysis.json`, `tables.tsv`;
  - `bin/` (`session.sh`, `analyse.py`, `tables.py`, `sampler.py`, `rows.txt`, `rows-test.txt`);
  - `smoke/` and `smoke-{A,B,C}.out`, a script check only;
  - `feas/`, two 20 ms held spike runs (a feasibility pair).
- `report/`: the report stage's `make docs-sync` logs.
- `verify/`: the verifiers' scripts (`numbers/`, `claims/`).
- `fix/`: the verification-fix stage's scripts (`pairs.sh`, `moved.py`, `csvwin.py`), its `make docs-sync` log and `commit-msg.txt`; `fix/recheck/`: the recheck's script (`rows.py`, the samples of two `nets.csv` files that differ by more than a threshold in a time window) and its `make docs-sync` log.

The measurement's raw data is under `$R` (the measurement's section 9). The trial committed only on its branch. Outside the worktree it wrote only `$T`, its build and scratch directories (`~/.cache/bb-target-wt-r1171t`, `~/.cache/bb-wt-r1171t`) and bb's caches under `~/.cache/bb` (the stages' accounts). The Renode pin, `scripts/setup.sh`, `~/.local/bin/renode` and `~/.local/bin/bb` are unchanged.
