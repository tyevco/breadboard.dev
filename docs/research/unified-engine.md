# Analog-side rollback and a unified CPU/analog engine for Breadboard: research report

Date: 2026-12-17. This report is research done before any decision. It informs and does not decide. Where it recommends something, the text says "Recommendation" and gives the reason.

**How the evidence was gathered.** Neither ngspice nor Renode is installed in the research container, so nothing was run against them. The findings come from reading source and documentation in these trees:

- the repository (`repo`, at commit 5942ce8);
- ngspice 42 (`ngspice-42`);
- Renode 1.17.0 (`renode`) and its Infrastructure submodule at 066a7f1 (`renode-infra`);
- tlib at 167decf9 (`tlib`);
- the Renode 1.17.1 source tarball (`renode-1.17.1`);
- Xyce HEAD (`Xyce`).

**Conventions.** "est." marks an estimate and "inference" marks a conclusion drawn from code that no run has tested. Stream ids (A1, B6, X12 and so on) point to the research streams' findings. Section 7 lists every finding that a verifier corrected.

I checked four counts in the repository for this report: `tests/golden` has 17 directories, 54 `.sha256` files, 60 files in all, and 206 hash lines.

---

## 1. Summary

1. **Your scheme is the standard one, at one solver step deep.** The analog side speculates with the CPU's outputs held. The CPU never rolls back and stops at its first output edge. The analog side then rolls back and re-solves. Verilog-AMS (LRM 2.4 §8.4.5-8.4.7) synchronizes this way, as do ngspice 42's own `d_cosim` with `cm_irreversible`, Xyce's `provisionalStep` and SpiceBind. Co-simulation theory has the same structure: Broman et al. 2013, Algorithm 3. No precedent was found for the multi-step, cross-process version Breadboard would need while Renode stays a separate process.
2. **With Renode kept, it can in principle reproduce today's one-cell references byte for byte.** It needs four things that do not exist yet:
   - (a) A Renode hold at the sync point `ceil_L(t_e)`, taken before that sync point's queued inputs run. A Breadboard plugin on Renode's public `SyncHook` looks feasible from source, but it is unbuilt.
   - (b) A bit-exact ngspice restore to the solver state at `floor_L(t_e)`, not at `t_e` itself. Stock libngspice can only veto one step; `snsave`/`snload` cannot be used here. This needs a patched libngspice (est. 300-500 lines of C) or a separate single-threaded worker process that `fork()`s.
   - (c) A kernel commit horizon for every output and every error.
   - (d) An Architecture Decision Record (ADR) that supersedes ADR-002's and ADR-003's rejection of rollback and amends invariants 1 and 3 of `spec/time-grant.md`.
3. **What it buys is narrow.** It removes only the one-cell grants where an awake CPU sits in a feedback loop without a promise, and only when its edges into the analog side are sparse. The ceilings are Amdahl bounds, est.: `examples/adc` about 1.6-2x; nrf-saadc at most 1.45x, and a poor fit, because every `#smp` toggle rolls back; nrf_duty at most about 3x. It gives nothing on one-cell reference runs, which dominate verification time. It gives about nothing on analog-bound boards (E1, E2, E3 step). It loses on PWM-rate couplings (E3 step) unless it falls back to lockstep.
4. **Today's large costs are elsewhere.**
   - Renode's fixed cost per `RUN_FOR` dominates one-cell references: 0.8-0.9 ms per grant, measured on E3 (repo `docs/adr/014-multi-producer-quiet-grants.md:372-404`).
   - ngspice's own solve dominates analog-bound boards: E1's deck alone takes about 1.9 s, against 1.87 s for the whole co-simulation (repo `README.md:735-738`).
5. **An own in-process CPU emulator is the option that moves every ceiling.**
   - It gives a cheap, exact early stop, and it makes one-cell lockstep cheap: est. 10-45 µs per cell, against 0.27-0.9 ms today.
   - References would get est. 3-24x faster.
   - Once the CPU is in process, rollback on either side adds only a few percent, and CPU-side rollback is the cheaper side.
   - The price: est. 8-14 person-months for the nRF52840 alone, plus a re-baseline of all 206 golden hash lines.
6. **The other options.** An own analog solver pays only if ngspice's cost per solver point, rather than the lattice's forced points, dominates the analog-bound boards; this is unmeasured. The CPU inside ngspice (`d_cosim`) and Xyce look dominated; Xyce is GPLv3 and about 2x slower on one benchmark. CPU rollback while keeping Renode is not viable.
7. **New since the streams started: Renode 1.17.1** (2026-11-23). It adds an in-process transport (librenode) and defers GPIO callbacks to sync points. Both change the mechanics a hold would rely on. It still has no run-until-event command.
8. **Recommendation: measure, then run two cheap spikes, before writing any ADR.**
   - Measure: a per-engine profile; the window-ending edge densities, computed from existing references; the share of solver points that the lattice forces.
   - Spike 1: is a held-sync reference drive byte-identical to today's references?
   - Spike 2: is an ngspice restore bit-identical, using a fork worker as the oracle?
   - Reason: these results decide whether (b) is worth building at all, and each keeps its value whatever is chosen later.

---

## 2. The question and today's architecture

### 2.1 The question

The question is whether to build the CPU emulator and the analog solver into one engine that drives both, and in particular whether to use scheme (b), analog-side speculation with rollback. The alternatives under study:

- CPU-side rollback;
- the CPU inside ngspice as an XSPICE code model;
- an own Cortex-M emulator coupled to in-process ngspice by exact events;
- an own analog solver;
- Xyce;
- the status quo with incremental improvements.

### 2.2 The protocol today

**The kernel is a conservative global lockstep.** Every engine is advanced to the same grant `g`, and no engine's time passes it (repo `spec/time-grant.md:190` invariant 1, `:207` invariant 3; repo `AGENTS.md` "The three invariants"). Every grant boundary lies on a lattice `L` of 10 µs. MCU inputs apply at `ceil_L(edge_time)`. Every speed-up is gated by byte-identical `nets.csv`, `nets.vcd` and non-grant records against the one-cell reference (repo `docs/adr/003-cosim-speedup.md:588-632`).

**Rollback has been rejected twice already.**

- ADR-002: "Optimistic (Time Warp) with rollback: ngspice and Renode cannot cheaply snapshot and roll back. Rejected." (repo `docs/adr/002-time-grant-protocol.md:200-201`)
- ADR-003: "no rollback" (repo `docs/adr/003-cosim-speedup.md:154-160`); and "Already rejected in ADR-002; neither engine snapshots cheaply" (`:750`).

**The Engine trait has no undo.** It has 5 required methods and a set of defaulted ones, but no checkpoint, restore or rewind (repo `bbcore/src/engine.rs:73-281`).

- Only ngspice, the device engine and the bench engine can stop early: repo `engines/analog-ngspice/src/lib.rs:2655`, repo `bbdev/src/engine.rs:440`, repo `bbbench/src/engine.rs:405`.
- Renode keeps the default `can_stop_early = false` (repo `bbcore/src/engine.rs:257`), because External Control (EC), Renode's socket API, has no run-until-event command (repo `docs/adr/003-cosim-speedup.md:406-408`).
- Only `RenodeEngine` declares a grant lattice (repo `engines/cpu-renode/src/lib.rs:3543`). ngspice's lattice is copied from `--renode-quantum` (repo `cli/src/main.rs:1535-1536`).

**Today's one-sided speculation is the quiet grant.** A sleeping CPU promises quiet outputs (`quiet_until`). The analog producer runs first and stops early at `ceil_L(t_x)`, the lattice point after the first change the CPU reads. A broken promise fails the run (`PromiseBroken`) (repo `spec/time-grant.md:86-132, 228-345`).

**The documented gap is (b)'s target.** A CPU that is awake and has edges both into and out of the analog engine stays at one-cell grants. The repository records the fix as a "sample horizon" promise, a Phase 3 candidate (repo `docs/adr/014-multi-producer-quiet-grants.md:60-64, 309-315`; repo `docs/phase2-plan.md:329, 934`).

### 2.3 What the CPU/analog boundary costs in mechanisms

Almost every mechanism below exists because Renode is a separate .NET process with a fixed EC command set and timing at sync-slice granularity, and ngspice is a process-global library whose transient analysis runs on its own thread (stream A). Sizes are stream A's counts of non-blank, non-test lines.

| Mechanism | Why it exists | Size | Gates |
| --- | --- | --- | --- |
| Grant lattice, `ceil_L` input rule, +1 fs stamp rule, carried edges | Renode sees inputs only at sync points and stamps GPIO events with master time (renode `src/Renode/Network/ExternalControl/GPIOPort.cs:97`; renode-infra `Main/Time/MasterTimeSource.cs:60-75`) | kernel about 60; part of `advance_inner` (repo `engines/cpu-renode/src/lib.rs:4104-4394`, 290 lines, of which the lattice-specific share is a fraction) and about 160 for input application | lattice-check, partition, determinism, golden |
| ngspice `TMAX = L`, step clamp, breakpoint release, lattice snap | Makes the step sequence independent of the grant partition (repo `docs/adr/003-cosim-speedup.md:249-262`; ADR-015 Amendment 4) | about 100 plus the release (repo `engines/analog-ngspice/src/lib.rs:914-990, 1356-1385`) | partition, ngspice-stall (nightly) |
| CPU lookahead: `quiet_until`, the reflection plugin, the promise audit, the query back-off | No run-until in EC; the promise is inferred from Renode internals (renode-infra `Cores/Arm-M/NVIC.cs:2743`, `Main/Time/TimeSourceBase.cs:810`) | `bb_lookahead.cs` 307 C#; about 260-270 Rust in the engine; about 290 in the kernel | lookahead-inert, -equiv, -perf, -startup; feedback*; nrf-feedback |
| Sampled inputs, ADC pushes, timed host ports | Renode's ADC reads only at sync points | about 520 C# of ADC host ports and stats (corrected from about 760, A8), plus Rust batching | adc*, nrf-saadc-model, dms-vsense |
| EC client, reverse connection, reconnect every 100 000 messages | Separate process; Renode's receive thread leaks stack per message (renode `ExternalControlSocket.cs:270-272`) | `ec.rs` 235, `protocol.rs` 513, `console.rs` 267, reconnect 118 | ec-reconnect (37.0 s in `make test`), ec-long, ec-exposure |
| Warm pool, JIT startup profile | Fresh Renode took 2.93-3.44 s before ADR-004 (repo `docs/adr/004-startup-time.md:84-137`) | `manager.rs` 954, `pool.rs` 244, `cli/src/pool.rs` 343, JIT 141 | pool-equiv, pool-perf, startup-perf, jit-profile-stress |
| GDB proxy | Renode's stub exposes time control (repo `engines/cpu-renode/src/gdb.rs:1-70`) | 1,291 | gdb-test (36.8 s), gdb |
| Observability workarounds: state outputs, PWM ring, `PIN_CNF` file hook | Out of process; the WFI-entry hook runs late (repo `engines/cpu-renode/platforms/bb_nrf52_state.cs:13-62`) | `bb_nrf52_state.cs` 454; about 590 Rust of polls (repo `engines/cpu-renode/src/lib.rs:2658-3259`) | nrf-pwm-model, pi-idd |
| Verify cross-check | Renode is a black box | about 83 | spike-verify-every |

Totals, from stream A's estimates:

- Rust: about 7,900 lines in the Renode engine crate, of which about 4,500 is out-of-process plumbing; about 1,730 in `bbcore/src/scheduler.rs`; about 900 of the 2,755 lines in `engines/analog-ngspice/src/lib.rs` are coupling.
- C#: 5,368 lines in all (E4 correction): 3,690 of nRF52840 peripheral models, 307 lookahead, 1,371 STM32 models. Any option needs the peripheral models, so they would be ported, not removed. About 1,300-1,500 lines are coupling-specific.
- Tests and gate firmware: about 10,000 lines of Rust tests and about 1,380 lines of C gate firmware tied to the coupling.
- Design record: about 7,200 lines of ADRs plus `spec/time-grant.md` (620).
- About 30 make targets exist for these mechanisms.

### 2.4 What the boundary costs in measured time

