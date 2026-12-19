# ADR-003: Co-simulation speed-up (lattice-aligned grants, edge traces, binding-graph order, CPU lookahead)

- **Status:** Accepted (2026-11-08). Parts A, B and C are approved; see
  "Approver decisions (2026-11-08)" below, which answer the open questions.
  The plan is implemented in order, step by step, each step behind its gates;
  all ten steps have landed (step 10: Amendment 11).
  `spec/` changes only when the matching step of the plan lands (AGENTS.md:
  spec changes ship with their ADR). Deviations found while implementing are
  recorded as amendments at the end of this ADR. Amendment 13 (proposed
  2026-12-18, accepted 2026-12-18, decision 13 of the follow-up
  approval below): the held Renode drive for runs whose every grant is one
  lattice cell (research option O0b, `docs/research/o0b-results.md`); it
  revisits the rejected alternative "Held-sync Renode drive" for those
  runs only. Later amendments record its steps as implemented: Amendment
  14 (2026-12-18), held step 1; Amendment 15 (2026-12-18, HG8 recorded
  2026-12-19), held step 3, whose second commit makes `auto` `bb run`'s
  default; HG8 measured a saving from that switch, so it is kept.
- **Amends:** ADR-002 (D2 `t_safe`, D3 grant/order, D4 exchange, D6
  determinism, Amendments 2 and 3) and, with Amendment 13, ADR-010 (the
  `bb-test/0` run options of A5.1). Normative text changes:
  `spec/time-grant.md`, `spec/pin-model.md`, `spec/event-stream.md`
  (schema version 0 → 1); with Amendment 13, `spec/time-grant.md`,
  `spec/project.md` section 6, and `spec/test.md` section 1 with
  `spec/schema/test.schema.json`; with Amendment 15, the default drive's
  wording in the same three files.
- **Parts.** Approval can be given per part:
  - **Part A** (plan steps 1–4): engine-local cost cuts, the lattice, edge
    traces, binding-graph order, the loop cap and a feedback example. Part A
    needs no Renode internals.
  - **Part B** (steps 5–8): the CPU `quiet_until` promise and the analog-first
    early stop, which make an idle MCU cheap even when the board has feedback.
  - **Part C** (step 9): ADC inputs.
- **Evidence:** the profiling and prototype work of 2026-11-08. It covers the
  spike, a stand-alone Renode harness and a stand-alone ngspice harness, plus
  three prototypes: lattice + `quiet_until` lookahead, dependency-aware
  scheduling, and lean lockstep with held sync. All of it lives in scratch
  clones outside the repo. The Renode facts below were re-checked against the
  Renode 1.17.0 sources (`~/bbscratch-src/renode`). The ngspice facts come from
  ADR-002 Amendment 1 (`sharedspice.h`, `dctran.c`).

## Approver decisions (2026-11-08)

The human approver accepted Parts A, B and C. The answers below resolve the
numbered "Open questions for the approver" at the end of this ADR and are
binding on the implementation.

1. **Defaults.** `--max-quantum 10ms` and `--renode-quantum 10us`. 10 µs edge
   and input resolution is the Phase 1 fidelity default.
2. **Sub-cell pulses.** Deliver every transition at `ceil_L(t)`, in order (the
   proposal). They are not collapsed into the final level.
3. **Renode internals.** Part B may rely on Renode 1.17.0 internals
   (reflection over `NVIC.pendingIRQs` and `TimeSourceBase.delayedActions`,
   the WFI hook), given the self-test fallback and the wake audit. Renode
   stays pinned to 1.17.0.
4. **ADC model.** Prefer an existing Renode ADC model on another STM32
   platform for the ADC demo; verify it in the 1.17.0 install first (for
   example `STM32_ADC_Common`, or the F0/G0/F4 platforms). Write a minimal
   in-repo STM32F1 ADC peripheral only if no existing model works.
   *(Superseded for the STM32F072 board by ADR-005 approver decision 1,
   2026-11-08: Breadboard writes its own ADC model, `BbStm32F0Adc`.)*
5. **Schema bump.** event-stream v1 and regenerating the `events.jsonl`
   golden hash are approved.
6. **+1 fs convention.** Accepted: a genuine write exactly on a lattice point
   is reported 1 fs late.
7. **`--max-quantum`.** Keep the name; it becomes a pure grant cap, with no
   rename and no warning. The change of meaning is documented (CLI help,
   README, spec).
8. **ngspice handoff spin.** Ship it, default off.
9. **Plugin delivery.** Resolve during step 5 (prebuilt assembly vs. compile
   per run and cache). The default plugin address 0x5FFF0000 is acceptable.
10. **Scope.** All parts are approved. Implement them in plan order, each
    step behind its gates.

### Follow-up approval (2026-12-18)

Recorded after the human approver reviewed the unified-engine research
(`docs/research/unified-engine.md`, `docs/research/phase-a-results.md`)
and the O0b spike (`docs/research/o0b-results.md`).

11. **The byte-gated one-cell references stay the definition of a correct
    result** (the research's decision point B,
    `docs/research/unified-engine.md`, "Decision point B, for the
    approver"). No speed-up that changes a result is adopted, such as
    ngspice's TMAX at 10 L (`docs/research/phase-a-results.md`, section 1,
    item 3).
12. **The held Renode drive (research option O0b) is adopted.** This ADR is
    amended first (Amendment 13), and that amendment is approved before
    any adoption code. Renode stays pinned to 1.17.0.
13. **Amendment 13 is approved**, with its open points decided as follows:
    the default (1): staged, `run-for` stays the default until the
    standing gate, and the switch to `auto` lands only if HG8 measures a
    saving from the switch alone; held leases (2): none, a held run starts
    Renode fresh; the gain gates (3): their one-cell sides, the
    `cost-table-*` targets included, are pinned to `--renode-drive
    run-for`, held rows are added to the cost table, and `make dms-home`'s
    typ reference stays `run-for`; golden regeneration (4): with
    `--renode-drive run-for`; `run.json` (5): `renode_drive: "held"` only
    on held runs, with `spec/project.md`'s definition of `options`
    widened; the static brown-out rule (6): accepted, covering W1 and W2;
    the order paragraph in `spec/time-grant.md` (7): added; tiers and
    budgets (8): HG1 in `cargo-test`, HG2 and HG3 in `make test` from step
    3, HG4 nightly from step 1, HG7 and HG8 measurements; names and dates
    (9): as proposed, dated 2026-12-18. The approver gave these answers by
    approving the amendment with the recommended option on every open
    point. The held drive may rely on Renode 1.17.0's undocumented
    External Control behaviour (nested requests in
    `CommunicationHandler.HandleRequestsUntilResponse`, a hold released by
    the first response, one hold per registration), given the byte gates,
    the `renode.log` check with its negative controls, and the pin; a
    Renode upgrade must pass the held gates (as decision 3 does for Part
    B). *(2026-12-18, after held step 1: the static brown-out rule (6)
    reaches further than W1 and W2, because every nRF52840 at `pi` binds
    the brown-out view (Amendment 14, departure 8). The approver accepted
    the clause with that full scope: 20 one-cell references keep the
    `run-for` drive, W1's 8 (16 000 cells), W2's 4 (44 000), E1 on the
    system's 2 (24 000), `pi-glue`'s 3 (27 200) and `pi-idd`'s 3 (60 000),
    171 200 cells in all, in place of W1's and W2's 12 references and
    60 000 cells. A narrower rule still needs its own amendment.)*
    *(2026-12-19, after held step 3: HG8 ran on a 4-CPU VM, not the
    baseline host, and measured both `make baseline` and `make nightly`
    shorter with `auto` than on the standing-gate commit, so the switch to
    `auto` is kept (Amendment 15, "HG8"). HG8 departed from two of its
    own conditions: a container restart split its session between its two
    pairs of nightlies (the second pair ran about 6.5 hours later, on
    another kernel build), and read-only agents of another track ran on
    the host during four of the six counted `make baseline` rounds and
    the first pair of nightlies, so the host was not idle for all of it.
    The session before the restart alone, `make baseline` (N = 3) and the
    first pair, shows both tiers shorter. Its figures are to be measured
    again on the baseline host.)*

## Context

### The problem

`make spike` simulates 500 ms in 50 000 grants at the default 10 µs
`--max-quantum`. It takes 25–57 s of wall time depending on host load (README:
39.1 s, 0.73 ms per grant). The design doc's goal is that an idle MCU should
cost almost nothing. Phase 0 does not meet it.

### Where the time goes

10 µs grants, cross-check on, lightly loaded host. 25.4 s total: 2.24 s startup
plus 23.16 s simulation, which is 463 µs per grant.

| Component | Per grant | Share of sim time |
| --- | --- | --- |
| Renode `RUN_FOR` | 275 µs | 59 % |
| Renode `GET_TIME` cross-check | 69 µs | 15 % |
| Renode GPIO `GET_STATE` cross-check | 65 µs | 14 % |
| ngspice, total | 44 µs | 9.5 % |
| ↳ condvar handoffs, kernel→solver and solver→kernel | 17.4 + 15.5 µs | |
| ↳ solver work and vector reads | 10.5 + 2.4 µs | |
| Kernel | 8.8 µs | 1.9 % |

- **Most of the cost is fixed per call, not computation.** System time (13.6 s)
  exceeds user time (9.4 s). Emulation and SPICE solving are each under 3 %.
- **A `RUN_FOR` costs about the same whatever its length.** It takes 341 µs for
  10 µs and 350 µs for 1 ns. Each call creates and joins an OS thread for the
  CPU: 2014 threads for 2000 calls. Any request round trip costs about 65 µs.
- **Renode's internal sync points are cheap.** One 500 ms `RUN_FOR` with a
  10 µs global quantum takes 0.39–0.52 s, about 8–10 µs per sync point.
- **ngspice is cheap on its own.** `ngspice -b` on an equivalent netlist takes
  0.11 s for 50 536 points.
- **The cross-check costs 29 % and changes nothing.** `--no-verify` output is
  byte-identical.

### What decides correctness

These facts were measured and checked in source. They are why simply raising
`--max-quantum` is wrong.

1. **Renode's results depend on its sync-point sequence, not on where grants
   end.**
   - Sync points fall every global quantum, plus wherever timer limits stop a
     sleeping CPU. A `RUN_FOR` that ends between two of them shifts every later
     one.
   - Today `--max-quantum` *is* Renode's global quantum, so changing it changes
     firmware timing. 70 µs grants moved the first edges by 10 ns, and
     7/13/9.999 µs grants moved them by up to 23 ns.
   - Grants that are multiples of a fixed 10 µs Renode quantum reproduced the
     10 µs edge list exactly at 70 µs, 1 ms, 10 ms and mixed 10–2290 µs grants.
2. **GPIO stamps are sync-slice accurate, not instruction accurate.**
   - `GPIOPort.cs:97` stamps every GPIO event with
     `MasterTimeSource.ElapsedVirtualTime`, which is the last sync point.
   - A busy-loop firmware's edges landed on multiples of the quantum: 860 000 ns
     at a 10 µs quantum, 800 000 ns at 100 µs, 0 ns at 1 ms, and all 0 at 20 ms.
   - The spike only looks exact because a sleeping CPU syncs at each timer
     expiry. So Renode's quantum is a fidelity setting and must stay small even
     when grants grow.
3. **Renode paces idle firmware to the host clock unless told not to.**
   `BaseCPU.cs:812-819` sleeps on the host while the CPU is in WFI. It then
   sets the number of instructions to skip from the host's measured
   `intervalSlept`, unless `AdvanceImmediately` is set.
   - That is a host-timing dependence. It is invisible in short grants and real
     in long ones.
   - `emulation SetGlobalAdvanceImmediately true` exists
     (`MonitorTimeExtensions.cs:48`). Output stayed byte-identical with it, and
     a 500 ms `RUN_FOR` dropped from 563 ms to 74 ms.