**Measured runs** (repo `README.md:693-716` cost table; repo `docs/adr/013-project-run-modes.md:495-499`; repo `docs/adr/009-pi-fidelity.md:1414-1430`; repo `docs/adr/014-multi-producer-quiet-grants.md:372-404, 550`).

The fixed per-grant overhead and its share are stream P's estimates: (one-cell time minus defaults time) divided by the grant difference. They are not measurements.

| Board | One-cell: grants, simulation | Defaults: grants, simulation | Fixed overhead per grant (est.) | Share of defaults time (est.) |
| --- | --- | --- | --- | --- |
| spike | 50 000, 23.52 s | 50, 0.81 s | 0.455 ms | 2.8 % |
| feedback | 50 000, 24.74 s | 117, 1.19 s | 0.472 ms | 4.6 % |
| feedback-open | 50 000, 24.36 s | 50, 0.56 s | 0.476 ms | 4.3 % |
| adc | 30 000, 11.50 s | 1 209, 1.11 s | 0.361 ms | 39 % |
| nrf-feedback | 50 000, 13.93 s | 120, 0.52 s | 0.269 ms | 6.2 % |
| E1 ok-cold | 12 000, 6.83 s | 71, 1.87 s | 0.416 ms | 1.6 % |
| nrf-saadc | 3 000, 1.55 s | 209, 0.30 s | 0.448 ms | 31 % |
| E2 s50 | 65 000, 39.51 s | 732, 12.85 s | 0.415 ms | 2.4 % |
| E3 typ | 270 000, 222.89 s | 433, 6.91 s | 0.80 ms (loaded host) | 5 % |
| E1 on the system | 12 000, 20.71 s | 71, 4.89 s | about 1.3 ms (loaded) | 1.9 % |
| nrf_duty (nrf-idd) | 5 000 per 50 ms | 1 774, 0.74 s per 50 ms | 0.27-0.29 ms (nRF) | about 65-70 % (corrected from 95 %) |
| E3 step | 4 500 grants | 3 694 grants | — | — |

**What one grant costs.** The Phase 0 profile of a one-cell grant (repo `docs/adr/003-cosim-speedup.md:72-90`):

- Renode `RUN_FOR`: 275 µs, 59 %. It costs 341 µs for 10 µs and 350 µs for 1 ns.
- The GET_TIME/GET_STATE cross-checks: 69 + 65 µs. Since ADR-003 D1 they run only on grants with an edge or an input.
- ngspice: 44 µs, of which 33 µs are condvar handoffs.
- Kernel: 8.8 µs.
- On the nRF52840 a one-cell grant costs 0.287 ms and a 10 ms grant 4.91 ms (repo `docs/adr/008-nrf52840-target.md:969-973`).
- On E3, ADR-014 measured "about 0.8-0.9 ms per grant of Renode's fixed `RUN_FOR` cost". The model change alone gained 1.11x: "ngspice's quiet deck was never the cost".

**Where the fixed cost comes from: both IPC and Renode-internal thread churn** (X8; this resolves a contradiction between streams). `Emulation.RunFor` is `InnerStartAll`, then `MasterTimeSource.RunFor`, then `PauseAll` (renode-infra `Main/Core/Emulation.cs:143-152`). `BaseCPU` creates a new CPU thread on every start and joins it on every pause (renode-infra `Peripherals/CPU/BaseCPU.cs:464-506, 998-1014`). A plain request round trip costs about 65 µs (ADR-003). So hosting Renode in process would keep the thread churn; only an own emulator, or a drive that never pauses Renode, removes it.

**Renode's in-process floor.** `AdvanceImmediately` cut a 500 ms `RUN_FOR` from 563 ms to 74 ms (repo `docs/adr/003-cosim-speedup.md:126-129, 166-168`). So sleeping firmware costs roughly 0.15-0.5 s of wall time per simulated second (P3 correction).

**Three cost classes:**

- **(a) One-cell references.** They dominate verification. A homing reference is about 4.5 min, against under half a minute at the defaults (repo `AGENTS.md`, `dms-home` row). In the nightly tier, `dms-home` takes 293-309 s and `dms-vsense` 612-636 s (repo `AGENTS.md`, "H6: the tiers, measured").
- **(b) Awake-CPU feedback boards:** adc, nrf-saadc, nrf_duty (34 one-cell grants per wake, repo `docs/adr/009-pi-fidelity.md:1417`), and the polling firmware `feedback_poll.elf`, which gets no lookahead gain at all (repo `AGENTS.md:75`).
- **(c) Analog-bound boards:**
  - E1: its deck alone takes about 1.9 s (repo `README.md:735-738`), about 156 µs of solver time per 10 µs cell (inference).
  - E2: ngspice steps the whole 132-instance scope at `TMAX` = 10 µs "whatever the grants are" (repo `README.md:752-754`).
  - E3 step: 0.25-0.5 s per simulated ms (repo `README.md:771`), about 60 solver points per PWM edge (repo `docs/adr/008-nrf52840-target.md:2522-2524`).

**Startup.** A fresh start takes 1.3-2.2 s, a pooled start 0.05-0.39 s (repo `README.md:694-715`). The pool already captures most of what an in-process engine would save here.

---

## 3. What the engines can and cannot do

### 3.1 ngspice 42

**The sync callback (B1, B2).** `GetSyncData` is called at two places in the transient loop `DCtran`.

- **`loc` 0** runs once per accepted point. It comes after `CKTaccept`, after the dump to the output vectors and after breakpoint handling, and before XSPICE event processing and the rotation of the state ring (ngspice-42 `src/spicelib/analysis/dctran.c:399, 483, 657, 716, 726-729`). The host may overwrite `*delta`, the next step; the return value is ignored. The distribution's library is an XSPICE build, so the compiled `loc`-0 call is the one at `:657`.
- **`loc` 1** runs after every step attempt. Returning 1 when `redostep` is 0 discards the converged candidate point and redoes it with the host's `*delta` (ngspice-42 `dctran.c:1029-1046`; `src/sharedspice.c:2337-2378`). That veto is ngspice's only native rollback, and it reaches back exactly one solver step, before acceptance.
- Caution: the comment in `sharedspice.c:2302-2311` states the veto backwards; the code continues on 0 and redoes on 1.
- Breadboard's callback never returns 1 (repo `engines/analog-ngspice/src/lib.rs:1387-1390`).