4. **ngspice's step sequence follows `TMAX`, which today is
   `min(max_quantum, sample period)`.** At `--max-quantum 1ms --sample-rate
   1kHz` (the README's "cheap" setting), `TMAX` becomes 1 ms, and `check_spike`
   now fails: LED_A edge spacing came out at 48.93 ms.
5. **One edge per pin per grant.** 50 ms grants fail with "more than one edge
   inside grant".
6. **Latent bug.** `RenodeEngine::apply_inner` calls `gpio_set_state` as soon as
   it is called, at the grant start `p`, and ignores `edge_time`. That violates
   `spec/time-grant.md` Advance step 1, "must apply the transition at
   `edge_time`". It would apply an analog→MCU input up to a full grant early. No
   Phase 0 board has MCU inputs, so it has never fired.
7. **The External Control API has no lookahead primitive.**
   - The command set is CHECK_VERSION, RUN_FOR, GET_TIME, GET_MACHINE, ADC,
     GPIO, SYSTEM_BUS, TIME_ELAPSED_CALLBACK, SPI and CAN_BUS (`ICommand.cs`).
     There is no run-until-event command.
   - TIME_ELAPSED_CALLBACK sends a blocking `SendRequest` at every sync point
     and has no unregister path, only `Dispose`.
   - `protocol.rs` classifies messages by id bit 15. Renode's own callback
     events carry 0x8001, so they would be misrouted.
     *(Amendment 13: since D1.3 messages are classified by command type,
     and since ADR-015 D5, with Renode as the client, its callback events
     carry ids with bit 15 clear. The callback's registration lives on one
     connection: a reconnect disposes it.)*
8. **The Phase 0 platform has no ADC.** Renode 1.17.0's
   `platforms/cpus/stm32f103.repl`, which the repo's platform file includes,
   contains no ADC peripheral (0 matches). GPIO→EXTI routing does exist, through
   `afio` (`[0-15] -> exti@[0-15]`).

## Decision

The kernel stays a **global, conservative lockstep**:

- every engine is at the same `now` between iterations;
- no engine runs past the grant;
- there is no rollback.

Four changes make grants long without changing any output.

### D1. Mandatory engine-local cost cuts (Part A)

1. **AdvanceImmediately is mandatory.** The Renode engine always issues
   `emulation SetGlobalAdvanceImmediately true` and has no option to turn it
   off. This is a determinism fix, not tuning (Context fact 3).
2. **The cross-check becomes `Verify::{Every, Edges, Final}`, default `Edges`.**
   - `Edges` runs `GET_TIME` and `GET_STATE` only on grants that carried an edge
     or an input, and at the end of the run.
   - `Every` is today's behaviour and runs in one CI job.
   - Checks are pure reads, so outputs do not change.
3. **`protocol.rs` classifies messages by `CommandType`, not by id bit 15.**
   - A unit test replays a byte stream that contains an event with id 0x8001.
   - `sysbus_read_u32s` and `sysbus_write_u32` are added for Part B.
4. **ngspice handoff spin (optional).** The engine spins briefly on an atomic
   sequence number before falling back to the condvar. It is bounded by
   `NgspiceConfig.handoff_spin`, which defaults to 0. It only matters while
   grants are short, in loop lockstep. Spinning changes only when a thread
   wakes, never what it computes.

### D2. The lattice: Renode's quantum becomes run configuration (Part A)

- **The lattice `L`.** `Engine::grant_lattice()` returns the step on which an
  engine's grant boundaries must fall. For Renode that is its global quantum,
  `--renode-quantum`, default 10 µs, which is no longer tied to `--max-quantum`.
  `L` is run configuration, like the seed: changing it changes results.
  - It is the firmware-timing and edge-stamp resolution.
  - It costs about 8–22 µs of wall time per sync point, so a 1 µs lattice costs
    roughly 5–11 s per 500 ms.
- **Validation and rounding.**
  - All declared lattices must be equal; Phase 1 allows only one CPU engine.
  - `max_quantum`, `loop_quantum`, `t_end` and an aligned `event_sampling`
    period must be multiples of `L`. Otherwise the run fails with a `Config`
    error.
  - The kernel computes `g` as today, then rounds it down: `g := floor_L(g)`.
    Rounding down is always safe, because the result is still at or below
    every `t_safe`.
  - If `floor_L(g) <= now`, the run fails with
    `SchedError::Lattice { engine, now, t_safe }`. The remedy is a smaller `L`
    or a fix to that engine's `t_safe`. The kernel never clamps silently.
- **What an edge time means.**
  - `edge_time` is the producer's best-known time of the change. For Renode it
    is the sync point that opens the slice in which the write executed. The
    true instruction time lies in `[edge_time, next sync point)`.
  - The spec restates "edges applied at true time" as "applied at the
    producer's reported `edge_time`". The producer's resolution is part of its
    model (Renode: one slice, at most `L`).
- **The lattice +1 fs rule** (replaces the Renode relabelling from ADR-002
  Amendment 3). Let `s` be Renode's ns stamp converted to fs.
  1. If `s` is a multiple of `L`, the write happened *after* the re-sync at
     `s`, and the engine reports `s + 1 fs`. This applies whether or not `s` is
     also a grant boundary.
  2. Otherwise `s` is a limit-driven sync point (a timer expiry that stopped a
     sleeping CPU, such as the spike's 499.99987 ms edge), and the engine
     reports `s` exactly.
  3. An event stamped exactly at the grant end `g`, which is a lattice point,
     belongs to the next grant by rule 1. The engine carries it over and
     reports it at `g + 1 fs` in the next grant. `read_outputs` at `g` reports
     the old level, and `Verify` accounts for carried events.
  4. A write that genuinely happens exactly on a lattice point is reported
     1 fs late. That is a documented convention.

  The rule depends only on `s` and `L`, never on where grants end. That removes
  the 70 µs anomaly, where the first five edges came out at 50 ms instead of
  50 ms + 1 fs. The spike's current edge list (k·50 ms + 1 fs, then
  499.99987 ms) is reproduced unchanged.
- **Renode applies inputs at `ceil_L(t)`, never early.** This fixes the latent
  bug (Context fact 6).
  - Any input transition at time `t` takes effect at `ceil_L(t)`, the first
    sync point at or after `t`, which is the earliest Renode can observe it.
  - When `apply_input_trace` delivers transitions with `t > now` before an
    advance, the engine splits its own `advance_to(g)` into `RUN_FOR` segments
    that end at each distinct `ceil_L(t)`. It sends `SET_STATE` (or ADC
    `SetValue`) while paused there. This splitting is internal to the engine:
    every segment ends on the lattice, at or before `g`, so it is not a
    free-run.
    *(Amendment 13: in the held drive, used only when every grant is one
    lattice cell, one `RUN_FOR` covers a chunk of cells, a "segment end"
    is a hold at a lattice point inside it, and the inputs are sent while
    Renode is held there.)*
  - **Several transitions on one pin within one cell** (a sub-cell pulse) are
    *all* sent, in order, at `ceil_L(t)`. They are not collapsed into the final
    level.
    - `STM32_EXTICore.CanSetInterruptValue` latches pending on the configured
      edge, so an edge-triggered EXTI still sees the pulse.
    - Polling firmware sees only the final level, which matches what a real
      synchronizer sampling at `ceil_L(t)` would see.
    - This needs approval: see Open question 2.
- **ngspice steps on the lattice, whatever the partition.** Context fact 4
  shows why.
  1. **`TMAX`:** `TMAX = L`, or a board-declared value that divides `L`. It no
     longer derives from `max_quantum` or the sample rate.
  2. **Step clamp:** `clamp()` limits every step to the next lattice point as
     well as the grant end and ramp corners. The solver then has an accepted
     point at every lattice point.
  3. **Breakpoint release:** a ramp's corners are passed to `ngSpice_SetBkpt`
     only from the sync callback, at the lattice point `kL` that opens the cell
     `(kL, (k+1)L]` containing the ramp's `edge_time`. This is exactly when a
     one-cell run sets them, while parked at the cell start. It avoids
     ngspice's own breakpoint handling (`CKTsaveDelta`) seeing them earlier in
     a long grant.

  Ramp values are a pure function of `t`, and a ramp is never evaluated past
  its start before it exists, so the solver gets the same calls with the same
  arguments in a one-cell run and a long-grant run. Partition independence then
  holds by construction rather than by observation. It is gated by a raw
  solver-point dump.

### D3. Edge traces and binding-graph order (Part A)

- **Traces.**
  - An engine may report every output change in `(p, g]` as an ordered trace
    through `read_output_trace`, with any number of transitions per pin.
  - Consumers receive the transitions on their inputs through
    `apply_input_trace` before they advance.
  - The default `apply_input_trace` calls `apply_inputs` once per transition,
    in order, so existing engines keep working. ngspice already queues a ramp
    per edge.
  - Engines that do not implement `read_output_trace` keep the one-change-per-
    pin rule.
- **Analog → digital crosses as a digital trace.**
  - When a net driven by an analog engine is loaded by a `digital_in` pin, the
    *producing* engine applies `DigitalIn::threshold` (hysteresis: from Low,
    High once `v >= vih`; from High, Low once `v <= vil`) at each accepted
    solver point.
  - At a level change, the crossing time is linearly interpolated between the
    two straddling points and rounded up to whole fs. It is emitted as a
    `Digital` transition. This is a pure function of the solver points, which
    D2 makes partition independent.
  - The cost: a glitch that starts and ends between two solver points, which
    are at most `TMAX = L` apart, is missed.
- **Order comes from the bindings, not from registration.**
  1. At the first `run()`, the kernel builds the binding graph: an edge j→i
     when an output of j drives a net that i reads.
  2. It computes strongly connected components (SCCs) and orders them with
     Kahn's algorithm, breaking ties by the lowest registration index.
  3. Inside an SCC, lattice-bound engines (`grant_lattice().is_some()`) come
     first, then registration index.

  **Why lattice-bound first loses nothing.** A lattice-bound consumer applies
  an input at `ceil_L(t)`. In a one-cell grant `(p, p+L]`, that is `p+L = g`
  for any `t` in the cell. So it makes no difference whether the consumer runs
  before or after the producer within the cell. Putting it first gives every
  analog consumer its edges at their true time.

  The "register producers before consumers" rule in AGENTS.md is removed.
  Swapping registration order must give byte-identical output, and step 4 has a
  gate for it.
- **Event tie order is fixed by registration index.** Boundary records are
  stably sorted by `(t_fs, registration index, pin)`, never by plan order. In
  Part B the plan order can change from grant to grant, and records must not
  depend on it.

### D4. Grant rule (Part A) and the loop cap

`t_safe` for an engine that reports a complete trace is `Time::MAX`. That means
"I report everything", not "I am idle". In Part A, Renode returns it. ngspice
already returns `MAX`.

```
g = min( t_safe_i,                         // as today
         next aligned sample,              // only aligned probes; bb uses sampled probes
         now + max_quantum,                // bb default 10 ms (was 10 us)
         now + loop_quantum   if the binding graph has a cycle (non-trivial SCC or self-loop),
         t_end )
g = floor_L(g);  if g <= now -> SchedError::Lattice
```

- **`max_quantum`.** Default 10 ms in `bb`. It bounds the wall time of a single
  `RUN_FOR` against the 120 s I/O timeout and Ctrl-C, bounds memory for
  buffered traces, and bounds output latency. On an error, every record of the
  grants already completed is flushed before the error returns.
  *(Amendment 13: in the held drive one `RUN_FOR` covers a chunk of K cells
  and bb waits for one hold per cell, so the I/O timeout bounds one cell;
  with a chunk in flight an error kills Renode.)*
- **`loop_quantum`.** It defaults to `L`, so a board with feedback runs today's
  one-cell lockstep in the order D3 gives, which is correct.
  - The cap comes from the graph, not from registration order. An acyclic
    analog→MCU board (ngspice first) gets long grants, and Renode applies each
    input at `ceil_L(t)`.
  - Part A gives a feedback board only the D1 savings.
- **`limited_by`.** It gains `loop_quantum`. In Part B it also gains
  `stop:<engine>`; a grant shaped by a `quiet_until` reports `engine:<name>`.
  Tie-break order: engines by registration index, then `sample`, then
  `loop_quantum`, then `max_quantum`, then `t_end`.

**Spike under Part A:** one cycle-free edge U1→ngspice, `L = 10 µs`,
`max_quantum = 10 ms`, so 50 grants. In each grant, Renode makes one 10 ms
`RUN_FOR` and reports its trace, and ngspice advances with every ramp already
loaded.

### D5. CPU lookahead for feedback boards (Part B)

Part B lifts the loop cap for a grant, but only while a CPU proves that it is
quiet.

- **`quiet_until(now) -> Time` (`now` = no promise).** It is a stronger, separate
  promise than `t_safe`: if the engine's inputs stay constant, its outputs stay
  constant on `(now, quiet_until)`.
- **Renode implementation.** A read-only C# peripheral, `bb_lookahead`, mapped
  at a configurable unused address (default 0x5FFF0000). One `SYSTEM_BUS` read
  of 8 dwords per Query returns the values Renode's own WFI fast-forward uses
  (`BaseCPU.cs:771/809/933`):
  - in-WFI, tracked by `TranslationCPU.AddHookAtWfiStateChange`;
  - NVIC pending, the private `pendingIRQs` set read by reflection, never the
    side-effecting `FindPendingInterrupt()`;
  - queued synced-state actions, `TimeSourceBase.delayedActions` on the local
    and master time sources;
  - `IsHalted`;
  - `BaseClockSource.NearestLimitIn`, which covers SysTick, every
    `LimitTimer` including `STM32_Timer` compare channels, and
    `ScheduleAction`;
  - the clock-source time.

  The promise is `clock + NearestLimitIn` when all of these hold: the CPU is in
  WFI, nothing is pending or queued, it is not halted, a limit exists and the
  clock equals Renode's time. Otherwise there is no promise.
  - **Arming** goes through a monitor call in the generated script. Firmware
    writes to the block are ignored and logged.
  - **Self-test at startup.** It requires exactly one machine, one
    `TranslationCPU` and an NVIC, both reflected fields present, and no
    UART/socket host backends. If any check fails, the engine logs it and
    returns `now`, so the board falls back to the Part A cap.
  - **Hook use.** The WFI hook changes a tlib setting
    (`TlibSetCpuWfiStateChangeHookPresent`), so the hook is armed in *every* run
    of a board that loads the plugin, including `--lookahead off` reference
    runs. Only cyclic boards load the plugin.
  - **Startup cost.** The plugin is precompiled and cached (Open question 9).
    Gate: startup within 0.3 s of a run without the plugin.
- **Per-grant plan when lookahead is on.**
  1. Let `G = floor_L(min(t_safe_i, now + max_quantum, t_end, quiet_until_c))`
     for the quiet candidates `c`. The quiet set is
     `Q = {c : floor_L(quiet_until_c) >= G}`.
  2. Remove the out-edges of every engine in `Q`. The long grant `(now, G]` is
     allowed only if all four of these hold:
     1. the remaining graph is acyclic;
     2. every producer of a net read by an engine in `Q` has
        `can_stop_early() == true`;
     3. there is exactly one such producer;
     4. that producer is first in the topological order of the remaining graph
        (ties by registration index).

     Otherwise `g = now + loop_quantum` with the D3 order, which is Part A
     behaviour.
  3. **Early stop.** The first engine runs `advance_until(G, watch)`, where
     `watch` is the set of its output pins that feed `Q`. It returns `r`, the
     first lattice point at or after the first transition on a watched pin, or
     `G` if there is none. Every later engine then advances to `r`. When
     `r < G` the grant record says `limited_by: "stop:<engine>"`.

     Renode has no run-until-event primitive, so `RenodeEngine::can_stop_early`
     is `false`. MCU→MCU feedback therefore always falls back to one-cell
     grants.
  4. **Promise audit.**
     - The plugin records a WFI-exit counter and the timestamp of the first
       exit since the last Query.
     - After a quiet grant reaching `r`, the engine must have had no WFI exit
       at a time `< r` and no output transition in `(now, r]`. Otherwise the
       run fails with `SchedError::PromiseBroken { engine, promised, at }`.
     - The audit catches wakes that produce no edge: a wake that reads an input
       or arms a timer and goes back to sleep.
  5. **Query back-off.** A Query costs 0.3–0.7 ms. After `k` consecutive Queries
     with no promise, the next `min(2^k, 64)` one-cell grants skip the Query.
     A promise resets `k` to 0. The back-off depends only on simulated history.
     It changes only grant records, because lookahead never changes outputs
     (see Determinism).
- **ngspice `advance_until`** (`can_stop_early = true`). It runs with the
  lattice clamp and the thresholded outputs from D3. When a watched pin's
  thresholded level changes at a solver point, the engine computes `t_x`, keeps
  stepping to `L* = ceil_L(t_x)`, and parks there.
  - D2 puts a solver point on every lattice point, so `L*` is always a real
    park point.
  - Its inputs from `Q` are constant by the promise, so it computes exactly
    what a one-cell run computes.

### D6. ADC (Part C)

*Amended by ADR-005 (D3, D5): on Breadboard's ADC model the push key is the
12-bit code with the raw microvolts delivered, the pushes are timed inputs,
and the `adc_in` pin is a sampled input that the code-change watch no longer
watches. The stock model (`bb run --adc-model stock`) keeps this section's
rules.*

- **New pin model.** `adc_in{vref, bits}` is added to `spec/pin-model.md`. It
  is a *push* model: the producing analog engine emits a transition, carrying
  `Analog{volts}` at the lattice point, only at lattice points where
  `code = floor(v / vref · 2^bits)` changes.
- **Delivery.** Renode applies each transition with External Control ADC
  `SetValue(channel, value)` (`ADC.cs`) at that lattice point, splitting its
  `RUN_FOR` as in D2. A conversion then sees the value from the latest lattice
  point, at most `L` old. That is exactly what one-cell lockstep gives.
- **Lookahead.** In Part B, ADC-bound pins are watched like digital inputs, with
  a code-change watch. A code change can affect a quiet CPU through the analog
  watchdog interrupt, so it is an input change.
- **Rejected:** the pull model, in which a bus-read callback advances ngspice
  mid-grant (see Rejected alternatives).
- **Blocker:** Part C needs an ADC model for the platform (Context fact 8; Open
  question 4).

## Exact changes (described, not applied)

### `bbcore` (`engine.rs`, `signal.rs`, `scheduler.rs`)

```rust
// signal.rs (new)
pub struct Transition { pub t: Time, pub pin: String, pub signal: PinSignal }

// engine.rs: Engine gains (all defaulted; existing engines and mocks compile unchanged)
fn grant_lattice(&self) -> Option<Time> { None }                        // Part A
fn read_output_trace(&mut self) -> Result<Option<Vec<Transition>>, EngineError> { Ok(None) }
    // Some(trace): every change in (p, now], ordered by t, any count per pin;
    // the last entry per pin equals read_outputs(). None: legacy one-change rule.
fn apply_input_trace(&mut self, trace: &[Transition]) -> Result<(), EngineError> {
    // default: for each entry in order, apply_inputs(snapshot as of that entry)
}
fn quiet_until(&mut self, now: Time) -> Time { now }                    // Part B
fn can_stop_early(&self) -> bool { false }
fn advance_until(&mut self, t: Time, watch: &[String]) -> Result<Time, EngineError> {
    self.advance_to(t).map(|()| t)   // only called when can_stop_early() is true
}
// EngineError gains PromiseBroken { promised: Time, at: Time }.

// scheduler.rs
pub struct SchedulerConfig {
    pub max_quantum: Time,            // bb default 10 ms
    pub loop_quantum: Option<Time>,   // None = the lattice
    pub lookahead: bool,              // Part B; default false until step 8
    pub log_grants: bool,
    pub event_sampling: Option<EventSampling>,
}
// SchedError gains Lattice { engine, now, t_safe } and PromiseBroken { engine, promised, at }.
// Limiter gains LoopQuantum and Stop(usize).
// New: Plan { order: Vec<usize>, cyclic: bool } built once from bindings (Kahn, SCCs);
//      per-grant plan when lookahead is on (D5).
// probe.rs: VcdWriter::sampled(period). Analog reals are written at sample
//      instants through the sampler and digital wires at every trace entry, so
//      the VCD does not depend on the partition. The sampler reads digital
//      nets from the trace.
```

### Engines and CLI

- **`engines/cpu-renode`**
  - `RenodeConfig { quantum /* = L */, verify: Verify, lookahead: LookaheadCfg }`.
    `quantum` no longer comes from `--max-quantum`.
  - AdvanceImmediately is always on.
  - The lattice +1 fs rule, with carry-over of events stamped at `g`.
  - `apply_input_trace` with the `ceil_L` split, delivering every transition.
  - `read_output_trace`, and `t_safe = MAX`.
  - `protocol.rs` classifies messages by type and gains sysbus reads and
    writes.
  - `platforms/bb_lookahead.cs` (Part B).
- **`engines/analog-ngspice`**
  - `TMAX = L`, the lattice clamp in `clamp()`, and breakpoint release from the
    callback.
  - Thresholded (`digital_in`) and `adc_in` output bindings producing traces.
  - `advance_until` with park at `ceil_L(t_x)`, and `handoff_spin`.
- **`cli`**
  - New flags: `--renode-quantum 10us`, `--lookahead off|on` and
    `--verify every|edges|final`.
  - `--max-quantum` changes meaning ("cap on one grant") and its default to
    10 ms.
  - `--no-verify` becomes an alias for `--verify final`.
  - The board parser accepts `model=digital_in vih= vil= cin=` (and
    `model=adc_in` in Part C).

### `spec/time-grant.md` (diff-like)

- **Header:** cite ADR-003.
- **Definitions:**
  - `+ lattice L`: every boundary is a multiple of `L`.
  - `+ binding graph, plan order` (D3).
  - `+ trace`.
  - `+ loop_quantum`.
  - `+ quiet_until` (D5), defined separately from `t_safe`.
  - `~ t_safe`: "reports every output change in `(now, g]` at `g`, as an
    ordered trace (any number per pin) or, for legacy engines, one change per
    digital pin".
  - `~ edge_time`: "the producer's reported time of the change, at the
    producer's resolution (Renode: the sync slice, at most `L`)".
- **Grant row:** `g = floor_L(min(t_safe_i, next_sample, now+max_quantum,
  now+loop_quantum [cyclic graph, no quiet cut], t_end))`, plus the D5 quiet
  rule.
- **Invariant 1 (no free-run):**
  - `advance_to(t)` only with `now < t <= t_safe` and `t` on the lattice.
  - `advance_until` returns `r` with `now < r <= t`, where `r` is on the lattice
    or equals `t`. Every later engine is then advanced to `r`.
  - Advancing a producer before a quiet consumer is not a free-run.
- **Invariant 2:** add the `loop_quantum` term and the D4 tie-break order;
  rounding to the lattice follows the min.
- **Invariant 3 (lockstep):** every engine reaches the same boundary each
  iteration, in plan order, never concurrently.
- **Invariant 5:** per pin, trace times are strictly increasing within
  `(p, g]`, levels alternate, and the last entry equals the boundary value.
  Legacy engines keep the old rule.
- **New invariant 7:** every boundary and `t_end` is a multiple of `L`.
- **New invariant 8:** a broken quiet promise, meaning an output transition or
  a CPU wake before the grant's reached boundary, is a `PromiseBroken` error.
- **Advance:**
  - "registration order" → "plan order";
  - pre-advance delivery passes the trace;
  - a lattice-bound consumer applies inputs at `ceil_L(t)`, never early;
  - add the early-stop step.
- **Exchange step 4:** sort by `(t_fs, registration index, pin)`.
- **Sampled probes:** the VCD is sampled too, and digital samples come from the
  trace.
- **Examples:**
  - Example 1: separate the Renode quantum from the grant.
  - Example 2: replace it with lattice-aligned 10 ms grants.
  - New example 3: the feedback sequence below, Part A and Part B.
- **"What engines MUST NOT do":**
  - Renode advances only by `RunFor` to lattice points and runs with
    AdvanceImmediately;
  - inputs are never applied before `ceil_L(t)`;
  - remove "register producers first".

### Other specs and docs

- **`spec/pin-model.md`**
  - `digital_in`: thresholding is done by the producing analog engine over its
    solver points (D3).
  - `digital_out`: the ramp starts at `edge_time` (Amendment 2 already does this
    in code; the text still says "boundary").
  - New `adc_in` (Part C).
- **`spec/event-stream.md` → schema version 1**
  - `limited_by` gains `loop_quantum` and `stop:<engine>`.
  - `pin_edge` may repeat a net within one grant.
  - The tie order is defined by registration index.
- **AGENTS.md and README:** cost table; drop the "register producers first" bad
  idea; add "a `RUN_FOR` that ends off the lattice" as a bad idea; drop the
  cheap-config caveat.

## Determinism argument

1. **Renode.**
   - Its results are a function of its sync-point sequence and of when inputs
     arrive (ADR-002 D6.5).
   - Sync points are the lattice plus limit-driven syncs. Both are functions of
     emulation state, not of grant length, *provided* every `RUN_FOR` ends on
     the lattice (D2). So a run with any lattice-aligned partition passes
     through the same sync points as a one-cell run.
     *(Amendment 13: the held drive's holds are synced-state actions at
     lattice points; they add or move no sync point, and its `RUN_FOR`s
     end on the lattice too.)*
   - Inputs take effect only at lattice points, `ceil_L(t)`, as they
     effectively do in one-cell lockstep.
   - AdvanceImmediately removes the only host-time input (`BaseCPU.cs:812-819`).
   - `GET_TIME`, `GET_STATE` and the plugin reads are pure. The plugin reads
     private sets and never calls `FindPendingInterrupt()`.
2. **ngspice.** `TMAX = L`, the lattice clamp, breakpoint release at the cell
   start and pure ramp evaluation give an identical sequence of
   `GetSyncData`/`GetVSRCData` calls and arguments for every partition (D2). So
   the solver points are identical by construction.
3. **Kernel.**
   - Every decision is `u64` arithmetic.
   - The plan comes from bindings in `BTreeMap`s and Kahn's algorithm with
     index ties.
   - Traces are `Vec`s in emulation order.
   - Records are sorted by `(t_fs, registration index, pin)`.
   - The query back-off is a function of simulated history.
4. **Lookahead changes only the partition.**
   - By points 1 and 2, outputs do not depend on the partition.
   - The audit (D5.4) proves each quiet grant met its promise. A quiet CPU
     computes nothing during the grant, so letting ngspice go first sees
     exactly the constant inputs a one-cell run would have.
   - The early stop parks at the same `ceil_L(t_x)` at which a one-cell run
     delivers the input.
5. **Sampling.** CSV and VCD are sampled probes, so neither changes the
   partition and neither depends on it.

This gives one strong, mechanical gate, the **partition-equivalence gate**:
for any `max_quantum` that is a multiple of `L`, and for lookahead on or off, a
run must match the one-cell reference (`max_quantum = L`) byte-for-byte in
`nets.csv`, `nets.vcd` and every `events.jsonl` record except `grant`.

Determinism evidence from the prototypes:

- **Byte-identical to `out/spike` in every lattice-aligned run that was
  hashed:**
  - `nets.csv` 09fed4ac…, at 10 µs, 70 µs, 100 µs, 1 ms and 10 ms grants;
  - `nets.vcd` da42656b… (with the sampled VCD);
  - all `pin_edge` records.
- **Repeat runs:** 4 lookahead runs gave the same `events.jsonl` hash, and
  12 held-mode runs at load averages 3.4–9.7 were identical.

## Feedback-path correctness: worked example (`examples/feedback`)

**Board.**

- U1 PA5 (`digital_out`, 3.3 V, 5 ns, 25 Ω) drives R2 1 kΩ into node SENSE.
  C1 1 µF goes from SENSE to GND.
- SENSE drives U1.PB0, which is `digital_in{vih 2.0, vil 0.8, cin 5 pF}`.
- U1 PA6 drives R3 330 Ω into LED_B, through D2 to GND.
- Firmware: SysTick toggles PA5 every 50 ms. EXTI0 (PB0 through AFIO, both
  edges) runs an ISR that copies PB0 to PA6. The main loop is `wfi`.
- `L = 10 µs`. The graph is U1→ngspice (PA5, PA6) and ngspice→U1 (PB0), one
  SCC, so lockstep order is `[U1, ngspice]` (D3).

**Analytic crossings.** τ = (25 + 1000) Ω · 1 µF = 1.025 ms; `cin` adds 5 ppm.

| Edge | Crossing | Delay after the PA5 edge | Lands in cell | PB0 applied at |
| --- | --- | --- | --- | --- |
| PA5 rises at 50 ms + 1 fs | 2.0 V | τ·ln(3.3/1.3) = 0.954847 ms, so t_x ≈ 50.954847 ms | (50.95, 50.96] ms | 50.96 ms |
| PA5 falls at 100 ms + 1 fs | 0.8 V | τ·ln(3.3/0.8) = 1.452493 ms, so t_x ≈ 101.452493 ms | (101.45, 101.46] ms | 101.46 ms |

Between the thresholds, hysteresis holds the level. A slow ramp through
0.8–2.0 V yields exactly one transition per direction.

**Part A (loop cap, one-cell lockstep).**

```
Grant (50.95, 50.96] limited_by=loop_quantum
  U1  advance_to(50.96)   RUN_FOR(10us) to a lattice point; no edge
  ng  advance_to(50.96)   points every <=10us; SENSE crosses vih between two points
                          -> trace U1.PB0: High @ t_x = 50.954847.. ms (interpolated, fs)
  Exchange  pin_edge{t_fs: t_x, net: U1.PB0}; U1.apply_input_trace(PB0 High @ t_x)
            -> ceil_L(t_x) = 50.96 ms = now -> GPIO SET_STATE PB0=1 while paused at 50.96
Grant (50.96, 50.97]
  U1  RUN_FOR: EXTI0 pending at sync 50.96 -> ISR writes PA6; stamp 50.96 ms (lattice)
      -> reported 50.96 ms + 1 fs (lattice +1 fs rule)
  ng  pre-advance: PA6 High @ 50.96 ms + 1 fs -> ramp at its true time; advance
```

The MCU sees the crossing at `ceil_L(t_x)`: never early, and at most one cell
late. That is the granularity at which Renode observes any external input.

**Part B (lookahead).**

```
Query @50.97   U1 WFI, nothing pending, NearestLimitIn -> quiet_until ~ 99.99999 ms
               G = floor_L(min(MAX, 50.97+10ms)) = 60.97 ms; Q = {U1}; cut U1->ng;
               ng->U1 acyclic, ng first, can_stop_early
Grant (50.97, 60.97]   ng: advance_until(60.97, watch {U1.PB0}); no change -> r = 60.97
                       U1: RUN_FOR(10 ms); audit: no WFI exit, no edge -> ok
...            (two more 10 ms grants, then the grant to 99.99 ms)
Grant (99.99, 100.00]  quiet_until < 100.00 -> loop cap; SysTick ISR runs at sync 100 ms
Grant (100.00, 100.01] PA5 edge reported 100 ms + 1 fs; ng ramps at true time
Query @100.02  quiet again; G = 110.02 ms
Grant (100.02, 110.02] ng: SENSE falls through vil at 101.452493 ms -> parks at
                       r = 101.46 ms; limited_by=stop:ngspice; U1: RUN_FOR to 101.46
                       Exchange: SET_STATE PB0=0 at 101.46 (same lattice point as Part A)
Query @101.46  plugin: EXTI pending -> no promise -> one cell, U1 first:
               ISR -> PA6 Low at 101.46 ms + 1 fs, delivered to ng before it advances
Query @101.47  WFI -> long grants resume
```

This gives about 10 grants per 50 ms period, against 5 000 one-cell grants. A
script-driven Renode prototype of the same flow (crossings injected at
123.456789, 123.5, 200, 350.000001, 350.004 and 350.009999 ms) produced
93 grants and 0.75 s, against 50 002 grants and 32.68 s. The PA5 edges were
identical, the promise was withdrawn after every `SET_STATE` (status
0x12/0x13), and there were 0 violations. The ngspice half (`advance_until`) is
not built yet, so it is gated in step 7.

**ADC on the same board (Part C).**

- SENSE also feeds ADC channel 1 as `adc_in{vref 3.3, bits 12}`. TIM3 TRGO
  starts a conversion every 1 ms.
- **Part A.** ngspice emits a transition at each lattice point where the 12-bit
  code changes. Renode applies `SetValue` there. A conversion at a TIM3 update
  sees `v` of the latest lattice point, at most 10 µs old, which is identical
  to one-cell lockstep.
- **Part B.** The ADC pin is watched by code change. While SENSE is charging
  (about 5τ), the code changes nearly every cell, so grants stay one cell: no
  gain while the analog side moves. On plateaus, TIM3's 1 ms limit bounds the
  quiet window (TIM3 is a `LimitTimer` on the clock source). That is honest and
  sound.

## Expected speed-up and supporting measurements

Host load varied from about 1 to 9 during profiling, so the targets are ratios
and grant counts. **Measurement protocol for every gate:**

- interleaved A/B runs, N ≥ 5, medians;
- user+sys CPU time and the grant count, which is insensitive to load;
- startup reported separately from simulation;
- the load average recorded.

| Case | Supporting measurement (sim time, same build and host) | Target |
| --- | --- | --- |
| Spike, Part A (`L` = 10 µs, 10 ms grants, AdvanceImmediately, verify off) | profile: 0.95–1.00 s vs 31.24 s for 10 µs grants; lean lockstep: 0.83/1.08 s vs 43.71/40.51 s; dependency prototype at 10 ms: 1.10 s | exactly **50 grants**; sim ≤ 2.0 s median; **≥ 15×** the 10 µs baseline sim time (about 25–50× measured); total wall about 3–8 s, dominated by 2–6 s of startup, vs 25–57 s today |
| Feedback board, Part A (one-cell lockstep) | profile: 18.12 s with `--no-verify` vs 23.16 s | about 1.3–2× from D1 only; correct but slow |
| Feedback board, Part B, idle (WFI) firmware | Renode harness: 93 vs 50 002 grants, 0.75 vs 32.68 s; spike with lookahead: 38 grants, 0.80–1.99 s vs 36.75 s | **≤ 200 grants per 500 ms**; ≥ 10× vs Part A |
| Feedback board, busy or polling firmware | lookahead gains nothing; a Query costs 0.3–0.7 ms | ≤ 10 % slower than `--lookahead off` (back-off) |

## Rejected alternatives

| Alternative | Why rejected |
| --- | --- |
| **Raise `--max-quantum` only** (today's "cheap config") | It coarsens Renode's quantum, so firmware timing and GPIO stamps degrade to 1 ms. It also coarsens ngspice `TMAX`, and `check_spike` fails at 1 kHz. |
| **Per-engine epochs with `now_i`** (the dependency proposal's full form) | It breaks "every engine is at `now`" and adds a per-engine grant schema, a planner and sub-windows. On the spike it gains nothing over lattice + traces (0.85 vs 0.95–1.0 s). Its traces, graph order, never-early rule and sampled VCD are adopted. |
| **Held-sync Renode drive** (park by not acknowledging TIME_ELAPSED_CALLBACK) | 2.3–3.4× faster in one-cell lockstep, but the callback can never be unregistered (`Dispose` only), so every later sync point costs 150–200 µs. Long grants in held mode took 7.5–10 s. It is incompatible with D4/D5 and rests on undocumented nested-request behaviour. Kept on file as the only route to a Renode `advance_until` (MCU→MCU feedback). *Revisited by Amendment 13: adopted as the held drive for runs whose every grant is one lattice cell, where every sync point is a grant boundary and no promise is asked. For long grants, and as the route to a Renode `advance_until`, this row stands.* |
| **Static cap from registration order** ("Jacobi binding") | Order-dependent. An acyclic ngspice-first board would get long grants with inputs applied at `p`, up to a grant early. Replaced by the graph and `ceil_L`. |
| **TIME_ELAPSED_CALLBACK to deliver inputs each sync point** | 170–190 µs per callback, so slower than one-cell `RUN_FOR`. *Amendment 13: in a one-cell run the callback replaces the cell's `RUN_FOR` and is cheaper (150-205 µs per held cell against 490-775 µs per `RUN_FOR` cell, `docs/research/o0b-results.md`, section 4). This row stands for long grants.* |
| **Peeking at SysTick registers over SYSTEM_BUS** | Specific to one peripheral; misses TIMx, EXTI, USART and DMA. 180 µs per read. |
| **ADC pull via `ExternalControlBusPeripheral` and nested requests** | Untested. From source, GPIO and bus events originate on the CPU thread while the default thread is busy in `RUN_FOR`, so nested requests would queue. It would also stamp `t_r` at the sync point, not the instruction. Would need its own ADR and experiment. |
| **Lateness-reporting relaxation** (`feedback_late`) | Not conservative. |
| **Optimistic execution with rollback** | Already rejected in ADR-002; neither engine snapshots cheaply. |
| **Busy-polling the Renode socket** | About 7 % gain, at the cost of a core. |
| **A smaller default lattice for edge accuracy** | 8–22 µs of wall time per sync point. It stays a per-run knob. |

## How each review concern is resolved

| Concern | Resolution |
| --- | --- |
| `apply_inner` applies inputs at `p` | D2 `ceil_L` split; gate in step 2 |
| GPIO stamps are sync-slice accurate | D2 redefines `edge_time` at the producer's resolution; `L` is a documented fidelity knob; busy-loop gate |
| +1 fs rule ambiguity and the 70 µs anomaly | D2 rules 1–4 (lattice points only, exact non-lattice syncs, carry-over at `g`) |
| ngspice partition independence only observed | D2 `TMAX = L`, lattice clamp, breakpoint release; raw solver-point gate |
| Broken promise detected only through edges | D5.4 wake audit |
| Private Renode internals; the WFI hook | Renode pinned at 1.17.0; self-test with fallback; hook armed in reference runs too; gate firmware set (step 5); *Amendment 13: the held drive's undocumented External Control behaviour, under decision 13, with the held gates in the Renode-upgrade rule* |
| No gain for busy firmware; Query cost | Part A gives busy *acyclic* boards the full gain; D5.5 back-off |
| Held-mode callback cannot be removed | Rejected or deferred; *Amendment 13: one registration per connection, held only in one-cell runs, and a held run never leases (decision 13, open point 2)* |
| Unbounded `RUN_FOR` wall time | `max_quantum` 10 ms; deterministic flush on error |
| Untested pull ADC and nested requests | Rejected; push at lattice points (D6) |
| Sub-cell pulses collapsed | Every transition delivered at `ceil_L` (D2); Open question 2 |
| Measurement rigor | Measurement protocol above |
| Startup cost | Plugin precompiled and cached, loaded only for cyclic boards; startup budget gate |
| README cheap config fails | `TMAX` decoupled (D2); `check_spike` gate at 1 ms / 1 kHz |
| Schema change | event-stream v1 (D4) |
| No-AdvanceImmediately hash agreement was luck | AdvanceImmediately mandatory (D1) |
| Analog half of lookahead unbuilt | Part B gated on the step 7–8 equivalence gates |
| Plugin gaps (multi-core, WFE/SEV, host terminals, timer outputs, DMA) | Self-test refusal conditions; gate firmware; audit |
| No Renode `advance_until` | `can_stop_early = false` for Renode; MCU→MCU stays one-cell |
| `quiet_until` vs `t_safe` | Separate definition; invariant 1 amended |
| Id bit 15 misclassification | D1.3 with a replay test |
| Firmware-visible plugin | Configurable address; arming by monitor call; firmware writes ignored and logged |
| Order inside an SCC | Lattice-bound first, with the proof in D3 |
| Event order under a dynamic plan | Sorted by registration index (D3) |

## Implementation plan (ordered, each step gated)

Every step keeps `make check` green: `fmt-check`, `clippy` and `test`,
including `determinism` and `golden`.

1. **Engine-local cost cuts (D1).**
   - Work: AdvanceImmediately, `Verify`, type-based message classification,
     sysbus helpers, optional ngspice spin.
   - Gates:
     - `out/spike` hashes unchanged: `nets.csv` 09fed4ac…, `events.jsonl`
       83bd875e…, `nets.vcd` da42656b…;
     - id 0x8001 replay test;
     - an injected time or GPIO mismatch is caught by `Edges` and `Final`;
     - a `--verify every` CI job;
     - ngspice suite 20× bit-identical with the spin on.
2. **Lattice (D2).**
   - Work: `grant_lattice`, rounding, `Config`/`Lattice` errors,
     `--renode-quantum`, +1 fs rule with carry-over, `ceil_L` input split,
     ngspice `TMAX = L`, lattice clamp and breakpoint release. `--max-quantum`
     stays 10 µs here, so hashes are unchanged.
   - Gates:
     - spike hashes unchanged;
     - `blinky.rs`: 10, 70, 100 µs and 1 ms partitions give an identical
       `pin_edge` list, the 70 µs anomaly is gone, and `nets.csv` is identical;
     - busy-loop firmware: stamps land on lattice points + 1 fs, and a
       100 µs lattice gives coarser stamps (documents fidelity);
     - copy firmware (PB0→PA6 busy loop) with an input `edge_time` mid-grant:
       the firmware sees it at `ceil_L(t)`, never earlier;
     - ngspice raw solver-point dump identical for one-cell vs 1 ms grants, on
       a netlist with a non-10 µs natural step and an edge in mid-cell;
     - RC analytic test unchanged;
     - `bb run --max-quantum 1ms --sample-rate 1kHz` passes `check_spike`;
     - scheduler mock tests for rounding and both errors.
3. **Traces, graph order, sampled VCD, loop cap (D3, D4); default
   `--max-quantum 10ms`.**
   - Gates:
     - mocks: 3 edges per pin per grant; Kahn and SCC order (DAG, cycle,
       self-loop, ties); a consumer registered before its producer now gets
       true-time edges; a cycle caps at `loop_quantum`; record tie order is
       independent of plan order;
     - new `make partition`: the spike at `max_quantum` ∈ {10 µs, 100 µs,
       10 ms, 50 ms, 500 ms} gives `nets.csv` and `nets.vcd` equal to the
       baseline hashes and identical non-grant records;
     - `make determinism`;
     - performance: exactly 50 grants, sim ≤ 2 s median, ≥ 15× the baseline
       (interleaved, N = 5).
4. **`digital_in` thresholding and `examples/feedback`** (cyclic, Part A).
   This makes feedback correctness testable before any optimization.
   - Gates:
     - PB0 transitions land in the analytic cells (50.95–50.96 ms and
       101.45–101.46 ms, then every period);
     - PA6 edges are in `(ceil_L(t_x), ceil_L(t_x) + L]` and never before
       `ceil_L(t_x)`;
     - swapping registration order gives byte-identical output;
     - 10-run determinism;
     - golden snapshot `tests/golden/feedback/`.
   - Plus an **acyclic variant** (`examples/feedback-open`): PA6 is probed but
     not loaded by the circuit, so the graph is ngspice→U1 and grants are
     long. Gate: identical to its one-cell reference (partition gate).
5. **Renode lookahead plugin (D5, Renode side).**
   - Work: `quiet_until`, wake audit, self-test, precompiled plugin,
     `--lookahead off|on`.
   - Gates:
     - the feedback example with the plugin armed and `off` is byte-identical
       to step 4 without the plugin (the hook and the reads are inert);
     - gate firmware, each either equivalent to one-cell or failing with
       `PromiseBroken`/fallback: TIM1 PWM on PA8, DMA→`GPIOx_BSRR`, UART TX,
       SLEEPONEXIT, WFE/SEV;
     - an injected early wake with no edge raises `PromiseBroken`;
     - the self-test fallback changes only grant records;
     - startup within 0.3 s of a run without the plugin.
6. **Kernel per-grant plan and early stop (D5).**
   - Mock gates:
     - a quiet producer with its consumer advanced first;
     - an early stop shrinks `g` for later engines;
     - a stopping engine that is not first falls back to one cell;
     - a remaining cycle falls back to one cell;
     - two producers feeding `Q` fall back;
     - a broken promise and a broken wake each raise `PromiseBroken`;
     - the back-off depends only on history;
     - identical plans across two runs.
7. **ngspice `advance_until`.**
   - Gates:
     - the RC crossing parks at exactly the analytic `ceil_L(t_x)`;
     - solver points are identical to the one-cell run;
     - two runs are bit-identical;
     - a hysteresis test with a slow ramp through 0.8–2.0 V gives exactly one
       transition per direction.
8. **Lookahead on for cyclic boards.**
   - Gates:
     - **equivalence:** `examples/feedback` with `--lookahead on` and
       `max_quantum` ∈ {1 ms, 10 ms} vs the one-cell `--lookahead off`
       reference, byte-identical in `nets.csv`, `nets.vcd` and all non-grant
       records;
     - 0 promise violations;
     - ≤ 200 grants per 500 ms;
     - ≥ 10× sim time vs step 4;
     - a polling-firmware variant is equivalent and ≤ 10 % slower than off.
9. **ADC (D6)**, after Open question 4 is decided.
   - Work: `adc_in`, code-change traces, `SetValue` at lattice points, a
     code-change watch.
   - Gates:
     - equivalence with a reference that pushes the value at every lattice
       point;
     - timer-triggered ADC firmware equivalent in Part A and Part B;
     - an analog-watchdog wake inside a quiet window is caught by the watch,
       not the audit.
10. **Docs.** README cost table (measured with the protocol), AGENTS.md rules,
    `make golden-update` for the new `events.jsonl` hash, which changes only in
    `grant` records.

## Open questions for the approver

1. **Defaults.** `--max-quantum 10ms` (vs 50–500 ms; the dependency prototype
   ran 500 ms at about the same cost) and `--renode-quantum 10us`. Is 10 µs
   edge and input resolution acceptable as the Phase 1 fidelity default?
2. **Sub-cell pulses.** Deliver every transition at `ceil_L(t)`, so an
   edge-triggered EXTI latches a 3 µs pulse (proposed). Or deliver only the
   final level and require a smaller `L` for short pulses?
3. **Part B dependence on Renode internals.** It relies on reflection over
   `NVIC.pendingIRQs` and `TimeSourceBase.delayedActions`, and on the WFI hook,
   with Renode pinned at 1.17.0. Acceptable with the self-test and audit? Or
   should a public "nearest event / quiet" API be upstreamed to Renode first?
4. **ADC model.** Renode 1.17.0's STM32F103 platform has no ADC. Should we
   write an `STM32F1_ADC` peripheral (C#, in-repo platform), move the ADC demo
   to a platform that has one (for example the F0/G0 families via
   `STM32_ADC_Common`), or defer Part C?
5. **Schema bump.** event-stream v1 (new `limited_by` values, repeated
   `pin_edge` per grant). The `events.jsonl` golden hash changes in step 3,
   though only in `grant` records. OK to regenerate?
6. **+1 fs convention.** A genuine write exactly on a lattice point is reported
   1 fs late. Accept, or carry a separate "slice start" flag?
7. **Behaviour change.** `--max-quantum` becomes a pure grant cap, and the old
   coupling to Renode's quantum disappears. Should `--max-quantum` keep
   working with a warning, or be renamed?
8. **ngspice handoff spin.** Ship it, off by default, or drop it? It helps only
   one-cell lockstep (feedback boards under Part A) and burns cores under
   `make determinism -j`.
9. **Plugin delivery.** Can Renode 1.17's monitor load a prebuilt assembly, or
   must the `.cs` be compiled per run and cached? This is unverified, and step 5
   resolves it before the startup gate. Is the default plugin address
   0x5FFF0000 acceptable?
10. **Scope.** Approve Part A now and Part B after step 4 shows the feedback
    example's one-cell cost? The proposal recommends this.

## Amendments

### Amendment 1: step 1 (D1) as implemented (2026-11-08)

**Status:** Accepted with step 1. `spec/time-grant.md` (state machine, "What
engines MUST NOT do") is updated in the same change.

- **End-of-run hook.** D1.2 says `Edges` and `Final` check "at the end of the
  run", but the Engine trait had no call at the end of a run: the engine
  never learns `t_end`. `bbcore::Engine` gains a defaulted
  `end_of_run(&mut self) -> Result<(), EngineError>`. The scheduler calls it
  for every engine, in registration order, each time `run` reaches its
  `t_end` (entry to Done); an error is `SchedError::Engine { phase: Done }`.
  It is for pure self-checks only and must not change anything that affects
  results, because a later `run` may resume. The Renode engine runs its
  `GET_TIME` + `GET_STATE` check there for `Edges` and `Final`. Existing
  engines and mocks compile unchanged.
- **What `Edges` counts as "an edge or an input".** Any GPIO event received
  during the grant (including a rewrite of the same level), or any
  `SET_STATE` sent since the previous advance.
- **Fault injection.** `RenodeEngine::inject_fault` (`#[doc(hidden)]`) arms a
  `RUN_FOR` that is 1 ns too long or drops one GPIO event, so the
  verify gate tests a real desynchronisation. Measured: `Every` catches the
  time fault at the faulty grant (19.9 ms boundary), `Edges` at the grant of
  the next edge (50 ms), `Final` at the end (70 ms); the lost 50 ms edge is
  caught by `Every` at its grant and by `Edges`/`Final` at the end of the run
  (no event reached the engine, so `Edges` has no reason to check earlier).
- **`--verify every` CI job.** `make spike-verify-every` re-runs the spike
  with `--verify every` and `cmp`s all three outputs against `out/spike`;
  the CI job `verify-every` runs it.
- **ngspice handoff spin gate.** "Suite 20× bit-identical with the spin on"
  is implemented as: the test helpers read `BB_NGSPICE_HANDOFF_SPIN_US`, the
  whole `bb-analog-ngspice` suite is run 20 times with it set, and the new
  test `handoff_spin_is_bit_identical` compares spin off against spin on
  within each run and prints a digest of the values, which must be the same
  in all 20 runs.
- **Port reservation (robustness, no protocol change).** Starting many Renode
  engines concurrently in one process (the verify gate starts six) exposed a
  race in `free_port`: the OS can hand the same ephemeral port to two
  `bind(0)` probes, and one engine then connected to the other's server. The
  engine now never reuses a port within a process. *(2026-12-19: `free_port`
  and its set are gone. External Control binds its own listener since
  ADR-015 D5, and the GDB stub's listener binds port 0, ADR-008 Amendment
  13; a port chosen and released was also open to other processes.)*

### Amendment 2: step 2 (D2) as implemented (2026-11-08)

**Status:** Accepted with step 2. `spec/time-grant.md` (header,
Definitions: lattice `L` and `edge_time`; state machine and table: Init
lattice checks, Grant `floor_L`, `Lattice` error; invariants 1, 2, 4 and new
7; Advance step 1 `ceil_L`; sampled-probe note; example 1; "What engines MUST
NOT do") is updated in the same change. The other spec edits listed under
"Exact changes" belong to steps 3 and later.

- **Renode `t_safe` in step 2.** D4 (step 3) makes Renode's `t_safe`
  `Time::MAX`, which needs traces. Until then the engine keeps the
  one-change-per-pin rule with `t_safe = now + max_grant`, a new
  `RenodeConfig::max_grant` (a multiple of the quantum) that `bb run` sets to
  `--max-quantum`. This keeps the spike's grant records (`limited_by:
  engine:U1`) and with them the `events.jsonl` hash unchanged, as step 2
  requires, while `quantum` (the lattice) is now separate from the grant.
- **Lattice checks.** Besides `max_quantum`, `t_end` and the
  `event_sampling` period, every sample instant an *aligned* probe asks for
  (`CsvWriter::new`) must be on the lattice (`Config` error); otherwise
  `floor_L` could silently skip it. `SchedError::Lattice` names the engine
  with the smallest `t_safe` (the only term that can round down to `now`).
  `bb run` also rejects `--max-quantum` or `--for` off `--renode-quantum`.
- **Renode advance.** `advance_to(t)` refuses `t` off the lattice. Queued
  inputs split the advance into `RUN_FOR` segments at each distinct
  `ceil_L(t)`; `SET_STATE` is sent there in delivery order. An input
  delivered at a boundary (`edge_time <= now`) is applied at once. Events
  stamped exactly at the grant end are carried over (rule 3) and `Verify`
  expects the carried level.
- **ngspice.** `NgspiceConfig::lattice` (bb: `--renode-quantum`) with
  `t_max` required to divide it (bb: `t_max = L`). The lattice clamp treats a
  solver time within the grant tolerance of `kL` as on it, so a point a few
  ulps short of `kL` is not followed by a micro-step. A ramp's breakpoints
  are released at `max(now, ceil_L(t0) - L)`, the lattice point opening the
  cell that holds the ramp start `t0`.
- **Gate: `bb run --max-quantum 1ms --sample-rate 1kHz` passes
  `check_spike` is infeasible as written, and Context fact 4 misattributed
  the symptom.** With D2 in place (TMAX = 10 µs, partition-independent
  solver points) that run still fails `check_spike` with exactly the spacing
  the ADR quotes, 48.928731 ms. The cause is `check_spike` itself: it finds
  LED_A transitions by interpolating 1.0 V crossings between consecutive CSV
  samples, so at 1 kHz each crossing is only known to within the 1 ms sample
  period, against a 0.1 ms spacing tolerance. TMAX was not the cause of that
  number. The closest correct gate, `make lattice-check`, checks what D2
  actually promises: (1) the spike in 1 ms grants passes `check_spike` (100
  kHz CSV) and its `nets.csv` is byte-identical to the 10 µs spike
  (09fed4ac...), with identical non-grant records; (2) the 1 ms-grant 1 kHz
  CSV is row-for-row identical to the 100 kHz spike CSV at the same instants
  (501 rows, 0 differences), so the analog solution no longer depends on the
  sample rate or the partition. `check_spike` is unchanged.
- **Measured gate results.**
  - Spike hashes unchanged at the defaults: `nets.csv` 09fed4ac...,
    `events.jsonl` 83bd875e..., `nets.vcd` da42656b....
  - `blinky.rs`: 10, 70 and 100 µs and 1 ms grants on the 10 µs lattice give
    the golden edge list (first five at k·50 ms + 1 fs, including at 70 µs),
    identical non-grant records and identical sampled CSVs.
  - Busy-loop firmware (`examples/spike/firmware/busyloop.c`): every edge is
    a lattice point + 1 fs (1.500, 3.010, 4.510 ms ... + 1 fs at 10 µs; the
    same with 50 µs grants); a 100 µs lattice gives 1.5, 3.0, 4.5 ms ... + 1 fs.
  - Copy firmware (`copy.c`, PB0 -> PA6), driver registered before Renode,
    inputs at 123.456789 µs, 1.2 ms and 2 ms + 1 fs: PA6 follows at 130 µs,
    1.2 ms and 2.01 ms, each + 1 fs, in 1 ms grants and in 10 µs grants alike.
  - ngspice raw solver-point dump (RC with τ = 2.2 µs, three mid-cell
    edges): 424 points, bit-identical for 10 µs, 70 µs and 1 ms grants; as a
    negative control, without the lattice the same runs give 424, 389 and
    401 points.
  - RC analytic tests unchanged (same 317 solver points and value digest).
- **Test firmware.** `examples/spike/firmware/Makefile` now builds
  `busyloop.elf` and `copy.elf` next to `blinky.elf`; `blinky.elf` is
  byte-identical to before.
- **Process note.** The step 1 commit accidentally included early draft
  lattice text for `spec/time-grant.md`; the next commit restored the step 1
  version, and the text lands with this step.

### Amendment 3: step 3 (D3, D4) as implemented (2026-11-08)

**Status:** Accepted with step 3. `spec/time-grant.md` (header; Definitions:
`t_safe`, trace, binding graph and plan order, `max_quantum` as a pure cap,
`loop_quantum`; state machine and table; invariants 2, 3, 4, 5, 7; Advance;
Exchange steps 2 and 4; sampled probes and the sampled VCD; examples 1–3;
"What engines MUST NOT do"), `spec/event-stream.md` (schema version 1) and
`spec/pin-model.md` (`digital_out` ramp start) are updated in the same change.
The `digital_in` text of `spec/pin-model.md` belongs to step 4.

- **What landed.** `bbcore::Transition`; `Engine::read_output_trace` and
  `Engine::apply_input_trace` (defaulted); `SchedulerConfig::loop_quantum`;
  `Scheduler::plan()` returning `Plan { order, cyclic }`; `Limiter::LoopQuantum`;
  records sorted by registration index; `VcdWriter::sampled` and
  `NetSampler::digital_changes`. The Renode engine reports a trace and
  returns `t_safe = Time::MAX`; `RenodeConfig::max_grant` (the interim rule
  of Amendment 2) is removed. `bb run` defaults to `--max-quantum 10ms` and
  writes a sampled VCD at `--sample-rate`. Part B items (`quiet_until`,
  `advance_until`, `Limiter::Stop`, `SchedulerConfig::lookahead`) are not
  added yet.
- **`apply_input_trace(base, trace)`.** The ADR sketch has
  `apply_input_trace(&mut self, trace)` with a default of "`apply_inputs`
  (snapshot as of that entry)". `apply_inputs` takes the full snapshot of the
  engine's bound inputs, which the trace alone cannot rebuild, so the method
  also takes `base`, the full input snapshot before the first entry; the
  default applies `base` updated by every entry up to and including the
  current one. Renode and ngspice use the default: both already queue one
  change per call (Renode at `ceil_L(t)`, every transition in order; ngspice
  one ramp per edge at its `edge_time`).
- **Boundary delivery inside a loop.** D3 says consumers receive the
  transitions on their inputs "before they advance". A consumer before its
  producer in the plan order (only inside a cycle, or a self-loop) cannot.
  Exchange step 2 therefore first calls `apply_input_trace` with the changes
  of this grant from engines at or after the consumer in the plan, then the
  snapshot. That delivers every transition of a sub-cell pulse to a
  lattice-bound consumer in a loop too, at `ceil_L(t) = g` (approver decision
  2), instead of only the final level.
- **Trace scope.** A digital pin that a traced engine leaves out of its trace
  must be unchanged (otherwise `Causality`). An analog output left out of the
  trace is reported by its boundary value, as before: ngspice's analog
  outputs (LED_A) change at every solver point and stay out of traces;
  sampled probes read them through `sample_output`. The sampler reads a
  digital net from the window's changes; an analog net of an engine without
  `sample_output` keeps the old rule (its value at `g`).
- **Two changes of one pin in one Renode slice.** Renode stamps both with the
  same sync point, so the lattice rule gives them the same time and a trace
  cannot order them. The engine reports a protocol error (lower
  `--renode-quantum`). The error depends only on the stamps, so it is the same
  in every partition, as the one-change rule of Phase 0 was in one-cell runs.
- **Record order.** The key is `(t_fs, registration index, class, index)`:
  per engine its logs (emission order) before its edges (output-binding
  order), and the kernel's `net_sample`s after every engine. This keeps the
  Phase 0 order for every existing stream and never uses the plan order.
- **A cycle without a lattice.** `loop_quantum = None` means "the lattice";
  with no lattice-bound engine a cyclic graph has no cell, so it is a
  `Config` error unless `loop_quantum` is set. `loop_quantum` must be a
  multiple of `L`.
- **Flush on error (D4).** The scheduler flushes the event sink when a run
  fails, and `bb run` writes all three outputs before it reports a
  simulation error.
- **Grant labels.** In the spike every grant but the last is `max_quantum`.
  The last says `engine:ngspice`: ngspice's `t_safe` is its transient end,
  500 ms, which ties `t_end`, and engines win ties (invariant 2).
- **Test changes required by D3.** The Phase 0 tests that expected a consumer
  registered before its producer to get edges one grant late (the bbcore
  Gauss-Seidel mock test and the ngspice `mid_grant_edge_is_applied_at_its_true_time`
  "Jacobi" half) now assert the opposite: true-time delivery whatever the
  registration order (ngspice: bit-identical values for both orders).
- **Renode startup robustness (no protocol change).** The first full test
  run, with about 20 Renode instances starting at once, failed one start with
  "Connection reset by peer" during the External Control handshake and an
  empty Renode log. A likely cause, not verified, is a TCP self-connect: while
  the reserved port has no listener yet, the client's ephemeral source port
  can be that same port. The engine now drops a connection whose local and
  peer addresses are equal and retries. The failure did not recur in later
  runs.
- **Gates.**
  - Mocks (`bbcore/tests/scheduler.rs`, `bbcore/src/scheduler.rs` unit tests):
    three edges per pin in one grant reach a consumer registered before the
    producer as three ordered deliveries at their true times, with four
    `pin_edge` records and a sampled CSV and VCD read from the trace
    (`traces_carry_three_edges_per_pin_per_grant`); bad traces are
    `Causality` errors; Kahn and SCC order for a DAG, a backwards chain, ties,
    a cycle (lattice-bound first), a producer feeding a cycle and a
    self-loop; a cycle and a self-loop cap grants at `loop_quantum` (default
    the lattice, or an explicit 50 µs), an acyclic graph does not, and a
    lattice-free cycle or an off-lattice `loop_quantum` is a `Config` error;
    two engines with logs and edges at the same instants give byte-identical
    streams under the plan orders [b, a] and [a, b]
    (`record_tie_order_does_not_depend_on_plan_order`); a consumer
    registered before its producer gets the edge before it advances
    (`consumers_get_edges_before_they_advance_whatever_the_registration_order`).
  - Renode (`engines/cpu-renode/tests/blinky.rs`): 10, 70 and 100 µs and 1,
    10, 50 and 500 ms grants on the 10 µs lattice give the golden edge list,
    identical non-grant records and an identical sampled CSV; the 500 ms run
    is one grant whose trace holds all ten edges. The copy firmware follows
    inputs at `ceil_L(t) + 1 fs` with the driver registered after Renode, and
    with all three inputs inside one 3 ms grant.
  - **`make partition`** (`scripts/partition.sh`, CI job `partition`): the
    spike at `max_quantum` 10 µs, 100 µs, 10 ms, 50 ms and 500 ms (50 000,
    5 000, 50, 10 and 1 grants) gives `nets.csv` 09fed4ac…, `nets.vcd`
    da42656b… and non-grant records 55e9991c…, the step 2 baseline. The hashes
    are committed in `tests/golden/spike/partition.sha256`, which
    `make golden-update` regenerates. The gate is not part of `make test`
    (five runs, about a minute in parallel); CI runs it as its own job.
  - `make determinism` (10 runs of the new default) is part of `make check`.
    The earlier gates still pass against the 10 ms default: `make
    lattice-check` (1 ms grants, 1 kHz resample) and `make
    spike-verify-every`.
  - The `events.jsonl` hash of the spike changes only in its `grant` records
    (approver decision 5): 95775a08… at the 10 ms default.
  - **Performance** (`make perf`, `scripts/perf.sh`, the measurement
    protocol: interleaved A/B, N = 5, medians, startup reported separately,
    user+sys CPU and load average recorded; both sides `--verify edges`):
    A = `--max-quantum 10us` (50 000 grants), B = the 10 ms default, exactly
    50 grants in all five runs. Median simulation time A 45.89 s, B 1.42 s,
    a **32.3×** speed-up (gates: B ≤ 2.0 s, ≥ 15×). Median startup A 6.67 s,
    B 4.92 s; median total A 53.95 s, B 9.20 s; median user+sys CPU A
    49.92 s, B 11.25 s. Load average 3.0–11.8 (other work shared the host,
    including an orphaned Renode from the profiling harness at 100 % of one
    core). Two of the five B runs took 3.13 s and 4.13 s of simulation, so
    the 2 s bound holds for the median, as the protocol states it, not for
    every run under that load. Per-run numbers: `out/perf/results.tsv`.

### Amendment 4: step 4 (`digital_in` thresholding, `examples/feedback`) as implemented (2026-11-08)

**Status:** Accepted with step 4. `spec/pin-model.md` (header; the models
table; `digital_in`: thresholding by the producing analog engine, the
crossing-time rule, the t = 0 level; glue rules 2–5) and `spec/time-grant.md`
(header; example 3 with the measured times and the open-loop variant) are
updated in the same change. No protocol or schema change: the analog →
digital crossing is an ordinary trace (Amendment 3).

- **What landed.**
  - `bb_analog_ngspice::DigitalOutputBinding { pin, node, model: DigitalIn }`
    and `NgspiceConfig::digital_outputs`. At every accepted solver point the
    engine applies `DigitalIn::threshold`; a level change is reported in
    `read_output_trace` at the crossing interpolated between the two
    straddling points through `vih`/`vil`, rounded up to whole fs and kept in
    `(t_{k-1}, t_k]` of those points. The level at t = 0 is
    `threshold(Low, v(0))`. `cin` becomes `C_bbin_<pin> <node> 0 <cin>`;
    `vil < vih` and `cin >= 0` are checked. An engine without digital
    outputs still returns no trace (the spike is unchanged). Analog outputs
    stay out of the trace (Amendment 3, trace scope).
  - The board file gains `*bb pin <ref>.<pin> net=<node> model=digital_in
    vih= vil= cin=` (an MCU input; `cin` in farads) and `*bb pin <ref>.<pin>
    model=digital_out` without `net=` (an MCU output not connected to the
    circuit; its net can be probed). `bb run` binds a `digital_in` pin as a
    Renode input and an ngspice digital output on the kernel net
    `<ref>.<pin>`, and prints the plan.
  - `bb run --engine-order mcu-first|analog-first` sets the registration
    order (a test knob for the D3 gate below).
  - `examples/feedback` (the board of "Feedback-path correctness") with its
    firmware `examples/feedback/firmware/feedback.c` (SysTick toggles PA5
    every 50 ms; the EXTI0 ISR, PB0 through AFIO on both edges, copies PB0
    to PA6; `wfi`). Its `startup.c` has the STM32F103 device vectors; the
    spike's startup is unchanged, so `blinky.elf` and the spike hashes are
    unchanged. `scripts/check_feedback.py`; make targets `feedback-run`,
    `feedback`, `feedback-order`, `feedback-determinism`, `feedback-open`,
    `feedback-open-ref`; `make test` runs `feedback` and `feedback-order`; CI
    job `feedback` runs `feedback-determinism` and `feedback-open` (ten and
    seven runs, as `partition` has its own job).
- **ngspice: the park test and the lattice clamp now agree (a
  partition-independence fix).** The `examples/feedback-open` partition gate
  first failed: one 1 µV sample of SENSE differed between 10 µs and 10 ms
  grants. The raw solver points diverged at 16.2 ms, long before any edge.
  ngspice had accepted a point 0.5 fs (just outside the grant tolerance)
  below the lattice point. The park test (`time >= target - tol`, rounded)
  said "not at the grant", so a one-cell run took a micro-step to 16.2 ms.
  The lattice clamp (`next_lattice_s`) also said "not on the lattice point",
  but it then found the next point from `time` rounded to fs, which is
  16.2 ms, so it clamped to 16.21 ms and a long grant skipped 16.2 ms.
  Both now decide in `f64` with the same exact subtraction: the park test is
  `target - time <= tol`, and the clamp steps to `kL` whenever `time` is
  below `kL` by more than the tolerance. Every partition now takes the same
  steps. Unit test `next_lattice_point_is_consistent_with_the_park_test`,
  integration test `pulse_board_is_partition_independent` (raw points,
  samples and trace of the feedback-open circuit, one-cell vs 10 ms grants,
  bit-identical). The spike's `nets.csv`, `nets.vcd` and `events.jsonl`
  hashes are unchanged (09fed4ac…, da42656b…, 95775a08…), as are the
  existing ngspice tests.
- **`examples/feedback-open` deviates from the step 4 text.** The plan says
  "PA6 is probed but not loaded by the circuit, so the graph is ngspice→U1".
  But if PA5 still drives SENSE, U1→ngspice (PA5) and ngspice→U1 (PB0)
  remain a cycle whatever PA6 does. The open variant therefore drives SENSE
  from a circuit source with the firmware's PA5 timing,
  `V_DRV PULSE(0 3.3 50m 5n 5n 49.999995m 100m)` behind 25 Ω, plus R2 and
  C1 as before. PA5 is not bound, and PA6 is an unconnected `digital_out`,
  probed. The firmware is the same ELF. The graph is ngspice→U1 and the plan
  is [ngspice, U1].
- **Analytic crossings.** The table under "Feedback-path correctness" leaves
  out the 5 ppm of `cin` and half the 5 ns drive ramp. With both included,
  the rising crossing is 0.954854 ms after the PA5 edge, and the run gives
  50.954859 ms. The 5 ns gap is the linear interpolation between solver
  points at most 10 µs apart. The cells are as the table says: (50.95,
  50.96] and (101.45, 101.46] ms. From 299.99993 ms on, the PA5 edges drift
  by tens of ns, as in the spike (Renode's SysTick reload timing), so
  `check_feedback.py` computes each analytic crossing from the measured PA5
  edge (the RC charge carried over).
- **Gates (measured).**
  - **PB0 in the analytic cells, every period:** all 9 PB0 transitions of
    the 500 ms run land in their analytic cells: 50.95–50.96, 101.45–101.46,
    150.95–150.96, 201.45–201.46, 250.95–250.96, 301.45–301.46,
    350.95–350.96, 401.45–401.46 and 450.95–450.96 ms. The largest
    difference from the analytic time is 5.3 ns. The tenth PA5 edge
    (499.99987 ms) has no crossing before the end of the run.
  - **PA6 never before `ceil_L(t_x)`:** each of the 9 PA6 edges is at
    `ceil_L(t_x) + 1 fs` (lattice rule 1), inside
    `(ceil_L(t_x), ceil_L(t_x) + L]`.
  - **Registration order swapped** (`make feedback-order`, and for the open
    variant inside `make feedback-open`): `nets.csv`, `events.jsonl` and
    `nets.vcd` byte-identical.
  - **10-run determinism** (`make feedback-determinism`): `nets.csv`
    1f610526…, `events.jsonl` c4855b92…, `nets.vcd` 7ad78d8c…, identical in
    all 10 runs and equal to `make feedback`'s run.
  - **Golden snapshot `tests/golden/feedback/`:** `sense.csv` and
    `led_b.csv` (10 kHz, checked within 1 mV / 1 sample by `golden.py`) and
    `pin_edges.jsonl` (exact). `make golden-update` regenerates them.
  - **`examples/feedback-open` partition gate:** at `--max-quantum` 10 µs,
    100 µs, 1 ms, 10 ms, 50 ms and 500 ms (50 000, 5 000, 500, 50, 10 and 1
    grants), `nets.csv` 819cd24b…, `nets.vcd` fa0c9668… and the non-grant
    records d7c525b7… equal the committed one-cell reference hashes
    (`tests/golden/feedback-open/partition.sha256`). The 10 ms run passes
    `check_feedback.py --open`: the same 9 cells, and PA6 at
    `ceil_L(t_x) + 1 fs` with Renode's `RUN_FOR` split at `ceil_L(t_x)`.
  - ngspice tests (`engines/analog-ngspice/tests/threshold.rs`): the RC
    crossings are within 1 µs of the analytic times, in the analytic cells,
    and bit-identical for 10 µs, 70 µs and 1 ms grants. A slow ramp with
    0.3 V ripple through the 0.8–2.0 V band gives exactly one transition per
    direction, where a single 2.0 V threshold would cross 14 times. The
    `cin` glue moves the crossing as expected, and bad models are rejected.
- **One-cell cost of `examples/feedback`** (500 ms, `L` = 10 µs). This is
  the Part A baseline that step 8's "≥ 10× vs step 4" is measured against.
  Every run takes **50 000 grants**, all `loop_quantum` except the last,
  which is `engine:ngspice` (its `t_stop` ties `t_end`). Measurement
  protocol: interleaved runs, N = 5 per case, medians, startup separate,
  load average 3.6–5.0 (other work shared the host).
  - Default `--verify edges`: simulation **31.8 s** (0.64 ms per grant;
    runs 26.8–37.1 s), startup 3.9 s, total 36.0 s, user+sys CPU 33.1 s.
  - `--no-verify` (`final`): simulation 33.8 s (27.9–38.7 s), total 37.6 s,
    CPU 34.8 s.
  - All ten runs are byte-identical to `make feedback`'s outputs.
  - `--no-verify` buys nothing here, because `Edges` already checks only the
    few dozen grants that carry one of the 28 edges or an input. The ADR's estimate of 18.12 s
    ("Expected speed-up", feedback Part A) was a profile on a less loaded
    host. The measured cost per grant (0.64 ms) matches the spike's
    one-cell runs on this host (45.9 s for 50 000 grants in step 3's perf
    gate, with more load).
  - Single runs elsewhere: 29.0–52.7 s of simulation in `make feedback`,
    and 51–58 s in the 5-parallel `make feedback-determinism`.
  - For comparison, `examples/feedback-open` takes 50 grants and 2.1 s of
    simulation at the default 10 ms, against 34.8 s in one-cell grants
    (`make feedback-open`).

### Amendment 5: the ADC platform (approver decision 4, ahead of step 9) (2026-11-08)

**Status:** Accepted. Resolves Context fact 8 and Open question 4 for
Part C. No `spec/`, kernel or engine change: `examples/adc` is a Renode-only
platform check that step 9 builds on.

> **Superseded for the STM32F072 board by ADR-005** (2026-11-09,
> `docs/adr/005-adc-model.md`, approver decision 1). The facts below about
> Renode's `STM32F0_ADC` still hold, and this amendment's test still runs
> (`make adc-renode`, the stock model), but `examples/adc` now runs on
> Breadboard's own ADC model (`BbStm32F0Adc`: TIM3 TRGO hardware triggers,
> RM0091 conversion timing, the analog watchdog at the end of conversion)
> with `BbStm32Timer` (TRGO), on the overlay
> `engines/cpu-renode/platforms/stm32f072-bb.repl`. Its pushes are keyed by
> the 12-bit code and delivered as timed inputs of a sampled input
> (ADR-005 D3, D5), which amends D6 and Amendment 10 below. The stock path
> stays reachable as `bb run --adc-model stock` (firmware
> `adc_board_isr.elf`, the former `adc_board.elf`) with its own committed
> references (`tests/golden/adc-stock`, `tests/golden/adc-open-stock`). The facts below were checked against
the Renode 1.17.0 install and its sources (renode `v1.17.0`, infrastructure
submodule `066a7f13`), and then measured.

- **Decision: an existing model, no in-repo STM32F1 ADC.** Renode 1.17.0's
  `platforms/cpus/stm32f072.repl` (via `stm32f0.repl`) has
  `adc: Analog.STM32F0_ADC @ sysbus 0x40012400` (`referenceVoltage: 3.3`,
  `externalEventFrequency: 1000`, IRQ 12). `STM32F0_ADC` is an
  `STM32_ADC_Common`, which implements `IADC`. The External Control `ADC`
  command (command 4, `ADC.cs`) finds the instance by name (`adc`), and
  `SetValue(channel, uV)` sets the channel's default `ADCChannelSource`
  (`IADCExtensions.SetVoltage`). The platform loads offline (no `ApplySVD`).
  The other candidates do not work: `STM32_ADC` (F4/F7/L0) is not an `IADC`,
  takes queued samples (`FeedSample`), and has neither the analog watchdog
  nor external triggers. The G0/L5/H7/WBA models share `STM32_ADC_Common`,
  so the F0 one has nothing to gain over them, and its CPU (Cortex-M0) is
  the closest to the F103.
- **Consequence for the demo board.** Part C's demo is a separate STM32F072
  board, `examples/adc`, not the F103 feedback board ("ADC on the same
  board" under Feedback-path correctness). The ADC input is channel 1 on
  PA1. The Renode engine can load the platform today through
  `Platform::Repl("platforms/cpus/stm32f072.repl")`. Step 9 adds the `ADC`
  command to `protocol.rs` and the `adc_in` binding.
- **Firmware** (`examples/adc/firmware`, `adc.elf`): TIM3 updates every
  1 ms, and its ISR starts one conversion (`ADSTART`). The analog watchdog
  watches channel 1 with the window [1241, 2482] (1.0 V to 2.0 V). Its ISR
  drives PA5 (ALARM) high, and the next in-window conversion drives it low.
  A status block sits at 0x20000000. The build is reproducible.
- **Model facts that step 9 must follow** (pinned by the test):
  1. **The conversion mapping** is
     `code = round_half_even(floor(uV / 1000) / (vref * 1000) * (2^bits - 1))`,
     computed in IEEE double. `Sample.Voltage / 1000` is a uint division,
     so the model sees whole millivolts. This replaces D6's
     `floor(v / vref * 2^bits)`. The analog watchdog compares this code.
     Since 1 mV is coarser than one 12-bit code at 3.3 V, the exact and
     cheapest push rule for `adc_in` is: emit a transition when
     `floor(uV / 1000)` changes. It is also exact whatever resolution or
     alignment the firmware selects at run time, which a code-change rule
     with a fixed `bits` is not.
  2. **No saturation.** `ADC_DR` is not saturated at 4095: `ClampSample`
     clamps to the 16-bit DATA field, so 3.4 V reads 4219. The producer
     must clamp the delivered voltage to [0, vref], as real silicon
     saturates.
  3. **`SetValue` of an unchanged value has no side effect.** It only
     replaces the default sample (the RESD stream is null). Pushing at
     every lattice point and pushing only at the changes are therefore
     equivalent on the Renode side (gate 4 below).
  4. **Hardware triggers are not modelled.** With `EXTEN != 0` the model
     ignores `EXTSEL` (it is a tag) and converts on its own managed-thread
     clock entry at `externalEventFrequency`, from the `ADSTART` write.
     The demo therefore starts conversions from the TIM3 ISR, which keeps
     the conversion instants under firmware control. Those instants also
     come from a timer that Part B's nearest-event scan already covers. A
     board that uses `EXTEN` adds one more clock entry, which step 9's
     watch and Part B would have to see.
  5. **TIM3's period on Renode is ARR ticks, not ARR + 1.**
     `STM32_Timer` sets `Limit = ARR`, so ARR 999 at 1 MHz updates every
     999 us. In this platform every `STM32_Timer` is clocked at a fixed
     10 MHz, whatever RCC is set to.
- **Gate (measured):** `make -C examples/adc test`
  (`examples/adc/renode_adc_test.py`, Renode only, External Control with
  `L` = 10 us and lattice-aligned `RUN_FOR`s, `SetValue` while paused on a
  lattice point). It passes in WSL in 14.7 s for four Renode runs.
  1. The ADC has 19 channels, and `GetValue` returns exactly the microvolts
     that `SetValue` wrote.
  2. **`SetValue` changes the converted value.** The 11 changes over 30 ms
     give, at each of the 31 observations, the code the mapping above
     predicts for the value in effect at the last conversion: 1861, 745,
     2048, 3102, 2482 (2.000999 V is truncated to 2000 mV, which equals HT
     and is inside the window), 1240, 1241, 4219, 0 and 1861. A 0 V glitch
     that is restored before the next conversion is never converted.
  3. **Watchdog.** The watchdog flags exactly the 15 out-of-window
     conversions. The 8 ALARM edges land at `k * 999 us + 120 ns`, the
     conversion instants.
  4. **Determinism and push equivalence.** Two runs that push at the
     changes and one run in one-cell `RUN_FOR`s that pushes at every
     lattice point give byte-identical transcripts (sha256 29c76a27…):
     the status words at every observation, plus every ALARM edge with its
     Renode stamp.
  5. **The hardware-trigger build** (`adc_hwtrig.elf`: `EXTSEL` = TIM3_TRGO,
     TIM3 at 2 ms) makes 20 conversions against 10 TIM3 updates in
     20.5 ms. The model converts at its 1 kHz rate, not on TRGO (fact 4).
- **Not yet wired into the top-level `make test` or CI.** This change is
  limited to `examples/adc` and this ADR, so the top-level Makefile is left
  alone. Step 9 adds the target (`make -C examples/adc test`; about 15 s)
  next to the `adc_in` gates.

### Amendment 6: step 6 (kernel per-grant plan and early stop, D5) as implemented (2026-11-08)

**Status:** Accepted with step 6. `spec/time-grant.md` (header;
Definitions: `loop_quantum`, `quiet_until`, lookahead candidates, early
stop; state machine and table; invariants 1, 2, 3 and new 8; new section
"Quiet grants"; Exchange step 2; "What engines MUST NOT do") and
`spec/event-stream.md` (`limited_by`: `stop:<engine>` is no longer reserved,
and `engine:<name>` can be a `quiet_until` bound) are updated in the same
change. No record gains a field; with lookahead off (the default) nothing
changes, so every existing hash is unchanged.

- **What landed.** `Engine::quiet_until`, `Engine::can_stop_early` and
  `Engine::advance_until`, defaulted as the "Exact changes" sketch says
  (no promise, `false`, `advance_to(t)` returning `t`);
  `EngineError::PromiseBroken { promised, at }`;
  `SchedulerConfig::lookahead` (default `false`);
  `SchedError::PromiseBroken { engine, promised, at }`; the `stop:<engine>`
  limiter; and, for tests and diagnostics, `Scheduler::record_plans` /
  `Scheduler::plan_log` returning one `GrantPlan { from, until, order,
  quiet, stop, queried }` per grant. All additive: existing engines and
  mocks compile unchanged. The struct-literal `SchedulerConfig`s in
  `cli/src/main.rs` and `engines/cpu-renode/tests/blinky.rs` gain
  `lookahead: false` (no behaviour change); the `bb run --lookahead` flag
  and Renode's `quiet_until` are step 5's.
- **Who is asked (candidates).** D5 says "the quiet candidates" without
  defining them. A candidate is an engine in a feedback loop (a component
  of more than one engine, or reading a net it drives) for which a quiet
  grant with `Q = {c}` passes the D5.2 structural checks, computed once at
  the first `run`. So ngspice in `examples/feedback` (its producer U1
  cannot stop early) and a CPU in MCU→MCU feedback are never asked, and
  never pay the 0.3–0.7 ms Query. The checks are repeated per grant for the
  actual `Q`. Phase 1 has one CPU, so this is exact there.
- **When they are asked.** Only when the loop cap binds:
  `floor_L(g') > now + loop_quantum`, where `g'` is the Grant-row minimum
  without the loop term. Otherwise no quiet grant could be longer, the
  Query is skipped and the back-off is not touched.
- **`G` includes the aligned sample term.** D5.1 writes
  `G = floor_L(min(t_safe_i, now + max_quantum, t_end, quiet_until_c))`. A
  quiet grant must not skip an aligned sample instant either (invariant 7),
  so `G` is `floor_L` of the full Grant-row minimum without the loop term,
  and the `quiet_until` terms. `bb` uses sampled probes, so this changes
  nothing there.
- **A useful promise.** `quiet_until = now` is no promise (D5); a value
  with `floor_L(q) <= now` cannot lengthen a grant either, so a promise
  counts (for `Q` and for the back-off) only when `floor_L(q) > now`.
- **The audit and the open interval.** D5 defines the promise on the open
  interval `(now, quiet_until)`, and D5.4 asks for "no output transition in
  `(now, r]`". These differ only for a change exactly at `r = q` (a
  promise on the lattice, granted to the end). The kernel follows the
  promise: a change at `t < q` is `PromiseBroken`; a change at `t = r = q`
  is allowed. It reaches the engines advanced before the quiet engine at
  the boundary and takes effect from `r` on, which is what a one-cell run
  gives (ngspice: a ramp from `q`). For Renode this case does not arise: a
  write at a lattice sync is reported 1 fs later (D2 rule 1), and an
  off-lattice `q` floors below itself. The mock gate covers both (a wake
  at 5 ms, on the lattice, and at 12.345678 ms).
- **The wake audit's contract.** An engine that sees its own early wake
  without an output (Renode: the plugin's WFI-exit counter) returns
  `EngineError::PromiseBroken` from its advance; the scheduler turns that
  into `SchedError::PromiseBroken` with the engine's name, from any grant.
  `quiet_until` is asked in Query before any input of the grant is
  delivered and may be skipped by the back-off, so it must be a pure read.
- **The early stop is checked.** After the first engine's
  `advance_until(G, watch)` the kernel checks `now < r <= G`, `r` on the
  lattice (or `= G`), and that `r` is `min(ceil_L(t_x), G)` for the first
  change `t_x` on a watched net in `(now, r]`, or `G` if there is none;
  otherwise it is a protocol error of that engine. A quiet engine that
  advanced past a changed input would compute something a one-cell run
  does not, so this is not left to the engine.
- **Zero producers.** D5.2 asks for exactly one producer feeding `Q`. With
  none (for example a CPU that only reads its own outputs), a long grant
  would also be safe, but it is not needed for any Phase 1 board; the
  kernel follows the ADR and falls back.
- **"First in the topological order".** As written: the remaining graph's
  Kahn order with ties by registration index. An unconnected engine with a
  lower registration index therefore comes first and the grant falls back
  (a mock gate). The plan order of the grant is that Kahn order.
- **The `grant` record of a quiet grant** is emitted once the early stop
  `r` is known, after the first engine's advance. No other record of the
  grant is emitted before Exchange, so the stream order is unchanged.
- **Back-off.** Per candidate: after `k` consecutive Queries without a
  useful promise, the next `min(2^k, 64)` grants at which it would be asked
  skip it. A useful promise resets `k`. Measured: a CPU that never promises
  is asked at grants 1, 4, 9, 18, 35, 68, 133, 198, 263, ...
- **Gates** (`bbcore/tests/lookahead.rs`, mock CPU `u`: lattice-bound,
  quiet until its next timer wake while no reaction is pending, reacting
  to a rising input at `ceil_L(t) + 1 fs`; mock producer `n`: stops early;
  wired `u.P -> n.A`, `n.B -> u.IN`, `L` = 10 µs, `max_quantum` = 10 ms):
  - **equivalence** (`lookahead_changes_only_grant_records`): 50 ms with
    lookahead on gives the one-cell run's (5000 grants) non-grant records
    byte for byte, 12 edges including a sub-cell pulse, in 22 grants (10 quiet);
  - **a quiet producer with its consumer advanced first**
    (`a_quiet_producer_with_its_consumer_advanced_first`): the first grant
    runs `[n, u]` with `Q = {u}`; one-cell grants keep the static `[u, n]`;
  - **an early stop shrinks `g` for later engines**
    (`an_early_stop_shrinks_the_grant_for_later_engines`): `n`'s edge at
    3.000001 ms stops it at 3.01 ms (`stop:n`) instead of `u`'s 5 ms
    promise; `u` gets the edge before it advances to 3.01 ms; quiet grants
    are also labelled `engine:u` (floored to 12.34 ms for a wake at
    12.345678 ms) and `max_quantum`;
  - **a stopping engine that is not first falls back**, and so does a
    producer that cannot stop early
    (`a_stopping_engine_that_is_not_first_falls_back`);
  - **a remaining cycle falls back** (`a_remaining_cycle_falls_back`);
  - **two producers feeding `Q` fall back**
    (`two_producers_feeding_q_fall_back`); every fallback grants one cell
    and asks nobody;
  - **a broken promise and a broken wake each raise `PromiseBroken`**
    (`broken_promises_and_wakes_raise_promise_broken`): an output at 2.5 ms
    under a 9 ms promise (`at` 2.5 ms), and an engine-reported wake at
    1 ms under the 5 ms promise;
  - **the back-off depends only on history**
    (`the_back_off_depends_only_on_history`): the exact Query sequence
    above, identical in two runs, and reset by a promise (asked at 0,
    3.01 and 3.04 ms in the feedback run);
  - **identical plans across two runs**
    (`plans_are_identical_across_two_runs`): `plan_log`, events and every
    engine call identical;
  - an acyclic graph never asks (`quiet_grants_respect_other_bounds`).

### Amendment 7: step 7 (ngspice `advance_until`) as implemented (2026-11-08)

**Status:** Accepted with step 7. No `spec/` change: the early-stop
contract (`advance_until`, invariant 1, "Quiet grants") landed with step 6
(Amendment 6), and this step implements it for ngspice. No change for
`advance_to`, so every existing output and hash is unchanged.

- **What landed.** `NgspiceEngine::can_stop_early()` is `true` when the
  engine has a grant lattice (`NgspiceConfig::lattice`) and at least one
  thresholded digital output (`digital_outputs`); otherwise it stays
  `false` and the kernel never asks it to stop. `advance_until(t, watch)`
  takes the names of thresholded digital outputs: an analog output or an
  unknown pin is a protocol error, and so is a call without a lattice. An
  empty watch is `advance_to(t)`. `adc_in` code-change watches are step
  9's.
- **How it stops.** The detection runs where the solver points are made:
  in the `GetSyncData` callback, at every accepted point of an
  `advance_until` grant (`loc == 0`, before the park test), the solver
  thread reads the last value of the `time` vector and of each watched
  node (`ngGet_Vec_Info`). It applies `DigitalIn::threshold` from the
  levels at the grant start, and computes a level change's crossing with
  the same interpolation, rounding and clamping as `threshold_window`
  (Amendment 4). At the first change, at `t_x`, it lowers the grant end
  to `ceil_L(t_x)` (at most `t`). The lattice clamp (D2) has put a point on
  every lattice point, so the solver is at or before that point, takes its
  normal steps and parks there. The park test, the clamp and the
  breakpoint release then run exactly as in a grant that ended there. Two
  self-checks turn any inconsistency into an error rather than a silent
  difference:
  1. the `time` vector's last value must be the accepted point,
     bit for bit;
  2. after parking, the stop must equal `ceil_L` of the first watched
     transition of the trace that `threshold_window` rebuilds from the
     window's points (or `t` if there is none).
  The kernel checks the same thing (Amendment 6). The cost is one vector
  lookup per watched node, plus the time vector, per accepted point, and
  only in `advance_until` grants.
- **Gates (measured)** (`engines/analog-ngspice/tests/until.rs`, `L` =
  10 µs):
  - **The RC crossing parks at exactly the analytic `ceil_L(t_x)`**
    (`rc_crossing_parks_at_the_analytic_lattice_point`). This is the
    feedback RC (25 Ω + 1 kΩ, 1 µF + 5 pF `cin`): PA5 rises at 1 ms + 1 fs
    and falls at 8 ms + 1 fs, delivered before the grant that holds each
    edge, and grants are `advance_until(now + 10 ms)` watching `U1.PB0`.
    The analytic crossings, 1.954854433 ms and 9.451393099 ms, lie in the
    cells ending at 1.96 ms and 9.46 ms. The stops are exactly 1.96 ms
    (from the 10 ms grant end) and 9.46 ms (from 11.96 ms), so the run
    takes 3 grants against 1200 one-cell ones. The transitions are at
    1.954859687903 ms and 9.451387767786 ms.
  - **Solver points identical to the one-cell run:** all 1324 raw points
    (time and value bits), and the trace, are bit-identical to the
    `advance_to(now + L)` run. The same holds without a watch in 10 ms
    grants, with no stop.
  - **Two runs are bit-identical:** points, trace, stops and grant count.
    The test binary was also run 10 times, with identical output.
  - **Hysteresis** (`hysteresis_gives_one_stop_per_direction`): a slow ramp
    with 0.3 V ripple through the 0.8–2.0 V band crosses a single 2.0 V
    threshold 14 times. It gives exactly one transition per direction
    (High at 2.109593665 ms, Low at 6.366348705 ms) and exactly one stop
    per direction, at 2.11 ms and 6.37 ms, with solver points equal to the
    one-cell run's.
  - The contract (`advance_until_contract`): no lattice or no digital
    output means `can_stop_early() == false`, and watching an analog
    output is an error.
- **Steps 6 and 7 together** (`kernel_quiet_grants_with_ngspice_match_one_cell`).
  This gate is not in the plan; it was added as evidence ahead of step 8.
  The kernel runs with `lookahead` on, a lattice-bound mock of the
  feedback firmware (PA5 toggles at 1, 8 and 15 ms + 1 fs, and PA6 copies
  PB0 at `ceil_L(t) + 1 fs`; it is quiet until its next output) and the
  real ngspice RC. Over 20 ms the run takes 25 grants, three of them
  `stop:ngspice`, against 2000 one-cell grants. All 9 `pin_edge` records
  and the 10 µs sampled SENSE CSV are byte-identical to the one-cell
  (`lookahead` off) run. The Renode side of the same flow is step 5's
  plugin, and the full equivalence on `examples/feedback` is step 8.
- **`make check`** was run on a clean worktree of the step 6 commit plus
  exactly these step 7 files, because the shared working tree held
  another agent's unfinished step 5 edits to `engines/cpu-renode`. The
  first run failed two Renode tests (`blinky.rs`) at startup with
  "Connection reset by peer" during the External Control handshake. That
  is the startup flake recorded in Amendment 3. The host was at load
  average 13.6, with 11 Renode processes from parallel work, and step 7
  changes no Renode code. The re-run was green: fmt-check, clippy, every
  cargo test, the spike (`nets.csv` 09fed4ac…, `events.jsonl` 95775a08…,
  `nets.vcd` da42656b…), determinism (10 runs), golden, feedback
  (1f610526…, c4855b92…, 7ad78d8c…, the Amendment 4 hashes) and
  feedback-order.

### Amendment 8: step 5 (Renode lookahead plugin, D5 Renode side) as implemented (2026-11-08)

**Status:** Accepted with step 5. It landed after steps 6 and 7, which were
built in parallel against the defaulted trait methods. No `spec/` change:
the contract (`quiet_until`, `EngineError::PromiseBroken`, invariant 8,
"Quiet grants") landed with step 6 (Amendment 6), and this is its Renode
implementation. With `--lookahead off`, the default, every output and hash
is unchanged.

- **What landed.**
  - `engines/cpu-renode/platforms/bb_lookahead.cs`, the read-only block.
  - In the engine:
    - `RenodeConfig::lookahead: LookaheadCfg { plugin, enabled, address,
      cache_dir }`, with the address defaulting to 0x5FFF0000.
    - `RenodeEngine` implements `quiet_until` and the wake audit.
    - `LookaheadStatus` (one decoded Query), `lookahead_query`,
      `lookahead_stats` and `lookahead_startup`.
    - Test knobs: `Fault::StretchPromise { ns }` and
      `RenodeConfig::extra_monitor`. The second takes monitor lines that run
      before arming; `bb` never sets it.
  - In `bb run`:
    - `--lookahead off|on` sets `SchedulerConfig::lookahead` and turns the
      promises on.
    - A board with a feedback loop loads the plugin in both modes, as D5
      requires. The board is cyclic when the MCU has both a `digital_in` pin
      and a `digital_out` pin connected to the circuit. `bb` decides this
      from the board, because the engine must start before the kernel builds
      its plan, and checks it against `Plan::cyclic` after the run.
    - `--lookahead-plugin auto|always|never` is a test knob for the
      inertness gate. `on` together with `never` is rejected.
  - Make targets `lookahead-inert`, which runs in CI job `feedback`, and
    `lookahead-startup`. `make firmware` also builds
    `engines/cpu-renode/tests/firmware`.
- **Plugin delivery (approver decision 9), resolved.** These facts were
  checked in the Renode 1.17.0 sources and then measured.
  - **Why not `include` the source.** The monitor's `include`
    (`IncludeFileCommand.cs`) takes only `.cs`, `.py`, `.repl` and monitor
    scripts. A `.cs` file goes through `Monitor.TryCompilePlugin` to
    `AdHocCompiler` (Roslyn) on every run, which costs about 1.6 s
    (measured: 4.3–4.7 s against 2.7–3.0 s for the same script).
  - **Why not Renode's own cache.** Renode's compiled-files cache
    (`EmulationManager.CompiledFilesCache`) is off unless the user's Renode
    config sets `general.compiler-cache-enabled`. A run must not depend on
    that.
  - **How a prebuilt assembly can be loaded.** No monitor command loads one,
    but `TypeManager.Instance.ScanFile(path)` does, and the monitor's Python
    can call it.
  - **Decision.**
    - The engine writes the source and a generated loader
      (`bb_lookahead_load.py`) to its workdir, and the script runs `include`
      on the loader.
    - The loader loads the cached assembly with `ScanFile`. Without a cache
      entry, it compiles the source with Renode's own `AdHocCompiler` (so the
      assembly references the installed Renode), loads it, and caches it.
    - The cache key is FNV-1a 64 of the source and the canonical Renode
      launcher path, so each Renode install gets its own entry. The cache
      lives in `~/.cache/bb/renode-plugins` (`$BB_CACHE_DIR` and
      `$XDG_CACHE_HOME/bb` override it).
    - The cache write copies to a temporary file named after the process id
      and then renames it, so concurrent starts are safe. A failed write is
      only a warning.
    - Any load failure writes an error file and exits Renode with code 3.
      The engine reports the error at once. Without the exit, a failed
      monitor command would leave Renode waiting with no External Control
      server until the 120 s startup timeout.
- **Script order.**
  1. The loader and `machine LoadPlatformDescriptionFromString
     "bbLookahead: Miscellaneous.BbLookahead @ sysbus 0x5fff0000"` run
     right after the platform.
  2. `sysbus.bbLookahead Arm` runs after the firmware, the emulation
     settings and any extra monitor lines.
  3. Both come before `emulation CreateExternalControlServer`, so the
     self-test's host-backend check sees only the host machine.
- **Correction to D5, "Hook use".** D5 says that arming the WFI hook
  changes a tlib setting. In Renode 1.17.0 the NVIC registers a WFI hook of
  its own when it is constructed (`NVIC.cs:901`,
  `cpu.AddHookAtWfiStateChange(HandleWfiStateChange)`). So
  `TlibSetCpuWfiStateChangeHookPresent(1)` is already set in every
  Cortex-M run, and the plugin only adds a second delegate. It changes no
  tlib setting. Cyclic boards still load the plugin in `--lookahead off`
  runs, as D5 asks, and the inertness gate below covers it.
- **Registers.** One Query reads 8 dwords:
  - STATUS: armed; self-test passed; in WFI; NVIC pending; synced action
    queued; halted; a limit exists; firmware access (sticky); a WFI exit
    since the last snapshot; self-test failure reasons in bits 16–23;
  - `NearestLimitIn` (ns);
  - the clock-source time (ns);
  - the WFI exit counter;
  - the clock time of the first WFI exit since the previous Query.

  Reading STATUS takes the snapshot and resets the first-exit latch.
- **Firmware accesses.** The block detects them with
  `SystemBus.TryGetTransactionInitiator` and `TryGetCurrentCPU`. Firmware
  reads return 0, firmware writes are dropped, and both are logged once and
  set the sticky STATUS bit. The External Control `SYSTEM_BUS` read has
  neither an initiator nor a current CPU. Gate firmware `la_silent` reads
  and writes the block, and its outputs match a run without the block.
- **`quiet_until(now)`.** The engine promises `clock + NearestLimitIn`
  only when all of these hold:
  - lookahead is enabled and the self-test passed;
  - the engine is at `now`;
  - no change is carried over from the last grant end (lattice rule 3: such
    a change is reported at `now + 1 fs`);
  - STATUS says armed, in WFI, no NVIC pending, no queued action, not
    halted, and a limit exists;
  - the clock equals Renode's time.

  Otherwise it returns `now`. Other details:
  - **Queued inputs.** The promise is capped at the lattice point of the
    first queued input. In the kernel's Query nothing is queued yet.
  - **Errors.** `quiet_until` returns a plain `Time`, so a Query error is
    held and returned by the next advance.
  - **Query reuse.** The audit read after a quiet advance is itself a
    Query. If nothing has happened since (no advance and no `SET_STATE`),
    the next `quiet_until` reuses it, so a quiet stretch costs one
    `SYSTEM_BUS` read per grant.
  - **Purity.** The Query resets only the plugin's own first-exit latch,
    which is audit bookkeeping, and never emulation state, so `quiet_until`
    is a pure read in the sense of the spec. A Query skipped by the back-off
    leaves no promise, and the next advance is not audited.
- **The wake audit (D5.4), as implemented.** The audit covers the one
  advance that starts at the promise's `now`, whatever its end. Each of
  these is `EngineError::PromiseBroken { promised: until, at }`:
  - an output transition at `t < until`. This is the open interval, the
    same as the kernel's rule (Amendment 6);
  - a change carried over at the grant end when `g + 1 fs < until`;
  - a WFI exit at a clock time before `until`.

  D5.4 writes "a WFI exit at a time `< r`", and `r <= floor_L(until)`. The
  engine checks the stricter `< until`. An honest promise has no wake
  before its limit, so a wake in `[r, until)` means the limit was wrong.
  A wake exactly at a lattice limit `r = until`, which the spike's SysTick
  makes, is allowed. The wake time is the clock-source time at which tlib
  reports the exit, and the clock advances with every instruction the CPU
  reports.
- **Self-test.** The checks are those D5 lists: exactly one machine, one
  `TranslationCPU`, one NVIC, `NVIC.pendingIRQs` and
  `TimeSourceBase.delayedActions` present, and both time sources of type
  `TimeSourceBase`. A host backend counts as any external other than the
  host machine, or any host-machine element. If the self-test fails, the
  engine prints the reason bits once to stderr, never reads the block again,
  and `quiet_until` returns `now`.
- **Deviation: how the gate firmware is driven.** The gate firmware runs
  under an engine-level driver (`engines/cpu-renode/tests/lookahead.rs`),
  not under the kernel. Step 6 was landing in parallel, and the gate boards
  have no circuit.
  - At every boundary the driver asks `quiet_until` and grants
    `floor_L(min(q, now + 10 ms, t_end))` when that is more than one cell,
    otherwise one cell. The engine audits each promise.
  - The reference is a one-cell run without the plugin.
  - On top of the audit, an honesty check requires that no reference edge
    falls inside any promised window `(now, q)`.
- **Gates (measured)** (`L` = 10 µs, 60 ms per firmware; the firmware is in
  `engines/cpu-renode/tests/firmware`):
  - **The feedback example with the plugin armed and `off` is
    byte-identical to step 4 without the plugin** (`make lookahead-inert`).
    - `--lookahead-plugin never` gives `nets.csv` 1f610526…,
      `events.jsonl` c4855b92… and `nets.vcd` 7ad78d8c…. These are the
      Amendment 4 hashes, now committed in
      `tests/golden/feedback/outputs.sha256`; `make golden-update`
      regenerates the file.
    - The default run (plugin loaded and armed, `--lookahead off`) is
      byte-identical to it. Both runs take 50 000 grants.
    - The spike with `--lookahead-plugin always` gives its committed
      partition hashes.
  - **Gate firmware.** Each is equivalent to the one-cell reference: the
    same edges, every promise honoured, and no `PromiseBroken`. With the
    plugin armed and `off`, each is also identical to the reference. The
    outcome is pinned per firmware.

    | Firmware | What it exercises | Reference edges (6000 grants) | Lookahead grants (longer than one cell) | Promises |
    | --- | --- | --- | --- | --- |
    | `la_tim1pwm` | TIM1 CH1 PWM, 1 kHz, 25 %, on PA8 (timer-driven pin, CPU in WFI); SysTick on PA5 | 131 (119 on PA8) | 391 (186) | 360 |
    | `la_dma` | TIM2 update → DMA1 ch2 → `GPIOA_BSRR` (PA5 every 1 ms; the ISR only clears UIF) | 60 | 183 (61) | 115 |
    | `la_uart` | interrupt-driven USART1 TX, PA5 per message | 11 | 48 (12) | 24 |
    | `la_sleeponexit` | `SLEEPONEXIT`: only the SysTick ISR runs | 12 | 32 (12) | 24 |
    | `la_wfe` | WFE main loop woken by the ISR; SEV + WFE at start | 23 | 48 (12) | 24 |
    | `la_silent` | silent SysTick wakes every 1 ms, PA5 every 10th; firmware reads and writes the block | 6 | 190 (60) | 120 |

    None of these firmwares falls back or fails. Two facts this rests on:
    the timers' compare and update events are clock limits, so every
    promise ends at the next PWM or DMA edge; and Renode models
    sleep-on-exit and WFE through the same WFI state that the hook reports.
  - **An injected early wake with no edge raises `PromiseBroken`.** On
    `la_silent`, `Fault::StretchPromise` adds 3 ms to the first promise.
    That promise is given at 20 µs and runs to the 1 ms SysTick at
    0.999987 ms, so the stretched promise ends at 3.999987 ms. The audit
    reports `PromiseBroken { promised: 3.999987 ms, at: 0.99999 ms }`. The
    grant has no edge.
  - **The self-test fallback changes only grant records.** A UART pty
    terminal on `usart1` makes the self-test fail with reason 0x20 (host
    backend). That run gives 0 promises and 0 reads, and its edges and
    grants equal the one-cell reference (3000 grants in 30 ms). The same
    board with a passing self-test takes 100 grants and gives the same
    edges.
  - **Startup within 0.3 s of a run without the plugin**
    (`make lookahead-startup`, interleaved, N = 7, medians, cached plugin).
    Medians were 2.849 s without the plugin and 3.042 s with it, a
    difference of 0.194 s, at load average 2.8–7.4. A first, compiling start
    took 5.95 s against 3.96 s cached, under load.
  - The plugin is compiled once and cached (`plugin_is_compiled_once_and_cached`).
- **Evidence for step 8 (not a step 5 gate).** With steps 6 and 7 in
  place, `examples/feedback --lookahead on` runs 500 ms in **117 grants** and
  1.67 s of simulation, against 50 000 grants and 27.5–30.1 s with
  `--lookahead off`. Its `nets.csv`, `nets.vcd` and non-grant records
  (09d862d0…) are byte-identical to the one-cell run, with no promise
  violation. `make lookahead-inert` checks this every run.
- **Renode model facts found by the gate firmware** (pinned by the tests):
  - **TIM1 output on PA8.** `STM32F1AFIO` routes a timer's outputs to its
    pins only when the firmware writes the remap field
    (`TimRemapCallback`). After reset the pin's active function is 0, so
    `la_tim1pwm` writes `TIM1_REMAP = 0b00` explicitly. TIM1's `MOE` bit is
    only a tag, so the model ignores it.
  - **TIM2 → DMA.** `STM32_Timer` raises its update request line only while
    `UIF & UIE` hold, so DMA on update needs the update interrupt enabled
    and an ISR that clears UIF.
  - **DMA direction.** `STM32G0DMA` copies one unit per request only in the
    peripheral-to-memory direction. In the memory-to-peripheral direction it
    copies the whole block, both at enable and on every request. `la_dma`
    therefore uses the table as the "peripheral" address and `BSRR` as the
    "memory" address.
- **Process note.** The default `CARGO_TARGET_DIR` was shared with another
  agent's `git worktree` (`~/bb-wt-step7`). Cargo names workspace-member
  artifacts by their workspace-relative path, so builds in the two
  checkouts overwrote each other's `bb-cpu-renode`. Tests linked the other
  checkout's code, and the failure looked like stale source. This step was
  therefore built and checked with a private
  `CARGO_TARGET_DIR=~/.cache/bb-target-s5`. AGENTS.md now says to use one
  target directory per checkout.

### Amendment 9: step 8 (lookahead on for cyclic boards) as implemented (2026-11-08)

**Status:** Accepted with step 8. `spec/time-grant.md` is updated in the
same change: the header cites this amendment; a new definition,
**lookahead**, says it is on by default; the "Quiet grants" heading says
so; and sequence example 3 gains its Part B half, with the measured
`grant` records of the default run (the ADR's spec diff list asks for
"Part A and Part B" there). `spec/event-stream.md` and
`spec/pin-model.md` do not change. The spike and `examples/feedback-open`
are acyclic, so the kernel never asks for a promise there and every hash
of theirs is unchanged. On `examples/feedback` the default run's
`events.jsonl` now differs from the one-cell run in `grant` records only
(approver decision 5); `nets.csv` and `nets.vcd` are unchanged.

- **What landed.**
  - **`bb run`:** `--lookahead` defaults to `on` wherever Renode's
    lookahead plugin is loaded, which by default means every board with
    a feedback loop. `--lookahead off` gives the one-cell reference.
    `--lookahead-plugin never` without an explicit `--lookahead` now
    means off, because there is no promise to give; `--lookahead on`
    together with `never` is still rejected. With lookahead on, the run
    summary prints one more line: "N grants with a Query, M quiet
    grants, 0 promises broken". It is built from
    `Scheduler::record_plans` / `plan_log` and goes only to stdout. A
    broken promise fails the run (`PromiseBroken`) before that line is
    printed.
  - **`SchedulerConfig::default().lookahead` is now `true`.** The "Exact
    changes" sketch says "default false until step 8". It matters only
    in a cyclic graph with a candidate that promises: an engine without
    `quiet_until` never promises, so its Queries return no promise and
    the back-off thins them out. The `SchedulerConfig` struct literals
    in the tests set the field explicitly and do not change.
  - **Firmware:** `examples/feedback/firmware/feedback_poll.c`
    (`build/feedback_poll.elf`), the polling variant. The board and pins
    are the same. SysTick toggles PA5 every 50 ms. The main loop
    busy-polls PB0 and copies each change to PA6, with no EXTI and no
    `wfi`. `feedback.elf` is unchanged.
  - **Make targets:**
    - `feedback-ref`: the `--lookahead off` run.
    - `feedback`: now runs with lookahead on. On top of the golden
      checks it requires that `nets.csv`, `nets.vcd` and the non-grant
      records match the committed one-cell hashes byte for byte. This is
      in `make test`.
    - `lookahead-equiv`: the equivalence gate, added to CI job
      `feedback`.
    - `lookahead-perf`: the speed gates. Not in CI, like `make perf`.
    - `golden-update` now takes `tests/golden/feedback/outputs.sha256`
      from `feedback-ref`. The file is still the one-cell reference and
      gains a `non-grant-records` line (09d862d0…). Its three existing
      hashes, 1f610526…, c4855b92… and 7ad78d8c…, are unchanged.
    - `lookahead-inert` now names its modes explicitly: `never`, `off`
      (`--lookahead off`) and `on` (the default).
  - **Scripts:** `scripts/lookahead_equiv.sh` and `scripts/perf_ab.sh`,
    an A/B variant of `perf.sh` in which the two cases differ by bb
    flags rather than by `--max-quantum`.
- **How the gates were read.**
  1. **"≤ 200 grants per 500 ms" applies at `bb`'s default
     `max_quantum`, 10 ms.** `max_quantum` is a pure cap, so a 500 ms run
     at 1 ms cannot take fewer than 500 grants (measured: 562). The 1 ms
     run is held to equivalence and to no broken promise.
  2. **"0 promise violations".** A broken promise, whether an output
     before `quiet_until` or a wake, is a run failure, `PromiseBroken`
     (invariant 8; Amendments 6 and 8). So every gate run that exits 0
     has none. Every quiet grant was audited, and the summary line
     counts them.
  3. **"vs the one-cell `--lookahead off` reference".** The reference
     runs on the default platform, with the plugin loaded and armed.
     `lookahead-equiv` checks it against all four committed hashes,
     including `events.jsonl`, so it is the step 4 run byte for byte.
     Step 5's `lookahead-inert` shows that plugin-armed-and-off equals
     no plugin at all.
  4. **"≥ 10× sim time vs step 4".** A is step 4's configuration,
     `--lookahead off --lookahead-plugin never` (one cell, no plugin).
     B is `bb`'s defaults.
  5. **"polling-firmware variant is equivalent and ≤ 10 % slower than
     off".** A is `--lookahead off`, the same platform, and B is the
     default. The bound is median B simulation time ≤ 1.10 × median A.
     The polling firmware's one-cell outputs equal the EXTI firmware's
     byte for byte: both copy PB0 to PA6 in the slice that opens at
     `ceil_L(t_x)`, which is stamped `ceil_L(t_x) + 1 fs`. So both are
     held to the same committed hashes, and no second hash file is
     needed.
- **Gates (measured).**
  - **Equivalence** (`make lookahead-equiv`; six runs in parallel, load
    average 3–5). Every run matches its one-cell reference in
    `nets.csv`, `nets.vcd` and every non-grant record, and every
    reference matches the committed hashes and passes
    `check_feedback.py`.

    | Run | Grants | `limited_by` | Queries / quiet grants |
    | --- | --- | --- | --- |
    | feedback, `--lookahead off` (reference) | 50 000 | 49 999 `loop_quantum`, 1 `engine:ngspice` | – |
    | feedback, on, `max_quantum` 1 ms | 562 | 490 `max_quantum`, 57 `loop_quantum`, 9 `stop:ngspice`, 5 `engine:U1`, 1 `engine:ngspice` | 523 / 504 |
    | feedback, on, 10 ms (default) | **117** | 40 `max_quantum`, 57 `loop_quantum`, 10 `engine:U1`, 9 `stop:ngspice`, 1 `engine:ngspice` | 78 / 59 |
    | poll, `--lookahead off` (reference) | 50 000 | as feedback off | – |
    | poll, on, 1 ms and 10 ms | 50 000 | as off | 774 / 0 |

    The polling CPU never sleeps, so it never promises: it is asked at
    the back-off's grants (774 of 50 000) and every grant stays one
    cell.
  - **Order and determinism with lookahead on.** `make feedback-order`
    compares all three files, `grant` records included. The swapped
    registration order gives the same plan for every grant, because the
    remaining graph ngspice → U1 has no ties.
    `make feedback-determinism` now runs 10 lookahead-on runs.
  - **Speed** (`make lookahead-perf`, PERF_N = 5, interleaved A/B,
    medians; load average 2.7–11.1, from other work on the host; startup is
    reported separately):

    | Case | A: simulation / CPU / grants | B: simulation / CPU / grants | Result |
    | --- | --- | --- | --- |
    | `examples/feedback`: A = step 4 (`--lookahead off --lookahead-plugin never`), B = defaults | 31.67 s / 25.84 s / 50 000 | **1.20 s** / 4.07 s / **117** (every run) | **26.4×** ≥ 10×; ≤ 200 grants: PASS |
    | polling firmware: A = `--lookahead off`, B = defaults | 34.58 s / 32.81 s / 50 000 | 35.82 s / 34.33 s / 50 000 | B / A = **1.036** ≤ 1.10: PASS |

    In both cases every B run matched A in `nets.csv`, `nets.vcd` and the
    non-grant records. Startup medians were 2.74 / 2.86 s (feedback) and
    2.64 / 2.54 s (poll). Single runs varied much more than the
    polling-firmware effect: A ranged from 32.1 to 57.7 s and B from 34.1
    to 53.2 s, while the CPU-time medians differ by 4.6 %. What the
    polling variant pays for lookahead is its 774 Queries, one
    `SYSTEM_BUS` read each, because the back-off asks at most once per 65
    grants. The 10 % bound holds on these medians. On a busier host a
    single A/B pair can cross it in either direction, so the gate must be
    read with the protocol (medians of interleaved runs), not from one
    pair.
- **Not changed.** The README cost table, the final `make golden-update`
  of every hash and the AGENTS.md rules are step 10 (Docs). This step only
  corrects the README and AGENTS.md text that the new default made wrong
  (the feedback board "correct but slow until Part B", the make targets),
  and adds one cost-table row for the default feedback run.

### Amendment 10: step 9 (ADC, D6) as implemented (2026-11-08)

*Amended by ADR-005 (2026-11-09): the whole-millivolt push key, `SetValue`
splits and the code-change watch below now apply to `--adc-model stock`
only; `examples/adc` runs on Breadboard's model with the code12 key, timed
inputs and no watch on the ADC pin. The goldens of this amendment moved to
`tests/golden/adc-stock` and `tests/golden/adc-open-stock`.*

**Status:** Accepted with step 9. It builds on Amendment 5 (the platform:
Renode 1.17.0's STM32F072 and its `STM32F0_ADC`). `spec/pin-model.md` is
updated in the same change: the header, a new `adc_in` row and section, and
glue rule 6. `spec/time-grant.md` is updated too: the header; the **trace**
definition (an `adc_in` pin is a traced analog pin, and an engine that must
apply an `Analog` entry at its time implements `apply_input_trace`); the
**early stop** definition (the code-change watch); Advance step 1 (a push
is applied at its lattice point, never earlier); and "What engines MUST NOT
do". `spec/event-stream.md` does not change: pushes are `Analog` changes and
produce no record. The kernel does not change either: its trace checks,
pre-advance delivery, early-stop check and audit already handle `Analog`
entries. `make golden-update` reproduces every committed golden file byte
for byte. Its only new outputs are the ADC reference hashes, so the spike
and feedback hashes do not change.

- **What landed.**
  - **bbcore:** `pin::AdcIn { vref, bits }` and `PinModel::AdcIn`, with
    `delivered_microvolts` (round to µV, clamp to `[0, vref]`), `push_key`
    (whole millivolts), `key_volts` and `code` (the model's conversion,
    Amendment 5 fact 1, for checks).
  - **ngspice:** `AdcOutputBinding` and `NgspiceConfig::adc_outputs`, plus
    `NgspiceConfig::adc_push: AdcPush::{OnChange, EveryLattice}`.
    - An ADC output needs the lattice. It adds no glue.
    - At every boundary the engine finds the solver point on each lattice
      point of the window, using the same predicate as the lattice clamp. A
      missing point is an error.
    - It emits an `Analog` transition at that lattice point when the push
      key changes, delivering `key * 1000` µV. `EveryLattice` emits one at
      every lattice point with the raw clamped µV.
    - The boundary value is the last delivered value. `sample_output`
      returns the value in effect at `t`.
    - `can_stop_early` holds with ADC outputs alone. `advance_until`
      watches ADC pins: the solver-thread callback evaluates the push rule
      at the point on each lattice point and stops right there.
  - **Renode:** `PinDirection::Adc`, `PinSpec::adc(name, adc, channel)`,
    and the External Control `ADC` command in `protocol.rs` (`get_adc`,
    `adc_channel_count`, `adc_get_value`, `adc_set_value`; the wire format
    of `renode_api.h` and of the Amendment 5 test).
    - Startup checks the channel against the model's count (19).
    - A value is set with `SetValue` at `ceil_L(t)`. Inside an advance this
      is the D2 `RUN_FOR` split, so the value is set while Renode is paused
      on the push's lattice point.
    - The `Verify` cross-check also reads each ADC channel back with
      `GetValue`.
  - **bb:**
    - `platform=stm32f072` loads `platforms/cpus/stm32f072.repl`.
    - The board pin `model=adc_in vref= bits=` takes its ADC channel from
      the pin (`PA0`–`PA7`, `PB0`–`PB1`, `PC0`–`PC5`). It is rejected on
      `stm32f103`, which has no ADC model.
    - An `adc_in` pin counts as an MCU input for the cyclic-board rule, so
      the lookahead plugin is loaded for it.
    - New test knob `--adc-push change|every`.
    - The ADC pin's kernel net is not added to `nets.vcd` unless it is
      probed (as a `real`). Its pushed values differ between the two push
      modes by design.
  - **Firmware:** `adc_board.elf` (`-DADC_BOARD`).
    - The TIM3 ISR toggles PA4 every 50 updates, then starts the conversion.
    - The ADC ISR copies code bits 4 and 8 to PA6 and PA7.
    - The `ADC_BOARD` code is compiled only into this build: `adc.elf`
      and `adc_hwtrig.elf` are byte-identical before and after the change
      (sha256 3890153…, fe7340c…), so the Renode-only test still pins
      them.
  - **Boards:**
    - `examples/adc/board.cir`: PA4 → 25 Ω → 10 kΩ → ADC_IN, with 33 kΩ and
      470 nF to ground (τ = 3.614 ms, settling at 2.531 V, code 3141); ALARM
      (PA5) → 330 Ω → LED. The loop is U1 → ngspice (PA4, PA5) and
      ngspice → U1 (PA1).
    - `examples/adc/board-open.cir`: the same divider, driven by a PULSE
      source with PA4's timing; every MCU output is unconnected, so the
      graph is ngspice → U1 only.
  - **Checks:** `scripts/check_adc.py` models the firmware conversion by
    conversion from `nets.csv`. ADC_IN is sampled on every lattice point in
    µV, rounded like the delivered value. The model predicts every edge of
    PA4–PA7, its level and its Renode stamp, and the run must match it
    exactly. The script also reports which grant ended at each push that
    moved ADC_IN across the watchdog window.
  - **Make and CI:**
    - `adc` and `adc-run` (`make adc` is in `make test`).
    - `adc-ref`, `adc-open-ref` and `adc-equiv` (`scripts/adc_equiv.sh`),
      and `adc-renode` (Amendment 5's `make -C examples/adc test`). The last
      two run in a new CI job, `adc`.
    - `make firmware` builds `examples/adc/firmware`.
    - `golden-update` writes `tests/golden/adc/outputs.sha256` and
      `tests/golden/adc-open/outputs.sha256`.
- **Deviation: the push rule is a whole-millivolt change, not D6's code
  change.** Amendment 5 fact 1 settled this: the model converts
  `floor(uV / 1000)`, so the rule is exact whatever resolution or alignment
  the firmware selects. `bits` documents the code mapping only. The
  delivered value is `key` mV exactly (`key * 1000` µV), and the
  every-lattice-point reference delivers the raw clamped µV. Both give the
  converter the same millivolts at every lattice point. That is the
  equivalence the first gate tests.
- **Deviation: Renode implements `apply_input_trace`.** An `Analog` value
  carries no time. With the default (`apply_inputs` per entry), a push at
  `t` delivered before the advance would take effect at the engine's `now`,
  up to a grant *early*. That violates the never-early rule. Renode's
  override applies every entry at its own `t`, digital entries included
  (their `edge_time` is `t`), so digital behaviour is unchanged. The spec
  (trace definition) now says so.
- **How the gates were read.**
  1. **"Equivalence with a reference that pushes the value at every
     lattice point."** The reference is one-cell (`--lookahead off`) with
     `--adc-push every`. Its hashes are committed (`tests/golden/adc/`;
     the open board's reference, `--max-quantum 10us`, in
     `tests/golden/adc-open/`). Every other run must match it in
     `nets.csv`, `nets.vcd` and every non-grant record.
  2. **"Timer-triggered ADC firmware equivalent in Part A and Part B."**
     The firmware starts each conversion from the TIM3 ISR. Hardware
     triggers are not modelled (Amendment 5 fact 4).
     - **Part A:** the cyclic board with `--lookahead off` (the loop cap,
       one cell), and the open board in long grants (1, 10 and 50 ms),
       where Renode splits each `RUN_FOR` at the pushes in it.
     - **Part B:** the cyclic board with lookahead at `max_quantum` 1 ms
       and 10 ms.
     - Every run also passes `check_adc.py`.
  3. **"An analog-watchdog wake inside a quiet window is caught by the
     watch, not the audit."**
     - **Why it cannot happen literally on Renode.** In Renode 1.17.0 a
       `SetValue` never wakes the CPU: it only replaces the channel's
       default sample (Amendment 5 fact 3). The watchdog compares only at
       a conversion, and every conversion runs at a clock limit: the TIM3
       update, or for `EXTEN`/continuous mode the model's managed thread.
       That thread is a `ClockEntry` on the machine's clock source
       (`Machine.ObtainManagedThread`), so `NearestLimitIn` covers it.
       Every quiet promise therefore ends at the next conversion, and the
       watchdog wake on the real board comes at the end of a promise,
       never inside one.
     - **The real board.** The gate is read as: the push that moves ADC_IN
       across the window lands inside a promised window, and the
       code-change watch cuts the quiet grant there (`stop:ngspice`).
       `check_adc.py --require-stops` checks this on the Part B runs.
     - **The literal case, with mock engines.**
       `bbcore/tests/adc_watch.rs` uses a CPU whose watchdog acts like a
       continuous comparator: an out-of-window value applied at its
       lattice point wakes it at `ceil_L(t) + 1 fs`, inside the promise.
       - `an_awd_wake_inside_a_quiet_window_is_caught_by_the_watch`: both
         wakes (3.21 ms and 31.05 ms, inside the promises to 10 ms and
         40 ms) end a quiet grant at their push (`stop:n`). There is no
         `PromiseBroken`, and the 5 edges equal the one-cell run's (5000
         grants) in fewer than 60 grants.
       - `ignoring_the_adc_watch_fails_the_run` (the control): a producer
         that ignores the watch fails the run at the kernel's early-stop
         check (invariant 8, D5.3), right after its advance and before the
         quiet CPU advances. The audit is never reached.
- **Renode facts measured on the way** (pinned by `check_adc.py`):
  - The TIM3 ISR's write is stamped at the TIM3 limit `T_k = k * 999 us`,
    or `T_k + 1 fs` on a lattice point.
  - The ADC ISR's writes are stamped `T_k + 180 ns`. `STM32_ADC_Common`
    samples at the `ADSTART` write but completes the conversion in
    `ExecuteInNearestSyncedState`, and the ISR runs in the slice of that
    synced state.
  - The conversion sees the value pushed at `floor_L(T_k)`. No run had a
    conversion on a lattice point where the previous cell's value would
    have given a different code (the check counts them: 0), so that
    ordering is not exercised.
  - The lookahead plugin at 0x5FFF0000 is unused on the F072, and its
    self-test passes there (Cortex-M0, one NVIC).
- **Gates (measured).** All runs are 300 ms, with `L` = 10 µs and the eight
  `adc-equiv` runs in parallel. Every run passes `check_adc.py`: 300
  conversions and 109 edges (PA4 6, ALARM 11, bit 4 62, bit 8 30).

  | Run | Grants | `limited_by` | Simulation |
  | --- | --- | --- | --- |
  | reference: one cell, `--adc-push every` | 30 000 | 29 999 `loop_quantum`, 1 `engine:ngspice` | 42.5 s |
  | Part A: `--lookahead off` | 30 000 | as the reference | 32.9 s |
  | Part B: lookahead, 1 ms and 10 ms | 6 344 each | 5 140 `stop:ngspice`, 903 `loop_quantum`, 300 `engine:U1`, 1 `engine:ngspice` | 20.0 s |
  | open board: reference, `--max-quantum 10us --adc-push every` | 30 000 | | 41.6 s |
  | open board: 1, 10 and 50 ms | 300, 30, 6 | `max_quantum` (and the last grant `engine:ngspice`) | 10.6, 10.1, 9.9 s |

  - **Equivalence:** every Part A and Part B run matches the reference, and
    every open-board run matches its reference, in `nets.csv`, `nets.vcd`
    and the non-grant records. The references match their committed
    hashes.
  - **Part B:** 0 promises broken (5 741 Queries, 5 440 quiet grants). Of
    the 11 window crossings, 10 end a `stop:ngspice` grant. The eleventh is
    conversion 1 at t = 0+, when ADC_IN is still 0 V. In the Part A runs the
    same crossings end `loop_quantum` grants.
  - **Speed:** in the Part B runs `max_quantum` 1 ms and 10 ms give the same
    6 344 grants, because TIM3's 1 ms limit bounds every promise. That is
    4.7× fewer grants than one-cell. While ADC_IN moves, every millivolt
    change stops a grant (the ADR's "no gain while the analog side moves").
    These are single runs on a loaded host, not a speed gate. Step 9 has
    none.
  - `engines/analog-ngspice/tests/adc.rs`
    (`pushes_are_partition_independent_and_stop_the_watch`):
    - On the divider, the default pushes are exactly the reference's
      lattice points where the whole millivolts change (2128 pushes in
      60 ms).
    - The pushes and the raw solver points are bit-identical at one cell,
      1 ms and 10 ms, and with `advance_until` watching the ADC pin.
    - `advance_until` stops exactly at the first push of each grant.
    - Two runs are bit-identical.
    - `adc_output_contract` checks the contract: a lattice is required,
      `vref` must be > 0, and an unknown watch is an error.
  - The unit tests cover `AdcIn` (Amendment 5's pinned conversions) and the
    board grammar (`adc_pins`).
- **Not changed.**
  - The README cost table is step 10. This step adds the ADC example
    section and the `make test` item.
  - `make test` grows by `make adc`, one 300 ms run of about 20 s
    simulation.

### Amendment 11: step 10 (docs, cost table, golden hashes) as implemented (2026-11-08)

**Status:** Accepted with step 10, the last step of the plan. No `spec/`
file changes in this step. `spec/time-grant.md`, `spec/pin-model.md` and
`spec/event-stream.md` were re-read against the code (the limiter labels
and tie order in `bbcore::Scheduler`, the back-off cap of 64, the Exchange
and Done order, the `limited_by` values that `bbcore::event` writes). They
already match it, because every earlier step updated them in its own
change. The list in "Other specs and docs" is complete: `digital_in`
thresholding, the `digital_out` ramp at `edge_time`, `adc_in`, and
event-stream version 1.

- **What landed.**
  - **README cost table**, measured with the protocol by a new
    `make cost-table` (`scripts/perf_ab.sh`: A = the one-cell run, B =
    `bb`'s defaults, interleaved, N = 5, medians, startup separate, user+sys
    CPU and load recorded). Every B run matched its first A run in
    `nets.csv`, `nets.vcd` and the non-grant records. The target reports
    and has no speed gate; `make perf` and `make lookahead-perf` stay the
    gates. The old table mixed `make perf`, single runs and step-8 medians;
    every row is now from this one protocol run. Load average 1.8–2.8 on
    24 logical CPUs. An orphaned Renode from the earlier profiling harness
    still held one core; this step did not stop it.

    | Board | A (one cell) | B (defaults) | Grants A / B | Sim A / B (median) | Wall A / B (median) | B startup |
    | --- | --- | --- | --- | --- | --- | --- |
    | spike, 500 ms | `--max-quantum 10us` | 10 ms grants | 50 000 / 50 | 21.58 / 1.01 s (21.4×) | 24.07 / 3.57 s | 2.54 s |
    | `examples/feedback`, 500 ms | `--lookahead off` | lookahead on | 50 000 / 117 | 20.85 / 1.19 s (17.5×) | 23.56 / 3.77 s | 2.64 s |
    | `examples/feedback-open`, 500 ms | `--max-quantum 10us` | 10 ms grants | 50 000 / 50 | 20.63 / 0.98 s (21.1×) | 23.12 / 3.58 s | 2.54 s |
    | `examples/adc`, 300 ms | `--lookahead off` | lookahead on | 30 000 / 6 344 | 16.13 / 7.64 s (2.1×) | 18.60 / 10.13 s | 2.44 s |

    Against "Expected speed-up":
    - The spike takes exactly 50 grants, 1.01 s of simulation (target
      ≤ 2.0 s) and runs 21.4× faster than one-cell (target ≥ 15×), with
      3.6 s total wall (target about 3–8 s).
    - The feedback board takes 117 grants (target ≤ 200 per 500 ms) and
      17.5× less simulation than `--lookahead off` (target ≥ 10×). The
      step-8 gate against step 4's exact configuration is in Amendment 9.
    - The ADC board gains 2.1×, as D6 predicts: grants stay short while
      ADC_IN moves.
    - The polling-firmware row is not repeated; Amendment 9 has it.
    - The one-cell runs are about twice as fast as the Amendment 3 baseline
      (45.9 s) because the host was far less loaded (1.8–2.8 against
      3–12). That is why the protocol compares ratios and grant counts.
  - **`make golden-update` and the `events.jsonl` hash.** Before this step
    no golden file held the spike's `events.jsonl`. The partition hashes
    leave out grant records by design, and the step-1 gate hash 83bd875e…
    lived only in this ADR. A new `tests/golden/spike/outputs.sha256` holds
    the default run's `nets.csv` 09fed4ac…, `events.jsonl` 95775a08… and
    `nets.vcd` da42656b…. `make golden-update` writes it and `make golden`
    (in `make test`) checks it. The `events.jsonl` hash is the one
    Amendment 3 reported for the 10 ms default, and `nets.csv` and
    `nets.vcd` are the step-1 baseline, so against step 1 the outputs
    change only in `grant` records (approver decision 5). `make
    golden-update` was run in this step and reproduced every other
    committed golden file byte for byte.
  - **AGENTS.md.**
    - The intro names the ADR-003 speed-ups and the STM32F072 ADC board.
    - Invariant 3 describes the lattice, the loop cap, quiet grants, the
      early stop and the wake audit. A new paragraph says the partition is
      never part of the result and how equivalence is gated.
    - New rules: Renode stays pinned to 1.17.0, and an upgrade needs an ADR
      plus the lookahead and ADC gates (approver decision 3). A new
      speed-up needs an equivalence gate and a cost row measured with the
      protocol.
    - New bad ideas: an ADC push applied before its lattice point; a
      `quiet_until` promise that cannot be guaranteed or has side effects,
      or a weakened wake audit; judging equivalence from `events.jsonl` or
      `nets.csv` alone.
    - Already done in earlier steps: the "register producers first" bad
      idea was removed (step 3), "a `RUN_FOR` that ends off the lattice"
      was added (step 2), and the README's "cheap config" caveat was
      removed (step 3).
- **Deviations.**
  - The plan does not list a `make cost-table` target. It was added so the
    table can be measured again with the protocol.
  - `make golden` gains the spike output-hash check. The plan says only
    "`make golden-update` for the new `events.jsonl` hash", but no
    committed file held that hash for `golden-update` to write.

### Amendment 12: verification findings after step 10 (2026-11-08)

**Status:** Accepted. A verification pass after step 10 raised two
findings. Both were re-checked against the code and real runs.

- **Finding 1 (major, fixed): a `digital_in` crossing on a lattice point
  depended on the grant partition after ~2.3 s.**
  - *What was wrong.* The ngspice engine stored a solver point's fs time in
    two ways. A point that ended a grant was stored as exactly the grant
    end `kL`. A point inside a longer grant was stored as its raw `f64`
    time rounded to fs. Past ~2.3 s one ulp exceeds 0.5 fs, so a point the
    lattice clamp put on `kL` can sit one or more ulps away from `f64(kL)`.
    It is still on `kL` for the clamp and the park test (within
    `grant_tolerance_s`, 4 ulps), but it rounds to `kL + 1 fs`. The crossing
    is clamped to "not after the later point". A threshold reached exactly
    at `kL` was therefore reported at `kL` in one-cell grants and at
    `kL + 1 fs` in long grants, and `ceil_L` then delivered it to the MCU
    one cell later. The early-stop watch (`Until::step`) had the same
    split, so `advance_until` stopped one cell later too. Sampled analog
    values at `kL` changed as well: inside a long grant, `kL` fell between
    two stored points and was interpolated rather than read from the point.
    This broke D2's "partition independent by construction" for long runs.
    The solver points themselves were identical; only their fs labels
    differed.
  - *Reproduced* before the fix, with an ngspice-only board: a PULSE whose
    fall ends exactly on `vil` at 4.153 s. In one-cell grants PB0 fell at
    4153000000000000 fs; in 10 ms grants it fell at 4153000000000001 fs. The
    original report saw the same on the full board at 4.137 s and 4.153 s:
    PA6 one lattice cell later in 10 ms and 1 s grants, 8 differing
    non-grant record lines and 4 differing `nets.csv` rows. All boards
    whose golden files are committed end before 2.3 s, where 4 ulps is
    still below 0.5 fs. That is why no earlier gate caught it.
  - *Fix.* A new `point_fs(time, L)` gives a solver point's fs time as a
    pure function of its raw time. If `lattice_point_of` recognises the
    point as on `kL` (the same predicate as the clamp and the ADC window),
    its time is exactly `kL`. Otherwise it is the raw time rounded to fs.
    The window history (`take_boundary`) and the early-stop watch
    (`Until::step`) both use it. The grant end is still stored as exactly
    `t`, which `point_fs` also gives, since `t` is a lattice point. Without
    a lattice nothing changes.
  - *Spec.* `spec/pin-model.md` ("Analog to digital: thresholding") now
    says a solver point on a lattice point has the fs time `kL`.
  - *Regression tests.*
    - `engines/analog-ngspice/tests/threshold.rs`,
      `lattice_point_crossings_after_2s_are_partition_independent`. It
      runs the PULSE board to 4.17 s in four partitions: one-cell grants
      over [4.12 s, 4.16 s], 10 ms grants, 1 s grants, and 1 s grants with
      `advance_until` watching PB0. The trace, the samples at all 4001
      lattice points of [4.12 s, 4.16 s], and the early stops must be
      identical, and the fall must be exactly at 4.153 s. Before the fix
      the 10 ms partition failed. With only the window history fixed, the
      `advance_until` partition failed at the engine's early-stop check
      ("early stop at 4153010us, but the trace's first watched transition
      gives 4153ms").
    - The unit test `solver_point_on_a_lattice_point_is_exactly_that_point`
      in `engines/analog-ngspice/src/lib.rs` takes raw times -3 to +3
      ulps from `f64(4.153 s)`.
  - *Deviation.* The suggested full-stack gate (the board under `bb run`
    to 4.2 s, one-cell against 10 ms against 1 s) was not added. Its
    one-cell run is 420 000 Renode grants, several minutes. The
    engine-level test covers the code path that was wrong in every
    partition shape, including the early stop, and runs in `make test`.
    The committed goldens and `make partition` hashes are unchanged, as
    expected for runs shorter than 2.3 s.
- **Finding 2 (minor, fixed: a test gap, not a code bug): approver
  decision 2 was not tested against real Renode.**
  - *What was missing.* Approver decision 2 says every transition of a
    pulse shorter than one cell is delivered, in order, at `ceil_L(t)`, so
    that an edge-triggered EXTI latches it. This was tested only with mock
    engines.
  - *New test.* `engines/cpu-renode/tests/blinky.rs`,
    `sub_cell_pulse_is_latched_by_edge_triggered_exti`, with new gate
    firmware `engines/cpu-renode/tests/firmware/exti_pulse.c`. The
    firmware's EXTI0 takes PB0 rising edges, and its ISR toggles PA6 and
    counts itself.
    - A driver sends two pulses, each inside one 10 us cell: High at
      1.002 ms and Low at 1.005 ms, then High at 2 ms + 3 ns and Low at
      2 ms + 7 ns.
    - Renode gets each pair as two SET_STATEs while paused on the same
      lattice point, in order. `scheduled` de-duplication keeps both,
      because the levels differ.
    - Renode 1.17.0's STM32 EXTI latches the rising edge, and PA6 toggles
      once per pulse, at exactly 1.01 ms + 1 fs and 2.01 ms + 1 fs. The
      result is identical in 10 us, 1 ms and 3 ms grants, with the driver
      registered before or after Renode.
    - The polling `copy` firmware never sees PB0 high and never moves PA6.

    The engine did not need to change. The test's five Renode runs go one
    at a time. The first `make check` with them in parallel hit the known
    Renode startup flake ("Connection reset by peer" during setup) in
    another test of the same binary, which already starts several Renodes
    at once.

### Amendment 13: the held Renode drive for one-cell runs (research option O0b), design before implementation (2026-12-18)

**Status:** Accepted (2026-12-18) before implementation, behind the gates
below and HG8 (decision 13 of the follow-up approval in the header
section). Proposed 2026-12-18. It revisits the rejected alternative
"Held-sync Renode drive" for runs in which every grant is one lattice cell,
and for those runs only. This amendment changes no code, no file in `spec/`
and no line of AGENTS.md. The implementing commits change, each in its own
step (see "Implementation plan"): with step 1, `spec/time-grant.md` (the
header; the Done state and the resume; invariant 1; the partition note; the
Renode and `end_of_run` bullets of "What engines MUST NOT do"; the
sampled-probe note; one new paragraph on the order of Renode's own actions
at a boundary; examples 1 and 3), `spec/project.md` section 6
(`options.renode_drive`), and `spec/test.md` section 1 with
`spec/schema/test.schema.json` (the run option `renode_drive`); AGENTS.md's
Phase 2 status bullet, invariant 3, Rules, "Known bad ideas", command
table, repo map and gate budgets, over steps 1 and 3; and ADR-004's lease
rules 3 and 5 and its gates G4 and G5 only if held leases are taken (open
point 2). Later amendments record each step as implemented, each under the
next free number.

Renode facts below cite the Renode 1.17.0 sources (renode `v1.17.0`,
renode-infrastructure at `066a7f13`, as in Amendment 5): `ec:` is
`src/Renode/Network/ExternalControl/` of renode, `infra:` is
`src/Emulator/` of renode-infrastructure. "The prototype" is the local
branch `p2/o0b` at `cd1fe29` (worktree `~/src/bb-o0b`, not pushed). "The
spike" is `docs/research/o0b-results.md`. "The adoption run" is the run of
2026-12-18 described under "Why it is the same run"; its logs (cited as
`gates/<file>` or by their file name) and outputs (under
`~/src/bb-o0b/out/`) are kept outside the repository, as this ADR's own
evidence was (header, "Evidence"). "The spike's design" is the spike's
design note with its review log, also kept outside the repository.

#### What the spike measured

- **The drive** (the spike, section 2): one `RUN_FOR` per chunk of K
  lattice cells, Renode held at every lattice point inside it by External
  Control's time-elapsed callback (command 7), and each cell's exchange
  done as nested requests while Renode is held.
- **Speed** (the spike, sections 1 and 4): the one-cell reference's
  simulation time, medians, ADR-003's measurement protocol under the host
  lock, fresh Renode on both sides, two sessions on one 4-CPU VM:

  | Board | Cells | Gain, session 1 | Gain, session 2 |
  | --- | --- | --- | --- |
  | spike | 50 000 | 4.17x | 3.55x |
  | `examples/feedback` | 50 000 | 3.90x | 3.15x |
  | `examples/nrf-feedback` | 50 000 | 3.48x | 3.55x |
  | `feedback_poll.elf` | 50 000 | | 1.63x |
  | `examples/adc` | 30 000 | 1.86x | 1.86x |
  | E1 ok-cold | 12 000 | 1.55x | 1.87x (1.66x at N = 9) |
  | E3 step | 4 500 | 1.13x | 1.14x |

  The held drive saves 0.33-0.67 ms of wall time per cell on that VM; a
  held cell of a sleeping CPU costs 150-205 µs, everything included (the
  spike, section 4, table and "The saving is per cell"). Single runs
  outside the protocol: E3 typ's reference 243 s against 103 s held,
  `make ec-long`'s 149 s against 88 s (section 1). K = 1 is slower than
  `RUN_FOR` (0.82x), because it adds a hold to every `RUN_FOR` and removes
  none (section 4, "K"). Absolute times moved by up to 37 % between the
  two sessions (section 4, first bullet; section 8, "One host").
- **Spare cores.** The held drive's CPU gain (user and system time of the
  whole run, startup included) was 1.1-2.1x, below its wall gain on every
  board but E3 step, and a held run used 1.3-1.5 cores on the light boards
  (the spike, section 4, "The held drive uses spare cores"). On a loaded
  host, as in `make test` on its pool or a gate's parallel jobs, the wall
  gain may fall toward the CPU gain. That was not measured; HG8 measures
  the effect on the tiers.
- **Bytes** (the spike, section 3): `nets.csv`, `nets.vcd` and the whole
  `events.jsonl` identical to the `RUN_FOR` run, and to every line of the
  committed golden, on the spike, feedback, adc, nrf-feedback, E1 ok-cold
  and E3 step at K = 1000, 1 and 0 and in the "noop" rung; also
  `ec-reconnect` at 2 000 messages with K = 1000 and 100, `--verify every`,
  `--engine-order analog-first`, the polling firmware, the nRF supply
  current references, E3 typ (270 000 cells), `ec-long` (150 000 cells),
  the device board and 10-run determinism.
- **Logs** (the spike, section 5): no External Control error in any
  `renode.log`. The only new warning, Renode's `Thread has been woken up 2
  times, verify your condition`, is a log-only diagnostic
  (`infra:Main/Utilities/MonitorCondition.cs:70-73`) that the `RUN_FOR`
  drive also produces. A single hold answer with the wrong type or id
  changes no output and shows only in `renode.log` (an id with bit 15
  clear; one with bit 15 set hangs Renode until bb's I/O timeout, the
  spike, section 5); the negative control (an InvalidCommand answer) was
  caught on all six boards, the error and wrong-id answers on the spike
  (section 5, "Negative control"). A second answer to one hold was not run
  (see "Fences and rules").
- **Refusals and errors** (the spike, section 5): a run that is not
  one-cell, `--gdb` and an unknown drive were refused before any output.
  The W2 brown-out was refused only mid-run, after the outputs had started.
  An ngspice error with a chunk in flight ended in 3.2 s with Renode
  killed, no orphan and the work directory kept.

#### The drive

The drive is engine-internal (`engines/cpu-renode/src/protocol.rs`,
`engines/cpu-renode/src/lib.rs`). The time-grant protocol's calls and every
output format are unchanged. bbcore gains one read-only `Scheduler` method,
the plan from the registered bindings before the first `run` (see
"Selection"). No platform `.repl` and no declared plugin source changes
(the prototype touches no file under `engines/cpu-renode/platforms/`:
`git diff --stat cde1bb7..cd1fe29`), so no platform hash and no `bb.lock`
changes and `make locks` is not run; for that reason
`engines/cpu-renode/platforms/bb_nrf52_state.cs` is not edited either. A
later held fix that needs a plugin change relocks under AGENTS.md's rule
("Packages and platforms are pinned").

- **Registration, once per connection.** While Renode is paused, bb sends
  a `TIME_ELAPSED_CALLBACK` request with a 4-byte callback id (the
  prototype: `protocol.rs:436-439`). Renode accepts every 4-byte request
  and appends its id to a list, arming one synced-state action if none is
  armed (`ec:TimeElapsedCallbackCommand.cs:61-81`). A second registration
  on the same connection is accepted too and gives two holds per sync point
  (`:119-125`), so bb keeps a `registered` flag per connection and clears
  it only on a reconnect, which builds a new command object with an empty
  list (`ec:ExternalControlSocket.cs:111-119`). There is no unregister; the
  command's `Dispose` cancels the armed action (`:25-34`).
- **Chunks of K cells.** bb sends one `RUN_FOR` of K cells without waiting
  for its answer, capped at the cells left before the run's end (the
  prototype: `lib.rs:4097-4128`). K is 1000 by default (see "The chunk size
  K").
- **Holds.** At every master sync phase, Renode takes every due
  synced-state action out of its queue and then runs them in `(When, Id)`
  order (`infra:Main/Time/TimeSourceBase.cs:763-795`, `:784-792`,
  `:1031-1035`). The hold is one of them: it sends an event of command 7
  carrying the callback id and the time in ns, blocks in `SendRequest`
  until bb answers, and then queues its successor for the next sync phase
  (`ec:TimeElapsedCallbackCommand.cs:114-128`). At a hold Renode's virtual
  time is exactly the lattice point (`TimeSourceBase.cs:767`), and with
  serial execution (`engines/cpu-renode/src/lib.rs:2247`) the CPU thread is
  parked in `RequestTimeInterval`
  (`infra:Peripherals/Peripherals/CPU/BaseCPU.cs:735`). bb's machine has
  no time source of its own: its `LocalTimeSource` is the master
  (`infra:Main/Core/Emulation.cs:179-186`), so the peripherals' synced-state
  actions and the hold share one queue.
- **Advance.** `advance_to(g)` answers the open hold at `now`, if any; at
  a chunk's end it then waits for that `RUN_FOR`'s answer and starts the
  next chunk. It waits for the hold at `g`, receiving the cell's GPIO
  events on the way, and returns with Renode held at `g` (the prototype:
  `lib.rs:4012-4092`). A hold at any other time, other than the single
  t = 0 hold of a time source's first `RUN_FOR` (below), or the chunk's
  answer before `g`, is a protocol error, never a fallback
  (`lib.rs:4071-4089`).
- **Nested requests.** While Renode is held, every request bb sends at the
  boundary (the polls, `Verify`, input `SET_STATE`s, host-port reads and
  writes) runs as a nested request on Renode's default thread:
  `SendRequest` waits in `HandleRequestsUntilResponse`, which executes each
  request that arrives and returns on the first response
  (`ec:CommunicationHandler.cs:39-104`). In client mode (ADR-015 D5) the
  sync phase runs on that same default thread and uses the internal
  handler (`ec:ExternalControlSocket.cs:345-353`), so the hold, bb's
  nested requests and bb's answer all go through it. No call site in the
  engine changes.
- **The t = 0 hold.** The first `RUN_FOR` of a time source runs a
  zero-length sync phase at t = 0, because `updateNearestSyncPoint` starts
  false and only a completed sync phase sets it
  (`TimeSourceBase.cs:374-379`, `:443-447`, `:799`). That phase fires one
  hold with ns = 0, which bb answers at once (the prototype:
  `lib.rs:4071-4076`). Every held run had exactly one (the spike, section
  7, item 9.6). A leased Renode would have one too (see "Corrections to
  earlier text"), which matters only if held leases are taken (open point
  2).
- **The end.** `end_of_run` checks first that the kernel's last grant is
  the end the engine was started with and fails otherwise, before it
  answers the last hold, so Renode never runs past the last grant, also on
  that error path. (The prototype answers the hold first and checks after,
  `lib.rs:4160-4171`; step 1 reverses the order.) It then answers the last
  hold and waits for the last chunk's answer, so Renode is paused at
  `t_end` exactly as after the `RUN_FOR` drive's last `RUN_FOR` (the
  prototype: `lib.rs:3797`, `:4150-4202`). GPIO events of synced-state
  actions due at `t_end` that ran after the last hold are stamped `t_end`
  and carried by lattice rule 3 (D2), as in the `RUN_FOR` drive.
- **No resume.** The run's end is fixed when the engine starts (the last
  chunk must end there), so an engine in the held drive fails the first
  advance of a resumed run, after the kernel has written that grant's
  `grant` record (`spec/time-grant.md:150`, `:177`; the prototype's
  `start_chunk`, `lib.rs:4117-4121`). `bbcore::Scheduler::run` may be
  called again with a larger `t_end` (`bbcore/src/scheduler.rs:474`); bb
  calls it once (`cli/src/main.rs:1898`), and an embedding that resumes
  must use the `run-for` drive.
- **Errors and `Drop`.** By Renode's source, closing the connection while a
  chunk is in flight first lets Renode run past the latest grant and then
  deadlocks it. `DisposeHandlers` takes the socket's lock, cancels the
  disposal token and joins the default thread
  (`ec:ExternalControlSocket.cs:146-151`). The open hold's `SendRequest`
  then throws `ServerDisposedException` (`:67-91`), which `OnSyncedState`
  catches without queuing the next hold
  (`ec:TimeElapsedCallbackCommand.cs:114-133`). The `RUN_FOR`'s loop keeps
  granting cells while time is left (`infra:Main/Time/MasterTimeSource.cs:60-75`),
  with no hold, until a GPIO event or the `RUN_FOR`'s answer blocks on the
  lock in `SendMessage` (`ec:ExternalControlSocket.cs:94-105`). With a
  sleeping CPU that can be the rest of the chunk. The spike did not
  reproduce it. The engine therefore never closes or replaces its
  connection while a chunk is in flight. Whenever a chunk is in flight,
  whatever failed (on an error in another engine the kernel returns before
  its Done loop, `bbcore/src/scheduler.rs:650-708`, and so never calls
  `end_of_run`, `:710-717`), `Drop` kills Renode, keeps its work directory
  and never takes the JIT-gather path (the prototype: `lib.rs:4888-4896`,
  `:4922`, `:4956`).
- **Reconnects only at chunk starts.** The reconnect check runs in the
  chunk start, while Renode is paused, then the callback is registered
  again on the new connection (the prototype: `lib.rs:4097-4107`). The
  `RUN_FOR` drive checks before every `RUN_FOR`
  (`engines/cpu-renode/src/lib.rs:3862`, `:3900-3906`). From step 1,
  `reconnect()` refuses a call with a chunk in flight. The GPIO hooks are
  not registered again, as today (ADR-004 Amendment 8).
- **Message count.** bb sends one hold answer per cell where the `RUN_FOR`
  drive sends one `RUN_FOR`, plus one `RUN_FOR` per chunk and one
  registration per connection, so at K = 1000 the External Control
  messages per cell, and Renode's receive-thread leak that counts them,
  are unchanged within 0.1 % (the spike, section 2). The hold answer is
  counted against `protocol::EC_MESSAGE_LIMIT` like any request (the
  prototype: `protocol.rs:504-506`, `:556-567`).
- **No promise.** In the held drive `quiet_until` returns `now` (the
  prototype: `lib.rs:3740-3745`), and in a one-cell run the kernel never
  asks (`bbcore/src/scheduler.rs:597-605`: it asks only when `floor_L(g)`
  exceeds `now + loop_quantum`). The lookahead block cannot back this up.
  During a hold the sync phase has already taken every due action out of
  the queue (`TimeSourceBase.cs:784-786`), and the hold queues its
  successor only after bb's answer
  (`ec:TimeElapsedCallbackCommand.cs:119-127`). A block read inside a hold
  therefore reports no queued action
  (`engines/cpu-renode/platforms/bb_lookahead.cs:253-256`, through
  `NonEmpty`, `:218-231`) even when stock actions due at `now` are still to
  run. A promise read inside a hold could miss them, so the held drive
  gives none, and a change that wants one needs its own amendment.

#### Why it is the same run

**From the source.** A one-cell run in the two drives differs only in how
Renode is stopped at each lattice point. Each fact below holds in both
drives:

1. **The same sync points.** The master advances its nearest sync point
   by `min(limit, Quantum)` per iteration
   (`infra:Main/Time/TimeSourceBase.cs:374-379`), the quantum is `L`
   (`engines/cpu-renode/src/lib.rs:2246`), and every `RUN_FOR` in both
   drives is a multiple of `L`. The hold is a synced-state action with
   `When` = 0 (`TimeSourceBase.cs:95-108`); it runs inside the sync phase
   the master runs at that lattice point anyway and adds or moves no sync
   point.
2. **The same instruction budget.** A slice's budget comes from the
   granted interval (`BaseCPU.cs:749`), and the residuum is a field of the
   CPU object, which outlives its thread (`:745-755`). The `RUN_FOR`
   drive's per-cell `PauseAll` and `InnerStartAll`
   (`infra:Main/Core/Emulation.cs:89-98`, `:143-152`, `:726-737`) stop and
   restart the machine: they stop the master time source, replace the CPU
   thread, pause and restart every own-life element and external, and leave
   the machine paused between cells (`infra:Main/Core/Machine.cs:1078-1097`).
   None of this changes the instruction budget. Whether the machine is
   paused at a boundary matters only to code that a nested request reaches
   (rule 1 below). This was the part the source could argue least; the
   busy-CPU boards (E3 step, the polling firmware) settle it by bytes at
   K = 1, 1000 and 0 (the spike, section 7, item 9.3).
3. **The same input instants.** Both drives send `SET_STATE` at `g` while
   the CPU executes nothing, and External Control's GPIO command calls the
   receiver's `OnGPIO` directly (`ec:GPIOPort.cs:58`). The CPU acts on it
   at its next slice in both. The ADC batch is written at the start of the
   next advance (`engines/cpu-renode/src/lib.rs:4111`), at `g`, before any
   instruction past `g`.
4. **The same stamps and reads.** GPIO events are stamped with the
   master's elapsed virtual time (`ec:GPIOPort.cs:97`), which changes only
   in `SynchronizeVirtualTime`, the same code in both drives
   (`TimeSourceBase.cs:655-677`, called at `:172`, `:191`, `:386` and
   `:425`). `GET_TIME` and every model's clock read give `g` during the
   hold.
5. **The same grant records.** The kernel alone writes them, Renode's
   `t_safe` is `Time::MAX` in both drives, and every grant is one cell. So
   the whole `events.jsonl` must be identical, grant records included, and
   the gate compares the whole file.

Three differences remain. Each is fenced or argued below, and each is in
the gate:

- **The order at a boundary.** In the held drive, bb's boundary work at
  `g` runs before some of the synced-state actions due at `g` that the
  `RUN_FOR` drive runs before it. See "The order at a boundary".
- **The context of a nested request.** During a hold `IsOnSyncPhaseThread`
  is true (`TimeSourceBase.cs:776`) and the machine is started
  (`Emulation.RunFor` starts it through `InnerStartAll`,
  `Emulation.cs:143-152`, `:726-737`). bb's request paths use nothing that
  depends on either: the `SYSTEM_BUS` command reads and writes the bus, the
  GPIO command calls `OnGPIO` (`ec:GPIOPort.cs:58`), and `GET_TIME` reads
  the elapsed time. The one exception is the brown-out (see "Fences").
- **The reconnect cadence.** Reconnects come at chunk starts. A reconnect
  registers the hold again behind the actions that a stock action queued
  in the chunk-end sync phase, so at the next lattice point those run
  before bb's boundary work, as in the `RUN_FOR` drive and unlike the held
  drive between reconnects ("The order at a boundary"). On a board that
  meets rule 2 below this changes no output.

`Verify::Edges` may check one cell later in the held drive when an edge
comes from a stock action due at `g`, which has not run when the hold's
`Verify` runs; this changes only the verification count on stderr, never
an output (`engines/cpu-renode/src/lib.rs:4152-4155`, `:3822-3830`).

**By the bytes.** The spike's rows are listed under "What the spike
measured". The adoption run of 2026-12-18 ran the repository's own gates
on the prototype with its test knob `BB_O0B_AUTO_HELD=1`, which drives
every one-cell run without `--gdb` held at K = 1000 and every other run as
before (the prototype: `cli/src/main.rs:1493-1533`; `bb` sha256
`867c93f6...`). 75 runs ran held and 682 on `RUN_FOR` (not one-cell, or
`--gdb`), counted from the drive log `gates/drives.log` alone, whose
parallel writes put two runs on each of four of its lines (`:292`, `:437`,
`:664`, `:710`). `gates/EVIDENCE.md` and `gates/summary.tsv` count only
the drive at the start of each line, so they miss the second run of each
of these lines and give 74 held runs and 679 on `RUN_FOR`; the held run
they miss is on line 437, one of `make bb-test-gate`'s. Every held run
except W2's two old-rule references (refused mid-run, by design) met its
gate's comparison with the `RUN_FOR`-made golden or reference:

| Gate | Held runs | Result |
| --- | --- | --- |
| `make test` | 9 (nrf-feedback, nrf-saadc ref and a, nrf-pwm, device-smoke, multi-producer, adc-kicad, ec-reconnect adc and feedback) | the steps with held runs pass (the invocation stopped at dms-system for lack of rsync, see below); adc-kicad with 1 reconnect and 2 registrations |
| `make dms-rail` | 4 (every reference) | pass, every golden line |
| `make dms-vsense` | 8 | pass, every golden line |
| `make dms-home` | 4 (step, typ, worst, park) | pass, every golden line |
| `make dms-home-project` | 2 | pass, every golden line |
| `make dms-w1` | 8 | pass, every golden line |
| `make dms-e1-system` | 2 | the references pass every golden line |
| `make pi-glue`, `make pi-idd` | 3, 3 | pass, every golden line |
| `make bench-gate` | 7 (the 10 µs legs) | pass against the default runs |
| `make assert-gate` | 6 | pass |
| `make bb-test-gate` | 4 (`gates/drives.log:437`, `:440`, `:442`, `:443`; `gates/EVIDENCE.md` and `gates/summary.tsv` give 3, missing line 437), all in `tests/bb-test`'s semantics file (the dms test files have no one-cell case) | the file passes |
| `make lookahead-equiv`, `lookahead-inert`, `adc-equiv`, `partition`, `feedback-open`, `nrf-gates`, `ec-long` | 2, 2, 3, 1, 1, 1, 1 | pass |
| `make dms-w2` | 4 | rule and rule-200 pass every golden line; old and old-200 are refused mid-run, the designed refusal that the static rule below replaces |

The held E3 step reference (`homing_step.elf`) and E2 s50 reference
(`vsense_50ms.elf`) hold 7 and 13 `uart0` log records, so the UART
console's transmissions, and with them the UARTE's PPI deferral ("The
order at a boundary"), ran held
(`~/src/bb-o0b/out/dms-home/step-ref/events.jsonl`,
`~/src/bb-o0b/out/dms-vsense/s50-ref/events.jsonl`; their drive in
`gates/drives.log:174`, `:156`).

Every `make test` step passed. The invocation stopped at `dms-system`
for lack of `rsync`; `dms-system` (after `rsync` was installed) and the
six steps after it (`dms-e1-system-test`, `dms-w1-test`, `dms-w2-test`,
`registry-test`, `limits-test`, `docs-sync`) then passed one at a time,
`registry-test` once `iproute2` was installed for its network-namespace
leg. None of these seven steps ran a held run (`gates/EVIDENCE.md`,
`gates/summary.tsv`). Two checks need what that environment lacks and were
not run again: `dms-e1-system`'s G2 cross-check (it needs `DMS_REPO` and
the suite venv) and `bb-test-gate`'s JUnit reporter check (it runs
dorny/test-reporter in a container and needs a container daemon). Their
results are added here if they run before approval, or recorded by the
step-1 amendment. The adoption run compared outputs only and did not check
`renode.log`; HG4 does.

#### The rejected alternative "Held-sync Renode drive", revisited

The row (Rejected alternatives, "Held-sync Renode drive") stands for long
grants. For one-cell runs each of its reasons is answered here:

- **"2.3–3.4× faster in one-cell lockstep".** Measured again against the
  committed goldens: 1.13-4.17x by board (above). ADR-003 compared held
  runs only with each other ("Determinism argument", the 12 held-mode
  runs); the spike compared them with the `RUN_FOR` runs and the goldens.
- **"the callback can never be unregistered (`Dispose` only), so every
  later sync point costs 150–200 µs".** In a one-cell run every sync point
  is a grant boundary, so the hold replaces a `RUN_FOR` and adds nothing.
  The registration lives on one connection: a reconnect disposes the
  command, which cancels its armed action
  (`ec:ExternalControlSocket.cs:146-160`, `:375-382`;
  `ec:TimeElapsedCallbackCommand.cs:25-34`). A held run never takes a long
  grant (the predicate below) and, as recommended, never leases (open
  point 2).
- **"Long grants in held mode took 7.5–10 s."** Not applicable: the drive
  serves only runs whose every grant is one cell, and the engine refuses a
  longer advance.
- **"It is incompatible with D4/D5".** D4's loop cap and `max_quantum` are
  what make those runs one-cell; nothing in D4 changes. D5: the held
  engine gives no promise, and the kernel asks for none in a one-cell run
  (see "No promise").
- **"rests on undocumented nested-request behaviour".** Still true.
  `HandleRequestsUntilResponse` says "Handles nested requests" in a code
  comment (`ec:CommunicationHandler.cs:50`) and nowhere in Renode's
  documentation. The answer is evidence and containment: byte identity on
  every board above, the wire-format unit tests, a `renode.log` check with
  a working negative control, Renode pinned at 1.17.0, the held gates
  added to the gates a Renode upgrade must pass, and the approver's
  explicit leave to rely on it (decision 13, as decision 3 gave it for
  Part B).
- **"Kept on file as the only route to a Renode `advance_until` (MCU→MCU
  feedback)."** Unchanged. The held drive gives Renode no early stop:
  `can_stop_early` stays `false` and MCU to MCU feedback stays one-cell
  ("How each review concern is resolved", "No Renode `advance_until`").

The row "TIME_ELAPSED_CALLBACK to deliver inputs each sync point" (170-190
µs per callback, "slower than one-cell `RUN_FOR`") also stands for long
grants. In a one-cell run the callback replaces the cell's `RUN_FOR`, and
a held cell of a sleeping CPU costs 150-205 µs against 490-775 µs per
`RUN_FOR` cell on the spike's host (the spike, section 4: held cost plus
saving per cell).

**Corrections to earlier text.**

- Context fact 7 says Renode's callback events "carry 0x8001, so they
  would be misrouted". Since D1.3 the engine classifies messages by
  command type, and since ADR-015 D5 Renode is the client: the hold is
  sent through the internal handler, whose ids have bit 15 clear
  (`ec:Message.cs:37-40`, `ec:CommunicationHandler.cs:41-42`), and bb
  answers under the event's id.
- The spike's design expected that a leased Renode might not produce the
  t = 0 hold. It would: `Clear` gives every lease a new master time source
  (`infra:Main/Core/EmulationManager.cs:99-102`, `:297-300`), whose
  `updateNearestSyncPoint` starts false (`TimeSourceBase.cs:799`).
- The spike names "UART RX" among the stock deferrals that need their own
  comparison (the spike, section 7, item 9.8). On the committed platforms
  the UART's own synced-state deferral is the nRF52840 UART's interrupt
  enable (`infra:Peripherals/Peripherals/UART/NRF52840_UART.cs:167`). The
  STM32 UARTs' receive timers are clock entries (`STM32_UART.cs:160`,
  `STM32F7_USART.cs:130`, through `Machine.ScheduleAction`,
  `infra:Main/Core/Machine.cs:591-613`), which fire as time advances,
  before the sync phase, in both drives. The spike missed one deferral its
  boards exercise: a UARTE transmission raises ENDTX, which Zephyr's
  console connects to STOPTX through a PPI channel, and PPI defers the task
  to the next synced state. The full list is under "The order at a
  boundary".

#### Selection: `--renode-drive auto|held|run-for` and one eligibility predicate

- **The option.** `bb run --renode-drive auto|held|run-for`. `run-for` is
  today's drive. `held` asks for the held drive. `auto` picks `held` when
  the run is eligible and `run-for` otherwise. The default is staged (see
  "The default").
- **One predicate.** `bb_cpu_renode` gains one pure function, used by the
  CLI to choose and by the engine to refuse. It takes the run's facts and
  returns the first reason the run may not run held, or none:
  1. **one cell:** every grant is capped at `L` by the kernel's own
     configuration: `max_quantum == L`, or the plan is cyclic, the
     kernel's `lookahead` flag is false and its `loop_quantum` is `L` (bb
     passes `None`, which is `L`: `cli/src/main.rs:1788-1794`; the flag is
     off with `--lookahead off`, with `--gdb`, or with no plugin and no
     explicit `--lookahead`, `:1465`);
  2. **no `--gdb`** (ADR-008 D10, below);
  3. **no brown-out input:** no `#bor` pin among the Renode pins
     (`cli/src/main.rs:1345-1353`, below);
  4. **no fault:** no injected `Fault` other than the held drive's own
     negative control (engine tests only, below).

  The CLI knows every fact before any engine starts. The engine knows all
  but the first at its start and checks the first at every advance
  (`to == now + L`, else a protocol error, the prototype:
  `lib.rs:4017-4025`), so a wrong prediction fails the run at its first
  longer grant, before Renode runs past a lattice point. The CLI's cyclic
  prediction (`devices::cycles`, `cli/src/main.rs:1454`) is checked
  against the kernel's plan only after the run today (`:1926-1933`),
  because the kernel builds the plan at its Init, inside the first `run`
  (`bbcore/src/scheduler.rs:508-514`). Step 1 adds a pure `Scheduler`
  method that builds the plan from the registered bindings before the
  first `run`, and the CLI checks its prediction with it before the first
  grant; Init's checks and the time-grant protocol do not change.
- **A held run never leases** (as recommended, open point 2). It starts
  Renode fresh whatever `--renode-pool` says, as the prototype does
  (`cli/src/main.rs:1204-1212` in the prototype). The drive then depends
  only on the run's arguments, never on whether a lease was free, so
  `test.json` never depends on leasing (`spec/test.md:98-99`).
- **Refusal and fallback.** An explicit `--renode-drive held` that fails
  the predicate is refused before any engine starts and before any output
  is written, with the reason and its remedy. `auto` never refuses: a run
  that is not one-cell is simply `run-for`, and a one-cell run that fails
  another clause runs `run-for` and says so in one line on stderr ("Renode
  drive run-for (auto: <reason>)"). *(Amendment 14: `auto` refuses a run
  it would drive held when the test knob `BB_RENODE_HELD_CHUNK` is out of
  range, and a held run, `auto`'s included, fails on a machine reset that
  bb did not make, rule 3's fence.)* The held engine's summary line
  (holds, chunks, registrations, the t = 0 hold, reconnects) goes to
  stderr, as in the prototype (`lib.rs:4188-4199`), and the gates read it.
- **`bb test`.** A `bb-test/0` case takes the run option `renode_drive`
  (`auto`, `held` or `run-for`), passed to every run of the case, its
  reference included. Today a case cannot name the drive: unknown keys are
  errors (`spec/test.md:45`), the run options are listed
  (`spec/test.md:50-59`) and the schema has `additionalProperties: false`
  (`spec/schema/test.schema.json:7`). Without it a test file could not
  apply rule 4's remedy where references live. The key is optional and a
  file without it means what it means today; an older `bb` refuses a file
  that uses it, as it refuses any unknown key. ADR-010 Amendment 5 added
  run options to `bb-test/0` in the same way (A5.1,
  `docs/adr/010-bench-assertions-bb-test.md:857-866`).
- **Runs that are one-cell only in practice stay `run-for`.** The
  predicate decides from the run's options before the run, so a run whose
  grants happen to be one cell is not eligible: the bench's trigger case
  at bb's defaults (7 000 one-cell grants in 70 ms, the bench engine
  between the CPU and ngspice), E3 step at bb's defaults (3 694 grants for
  4 500 cells) and the nRF PWM board at bb's defaults (9 596 for 12 000)
  (the adoption run: `bench-gate.log:30`, `dms-home.log:30`,
  `test.log:1228`). None of them is a reference.

#### The default (open point 1)

- **Recommended: staged, with the switch behind a measurement.** `run-for`
  stays the default in step 1, which lands the drive as an option, its
  engine tests (HG1), `make held-equiv` in the nightly tier (HG4) and the
  held cost-table rows (HG7). Step 3 first lands the standing gate (HG2 in
  `make test`, HG3 in `make ec-reconnect`) with the default still
  `run-for`, and then, in its own commit, switches the default to `auto`
  and pins the measurement gates and the golden regeneration to `run-for`.
  HG8 measures that switch alone, on one host under the lock: `make
  baseline` and `make nightly` on the standing-gate commit and on the
  switch commit. The switch is kept only if at least one of the two is
  shorter with `auto`. Otherwise the default stays `run-for`, the held
  drive stays opt-in (named by `make held-equiv` and the gates that pass
  `--renode-drive held`), and HG2 and HG3 run in the nightly tier with
  HG4. ADR-014 is the precedent for an acceptance behind a measurement
  (`docs/adr/014-multi-producer-quiet-grants.md:3-5`, gate G0).
- **Alternative: opt-in forever.** `run-for` stays the default; the gates
  that run one-cell references pass `--renode-drive held`. Every target
  and script names the drive, the measurement gates need no pin, and the
  references that users run with `bb test` (`reference = true`,
  `spec/test.md:77-83`) gain nothing unless their files set
  `renode_drive`.
- **Alternative: `auto` at once**, in step 1. It gives the saving soonest,
  but before the standing gate a one-cell run would change drive with no
  gate behind it, against AGENTS.md's rule that a speed-up needs its
  equivalence gate before it is on by default ("Rules", "A new speed-up or
  a new board"), and with no measurement of the switch.

#### Held leases (open point 2)

- **Recommended: none.** A held run starts Renode fresh ("Selection").
  The cost is a fresh start for each held reference that leases today. In
  `make test` that is four runs once the default is `auto` (the
  nrf-feedback, nrf-saadc and adc-kicad references; `ec-reconnect`'s legs
  name their drive, HG3): 1.41-1.68 s each fresh (`README.md:704`,
  `:706`, `:710`) against 0.05-0.07 s leased (`:704`, `:710`), and
  1.55-1.75 s for a fresh held start in the adoption run
  (`gates/test.log:889`, `:1177`, `:1248`), so about 6 s per `make test`.
  Against a pooled `RUN_FOR` reference the held drive still gains its
  saving less the start: about 0.5-1 s on E3 step and 4.5-6 s on E1 (the
  spike, section 8, "Fresh Renode only"). In exchange there is no
  held-lease code, no held pool gate, no ADR-004 note, and no leased path
  to the close hazard of "Errors and `Drop`". The pool gate
  `make pool-equiv` requires every pooled run to be leased (AGENTS.md,
  its row), so from the switch on its one-cell configurations pass
  `--renode-drive run-for`.
- **Alternative: held leases (step 2).** Taken if the approver chooses
  them now, or later if HG8 shows the fresh starts of held references cost
  more than step 2's gates. Its rules, all in the engine and the CLI, with
  no change to `manager.rs`, `pool.rs` or the pool protocol:
  - **R1.** Remove the pool fence (the prototype: `cli/src/main.rs:1209`,
    `lib.rs:2048-2051`). `--gdb` still never leases. Until R1 lands, a run
    that may lease is not eligible: with `--renode-pool env` and
    `$BB_RENODE_POOL` set, `auto` picks `run-for`, so that the drive never
    depends on whether a lease was free.
  - **R2.** A lease whose engine is dropped with a chunk in flight ends
    `END failed`, whatever failed, before External Control is closed. The
    manager then kills at once and never reuses the process
    (`engines/cpu-renode/src/manager.rs:876-885`, `:962`; ADR-004 Lease
    rule 5). Today the lease arm decides only on the engine's own failure
    (`engines/cpu-renode/src/lib.rs:4625`), which is harmless for
    `RUN_FOR` (paused between calls) and wrong for a chunk in flight.
  - **R3.** (In step 1 already: `reconnect()` refuses a call with a chunk
    in flight.)
  - **R4.** The held counters (holds, chunks, registrations, the t = 0
    hold, reconnects) are readable by engine tests; `stray == 1` holds on
    fresh and leased runs.
  - **R5.** Brown-out boards are refused before leasing (the static rule).
  - **R6.** No change to the manager, the pool protocol or the pool key.
    Between leases the connection's disposal cancels the armed hold
    (`ec:TimeElapsedCallbackCommand.cs:25-34`), the manager waits for the
    External Control threads before `Clear`
    (`engines/cpu-renode/src/manager.rs:712-714`), and `Clear` disposes the
    old emulation and its master time source, whose `Dispose` clears every
    queued action (`infra:Main/Core/EmulationManager.cs:297-300`;
    `infra:Main/Core/Emulation.cs:465-478`; `TimeSourceBase.cs:66-68`).
  - Its gates are HG5 and HG6 below; ADR-004's lease rules 3 and 5 and its
    G4 and G5 gain notes; and the Renode-upgrade rule gains the held pool
    tests in the same commit.

#### The chunk size K

- K is 1000 cells by default (`RenodeConfig::held_chunk_cells`). It is not
  a `bb run` option. A test-only environment variable,
  `BB_RENODE_HELD_CHUNK`, overrides it in the pattern of
  `BB_RENODE_EC_MESSAGES` (`engines/cpu-renode/src/lib.rs:1119-1130`). It
  changed no output on the committed boards: K = 1, 1000 and 0 on the six
  boards, and K = 100 in ec-reconnect on feedback and adc, were
  byte-identical (the spike, section 3). Because reconnects fall at chunk
  starts, K and the reconnect interval could move a chained synced-state
  action on a board where the order at a boundary is visible; such a
  board runs `run-for` (rule 2). On the boards that meet rule 2 neither K
  nor `BB_RENODE_EC_MESSAGES` changes an output, so `run.json` does not
  record K.
- K is bounded to 1-10 000. K = 0 (the whole run in one chunk) is not
  offered: reconnects happen only at chunk starts, so a whole-run chunk
  can never reconnect, and `ec-long` at K = 0 stopped at bb's 400 000
  message limit (the spike, section 8). A connection overshoots its
  reconnect threshold (100 000 messages,
  `engines/cpu-renode/src/lib.rs:1115-1117`) by at most K x m messages, m
  being bb's messages per cell: by the spike's design count about 10 on
  E1 and more on E3 step, whose verified cell adds five `GET_STATE`s, four
  host-port reads, the batch write and the PWM ring polls with their
  acknowledgements (the spike's design, section 4, "At the default of
  100 000"). With m below 30, K = 10 000 keeps a connection below
  `EC_MESSAGE_LIMIT` (400 000, `engines/cpu-renode/src/protocol.rs:141`),
  and bb's limit check fails anything past it cleanly.
- The prototype's "noop" mode (every hold answered at once, one cell per
  `RUN_FOR`, the bisect ladder's rung b) stays as an engine-test
  configuration for diagnosis; `bb run` cannot reach it.

#### Fences and rules

- **`--gdb` keeps the `run-for` drive** (ADR-008 D10, Amendments 7 and 8,
  unchanged). The GDB proxy forwards a resume only while the CPU is parked
  inside a running `RUN_FOR` before its end, and switches the step mode
  between two `RUN_FOR`s (`engines/cpu-renode/src/gdb.rs:50-72`), and the
  engine brackets every `RUN_FOR` for the debug mark
  (`engines/cpu-renode/src/lib.rs:3863-3890`). A held chunk has no pause
  between cells. A GDB run is never a reference, so nothing is lost.
  Because `--gdb` forces lookahead off (`cli/src/main.rs:1465`), a `--gdb`
  run on a cyclic board counts as one-cell; the predicate's clause 2 keeps
  it on `run-for`.
- **Brown-out boards keep the `run-for` drive (a static rule).** A run
  whose Renode pins include `#bor` is not eligible. The brown-out is
  applied at `ceil_L` of `#bor`'s crossing by a host write that makes
  `BbNrf52Power` call `Machine.Reset`
  (`engines/cpu-renode/src/lib.rs:4020-4084`,
  `engines/cpu-renode/platforms/bb_nrf52_power.cs:403`), and
  `Machine.Reset` takes the machine's paused state
  (`infra:Main/Core/Machine.cs:804-810`, `:989-999`). Byte identity needs
  the reset at `g`, after every stock action due at `g`, with the machine
  paused, and before any instruction past `g`. Inside a hold the second
  and third fail: the hold runs before the actions queued during the cell,
  and the machine is started, so the paused state really pauses and
  restarts it inside the sync phase (`Machine.cs:2001-2039`,
  `:1078-1097`), a sequence the source does not show to be identical and
  that was never run. **A nested reset was therefore rejected.** Ending
  the chunk early is impossible: a `RUN_FOR` cannot be cancelled
  (`ec:RunFor.cs:22-36`, `infra:Main/Time/MasterTimeSource.cs:60-75`), and
  Renode 1.17.0's External Control has no pause command (its command set,
  Context fact 7; the command handlers,
  `ec:ExternalControlSocket.cs:118-132`). Answering holds without the
  exchange until the chunk ends would run cells the kernel never granted
  and apply the reset late. The rule is decided from the board before any
  engine starts (`cli/src/main.rs:1345-1353`). It covers every project
  that binds `nordic/nrf52840-qiaa:pof`, whose ports include the `bor`
  observe port (`packages/nordic/nrf52840-qiaa/part.toml:174`;
  `cli/src/elab.rs:1779-1781`): W2 and also W1 (the adoption run's W1
  references bound `U10.#bor`). Its cost is W1's eight and W2's four
  references: 16 000 and 44 000 cells, 60 000 in all. *(Amendment 14:
  every nRF52840 at `pi` binds the view, so the clause also keeps E1 on
  the system, `pi-glue` and `pi-idd` on `run-for`: 20 references and
  171 200 cells in all.)*
- **Faults are refused.** The `Fault`s are test devices of the `RUN_FOR`
  drive (`engines/cpu-renode/src/lib.rs:975-990`, `:3443-3445`). The
  prototype's environment knob `BB_O0B_BAD_ACK` (kinds invalid, error, id
  and twice, the prototype: `protocol.rs:175-183`) is replaced by a
  held-only engine-test variant, `Fault::BadHoldAck { nth, kind }`, so
  that the `renode.log` check has negative controls. A single answer with
  the wrong type or id (an id with bit 15 clear; one with bit 15 set hangs
  Renode until bb's I/O timeout, the spike, section 5) releases the hold
  like a right one (`ec:CommunicationHandler.cs:98-102`), and Renode logs
  it: a wrong id in `PopFromStack` (`:132-171`), a wrong type through
  `LogOnError` (`ec:TimeElapsedCallbackCommand.cs:124`,
  `ec:MessagePayload.cs:98-120`). A second answer to one hold behaves
  differently. It waits in the internal handler's queue
  (`ec:CommunicationHandler.cs:25-37`), and the next hold's
  `HandleRequestsUntilResponse` returns it at once (`:51-103`), so Renode
  runs a cell while bb believes it holds; bb's next nested requests then
  run a lattice point late, or bb meets an unexpected hold. The run fails
  or desynchronises, and Renode logs the mismatched response (`:149-151`,
  `:165-168`). No environment knob changes a `bb run`.
- **No lookahead promise** (see "No promise"). The engine keeps its
  one-cell check as a backstop.

#### The order at a boundary, and the rules for new boards and models

**The change, stated precisely.** In the `RUN_FOR` drive the sync phase at
`g` runs inside the `RUN_FOR` that ends there (`TimeSourceBase.cs:443-447`;
`MasterTimeSource.cs:68-73`), so every synced-state action due at `g` runs
before Renode pauses, and bb's boundary work at `g` (input `SET_STATE`s,
the ADC batch write, host-port reads and writes, `Verify`) comes after all
of them. The actions due at `g` run in `(When, Id)` order
(`TimeSourceBase.cs:1031-1035`), ids growing in queue order (`:102-106`,
`:121-125`). In the held drive the hold queues its successor only after
bb's answer (`ec:TimeElapsedCallbackCommand.cs:119-127`), and an action
queued during a sync phase waits for the next (`TimeSourceBase.cs:784-786`).
At `g` the hold therefore runs after the `When = 0` actions queued before
that answer: those that bb's own requests queued during the previous hold,
which run before bb's boundary work in both drives. It runs before the
`When = 0` actions queued after the answer (by the firmware or a peripheral
during the cell, or by a stock action later in the previous sync phase)
and before every timed action due at `g` (`When > 0`). bb's boundary work
runs inside the hold, so it comes before those actions, where the
`RUN_FOR` drive runs it after them. (The spike's design calls this its
difference D4; it is unrelated to this ADR's D4.) A reconnect at a chunk
start registers the hold behind the actions that a stock action queued in
the chunk-end sync phase, so at the next lattice point those run before
bb's boundary work, as in the `RUN_FOR` drive.

**What can queue such an action on the committed platforms.**

- Breadboard's own models act at clock limits (`LimitTimer`s:
  `engines/cpu-renode/platforms/bb_nrf52_saadc.cs:105`,
  `bb_nrf52_pwm.cs:96`, `:820`, `:998`, `bb_nrf52_power.cs:113`,
  `bb_stm32f0_adc.cs:90`), which fire as time advances, in
  `SynchronizeVirtualTime`, before the sync phase
  (`TimeSourceBase.cs:420-447`; `infra:Main/Core/Machine.cs:673-678`), in
  both drives. They also act at once on bb's host-port writes (timed
  inputs, `#pofwarn`, the PWM ring's acknowledgements; for example
  `bb_nrf52_power.cs:378-418`), which the held drive applies before the
  stock actions due at `g`. None of those stock actions on the committed
  boards (below) reads what these writes change. No Breadboard plugin
  source queues a synced-state action or resets or pauses the machine,
  except the brown-out's `Machine.Reset` (`bb_nrf52_power.cs:403`).
- The stock synced-state actions on the committed platforms are: the
  nRF52840 UART's interrupt enable (`NRF52840_UART.cs:167`); PPI tasks
  (`infra:Peripherals/Peripherals/Miscellaneous/NRF52840_PPI.cs:257`,
  `:266`); the nRF52840 SPI's transaction (`NRF52840_SPI.cs:247`); the
  stock STM32 ADC's conversions (`STM32_ADC_Common.cs:473`, `:519`,
  `:765`); the nRF52840 radio's timed END, DISABLED and bit-counter events
  (`ExecuteInSyncedState` with a time, `When > 0`,
  `infra:Peripherals/Peripherals/Wireless/NRF52840_Radio.cs:492-515`; the
  radio is on the platform, `engines/cpu-renode/platforms/nrf52840-bb.repl:122`),
  which run after the hold; the Cortex-M core's release from a reset line
  (`infra:Cores/Arm-M/CortexM.cs:964`); and a reset that the firmware
  requests through the NVIC's `SYSRESETREQ` or a watchdog
  (`infra:Cores/Arm-M/NVIC.cs:52`, `NRF52840_Watchdog.cs:187`,
  `STM32_IndependentWatchdog.cs:56`, `:140`, all through
  `Machine.RequestReset`, `infra:Main/Core/Machine.cs:681-684`).
- Of these, the committed firmware reaches two. Every committed Zephyr
  image with a UART console (E2's, E3's, W1's and W2's: `vsense.elf`,
  `vsense_50ms.elf`, `homing.elf`, `homing_step.elf`, `homing_fast.elf`,
  the four `w1_*.elf` and the two `w2_*.elf`) is built with
  `CONFIG_UART_0_ENHANCED_POLL_OUT=y` and links `nrfx_gppi_conn_alloc` and
  `nrfx_gppi_conn_enable` (the symbols of
  `examples/dial-me-spinner/firmware/prebuilt/*.elf`), so Zephyr's UARTE
  driver connects ENDTX to STOPTX through a PPI channel. Renode's EasyDMA
  UART (`engines/cpu-renode/platforms/nrf52840-bb.repl:44-46`) raises
  ENDTX at every transmission (`NRF52840_UART.cs:347-357`), and the PPI
  model queues the STOPTX write as a synced-state action due at the next
  lattice point (`NRF52840_PPI.cs:257`). The images may also enable the
  UART's interrupt (`NRF52840_UART.cs:167`). E1's image has no UART
  (`examples/dial-me-spinner/firmware/led_rail/prj.conf:7-9`) and links
  no PPI (`led_rail.elf` has none of those symbols). Both actions change
  only the UART's own state and interrupt line. bb reads neither:
  `BbUartLog` records the characters inside `StartTx`, after ENDTX is
  raised and before the PPI-deferred STOPTX runs
  (`NRF52840_UART.cs:356-370`,
  `infra:Main/Peripherals/UART/UARTBase.cs:126-129`,
  `engines/cpu-renode/platforms/bb_nrf52_saadc.cs:1248`). Both drives
  apply the actions before the CPU's next slice. The board's device tree
  leaves out SPIM and BLE
  (`examples/dial-me-spinner/firmware/boards/dial/dial_me_spinner/dial_me_spinner_nrf52840.dts:9-10`);
  no committed firmware requests a reset or arms a watchdog: under
  `examples/` and `engines/cpu-renode/tests/firmware/` there is no call of
  `sys_reboot` or `NVIC_SystemReset` (the vendored CMSIS header only
  defines the latter) and no `CONFIG_WATCHDOG` or `CONFIG_REBOOT`. *(Amendment
  14: since held step 1 the engine-test image
  `engines/cpu-renode/tests/firmware/nrf52840/nrf_reset.c` calls
  `NVIC_SystemReset`. It is rule 3's negative control and runs only in
  HG1, in both drives. No board's firmware resets.)* The
  engine-test image `engines/cpu-renode/tests/firmware/nrf52840/nrf_ppi.c`
  uses PPI (`:1-8`) and runs only the `RUN_FOR` drive today
  (`engines/cpu-renode/tests/nrf52840.rs:323`). The STM32F072 board runs
  Breadboard's ADC model (ADR-005).
- By the bytes, E3 step and E3 typ (UART console) and E1 were identical
  in both drives at every K tried (the spike, section 3), and the adoption
  run's E2, E3 and W1 references equal their goldens (above). The held E2
  s50 and E3 step references hold UART log records, so the PPI deferral
  ran in them ("By the bytes"). The actions themselves were not counted
  (the spike, section 7, item 9.8).
- These are arguments from the source for the committed firmware, and the
  committed boards exercise only the UART's PPI deferral and possibly its
  interrupt enable. HG1's PPI and reset images measure the other two
  classes that matter most.

**Rules for new models and boards.**

0. **Breadboard's own models defer only through clock limits.** A plugin
   source under `engines/cpu-renode/platforms/` must not call
   `ExecuteInNearestSyncedState`, `ExecuteInSyncedState` or
   `RequestReset`, or the machine's `Pause`, `ObtainPausedState` or
   `Reset`, except `bb_nrf52_power.cs`'s brown-out (`:403`). `make
   plugin-scope` checks this with a source scan and a negative control
   (step 1), so a new model that needs such a call is caught before its
   boards run held, and its boards then go through rule 1 or rule 2.
1. **A model reached by a nested request** (a host port, a peripheral bb
   reads or writes over External Control, a GPIO input's handler) must not
   call `ExecuteInNearestSyncedState(..., executeImmediately: true)`,
   `IMachine.ObtainPausedState`, `Machine.Pause` or `Machine.Reset`.
   During a hold the first runs inline, where paused it is queued
   (`TimeSourceBase.cs:95-101`). The machine is started during a hold
   (`Emulation.RunFor` starts it through `InnerStartAll`,
   `Emulation.cs:143-152`, `:726-737`), so the machine's paused state
   really pauses and restarts it (`Machine.cs:989-999`, `:2001-2039`,
   `:1078-1097`). `Emulation.ObtainPausedState` and `ObtainSafeState`
   change nothing in either drive (`Emulation.cs:73-82`, `:784-795`). Today
   the only such call is the brown-out's `Machine.Reset`, which the static
   rule keeps on `run-for`. A model that needs one makes its boards
   `run-for`-only, through a clause added to the predicate, as the
   brown-out's clause does.
2. **A board whose firmware (its application or its drivers) or platform
   uses one of these actions** (a PPI task, among them Zephyr's UARTE
   ENDTX-to-STOPTX channel; the UART's interrupt enable; an SPI
   transaction; the radio; the stock STM32 ADC; a watchdog or system
   reset) runs its one-cell references held only after a
   held-against-`run-for` byte comparison of a run that exercises that
   action, in `make held-equiv`; until then they pass `--renode-drive
   run-for`. E2 and E3 meet this rule by the byte comparisons of held
   references that exercised the UART's PPI path (above, and HG4 requires
   the UART records). W1 and W2 are `run-for` by the brown-out rule.
3. **The reset-against-input hazard, and its fence.** A firmware reset
   due at `g` (by `SYSRESETREQ` or a watchdog) and an input applied at `g`
   diverge by the source: in the `RUN_FOR` drive the reset runs first and
   the input survives; in the held drive the input is applied first and
   the reset then clears the GPIO port's input levels
   (`engines/cpu-renode/src/lib.rs:4018-4019`), so the input is lost. (A
   firmware reset already loses every earlier input level in both drives:
   only the brown-out drives them again, `:4007-4019`.) No committed
   firmware resets (above; *Amendment 14: no board's firmware, the
   engine-test image `nrf_reset.c` being rule 3's own control*). Step 1
   adds:
   - **The fence.** The held engine fails a run in which something other
     than bb reset the machine, with the remedy `--renode-drive run-for`.
     It sees a reset through Renode's `MachineReset` event, which every
     machine reset raises (`infra:Main/Core/Machine.cs:822-826`, `:1414`),
     through a hook in the engine's own session script (no platform
     `.repl` and no plugin source), read at `end_of_run`. `auto` does not
     become the default before the fence exists.
   - **Rule 2's negative control.** An engine test with a synthetic image
     that requests `SYSRESETREQ` due at a lattice point where a digital
     input rises. With the fence off (an engine-test configuration, like
     "noop"), the test requires the divergence the source predicts: the
     input level survives in the `run-for` drive and is lost in the held
     drive. With the fence on, the held run fails with the fence's
     message. If the drives do not differ, step 1 stops: its amendment
     explains why from the source and supplies another image whose order
     difference is visible (a PPI task due at the same point as an input).
4. **The residual risk** is a board outside the repository with one of
   these actions, whose one-cell run `auto` drives held. A divergence
   shows only where a held run is compared with a `run-for` run, such as a
   `reference = true` case whose own run takes a longer grant. A golden
   recorded from a held one-cell run, and a `"consistency"` comparison of
   two one-cell runs (`spec/test.md:81-83`), carry it without any failure.
   `run.json` names the drive that made each run (open point 5), so such a
   divergence can be traced. The remedy is `--renode-drive run-for`, or
   `renode_drive = "run-for"` in the `bb test` file.

#### Gates that measure a gain against a one-cell reference (open point 3)

`make perf` (at least 15x, `Makefile:204-208`), `make lookahead-perf` (at
least 10x on feedback and B/A at most 1.10 on the polling firmware,
`Makefile:355-361`), `make dms-home`'s typ gain (at least 3x,
`scripts/dms_home.sh:96`, `:225-238`), `make dms-home-g0` (at least 3x,
`scripts/dms_home_g0.sh:27`) and the one-cell side of `make cost-table`
and of every `cost-table-*` target (the A runs of `scripts/perf_ab.sh`;
the targets in `MEASURE_TARGETS`, `Makefile:1692-1695`) were calibrated on
the `RUN_FOR` one-cell run. Under `auto` their one-cell sides would run
held:

- `make perf`'s spike A would fall from 23.52 s (`README.md:695`) by
  3.55-4.17x, to about 7-8x against B, below 15x (an estimate, not run).
- `make lookahead-perf`'s polling-firmware A would run held (1.63x faster)
  while its B, with lookahead on, stays `run-for`, so B/A would be about
  1.6 against the bound 1.10 (an estimate, not run).
- `make dms-home` passed its typ gain at only 3.3x with a held reference,
  15.45 s against 51.20 s (the adoption run, `dms-home.log:104`).

Under `auto`, a board whose firmware never sleeps can thus be faster with
`--lookahead off` (held) than at bb's defaults: by this estimate the
polling firmware by about 1.6x. HG7 reports that inversion.

**Recommended:** pin every such one-cell side to `--renode-drive run-for`,
which keeps their calibration and their meaning (the gain over the
reference as the goldens were made), and add held rows to the cost table
(HG7). For `make dms-home` this pins `typ`'s reference to `run-for` (it is
both the golden check and the gain's denominator); `worst`, `park` and
`step` run held. Its cost: `typ`'s reference, 222.89 s with `run-for`
(`README.md:714`), stays the longest job of `make dms-home`, whose jobs
run five at a time (`scripts/dms_home.sh:88`, `:165`), so `make dms-home`
saves little. **Alternative for `make dms-home`:** its typ gain is a
sanity bound beside the gate's jobs, and the protocol figure is `make
dms-home-g0` (`scripts/dms_home.sh:220-224`). The bound could move to
`make dms-home-g0` alone through an in-place note on ADR-014 G3, so that
all four E3 references run held and `make dms-home-g0` and the cost table
keep `run-for`. **Alternative for all:** rebase the thresholds on a held
A. That changes what each gate measures, needs the gates' own ADRs
(ADR-014 G0 and G3 for `dms-home`) and loses the comparison with every
earlier measurement.

#### Golden regeneration (open point 4)

`make golden-update` and every `*-update` target write the committed
one-cell goldens (`Makefile:229`, and each `*-update` target: `:719`,
`:905`, `:946`, `:1046`, `:1091`, `:1240`, `:1314`, `:1346`, `:1386`,
`:1468`). **Recommended:** they run their references with `--renode-drive
run-for`, so every golden stays made by the drive the goldens were always
made by, and `make held-equiv` remains a cross-check against an
independent drive. **Alternative:** run both drives, require equal bytes,
and write the golden; this doubles every update and catches a divergence
at write time.

#### `run.json` (open point 5)

**Recommended:** `options.renode_drive` is `"held"` for a run in the held
drive and absent otherwise, in the form of `ngspice_lattice_snap` (only a
non-default value is recorded, `cli/src/main.rs:2070-2074`;
`spec/project.md:773-776`), though for another reason: that option changes
results, and the drive changes none on the committed boards. The drive is
recorded so that a divergence on a board outside the repository (rule 4)
can be traced to the drive that made the reference. `spec/project.md`
defines `options` as "every run option that can change results"
(`spec/project.md:767`), so the same step-1 edit widens that definition to
name the drive. Every `run-for` run's `run.json` stays byte for byte as it
is. The consequence: once held runs exist, the `run.json` of every held
run gains one key, so its `sha256` in `test.json` differs from a `run-for`
run's (`spec/test.md:113-125`); no committed file holds such a hash. K is
not recorded (above). **Alternatives:** record nothing (the precedent of
`--renode-pool`, an option that changes no result and that `run.json` does
not name), or record the drive on every run (every `run.json` changes
once).

#### Gates

| Gate | What it requires | Tier | Budget |
| --- | --- | --- | --- |
| **HG1** held engine and protocol tests (`cargo-test`, step 1) | the wire format and foreign-response tests (the prototype: `protocol.rs:851`, `:976`); command 7 still refused outside a chunk (`engines/cpu-renode/src/protocol.rs:484-491`); blinky one-cell in both drives at K = 1, 100 and 1000, every edge and grant identical, one registration, `stray == 1`; a small `ec_messages_per_connection` at K = 100 with `registrations == reconnects + 1`; the `nrf_ppi` image one-cell in both drives, byte for byte (the PPI deferral's positive control), and held again at K = 100 with a small reconnect interval; the reset image and the fence (rule 3); the refusals (a longer grant, a fault, a `#bor` pin, `--gdb`, an advance past the run's end, `reconnect()` with a chunk in flight); an engine error in another (mock) engine with a chunk in flight: `Drop` returns within 2 s, Renode is killed, no orphan, no JIT profile is published, the work directory is kept; `Fault::BadHoldAck` with an InvalidCommand, an Error and a wrong id (outputs identical, the log check flags the run) and with a second answer (the log check flags the run; its outputs are not compared) | PR (`make test`, CI job `cargo-test`) | +30 s |
| **HG2** `make held-equiv-test` (new `make test` step, step 3) | short one-cell runs of the spike, feedback, adc (`--adc-push every`, `--verify every`) and E1 ok-cold in both drives: `nets.csv`, `nets.vcd` and the whole `events.jsonl` identical; each held `renode.log` without an External Control warning or error, and its warning and error lines equal to the `run-for` log's, Renode's `Thread has been woken up` warning allowed; feedback with `--engine-order analog-first`; the spike at `--renode-quantum 20us --max-quantum 20us`; one held run with an empty `BB_CACHE_DIR`, which leaves exactly one JIT profile; the selection: the spike's and feedback's one-cell references with `--renode-drive auto` (and, after the switch, with no `--renode-drive`) have `run.json` `options.renode_drive` `"held"` and a held summary *(Amendment 14: these are board files, which write no `run.json`; the check reads their held summary, and `run.json` on a project's one-cell reference, E1 ok-cold)* with holds = `t_end / L`, `stray == 1` and `registrations == reconnects + 1`, and the spike's default run (10 ms grants) under `auto` has no `renode_drive` key and no held summary; W1 and W2 (both bind `#bor`): `auto` picks `run-for` (no `renode_drive` key, the stderr reason) and explicit `held` is refused before any output | PR; nightly if the switch is not taken | +30 s |
| **HG3** `make ec-reconnect`'s held legs (step 3) | adc and feedback held at K = 1000 and K = 100 with `BB_RENODE_EC_MESSAGES=2000`, against the committed hashes, each with `registrations == reconnects + 1` and `stray == 1`; one `run-for` leg (feedback), so the `RUN_FOR` reconnect path stays in the PR tier *(Amendment 15: and, since the step's review, an ADC `run-for` leg, which keeps the ADC half of ADR-004 Amendment 8's gate on the `RUN_FOR` drive)* | PR; nightly if the switch is not taken | +20 s, net of the legs' own held saving |
| **HG4** `make held-equiv` (step 1, nightly from step 1) | every committed one-cell reference that is eligible, with `--renode-drive held`, against every line of its `RUN_FOR`-made golden (the whole `events.jsonl` where the golden has it); where a golden has no `events.jsonl` line or there is no golden (the spike's and feedback-open's one-cell runs, the bench legs, the nrf-pwm, device-smoke and multi-producer references), a `run-for` run of the same arguments, whole files; the log check on every held run; every run it counts as held prints the held summary with holds = `t_end / L` and has `run.json` `options.renode_drive` `"held"`, and a run without them fails the gate *(Amendment 14: `run.json` on a project run, where it is required; a board file writes none, and its held summary is the record)*; each E2 and E3 case holds at least one UART log record (the UARTE's PPI path ran); `--verify every` on adc; 10-run determinism of feedback, E1 ok-cold and E3 step, five in parallel, one hash per file and equal to the `run-for` run; K = 1 and K = 10 000 on the spike and feedback; E3 step held at K = 100 with `BB_RENODE_EC_MESSAGES=2000`, against its golden; E3 typ held, run by HG4 itself (its reference in `make dms-home` stays `run-for`, open point 3); the W1 and W2 checks of HG2 at full length. After the switch it may take a reference that the same night's gates ran held (their `run.json` names the drive). Green on two `make nightly` runs before step 3 | nightly (`NIGHTLY_STEPS`, `Makefile:1747`; `nightly.yml`) | at most 10 min on the baseline host |
| **HG5** G5-held (`engines/cpu-renode/tests/pool.rs`), only with held leases (open point 2) | on one 1-slot pool: a fresh held run, two held leases, then a `run-for` lease, every edge equal to the fresh `RUN_FOR` reference, leases 3 kept 3 discarded 0, no leaked listener, `stray == 1` on the held leases; a held lease dropped mid-chunk with a hold open and no `end_of_run` (the kernel's early return): the drop returns in under 2 s, the process is discarded and the next lease has a new pid and equals fresh; the same with an engine error mid-chunk; a held lease at K = 100 with a small reconnect interval, `registrations == reconnects + 1` | PR (`cargo-test`) | with HG1, recorded by its step |
| **HG6** G4-held (`make pool-equiv`), only with held leases | a held twin listed right after each one-cell configuration's `run-for` twin (spike 10 µs, feedback off, the polling firmware off, the adc reference, nrf-feedback off, nrf-saadc ref, dms-rail ref, a new E3 step reference), so the alternating rounds give `RUN_FOR` then held and held then `RUN_FOR` on one process; the held `ec-reconnect` runs of feedback and adc at K = 100 side by side; every pooled run leased and byte-identical to its fresh twin and to the committed hashes; `discarded == 0`; `--max-runs 1000`, so the one slot is not recycled after 100 leases. No held twin for W1 and W2 (`#bor`) | full gate (local) | recorded |
| **HG7** `make cost-table-held` (step 1; in `MEASURE_TARGETS`; run by `make cost-table`) and its gate form `make held-perf` | A = `--renode-drive run-for`, B = `--renode-drive held`, one-cell runs of the six spike boards and the polling firmware (the spike's `make o0b-perf`), with ADR-003's protocol (interleaved, N = 5, medians, user+sys CPU and the grant count, startup separate, the load average recorded; `docs/adr/003-cosim-speedup.md:722-729`) and the spike's opt-in uncounted warm-up and alternating order (`PERF_AB_WARMUP=1`, `PERF_AB_ORDER=alternate` in `scripts/perf_ab.sh`, whose defaults stay unchanged), fresh; every B equal to A in all three files; reported: the polling firmware and `examples/feedback` at bb's defaults against their held one-cell runs; gate (`held-perf`): B at least 2.0x faster on the spike and at least 1.5x on E1 ok-cold, medians (measured 3.55-4.17x on the spike, 1.55-1.87x on E1 ok-cold); the rows go into the README cost table | measurement (idle host, lock) | none |
| **HG8** the switch and the savings (step 3) | on the baseline host (AGENTS.md, "Runtime baseline (H0)"), or on another host with every compared figure measured there in one session, all under the lock: `make baseline` (N = 3, idle ext4 worktree) and `make nightly` twice, on the standing-gate commit (default `run-for`) and on the switch commit (default `auto`); the switch is kept only if at least one of the two is shorter with `auto`; the figures, with `make baseline` against the technical exit's 478 s on the baseline host, are recorded | measurement | none |

Under `auto`, every existing gate that runs an eligible one-cell reference
against a committed golden (`make test`'s, the full gates of the adoption
run above) becomes a held-against-`RUN_FOR` comparison with no change of
its own, and every equivalence gate compares a `run-for` default run with a
held reference.

**The Renode-upgrade rule** (AGENTS.md, "Rules"; approver decision 3 for
Part B, decision 13 for this drive) gains HG1, HG2, HG3 and HG4, and HG5
with held leases: the drive relies on `TimeElapsedCallbackCommand`, on
nested requests and on Renode releasing a hold on the first response it
receives (`ec:CommunicationHandler.cs:98-102`).

**The new-board rule** (AGENTS.md, "Rules") gains: a new board's one-cell
reference joins `make held-equiv` in the commit that commits its golden,
and rule 2 of "The order at a boundary" applies.

#### What the second drive costs

The `run-for` drive cannot be removed. It makes the goldens (open point
4), and it is the only drive for `--gdb`, for brown-out boards, for a
resumed run and for the gain gates. Every later change to the Renode
engine's boundary work (a new input kind, host port, poll or platform
model) or to its reconnect must therefore work, and be gated, in both
drives, and every new board's references join `make held-equiv`. The
prototype added 811 lines, 713 of them in the engine and the CLI
(`git diff --numstat cde1bb7..cd1fe29`: `lib.rs` 327, `protocol.rs` 310,
`cli/src/main.rs` 76, the rest the Makefile, scripts and a site row).
This amendment adds six gates (eight with held leases), 84 numbered text
edits (eight of them only with held leases, and one optional), and four
gates (five) to the Renode-upgrade rule. If HG8 shows no saving in either
tier, the held drive stays opt-in (open point 1).

#### Implementation plan

The steps are a track in the sense of Phase 2 plan section 7 rule 1 (the
worktree `~/src/bb-o0b` on `p2/o0b`, `make worktree TRACK=o0b`; `main`
merged before each step; gates and measurements there, under the lock;
AGENTS.md, "WSL notes"). They are outside plan section 10's scope
(decision 12), so their rows in AGENTS.md's milestone table are labelled
"outside the plan (ADR-003 decision 12)", and their `make test` addition
is reported beside plan section 8's 350 s (`AGENTS.md:272`), not inside
it. Each step keeps `make check` green and records its `make test`
addition and its full gate's wall time in that table, measured on the
baseline host or against a base measurement on the same host in the same
session.

0. **This amendment** (one commit, once the approver has decided):
   Amendment 13, the follow-up approval record, the in-place notes on the
   two rejected-alternative rows, the review-concerns row, D2, D4, Context
   fact 7 and the determinism argument, and status lines in
   `docs/research/o0b-results.md` and `docs/research/unified-engine.md`.
   No code and no `spec/` change.
1. **Step 1, the drive.** The prototype's drive, rewritten for merge:
   `--renode-drive auto|held|run-for` with `run-for` the default; the
   predicate; the rule that a held run never leases (open point 2); the
   engine's held state with K bounded; `end_of_run`'s check before the last
   answer; `reconnect()` refused with a chunk in flight; the reset fence
   and its engine-test configuration; `Fault::BadHoldAck` in place of
   `BB_O0B_BAD_ACK`; a `renode.log` copy knob in place of
   `BB_O0B_KEEP_LOG`; `BB_O0B_AUTO_HELD` dropped; the brown-out refusal
   moved to the predicate; the `Scheduler` plan method and the plan check
   before the first grant; `bb test`'s `renode_drive`; rule 0's source
   scan in `make plugin-scope`; the opt-in warm-up and alternating order of
   `scripts/perf_ab.sh`; HG1; `make held-equiv` (HG4) in the nightly tier;
   `make cost-table-held` and `make held-perf` (HG7) measured;
   `spec/time-grant.md`, `spec/project.md`, `spec/test.md` and its schema,
   the AGENTS.md entries the drive's existence contradicts, the `bb run`
   usage and `site/reference/cli.md` (`make docs-sync`). The step-1
   amendment records the two checks that the adoption run could not run
   and the reset image's result.
2. **Step 2, held leases**, only if open point 2 takes them: R1-R6, HG5
   and HG6; ADR-004's lease rules 3 and 5 and its G4 and G5 gain their
   notes; the Renode-upgrade rule gains the held pool tests;
   `make cost-table-held`'s pool leg.
3. **Step 3, the standing gate and the default**, in two commits. First
   HG2 in `make test` and HG3 in `make ec-reconnect`, with the default
   still `run-for`. Then the default becomes `auto`; the measurement gates
   and every golden-regenerating target pass `--renode-drive run-for`;
   `make pool-equiv`'s one-cell configurations pass it too (without held
   leases); the README, the site pages and the rest of AGENTS.md. HG8
   measures the second commit against the first; if neither tier is
   shorter, the second commit is not made, and HG2 and HG3 move to the
   nightly tier (open point 1).

If the approver chooses "auto at once" (open point 1), step 3's two
commits merge into step 1; if "opt-in forever", step 3 adds the standing
gate in the nightly tier and the flags in the gates, without the default
switch.

#### Open points for the approver

Decision 13 (2026-12-18) settled every point below as recommended. The list
is kept as the record of the alternatives.

1. **The default.** Recommended: staged, with the switch to `auto` behind
   HG8 (see "The default"). Alternatives: opt-in forever; `auto` at once.
2. **Held leases.** Recommended: none; a held run starts Renode fresh
   (about 6 s more per `make test` after the switch). Alternative: held
   leases (step 2: R1-R6, HG5, HG6, the ADR-004 notes).
3. **The gain gates.** Recommended: pin their one-cell sides, the
   `cost-table-*` targets included, to `--renode-drive run-for`, add held
   rows to the cost table, and keep `typ`'s reference in `make dms-home`
   on `run-for`. Alternatives: move `make dms-home`'s typ gain to `make
   dms-home-g0` alone (an ADR-014 G3 note) so all four E3 references run
   held; or rebase the thresholds on a held A, each through its own ADR.
4. **Golden regeneration.** Recommended: `--renode-drive run-for`.
   Alternative: both drives, cross-checked.
5. **`run.json`.** Recommended: `renode_drive: "held"` only on held runs,
   with `spec/project.md`'s definition of `options` widened to name it.
   Alternatives: never recorded; always recorded.
6. **The static brown-out rule covers W1 as well as W2.** Recommended:
   accept it (W1's references, 16 000 cells, keep `run-for`).
   Alternative: a rule by firmware or bench; no clean static test exists,
   because whether a brown-out fires depends on the run.
7. **The order paragraph in `spec/time-grant.md`.** Recommended: add it
   (which actions due at a boundary run before and after the exchange in
   each drive, and rule 2). Alternative: keep it in this ADR and AGENTS.md
   only; no spec sentence contradicts the order today.
8. **Tiers and budgets.** Recommended: HG1 in `cargo-test` (+30 s), HG2
   (+30 s) and HG3 (+20 s) in `make test` from step 3, HG4 nightly from
   step 1 (at most 10 min), HG7 a measurement in `make cost-table`, HG8 a
   measurement; HG5 with HG1 and HG6 local if held leases are taken.
   Alternative: everything but HG1 nightly.
9. **Names and dates.** `--renode-drive`, `renode_drive`, `make
   held-equiv`, `make held-equiv-test`, `make cost-table-held`, `make
   held-perf`, `BB_RENODE_HELD_CHUNK`; the date of decisions 11 and 12 and
   the date of decision 13 (the spike ran on 2026-12-17, the adoption run
   and this draft on 2026-12-18).

#### Budget

`make test` gains at most 80 s of new checks: HG1 30 s (step 1), HG2 30 s
and HG3 20 s (step 3). HG3's figure is net of `ec-reconnect`'s own held
saving, because its held legs replace today's two `run-for` references
(`Makefile:668-673`): those took 37.0 s at the baseline (AGENTS.md, the
step table), and by the README's one-cell medians (feedback 24.74 s, adc
11.50 s, `README.md:697`, `:701`) and the spike's gains (3.15-3.90x,
1.86x) the five legs of HG3 take about 52-63 s (an estimate, not run).

The switch to `auto` is expected to save about 20-30 s of `make test` on
the baseline host. The one-cell references that `make test` runs outside
`ec-reconnect` (nrf-feedback, nrf-saadc's two, nrf-pwm, device-smoke,
multi-producer and adc-kicad: 128 000 cells; `Makefile:139-144` and their
scripts) take about 25-35 s less, by the spike's gains per board applied
to the README's one-cell medians where they exist (nrf-feedback 13.93 s,
adc-kicad 12.66 s, nrf-saadc 1.55 s, `README.md:704`, `:706`, `:710`;
nrf-pwm, device-smoke and multi-producer have no row and are estimated),
less about 6 s for the fresh starts of the four that lease today (open
point 2). The spike's saving per cell does not transfer: it is 0.33-0.67
ms on the spike's VM, and on the baseline host a whole one-cell grant
costs 0.28-0.83 ms (`docs/research/phase-a-results.md:55`); nrf-feedback's
reference costs 0.28 ms per cell there (13.93 s / 50 000). So `make check`
is expected to be about 50-60 s slower after step 3 than before step 1,
and the switch alone about 20-30 s faster than the standing-gate commit
without it (estimates, not run; HG8 measures the second). The target is
710 s (`AGENTS.md:209`), and the technical exit measured 478 s
(`AGENTS.md:311`).

The nightly tier gains HG4 from step 1 (at most 10 min). Its largest part
is the E2 and E3 references: held, they took about 1 000 s of run wall
time in the adoption run, five at a time beside other jobs on the 4-CPU
VM (`dms-vsense.log:127-141`, `dms-home.log:33-45`,
`dms-home-project.log:39-45`); the rest is the `run-for` twins of the
boards without an `events.jsonl` golden, the determinism runs and the K
sweep. After the switch the nightly tier saves on `make dms-vsense`'s
references, `make ec-long` and `nightly-fresh`'s one-cell references, and
little on `make dms-home` while `typ`'s reference, its longest job, stays
`run-for` (open point 3). HG8 measures the switch's effect on the tier.

The gain of this amendment is therefore mostly outside the PR tier: in the
full gates run by hand (`make dms-rail`, `dms-vsense`, `dms-home-project`,
`dms-e1-system`, `assert-gate`, `bench-gate`, `pi-glue`, `pi-idd`), in the
nightly tier after the switch, and in the references users run with `bb
test`. A gate over its budget moves to the nightly tier, and an overrun of
more than 25 % is a review finding (`AGENTS.md:182-184`).

### Amendment 14: held step 1 (the drive) as implemented (2026-12-18)

**Status:** Accepted with held step 1 (Amendment 13, "Implementation
plan", step 1), implemented on the branch `p2/held` (worktree
`~/src/bb-held`) against `3be30cf`. It records what the step landed,
where it departs from Amendment 13's text and why, the reset image's
result, the two checks that the adoption run could not run, and where the
step was measured. The default stays `run-for` and no held lease exists
(decision 13).

**What landed.**

- **The drive** (`engines/cpu-renode/src/protocol.rs`,
  `engines/cpu-renode/src/lib.rs`): the hold's registration, wait and
  answer; chunks of K cells (`RenodeConfig::held_chunk_cells`, 1 to
  10 000, default 1000, the test knob `BB_RENODE_HELD_CHUNK`);
  `end_of_run`'s check of the run's end before the last answer;
  `reconnect()` refused with a chunk in flight; `Drop` killing Renode, and
  keeping its work directory, with a chunk in flight; the reset fence of
  rule 3, through a `MachineReset` hook in the engine's own session script
  (`RESET_HOOK_PY`; no platform `.repl` and no plugin source changed, so no
  lock changed); `Fault::BadHoldAck` in place of the spike's
  `BB_O0B_BAD_ACK`; `BB_RENODE_LOG_COPY` in place of `BB_O0B_KEEP_LOG`;
  the engine-test configurations "noop" and the fence off
  (`HeldTest`); the predicate `held_eligible`. No `BB_O0B_*` knob remains.
- **The CLI and the kernel**: `bb run --renode-drive auto|held|run-for`,
  `run-for` the default (`cli/src/main.rs`, `select_drive`);
  `bbcore::Scheduler::plan_from_bindings`, the plan from the registered
  bindings before the first `run`; `options.renode_drive` in a held
  project run's `run.json`; `bb test`'s run option `renode_drive`
  (`cli/src/test_cmd.rs`, `spec/test.md`, `spec/schema/test.schema.json`).
- **Rule 0's source scan** in `make plugin-scope`
  (`engines/cpu-renode/tests/plugin_scope.rs`), with its negative control.
- **`scripts/perf_ab.sh`'s** opt-in uncounted warm-up and alternating
  order (`PERF_AB_WARMUP=1`, `PERF_AB_ORDER=alternate`); its defaults are
  unchanged.
- **The gates.** HG1: `engines/cpu-renode/tests/held.rs`, `held_drop.rs`
  and the wire-format tests in `protocol.rs`, in `cargo-test`, with the
  CLI's refusals (`cli/tests/renode_drive.rs`, which start no Renode)
  beside them. HG4: `make held-equiv` (`scripts/held_equiv.sh`,
  `scripts/check_held_equiv.py`, and first the CLI's end-to-end drive
  tests that start Renode, the ignored tests of
  `cli/tests/renode_drive.rs`), in `NIGHTLY_STEPS` and `nightly.yml`. HG7:
  `make cost-table-held` and `make held-perf` (`scripts/held_perf.sh`), in
  `MEASURE_TARGETS`.
- **The text edits** of Amendment 13 to `spec/time-grant.md`,
  `spec/project.md` section 6, `spec/test.md` and its schema, AGENTS.md,
  the `bb run` usage and the site, with the departures listed below.

**The reset image (rule 3's negative control).**
`engines/cpu-renode/tests/firmware/nrf52840/nrf_reset.c` requests
`SYSRESETREQ` from TIMER1's interrupt at 1.004 ms. Renode queues the reset
to the next synced state, the lattice point 1.01 ms, where the test's rise
of P0.11 at 1.006 ms takes effect too (`ceil_L`). The second boot raises
P0.13 and copies P0.11 to P0.15 (`held.rs`, `held_reset_fence`). The
drives differ as the source predicts, so step 1 did not stop at rule 3's
condition:

| Run | Result |
| --- | --- |
| `run-for` | P0.13 and P0.15 rise at 1.010000000001 ms: the reset ran inside the `RUN_FOR`, before bb's input, and the input survived |
| held, the fence off (an engine-test configuration) | only P0.13 rises at 1.010000000001 ms, `resets=1`: bb's input ran inside the hold, before the reset, which cleared it |
| held, the fence on (bb's configuration) | the run fails: "held drive: Renode's machine was reset at 1010000 ns by something other than bb (a firmware SYSRESETREQ or a watchdog) ... run with --renode-drive run-for (ADR-003 Amendment 13, rule 3)" |

The image calls `NVIC_SystemReset`, so Amendment 13's sentence that no
file under `engines/cpu-renode/tests/firmware/` does is no longer true; an
in-place note there names the image. No board's firmware resets.

**`Drop` with a chunk in flight** (`held_drop.rs`). Another engine fails
at 0.5 ms while Renode is held inside its first chunk. `Drop` returned in
18.7 ms, Renode was gone, the work directory was kept and no JIT profile
was published. With the in-flight guard removed from `Drop` (an
experiment, not committed; the same test), `Drop` took the JIT-gather
path: it closed the connection and waited 10.02 s, the whole
`JIT_GATHER_CLOSE_WAIT`, for an External Control close that never came,
then killed Renode, and the test failed its 2 s bound.

**Departures from Amendment 13's text.**

1. **The pool is not a predicate clause.** `held_eligible` has the four
   clauses of "Selection". The rule that a held run never leases is kept
   in two places instead: the CLI removes the pool from a run it drives
   held, and says so on stderr, and `RenodeEngine::start` refuses a held
   configuration that names a pool (`held_preconditions`). The effect is
   the one decision 13 asks for: the drive depends only on the run's
   arguments.
2. **The reset fence is read at every chunk start as well as at
   `end_of_run`** (`start_chunk`, `held_finish_inner`). Renode is paused
   at a chunk start, so a reset that bb did not make fails the run before
   Renode runs another chunk. The run still fails mid-run, after its
   outputs started, like any engine error (the records of every completed
   grant are written).
3. **The plan check runs before the first grant on every run, and the
   check after the run is gone.** `bb run` compares its cyclic
   classification with `plan_from_bindings` once all bindings are made,
   whatever the drive. The check after the run compared the same
   classification with the plan the first `run` built from the same
   bindings, which `plan_from_bindings` equals (its contract), so it
   could not fail where the new one passes.
4. **Only a run that starts an engine chooses a drive.**
   `--operating-point` and a board file's `--elaborate-only` return
   before the selection, as a project's `--elaborate-only` always did, so
   `--renode-drive` is neither checked nor refused there. (Held step 1 as
   first written selected before both and refused an explicit `held`
   where no Renode runs; the review moved the selection.) The selection
   still comes before any engine starts and before the `--out` directory
   is made.
5. **The held drive's own configuration is checked before any output.**
   For a run it drives held, the CLI checks the run's end and K
   (`RenodeConfig::held_run_check`, which `held_preconditions` also runs)
   before the `--out` directory is made. So `auto` refuses a run that it
   would drive held when the test knob `BB_RENODE_HELD_CHUNK` is out of
   range or not a number, an exception to "`auto` never refuses" that only
   that test knob reaches. Before the review an invalid knob failed the
   run at the engine's start, after the directory and a project's
   `deck.cir` existed.
6. **`auto` can fail a run that `run-for` completes**, in one way: the
   reset fence (rule 3), on a run in which something other than bb resets
   the machine (a firmware reset, a watchdog). It is the fence's purpose,
   and no committed board meets it, but "never changes the outputs" was
   the only description of `auto` in the usage, `site/reference/cli.md`
   and `spec/time-grant.md`. Each now says that a held run, `auto`'s
   included, fails on such a reset and that `--renode-drive run-for` is
   the remedy. Step 3 makes `auto` the default only with this sentence in
   place.
7. **A board file records its drive only on stderr.** A board file writes
   no `run.json` (`cli/src/main.rs`, `run_json` is `None` for a Phase 0
   board file), so a held board-file run is recorded only by the held
   summary on stderr, which `bb test` keeps in each run's `<case>.log`.
   Rule 4's tracing through `run.json` therefore covers projects only. HG4
   requires a `run.json` on every project run, with the key on a held one,
   and the held summary on every held run. HG2's selection check (step 3) names the
   spike's and feedback's references, both board files: it reads their
   held summary instead, and `run.json` on E1 ok-cold; an in-place note on
   HG2 and HG4 says so.
8. **The brown-out clause reaches every nRF52840 at `pi`.** Clause 3 (no
   `#bor` among the Renode pins) is as written, but every nRF52840 target
   at `pi` fidelity binds the `pof_comparator` view of
   `nordic/nrf52840-qiaa`, whose ports include the `bor` observe port
   (`cli/src/elab.rs`, the `pof_view` of an `nrf52840` target; the `#bor`
   pin in `cli/src/main.rs`). Decision 13 point 6 accepted the rule
   "covering W1 and W2", at Amendment 13's cost of 12 references and
   60 000 cells. It covers:

   | Project | References | Cells |
   | --- | --- | --- |
   | W1 (`make dms-w1`) | 8 (20 ms each) | 16 000 |
   | W2 (`make dms-w2`) | 4 (old and rule, 20 and 200 ms) | 44 000 |
   | E1 on the system (`make dms-e1-system`) | 2 (ok-cold, ok-nominal, 120 ms) | 24 000 |
   | `pi-glue` | 3 (ok-cold, wrong-cold 120 ms; ioh-cold 32 ms) | 27 200 |
   | `pi-idd` | 3 (duty, radio 50 ms; feedback 500 ms) | 60 000 |
   | In all | 20 | 171 200 |

   The eight references beyond W1 and W2 (111 200 cells) ran held in the
   adoption run and equalled their goldens (Amendment 13, "By the
   bytes"); `make held-equiv` now runs them under `auto` (`run-for`, with
   the reason) and refuses them held. The clause stays as written: it is
   the safe side, since whether a brown-out fires depends on the run, and
   a narrower rule (by bench, or by whether `#bor` ever rises) needs its
   own amendment. This wider reach is reported to the approver with this
   amendment, before held step 1 merges. *(Accepted by the approver on
   2026-12-18 with its full scope: the 20 references and 171 200 cells of
   the table keep the `run-for` drive; an in-place note on decision 13
   records it.)*

**The text edits, against the adoption's edit list.** Every edit of
Amendment 13's step 1 was applied word for word except these:

- The "Known bad ideas" entry "Answering a hold wrongly" ends "(`make
  held-equiv`; the held engine tests' `Fault::BadHoldAck` runs, and the
  lines they leave, are its negative controls)" in place of "(`make
  held-equiv`, with the `Fault::BadHoldAck` negative controls)": the
  `Fault::BadHoldAck` runs are HG1's, and `held-equiv`'s log check plants
  the lines they leave. HG1 now reads those lines from
  `scripts/check_held_equiv.py` and requires each to start the first
  External Control line of its real run, so the two cannot drift apart.
- The `make held-equiv` row lists every brown-out board (departure 8) in
  place of "W2 and W1", and names `run.json` for project runs only
  (departure 7).
- The repo map's scripts list leaves out `held-equiv-test`, step 3's
  target, and adds `check_held_equiv.py`.
- The gate-budget rows: no "O0b 2" row, since held leases are not taken
  (decision 13).
- `site/reference/outputs.md` (in no edit of the list) names
  `options.renode_drive`, as `spec/project.md` section 6 now does.
- The `bb run` usage, `site/reference/cli.md`'s row and
  `spec/time-grant.md`'s paragraph on the order at a boundary add the
  reset fence's sentence (departure 6).
- The `make nightly` row gives `make held-equiv`'s time (the list's edit
  left "About 27-30 min" unchanged).

**Gates, as reviewed.** Besides the above, the review of 2026-12-18
changed these. `make held-equiv`'s refused cases now fail if the
run's `--out` directory exists at all (bb makes it, and writes a
project's `deck.cir`, before Renode starts, so a refusal that came only
from the engine's start would leave it). Every project run must have a
`run.json`, and a missing one fails the gate. The log knob's control
checks only that a held run without `BB_RENODE_LOG_COPY` leaves no copy;
that the log check fails a missing copy is its self-test's. HG1's input
test (`held_inputs_equal_run_for`) now runs at K = 1000, 50 and 1 and at K
= 50 with a reconnect at every chunk start (five), so an input is applied
in a chunk's last hold (cell 250 at K = 50, every input at K = 1) and on
either side of a reconnect, each byte for byte against the `RUN_FOR`
drive. The CLI's tests (`cli/tests/renode_drive.rs`) gained the
refusals of departures 4 and 5 (an invalid K under `held` and `auto`, and
`--elaborate-only` choosing no drive) and lost the legs that other tests
already cover: `auto` at bb's defaults and on W2 (the unit test
`drive_selection`, and `make held-equiv`'s `spike-default-auto` and
brown-out cases) and a `bb test` case whose `run-for` overrides
`[defaults]` (the unit test `renode_drive_run_option`). Its tests that
start Renode moved to the nightly tier (see "Measured").

**Not run.** The two checks the adoption run could not run were not run
in step 1 either, for the same reasons: `make dms-e1-system`'s G2
cross-check needs `DMS_REPO` and the dial-me-spinner suite's venv, and
`make bb-test-gate`'s JUnit reporter check
(`scripts/junit_reporter_check.sh`) needs a container daemon; the VM had
neither. Both stay open. E1 on the system binds `#bor` (departure 8), so
its references run `run-for` and a held cross-check is moot until a
narrower brown-out rule exists. The reporter check reads `bb test`'s
`junit.xml`, which the drive does not change.

**Measured.** HG1, HG4 and HG7 were timed on a 4-CPU VM, not on the
baseline host (AGENTS.md, "Runtime baseline (H0)"):

- `make held-equiv`: 6 min 7 s at `HELD_EQUIV_JOBS=5` (121 runs, 76 of
  them held) and 6 min 48 s at 4, within HG4's 10 minutes on that VM.
- `make cost-table-held` 27 min 50 s; `make held-perf` 3 min 55 s, the
  spike 2.51x and E1 ok-cold 2.20x (N = 5), above its 2.0x and 1.5x.
- `make held-equiv` again after the review: PASS in 10 min 18 s, beside a
  cargo build and another track's runs (load 6-17).
- `cargo-test`'s addition, against HG1's budget of 30 s: `make
  cargo-test` (warm pool, `BB_REQUIRE_RENODE=1`) on the base commit (a
  `git archive` of `3be30cf`) and on this step, N = 3 interleaved with
  alternating order, medians, under the measurement lock. With the CLI's
  tests that start Renode in `cargo-test`: 143.8 s against 179.1 s, +35.3
  s, over the budget (the new binaries: `held` 23.3 s, `held_drop` 4.4 s,
  `renode_drive` 8.4 s; load 2-14, the tests' own). As AGENTS.md moves a
  gate over its budget out of `make test`, those CLI tests moved to `make
  held-equiv` (nightly) and their refusals stayed: then 137.9 s against
  168.7 s, +30.8 s, with another track's runs beside the measurement
  (load 5-30); the new binaries' own medians, from the quieter round,
  give 27.8 s (`held` 23.3 s, `held_drop` 4.4 s, `renode_drive` 0.1 s).
  `held.rs` starts its Renodes in parallel, so on the 24-CPU baseline
  host the addition is expected to be smaller; that is not measured.

Every figure is to be measured again on the baseline host, under the
lock, before step 3's HG8.

### Amendment 15: held step 3 (the standing gate and the default `auto`) as implemented (2026-12-18; HG8, the decision and the review 2026-12-19)

**Status:** Accepted with held step 3 under decision 13, on the branch
`p2/held` (worktree `~/src/bb-held`). It records both commits of Amendment
13's step 3 (see its "Implementation plan"): step 3a (`b7af5fb`), the
standing gate with the default still `run-for`, and step 3b (`e65a0bb`,
made on the branch `p2/held-auto` in the worktree `~/src/bb-held-auto`),
the switch of `bb run`'s default to `auto`. It also records HG4's
precondition for step 3 and HG8, which decision 13 put between the two
commits: the switch is kept only if `make baseline` or `make nightly` is
shorter with `auto` than on step 3a, on one host under the lock. HG8 ran
on 2026-12-18 and 2026-12-19 and measured both shorter (below, "HG8"), so
the switch is kept: `p2/held` was fast-forwarded from step 3a to step 3b,
and HG2 and HG3 stay in `make test`. HG8 ran on a 4-CPU VM, not on the
baseline host, and a container restart split its session between its two
pairs of nightlies; every figure here is to be measured again on the
baseline host (below, "What remains for the baseline host"). The step's
review then added the ADC board's `run-for` leg to HG3 and ran, on the
same VM, the full gates whose one-cell runs the switch moved to the held
drive (below, "After the review").

**HG4's precondition** (Amendment 13, "Gates": HG4 "green on two `make
nightly` runs before step 3"). `make nightly` passed twice at `aeeaa39`,
the commit step 3a starts from, on the same 4-CPU VM on 2026-12-18, in
42 min 54 s and 43 min 56 s (its step times sum to 2 574.6 s and
2 636.3 s), every step returning 0: `nightly-fresh` 822.7 and 779.6 s,
`ec-long` 133.5 and 139.7 s, `ngspice-stall` 60.0 and 54.2 s, `dms-home`
199.7 and 209.2 s, `dms-vsense` 872.9 and 926.8 s, `held-equiv` 448.1 and
486.1 s (HG4, under its 10 minutes) and `inspect-api` 37.7 and 40.7 s
(load 0.6-14, as recorded with step 3a).

**Step 3a, the standing gate** (`b7af5fb`).

- **HG2, `make held-equiv-test`**, a new `make test` step right after
  `ec-reconnect`: the `test` case set of `scripts/held_equiv.sh` (which now
  takes `full`, `test` or `ec`), checked by `scripts/check_held_equiv.py`,
  every Renode fresh, 4 at a time. The spike (60 ms, and at
  `--renode-quantum 20us --max-quantum 20us`), feedback (110 ms: the PB0
  rise and fall; held also with `--engine-order analog-first`), adc (60 ms,
  `--adc-push every --verify every`) and E1 ok-cold (40 ms) held, each
  against a `run-for` run of the same arguments (its twin): `nets.csv`,
  `nets.vcd` and the whole `events.jsonl` identical, the held summary, each
  held `renode.log` without an External Control line and with its twin's
  warning set. One held run with an empty `BB_CACHE_DIR` leaves exactly one
  JIT startup profile (the flag `jit`). The selection: the spike's,
  feedback's and E1 ok-cold's one-cell runs under `auto` are held (the drive
  kind `auto-held`; E1's `run.json` names the drive, the board files' held
  summary is their record, Amendment 14 departure 7) and equal their twins;
  the spike's default run under `auto` is `run-for` and gives its golden,
  and `held` is refused there; W1 and W2 (`#bor`, 2 ms each) run `run-for`
  under `auto` with its reason and no `run.json` key, and `held` is refused
  before any output.
- **HG3, `make ec-reconnect`**, now the `ec` case set: adc and feedback held
  at K = 1000 and K = 100 with `BB_RENODE_EC_MESSAGES=2000`, and feedback
  `run-for`, each against every line of its committed hashes, the whole
  `events.jsonl` included (the recipe before step 3a left it out; all five
  legs give it), each held leg with registrations = reconnects + 1, one
  t = 0 hold, and the engine's reconnect count equal to the summary's (the
  flag `reconnect` reads the engine's line on every drive). *(After the
  review, the ADC board's `run-for` leg as well: below, "After the
  review".)*
- **Choices** that Amendment 13 left open:
  1. HG2's runs are short, and no golden exists at their lengths, so each
     held run is compared with its `run-for` twin, and the selection uses
     the same short runs, not the full references (`make held-equiv` keeps
     the full references against their goldens, nightly).
  2. E1, W1 and W2 run on the committed projects with `--image`, as `bb
     test` does, so `make test` prepares no project copy for HG2.
  3. `ec-reconnect`'s `run-for` leg (since the review, both of them)
     starts Renode fresh, like its held legs, instead of leasing: the
     reconnect of a leased Renode stays covered by `ec_exposure` in
     `cargo-test` (ADR-015 Amendment 2).
  4. `held_equiv.sh` orders its runs longest first, counting a `run-for`
     run as three times its cells (the full set's order changes, not its
     cases).
- **Measured** on a 4-CPU VM, not the baseline host, at aeeaa39's `bb` (step
  3a changed no code), under the lock, N = 3 interleaved with alternating
  order after an uncounted warm-up round, medians, on a warm 5-slot pool
  as `make test` runs them (load 2.4-5.4 before each run, the previous
  run's own tail): `held-equiv-test` 24.9 s (24.8, 24.9, 25.7 s) against
  its +30 s; `ec-reconnect` 43.4 s against 46.8 s for the two `run-for`
  legs before (42.0, 43.4, 44.3 s against 46.6, 46.8, 47.9 s), -3.4 s net
  against its +20 s; step 3a adds +21.5 s to `make test`. A green pooled
  `make test` of 665 s (load 1.0 at its start); `make held-equiv` PASS in
  7 min 53 s after the shared scripts' change.

**Step 3b, the default `auto`** (`e65a0bb`).

- **The CLI.** `bb run --renode-drive` defaults to `auto`
  (`cli/src/main.rs`: the parser's default, the usage, the module and
  `DriveChoice` comments, and the unit test of the default). `bb test`
  passes `--renode-drive` only for a case that sets `renode_drive`, so a
  case without it takes `bb run`'s default, its reference included
  (`cli/src/test_cmd.rs`, comments only). No engine code changed; the
  engine's refusal remedies already name `auto`.
- **`spec/`.** `spec/test.md` section 1 (the reference without
  `renode_drive` takes `bb run`'s default), `spec/project.md` section 6
  (`options.renode_drive` also on a run that `auto` drives held) and
  `spec/time-grant.md` (the header, the held drive in the free-run rule and
  the reset fence's sentence name the default). Amendment 13 listed these
  files for step 1 only; the default's wording is this step's.
- **The pins** (decision 13, open points 2 to 4). The Makefile's
  `DRIVE_RUN_FOR` (`--renode-drive run-for`), or the same flag in a script,
  on:
  - the gain gates' one-cell sides: `make perf` (both of its sides,
    because `scripts/perf.sh` takes one argument list; its B, 10 ms grants,
    is `run-for` under `auto` too), `make lookahead-perf`'s two A sides,
    `cost-table-runs` and every `cost-table-*` target's A sides, `make
    dms-home`'s `typ` reference (its golden check and the denominator of
    ADR-014 G3's gain; `step`, `worst` and `park` run their references
    under the default, held) and `make dms-home-g0`'s one-cell case `d4`
    (its `base` case runs an older `bb`, which has only the `RUN_FOR`
    drive);
  - the golden regeneration: `golden-update`'s `-ref` targets
    (`feedback-ref`, `feedback-open-ref`, `adc-ref`, `adc-open-ref`,
    `adc-kicad-ref`, `nrf-feedback-ref`), the `ref` modes of
    `scripts/dms_rail.sh`, `dms_e1_system.sh`, `dms_vsense.sh`,
    `dms_home.sh`, `dms_w1.sh` and `dms_w2.sh` (which the `*-update`
    targets run; a `REF_DRIVE` set only in that mode, so each gate's own
    references keep the default) and the `update` modes of
    `scripts/nrf_saadc_board.sh`, `pi_glue.sh`, `pi_idd.sh` and
    `bench_gate.sh`;
  - `make pool-equiv`'s twelve one-cell configurations, since every pooled
    run must be leased and a held run never leases. That includes the
    four whose boards bind `#bor` (`dms-e1-system-ref`, `pi-idd-duty-ref`,
    `dms-w1-ref`, `dms-w2-old-ref`), which `auto` keeps on `run-for`
    anyway, so the list does not depend on the brown-out clause.
- **Not pinned**, because they do not compare a gain with a `run-for`
  calibration, make a golden or require a lease: `make held-perf` and
  `cost-table-held` (both drives named); `startup-perf`, `pool-perf`,
  `jit-profile-stress`, `ngspice-stall`, `bench-perf`, `pi-oe-cost` and
  `pi-idd-cost`, whose runs are not one-cell by their options (so `auto`
  drives them `run-for`); `lookahead-startup` and `nrf-costs`, engine tests
  that start no `bb run`; and `make bb-test-cost`, which compares `bb test`
  with the scripts it replaced, both under the default. The equivalence
  gates that compare against a committed one-cell golden (`make partition`,
  `feedback-open`, `lookahead-inert`, `lookahead-equiv`, `adc-equiv`, and
  every gate's eligible reference) now run their one-cell runs held and so
  compare a held run with a `run-for`-made golden, as Amendment 13,
  "Gates", says.
  `make ec-long`'s 1 500 ms reference runs held under the default too, so
  it now gates the held drive's reconnect at the production threshold (9
  reconnects in HG8's nightlies) and no longer the `RUN_FOR` drive's. The
  `RUN_FOR` reconnect stays gated by `make ec-reconnect`'s `run-for` legs,
  every 2 000 messages, in the PR tier, and at the production threshold
  on the nRF52840 by `make dms-home`'s `typ` reference (8 reconnects,
  nightly). At this commit that `run-for` leg was feedback's alone (GPIO
  `SET_STATE`), so the ADC board's sampled input and its host port's
  timed inputs across a `RUN_FOR` reconnect, the ADC half of ADR-004
  Amendment 8's gate, were no longer gated anywhere; the review restored
  them in `make ec-reconnect` (below, "After the review"). No gate runs
  the ADC board on `RUN_FOR` at the production threshold any more.
- **HG2's selection without `--renode-drive`.** Five runs join the `test`
  set, with two new drive kinds in `scripts/check_held_equiv.py`:
  `default-held` (no `--renode-drive`, checked as `auto-held`) for the
  spike's, feedback's and E1 ok-cold's one-cell runs, each against its
  twin, and `default` (checked as `auto`) for the spike's default run,
  against its golden with no `auto` line, and for W1, with `auto`'s reason.
  Amendment 13 names only the spike's and feedback's references; the
  spike's default run and W1 cover the default's other two outcomes (not
  one-cell, and a brown-out input). The manifest now refuses an unknown
  drive kind. Negative controls, on a copy of a real run's outputs: a
  `run-for` run listed as `default-held` fails (no held summary), a held
  run listed as `default` fails (a held summary on it), and a misspelt kind
  stops the check.
- **The CLI's end-to-end drive tests** (`cli/tests/renode_drive.rs`, the
  ignored tests that `make held-equiv` runs first). Their `run-for` runs
  relied on the default and failed `make held-equiv` on this step's first
  run; they now pass `--renode-drive run-for`, and the spike's one-cell
  test and the project's `run.json` test gain a run with no
  `--renode-drive`, which must be held, equal to the `run-for` run, and,
  on the project, name the drive in `run.json` (ten Renode starts, against
  eight).
- **The documents.** The README (HG2's item, and the held drive's rows,
  HG7, which held step 1 measured and no commit had written: from that
  run's `make cost-table-held`, on the 4-CPU VM, beside the table's rows
  from the development machine and labelled so), the site (the CLI
  reference, the co-simulation, determinism, outputs and performance
  pages, the testing guide) and AGENTS.md (the status bullet, invariant 3,
  the new-board rule, the command table's rows and the O0b 3 budget row).
- **`make measure-lock-test`'s race**, found by this step's first `make
  test` and fixed here: the test polled the lock with an outside `flock -n`
  while its holder started, and a holder whose own `flock -n` fell in that
  instant was refused (exit 75), so the test failed about once in ten runs
  right after a pool's start. It now waits for the holder's owner line and
  only then checks from outside that the lock is held; its negative
  control (a helper that never takes the lock) still fails it.

**Measured** on the same 4-CPU VM, not the baseline host:

- **HG2's addition**: step 3a's `test` set (21 runs, its own scripts on
  `p2/held`) against step 3b's (26 runs), both with step 3b's `bb`, every
  Renode fresh, N = 3 interleaved with alternating order after an
  uncounted warm-up round, medians, under the lock (load 5.8-7.2 before
  each run, the previous run's own tail): 22.9 s (22.9, 24.5, 22.6 s)
  against 25.8 s (25.8, 25.6, 28.7 s), so the five runs without
  `--renode-drive` add +2.9 s. HG2 is 25.8 s against its +30 s, and step
  3's new checks add +24.4 s to `make test` (step 3a's +21.5 s and these)
  against the O0b 3 row's +50 s, before the switch's own saving.
- **`make test`** green, pooled, in 617 s (load 0.9 at its start), against
  step 3a's green 665 s (load 1.0). One run on each side, so not HG8's
  measurement; the steps whose one-cell references now run held were
  shorter (nrf-feedback 9.4 s against 24.9 s, adc-kicad 19.8 s against
  29.1 s, device-smoke 14.8 s against 18.6 s, nrf-saadc-model 15.1 s
  against 17.2 s), and the step times sum to 611.8 s against 659.9 s.
  The two `make test` runs before it failed, neither from the switch:
  `measure-lock-test`'s race (fixed above), and once `cargo-test`'s
  `engines/cpu-renode/tests/console.rs` (`batches_errors_clear_and_log`:
  the output of a `Clear` batch lacked the disposed machine's log line, at
  load 12-15; it passed alone three times and in the green run; not
  investigated further here).
- **`make held-equiv`** (the full set, with the CLI's end-to-end drive
  tests first) PASS in 8 min 0 s (121 runs, 76 held; load 6.1 at its
  start).
- **`make inspect-api`** PASS in 31.0 s: its four `--gdb` runs on E1 (P0,
  P1, B and B0; P1 and B with `--inspect`) take the `run-for` drive under
  the default, each with `auto`'s line ("--gdb keeps the run-for drive");
  its fifth, R (no `--gdb`, at bb's defaults, so lookahead on), is not
  one-cell and takes `run-for` without a line.
- **`make dms-rail`** (E1's full gate, pooled) PASS in 57.6 s: its four
  one-cell references (`--max-quantum 10us`, no `--renode-drive`) ran held
  (each log has the held summary, 12 000 holds in 12 chunks, and the line
  that a held run starts Renode fresh) and equal every line of their
  committed hashes, the whole `events.jsonl` included. `make dms-rail-test`
  runs no reference (its cases compare with the committed hashes), so this
  is the spot check; in `make test` the references of nrf-feedback,
  nrf-saadc-model, adc-kicad, nrf-pwm-model, device-smoke and
  multi-producer run held the same way.
- **The CI jobs' equivalence gates** (`make partition`, `feedback-open`,
  `lookahead-inert`, `lookahead-equiv` and `adc-equiv`, pooled) PASS in
  2 min 0 s, their one-cell runs held (the spike's and feedback-open's
  10 µs runs, feedback's and the polling firmware's `--lookahead off`,
  the no-plugin run, the ADC references) against the committed one-cell
  hashes; `make gdb` PASS in 5 min 10 s, its `--gdb` runs on `run-for`
  under the default.
- **`make golden-update`** (which runs `dms-rail-update` and
  `dms-vsense-update`) in 12 min 44 s: no run in it printed a held summary,
  and every golden it rewrote is byte for byte the committed one (`git
  status` clean under `tests/`), so the pinned regeneration reproduces the
  goldens the `RUN_FOR` drive always made.

**HG8, the switch measured** (2026-12-18 19:50 UTC to 2026-12-19 06:23
UTC; Amendment 13, "Gates").

- **Host and setup.** A 4-CPU VM (4 CPUs, 15.7 GiB, an Intel Xeon
  processor at 2.30 GHz, the worktrees on ext4), not the baseline host
  (AGENTS.md, "Runtime baseline (H0)"). One driver held the host
  measurement lock for the whole session (`scripts/measure_lock.sh`), so
  every run, and the measurement targets inside `make nightly`, ran under
  it. Step 3a ran in `~/src/bb-held` at `b7af5fb` and step 3b in
  `~/src/bb-held-auto` at `e65a0bb`, each with its own target directory,
  both clean before and after. `make baseline` ran pooled, as `make
  check` does by default, and `make nightly` as it always runs (its
  `nightly-fresh` with `POOL=0`). Before every run the driver waited
  until no Renode and no `bb` process was left and the 1-minute load was
  at most 0.5 (99-180 s after a run), and it sampled the load average
  every 30 s for the whole session. Every run passed, and none was
  repeated except the one the restart killed.
- **The restart.** A container restart at about 22:53 UTC killed the
  session during step 3a's second `make nightly`, in `nightly-fresh`'s
  36th of 37 steps (`limits-test`), with no result. The session resumed
  at 05:15 UTC on the same host class with another kernel build
  (6.18.44-fc-v3140, against 6.18.44-fc-v2836 before), checked that
  neither worktree needed a build (`make firmware bb` and `cargo test
  --workspace --no-run` compiled no crate on either side), and ran that
  nightly again, then step 3b's second. So the `make baseline` rounds and
  the first pair of nightlies ran before the restart and the second pair
  about 6.5 hours later, each pair back to back. HG8 asks for every
  compared figure in one session on one host; the restart departs from
  that between the two pairs only, so each pair below is a comparison of
  its own.
- **Other work on the host.** From about 20:39 to 22:45 UTC read-only
  review agents of another track ran short Python checks on the host (no
  builds). The window covers step 3b's second and third `make baseline`
  rounds, step 3a's second and third, both nightlies of the first pair
  and the first minute of the killed nightly. The load log cannot tell
  their load from the runs' own; the 1-minute load during step 3a's
  slowest round (median 5.07, mean 10.08, maximum 41.66) lies within the
  range of the other counted rounds.

**`make baseline` (`make check`, pooled).** Each side's own `make
baseline BASELINE_N=1 BASELINE_WARMUP=0`: one uncounted warm-up on each
side (3a, then 3b), then N = 3 rounds with the order alternating (3a 3b,
3b 3a, 3a 3b). The load average before each run (1, 5 and 15 minutes):

| Run | Step 3a (`run-for`) | Step 3b (`auto`) |
| --- | --- | --- |
| Warm-up (uncounted) | 588.5 s (0.04 1.33 3.73) | 602.1 s (0.50 3.74 5.24) |
| Round 1 | 623.5 s (0.47 3.94 6.04) | 603.5 s (0.49 3.74 5.97) |
| Round 2 | 664.4 s (0.50 4.07 6.51) | 609.9 s (0.47 3.86 6.20) |
| Round 3 | 619.4 s (0.48 4.02 6.70) | 612.0 s (0.48 3.88 6.59) |
| Median | **623.5 s** (10 min 24 s; spread 45.0 s) | **609.9 s** (10 min 10 s; spread 8.5 s) |

Step 3b is 13.6 s (2.2 %) shorter by the medians, and shorter in every
round (by 20.0, 54.5 and 7.4 s). The uncounted warm-ups went the other
way, by 13.6 s; step 3a's was the session's first run, the only `make
baseline` run that did not follow another run (a 1-minute load of 0.04
before it). During the counted rounds the 1-minute load, mostly the
runs' own, had medians of 4.8-5.4, means of 8.5-10.1 and maxima of 29-44.
`fmt-check`, `clippy` and the up-to-date builds take 5.7-7.2 s of each
run; the rest is `make test`. Its steps, medians of the three counted
rounds, step 3a against step 3b:

- the three steps whose one-cell references run held under `auto`:
  `nrf-feedback` 21.6 s against 10.8 s, `device-smoke` 19.0 s against
  12.6 s and `adc-kicad` 26.7 s against 21.1 s, 22.8 s shorter together,
  and shorter in every round;
- `multi-producer` 12.4 s against 10.3 s, `cargo-test` 202.2 s against
  197.0 s;
- HG2, `held-equiv-test`, 22.2 s against 26.9 s (+4.7 s: step 3b's set
  has five more runs, 26 against 21); HG3, `ec-reconnect`, 41.9 s against
  38.9 s;
- `packages` 9.9 s against 11.6 s, `dms-vsense-test` 15.2 s against
  16.6 s, `gdb-test` 49.3 s against 50.5 s;
- every other step within 1 s. The step medians sum to 626.2 s against
  602.0 s (-24.2 s).

**`make nightly`**, twice on each side, as two pairs, each pair step 3a
then step 3b, back to back. Every step of every run returned 0. The load
average before each run (1, 5 and 15 minutes), and the 1-minute load
inside it (median, mean, maximum):

| Run (UTC) | Wall | Load before | Load inside |
| --- | --- | --- | --- |
| 3a, pair 1 (21:27-22:09) | 2 507.7 s | 0.50 4.20 6.81 | 7.37, 8.10, 36.65 |
| 3b, pair 1 (22:12-22:41) | 1 748.8 s | 0.50 5.15 6.89 | 7.79, 9.25, 47.65 |
| 3a, pair 2 (05:15-05:51) | 2 109.0 s | 0.15 2.77 3.32 | 8.02, 8.27, 36.98 |
| 3b, pair 2 (05:53-06:20) | 1 617.4 s | 0.50 5.06 6.60 | 8.10, 8.47, 32.35 |

Step 3b is 758.9 s (30.3 %) shorter in the first pair and 491.6 s
(23.3 %) in the second. The medians of the two runs are 2 308.3 s (38 min
28 s; spread 398.7 s) for step 3a and 1 683.1 s (28 min 3 s; spread
131.4 s) for step 3b, 625.2 s (27.1 %) apart, and every step 3b run is
shorter than every step 3a run, by at least 360.2 s (17.1 %; step 3b's
first against step 3a's second). The steps, step 3a against step 3b:

| Step | Pair 1 | Pair 2 |
| --- | --- | --- |
| `nightly-fresh` | 762.9 s, 710.9 s (-52.0 s) | 688.9 s, 630.5 s (-58.4 s) |
| `ec-long` | 126.3 s, 72.3 s (-54.0 s) | 95.2 s, 70.1 s (-25.1 s) |
| `ngspice-stall` | 55.2 s, 48.3 s (-6.9 s) | 47.5 s, 47.8 s (+0.3 s) |
| `dms-home` | 218.6 s, 114.2 s (-104.4 s) | 159.0 s, 110.5 s (-48.5 s) |
| `dms-vsense` | 825.3 s, 406.6 s (-418.7 s) | 711.2 s, 372.8 s (-338.4 s) |
| `held-equiv` | 481.2 s, 369.8 s (-111.4 s) | 376.9 s, 361.0 s (-15.9 s) |
| `inspect-api` | 38.1 s, 26.6 s (-11.5 s) | 30.3 s, 24.6 s (-5.7 s) |

Inside `nightly-fresh` (`make test POOL=0`), whose step times sum to
762.7 s against 710.8 s and 688.9 s against 630.1 s: `adc-kicad` -11.3 s
and -9.6 s, `nrf-feedback` -9.1 s and -10.9 s, `device-smoke` -7.9 s and
-6.1 s; HG2 22.7 s against 25.3 s and 21.4 s against 23.1 s; HG3 37.1 s
against 34.6 s and 33.9 s against 31.4 s. `make dms-home` saved more than
Amendment 13 expected ("Budget"), although its `typ` reference, its
longest job, stays `run-for`: its `step`, `worst` and `park` references
now run held. `make held-equiv` (HG4) took 361.0-481.2 s, under its 10
minutes. The killed run (step 3a's second nightly, first try, started at
22:43:51 UTC at a load of 0.47 5.13 7.18) took 608.2 s for the 35 steps
of `nightly-fresh` it finished, which took 754.2 s and 681.5 s in step
3a's two complete nightlies and 703.5 s and 623.2 s in step 3b's; it ran
almost entirely after the review agents had stopped. The variance between
runs on this VM is large, so these runs cannot tell whether the review
agents or the restart made the first pair slower than the second. Each
pair shows step 3b shorter either way.

**The decision.** Decision 13 keeps the switch if at least one of the two
tiers is shorter with `auto`. Both are. `make nightly` is clearly
shorter: by 23-30 % in each pair, and every run with `auto` is shorter
than every run without it. `make baseline` is only slightly shorter:
13.6 s by the medians and in every round, but inside step 3a's 45.0 s
spread, with the uncounted warm-ups 13.6 s the other way, and below the
20-30 s that Amendment 13 estimated ("Budget"). The three `make test`
steps whose references switched to held support it (22.8 s together, in
every round and in both pairs' `nightly-fresh`). The decision therefore
rests on the nightly tier, whose saving is mostly `make dms-vsense`'s
references (338-419 s), `make dms-home` (49-104 s), `nightly-fresh`
(52-58 s) and `make ec-long` (25-54 s). Step 3b is kept: `p2/held` was
fast-forwarded from `b7af5fb` to `e65a0bb` (`git merge --ff-only
p2/held-auto`), `bb run`'s default drive is `auto`, and HG2 and HG3 stay
in `make test`, in the PR tier, as decision 13 point 8 has them.

**After the review** (2026-12-19). The review of step 3 found four
things: the `make ec-long` sentence under "Not pinned" overstated what
still gates the `RUN_FOR` reconnect (corrected there, and in AGENTS.md's
`make ec-long` row); the README and the testing guide said that every
run of HG2's selection is repeated without `--renode-drive`, where five
are (both now name the five); decision 13's note and AGENTS.md's status
bullet reported HG8 without its two departures (both now name them); and
"Not run" left out the gates and measurements whose runs step 3b changed
(below). On `p2/held`:

- **HG3 gains the ADC board's `run-for` leg** (`scripts/held_equiv.sh`'s
  `ec` set, `adc-runfor`): the ADC board's one-cell reference
  (`--lookahead off --adc-push every`) on the `RUN_FOR` drive with a
  reconnect every 2 000 messages (86 reconnects), against every line of
  `tests/golden/adc/outputs.sha256`, the whole `events.jsonl` included,
  fresh like the other legs. So ADR-004 Amendment 8's gate runs whole on
  the `RUN_FOR` drive again (the sampled ADC input and the host port's
  timed inputs across a reconnect, beside feedback's GPIO input), next to
  its held legs: six fresh Renodes, 4 at a time. The `RUN_FOR` drive
  stays the drive of every run that is not one cell, of the gain gates'
  one-cell sides, of `--gdb` and of the brown-out boards, so its
  reconnect keeps its PR-tier gate on both boards. Amendment 13's HG3 has
  one `run-for` leg (feedback); this leg is a superset of it. Measured on
  the same 4-CPU VM, not the baseline host, at this commit's `bb` (step
  3b's code), under the lock, every Renode fresh: `make ec-reconnect`
  without the leg (the five legs, selected by `HELD_EQUIV_ONLY`) against
  with it, N = 3 rounds in alternating order after an uncounted warm-up
  round (A, B), medians, each run started once no Renode or `bb` was
  left and the 1-minute load was at most 0.5 (0.47-0.49 before the
  counted runs): 33.3 s (32.5, 33.3, 34.6 s) against 46.7 s (47.5, 44.4,
  46.7 s), so the leg adds +13.4 s; every run with it passed. The two
  `run-for` legs now run side by side as the longest jobs, each about
  45 s. HG3 is therefore +10.0 s net (step 3a's -3.4 s against the two
  `run-for` legs it replaced, plus this leg), under its +20 s, and step
  3's checks add +37.8 s to `make test` (step 3a's +21.5 s, step 3b's
  +2.9 s and this leg's +13.4 s) against the O0b 3 row's +50 s, before
  the switch's own saving. The figures of separate sessions are added
  here, not compared: the five legs took 43.4 s in step 3a's measurement
  (load 2.4-5.4) and 33.3 s in this one.
- **The full gates whose one-cell runs now run held** ran on the same VM
  at `b76f3a3` (step 3b's code; this commit changes only scripts and
  documents), one after another with nothing else on the host (1-minute
  load 0.0-3.2 before each), pooled as each target runs:
  - `make dms-home-project` PASS in 1 min 42 s: `project-step-ref` and
    `project-typ-ref` held (4 500 and 270 000 holds, the latter with 8
    reconnects), each equal to its committed hashes, every line, and
    each default run equal to its reference except grant records;
  - `make bench-gate` PASS in 1 min 2 s: its seven `--max-quantum 10us`
    legs held, each equal to its default run, which equals the committed
    one-cell reference;
  - `make assert-gate` PASS in 3 min 19 s: E1's four one-cell references
    (`--max-quantum 10us`) and E2's `s50` and `sag` every-lattice-point
    references held, each with the same assert records and every
    non-grant record, `nets.csv` and `nets.vcd` as its default run;
  - `make bb-test-gate` in 6 min 57 s, parts 1 to 4 PASS:
    `tests/bb-test/semantics.toml`'s three `reference = true` cases with
    their references held (and the `feedback-one-cell` case itself,
    which runs at `--lookahead off`), equivalence and consistency as
    before, the negative controls, G9, and ten runs of each dms-* test
    file with `test.json` byte-identical. Part 5, the JUnit reporter
    check, failed to start: the VM has the `docker` client but no running
    container engine (Amendment 14 lists the check as not run).

  When their milestones measured them (AGENTS.md's milestone table),
  with every reference on `RUN_FOR` and beside other tracks at loads up
  to 60, these four took 9 min (`dms-home-project`, R1), 6.5 min
  (`bench-gate`, B1), 24 min (`assert-gate`, B2) and 14 min
  (`bb-test-gate`, B3); the times here are not a comparison with those.
- **`make perf` and `make lookahead-perf`**, each under the lock right
  after the other, at a 1-minute load of 0.16 and 0.50 before each, as a
  check of the recipes step 3b pinned (not the baseline host's figures):
  both PASS, with no held summary in any run. `make perf` (N = 5, 1 min
  32 s): the spike at 10 µs against 10 ms grants, both `run-for`, 15.05 s
  against 0.46 s of simulation, medians, 32.7x (gate 15x), exactly 50
  grants. `make lookahead-perf` (N = 5 each, 7 min 6 s): feedback with
  lookahead on against its one-cell `run-for` run without the plugin,
  16.22 s against 0.65 s, 24.95x (gate 10x), 117 grants (gate 200); the
  polling firmware with lookahead on against its one-cell `run-for` run,
  B / A 0.987 (gate 1.10).
- **`make test`** green after the change, pooled, in 545 s (1-minute load
  0.79 at its start; one run, so not a comparison with HG8's rounds):
  `ec-reconnect` 45.9 s with its six legs, `held-equiv-test` 25.3 s,
  `cargo-test` 173.9 s, the step times summing to 540.5 s. `make
  fmt-check`, `make clippy`, `make docs-sync` and `make workflows-check`
  pass (no Rust source changed).

**What remains for the baseline host.** Every figure of this amendment and
of Amendment 14 is a 4-CPU VM figure. On the baseline host (24 CPUs, an
idle ext4 worktree, under the lock), the following are still to be
measured:

- HG8 itself, `make baseline` (N = 3) and `make nightly` twice on each
  side of the switch, with `make baseline` against the technical exit's
  478 s and the PR-tier target of 710 s (AGENTS.md, "Gate budgets"). On
  this VM both sides' medians (623.5 s and 609.9 s) are under 710 s, but
  that target is the baseline host's, and the comparison with 478 s
  cannot be made from these runs.
- The `make test` addition of step 3 (HG2 and HG3: step 3a's +21.5 s and
  step 3b's +2.9 s, against the O0b 3 row's +50 s) and the switch's saving
  on `make test`.
- HG4's 10-minute bound on `make held-equiv`, and Amendment 14's figures
  (HG1's `cargo-test` addition, `make held-perf`, `make
  cost-table-held`).
- The measurement targets whose one-cell sides step 3b pinned to
  `run-for` and that have not run since the pin: `make perf`, `make
  lookahead-perf` (its two A sides), `make cost-table` (`cost-table-runs`
  and its seven pinned rows: `cost-table-nrf-saadc`, `cost-table-dms-rail`,
  `cost-table-adc-kicad`, `cost-table-dms-vsense`, `cost-table-dms-home`,
  `cost-table-dms-home-project` and `cost-table-dms-e1-system`) and `make
  dms-home-g0` (its `d4` case). Each needs the idle host and the lock;
  their figures and gates are the baseline host's. `make perf` and `make
  lookahead-perf` ran once on this VM after the review, as a check of
  their pinned recipes (above, "After the review"); `make cost-table` and
  `make dms-home-g0` have not run at all since the pin.
- The PR tier's CI job times: `make ci-jobs-local` has not run since step
  3 (its last run was H6's and the technical exit's, ADR-015 Amendment
  5), and the jobs' times on GitHub come only with a push.
- The review's HG3 leg (above) as part of the `make test` addition.
- AGENTS.md's O0b 3 row, which records these figures with their host.

**Not run.** `make pool-equiv` (57 min at R2), whose one-cell
configurations gained the pin; the other `*-update` targets than
`golden-update`'s two, whose reference runs gained the same flag; the
measurement targets `make cost-table` and `make dms-home-g0`, and `make
ci-jobs-local` (above); and the two checks that Amendment 14 lists as
not run (the E1-on-the-system cross-check and the JUnit reporter check,
which also failed to start in `make bb-test-gate` above). The full gates
whose one-cell references bind `#bor` (`make dms-e1-system`, `pi-glue`,
`pi-idd`, `dms-w1` and `dms-w2`) keep those references on `run-for`
under `auto` and were not run on step 3b; HG2 checks that choice on W1
and W2. What did run on step 3b's code: `make held-equiv` (HG4), `make
dms-home` and `make dms-vsense` in HG8's nightlies; `make dms-rail`,
`make gdb`, `make inspect-api`, `make golden-update` and the CI jobs'
equivalence gates with step 3b (above); and, after the review, `make
dms-home-project`, `bench-gate`, `assert-gate`, `bb-test-gate` (parts 1
to 4), `perf` and `lookahead-perf`.