**Side effects of the veto (B3, C11).** On the vetoed path `EVTbackup` is skipped, so XSPICE event queues are not backed up. Instances that called `cm_irreversible` have already seen `STEP_PENDING`. `CKTrhsOld` still holds the vetoed solution as the starting point of the redo. Upstream commit c4470db warns: "do not set GetSyncData callback in ngSpice_Init_Sync" (quoted at https://code.launchpad.net/~kicad/+git/ngspice-mirror-sourceforge/+ref/pre-master-34). It is safe only for purely analog decks, which the committed decks are.

**Built-in checkpointing.**

- `snsave`/`snload` (B4) write a transient snapshot to a file. The source calls them "Still very experimental", and they refuse XSPICE A devices and handle only `tran`. They save no device-instance fields and no matrix ordering, and the source marks the event data as not stored with a "FIXME" (ngspice-42 `src/frontend/spiceif.c:1351-1357, 1653-1665, 1752`). `snload` refuses while a circuit is loaded (`:1386-1389`).
- `bg_halt`/`resume` (B5) pause and continue the same run. They cannot go back, and a halt costs at least 10 ms of polling (`sharedspice.c:536-566`).

**Neither is a rollback.**

**Transient state at a `loc`-0 point (B6, X9).** A restore must cover:

- `CKTstates[0..maxOrder+1]`, `CKTrhs`, `CKTrhsOld`, `CKTrhsSpare`;
- `CKTdeltaOld[7]`, `CKTorder`, `CKTdelta`, `CKTsaveDelta`, `CKTbreak`, `CKTmode`, `CKTniState`, and the breakpoint table;
- the sparse matrix's pivot order;
- per-device state outside `CKTstates`: the `break_time` fields of VSRC and ISRC;
- B-source `ddt()` history, which lives in expression-tree data. No committed view uses `ddt()`, but `bbpkg` allows it (repo `bbpkg/src/bexpr.rs:88`).
- XSPICE `g_mif_info` breakpoints;
- the plot vectors;
- on the host side: wave ramps, corners, `new_bkpts`, table cursors, watchdog counters, `read_from`, `hist` and `solver_points` (repo `engines/analog-ngspice/src/lib.rs:570-660, 1681`).

EXTERNAL sources keep no state inside ngspice.

**Restoring inside the parked `loc`-0 callback is consistent** (X9; this settles the dispute between streams B and F). The `loc`-0 sync comes before the `deltaOld` and `CKTstates` rotations. Every per-attempt local (`redostep`, `olddelta`, `xspice_breakpoints_processed`, `save_mode`, `save_order`) is reassigned after it (ngspice-42 `dctran.c:719-757`). `firsttime` is constant 0 after the first point (`:364, 859`). The locals do live on the parked thread's stack, as stream F said, but a `loc`-0 restore does not need them. It must never target `t = 0`.

**Pivot order is persistent state (B8, X10).** `NIiter` reorders on `MODEINITJCT`, on the first `MODEINITTRAN` iteration, and after `E_SINGULAR` (ngspice-42 `src/maths/ni/niiter.c:94-146, 171-232`). `spOrderAndFactor` otherwise reuses the pivots, but partially re-pivots from the first step that fails `RelThreshold` (`src/maths/sparse/spfactor.c:200-260`). KLU is off by default (`src/spicelib/analysis/cktntask.c:143-145`). A restore must therefore copy the ordering or detect any reorder during speculation and refuse. How often reorders happen on the committed decks is unmeasured.

**A stock library cannot do it (B9).** Built with `--disable-debug`, as Debian builds it, the shared library uses `-fvisibility=hidden` (ngspice-42 `configure.ac:461-475`), and its exported API has no snapshot call. In-process rollback means shipping a patched libngspice; `BB_LIBNGSPICE` already allows loading one (repo `engines/analog-ngspice/src/ffi.rs:98-106`).

- Patch size est. 300-500 lines of C (B10).
- State est. about 44 KB for E1, copied in about 2 µs (F7, measured `memcpy`, estimated state size).
- Today `make setup` installs libngspice from apt (repo `scripts/setup.sh:41-44`).

**`fork()` (B11, B12, X11).** It is not usable inside the `bb` process. `fork()` copies only the calling thread, so the child has either the kernel thread or ngspice's `bg_run` solver thread, not both. Renode is spawned with `PR_SET_PDEATHSIG=SIGKILL` (repo `engines/cpu-renode/src/lib.rs:1355-1395`).

In a separate, single-threaded worker that runs `tran` synchronously, a fork at `loc` 0 is an exact snapshot that needs no patch: it copies the pivot order, statics and stack. Costs and caveats:

- Redis measured fork times of 9 ms/GB on bare metal and 23.3 ms/GB on KVM (360 MB in 8.2 ms), but 239-424 ms/GB on old Xen (https://redis.io/docs/latest/operate/oss_and_stack/management/optimization/latency/). WSL2 is unmeasured.
- Transparent huge pages make copy-on-write copy 2 MB pages.
- Debian's build enables OpenMP, but OpenMP regions exist only in BSIM, HiSIM and OSDI loads, so the committed decks start no OpenMP threads (inference).

**Instances (B13).** All state is global; one loaded copy of the library is one simulator. `ngSpice_Init_Sync`'s `ident` exists to tell separately loaded copies apart (ngspice-42 `src/include/ngspice/sharedspice.h:240-347, 369-376`). Several instances need a renamed copy of the `.so` or `dlmopen` (glibc allows 16 namespaces).

**XSPICE's own mixed-mode loop (C1-C6).**

- **Digital speculates, digital rolls back.** Events up to the planned step end are processed first. Hybrids run after the step converges. `EVTaccept` commits, and `EVTbackup` rolls back on rejection (ngspice-42 `dctran.c:663-700, 875-894, 983-1003`). It works because every event call `memcpy`s the instance's state block (`src/xspice/evt/evtload.c:320-372`), which is impractical for a CPU's megabytes.
- **Digital-to-analog edges are exact.** `dac_bridge` sets permanent breakpoints at the edge and at the ramp's end (`src/xspice/icm/digital/dac_bridge/cfunc.mod:249-262, 336-416`).
- **Analog-to-digital crossings are not located.** `adc_bridge` compares only at the accepted point and posts the result after a delay of at least 1 ps (`adc_bridge/cfunc.mod:213-336`). Breadboard today interpolates crossings (repo `engines/analog-ngspice/src/lib.rs:185-196, 1066-1082`).
- **`cm_irreversible` and `STEP_PENDING` are new in 42.** An instance with place 1 is called last, only on a step nobody will reject: it is "fully protected" (`src/xspice/cm/cm.c:735-827`; `src/xspice/evt/evtcall_hybrids.c:62-86`). Only one instance is protected.

**`d_cosim` is scheme (b), one step deep (B14, C7, C8, C12).**

- The analog step is solved with the co-simulator's outputs held. The co-simulator then runs over the step at `STEP_PENDING` and pauses at its first output.
- If that output falls more than `delay` before the step's end, `d_cosim` sets a temporary breakpoint at `vtime + delay/3`. The step is then discarded and re-solved, and the co-simulator is never asked to back up (ngspice-42 `src/xspice/icm/digital/d_cosim/cfunc.mod:1-5, 195-233, 524-577`). Its interface (`src/include/ngspice/cosim.h:15-66`) has no backup entry.
- Its maturity is limited:
  - every output carries a delay of at least 1 ps (default 1 ns);
  - inputs arriving in `(vtime, vtime + delay/3]` after a truncation appear to be dropped;
  - a breakpoint within `CKTminBreak` of another is silently discarded;
  - the Verilator shim's multi-bit input code is wrong (`src/xspice/verilog/verilator_shim.cpp:53, 83`).
- ngspice master added Icarus (ngspice 44) and GHDL (ngspice 45) shims that work the same way (https://raw.githubusercontent.com/imr/ngspice/master/NEWS).

**The installed build.** Ubuntu 24.04 ships `42+ds-3build1`. Debian's 44.2 rules pass `--enable-xspice --enable-klu --enable-openmp --enable-osdi --enable-pss --enable-cider --disable-debug`. Noble's own rules could not be fetched.

### 3.2 Renode 1.17.0, and what 1.17.1 changes

**Renode cannot stop early (D4, A7).**

- `MasterTimeSource.RunFor` loops `while(!isDisposed && period.Ticks > 0)` (renode-infra `Main/Time/MasterTimeSource.cs:60-73`). Only `Dispose` ends it early.
- CPU-level breaks yield only within the current quantum.
- `PauseAndRequestEmulationPause` returns at once during an EC `RunFor`, because `IsStarted` is false (renode-infra `Main/Core/Machine.cs:1129-1137`).
- `Step` free-runs (renode-infra `Peripherals/CPU/BaseCPU.cs:79-120`).
- A `RUN_FOR` that ends off the lattice shifts every later sync point.

The EC command set is `CheckVersion`, `RunFor`, `GetTime`, `GetMachine`, `ADC`, `GPIOPort`, `SystemBus`, `TimeElapsedCallback`, `SPI`, `CANBus` (renode `src/Renode/Network/ExternalControl/ICommand.cs:10-22`), with no run-until. So "stop at the first output edge" can only be "hold at a sync point while a `RUN_FOR` is in flight".

**Hold and stop routes in 1.17.0:**

| Route | Where the CPU stops | Cost | Status |
| --- | --- | --- | --- |
| Withhold the ack of a GPIO event | At the writing instruction, mid-slice | one round trip per edge | The event is sent synchronously from the CPU thread (renode `GPIOPort.cs:95-102`). A nested request from `bb` must set id bit 15, or it queues behind the thread running `RunFor` and deadlocks (X5; renode `ExternalControlSocket.cs:67-92, 342-353`; `Message.cs:38-43`). Off the lattice, and gone in 1.17.1. |
| `TIME_ELAPSED_CALLBACK` "held sync" | every sync point | 150-200 µs per sync point | Measured 2.3-3.4x faster than one-cell `RUN_FOR` lockstep; long grants 7.5-10 s; rejected (repo `docs/adr/003-cosim-speedup.md:744`). Disposed by `bb`'s reconnect, so it must be re-registered (X7; renode `TimeElapsedCallbackCommand.cs:25-34`; `ExternalControlSocket.cs:111-224`). **Byte identity with the `RUN_FOR` references was never measured**: ADR-003 only compared held runs with each other (`:630-636`). |
| A `SyncHook` plugin | any chosen sync point, before that point's due tasks are taken | unmeasured | Public event, invoked inside `lock(delayedActions)` before the due-task snapshot (renode-infra `Main/Time/TimeSourceBase.cs:340, 777, 784-786`). So it can still cancel or add inputs for that point. It dies with the Emulation (`:60-74`), so a pool `Clear` resets it. Unbuilt (X6). |
| `ExecuteInNearestSyncedState` queued from a pin hook | the next sync point after the edge | per edge | Runs at `(k+1)L`, consistent with the +1 fs rule (D8 correction). Runs after that phase's snapshot, so it cannot cancel inputs due at the same instant (D9, X15). |

**Scheduled inputs (D9).** `TimeSourceBase.ExecuteInSyncedState(what, when)` runs an action at the first sync point at or after `when`, which matches `ceil_L` exactly, and `CancelActionToExecuteInSyncedState` cancels it (renode-infra `TimeSourceBase.cs:119, 136`). Due tasks are copied out before any runs, ordered by `When` and then `Id` (`:763-799, 1030-1035`). A delayed action at the hold instant therefore cannot cancel a same-instant input; `SyncHook` can.

**Edge timestamps (D6, E5, E6).** The EC stamp is the master time at the CPU's last progress report. That is at or before the write and in the same cell, and an off-lattice stamp is possible when a sync is driven by a clock limit.

- At 64 MIPS the CPU's reported time moves in 125 ns steps (8 instructions; renode-infra `Main/Time/TimeInterval.cs:134-145`).
- The WFI-entry hook fires only at the next slice start (repo `AGENTS.md`, "Trusting Renode's WFI-entry hook time").

**Snapshots (D1-D3, D15).**

- `Save` serializes the whole Emulation with Migrant to a file path; there is no in-memory API (renode-infra `Main/Core/EmulationManager.cs:214-264`).
- `Load` replaces and disposes the emulation, closing every external, including `bb`'s EC connection (`Main/Core/Emulation.cs:465-486`). It also re-initializes each CPU with a fresh copy of the tlib `.so` and a cold translation cache (`Peripherals/CPU/TranslationCPU.cs:1704-1745`).
- With `bb` attached, `Save` would most likely throw (inference). The causes: the non-transient EC socket, the hook closures, and the lookahead plugin's `FieldInfo` fields.
- `Load` of the spike machine took 1.11-1.20 s in a fresh process (repo `docs/adr/004-startup-time.md:154`). ADR-004 also called tlib serialization "a new determinism surface".

**Determinism (D10).** Determinism rests on serial execution, `AdvanceImmediately`, the seed, MIPS and the sync-point sequence. tlib reuses previously cut translation blocks (TBs), so TB boundaries depend on history (tlib `cpu-exec.c:170-190, 230-247`). A restored run is not shown to be byte-identical.

**Record and replay (D11).** Renode's recorder covers only `HandleTimeDomainEvent`; EC writes bypass it. Its reverse execution is snapshot plus re-execution. Neither gives `bb` a CPU rollback.

**What still pins Renode to 1.17.0** (A5 correction): reflection on the private `RestartConnection` (repo `engines/cpu-renode/src/ec.rs:33, 45-55`), the stack-leak workaround, the WFI timing correction in `bb_nrf52_state.cs`, and the GDB proxy's model of the stub. Retiring the lookahead plugin alone would not unpin Renode.

**Renode 1.17.1** (2026-11-23; nightly `1.17.1+20261217git65fca56da`; X15):

- GPIO state-change callbacks are deferred to the next sync point, and inputs set while CPUs run apply there (renode-1.17.1 `GPIOPort.cs:127-160, 236-256`). This removes the mid-slice GPIO hold, and `Cancel` can no longer revoke a same-sync-point input queued earlier.
- The receive-thread stack overflow is fixed, and "race conditions and logic errors in the Time Framework" are fixed, so results may change.
- .NET 10 is required.
- New: an in-process transport (`renode_connect_in_process` via librenode; renode-1.17.1 `tools/external_control_client/include/renode_api.h:134-173`).
- Still absent: any run-until-event command (nightly `ICommand.cs:17-33`).
- Upgrading needs an ADR, the lookahead gates and probably a re-record of results.

### 3.3 Building blocks for an own CPU emulator

**The firmware corpus (E1-E3).** The repository commits 14 ELFs, all Zephyr v4.5.0 for the nRF52840. All are soft-float ARMv7-M integer Thumb-2, with 75-90 base mnemonics and no VFP or DSP instructions (`readelf -A`, `llvm-objdump`).

- Interrupts used: POWER_CLOCK (0), UARTE0 (2), GPIOTE (6), SAADC (7), TIMER1 (9), RTC1 (17), PWM0 (28), plus SVC, PendSV and the fault handlers. SysTick and RADIO are unused.
- Zephyr enables the MPU (`MPU_CTRL` = 5) and `SEVONPEND`, runs WFI under PRIMASK and WFE with BASEPRI, and uses LDREX/STREX (149 each).
- Errata writes go to NFCT, CCM/AAR and QSPI, so an emulator needs a sink for unmapped writes.
- Renode runs hard-float Zephyr today (repo `docs/adr/008-nrf52840-target.md:160, 282`). Dropping it loses that until FPv4-SP is written.

**Platform code.** Breadboard's C# is 5,368 lines (see 2.3). The stock nRF models it uses come to 2,559 lines, plus `NVIC.cs` (3,253) and `CortexM.cs` (1,543) in renode-infra. Known gaps in the stock models are listed in repo `docs/adr/008-nrf52840-target.md:128-142`.

**Candidate cores:**

| Candidate | Licence | What it gives | Gaps |
| --- | --- | --- | --- |
| tlib (Renode's core) | LGPL-2.1; Renode itself is MIT | Translating ARMv7-M core; `tlib_execute(max_insns)`; `tlib_request_translation_block_interrupt` and `tlib_set_return_request`, callable from a bus-write callback, can stop right after a store (tlib `exports.c:362-412`) | Host supplies NVIC (13 `tlib_nvic_*` functions), bus and time; process-global CPU state (`exports.c:239-256`) |
| Unicorn | GPLv2 | CPU only | No NVIC; incompatible with Apache-2.0 in process (https://www.apache.org/licenses/GPL-compatibility.html) |
| QEMU | GPLv2 | icount determinism | No nRF52 machine; `icount` is 2^N ns per instruction, so 64 MIPS is impossible (shift 4 = 62.5) |
| armagnac 0.3.0 | MIT OR Apache-2.0 | All 255 ARMv7-M encodings | About 8 MIPS interpreter; priorities not enforced; MPU not checked |
| zmu | Apache-2.0 | NVIC, SysTick, FPU | No MPU |
| rigless 0.9.2 | MIT OR Apache-2.0 | ARMv7-M translator with FPU and MPU; an nRF52840 model (CLOCK, POWER, NVMC, GPIO, GPIOTE, PPI, RTC, TIMER, EGU, WDT, RNG, TEMP, SPIM/TWIM, PWM, radio); file snapshots (https://docs.rs/rigless/0.8.0/rigless/) | No SAADC or UARTE listed; first release 2026-09, so about three months old; its lockstep plant engine is closed |
| yaxpeax-arm, gdbstub | 0BSD; MIT OR Apache-2.0 | A decoder; a GDB stub | — |

**Snapshot cost for an own emulator** (measured in the research container, one run, `gcc -O2`): 6.77 µs for the full 256 KB of RAM, 0.044 µs for 5 KB. The images use at most about 5.1 KB of RAM.

**Effort, nRF52840 to parity (E estimates):** about 15-25k lines including tests, about 8-14 person-months. The STM32 boards would add an estimated 2-6 person-months, or those boards are retired.

### 3.4 Building blocks for an own analog solver

**The committed analog surface is small (F1-F3).**

- Element letters used: B, C, D, I, L, R, V, X. The only `.model` type is `d`.
- Expression functions: abs, exp, ln, min, max, tanh, pwl, sin, cos, `time`, `?:` and `&&`.
- Benches add PWL V sources, V-type B tracking supplies and battery R-C ladders (repo `cli/src/elab.rs:2886, 2929-2943, 3019`).
- Decks are hierarchical: `.subckt ... params:` with numparam braces.
- The largest deck has about 195 modified nodal analysis (MNA) unknowns and under 600 nonzeros.

**Linear algebra is cheap but must pivot (F12).** A static-order sparse lower-upper (LU) factorization solves those matrices in about 3 µs, measured. But the benchmark matrix was synthetic and diagonally dominant. Real MNA has zero-diagonal branch rows for V sources, so the elimination order must be constrained or 2x2 pivots used (F3 correction).

**Views are tied to ngspice 42 by spec (F4).** Lint checks expressions against ngspice 42's tables (repo `spec/package.md:780-791`). Every qualification is recorded at `phase0` (repo `bbpkg/src/optsets.rs:9-16`). A new solver means an ADR, requalification and a re-baseline.

**Existing Rust code (F14).**

- sindr 0.3.2 (MIT OR Apache-2.0, released 2026-12-01) is an "Embeddable circuit simulator checked against ngspice". It has Gear-2, trapezoidal and backward-Euler integration, a SPICE-subset parser with B sources, and a `TransientSession` built for pairing with firmware. It has no snapshot, and it is weeks old (https://docs.rs/sindr/0.3.2).
- faer is permissive.
- klu-rs and russell_sparse wrap SuiteSparse, whose KLU is LGPL-2.1+ and UMFPACK GPL-2+.

**Xyce (F10, F11, B17).**

- Licence and build: GPLv3 (Xyce `COPYING`); Trilinos is a build dependency.
- No `pwl()` (Xyce `src/UtilityPKG/ExpressionSrc/ExpressionLexer.l`).
- One-step provisional API: `provisionalStep`, `acceptProvisionalStep`, `rejectProvisionalStep` (Xyce `src/CircuitPKG/N_CIR_MixedSignalSimulator.h:74-76`).
- Restart data is packed into in-memory buffers but restored only at initialization (`src/IOInterfacePKG/N_IO_RestartMgr.C:220-338`; `src/CircuitPKG/N_CIR_Xyce.C:714-715`).
- On the VACASK C6288 benchmark, a 25,380-node PSP103 circuit and not representative of `bb`'s decks: 151.57 s against ngspice's 71.81 s, all with KLU (https://raw.githubusercontent.com/pepijndevos/VACASK/main/README.md).

**Own-solver effort (F estimate).** 6-10k lines of Rust: 3-6 months to pass the package test vectors, then 2-4 months of robustness work and re-baselining. Vendor SPICE model compatibility would be multi-year work; ngspice's device code alone is about 467k lines.

### 3.5 Licences (X18; inference, not legal advice)

- Breadboard is Apache-2.0 (repo `LICENSE`).
- ngspice is Modified BSD, with some LGPL and GPLv2+ files (ngspice-42 `COPYING:14-44`).
- Renode is MIT, and librenode with it. tlib is LGPL, which needs dynamic linking.
- Xyce is GPLv3. Linked in process, the distributed `bb` binary would become GPLv3.
- Unicorn and QEMU are GPLv2, which is incompatible with Apache-2.0 when linked.
- VACASK is AGPL-3.0, and OpenVAF is GPL-3.0.

---

## 4. Prior art and lessons

| Work | What it does | Depth | Lesson for Breadboard |
| --- | --- | --- | --- |
| Broman et al., "Determinate Composition of FMUs for Co-Simulation", EMSOFT 2013 (https://www2.eecs.berkeley.edu/Pubs/TechRpts/2013/EECS-2013-153.pdf) | Algorithm 3: save the rollbackable units, step them over h, step the single "legacy" unit once (it may stop at h' < h), then restore and redo the others to h'. Proven deterministic. | One rollback | Same structure as (b), with the CPU as the legacy unit. **But** its inputs are set once per macro step, so its theorem does not cover a CPU that reads the analog side's trajectory inside the step (G1 correction). (b)'s correctness must come from Breadboard's lattice argument (section 5). "Only 1-step rollback is enough for determinacy ... multi-step rollback is very expensive" (§7). |
| Functional Mock-up Interface (FMI) 2.0/3.0 (https://fmi-standard.org/docs/3.0.2/) | `Get`/`SetFMUState` (optional); FMI 3 "early return" at an event | — | (b) needs exactly these two primitives: a CPU early return, and an analog state save. |
| Gomes et al., "Co-simulation: State of the art" (https://arxiv.org/pdf/1702.00686) | Survey | 57 works with no rollback, 17 single, 0 multi | Design as single rollback; multi-checkpoint histories have no practical precedent. |
| Verilog-AMS LRM 2.4 §8.4.5-8.4.7 (https://www.accellera.org/images/downloads/standards/v-ams/VAMS-LRM-2-4.pdf) | Analog leads with one unaccepted solution; digital catches up; a digital-to-analog event makes analog "accept at the time of the D2A event (... recalculating from T3)" | One solver step | Sound pattern, but cheap only with the digital side in process and the solver's native rejection. |
| ngspice `d_cosim`; Xyce provisional steps; SpiceBind (https://raw.githubusercontent.com/themperek/spicebind/main/README.md) | The same loop | One step | Under `TMAX` ≤ L, one step is one lattice cell, so with Renode out of process this gives no fewer exchanges than lockstep (G5). |
| VHDL-AMS (DAC 1999 tutorial); SystemC-AMS | No rollback. VHDL-AMS knows its next digital event from the event queue; SystemC-AMS accepts sample-level skew. | — | An instruction-set emulator has no event queue, hence `quiet_until` or speculation. Skew is forbidden by Breadboard's invariants. |
| Jefferson, Time Warp (1985); Nicol and Fujimoto (ICASE 92-62); Quaglia (sparse state saving) | Global virtual time (GVT); output committed only after GVT; bounded windows; sparse checkpoints plus "coasting forward" | Multi | (b) is a degenerate Time Warp with one optimistic and one conservative process. No cascades, but outputs need a commit buffer and windows must be bounded. |
| Jung et al., DATE 2019 (https://past.date-conference.com/proceedings-archive/2019/pdf/0086.pdf) | `fork()` of a SystemC virtual platform before every 10 µs quantum | CPU-side | About 100x slower than the baseline. A lock-step backup process gave 1.43x against 1.65x for error-prone decoupling. CPU rollback needs cheap snapshots and rare rollbacks. |
| QEMU and Simics | "Rollback" = load a snapshot and replay forward | — | Same lesson. |
| Renode's Verilator and SystemC plugins (renode `src/Plugins/CoSimulationPlugin/Connection/CoSimulationConnection.cs:477-499`; `src/Plugins/SystemCPlugin/Peripheral/SystemCPeripheral.cs:33, 393-410`) | Conservative, driven by Renode's clock | None | Nothing in Renode's ecosystem assumes Renode can roll back. |
| Temporal decoupling (Engblom, Accellera "TLM Events") | Quanta of 100k cycles or more for performance | Lossy | 10 µs at 64 MHz is 640 cycles, about 150x finer. Lossy decoupling is off the table under byte equality. |
| SimulIDE (https://raw.githubusercontent.com/Arcachofo/SimulIDE-dev/master/src/simulator/simulator.cpp) | One integer-picosecond event queue, MCU cores as components, fixed-step companion models | None | Fast because the CPU is in process and the analog side is simplified. |
| Proteus VSM (https://www.labcenter.com/simulation) | SPICE3F5-based engine with MCU models | Unknown | Internals not public; low confidence. |
| Waveform relaxation (White et al., UCB/ERL M85/65) | Window iteration; small windows mean high overhead; a bad window costs only efficiency | — | (b) is one Gauss-Seidel sweep cut at the CPU's first output (inference). |
| Simbus backplane, BMAS 2004 (https://bmas.designers-guide.org/2004/papers/bmas04-martin.pdf) | Fixed timeslices, then "next activation time" lookahead; rollback left as future work | — | Breadboard followed the same path. No published result for the out-of-process rollback step. |
| Lungeanu and Shi, ICCD 2001 (abstract only) | 6.2x on 8 processors; optimistic analog "feasible and quite efficient for small-to-medium-size analog blocks" | — | The closest published support for analog-side optimism; full text not accessed. |
| syssimx FMU rollback tutorial (https://syssimx.readthedocs.io/en/stable/04_tool_integration/01_modelica/03_fmu_rollback_mechanism.html) | Euler-solver FMU restored exactly; CVode FMU failed after a 3 s multi-step rollback | — | Weak evidence of fragility (G16 correction), but it argues for a byte-equality gate on any restore. |

**Lessons:**

1. Put rollback on the side whose state is cheap to save and cheap to redo, not on a fixed domain. With Renode that is the analog side. With an own emulator it is the CPU.
2. One-step speculation needs nearly free handoffs.
3. Bound the windows, and commit output only behind the side that never rolls back.
4. Gate every restore against an uninterrupted run.

---

## 5. The rollback scheduling algorithm

### 5.1 Notation

- `L` is the lattice; `floor_L` and `ceil_L` round down and up to it.
- `C` is the commit horizon: every engine's outputs up to `C` are final.
- The analog group `A` is ngspice, optionally with the bench engine. Devices are excluded unless they gain a snapshot (5.5).
- The watched set `O` is every CPU output that another engine consumes:
  - analog glue pins and `#oe`;
  - PWM pins;
  - `#smp`;
  - the state outputs `#run`, `#hfxo`, `#nvmc`, `#saadc`;
  - device inputs, bench trigger inputs, and other CPUs.
- Renode stamps a CPU edge `t_e` within the slice it ran in, with the +1 fs rule on lattice points (repo `spec/time-grant.md:70-81`). So every edge lies in some cell `(mL, (m+1)L]`, never on a lattice point.

### 5.2 Algorithm S (one window, starting from `C = T0`)

1. Choose the window end `Te = T0 + W`, with `W` at most `--max-quantum`, by a rule that depends only on simulated history. Clip `Te` at a promise end or a published CPU output schedule if one is earlier.
2. Checkpoint `A` at each lattice point it will pass, or once at `T0` with coast-forward. Each checkpoint is taken on entry to the `loc`-0 callback, before the `Until` watcher, the park, the breakpoint release and the step clamp (repo `engines/analog-ngspice/src/lib.rs:1300-1395`). It includes the engine-side state listed in 3.1.
3. Advance `A` speculatively to `Te` with the CPU's outputs held at their `T0` values, or following a published schedule. Derive the CPU's inputs as today: digital crossings at `ceil_L(t_x)`, ADC pushes at lattice points.
4. Queue those inputs in Renode as timed inputs (`ExecuteInSyncedState`, or the host ports' timed inputs). Run `RUN_FOR(Te − T0)` with a hold plugin armed on `O`.
5. If no watched output changes, commit everything up to `Te` and set `C = Te`.
6. If the first watched output changes at `t_e` in `(mL, (m+1)L]`, the plugin holds Renode in `SyncHook` at `(m+1)L`, before that point's due tasks are dequeued. Then `bb`:
   1. commits `A`'s outputs through `mL`;
   2. restores `A` to its `mL` checkpoint;
   3. delivers every CPU edge of cell `m` at its edge time and redoes cell `m` (`push_ramp` releases the breakpoints at the cell's opening, as a parked one-cell run does: repo `engines/analog-ngspice/src/lib.rs:2597-2624`);
   4. re-speculates `A` from `(m+1)L` to `Te`;
   5. cancels Renode's pending inputs at or after `(m+1)L` and queues the corrected ones (from `SyncHook`, `CancelActionToExecuteInSyncedState` still works for the current point), and retracts host-port pushes after `mL`;
   6. releases the hold. The `RUN_FOR` continues to `Te`; repeat at the next watched edge.

   The `RUN_FOR` cannot end early (3.2), so a hold is a repair in the middle of a `RUN_FOR`, not a window end. The number of `RUN_FOR`s is set by `W`; each edge adds a hold round trip, a restore, a one-cell redo and a re-speculation.
7. Outputs leave the commit buffer only below `C`. That covers `nets.csv` and VCD rows, events and their sort order (repo `bbcore/src/scheduler.rs:1316-1318`), and assertion solver points (repo `bbcore/src/engine.rs:189`; repo `bbcore/src/scheduler.rs:1341-1420, 1491-1525`).

**Why the hold is needed** (inference). Without it, the CPU runs past `ceil_L(t_e)`. The corrected analog trajectory could then produce a CPU input at a lattice point the CPU has already passed, and only a CPU rollback could fix that.

**Why the restore goes to `mL = floor_L(t_e)`, not to `t_e`** (X12, P11). The one-cell reference parks at `mL` and learns of the edge there. Its step from `mL` is chosen with the edge's corner already in the breakpoint table, because breakpoint-dependent step control runs before `loc` 0 (ngspice-42 `dctran.c:555-651`). Speculative points in `(mL, t_e)` were computed without that corner. So your phrase "roll back to `t_e`" should read "roll back to the lattice point before `t_e`". (P11 correction, an inference: if ngspice's own proposed step from `mL` lands short of `t_e`, a later restore point would also work. `mL` is always sufficient.)

### 5.3 Correctness conditions and the byte-equality argument

By induction over cells:

- The inputs the CPU applied at sync points up to `mL` came from analog cells before `m`. Those cells were computed with the CPU's true outputs, which had not changed before `t_e`.
- ngspice gives the same result whether it runs many cells in one grant or one cell per grant, for equal inputs. This is gated today (repo `docs/adr/003-cosim-speedup.md:602-605`; `make partition`, `feedback-open`, `lookahead-equiv`).
- So the CPU consumed exactly the one-cell reference's inputs, and the committed outputs equal the reference.

The conditions:

- **C1, hold timing.** The CPU is held at `(m+1)L` before that point's due tasks run. `SyncHook` meets this. A delayed action does not.
- **C2, bit-exact restore.** The restore must reproduce the state of a one-cell park at `mL`, including the pivot order, `ddt()` history, `break_time` fields and every engine-side field.
- **C3, Renode equivalence.** Timed inputs inside one long `RUN_FOR`, and a hold inside a sync phase, must give the CPU the same behaviour as today's `RUN_FOR` split at each input with `SET_STATE` between. The precedent is the ADC model's gated "timed inputs = `SetValue`" (repo `AGENTS.md`, `adc-model` row). GPIO needs its own gate.
- **C4, commit buffer.** As in step 7.
- **C5, deterministic window rule.** It depends only on simulated history, never on wall time.
- **C6, every watched output is detected before the sync phase at `(m+1)L`:**

| Output class | How it reaches `bb` today | Can it trigger the hold in time? |
| --- | --- | --- |
| GPIO pins bound to the analog side | EC GPIO event, synchronous from the CPU thread | Yes: a pin hook sets a flag that `SyncHook` reads (inference). In 1.17.1 the callback is deferred, so the plugin route is required. |
| PWM pins | The host port's ring, read after each advance (repo `engines/cpu-renode/platforms/bb_nrf52_pwm.cs:44-50`) | Not today. It is `bb`'s own model, so it could set the flag or publish its schedule; that is re-plumbing. |
| `#smp` | The acquisition ring, read after each advance (ADR-008 Amendment 4) | Not today. Fully determined once a burst starts, so a schedule promise fits better (X2). |
| `#run` fall at WFI entry | Reconstructed from the instruction count at the SYNC read (repo `engines/cpu-renode/platforms/bb_nrf52_state.cs:1-62`) | Candidate: read the halted state in `SyncHook` (`lastTlibResult == WaitingForInterrupt` by slice end; renode-infra `TranslationCPU.cs:740-755`). Unverified. |
| `#oe` and `PIN_CNF` | A write hook appends lines to a file, read after each advance (repo `engines/cpu-renode/src/lib.rs:2195-2226`) | Not today. |

**Interrupts from analog crossings.** A crossing is an ordinary input at `ceil_L(t_x)`.

- A crossing in cell `j < m` reached the CPU at `(j+1)L ≤ mL` and is final.
- A crossing in cell `m` or later is never applied before the hold.
- The interrupt service routine's output ends the window normally.
- Because the CPU usually reacts to a watched crossing within a cell, speculating far past one mostly wastes analog work. A window should end shortly after the first watched crossing, which is today's early stop (repo `spec/time-grant.md:125-132`).
- So (b) helps only in the stretches between crossings where the CPU is awake without a promise.

**Determinism.** Every decision is a function of simulated time. `W` is run configuration, like `--max-quantum`, and outputs must not depend on it. The gates:

- byte equality with the one-cell references at several `W`, at both engine orders and several `--max-quantum`;
- a seeded forced-rollback negative control: restore and redo at seeded lattice points must not change a byte;
- a restore-then-compare unit self-test.

**Can it match the one-cell reference byte for byte?** In principle yes, if C1-C6 hold (P11, X12, and the clean-slate analysis). It is not proven by Broman et al. If the restore is not bit-exact, for example through pivot order, there is precedent for an approver-decided re-record: decision D-SNAP in ADR-015 Amendment 4 re-recorded results with differences of at most 1 µV and a 0.285 ns `pin_edge` shift (repo `docs/adr/015-phase2-hardening.md:969-1108`). That would lose (b)'s main advantage of keeping the goldens.

### 5.4 Where it pays and where it breaks (X1-X4, estimates from firmware and board files, not counted from runs)

| Board | Window-ending CPU outputs | (b) windows and rollbacks | Today |
| --- | --- | --- | --- |
| `examples/adc`, 300 ms | Only PA4 (about 5 edges) and PA5 (ALARM, about 11). PA6 and PA7 are probe-only (repo `examples/adc/board.cir:9, 43-55`; repo `examples/adc/firmware/adc.c:165-221`) | About 46 windows (16 edges plus 30 caps at `--max-quantum`) | 1 209 grants. Upper bound on gain about 1.6-2x (est.) |
| nrf-saadc, 30 ms | Every `#smp` toggle (8 per burst, about 42 µs apart) plus P0.13 | About 55-60 windows, each with a rollback | 209 grants. Likely no gain; a schedule promise fits better |
| nrf_duty, fast, 50 ms | None (no GPIO) | Windows bounded only by `--max-quantum` | 1 774 grants; ceiling about 3x |
| nrf_duty, pi, 50 ms | About 100 `#run` edges: the rise is predictable, the fall is detected late | About 51 rollbacks | 1 774 grants |
| E3 step | 25 kHz bridge PWM, about 1-2 analog-bound edges per 10 µs cell | About one window per cell plus a re-solve each | 3 694 grants. Likely slower; needs adaptive fallback to lockstep |

**Other limits:**

- **References** are one-cell by definition; (b) does not speed them up.
- **Analog-bound boards** (E1, E2): wasted speculation lands on the expensive engine.
- **Devices** cannot roll back: the `Device` trait has no `Clone` (repo `bbdev/src/lib.rs:134-153`; repo `bbdev/src/dms_mechanism.rs:248`). A snapshot method would change every device's pinned hash (`make locks`).
- **Multiple CPUs** in separate Renode processes cannot share a hold.
- **Errors at speculative times** (watchdog `NoProgress:ngspice`, nonconvergence) must stay provisional until the CPU reaches them, to keep the `make ngspice-stall` rule. A libngspice crash is unrecoverable (X13).
- **Composition:** the bench engine composes cleanly, and GDB-marked runs stay marked (X14).

**Cost model** (est.):

- Lockstep while awake costs `c_g + c_a` per cell, where `c_g` is 0.27-0.9 ms of Renode fixed cost and `c_a` is the analog work per cell (E1 about 0.156 ms).
- (b) costs `c_a + c_ckpt + ρ·(c_h + c_a·(1 + W/2))` per cell, where:
  - `c_ckpt` is about 2 µs with a patched library;
  - `c_h` is the hold round trip, about 0.15-0.2 ms over the socket (by analogy with repo `docs/adr/003-cosim-speedup.md:744-746`) and est. 1-10 µs in process;
  - `ρ` is the number of watched CPU edges per cell.
- Break-even: `ρ` below about 0.4 on E1-like analog at `W` = 10 cells, and below about 1.5 on cheap analog.
- Stream G's Poisson model (its own, a simplification): the useful share of analog work is `(1 − e^−x)/x` with `x = λW` (0.63 at `x` = 1, 0.32 at `x` = 3). So keep `λW` at or below about 1.

### 5.5 Comparison with CPU-side rollback and today's lookahead

| | Today's lookahead (quiet grants) | (b) analog-side rollback | CPU-side rollback |
| --- | --- | --- | --- |
| Speculating side | analog, on a sleeping CPU's promise | analog, with no promise | CPU |
| Window ends at | `ceil_L` of the first change the CPU reads | `ceil_L` of the first CPU output another engine reads | `ceil_L` of the first CPU-visible change |
| Needs | a promise; the producer's early stop (exists) | a Renode hold; an exact ngspice restore; a commit buffer; retractable inputs | an own emulator with snapshots (0.04-7 µs); tracking of which inputs the CPU has observed; the analog's early stop (exists) |
| Wasted work | none | analog work after `mL` (the expensive side) | CPU work after the stop (the cheap side) |
| Possible with Renode | yes | yes, with a plugin | no (Save/Load about 1.1 s in a fresh process and likely broken with EC attached) |
| Equal to the one-cell reference | yes (gated) | in principle | in principle, against the new engine's own reference |

A non-rollback alternative for predictable peripherals is an **output schedule promise** (X2, inference): the CPU engine announces `#smp` or PWM edge times ahead from model state, and the analog side applies them without speculation. It needs a kernel ADR and an audit like `PromiseBroken`'s.

---

## 6. The options

Effort and performance figures are estimates unless a source measured them. The two option analyses (the incremental-first one and the clean-slate one) are merged here. Where they differ, both ranges are given.

### O0. Status quo with incremental tuning

- **What:** profile the default runs; make the promise read cheaper (an EC Query costs 0.3-0.7 ms, repo `docs/adr/003-cosim-speedup.md:736`); retune the back-off; add output schedule promises for PWM and SAADC; optionally package CPU and analog as one composite engine, a vessel that O1 could reuse.
- **Removes:** nothing structural.
- **Correctness and goldens:** unchanged, because each change is gated against the committed hashes. Schedule promises need an audit like `PromiseBroken`'s.
- **Performance:** a few percent on sleeping-CPU boards (overhead under 7 %); up to the ceilings on adc (about 1.64x) and nrf-saadc (about 1.45x); nothing on analog-bound boards or references.
- **Effort:** days to weeks per item.
- **Risk:** low.

### O0b. A held-sync drive for one-cell references only

- **What:** drive only the reference runs by holding Renode at each sync point, with `TIME_ELAPSED_CALLBACK` or a `SyncHook` plugin, instead of one `RUN_FOR` per cell. In a reference every sync point is a grant boundary anyway, so ADR-003's 150-200 µs per sync point objection does not apply.
- **Removes:** the per-grant thread churn in references.
- **Correctness:** must be byte-identical to the `RUN_FOR` references. That was never measured, and the input application path differs (X7). It must re-register after each reconnect, and with at least 2 messages per sync point it triggers reconnects often.
- **Performance:** 2.3-3.4x in one-cell lockstep (measured on the spike class). Est. E3 typ reference 222.89 s to about 65-97 s, spike 23.52 s to about 7-10 s, E2 s50 39.51 s to about 20-24 s.
- **Effort:** a 1-week spike to 2-4 weeks.
- **Risk:** byte inequality; behaviour that depends on 1.17.0.
- **Assessment:** the only results-preserving step found that attacks the dominant verification cost. It is also the first real test of a Renode hold, which O1 needs.

### O0c. Renode 1.17.1, with or without the in-process transport (not analysed in depth)

- **What:** the upgrade fixes the receive-thread leak, so the 100 000-message reconnects become unnecessary, and fixes Time Framework races. librenode could put `bb`, libngspice and Renode in one process, with holds as function calls (X15).
- **Removes:** perhaps the reconnect machinery and the IPC share of the fixed cost. Not the `RUN_FOR` thread churn (inference).
- **Correctness:** results may change. Needs an ADR, the lookahead gates, and probably a re-record.
- **Performance:** unmeasured.
- **Risk:** .NET 10 in the same process as Rust and libngspice: signal handlers, ngspice's `longjmp`, the runtime's threads. The pool's process isolation (ADR-004) would need replacing.
- **Assessment:** a separate decision that changes the mechanics O1 would build on. Worth a measurement-only run of `make test` on 1.17.1 in a worktree.

### O1a. (b) with Renode kept, using a patched in-process libngspice

- **What:** Algorithm S (5.2), with a `loc`-0 save/restore patch: est. 300-500 lines of C, about 44 KB and about 2 µs per E1 checkpoint. Plus a Renode `SyncHook` hold plugin, a commit buffer, and either a composite engine or kernel-level speculation.
- **Removes:** the scope rule's one-cell grants for awake CPUs with sparse watched edges. It adds more machinery than it removes.
- **Correctness:** C1-C6. The risks are completeness of the restore (pivot order, `ddt()`, hidden statics) and the output classes that cannot trigger a hold today.
- **Goldens:** designed to keep all of them.
- **Performance:** adc up to about 1.6-2x; nrf-saadc no gain or a loss; nrf_duty up to about 3x at fast; analog-bound boards 1.03-1.07x at best, possibly worse; E3 step worse unless it falls back; references 1.0x.
- **Effort:** 2-4 person-months, plus a vendored ngspice build in `make setup`. That affects the container setup test and the stranger test's 900 s limit.
- **Risk:** a non-exact restore; maintaining a libngspice fork; re-entrancy in the hold; small gains specific to particular boards.
- **Assessment:** the only rollback route with Renode. Its value is bounded and confined to one class of boards. Its pieces (a restore oracle, a hold, a commit buffer) can be reused by O1d and O3b.

### O1b. (b) with a forking single-threaded ngspice worker

- **What:** the same algorithm, but ngspice runs in a worker process and a checkpoint is a `fork()` at the window start, with coast-forward on rollback.
- **Removes:** the patch and the inventory of hidden state.
- **Correctness:** exact by construction (inference).
- **Performance:** 0.5-9 ms per fork (bare metal and KVM; WSL2 unmeasured), plus IPC per exchange (est. 10-30 µs). Per-cell forks are prohibitive. Likely break-even or worse.
- **Effort:** 3-6 weeks to a prototype; 1.5-3 person-months for production.
- **Assessment:** not a production route on speed, but the cheapest exact **oracle** for whether a restore and redo reproduce the one-cell bits. It should come before investing in O1a's patch.

### O1c. Other ngspice snapshot routes

`snsave`/`snload` (refuse XSPICE A devices, file-based, not exact), a second library instance or `dlmopen` (isolation, not a copy), replay from `t = 0` (exact but quadratic in run length), and the native `loc`-1 veto (one step, so no gain with Renode). **Not viable for O1.** Replay is useful as a test oracle; the veto belongs to O3c.

### O1d. Analog free stepping with Renode kept

- **What:** use the analog snapshot to relax `TMAX = L`. ngspice steps across lattice points and grant ends; lattice values come from interpolation; a CPU edge that lands inside a step already taken restores to the last point before it.
- **Removes:** the forced solver point at every lattice point, the lattice snap and the clamp.
- **Correctness:** still independent of the partition and deterministic. Accuracy becomes an explicit setting: `TMAX` of 1 ms broke `check_spike` (repo `docs/adr/003-cosim-speedup.md:740-742`).
- **Goldens:** analog columns change; tolerance checks bridge them. The `ceil_L` firewall keeps most MCU edges unchanged (ADR-015 Amendment 4).
- **Performance:** unsized; it depends on the forced-point share (experiment 3 in section 8).
- **Effort:** 2-3 person-months beyond O1a.
- **Assessment:** possibly the largest value of analog-side rollback, and the only near-term lever for analog-bound boards, but it changes results.

### O2. The CPU inside ngspice through XSPICE `d_cosim`

- **What:** an own emulator as the shared library `d_cosim` loads, as an irreversible place-1 instance. Renode cannot be that library.
- **Removes:** the kernel's CPU/analog coupling, the lattice, quiet grants and Renode.
- **Correctness:** time becomes ngspice's double seconds, which strains invariant 1. Crossings are not located. The output delay is at least 1 ps. Only one irreversible instance is protected.
- **Goldens:** all change, and the reference concept disappears.
- **Other conflicts:** ADR-009 rejected XSPICE as "a second digital domain inside ngspice" (repo `docs/adr/009-pi-fidelity.md:532-534`), and `pi` views forbid A elements (repo `spec/package.md:793-797`).
- **Effort:** O3a's emulator plus 1-3 person-months, plus moving devices and the bench.
- **Assessment:** useful prior art; as an option it looks dominated by O3a and O3c.

### O3a. An own in-process emulator with the lattice protocol kept

- **What:** an ARMv7-M Thumb-2 core plus Rust ports of the nRF52840 models behind the same Engine trait, with `ceil_L` inputs. `can_stop_early` becomes true (stop after the store that changes a watched output), and `quiet_until` becomes exact.
- **Removes:** for nRF boards, Renode, .NET, EC with its reconnects, the reverse listener, the pool, the JIT profile, the reflection plugin and the pin to 1.17.0, the WFI workarounds, the GDB proxy's `RUN_FOR` guards, and 1.3-2.2 s of fresh startup.
- **Correctness:** single-threaded, so deterministic. Fidelity is the risk. The differential oracles are Renode itself, rigless, and the Renode-only model tests (`bb_saadc_test.py`, `bb_pwm_test.py`, `bb_power_test.py`).
- **Goldens:** all 206 hash lines change, because Renode's slice stamps, the +1 fs rule and its 125 ns steps are in every `pin_edge`. The partition gates stay meaningful. Checks that hard-code `ceil_L` survive; tolerance checks (`check_dms_rail.py`, `check_dms_home.py`, `check_dms_vsense.py`) bridge the change.
- **Performance:** est. 10-45 µs per cell in process. References 3-24x faster (est.): spike 23.52 s to 1.3-3.0 s; E1 6.83 s to 2.0-2.4 s; E2 s50 39.51 s to 13-16 s; E3 typ 222.89 s to 9-19 s. Awake-CPU boards reach their ceilings without rollback. Analog-bound boards at most 1.07x. Busy firmware depends on the core's MIPS against tlib's JIT (unknown).
- **Effort:** 8-14 person-months for the nRF52840, plus 2-6 for the STM32 boards or retiring them; plus the re-baseline.
- **Risk:** fidelity gaps hidden by the re-baseline; owning an emulator; losing Renode's peripheral library; two CPU engines during a transition.
- **Assessment:** the step that moves every ceiling without any rollback, and makes the later rollback choice cheap and mostly moot.

### O3b. An own emulator with CPU-side rollback

- **What:** on top of O3a. The CPU snapshots and runs a window with held inputs. The analog side uses its existing `advance_until` to stop at `ceil_L` of the first CPU-visible change, and the CPU restores and coasts to that point.
- **Removes:** the role of `quiet_until`, the back-off and the scope rule, if they are replaced rather than kept alongside.
- **Correctness:** exact by construction, if the set of observed inputs is tracked completely: register reads, armed events, samples.
- **Performance:** over O3a, a few percent, est. 1.1-1.3x at most on loop boards with cheap analog.
- **Effort:** plus 1-2 person-months.
- **Assessment:** the cheaper rollback side once the CPU is own code. Its value is simplification more than speed.

### O3c. An own emulator coupled by exact events, with no lattice (the clean-slate design)

- **What:** the CPU sees crossings at their exact times; ngspice steps freely with CPU output edges as breakpoints; the analog side leads by one step and the native `loc`-1 veto redoes it, or an analog snapshot is used for longer leads.
- **Removes:** the lattice, `ceil_L`, `quiet_until`, the back-off, the audit and the ADC push rule.
- **Correctness:** deterministic, but MCU timing then follows solver tolerances, so the `ceil_L` firewall is lost. Partition independence is replaced by convergence checks and differential runs. The veto is not bit-identical to a breakpoint known in advance without a patch.
- **Goldens:** all change, and the byte-equality gate against a one-cell reference disappears.
- **Effort:** O3a plus 2-4 person-months, plus a rewrite of `spec/time-grant.md`.
- **Assessment:** in principle the fastest and most exact design, but it changes what "correct" means for the project.

### O3d. Renode's tlib embedded in process

- **What:** link tlib dynamically (LGPL) and use its exact stop API; write the peripherals in Rust.
- **Effort:** est. 4-8 person-months for peripherals plus about 2 for the tlib interface.
- **Benefit:** keeps Renode's instruction semantics and translation-cache speed.
- **Risks:** LGPL obligations; an internal API that is not stable; translation-cache behaviour after a restore.
- **Assessment:** worth a spike next to a pure-Rust core.

### O4. A fully unified engine with an own solver (ngspice kept as oracle and for vendor views)

- **What:** an own MNA transient solver in Rust for the committed deck subset, in the same loop as an own emulator.
- **Removes:** the libngspice FFI and its workarounds. A snapshot becomes a copy of about 10 KB.
- **Correctness:** convergence robustness has to be rebuilt.
- **Goldens:** all change; ngspice becomes a tolerance oracle.
- **Performance:** pays only on analog-bound boards, and only if the new solver is at least 2x faster per point (E1 about 1.9x at 2x faster, 7-8x at 10x faster; stream F).
- **Effort:** 6-10k lines over 5-10 months (F), or 12-24+ person-months (clean-slate estimate), on top of O3a.
- **Assessment:** justified only if measurements show per-point cost dominates after O3a.

### O5. Xyce

GPLv3, Trilinos, no `pwl()`, about 2x slower on one benchmark, one-step provisional API, no rollback in mid-run. **No advantage found on any axis weighed here.**

### O6. CPU-side rollback with Renode kept

`Save`/`Load` takes about 1.1 s in a fresh process and likely fails with EC attached; replay from `t = 0` is quadratic. **Not viable.** This is why, with Renode, the analog side is the only rollback side.

### Comparison

| Option | Removes | Correctness | Goldens | Performance (est.) | Effort (est.) | Risk |
| --- | --- | --- | --- | --- | --- | --- |
| O0 tuning | nothing structural | unchanged, gated | all kept | adc ≤1.64x, nrf-saadc ≤1.45x, others a few % | days-weeks per item | low |
| O0b held references | per-grant churn in references | must be proven byte-identical | all kept if equal | references 2.3-3.4x (measured class) | 1-4 weeks | medium |
| O0c Renode 1.17.1 | reconnects; maybe IPC | results may change | likely re-record | unmeasured | weeks plus ADR | medium |
| O1a (b), patch | awake-loop one-cell grants | C1-C6, restore must be exact | all kept in principle | adc ≤ about 1.6-2x; nrf_duty ≤ about 3x; others ~1.0x or worse | 2-4 person-months | high |
| O1b (b), fork worker | same, without the patch | exact copy | all kept in principle | likely break-even or worse | prototype 3-6 weeks | medium; best as an oracle |
| O1d free stepping | forced lattice points | deterministic | analog columns change | unsized; possibly large on E1, E2 | O1a plus 2-3 person-months | high |
| O2 `d_cosim` | kernel coupling, Renode | double time; no crossing location | all change, no reference | unsized | O3a plus 1-3 person-months | high |
| O3a own emulator, lattice | Renode and its plumbing | deterministic; fidelity risk | all 206 lines change | references 3-24x; loop boards at ceilings | 8-14 person-months (nRF) | high |
| O3b plus CPU rollback | promise machinery | exact with complete observed-input tracking | as O3a | plus a few % | plus 1-2 person-months | medium |
| O3c exact events | lattice, `ceil_L`, promises | new gate definition | all change, reference redefined | possibly the largest | O3a plus 2-4 person-months | high |
| O3d tlib embedded | as O3a | Renode-identical instructions | likely all change | tlib JIT speed | 4-8 plus about 2 person-months | medium (LGPL) |
| O4 own solver | libngspice | rebuild robustness | all change | analog-bound only if ≥2x per point | 5-24 person-months on top of O3a | very high |
| O5 Xyce | ngspice workarounds | one-step only | all change | about 0.5x | 3-6 person-months | high (GPLv3) |
| O6 Renode CPU rollback | nothing | broken snapshots | n/a | about 1.1 s per restore | n/a | not viable |

**What the comparison shows** (an inference, not a decision). With Renode, the choice is between O0/O0b, which keep the goldens, and O1a/O1b, which also keep them but buy at most about 1.6-3x on one class of boards. Without Renode, O3a captures most of the gain without rollback, and O3b is the cheaper rollback side. Analog-side rollback keeps one distinct role: changing the analog's stepping (O1d, O3c). That changes results, so it is a re-baseline question for the approver.

---

## 7. Corrections: what not to rely on

Each finding below was refuted or corrected by a verifier. Use the corrected form.

**Counts and attribution**

- Golden counts, checked for this report: 17 directories, 54 `.sha256` files, 60 files in all including CSV snapshots, 206 hash lines. Earlier figures ("54 files", "60 files", "206 hashes in 60 files") each mixed these.
- The fixed per-`RUN_FOR` cost is not IPC alone. It is both IPC and Renode-internal thread churn: `InnerStartAll`/`PauseAll` plus CPU thread create and join (P1, E7, X8). The estimate of 10-45 µs per cell applies only to a non-Renode emulator.
- E3: "0.4-0.5 ms × 270 000 = 110-135 s" was ADR-014 D5's unmeasured estimate. The measurement is 0.8-0.9 ms per grant and 222.89 s (d4) or 248.43 s (base) (A17).
- nrf_duty: its one-cell reference is 5 000 grants per 50 ms, not 1 774. Per-grant overhead is about 65-70 %, not 95 %, so the ceiling is about 3x, not about 20x. Most of the 34 one-cell grants per wake are awake cells, not back-off (P2, P8, P16).
- Renode's in-process floor is roughly 0.15-0.5 s per simulated second after `AdvanceImmediately`, not 0.8-1 s. "The spike's 0.81 s is half Renode sync work" has no supporting decomposition (P3).
- The startup breakdown (TypeManager 1.39-1.95 s and so on) predates ADR-004's improvements. Do not combine it with today's 1.3-2.2 s (P4).
- E3 typ is not shown to be CPU-bound at the defaults, and adc and nrf-saadc overhead (39 %, 31 %) is not a majority (P5).
- `TMAX = L` also sets an accuracy floor, not only partition independence (P6).
- Samples moved by D-SNAP: 1-373 per reference, not 10-373 (P13).
- E3 step and project-step do consume an MCU input: one SAADC reading at boot (repo `examples/dial-me-spinner/firmware/homing/src/main.c:381-386`) (P14).
- W1's timing tolerances are 0.05 ms and 5.0 ms; 0.5 ms is W2's (P15).
- Host-port C#: about 520 lines for the ADC ports, not about 760 (A8). Totals: Breadboard C# 5,368 lines; nRF models are 59 % of nRF model lines, not 55 % (E4).
- The per-peripheral reference counts in E14 do not reproduce.
- ngspice device code is 466,822 lines, not 464,601 (F5).

**Renode**

- Renode's NVIC already registers the WFI hook in every Cortex-M run, so the lookahead plugin changes nothing there. Retiring the plugin would not unpin Renode (A5).
- `GdbStub` is not `IHasPreservableState`; `Machine` carries GDB state across a `Load` (D2).
- The EC stamp is the master time at the CPU's last progress report, not the slice start, and can be off the lattice (D6, E5). CPU-side model times are 125 ns-granular at 64 MIPS, not per instruction (E6).
- Nested requests during a GPIO event deadlock unless id bit 15 is set (D5, X5). ADR-003's "nested requests would queue" holds only for requests with bit 15 clear.
- Held sync was measured (2.3-3.4x, 150-200 µs per sync point) and rejected in ADR-003. It is not "unmeasured" (D7, D12, D13). Its byte identity with the references was never measured. It does not survive `bb`'s reconnect (X7).
- `ExecuteInNearestSyncedState` queued from a hook runs at `(k+1)L`, not "maybe immediately" (D8).
- At the hold instant a delayed action cannot cancel inputs due at the same instant (D9, D14). `SyncHook` can (X6).
- `HandleTimeDomainEvent` queues on the machine's local time source. The PWM host port carries outputs, not inputs (D9).
- Pooled startups range 0.05-0.39 s; 0.30 s is the gate's median, not a floor (D13).
- tlib exposes 41 general callbacks and 13 `tlib_nvic_*` functions, not 42 and 14 (E9).
- "No Rust emulator models the nRF52" is wrong: rigless does, without SAADC or UARTE (E12).

**ngspice**

- The `t_stop` point does get a `loc`-1 callback; only `loc` 0 is missing there (B1).
- Plain hybrids get `EVENT`, not `STEP_PENDING` (B3).
- B-source `ddt()` state is outside `CKTstates` (B6, B10).
- `-fvisibility=hidden` applies only with `--disable-debug`, though Debian's build uses it (B9).
- The element whitelist must also handle PULSE and PWL sources and whatever `fast` views may contain (B10).
- `dctran.c` has no statics. Its locals live on the parked stack, but a `loc`-0 restore does not need them (F7, X9).
- The order is cut to 1 only on nonconvergence and past-breakpoint (C5).
- `d_cosim`'s After_input method does not step to `TIME` after queued inputs (C7).
- STEP_PENDING runs per candidate step, not per accepted point, and the per-edge cost is understated (C9).
- `d_process` also keeps reset in rotating state (C13).
- Master's `adc_bridge` was rewritten (hysteresis, multi-bit), though its timing is unchanged (C4).
- "One ngspice per process" is a limit of the engine design, not of ngspice (A14, F16).
- `snsave`/`snload` exist; "restart from `t = 0` is the only way back" was too strong (A14).

**Solvers**

- Node counts include ground (F1).
- The static-LU benchmark used a synthetic, diagonally dominant matrix (F12).
- A solver snapshot is about 10 KB, not 5-6 KB, because the integrator keeps 4 state arrays (F13).
- A pinned libm matters only across hosts (F13).
- The Xyce memory comparison mixed solvers: ngspice uses 200.5 MB with KLU (F11).
- sindr is at 0.3.2, embeddable, and weeks old (F14).
- SuiteSparse KLU and UMFPACK are copyleft (F14).
- OpenVAF is GPL-3.0 (F14).

**Prior art**

- Broman's proof does not cover a unit that consumes the other's trajectory inside the step (G1).
- SpiceBind's use of `sharedsync` is an inference (G5).
- Per-cell ngspice checkpoints do not cost the same as one-cell lockstep (G8).
- Jung's ~100x does not carry over directly to a small in-process model (G9).
- Proteus users' "lost real time with analog" reports are unverified (G13).
- The CVode rollback anecdote is weak evidence (G16).
- Lungeanu and Shi's abstract supports analog optimism; the "cheap digital rollback" explanation is an inference (G18).

**Contradictions resolved**

- B against F on the locals: resolved by X9.
- B8 against F on pivots: compatible; reuse is the norm and partial re-pivoting the exception (X10).
- `adc` as a target: its ISR writes unbound PA6 and PA7, so adc is (b)'s best case (X1), contrary to the critic's guess.
- PWM-ring holds: impossible today, possible with re-plumbing of `bb`'s own model.

---

## 8. Open questions and the cheapest experiments, in order

Every timing experiment runs under the measurement lock with the ADR-003 protocol: interleaved rounds, medians (repo `AGENTS.md` Rules).

**Phase A: measure (days, no product code)**

1. **Where time goes per board.** Add per-engine wall-time counters to `bb run` behind an environment knob that writes only to stderr: time in `advance_to`/`advance_until`, Query cost, accepted solver points per cell. Run E1, E2 s50, E3 typ, E3 step, nrf_duty, adc, nrf-saadc and `feedback_poll` at the defaults and at one cell. This turns stream P's overhead shares into measurements. About 1-2 days.
2. **Window-ending edge densities.** An offline script over existing one-cell references' `events.jsonl`: `pin_edge` records by direction, pushes, `#run` records. It gives the run-length distribution, in cells, between watched CPU edges while the CPU is awake. No new simulation. Hours.
3. **The forced-point share.** Run `deck_run` (repo `engines/analog-ngspice/examples/deck_run.rs`) on the E1 cold, E2 s50 and E3 step decks with recorded edges as breakpoints, at `TMAX` = L, 5L, 10L and 100L. Count points and time, and judge with `check_dms_rail.py`, `check_dms_vsense.py` and the E3 step tolerances. About 1 day.
4. **CPU busy fraction and emulator throughput.** Read the busy fraction from `#run` on nrf-idd and the E3 runs. Time `homing.elf`'s hot loop on armagnac or rigless. About 1-2 weeks.

**Decision point A**

- If awake stretches with low edge density are rare on the boards that matter, drop O1.
- If references dominate verification cost, do O0b first.
- If a 10x larger `TMAX` keeps the tolerance checks and at least halves analog time, write O1d/O3c up as an ADR candidate. Otherwise only a faster solver (O4) helps the analog-bound class.

**Phase B: spikes that preserve results (1-2 weeks each, in parallel)**

5. **Held-sync references (O0b).** Add `--renode-drive held` for one-cell runs only. Compare spike, feedback, adc, nrf-feedback, E1 ok-cold and E3 step against `tests/golden`, time it against `RUN_FOR`, and run with `make ec-reconnect`'s 2 000-message setting to check re-registration.
6. **ngspice restore bit identity.** In a single-threaded `deck_run` worker, fork at seeded lattice points, speculate with held inputs, resume the child with the true edges, and compare `nets.csv` and solver points byte for byte. Then try a minimal state-copy patch, counting `spOrderAndFactor` reorders.
7. **The Renode hold.** First, a no-op `SyncHook` plugin on `make feedback` and `make nrf-feedback`: the hashes must hold, and measure the cost per sync point. Then a hold with one nested `SET_STATE` and one cancel. Then timed GPIO inputs inside one long `RUN_FOR` against the one-cell PB0 schedule (condition C3). Also check whether a halted-state read in `SyncHook` agrees with `bb_nrf52_state.cs`'s WFI reconstruction to the femtosecond.
8. **Fork latency and copy-on-write cost** on WSL2 and on CI, for an E1-sized and an E3 step-sized worker. Hours.
9. **Is `d_cosim` installed?** List the installed `.cm` files and run a 10-line deck. Also confirm noble's ngspice build flags (KLU, OpenMP). Hours.

**Decision point B, for the approver**

Keep Renode, the lattice semantics and byte-gated one-cell references, or accept a one-time re-baseline of all 206 hash lines? If they are kept: O0, O0b, and O1a/O1b only if experiments 6 and 7 pass and Phase A showed a payoff.

**Decided (2026-12-18).** Kept; O0b adopted (ADR-003 decisions 11 and 12, Amendment 13).

**Phase C: only if A and B point to it (2-4 weeks)**

10. **A (b) prototype behind a flag** on adc, nrf-idd at fast, and nrf-feedback. Gates: byte equality with the one-cell references at several `W` and at analog-first order, and the seeded forced-rollback control. Stop if it gains under about 1.5x.

**Phase D: in parallel with B and C (2-6 weeks)**

11. **An own-emulator differential prototype.** Run `led_rail.elf` and `homing_step.elf` on a pure-Rust core and on embedded tlib, with rigless as a second oracle. Measure handoff cost per cell against the estimate of 10-45 µs, and MIPS on busy firmware.
12. **Renode 1.17.1 measurement run.** `make test` against 1.17.1 in a worktree with the pin overridden, as a measurement only. Check whether librenode can coexist with libngspice in a Rust host.

**Measured (2026-12-20).** See [renode-1.17.1.md](renode-1.17.1.md): 15 of 37 `make test` steps fail on 1.17.1 and all pass on 1.17.0; librenode coexists with libngspice (identical results in every order run; a managed fault is caught only when ngspice is initialised first or the signal actions are restored); in a bare benchmark on the spike (no bb kernel, no ngspice) a held cell costs 8.4 µs median (11.8 µs mean) in process against 85.1 µs (91.3 µs mean) over External Control, where bb's own held spike cell costs about 177 µs over External Control.

**Trial (2026-12-20).** See [renode-1.17.1-trial.md](renode-1.17.1-trial.md): on the branch `research/renode-1.17.1-trial` (its design keeps it out of main), bb with its reconnect replaced and Renode's `SynchronizedTimers` mode set passes all 37 `make test` steps on 1.17.1 once 31 golden directories of the Zephyr nRF52840 boards are regenerated (the boot WFE). It also passes `make held-equiv`, every row with the same drive as on 1.17.0 and every held run with the same reconnect count. On 1.17.0 the patch changes nothing that was checked. On 1.17.1 the held drive beats `run-for` by 1.84x to 3.58x on six of seven one-cell rows (E3 step 1.10x, not resolved). No difference in held cost between the versions is resolved on five of the seven rows (ratios of medians 0.91-1.01). 1.17.1 is cheaper on the polling firmware (0.86x) and on E3 step (0.94x, with different results). The reconnect still reflects on private Renode members.

**In process (2026-12-20).** See [librenode-in-bb.md](librenode-in-bb.md): on the branch `research/librenode-in-bb` (never to be merged), bb drives Renode 1.17.1 through librenode inside its own process, an opt-in transport beside External Control over TCP. Every comparison made gives byte-identical outputs on both transports, the whole `events.jsonl` included: 121 of 121 `make held-equiv` cases and 312 timed runs. In process the held one-cell references are faster than over TCP on all seven rows, in 10 of 10 rounds each, by 1.19x to 1.47x (paired medians over both sessions; per session, by ratios of medians, 1.17x to 1.57x), and the `run-for` ones by 1.19x to 1.38x on six of seven rows (paired medians; nrf-feedback not resolved). Engine startup is 0.40 s slower in process (median paired difference, slower in 115 of 130 rounds; both sides fresh, without a pool; by inference, the TCP side played back a JIT startup profile and the in-process side had none; the cause was not isolated), so short runs at bb's defaults are not faster. By inference across programs, the held spike cell saves 27.6 µs per cell in process (paired median), about 35 % of the 79.5 µs the bare benchmark saved (its per-run means). bb's peak RSS now holds Renode (E3 typ over `make dms-home-rss`'s budget), and `--gdb`, the pool and the reconnect are not available in process.

**CPU placement (2026-12-23).** See [cpu-placement.md](cpu-placement.md): most of a light held cell is the wake-up of threads on other CPUs (12-15 µs each, about six per spike cell on a 4-CPU VM). With every thread of a held run on one CPU, the spike's cell falls from 161 to 33 µs over External Control on 1.17.0 and from 127 to 28 µs in process on 1.17.1 (means; one CPU from the start of the process, where a product would place the threads after Renode's startup). A prototype, `bb run --cpu-placement`, makes single one-cell runs 1.4x to 2.5x faster in total time (E3 typ 5.3x, N = 2) on Renode 1.17.0, byte-identical in every gate run with it. Runs at bb's defaults are not placed and gain nothing, and the baseline host was not measured. It is neither merged nor pushed; adopting it is the approver's decision. A drive without thread hand-overs in process was designed and tried in a standalone program, and stopped there: on top of placement it would save an estimated 15-17 % of E3 typ and tenths of a second on the other rows.

**Decision point C**

If in-process handoff is about 10-45 µs and throughput matches Renode, O3a dominates O1 on speed. Then O3b is the later, cheaper rollback, and the analog-bound class is decided by experiment 3 (O1d/O3c) or by an own solver (O4), which only ever comes after O3a.

**Questions that need no code**

- Would the approver accept a snapshot method on the `Device` trait? It changes every device's pinned hash.
- Should predictable peripheral outputs (`#smp`, PWM) get an output schedule promise before any rollback work?

**What carries forward whatever is decided:** the fork oracle validates any later ngspice patch; the hold plugin serves O0b and O1; the commit-buffer machinery serves O3b; the emulator prototype feeds O2, O3a, O3b, O3c and O3d; the forced-point measurement informs O1d, O3c and O4.

---

## 9. Sources

**Repository (repo, at 5942ce8)**

- `AGENTS.md`: invariants, rules, gate table, "Known bad ideas", H6 tier timings
- `spec/time-grant.md`: lines 59-132, 188-288, 341-347, 556-563
- `README.md`: lines 693-716 (cost table), 735-771, 828-844
- ADRs in `docs/adr/`:
  - `002-time-grant-protocol.md`: 200-201, 224-322
  - `003-cosim-speedup.md`: 71-172, 183-335, 406-453, 588-636, 736-750
  - `004-startup-time.md`: 84-158, 992-1005
  - `008-nrf52840-target.md`: 128-142, 969-977, 2522-2524; Amendments 4 and 7
  - `009-pi-fidelity.md`: 221-245, 532-534, 1395-1440
  - `013-project-run-modes.md`: 495-499
  - `014-multi-producer-quiet-grants.md`: 60-64, 101-110, 184-230, 292-315, 372-404, 540-575
  - `015-phase2-hardening.md`: D1-D5; Amendment 4 at 969-1158
- `docs/phase2-plan.md`: 309-335, 925-940
- `bbcore/src/engine.rs`: 73-281
- `bbcore/src/scheduler.rs`: 112-162, 724-852, 884-1103, 1316-1318, 1341-1525, 1689-1803
- `bbdev/src/lib.rs`: 134-153; `bbdev/src/engine.rs`; `bbdev/src/dms_mechanism.rs`: 248
- `bbbench/src/engine.rs`: 405-410
- `engines/analog-ngspice/src/lib.rs`: 1-57, 185-196, 246-312, 570-660, 914-990, 1066-1082, 1225-1450, 2140-2210, 2597-2736; `engines/analog-ngspice/src/ffi.rs`: 98-150
- `engines/cpu-renode/src/lib.rs`: 32-140, 1355-1395, 2195-2226, 2658-3259, 3524-3762, 4104-4575
- `engines/cpu-renode/src/ec.rs`, `protocol.rs`, `gdb.rs`, `manager.rs`, `pool.rs`
- `engines/cpu-renode/platforms/`: `bb_lookahead.cs`, `bb_nrf52_state.cs`, `bb_nrf52_pwm.cs`, `bb_nrf52_saadc.cs`, `bb_stm32f0_adc.cs`, `nrf52840-bb.repl`
- `examples/adc/board.cir`; `examples/adc/firmware/adc.c`; `examples/nrf-idd/bb.toml`
- `examples/dial-me-spinner/e3/board-step.cir`; `examples/dial-me-spinner/firmware/homing/src/main.c`
- `bbpkg/src/bexpr.rs`; `bbpkg/src/optsets.rs`; `spec/package.md`: 780-799
- `cli/src/main.rs`: 1505-1536, 1788-1830; `cli/src/elab.rs`: 1770-3019
- `tests/golden/`; `scripts/check_*.py`; `scripts/setup.sh`; `LICENSE`

**ngspice-42**

- `src/spicelib/analysis/dctran.c`: 68-131, 360-380, 399-489, 500-760, 800-1047
- `src/sharedspice.c`: 358-407, 494-711, 2302-2380
- `src/include/ngspice/sharedspice.h`: 130-135, 240-376
- `src/include/ngspice/cktdefs.h`: 66-330
- `src/frontend/spiceif.c`: 1350-1760
- `src/maths/ni/niiter.c`: 94-361; `src/maths/sparse/spfactor.c`: 200-356
- `src/spicelib/analysis/cktntask.c`: 143-145
- `src/xspice/evt/` (`evtbackup.c`, `evtload.c`, `evtaccept.c`, `evtcall_hybrids.c`)
- `src/xspice/cm/cm.c`: 402-485, 735-827
- `src/xspice/icm/digital/d_cosim/cfunc.mod`; `src/xspice/icm/digital/adc_bridge/`; `src/xspice/icm/digital/dac_bridge/`
- `src/include/ngspice/cosim.h`; `src/xspice/verilog/verilator_shim.cpp`
- `configure.ac`: 461-475; `COPYING`

**renode (v1.17.0)**

- `src/Renode/Network/ExternalControl/`: `ICommand.cs`, `ExternalControlSocket.cs`, `CommunicationHandler.cs`, `Message.cs`, `GPIOPort.cs`, `TimeElapsedCallbackCommand.cs`, `SystemBus.cs`
- `tools/external_control_client/lib/connection.c`
- `src/Plugins/CoSimulationPlugin/`; `src/Plugins/SystemCPlugin/`
- `CHANGELOG.rst`; `LICENSE`

**renode-infra (066a7f1)**

- `Main/Time/MasterTimeSource.cs`, `TimeSourceBase.cs`, `TimeInterval.cs`
- `Main/Core/Emulation.cs`, `EmulationManager.cs`, `Machine.cs`, `GPIO.cs`, `ExternalsManager.cs`
- `Peripherals/CPU/BaseCPU.cs`, `TranslationCPU.cs`
- `Cores/Arm-M/NVIC.cs`
- `Main/Peripherals/Memory/MappedMemory.cs`

**Other trees**

- renode-1.17.1: `CHANGELOG.rst`, `GPIOPort.cs`, `TimeSourceBase.cs`, `tools/external_control_client/include/renode_api.h`, `lib/connection_in_process.c` (https://builds.renode.io)
- tlib (167decf9): `exports.c`, `cpu-exec.c`, `include/callbacks.h`, `arch/arm/arch_callbacks.h`
- Xyce: `src/CircuitPKG/N_CIR_MixedSignalSimulator.h`, `N_CIR_Xyce.C`, `src/AnalysisPKG/N_ANP_MixedSignalManager.C`, `src/IOInterfacePKG/N_IO_RestartMgr.C`, `COPYING`

**URLs**

- Broman et al. 2013: https://www2.eecs.berkeley.edu/Pubs/TechRpts/2013/EECS-2013-153.pdf
- FMI: https://fmi-standard.org/docs/3.0.2/ and https://fmi-standard.org/assets/releases/FMI_for_ModelExchange_and_CoSimulation_v2.0.pdf
- Gomes et al.: https://arxiv.org/pdf/1702.00686
- Verilog-AMS LRM 2.4: https://www.accellera.org/images/downloads/standards/v-ams/VAMS-LRM-2-4.pdf
- VHDL-AMS tutorial: https://tams.informatik.uni-hamburg.de/vhdl/doc/P1076.1/tutdac99.pdf
- SystemC AMS User's Guide: https://www.accellera.org/images/downloads/standards/systemc/OSCI_SystemC_AMS_Users_Guide.pdf
- Nicol and Fujimoto: https://ntrs.nasa.gov/api/citations/19930006243/downloads/19930006243.pdf
- Quaglia: https://www.cs.mcgill.ca/~carl/statesaving.pdf
- Carothers et al.: https://sites.cc.gatech.edu/computing/pads/PAPERS/rc-pads99.pdf
- Jung et al. 2019: https://past.date-conference.com/proceedings-archive/2019/pdf/0086.pdf
- QEMU record/replay: https://www.qemu.org/docs/master/system/replay.html
- White et al.: https://www2.eecs.berkeley.edu/Pubs/TechRpts/1985/ERL-85-65.pdf
- Simbus: https://bmas.designers-guide.org/2004/papers/bmas04-martin.pdf
- syssimx: https://syssimx.readthedocs.io/en/stable/04_tool_integration/01_modelica/03_fmu_rollback_mechanism.html
- SimulIDE: https://raw.githubusercontent.com/Arcachofo/SimulIDE-dev/master/src/simulator/simulator.cpp
- Proteus: https://www.labcenter.com/simulation
- SpiceBind: https://raw.githubusercontent.com/themperek/spicebind/main/README.md
- ngspice master: https://raw.githubusercontent.com/imr/ngspice/master/NEWS and https://raw.githubusercontent.com/imr/ngspice/master/src/xspice/icm/digital/d_cosim/cfunc.mod
- Redis fork latency: https://redis.io/docs/latest/operate/oss_and_stack/management/optimization/latency/
- fork(2): https://man7.org/linux/man-pages/man2/fork.2.html
- dlopen(3): https://man7.org/linux/man-pages/man3/dlopen.3.html
- Apache/GPL compatibility: https://www.apache.org/licenses/GPL-compatibility.html
- VACASK benchmark: https://raw.githubusercontent.com/pepijndevos/VACASK/main/README.md
- Rust crates: https://docs.rs/rigless/0.8.0/rigless/ and https://docs.rs/sindr/0.3.2
- Engblom, "TLM Events": https://workspace.accellera.org/document/dl/10929

Scratch material from the research streams (among it a snapshot memcpy benchmark and an LU factorisation benchmark) was kept outside the repository and is not committed. The research modified no repository file.
