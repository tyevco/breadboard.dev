# ADR-017: The board inspector (`bb run --inspect`)

- **Status:** Accepted (2026-12-18; see "Approver decisions
  (2026-12-18)"). Proposed 2026-12-18, revised the same day after two
  reviews ("Review notes" at the end). Written before implementation: D3
  and D4 add state to the GDB proxy and to the Renode engine, D5 adds
  analog outputs to a debug run, D6 adds a defaulted method to the
  kernel's `NetSampler` trait, and D10 opens a new local listener. Each of
  them must be shown not to change a result before it is built.
  Implemented with the departures of Amendment 1, and merged with held
  step 1 as Amendment 2 records. Seven questions keep
  their defaults. Question 3's default changes: `make inspect-api` (G4)
  runs in the nightly tier, not in `make test`, until it is measured on
  the baseline host (approver decision 3).
- **Part of:** a user request after Phase 2's technical exit (measured
  2026-11-17 at f91d025). It is not a milestone of `docs/phase2-plan.md`.
- **Builds on:**
  - ADR-003: the grant lattice, traces and the plan order (D2, D3); the
    one-cell reference.
  - ADR-007: `board.bbm` (D6) and the importer, which computes no
    connectivity of its own (D1).
  - ADR-008 D10 and Amendments 7-8: `bb run --gdb`, the proxy, its rules
    R1-R5 and the debug mark.
  - ADR-010 D5-D7: the assertion kinds, windows and the kernel's
    evaluator.
  - ADR-014 D4: digital-only nets.
  - ADR-015 D2 (the engine owns `.save`) and D5 (who may connect to a
    listener of `bb`'s).
  - ADR-016: the viewers of a finished run's files. Its D3 (a site viewer)
    and D4 (a VS Code extension) are not built; this ADR does not build
    them either.
- **Normative changes when implemented:** none to `spec/`. No protocol
  message, record type, output file or `run.json` key changes.
  `--inspect` changes no result, so `run.json` does not record it (as it
  does not record `--renode-pool`), and `spec/project.md` section 6 stays
  as it is. `spec/time-grant.md` stays as it is too: its Exchange step 5
  says "Call `Probe::on_window(p, g, nets, sampler)` for each probe", and
  after this ADR the scheduler still calls exactly that and nothing else
  in step 5. The inspector's probe reads the assertion evaluator through
  the sampler it is already given (D6), with immutable borrows, after the
  exchange's records are written, and no engine can see it. Whether a new
  read on the sampler is a change to the spec is the approver's ruling
  (question 7); if it is ruled one, implementation stops and the spec
  change gets its own amendment first. (Approver decision 7, 2026-12-18:
  the read is not a change to `spec/time-grant.md`, so `spec/` does not
  change. The `bbcore` pieces, built before the ruling, stay as they are;
  Amendment 1.)
- **Evidence:** the inspector mapping pass of 2026-12-18, read-only on
  the repository at 3be30cf (the base of this worktree), in four reports
  with their runs:
  - **GDB:** the spike with `bb run --gdb 0`, a GDB batch session
    `break SysTick_Handler; continue; stepi; continue; detach` and
    `BB_GDB_TRACE` (the proxy's packet trace);
  - **values:** E1 cold (120 ms, fresh Renode) as committed, and again with
    all 58 non-ground nets of the bench's `[analog] nets` added as probes;
  - **schematic:** a Python prototype of the renderer and its checks on
    the nine vendored dial-me-spinner sheets, with headless Chromium
    screenshots;
  - **page and test plan:** E1 with a breakpoint at `regulator_disable`
    (`gdb-multiarch`), the wrong-order firmware with `--assert
    asserts/e1.toml`, and a Playwright smoke test of the installed node
    Playwright 1.63.0 with Chromium.

## Summary

- **`bb run --gdb <port> --inspect <port>`** serves, while the run lasts,
  a read-only view of the whole board on `127.0.0.1`, behind a per-run
  token. It is meant to be read while GDB holds the CPU at a breakpoint.
- **`bb` serves data, and a thin page consumes it.** Three resources:
  `board.json` (the static board: nets, pins, parts, expectations),
  one SVG per schematic sheet (static, with a stable id per pin, and no
  values in it), and `snapshot.json` (the board's state now, with a
  long-poll). The page is about 500 lines of plain JavaScript that only
  reads those three. A later viewer panel reads the same API.
- **The snapshot is the last exchange.** Every value in it is the
  kernel's value at the last exchange of all engines, `t_a`. The CPU's
  halt time `t_h` is reported beside it, never mixed with it. The CPU's
  pin changes between `t_a` and `t_h`, which the circuit has not seen
  yet, are listed as *pending*.
- **Values come through the existing routes.** Every in-scope deck node
  becomes an analog output of the existing kind (the route assertions use,
  "in no output file"). The analog engine gets no new API.
- **Colours come from the run's own assertions**, read in place from the
  kernel's evaluator: green inside the expected range, red outside, grey
  where no expectation applies at `t_a`.
- **The schematic is drawn by `bb-kicad`** from the project's own KiCad
  files, in integer KiCad units, with every pin's net taken from
  `board.bbm`. A cross-check against `board.bbm` decides whether a board
  is drawn; otherwise the page shows a table.
- **Passive.** A run with `--inspect` and no debugger stop gives
  `nets.csv`, `nets.vcd`, `events.jsonl` and `run.json` byte-identical to
  the same run without it, and the first three equal to the committed
  goldens. A debug session with breakpoints gives the same files with and
  without `--inspect` (G4's B against B0). Nothing is written to `--out`
  or into the project.

## Context

**The user's goal.** Test a board and its firmware in the emulator, set a
breakpoint, and while the CPU is halted look at the board: the KiCad
schematic sheets, with every part pin labelled by its net's live voltage
(or digital level), coloured against what the run expects there, and the
halt reason, the virtual time and the program counter with its symbol.
The user plans a viewer panel later (for example inside VS Code), so the
data must be available on its own, apart from any one page.

**What exists.**

- `bb run --gdb` (ADR-008 D10, Amendments 7-8) halts the CPU inside a
  grant and holds virtual time while the debugger looks. It tells the
  debugger the registers and memory, but nothing about the circuit.
- ADR-016's viewers read `nets.vcd` and `events.jsonl` after a run. Those
  files hold only the probed nets, and while a run lasts they are not
  current: `bb run` writes them through 1 MiB buffers (AGENTS.md, WSL
  notes).
- During a halt every engine is reachable only from the kernel thread,
  which is blocked inside the CPU engine's `RUN_FOR`
  (`engines/cpu-renode/src/protocol.rs`, `Client::request`). So nothing
  can ask an engine for a value then.

**What the mapping pass found** (the details are in the Decision):

- **The proxy knows the halt.** Its brain thread sees every stop (a `T`
  packet, a step's end, a parked Ctrl-C or attach). Its own state read
  (`STATE_QUERY`, the R1 read, `engines/cpu-renode/src/gdb.rs:280`)
  returns the CPU's exact virtual time. Measured on the spike: 50 000 050
  ns at the first `SysTick_Handler` hit and 100 000 040 ns at the second,
  the stamp moves ADR-008 Amendment 7 measured. No stop reply carries a
  register (Renode sends `T05swbreak:;`), but GDB reads them with `g`
  within about 0.1 ms of every stop, and its reply holds r15 (0x08000094
  at the spike's breakpoint). A CPU that a step leaves asleep in WFI is
  the exception: GDB shows it stopped, but virtual time flows until it
  wakes (`gdb.rs:41-45`; D3).
- **Under `--gdb` the circuit is at or before the CPU.** `--gdb` forces
  lookahead off, so the scheduler uses the static plan, and in a loop the
  lattice-bound CPU advances first (ADR-003 D3). E1 then runs in one-cell
  grants (12 000 for 120 ms). A halt at `regulator_disable` came at
  `pc = 0x37b4` inside the grant (35.22 ms, 35.23 ms]. The circuit had
  been exchanged at 35.22 ms (VLED 2.971510 V, LED_DIN 3.291818 V). The
  CPU had already driven P0.06 low at 35.221375 ms, so the circuit still
  showed it high. That breakpoint left `nets.csv` identical to the run
  without GDB.
- **More saved vectors change no result.** With the 58 nets added as
  probes, E1's `events.jsonl` was byte-identical (grant records
  included) and the five shared columns of `nets.csv` were identical in
  all 12 001 rows. Peak RSS rose from 21 772 kB to 31 388 kB. ADR-015 D2
  had found the same for `.save`.
- **The schematic can be drawn exactly.** The nine vendored sheets
  (generator output with a KiCad 9 header, `version 20250114`, but with
  KiCad 10's `(power global)` token) were placed in integer units of
  100 nm. Every one of the main board's 657 netlist pin nodes and the
  base board's 81 was reached by a drawn pin, and every connection point
  met a wire end, a label, a no-connect or another pin (no pin left
  dangling, on all four rotations). No vendored file uses `mirror`, so
  the mirror rule is known only from KiCad's source. The sheets also
  frame each functional block with a dashed rectangle and carry
  multi-line notes (D9).
- **The tools exist.** The workspace has no HTTP crate, and needs none:
  `std::net::TcpListener` serves the GDB proxy already. Node Playwright
  1.63.0 and Chromium are installed on this host, outside `make setup`
  and CI.

## Where the mapping reports disagreed, and the choice

The task's rule: where two reports disagree, take the simpler passive
option and record why.

1. **How analog values are captured.**
   - The values report proposed saving the extra nodes without reading
     them, and a new engine function `inspect_read` that a server thread
     calls while ngspice is parked: it would take the engine's global
     `STATE` lock, check that the solver thread is parked, and read
     ngspice's vectors (optionally interpolated to `t_h`).
   - The page report proposed binding every in-scope node as an analog
     output of the existing kind, so its value reaches the kernel at every
     exchange.
   - **Chosen: the bound outputs (D5).** They need no new engine API, no
     second thread inside the ngspice singleton, and no invariant that a
     later engine change could break silently ("the solver never calls
     ngspice after it set `parked`"). The values are, by construction, the
     kernel's own numbers at `t_a`, the ones `nets.csv` writes there for a
     probed net.
     The price is a per-grant read of the extra nodes. It is measured by
     the gate and reported; the lazy read stays the recorded alternative.
2. **Where the kernel-side snapshot and the expectations live.**
   - The page report put a `Snapshot` type and a `Scheduler::set_inspector`
     hook into `bbcore`, and `Assertions::expectations` into
     `bbcore/src/assert.rs`. The values report kept `bbcore` unchanged and
     used a CLI probe (`bbcore::Probe`).
   - **Chosen: a CLI probe, and one defaulted method on `NetSampler`
     (D6).** A probe already gets the kernel's net values after every
     exchange, after the records are written. The only thing it cannot see
     is the assertion evaluator, whose state is private to
     `bbcore::assert`. Rebuilding windows in the CLI would be a second
     evaluator that could disagree with the verdict records. So
     `Assertions::expectations` is a pure `&self` read in `bbcore`, and
     the probe reads the evaluator through `NetSampler::assertions` on the
     sampler `on_window` already receives. The scheduler's step 5 keeps
     calling only `on_window` (the first draft added a second call there,
     `Probe::on_assertions`; review note 1.2). No snapshot type and no
     publish cell enter `bbcore`.
3. **Where the PC comes from.** The page report proposed adding `c.PC`
   to `STATE_QUERY`; the GDB report proposed reading the debugger's own
   register replies. **Chosen: the debugger's replies (D3).** Changing
   `STATE_QUERY` changes the R1 read that every `--gdb` run sends, marked
   or not, and nobody measured that reading `PC` there changes nothing.
   Reading the reply to GDB's own `g` sends no packet at all.
4. **The halt time of a breakpoint.** The GDB report proposed an extra
   state read after the park; the page report reused R1's reads only.
   **Chosen: an extra read, in breakpoint, watchpoint and step epochs only
   (D3).** It is repeated while the CPU sleeps in WFI and after an end
   park, but never outside those epochs. Those halts mark the run anyway
   (ADR-008 Amendment 7), so the read cannot make an unmarked run differ.
   Attach, reset and Ctrl-C halts reuse R1's read (or the time is known by
   construction) and add no packet.
5. **Whether the end-to-end test is in `make test`.** The page report put
   its HTTP-level test in `make test` and the browser in a local gate; the
   task names one target, `make inspect-test`, with Playwright.
   **Chosen: both (G4, G5).** Playwright is not in `make setup` or CI, so
   the browser half cannot be in `make test`. The HTTP half can and
   should, so that `make test` keeps the passivity gate and one real
   breakpoint stop. `make inspect-test` is the task's end-to-end test,
   local only; `make inspect-api` is its HTTP half, in `make test`.
   *(Changed by approver decision 3: over its budget, `make inspect-api`
   runs in the nightly tier until it is measured on the baseline host.)*
6. **Which project the test runs.** The page report ran the committed
   project with `--image`, because `scripts/dms_rail.sh prepare` copies
   only the netlist. **Chosen: a copy (G4),** as the task asks, made like
   that one plus the main board's seven `.kicad_sch` files, so the
   committed project is never an argument of a gate that runs GDB.
7. **Wires.** The schematic report showed that a geometric grouping of
   wires reproduces the netlist (632 of 632 wires), but asked for an ADR
   before using it. **Chosen: wires stay neutral (D9).** Values are on
   pins, as the user asked, and nothing in this ADR computes
   connectivity, so ADR-007 D1 holds as it is.

## Decision

### D1. The option and its refusals

- **`bb run --inspect <port>`**, with `0` for a free port. The port is
  printed on stderr, right after the GDB line:

  ```text
  bb run: inspector: http://127.0.0.1:<port>/<token>/ (read-only; ADR-017)
  ```

  The line must not contain `listening on`: `scripts/gdb_gate.py` takes
  the GDB port from the first stderr match of `listening on
  127\.0\.0\.1:(\d+)`, and the VS Code template's `endsPattern` is `GDB:
  listening on` (ADR-016 D2).
- **Refusals**, at argument time, beside `--gdb`'s
  (`cli/src/main.rs:642-656`), each naming this ADR:
  - without `--gdb`: "--inspect needs --gdb: it shows the board while
    the firmware is halted";
  - on a board file (it has neither a schematic nor `board.bbm`);
  - with `--elaborate-only` or `--operating-point` (no run);
  - the same non-zero port as `--gdb`.

  With the held Renode drive (branch `p2/held`, once merged) the refusal
  comes through `--gdb`, which already refuses that drive; the
  integrator adds a unit test for it after the merge. *(Amendment 2:
  `tests::inspect_runs_on_the_run_for_drive` in `cli/src/main.rs`. The
  refusal comes through `--gdb` on a one-cell run only; on a run that is
  not one-cell the predicate's first clause refuses `held` first. Either
  way the run is on `run-for`.)*
- **A refusal after elaboration**, before any engine starts: when the
  node values the run would save exceed `INSPECT_SAVE_MAX_MB` (2048 MB)
  by the estimate of D5. The message names the node count, `--for` and
  the estimate. The estimate is a lower bound, so a refused run would
  really have needed at least that much.
- **Opt-in and local.** It is never on by default, never in a bench and
  never in a `bb test` case.
- **At startup**, after the URL line, one line on stderr:
  `bb run: inspector: <n> node vectors saved, at least <m> MB over the
  run (ADR-017 D5)`.
- **At the end of the run** the summary gains one line on stdout,
  `bb run: inspector: <n> requests answered (reads only)`, after the GDB
  summary. The server stops when the run ends: after `drop(sched)`
  (in `run`, at 3be30cf `cli/src/main.rs:1983`) and before the summary.
  `Inspector` also implements `Drop` with the same shutdown, so an early
  return (for example `NgspiceEngine::new` failing after the server
  started) leaves no thread or listener behind.
- **Not recorded** in `run.json`, and nothing written to `--out` or into
  the project. A failure to bind the port fails the run before it
  starts, as `--gdb` does. A problem with the schematic, with the image's
  symbols or inside the inspector's probe never fails the run (D6, D9,
  D11).

### D2. The split: bb serves data, a thin page reads it

- **Three resources**, under `/<token>/` (D10):
  - `board.json`: what does not change during the run (D11);
  - `sheet/<board>/<page>.svg`: one SVG per sheet instance, rendered once
    at startup, with a stable id per pin and an empty value slot per pin;
    it never changes during the run, so it can be hashed;
  - `snapshot.json`: the board's state now, with a long-poll (D11).
- **The page** (`index.html`, `app.js`, `app.css`, D12) is a client of
  those three and nothing else. It joins the SVG's pin ids with
  `board.json` and `snapshot.json` and writes text into the slots.
- **The semantics live in `bb`.** Which value a pin shows, and its
  colour status (`in`, `out` or none, with marks), are computed by `bb`
  and served in `snapshot.json`. The page only maps statuses to colours.
  A viewer panel built later consumes the same three resources, does not
  re-implement a rule, and needs no change to `bb`.

### D3. The stop view (engines/cpu-renode, the proxy's brain thread)

The proxy already decides when the CPU is stopped; the view publishes
what it decided. It is built only with `RenodeConfig::inspect` (set by
`--inspect`); without it the brain neither publishes nor sends any packet
it does not send today, so `--gdb` alone is unchanged.

This section and D4 cite the code by function name. *(Amendment 2: they
cited line numbers at 3be30cf until `p2/held`, which edits the same
files, merged; the integrator then re-anchored every citation by
function name, as review note 1.19 asks.)*

**The type** (`engines/cpu-renode/src/gdb.rs`, beside `GdbStatus`):

```rust
/// What the proxy knows about the CPU's stop state (ADR-017 D3).
/// Written only by the proxy's brain thread; readers lock, clone, unlock.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopView {
    /// Incremented on every change of a field below (a long-poll and
    /// consistency key, D10; it is never in a response body).
    pub seq: u64,
    pub phase: StopPhase,
    /// A debugger is attached.
    pub debugger: bool,
    /// The open `RUN_FOR`, `(from, to]` in ns.
    pub run_for: Option<(u64, u64)>,
    /// The current halt; `None` unless `phase` is `Waiting` or `Halted`.
    pub halt: Option<HaltView>,
    /// Halts so far (the last halt's epoch).
    pub halts: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StopPhase {
    /// Before the first `RUN_FOR`.
    #[default]
    Starting,
    /// Held at reset with no debugger yet (`--gdb-wait on`).
    Waiting,
    Running,
    /// A step was forwarded and has not finished.
    Stepping,
    Halted,
    /// The proxy stopped (the run ended, or Renode closed the stub).
    Ended,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HaltView {
    /// Equal to `StopView::halts` when this halt began.
    pub epoch: u64,
    pub reason: HaltReason,
    /// The stop packet as Renode sent it (`T05swbreak:;`), ASCII; `None`
    /// for a halt without a `T` packet (reset, attach, interrupt, step).
    pub stop: Option<String>,
    /// The CPU's virtual time (ns) while it is parked in this halt; `None`
    /// until a state read shows it parked, and again after an end park or
    /// while it sleeps.
    pub t_ns: Option<u64>,
    /// Asleep in WFI at the last state read; `None` if not read.
    pub asleep: Option<bool>,
    /// r15, from the debugger's own register read or write; `None` until
    /// then.
    pub pc: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HaltReason {
    /// Held at the start of the first `RUN_FOR`.
    Reset,
    /// Parked by R3 after a debugger attached to a running CPU.
    Attach,
    /// Parked by R3 after Ctrl-C.
    Interrupt,
    /// A `T` stop with `swbreak` (`hw: false`) or `hwbreak` (`hw: true`).
    Breakpoint { hw: bool },
    /// A `T` stop with `watch`, `rwatch` or `awatch` and its address.
    Watchpoint { kind: WatchKind, addr: u64 },
    /// A single-step finished (the proxy's own `S05`).
    Step,
    /// A `T` stop this build cannot parse; its text is in `HaltView::stop`.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchKind { Write, Read, Access }

pub type SharedStopView = std::sync::Arc<std::sync::Mutex<StopView>>;
```

**How it is shared.** `GdbProxy::start` creates it next to `status` and
gives the brain a clone; `GdbProxy::stop_view()` and
`RenodeEngine::gdb_stop_view()` hand it out like
`RenodeEngine::gdb_status()`. The CLI takes it before the engine moves into the
scheduler. The brain publishes with lock, mutate, `seq += 1` (only if a
field changed), unlock; it never holds the lock across I/O.
`unwrap_or_else(|e| e.into_inner())` on every lock, as `note` does.

**The brain's new private state:** `first_run_for` (true until the first
`on_before`), `resumed` (a resume has been forwarded at least once),
`step_in_flight` (set in `forward` for a step, cleared at `StepDone`;
the phase cannot stand in for it, because a `T` during a step sets the
phase to `Halted` while the `StepDone` reply is still outstanding),
`info_due`, `info_in_flight`, and `info_at: Option<Instant>`, the info
read's own timer. The loop waits on the earlier of `retry_at` and
`info_at` and handles only the timer that expired: `retry_at` calls
`try_settle` (R1, as today); `info_at` sends the info read and never calls
`try_settle`, `settled` or `forward`. `on_after` and `try_settle` clear
`retry_at` only, as today.

**The write points, all on the brain thread**, by function:

| Where | What it publishes |
| --- | --- |
| `on_before` | `run_for = Some((from_ns, g_ns))`. The engine passes `from_ns` too: `before_run_for(from_ns, g_ns)`, an internal change; `run_to` passes `self.renode_ns`. **The first `RUN_FOR`:** if no automatic continue is due (`wait_for_first \|\| client.is_some()`, the negation of the condition under which `settled` queues it), a `Reset` halt begins with `t_ns = Some(from_ns)` and `asleep = Some(false)`: the CPU has executed nothing and is in single-step mode from the stub's creation, so it parks there (`gdb.rs`'s module documentation, "What the proxy
knows about Renode"). `phase = Waiting` without a debugger, `Halted` with one (a debugger that attached before the first `RUN_FOR` holds the CPU at reset). Otherwise `phase = Running`. **A later `RUN_FOR`** with `phase == Halted` and `t_ns == None` (an end park, or a CPU asleep; only breakpoint, watchpoint, step and other epochs reach this state): the info read is sent in this `RUN_FOR`. |
| `on_after` | `run_for = None`. With `phase == Halted`: `t_ns = None` (an end park, or a CPU asleep through the `RUN_FOR`: either way virtual time moved). |
| `on_accept` | `debugger = true`. With `phase == Waiting`: `phase = Halted` (the same `Reset` epoch; the debugger now holds the CPU). |
| `release` | `debugger = false` (the automatic continue then reaches `forward`). |
| `settled` | It is given the R1 reply's `CpuState` (`may_resume` held). A halt R3 applied begins an epoch: `Interrupt` when the client was running a `c` (the existing `ctrl_c` test), else `Attach`, with `t_ns` from that reply and `asleep = Some(false)`. **The fallback:** if a debugger is attached, its state is `Stopped`, and the phase is neither `Halted` nor `Waiting`, a halt begins with reason `Reset` when no resume was ever forwarded (`!resumed`), else `Attach`, with `t_ns` from this reply. |
| `on_stop`, `T` | A new epoch: `parse_halt_reason` of the packet (`T05swbreak:;`, `T05hwbreak:;`, `T05watch:<addr>;`, `rwatch`, `awatch`, else `Other`), `stop` = the packet's text, `t_ns`, `pc` and `asleep` `None`; `info_due = true`, and `info_at` 50 ms ahead (the fallback if no `S05` follows). |
| `on_stop`, `S` | With `info_due` and no step in flight: send the info read. |
| `on_renode`, `Expect::StepDone` | `step_in_flight = false`. A new epoch `Step`, `t_ns`, `pc` and `asleep` `None`; the parks arrived before this reply (measured), so the info read is sent at once. |
| `on_renode`, `Expect::Rcmd(RcmdFor::Info { gen, epoch }, _)` (new) | `info_in_flight = false`. A reply with an old `gen`, another epoch, `phase != Halted` or no parse is dropped; if the current epoch still has `t_ns == None`, `info_at` is set 2 ms ahead, and nothing else happens. Otherwise, with the open `RUN_FOR`'s end `g` and the reply's state `st`: if `may_resume(st, g)` (the CPU is parked in a running `RUN_FOR` before its end), `t_ns = Some(st.t_ns)` and `asleep = Some(false)`; else if `st.halted`, `asleep = Some(true)`, `t_ns` stays `None` and `info_at` is set 2 ms ahead; else if `st.active` and `st.t_ns >= g`, an end park: `t_ns` stays `None` and the next `on_before` reads again; else (the `RUN_FOR` has not started) `info_at` 2 ms ahead. It never calls `settled`, `forward` or `try_settle`. |
| `on_client`, `g`, `p f`, `P f=<v>`, `G <regs>` | Pushes `Expect::ClientRegs(id, r)` instead of `Expect::Client(id)`, with `r` = `RegRead::G`, `RegRead::Pc`, or `RegRead::WritePc(v)` (the written r15: the `P` value, or word 15 of `G`, `None` if it cannot be parsed). `P` and `G` stay perturbing (they mark the run, as today). |
| `on_renode`, `Expect::ClientRegs` (new) | Forwards the reply to the debugger unchanged, as now. Then, with `phase == Halted`: a read sets `pc` from the reply (after `unrle`: hex characters 120..128 of `g`, little-endian, or the `p` value; `E..` and `xx..` are ignored); a write sets `pc` to the written value when the reply is `OK` (to `None` if the value could not be parsed), and leaves it otherwise. |
| `forward` | `halt = None`, `phase = Running` (`c`, also the automatic one) or `Stepping` (`s`); `resumed = true`; `info_due = false`, `info_at = None`; for `s`, `step_in_flight = true`. |
| `run`, at Renode's EOF and at the loop's end | `phase = Ended`. |

**The info read** is the existing `STATE_QUERY` text, under a new
`Expect` tag, so Renode sees the same monitor command R1 sends in every
run. It is sent only when `renode_ok`, `run_for` is `Some`, the phase is
`Halted` in the same epoch, the epoch's reason is `Breakpoint`,
`Watchpoint`, `Step` or `Other` (each of which marks the run), no step is
in flight (Renode's `Step` blocks the stub's receive thread) and no info
read is in flight; otherwise it stays due, and the next trigger (an
`S05`, `info_at`, the next `RUN_FOR`) sends it. Sending it sets
`info_in_flight`, clears `info_due` and clears `info_at`. An epoch whose
reason is `Reset`, `Attach` or `Interrupt` never sends one; if such an
epoch ever lost its time, the snapshot would stay unsettled rather than
add a packet to an unmarked run. Reading after the park's `S05`, not at
the `T`,
follows the measured order (the CPU thread writes `TotalElapsedTime`
before it parks; the gates check the exact values). It never decides a
resume: R1 alone does that, with its own reads.

**A CPU asleep after a step.** A step that executes `wfi` (the spike's
main loop, Zephyr's idle thread) leaves the CPU halted in WFI. GDB has
its `S05` and shows the CPU stopped, but `RUN_FOR`s complete and the
kernel keeps exchanging until the CPU wakes; then, in single-step mode,
it parks at its wake instant (`gdb.rs`'s module documentation). The view shows exactly
that: phase `Halted`, `asleep` true and `t_ns` `None`, so the snapshot is
not settled (D7), and the page says that the board runs until the CPU
wakes. The info read repeats every 2 ms, in a run that is already
marked, until the CPU has parked; then `t_ns` is set.

**Pipelining with the debugger's packets.** The info read is the first
proxy packet that can be in flight together with the debugger's own
(R1's reads are sent only while GDB waits for a stop reply; in the spike
trace GDB's `qL` followed Renode's `S05` by 2 µs, and after a step GDB's
`g` followed the proxy's `S05` by 0.1 ms). The proxy pairs replies with
its `Expect` queue in order. That is safe because of how Renode 1.17.0's
stub answers (source at tag v1.17.0, renode-infrastructure 066a7f1):

- `GdbStub.OnByteWritten` (`src/Emulator/Main/Utilities/GDB/GdbStub.cs`,
  lines 119-218) acknowledges a packet, executes it and sends all of its
  replies inside one communication context before it parses the next
  byte;
- `MonitorCommand.Run`
  (`src/Emulator/Extensions/Utilities/GDB/Commands/MonitorCommand.cs`,
  lines 25-44) returns its `O<hex>` and `OK` together;
- a context opened while another is open (a stop reply from the CPU
  thread, `OnHalted`) is queued until the outer one closes
  (`CommunicationHandler`, `GdbStub.cs` lines 328-390).

So the replies come in request order, and no stop packet splits a
command's replies. G7 checks it with heavy GDB traffic at each stop.

**What a reader must never do** (the GDB report, section 6): write to the
stub socket (a foreign packet's reply would be paired with the wrong
`Expect`, the desync Amendment 7 fixed), read the peripheral range, touch
the External Control connection, or call into the engine. The view is a
copy of what the brain already decided; a later "continue" button would
have to post an event to the brain and obey R1-R5.

**Cortex-M only.** r15 at word 15 of `g` assumes Renode's
`org.gnu.gdb.arm.m-profile` register layout, which is what every
platform of this build is. Another architecture needs the PC's register
number from its `target.xml`.

### D4. CPU pin levels and pending in-grant edges (engines/cpu-renode, the kernel thread)

- **Levels at `t_a`** are the kernel's: an MCU pin bound to a kernel net
  (`U10.P1.04`) has its `PinSignal` in the kernel's net values at every
  exchange (D6). A digital-only net (ADR-014 D4) shows the value of its
  driver's kernel net, which is what its readers are bound to
  (`cli/src/devices.rs`'s module documentation). A pin with an output enable (`<pin>#oe`,
  at `pi`, ADR-009 D5) has that kernel net in the probe's list too, and
  is shown as high-Z when it is 0 (D12).
- **Pending edges.** The CPU's GPIO changes in `(t_a, t_h]` reach the
  kernel only after the `RUN_FOR` returns. Renode sends each one on the
  External Control connection as it happens, and the kernel thread, which
  is inside `Client::request`, acknowledges it inline
  (`Client::server_request`). So they can be mirrored where they arrive, on
  the kernel thread:

  ```rust
  /// The grant the CPU engine is advancing and the GPIO events it has
  /// received in it (ADR-017 D4). Written only on the kernel thread.
  #[derive(Clone, Debug, Default)]
  pub struct CpuInspect {
      /// Incremented on every change below (a consistency key, D10; it is
      /// never in a response body).
      pub seq: u64,
      /// The grant `(p, g]` in ns; `None` before the first advance.
      pub grant_ns: Option<(u64, u64)>,
      /// Each pin's GPIO level at `p`, by GPIO descriptor.
      pub start_levels: Vec<Level>,
      /// Whether a PWM channel drives each pin at `p` (ADR-008 Amendment
      /// 9), by GPIO descriptor.
      pub start_pwm_owned: Vec<bool>,
      /// This grant's raw events so far: the carried ones, then the ones
      /// the client had received before the grant, then the ones received
      /// in it, in arrival (emulation) order.
      pub events: Vec<protocol::GpioEvent>,
  }
  ```

- **Write points.**
  - At the start of `advance_inner`: `grant_ns`,
    `start_levels`, `start_pwm_owned`, and `events` set to the carried
    events followed by `Client::buffered_events()`. The second part holds
    the events that arrived between grants and belong to this grant: an
    input applied at the exchange whose lattice point is already reached
    is applied at once (`RenodeEngine::apply_one`), and for `#bor` that
    is a brown-out whose reset events arrive while Renode is paused
    (`RenodeEngine::brown_out`); this grant's first `run_to` takes them
    (at its end, `events.extend(self.client.take_events())`).
  - In `Client::server_request`, each event is pushed to the mirror
    too, when the client has one. That is the only push, so every
    receive loop that calls `server_request` shares it (the `RUN_FOR`
    loop, and the held drive's loop of `p2/held`). *(Amendment 2: both
    drives feed the mirror, `Client::run_for` and `Client::next_held`
    alike; `tests/held.rs` checks it in both.)*
  - In a reconnect, the engine calls `set_mirror` right after
    `Client::reverse`, before the new client makes any request.
    `Client::restore_events` does not push: those events are already in
    the mirror.
  - `seq += 1` at every change. One lock per GPIO event, only with
    `--inspect`.
- **The conversion is the engine's own.** `pending_edges(&CpuInspect,
  quantum_ns)` converts each event's stamp with `lattice_edge_time`
  (lattice rules 1-3), skips the UART, SAADC, PWM and
  state descriptors, and passes each pin's GPIO changes through the
  engine's own `arbitrate`, from `start_levels` and
  `start_pwm_owned`, as `advance_inner` does. So a "not a change" event
  and two changes that cancel at one instant drop out, and a pin that a
  PWM channel drives at `p` shows no pending GPIO edge (`advance_inner`
  suppresses those).
- **The time of a pending edge.** `pending[].t_fs` is the converted time,
  which is exactly the `t_fs` of the `pin_edge` record the kernel later
  writes for it. That holds in a marked run too: inside a slice cut by a
  breakpoint, Renode stamps a change with the slice start or the halt
  instant (ADR-008 Amendment 7), and that stamp goes through the same
  conversion. The raw stamp is not served.
- **Not pending.** PWM changes (a channel's level, connect or release)
  and `#oe` changes are polled after the `RUN_FOR`. So a pin whose PWM
  ownership changes inside the grant can show a GPIO edge that the kernel
  will not receive. The page says "GPIO writes only; pins driven by PWM
  excluded".

### D5. Analog values: the existing output route, at every exchange

- **The route.** For every deck node that a board net of the analog
  scope uses (`nodes_used`, `cli/src/elab.rs:1181`), and for every node a
  bench open fault moves a pin onto (`bb_fault<k>`, below), except node
  `0`, the CLI adds one `OutputBinding { pin: "#inspect:<node>", node }`
  to `NgspiceConfig::outputs`, after every other output, and binds it as
  an output of the analog engine to the kernel net `#inspect:<node>`. This
  is exactly the route of an analog net an assertion reads
  (`cli/src/main.rs:1703-1718, 1849-1851`): the value reaches the kernel's
  net values at every exchange, and appears in no output file. A kernel
  net of that name that already exists is an internal error (refused).
- **No new engine API.** `bb-analog-ngspice` is unchanged.
- **The save list.** ADR-015 D2's rule ("the engine saves exactly the
  vectors it reads") holds unchanged: the nodes are outputs, so the engine
  reads them, and `save_list` saves them (`watch` is deduplicated). The
  `.save` cards are engine-owned and not in `deck.cir`, so `deck_sha256`
  does not change.
- **Its memory cost.** ngspice keeps every saved vector at every accepted
  point for the whole run, and has no API to trim one. The engine's step
  clamp keeps TMAX at the lattice cell `L`, so there is at least one
  point per cell, and the cost is at least `n x ceil(for / L) x 8` bytes
  for `n` added nodes. `bb run` prints that estimate at startup and
  refuses above `INSPECT_SAVE_MAX_MB` (D1). On E1 cold the estimate is
  58 x 12 000 x 8 bytes, 5.6 MB; the 58 nodes as probes (which also go
  through the per-grant window) raised bb's peak RSS from 21 772 kB to
  31 388 kB over 120 ms. A run of E3's length (`typ`, 2.7 s) has 270 000
  cells, so 100 nodes cost at least 216 MB. A node filter (an option that
  names the nets) is not in this build (D13, question 6).
- **Its time cost.** The engine reads each watched node at every grant
  boundary (`read_vectors`, which copies only the points added since the
  last read). Under `--gdb`, E1 runs in one-cell grants, so that is
  12 000 x 58 more vector reads in 120 ms. Not measured; `make
  inspect-api` reports the simulation time with and without `--inspect`.
  A `--gdb` run is never a result, so this is not a gate.
- **Thread safety.** Nothing outside the kernel thread touches the
  analog engine. The values travel in the kernel's own net map to the
  probe (D6), which copies them into its cell.
- **No interpolation.** A value is the kernel's at `t_a`. It is never
  interpolated to `t_h`: that would be a number no engine computed for
  that instant on this board, shown as if it were.
- **Ground and scope.** A net on node `0` is shown as 0 V by definition
  ("ground"). A net with no deck node is shown without a value, with the
  reason (its scope in `board.json`, D11; the label, D12). In a system
  run every value is against node `0` (the main board's ground), as
  `nets.csv` writes it; another board's ground is a named node with a
  value of its own (`base_GND`), and the page says which ground the
  values are against.
- **A pin an open fault moves.** A bench `[[fault]]` of kind `open`
  moves one instance pin off its net onto its own node `bb_fault<k>`
  through a switch view (`cli/src/elab.rs:1206-1248`, the map `opened`;
  the pin's port is that node in the deck, `elab.rs:1307`). That pin shows
  its own node's value, never its net's, with the reason "bench fault:
  open" and no colour status of the net (D8, D11, D12).

### D6. The kernel view: a CLI probe, and `NetSampler::assertions`

- **The probe.** `cli/src/inspect/probe.rs` has `InspectProbe`, which
  implements `bbcore::Probe`. Its `next_sample_time` returns `None`, so
  it never adds a boundary (`bbcore/src/probe.rs:29-38`). It is the last
  entry of the probes the run passes to `Scheduler::run`
  (`cli/src/main.rs:1896-1898`).
- **The hook.** `bbcore::NetSampler`, the sampler every probe's
  `on_window` already receives, gains one method with a default:

  ```rust
  /// The run's assertion evaluator, for an observer that is not an output
  /// (the board inspector, ADR-017 D6); a pure read. Default: `None`.
  fn assertions(&self) -> Option<&crate::assert::Assertions> {
      None
  }
  ```

  `WindowSampler` gains the field `assertions: Option<&'a Assertions>`,
  set from `self.assertions.as_ref()` where step 5 builds it
  (`bbcore/src/scheduler.rs:1324-1330`), and returns it. Step 5 still
  calls only `on_window` (spec/time-grant.md, Exchange step 5). It runs
  after the records of the exchange are written (step 4), and the
  evaluator is borrowed immutably, so it cannot affect them. `CsvWriter`,
  `VcdWriter` and the test sampler `Ramp` keep the default.
- **It never fails the run.** The scheduler propagates a probe's error
  with `?` (step 5), so `InspectProbe` never returns `Err` and never
  panics: every lock recovers a poisoned mutex with `into_inner`, it uses
  no unchecked indexing, and an internal problem (for example a kernel
  net missing from the net values) is recorded in the cell as a line of
  `problems`, which the snapshot serves and the page shows.
- **What the probe publishes**, once per exchange, from its `on_window`,
  into `Arc<Mutex<KernelView>>` (Interfaces E): the exchange count `gen`
  (incremented at every publication), `prev`, `now` (`t_a`), the values
  of a fixed, sorted list of kernel nets (the `#inspect:` nets, the MCU
  and device pin nets with their `#oe` nets, the ADC nets), copied in
  place into a preallocated vector, and `Assertions::expectations(now,
  nets)` (D8) when the sampler has assertions. The lock is held for those
  copies only. `on_boundary`, which the trait requires and the scheduler
  never calls on a probe that implements `on_window`, publishes the same
  without expectations.
- **When.** At every exchange, including the initial one at t = 0. The
  kernel cannot know at an exchange that a halt will follow, and during a
  halt the kernel thread is blocked, so the last exchange before the halt
  must already be published.

### D7. Halt time and circuit time

- **Definitions.**
  - `t_a`: the `now` of the last exchange the probe published. Every
    value in `snapshot.json` is at `t_a`.
  - `t_h`: the CPU's virtual time at the halt (D3).
  - `lag = t_h - t_a`, when both are known.
- **The rule.** While the CPU is halted inside a `RUN_FOR` of the grant
  `(p, g]`, the last exchange is `p`, so `t_a = p <= t_h < g`. This holds
  for every plan order: an engine that advanced before the CPU in this
  grant has already reached `g`, but the probe publishes only at an
  exchange, so the snapshot never mixes it in. Where in the grant the CPU
  parks depends on the halt:
  - a reset halt: `t_h = t_a = 0`;
  - after an end park the kernel has exchanged at `g`; the CPU parks again
    at the next `RUN_FOR`'s start if it is awake there, and the info read
    gives `t_h = t_a`;
  - an attach or Ctrl-C halt is applied between `RUN_FOR`s (R3): the CPU
    parks at the next `RUN_FOR`'s start if it is awake there (`t_h =
    t_a`), and otherwise at its wake instant inside a later grant (`t_a <=
    t_h < g`; R1 keeps reading until then). A Zephyr firmware sleeps most
    of the time, so on E1 the second case is the usual one;
  - a breakpoint or watchpoint stops the CPU anywhere inside the grant.
  On a board without a feedback loop, the lag can reach `--max-quantum`
  (10 ms by default); the docs say to pass `--max-quantum 10us` for a
  one-cell lag. The inspector cannot force it: that would change the
  grant records, so the run would no longer be passive ("Determinism and
  passivity").
- **`settled`.** The snapshot is settled when all of these hold:
  1. the three cells were read consistently (D10: the stop view's `seq`,
     the kernel view's `gen` and the grant mirror's `seq` were unchanged
     across the read);
  2. the phase is `halted` (or `waiting`, held at reset), `t_h` is known,
     and the CPU is not asleep (`asleep` is not true);
  3. `grant.from == t_a <= t_h < grant.to`, with `grant` the mirror's
     `(p, g]` (`t_h == t_a` is allowed: a reset, an end park, a park at a
     `RUN_FOR`'s start);
  4. the open `RUN_FOR` lies inside the grant.

  Otherwise the page shows "updating" (or, while the CPU sleeps after a
  step, "the board runs until the CPU wakes"), and the long-poll returns
  again when a cell changes.
- **How the page labels it.**
  - First line, the CPU:
    `CPU main:U10 halted at <t_h>: breakpoint, PC 0x000037b4 regulator_disable+0x4`
    (the reason, the PC and its symbol as D3 and D11 give them).
  - Second line, the circuit:
    `Circuit at <t_a>, the last exchange of every engine, <lag> before the CPU`,
    or `at the same instant` when the lag is 0.
  - Then the pending CPU pin changes after `t_a`, each as
    `P0.06 to 0 at <t>`, and on the pin's own label (D12).
  - A value is never presented as a value at `t_h`.

### D8. Expectations: the run's assertions, read in place

**Which kinds give an expected value at `t`** (`spec/project.md` section
3.4, `bbcore/src/assert.rs:290-337`):

| Kind | At `t_a` | Coloured on pins |
| --- | --- | --- |
| `range` | Applies when its window is open at `t_a` (`open <= t_a`, and no close before `t_a`) and its `while` net is at its level. The quantity `V(net)` or `V(net) - V(ref)` from the kernel's values, in µV (`volts_to_microvolts` of the difference), against its limits (`Limits::holds`): `in` or `out`. `failed_so_far` from the window's extremes, by the verdict's own rule. | yes, on the pins of `net` |
| package limit | A `range` named `limit:<board>:<ref>.<pin>:<key>` (`cli/src/elab.rs:3699`). | yes, on that one pin only; the elaborator records each limit's pin when it generates it (no name parsing) |
| `settle` | An open instance before its deadline: `settling` (nothing is required yet). At or after the deadline: the instance's absolute band (a relative band was fixed at the event, so only the evaluator knows it) against the value: `in` or `out`, and `failed_so_far` when the instance's last entry into the band (`t_in`) is missing or after the deadline, by the verdict's own rule (`settle_outcome` passes exactly when `t_in <= deadline`, `assert.rs:1330-1351`). No open instance: inactive. | yes, on the pins of `net` (`settling` as a mark) |
| `at` | It bounds a value only at instants, and `t_a` is almost never one: the last instance (value, time, whether it held). | no (panel only) |
| `edge_timing`, `count`, `frequency`, `log`, `event` | Records, not values: the window's state, and the verdict once decided. | no (panel only) |
| any, `requires` above the run's rung, or `not_evaluable` | not evaluable, with the reason | no |
| any, window closed | its verdict (`pass`, `fail`, `not_evaluable`) | no |

**Where the code lives.**

- `bbcore/src/assert.rs`:
  `Assertions::expectations(&self, t, nets) -> Vec<Expectation>`, a pure
  read of `specs`, `states` and `levels` (the
  digital levels at the end of the last window, which is `t_a`). `State`
  gains one private field, the verdict once its record is emitted. It is
  in `bbcore` because the evaluator's state is private there, and one
  evaluator means the colours can never disagree with the `assert`
  records.
- `cli/src/inspect/snapshot.rs`: the mapping to board nets and pins. An
  expectation's net is a kernel net; it is mapped to board nets through
  its deck node (the run's `assert_nodes`), so the status reaches every
  board net that is that node (a tied net in a system run included).

**Colour status of a net** at `t_a`, from the expectations that apply to
it:

- `out` (red) if any applying expectation is `out`;
- else `in` (green) if at least one applies and every applying one is
  `in`;
- else none (grey): nothing applies (no expectation, a closed or unopened
  window, a `while` level not met, an `at` or record kind, settling, not
  evaluable), or the net is not simulated.
- **Marks**, shown as glyphs and never as another colour:
  `failed_earlier` (`!`) when an applying `range` or `settle` is `in` now
  but has already failed (`failed_so_far`); `settling` (`~`) when a
  `settle` instance on the net is before its deadline.
- **A pin's status** is its net's, merged with its own package limits by
  the same order (`out`, then `in`, then none). A pin an open fault moved
  (D5) takes no status from its net.

**A rails assertion file for E1**
(`examples/dial-me-spinner/asserts/e1-rails.toml`, new, `schema =
"bb-bench/1"`). E1's own file colours only LED_DIN (LSW-3) and VLED
(LSW-2, after a fall); its other kinds are panel only. So the gates and
the docs pass a second `--assert` file of `range` assertions over the
whole run, whose limits are the design's rules and never a run's values,
each with its source in a comment as `e1.toml` does:

- `3V3-VDD`: `+3V3` from 1.7 V (nRF52840 PS v1.1 section 5.3.8.1, the
  package's `vdd_min`) to 3.366 V (the suite's +3V3 maximum, which
  `e1.toml`'s LED-DATA-V4 already uses);
- `VSYS-VIN`: `VSYS` from 1.0 V to 5.5 V (the TPS22917's VIN range,
  SLVSDW8B, as `ti/tps22917`'s description gives it);
- `VSENSE-AIN`: `VSYS_SENSE` against `+3V3` at most 0.3 V (the
  nRF52840's absolute maximum for a pin, VDD + 0.3 V; stream C cites the
  PS section, or leaves this assertion out if the PS does not state it).

Every assertion of the file must pass on the correct-order cold run (R
in G4); a failure there is a finding to report, never a limit to
loosen. Only the inspector's gates and the docs read the file, so no
committed hash changes, and `make packages` validates it as it validates
every `bb-bench` file.

**On E1** (`--assert asserts/e1.toml --assert asserts/e1-rails.toml`,
the correct order), at the `regulator_disable` halt: LSW-3 (`range`,
`LED_DIN - VLED <= 0.7 V`) is `in` at 0.320308 V, so LED_DIN's pins are
green; `+3V3`, `VSYS` and `VSYS_SENSE` are green by the rails file;
VLED's pins are grey (LSW-3 reads VLED only as its reference, and LSW-2
has no instance yet); LED-DATA-V4 (`at`) is in the panel with its
instance at P0.06's rise. With the wrong-order firmware after LED_PWR_EN
has fallen, LSW-3 is `out` (about 0.79 V; the run's LSW-3 record: fail,
worst 0.792874 V at 45.26175 ms), so LED_DIN's pins are red, and VLED's
carry the `settling` mark of LSW-2.

### D9. The schematic renderer (importers/kicad)

**Where the schematic comes from.** No `bb.toml` key is added (that
would change `spec/project.md`). For a board imported with `kicad =
"x.kicad_pro"`, the root is `x.kicad_sch` (as `read_project` finds it);
with `netlist = "x.net"`, it is `x.kicad_sch` next to it (the vendored
projects: `kicad/main/dial-me-spinner-main.{net,kicad_sch}`). A missing
root is not an error: that board is shown as a table.

**Modules**, all pure apart from reading the given files, in the
dependency-free crate `bb-kicad`:

- `geom.rs`: integer KiCad units (`Iu`, 1 = 100 nm; every coordinate in
  the files has at most four decimals of a millimetre), the exact decimal
  parser, the transform `Xf`, the pin direction table.
- `sheet.rs`: the hierarchy and the drawing model. One page per sheet
  instance (not per file), keyed by board, because the main and base
  roots share a root uuid. Each file is parsed once with the existing
  `sexp` reader and checked with the existing version gate
  (`schematic::check_version`). Unknown heads are ignored. `(power)`,
  `(power global)` and `(power local)` are accepted; `~` means empty text
  only below version 20250318 (ADR-007, Context 4).
- `check.rs`: the cross-check against the parts a caller gives (`Parts`:
  for each reference, the component's names path and its pin numbers
  with their nets). The CLI builds `Parts` from `board.bbm`, which exists
  on every import route; `bb-kicad`'s own tests and the G2 golden build it
  from `netlist::parse` of the vendored `.net`. (The first draft read
  sheet tstamps and symbol uuids from a `.net` file, but a project
  imported with `kicad =` has none at run time: the export is written to
  a temporary directory that is removed, `importers/kicad/src/cli.rs:113-159`.)
- `svg.rs`: one deterministic SVG per page.

**The model** is in sheet coordinates (each transform applied at read
time), in file order, with `BTreeMap` lookups and no `HashMap` (the
types are in Interfaces).

**The transforms** (verified against KiCad 9's source and on all 738
vendored pins):

- Library items have their Y negated at read time; instance positions and
  instance fields do not.
- An instance's angle selects `Xf = (x1, y1, x2, y2)`: 0 -> (1, 0, 0, 1),
  90 -> (0, 1, -1, 0), 180 -> (-1, 0, 0, -1), 270 -> (0, -1, 1, 0),
  applied as `X = x1 x + y1 y`, `Y = x2 x + y2 y`.
- Mirroring is applied after the rotation, in sheet space:
  `(mirror x)` is (1, 0, 0, -1) x M, and `(mirror y)` is (-1, 0, 0, 1) x M.
- A pin's connection point is `at + M (lx, -ly)`. Its root (the body end)
  is the library point plus `length x dir`, then `M`.
- A symbol draws its sub-symbols of unit 0 and of its own unit, body
  style 1. A field is drawn at its file position, which is its displayed
  anchor, with its justification flipped where `M` reverses the text axis.
- Arcs (start, mid, end) are drawn with integer circumcentres and a radius
  rounded to `Iu` from an IEEE square root (correctly rounded on every
  platform).

**What is drawn:** sheet frames (a plain border); top-level graphics
(rectangles, polylines, circles and arcs outside any symbol: the
vendored sheets frame each functional block with a dashed rectangle, 44
of them on the main board's six sub-sheets and the base sheet; the dash
is a `stroke-dasharray` presentation attribute); notes, each line of a
multi-line note as a `<tspan>` at KiCad's line spacing, with the note's
horizontal alignment, its top or centre vertical alignment, and bold and
italic as presentation attributes; wires (neutral, no net); symbols with
their reference and value fields; pins (with the pin name and number as
the library shows or hides them); local and global labels; power
symbols; no-connects; and sheet boxes as links to their page. Left out at
first: fonts (generic sans-serif with approximate widths), other fields,
pin shapes other than `line` (all 334 vendored pins are `line`), buses
and hierarchical pins (none in the files; drawn as lines with a
warning), junction dots, de Morgan style 2 (style 1 with a warning),
images, text boxes, tables, title blocks and themes.

**Every pin is addressable.** Each pin of `Parts` has exactly one element
`<g class="pin" id="p-<board>-<ref>-<pin>">`, with the attributes
`data-board`, `data-ref`, `data-pin`, `data-name` and `data-net`. In each
component of the id, the characters `[A-Za-z0-9.]` stay as they are and
every other byte, `-` and `_` included, becomes `_XX` (two upper-case hex
digits). So `-` never appears inside a component, and two pins never
share an id (board `a-b` with reference `c` against board `a` with
reference `b-c`).

**The value slot.** Each visible pin has one empty `<text class="pv">`,
parallel to the pin (rotated with it), on the side of the pin line
opposite the pin number, centred on the pin's midpoint, at a fixed size
of 10 000 Iu (1.0 mm) given as a presentation attribute. KiCad's own
simulator puts its operating-point text across the pin and draws it
only on pins longer than the text (KiCad 9 `sch_painter.cpp`, lines
903-931); at the 2.54 mm pitch of most IC pins that overlaps the
neighbouring pins, so this ADR does not copy it. `app.css` gives the slot
a halo (`paint-order: stroke`), so a label stays readable over a wire.
A hidden pin stacked under a visible one gets its element with
`data-hidden="1"` and no slot; the page shows its value in the visible
pin's tooltip. Labels and power symbols carry no net attribute (no
highlighting in this build, D12). The `data-net` of a pin is its
`board.bbm` net, so a system's qualified names (`main:VLED`) are never
re-derived.

**The cross-check** (computed once, never failing the run), against
`Parts` from `board.bbm`:

1. Every non-power symbol's reference is a component of the board, and
   every component has at least one unit drawn on the page whose names
   path is the component's sheet. (By reference and names path, because
   `board.bbm` holds no symbol uuid, ADR-007 D6; a unit of a multi-unit
   part may sit on another sheet.)
2. Every component is drawn.
3. Every drawn pin is a pin of its component, and every pin of the
   component is drawn (hidden pins included).
4. A pin whose net has two or more nodes touches another item (a wire
   end, a label, a no-connect or a pin). This turns a wrong transform or a
   stale schematic into a loud problem.

What the identity check gives up against the first draft's uuids: a
schematic whose references were swapped between two parts with the same
pin numbers on one sheet, after the import, passes checks 1-3, and only
check 4 still looks at the drawing. That can happen only on the `netlist
=` route, when the `.net` is older than the `.kicad_sch`; `bb open` on
the `kicad =` route exports from the sheets themselves.

A board with any problem of checks 1-4 is shown as a table (parts and
their pins, with the same labels and colours), and `board.json` lists the
problems. Labels on a misplaced drawing would mislead, so there is no
"drawn with warnings" state for these checks. Unknown heads and left-out
items are warnings only.

**Deterministic output.** Every number is an integer `Iu` printed as an
exact decimal millimetre; attribute order is fixed; text is XML-escaped;
there are no dates, paths, tool strings or generator comments. The same
files give the same bytes (gated, G2). Styling is by class and
presentation attribute only, never a `style` attribute or element: the
page's CSP (D10) forbids inline style, and `app.css` styles the classes.

### D10. The HTTP server (cli/src/inspect/server.rs, std only)

- **Bind** `127.0.0.1:<port>` only (`0`: a free port). No new crate: a
  small HTTP/1.1 subset on `std::net::TcpListener`. `Cargo.lock` does not
  change, so `make test-offline` holds.
- **Token.** 16 bytes from `/dev/urandom`, as 32 hex characters, in every
  path: `/<token>/...`. It is printed only on stderr (D1). It changes no
  result and is in no file. If `/dev/urandom` cannot be read, `--inspect`
  fails the run at startup.
- **Each request:**
  - one accept thread (`bb-inspect-listen`) and at most 8 handler threads
    (`bb-inspect-http`); a ninth connection gets 503 and is closed, and
    the page retries a 503 after 250 ms;
  - a 2 s read timeout and a 5 s write timeout; a request head of at most
    16 KiB (431 beyond it); no request body (400 if `Content-Length` is
    not 0 or `Transfer-Encoding` is present);
  - `GET` or `HEAD` only (405 with `Allow: GET, HEAD`);
  - the host name in `Host` must be `127.0.0.1`, `localhost` or `[::1]`,
    with any port or none (421 otherwise). That stops DNS rebinding,
    which needs a foreign host name. The port is not checked, because a
    forwarder (VS Code's port forwarding, which the planned viewer panel
    may use) can present another one;
  - the path must start with `/<token>/` (404 otherwise, the same reply
    as any unknown path), and then match a route exactly; a `%` or `..`
    anywhere in it is a 404;
  - `Connection: close` on every reply; no keep-alive, no chunking, no
    TLS.
- **Routes** under `/<token>/`:

  | Route | Content |
  | --- | --- |
  | the directory itself and `index.html` | the page (`text/html`) |
  | `app.js`, `app.css` | the page's script and style (`include_str!`; nothing inline, for the CSP) |
  | `board.json` | D11, built once at startup |
  | `sheet/<board>/<page>.svg` | D9, rendered once at startup (`image/svg+xml`) |
  | `snapshot.json` | D11, built per request; query `since=<version>&wait_ms=<n>` |

- **The consistent read.** The three cells are written by two threads
  (the kernel view and the grant mirror on the kernel thread, the stop
  view on the brain thread) under three locks, so a handler reads them
  seqlock-style. It clones the stop view, the kernel view and the grant
  mirror, each under its own lock, one after another; then it reads the
  three counters again (the stop view's `seq`, the kernel view's `gen`,
  the mirror's `seq`). If all three are unchanged, each cell was constant
  over an interval that covers the moment between the first pass's last
  read and the second pass's first read, so the clones show one instant
  and are accepted. Otherwise it reads again, at most 5 times, and then
  serves the last clones with `settled` false. `snapshot()` is given the
  outcome (Interfaces E).
- **The long-poll.** Every `snapshot.json` reply has the header
  `X-Bb-Version: <kernel gen>.<stop seq>.<cpu seq>`, from the accepted
  read. With `since` equal to the current version, the handler reads
  again every 20 ms until the version changes or `wait_ms` (at most
  10 000) passes, then replies with the current snapshot. The version is
  a header, not part of the body, because the stop view's `seq` counts
  brain events whose number can depend on wall time. When the run ends,
  waiting handlers reply at once.
- **Headers on every reply:** `Content-Type` (with `charset=utf-8` for
  text), `Content-Length`, `Cache-Control: no-store`,
  `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
  `Cross-Origin-Resource-Policy: same-origin`, and
  `Content-Security-Policy: default-src 'none'; script-src 'self';
  style-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none';
  form-action 'none'; frame-ancestors 'none'`. No
  `Access-Control-Allow-*` header, ever.
- **Read-only.** No route changes the run; run control stays with GDB.
  The handlers clone the three cells under their locks, build the reply
  outside the locks, and never call an engine, write a file, or touch any
  socket but their own connection.
- **Shutdown** follows `GdbProxy::shutdown` (`gdb.rs:428-440`): set the
  stop flag, connect once to unblock `accept`, join the accept thread,
  and give handlers at most 1 s. `Inspector::shutdown` does it, and
  `Drop` does it too if `shutdown` was not called (D1). No thread or
  listener outlives the run.
- **Exposure, in ADR-015 D5's threat model** (a local, unprivileged
  process; a process of the same user that can `ptrace` `bb` is outside
  it):
  - The peer-owner check of ADR-015 D5 cannot apply: the intended client
    is a browser, not `bb`'s child. The token takes its place.
  - Another local user can connect but cannot guess the token: every
    reply is 404, with nothing disclosed.
  - A web page in the user's browser can make the browser send requests
    to `127.0.0.1`. It cannot read a reply without CORS headers, cannot
    know the token, and a rebinding name fails the `Host` check. There is
    nothing to forge: no route changes anything.
  - The disclosure if the token leaks (a terminal log, a shared screen):
    the schematic, the node voltages, the PC and the assertion names of
    one run, until it ends.
  - The GDB port (ADR-008) has no token: a debugger is not a browser, and
    any web page can make a browser send requests. So the inspector is
    stricter than the GDB port on purpose.

### D11. The JSON resources

Both are written with `bbcore::cjson` (integer-only canonical JSON, keys
sorted): times in fs, voltages in µV, addresses as integers, no wall
clock, no absolute path, no counter that depends on wall time. The field
lists are in Interfaces.

- **`board.json`** (`schema: "bb-inspect-board/0"`): the boards (with
  their pages, whether they are drawn, and the cross-check problems), every
  board net with its scope (`analog`, `digital_only`, `out_of_scope`,
  `unconnected`, `ground`), deck node and kernel net, every pin with its
  id, net, kernel net, page and open fault (D5), every part with its run
  status (from the elaboration: in the deck, out of scope with the
  reason, not simulated, the CPU target, a device), the static part of
  every expectation, and the CPU target with its image's file name.
- **`snapshot.json`** (`schema: "bb-inspect/0"`): the state; whether it is
  settled; the kernel view (`gen`, `t_fs`, `prev_fs`); the CPU (debugger,
  debug mark, grant, open `RUN_FOR`, the halt with reason, stop packet,
  time, sleep, PC and symbol, pending edges); the lag; the values of the
  board nets and of the kernel nets at `t_a`; the values of pins that an
  open fault moved off their net; the colour status of every net and pin
  that has one; every expectation's state; and the probe's internal
  problems, if any (D6).
- **The symbol** of a PC comes from the run image's ELF `.symtab`
  (`cli/src/image.rs`, beside `elf_load_segments`): the function symbol
  with the greatest address at or below the PC (the Thumb bit cleared),
  within its size when it has one, as `name+0x<offset>` (`name` at offset
  0); ties by name. An image without `.symtab`, or one that does not
  parse, gives no symbol and a warning in `board.json`, never an error.
  The vendored E1 image has no DWARF, so there are no source lines.

### D12. The page

- **Files:** `cli/src/inspect/page/index.html`, `app.js` and `app.css`,
  served from memory. Plain JavaScript, no framework, no build step, no
  external resource (the CSP forbids one). Every text from the project
  goes into the DOM through `textContent`, never `innerHTML`; the SVGs are
  parsed with `DOMParser` and contain no script.
- **Layout:**
  - a header with the state badge (waiting, running, halted, ended), the
    CPU line and the circuit line of D7, and a banner when the run is
    marked: "debug run: GDB:", the first operation that marked it (from
    `GdbStatus::first`), and "results from here on can differ from a run
    without GDB";
  - a left panel: boards and their sheets; the pending CPU pin changes;
    the expectations, those applying at `t_a` first, each with its state,
    value against its limits and window;
  - the sheet, with pan and zoom, a fit button, and the pin labels;
  - a legend.
- **A pin's label** (in its slot) is at most 6 characters:
  - a voltage: three significant digits and the unit (`3.30V`, `321mV`,
    `-1.20V`; `0V` on ground);
  - a level, on a digital-only net: `H` or `L`;
  - an MCU pin whose output enable is 0 (`#oe`, D4): `Hi-Z`;
  - a pending CPU change: the level now and the pending one (`H>L`);
  - no value: the slot stays empty, and `data-why` carries the reason
    (out of the analog scope, unconnected, not simulated);
  - a pin an open fault moved (D5): its own node's voltage, with the
    reason "bench fault: open" in the tooltip.

  An MCU pin on a net in the deck shows the net's voltage; its kernel
  level is in the tooltip.
- **Colours:** green `#1a7f37` with a check mark (U+2713) for `in`, red
  `#cf222e` with a cross (U+2717) for `out`, grey `#6e7781` and no glyph
  for none; the marks `!` and `~` after the glyph. Shapes and glyphs
  carry the meaning too, for readers who do not see the colours.
- **Hover** shows the net's name, the exact value in volts with six
  decimals, the kernel level, the output enable and the pending changes
  with their times for an MCU pin, every expectation on the net with its
  limits and state, and the values of hidden pins stacked there.
- **Updates:** `snapshot.json?since=...&wait_ms=10000` in a loop while
  waiting or halted; at most every 250 ms while running; a 503 is retried
  after 250 ms; "run ended" when the state is `ended` or the server is
  gone. While the CPU sleeps after a step (D3), the header says that the
  board runs until the CPU wakes.
- **A board shown as a table** has the same labels, colours and tooltips
  in a table of parts and pins, and lists the cross-check problems.
- **Test hooks:** `body[data-state][data-settled][data-gen]`, and on each
  label `data-id`, `data-net`, `data-uv`, `data-level`, `data-status`,
  `data-marks` and `data-why`.

### D13. Not built

- **A PCB view.** The layout is not read. (Amendment 3: the PCB view,
  proposed.)
- **A VS Code panel.** The planned viewer panel (a webview, for example
  inside the extension ADR-016 D4 left for later) would read this ADR's
  three resources from the URL `bb` prints. ADR-016 D3's site viewer reads
  a finished run's files and stays separate; neither is built here.
- **Run control from the page** (continue, step): it would have to post
  an event to the brain and obey R1-R5.
- **Search and highlighting**: a search box for a net or a reference,
  and a click that highlights a net on every sheet. (Amendment 1: the
  net search was built; the highlighting was not.) They are conveniences
  beyond the request; labels and power symbols carry no net attribute
  until they are built.
- **A node filter** (an option that names the nets to save, D5).
- **Wire colouring** (D9), **values between exchanges**, interpolation
  to `t_h` (D5), and **history** (use `nets.vcd` in a viewer, ADR-016).
- **`--inspect` without `--gdb`**, on board files, and on boards with
  more than one CPU.
- **Peripheral register views:** reading the peripheral range marks the
  run (ADR-008 Amendment 7).
- **Remote access** and TLS.

## Determinism and passivity

**What `--inspect` adds to a run:**

1. analog outputs `#inspect:<node>`, bound to kernel nets that no engine
   reads (D5);
2. one probe whose `next_sample_time` is `None`, which reads the
   evaluator through the sampler it is already given (D6);
3. memory writes on the kernel thread (the probe's cell, the CPU engine's
   grant mirror, D4) and on the proxy's brain thread (the stop view, D3);
4. in breakpoint, watchpoint, step and other epochs only, state reads
   (D3): one after the park, again every 2 ms while the CPU sleeps or the
   `RUN_FOR` has not started, and one in each new `RUN_FOR` after an end
   park;
5. the server's threads (D10).

**Why no output changes, item by item:**

1. **The outputs.** The plan is built from the bindings (ADR-003 D3); a
   net that no engine reads adds no edge, so the order and every grant
   stay the same. An analog output has no trace and writes no record.
   ngspice's solution does not depend on which vectors are saved
   (ADR-015 D2's measurements; and E1 with 58 more probes gave the same
   `events.jsonl`, grant records included). `deck.cir` and `deck_sha256`
   do not change (outputs are not in the deck text), and `nets.csv` and
   `nets.vcd` hold the probes only. `make assert-test` already holds the
   committed hashes with this route in use.
2. **The probe.** It requests no boundary, and it runs after the
   exchange's records are written. `NetSampler::assertions` borrows the
   evaluator immutably and `Assertions::expectations` takes `&self`. It
   never returns an error (D6), so it cannot end a run.
3. **Memory writes** are not inputs of any engine. A lock is held only
   for a copy; the kernel never waits on a reader for longer.
4. **No packet is added to an unmarked run.** Attach, reset and Ctrl-C
   halts reuse R1's read or need none; the PC comes from the debugger's
   own `g` and `p` replies and `P` and `G` writes. The added reads happen
   only in epochs that already mark the run (ADR-008 Amendment 7). Each
   is the same monitor command R1 sends, and its reply never resumes the
   CPU: R1 decides every resume with its own reads. Renode 1.17.0's stub
   answers packets in order, so a read in flight beside the debugger's
   packets cannot desynchronise the proxy (D3, with the source lines).
   The brain's wall timing cannot change a result: R1 forwards resumes
   only at parks, R3 applies halts between `RUN_FOR`s with the engine
   waiting, and holds of any length were measured to change nothing.
5. **The server** reads copies and writes nothing but its replies.

**Checked, not only argued:** G4's P1 against P0 and the committed
hashes (a run with no stop), and G4's B against B0 (the same session
with two breakpoints and GDB's step-overs, with and without `--inspect`:
every file of `--out` byte-identical).

**The snapshot body is deterministic.** It is a pure function of the
run's state at the halt, from one consistent read of the three cells
(D10): integers only, `BTreeMap` order, no wall clock, no path, and no
counter that depends on wall time (the long-poll version is a header).
Two sessions of the same GDB script give byte-identical bodies (G5).

**What is not deterministic, and why it does not matter:** the token and
the port (stderr only), and the wall-clock moment at which a reader sees
a change. None of them reaches an output or a result.

**What a stop still changes.** A breakpoint stop changes results whether
or not the inspector is on (ADR-008 Amendment 7); such a run is marked
and never compared against a reference. The inspector shows the mark.
What the inspector adds to a marked run is compared with the same
session without it (B0).

## Gates

| # | Gate | Where |
| --- | --- | --- |
| G1 | Unit tests per module (below) | `cargo-test` |
| G2 | The renderer golden: the seven pages of E1's main board, each SVG's sha256 equal to `tests/golden/schematic/dms-main.sha256`; the cross-check counts | `cargo-test` |
| G3 | The mirror rule: the orientation fixture. No vendored sheet mirrors a symbol and `kicad-cli` is not on this host, so the rule's independent confirmation by KiCad stays an open point | `cargo-test` |
| G4 | `make inspect-api`: passivity, a breakpoint session checked over HTTP and against the same session without `--inspect`, the listener | the nightly tier (approver decision 3; proposed: `make test`) |
| G5 | `make inspect-test`: the end-to-end test with the page in Chromium, the negative control, an attach halt, repeats | local only |
| G6 | `make gdb-test` (in `make test`) and `make gdb` unchanged: `--gdb` without `--inspect` sends the same packets | `make test`; CI |
| G7 | `make stop-view-test`: the CPU stream's own end-to-end test, Renode and GDB with no CLI | local only |

**G1, unit tests per module:**

- `bb-kicad` `geom`: `parse_mm` exact values and refusals (more than four
  decimals, exponents); `Xf` for the four angles times no mirror, `x` and
  `y`, against the matrices of KiCad's `sch_symbol.cpp`; `compose`; the
  pin directions.
- `bb-kicad` `sheet`: the hierarchy of the vendored main and base
  boards (7 and 2 pages, their numbers and names paths); the power token
  forms; `~` by version; the U40 VCC pin at (30.48, 59.69) mm with its
  root at (33.02, 59.69) mm; the top-level graphics (5, 5, 7, 7, 8 and 6
  rectangles on the main board's sub-sheets, 6 on `base.kicad_sch`); a
  multi-line note of `leds.kicad_sch` as its lines, left and top aligned.
- `bb-kicad` `check`: `Parts` from `netlist::parse` of the vendored
  boards, 201 and 21 components; the boards clean (657 and 81 connected
  pins drawn, every unconnected pin too, and no dangling pin); negative
  controls: a moved symbol (dangling), a renamed reference (identity), a
  removed pin (pin not drawn), each reported and making the board a
  table.
- `bb-kicad` `svg`: two renders byte-identical; every pin of `Parts` has
  exactly one pin element; ids unique and escaped, including the pair
  that collided under the first draft's rule (board `a-b` with reference
  `c`, board `a` with reference `b-c`); text escaped; every slot parallel
  to its pin.
- `bb_cpu_renode` `gdb`, on the committed trace excerpts
  (`engines/cpu-renode/tests/fixtures/gdb/spike-bp.trace` and
  `e1-bp.trace`, loaded with `include_str!`; the replay reads only the
  `gdb->`, `renode->` and engine lines and ignores wall times) and on
  synthetic sequences:
  - the stop reason of `T05swbreak:;`, `T05hwbreak:;`,
    `T05watch:20000000;`, `T05rwatch:...`, `T05awatch:...`, and `Other`
    for a `T` packet it cannot parse;
  - the PC of the trace's real `g` reply (`...94000008` is 0x08000094),
    of an RLE reply and of `E01` (none); a `P f=` write answered `OK`
    sets it, one answered `E01` leaves it;
  - the stop view's transitions replayed from both traces (each
    published view listed in the test);
  - the step-over of a `continue` from a breakpoint (`z0`, `vCont;s:1`,
    the `StepDone`, `Z0`, `vCont;c`): one `Step` epoch, exactly one info
    read, and no resume the debugger did not send;
  - a debugger before the first `RUN_FOR` (accept, `?`, before): a
    `Reset` halt in phase `halted`, never `running`; with `--gdb-wait on`
    and no debugger, `waiting`, then an accept: `halted` in the same
    epoch;
  - a step into WFI: `StepDone`, then an info reply `<t> True True`
    (asleep): not settled, `asleep` true, and another info read 2 ms
    later; then `<t> True False`: `t_ns` set;
  - an end park clearing `t_ns`, and the next `on_before` sending an
    info read;
  - a stale info reply dropped (old `gen`, old epoch);
  - no R1 read and no `c` or `s` after an info reply or an info timeout;
  - with `inspect` off, no info read and no publication.
- `bb_cpu_renode` `lib`: `pending_edges` against `advance_inner`'s
  conversion on the same events (carried, boundary stamps, not a change,
  two changes that cancel at one instant, special descriptors, a pin a
  PWM channel drives); the mirror seeded with an event the client
  received before the advance (a brown-out's reset event).
- `bbcore` `assert`: `expectations` for `from`/`to`, `after` with a
  delay, `until`, `while`, `settle` before and after its deadline (an
  absolute and a relative band; `failed_so_far` for a late entry and for
  no entry), `range`'s `failed_so_far`, a decided verdict, `at`'s last
  instance, the record kinds, `requires` and `not_evaluable`.
- `bbcore` `scheduler`: in `bbcore/tests/scheduler.rs`, with its mock
  engines: a probe's `on_window` receives a sampler whose
  `assertions()` is the run's evaluator (`None` without assertions) at
  every exchange, the initial one included; the records and every other
  probe's output are unchanged with such a probe.
- `cli`:
  - the ELF symbols (`regulator_disable+0x4` for 0x37b4 in
    `led_rail.elf`; the Thumb bit; an ELF without `.symtab` gives no
    symbol and no error);
  - the request parser and router on canned requests (methods; `Host`
    with any port, `[::1]`, a foreign host name; token; `%` and `..`;
    sizes; body);
  - the snapshot assembly (field set, canonical bytes, the colour order,
    limit pins, a pin an open fault moved) and the consistent read: cells
    that do not match (an old epoch with a new grant, a new epoch with an
    old grant, `t_h` outside the grant, a counter changed between the two
    passes) give `settled` false;
  - the inspector map of E1 cold (58 analog nets, `GND` as ground, every
    other net out of scope with its reason) and of `examples/bench` at
    `bench/stimulus.toml` (C1.1 opened onto its `bb_fault<k>` node, with
    its own value and reason);
  - the SVGs rendered with `board.bbm`'s `Parts` equal G2's (for a single
    board the display names are the KiCad names), so the served SVGs are
    the golden ones: a unit test in `cli/src/inspect/schematic.rs`,
    because `bb-cli` is a binary crate and `cli/tests` can only run `bb`;
  - the option refusals, the memory bound included.

**G4, `make inspect-api`** (`scripts/inspect_test.py api`, proposed for
`make test`; in the nightly tier by approver decision 3). Two copies of
the E1 project in `$(BB_SCRATCH)/bb-inspect`, made like
`scripts/dms_rail.sh prepare` (`proj-ok`, `proj-wrong`) plus the main
board's seven `.kicad_sch` files, each image recorded with `bb flash`.
`A` below is `--assert asserts/e1.toml --assert asserts/e1-rails.toml`,
and `N` is one `--probe net:<name>` for every net of the bench's
`[analog] nets` except `GND` and the project's own `[probes] nets` (53
nets, both lists read from the copy's `bench/cold.toml` and `bb.toml`:
probing a net twice is refused). With the project's five probes, every
in-scope net is a column of `nets.csv`. Five runs in parallel, at
`bench/cold.toml`:

- **P0:** `--gdb 0`, 120 ms; GDB attaches at reset and detaches.
- **P1:** `--gdb 0 --inspect 0`, 120 ms. While the CPU waits at reset,
  every route is fetched: the snapshot is settled, in state `waiting`
  with a `reset` halt, `t_fs` 0 and `lag_fs` 0, and its values equal the
  run's own `nets.csv` row 0 for every probed net; every SVG and
  `board.json` parse. GDB attaches and detaches; meanwhile a client
  requests `snapshot.json` in a tight loop until the run ends (the
  hammer).
  - Then: `nets.csv`, `nets.vcd`, the non-grant records and
    `events.jsonl` equal `tests/golden/dms-rail/ok-cold/outputs.sha256`,
    and every file in P1's `--out` (with `run.json` and `deck.cir`) is
    byte-identical to P0's, and there is no other file; no debug mark;
    the summary's inspector line.
- **B:** `--gdb 0 --inspect 0 A N`, 80 ms. The breakpoint is
  `regulator_disable` (0x37b0 in `led_rail.elf`; GDB places it after the
  prologue, at 0x37b4): in `rail_off` it is the first call after
  LED_PWR_EN has been high for a whole frame and P0.06 has toggled
  (`firmware/led_rail/src/main.c`), so at the stop VLED is up,
  LED_PWR_EN is still high and P0.06 has just been driven low inside the
  open grant. GDB in batch mode:
  `break regulator_disable`, `continue`, a fetch (from GDB's `shell`),
  `tbreak regulator_enable`, `continue`, a fetch, `delete`, `detach`. Each
  fetch waits until the snapshot is settled and has a PC (at most 5 s).
  - At the first stop: reason `breakpoint`, the PC equal to GDB's `$pc`
    (0x37b4) and the symbol `regulator_disable+0x4`; the grant (35.22 ms,
    35.23 ms] and `t_a` 35.22 ms; `t_a <= t_h < grant end`; every analog
    value equal, to the µV, to R's `nets.csv` at `t_a` and to B's own; the
    MCU pin levels equal to B's `pin_edge` records at or before `t_a`; the
    pending list equal to B's `pin_edge` records in `(t_a, t_h]` whose
    `driver` is the CPU engine's (`<engine>.<pin>`; other engines' edges
    in that window are never pending), here P0.06 to 0; every pin of
    `board.json` has a value or a reason, and every pin on a net of the
    bench's `[analog] nets` has a value; LSW-3 `in`, with its value within
    1 µV of LED_DIN's value minus VLED's from R's row (the evaluator
    rounds the difference to µV, `nets.csv` rounds each net); LED_DIN's,
    `+3V3`'s, `VSYS`'s and `VSYS_SENSE`'s pins `in`; VLED's none; LSW-2
    inactive; LED-DATA-V4's last instance equal to B's final LED-DATA-V4
    record; the debug mark present.
  - At the second stop (the next `regulator_enable`, a new epoch): LSW-2's
    instance past its deadline and `in`, so VLED's pins are `in`; values
    equal to B's own `nets.csv` at `t_a`.
- **B0:** B's GDB script and options without `--inspect` (and without
  the fetches), in parallel with B. Every file of B's `--out` is
  byte-identical to B0's, and B's `assert` records therefore equal B0's.
  This is the check that the inspector's reads change nothing in a marked
  run.
- **R:** the reference: no GDB, 80 ms, `A` and `N`. Every assertion of
  `e1-rails.toml` passes.
- **The listener:** `ss -ltnH` shows the port on `127.0.0.1` only; a path
  without the token gives 404; a foreign host name in `Host` gives 421,
  `localhost` with another port does not; `POST` gives 405; `%2e%2e` and
  `..` give 404; a body gives 400; no `Access-Control-Allow-Origin`
  header; after the run the port is closed and no `bb-inspect` thread or
  process remains.
- **Reported, not gated:** bb's peak RSS and the simulation time of P1
  against P0.

**G5, `make inspect-test`** (`scripts/inspect_test.py test`, local only;
it refuses with a hint when `node -e "require('playwright')"` fails). The
task's end-to-end test: G4's B session, and while GDB holds each stop,
`scripts/inspect_page.js` loads the page in headless Chromium and checks:

- `body[data-settled="1"]` and the `gen` of the fetched snapshot;
- every pin of `board.json` has exactly one label, and each label's
  `data-uv`, `data-level` and `data-status` equal the snapshot;
- on every page, no two non-empty `.pv` slots overlap (their `getBBox`
  rectangles do not intersect);
- the computed colour of each status equals the legend's;
- no console error and no request to another origin;
- screenshots of the page and of every sheet in `out/inspect-test`.

It then adds:

- **the negative control** (`proj-wrong`): `break regulator_disable`,
  `continue`, `tbreak gpio_nrfx_pin_configure`, `continue`: LSW-3 `out`
  with `failed_so_far`, LED_DIN's pins red, VLED's with the `settling`
  mark, and the run's final LSW-3 record `fail`;
- **an attach halt:** `--gdb-wait off`, GDB attaches mid-run: reason
  `attach`, `grant.from == t_a <= t_h < grant.to`, `lag_fs == t_h - t_a`,
  the pending list equal to the CPU's `pin_edge` records in `(t_a, t_h]`
  of the committed reference, no mark, and the four committed hashes
  after detach. Whether the CPU parked at the `RUN_FOR`'s start or at its
  wake instant (D7) is reported, not gated;
- **repeats:** the B session `INSPECT_REPEATS` (5) times, each stop's
  `snapshot.json` byte-identical across repeats.

**G7, `make stop-view-test`** (local only, like `make vscode-test`; the
tests of `engines/cpu-renode/tests/stop_view.rs` are `#[ignore]`, so
`cargo-test` does not run them, and the target runs them with
`--ignored`; Renode and `gdb-multiarch` come from `make setup`). The
spike's blinky driven by the engine alone in the spike's 10 ms grants,
with `inspect` on, and a GDB batch session:

- `break SysTick_Handler`, `continue`, then `info registers`, `bt` and
  `x/32x $sp` at once;
- `stepi` until the instruction after the store to `GPIOA_BSRR` (found
  with `x/12i SysTick_Handler`), with the same three commands;
- `continue`, the same three commands at the second hit;
- `delete`, then `stepi` until the CPU has executed the `wfi` of `main`;
- `continue`, `detach`.

Checks: two `breakpoint` halts at 50 000 050 ns and 100 000 040 ns with
PC 0x08000094 (the values measured through `bb run`; a difference is a
finding to report, not a tolerance to add); `running` after each
continue; at the stop after the store, the grant mirror holding exactly
that GPIO event and `pending_edges` equal to the transitions the engine
then reports for `(p, t_h]`; after the step over `wfi`, `asleep` true and
`t_ns` `None` while `RUN_FOR`s complete, then `t_ns` set at the wake park
(the next SysTick). The same session with `inspect` off: `stop_view()` is
`None`, GDB's transcript is byte-identical, and the pin edges equal those
with it on.

## Budgets

- **`make test`:** `inspect-api` at most **+30 s** of wall time (five E1
  runs in parallel; P0 and P1 are E1's 120 ms under `--gdb`, about 12 s
  each fresh, never pooled; B, B0 and R are 80 ms), and `cargo-test` at
  most **+5 s** (the renderer's seven pages and the unit tests, about
  1 s; no Renode test is added to `cargo-test`). The milestone's commit
  records both, measured, in AGENTS.md's budget table, and the full
  gate's wall time. (Approver decision 3: `inspect-api` measured a median
  35.7 s on a 4-CPU host, over its +30 s, so it is in the nightly tier
  until it is measured on the baseline host; the `cargo-test` additions
  stay in `make test`.)
- **Local only:** `make inspect-test` (Chromium; about 2 min with the
  repeats) and `make stop-view-test` (Renode and GDB on the spike).
  Playwright is not in `make setup` or CI.
- **CI:** `inspect-api` runs in the `test` job with `make test`;
  `gdb-multiarch` is already installed by `make setup`. No new job.
  (Approver decision 3: it is a job of the nightly workflow instead,
  `.github/workflows/nightly.yml`, and a step of `make nightly`.)

## Docs

- `site/guide/debugging.md`: a section "Inspect the board at a
  breakpoint": the command, the URL line, what the page shows, the circuit
  time against the halt time and the pending changes, a CPU asleep after
  a step, the colours and marks, the rails assertion file as an example
  of a second `--assert`, the memory estimate and its bound,
  `--max-quantum 10us` on boards without a loop, and what it cannot do
  (D13). Under WSL2: how to open the URL from a Windows browser, written
  only after it is checked on the WSL2 host that a Windows browser
  reaches a listener bound to `127.0.0.1` inside WSL; if it does not, the
  section says so and names the alternatives (a browser inside WSL, or VS
  Code's port forwarding).
- `site/reference/cli.md`: `[--inspect <port>]` in the usage block, after
  `--gdb-wait`, and a row for `--inspect <port>`.
- `site/guide/viewing.md`: a pointer (the inspector is the live view of
  a debug run; viewers read files after a run).
- `site/guide/testing.md`: **`inspect-api`** under "What `make test`
  runs", and `make inspect-test` and `make stop-view-test` among the
  local gates.
- `README.md`: a paragraph and the command in "Debugging firmware with
  GDB"; `inspect-api` in "What `make test` checks".
- `AGENTS.md`: the targets table (`inspect-api`, `inspect-test`,
  `stop-view-test`, `schematic-golden-update`), the repo map
  (`cli/src/inspect/`, `bb-kicad`'s new modules,
  `tests/golden/schematic/`, `engines/cpu-renode/tests/fixtures/gdb/`,
  `asserts/e1-rails.toml`), and the budget row.
- `make docs-sync` checks the usage block, the CLI reference and the test
  steps; it must stay green.
- (Approver decision 3: `inspect-api` is not a `make test` step, so
  `site/guide/testing.md` and the README name it with the nightly tier,
  not among the steps of `make test`; AGENTS.md's targets table, its
  "Gate budgets" and the budget row say the same.)

## Rejected alternatives

- **A lazy read of ngspice's vectors from the server thread** (the values
  report's `inspect_read`, with `NgspiceConfig::inspect` saving the nodes
  without reading them). No per-grant cost, and values at `t_h` by
  interpolation on boards where the circuit runs ahead. Rejected for now:
  a second thread inside the ngspice singleton, an invariant a future
  engine change could break without a test noticing, and a display-only
  gain (see "Where the mapping reports disagreed", item 1). It is the
  first alternative if G4 shows the per-grant reads too slow.
- **Pushing values from the analog engine at each boundary** (a new
  engine output). It costs the same reads as D5 and needs an engine API.
- **`.save all`, `SendData`, or `ngSpice_Command` during a run.** `.save
  all` brings back ADR-015 D2's memory (subcircuit internals and branch
  currents, which are not on the schematic). `SendData` delivers only
  saved vectors, at every point, on the solver thread. `sharedspice.h`
  documents only `ngGet_Vec_Info` for reading while a background run
  exists.
- **A `Snapshot` type and `Scheduler::set_inspector` in `bbcore`.** One
  defaulted `NetSampler` method does the same with less kernel surface
  (item 2).
- **`Probe::on_assertions`, called in step 5 after `on_window`** (the
  first draft). A second call in the step that `spec/time-grant.md`
  lists; reading the evaluator through the sampler leaves step 5 as
  written.
- **Expectations rebuilt in the CLI** from the specs and the edges. A
  second evaluator that could disagree with the `assert` records.
- **`c.PC` in `STATE_QUERY`.** It changes the R1 read of every `--gdb`
  run; the debugger's own `g` reply costs nothing.
- **Taking `t_h` from the `RUN_FOR`'s start after an end park** (the
  first draft). Wrong when the CPU sleeps in WFI: the board then runs,
  and the view would show a series of settled "halted" snapshots whose
  values change at every grant.
- **Reading the three cells one after another without a check** (the
  first draft). It can join one stop's PC and time with a later
  exchange's values.
- **Reading GPIO levels at `t_h` through the stub** (a peripheral read).
  It marks the run (SysTick's `COUNTFLAG` shows a read can have effects);
  the pending edges give the same information passively.
- **Forcing one-cell grants under `--inspect`** to make the lag at most
  one cell. It changes the grant records, so it is not passive. The user
  can choose `--max-quantum 10us`.
- **A netlist identity reader keyed by sheet tstamps and symbol uuids**
  (`sheetmap.rs`, the first draft). A project imported with `kicad =`
  has no `.net` file at run time; `board.bbm` exists on every route.
- **KiCad's own placement of a pin's value**, across the pin and only on
  pins longer than the text. It overlaps the neighbouring pins at the
  2.54 mm pitch of most IC pins.
- **Checking the port in `Host`.** It refuses a forwarder that presents
  another port, and the rebinding defence needs only the host name.
- **Geometric wire nets.** Correct on the vendored boards, but a second
  connectivity source next to the netlist (ADR-007 D1). Not needed for
  pin values.
- **An HTTP crate, WebSocket or server-sent events.** A long-poll on a
  std listener is enough for one local reader, and keeps `Cargo.lock`
  unchanged.
- **Writing a snapshot file into `--out` at each halt.** It would change
  `--out` (D1), and a page cannot watch a directory.
- **Reading the output files during the run.** They are buffered and
  hold the probed nets only.
- **A `schematic =` key in `bb.toml`.** A `spec/project.md` change;
  deriving the path from the board's source is enough for the vendored
  projects and for KiCad's own layout.

## Questions for the approver

Question 7 must be answered before stream C changes `bbcore`; the rest
of the work does not wait for it. (Amendment 1: stream C built the
`bbcore` pieces before the ruling. Approver decision 7 answers it: the
read is not a change to the spec, so the pieces stay.) The approver's
answers to all eight are "Approver decisions (2026-12-18)" below.
**Defaults (apply unless the approver objects):**

1. **A token in the path** (D10). Recommended: yes. It costs a long URL;
   without it any local user could read the board while a run lasts.
2. **`--inspect` requires `--gdb`** (D1). A live view without a debugger
   is the later viewer panel's question.
3. **`inspect-api` in `make test`** (G4, about +30 s), the browser test
   and the engine-level stop view test local only (G5, G7). *(Changed by
   approver decision 3: `inspect-api` is in the nightly tier until it is
   measured on the baseline host; G5 and G7 stay local only.)*
4. **Three colours and two glyph marks** (D8), as the user asked, instead
   of a fourth colour for "failed earlier".
5. **State reads in breakpoint, watchpoint and step epochs** (D3), in
   runs that are already marked, repeated while the CPU sleeps.
6. **No node filter in this build** (D5): every in-scope node is saved,
   the estimate is printed, and a run whose estimate exceeds 2048 MB is
   refused. If the memory cost matters on long runs, an option to name
   the nets comes later.
7. **`NetSampler::assertions` is not a change to `spec/time-grant.md`**
   (D6, "Normative changes"). Exchange step 5 still calls only
   `on_window`, and the read is invisible to every engine. If the
   approver rules it a spec change, implementation stops and the change
   to the spec gets its own amendment first, as the task requires.
   *(Accepted by approver decision 7: not a spec change. The `bbcore`
   pieces built before the ruling stay, Amendment 1.)*
8. **A committed rails assertion file for E1**
   (`asserts/e1-rails.toml`, D8), read only by the inspector's gates and
   docs, so that the demonstration colours more than one net.

## Approver decisions (2026-12-18)

The human approver accepted this ADR on 2026-12-18 by asking to continue
with its recommendations. The answers below resolve the numbered
"Questions for the approver" above and are binding on the implementation.
Seven take their default as written. Question 3's default changes,
because the step was measured over its budget (Amendment 1, "Budgets").

1. **A token in the path** (D10). Accepted: every route is under the
   per-run token, and a request without it gets a 404 that discloses
   nothing.
2. **`--inspect` requires `--gdb`** (D1). Accepted. A live view without a
   debugger stays the later viewer panel's question.
3. **`make inspect-api` runs in the nightly tier, not in `make test`**
   (G4). The default put it in `make test` at about +30 s. Measured as a
   `make test` step on a warm pool, under the measurement lock, on a
   4-CPU host, it took 31.1, 35.7 and 38.3 s (N = 3, median 35.7 s,
   19 % over its +30 s budget; Amendment 1). AGENTS.md's rule moves a
   gate over its budget to the nightly tier, and the target does not
   move: `make inspect-api` is a step of `NIGHTLY_STEPS` (`make nightly`)
   and a job of `.github/workflows/nightly.yml`. It stays there until it
   is measured on the baseline host (an idle ext4 worktree, under the
   lock). If it is within +30 s there, a later change may return it to
   `make test` with that measurement recorded in AGENTS.md's budget
   table. `make inspect-test` (G5) and `make stop-view-test` (G7) stay
   local only, as the default said, and the `cargo-test` additions (G1,
   G2, G3) stay in `make test`.
4. **Three colours and two glyph marks** (D8). Accepted: green (`in`),
   red (`out`) and grey (none), with `!` for a failure earlier in the
   window and `~` for a `settle` instance before its deadline.
5. **State reads in breakpoint, watchpoint and step epochs** (D3).
   Accepted, in runs that are already marked, repeated while the CPU
   sleeps.
6. **No node filter in this build** (D5). Accepted: every in-scope node
   is saved, the estimate is printed, and a run whose estimate exceeds
   2048 MB is refused.
7. **`NetSampler::assertions` is not a change to `spec/time-grant.md`**
   (D6, "Normative changes"). Accepted: the read-only `bbcore` accessors,
   `NetSampler::assertions` and `Assertions::expectations`, leave
   Exchange step 5 calling only `on_window`, and no `spec/` file
   changes. The `bbcore` pieces that stream C built before the ruling
   stay as they are (Amendment 1).
8. **A committed rails assertion file for E1**
   (`asserts/e1-rails.toml`, D8). Accepted, read only by the inspector's
   gates and docs. As built it holds `3V3-VDD` and `VSYS-VIN`;
   `VSENSE-AIN` comes when its datasheet section is cited (Amendment 1).

## Interfaces

The exact signatures the three implementation streams code against. A
stream may add private items; it changes a public item here only with an
amendment of this ADR. Stream A owns `bb-kicad`, stream B owns
`bb_cpu_renode`, stream C owns `bbcore`'s two additions and the CLI.
Revised after the reviews (review notes 1.2, 1.3, 1.5, 1.7, 1.8, 1.12,
1.13, 1.15, 1.17, 2.1, 2.10, 2.11, 2.13, 2.16): these are the signatures
the streams start from.

### A. The renderer (`importers/kicad`, crate `bb-kicad`)

`src/lib.rs` gains `pub mod geom; pub mod sheet; pub mod check; pub mod
svg;`.

```rust
// src/geom.rs
/// KiCad's internal unit: 1 = 100 nm = 1e-4 mm.
pub type Iu = i64;
pub const IU_PER_MM: Iu = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pt {
    pub x: Iu,
    pub y: Iu,
}

/// An exact decimal millimetre ("43.18", "-2.54", "0") as `Iu`; more than
/// four decimals, an exponent or anything not a decimal is an error.
pub fn parse_mm(s: &str) -> Result<Iu, String>;
/// `Iu` as the shortest exact decimal millimetre ("43.18").
pub fn fmt_mm(v: Iu) -> String;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mirror {
    None,
    X,
    Y,
}

/// A symbol transform (KiCad's TRANSFORM): X = x1 x + y1 y, Y = x2 x + y2 y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Xf {
    pub x1: i8,
    pub y1: i8,
    pub x2: i8,
    pub y2: i8,
}

impl Xf {
    pub const IDENTITY: Xf = Xf { x1: 1, y1: 0, x2: 0, y2: 1 };
    /// The instance's `(at x y angle)` and `(mirror ..)`: rotation first,
    /// then the mirror in sheet space. `angle_deg` is 0, 90, 180 or 270.
    pub fn from_at(angle_deg: i32, mirror: Mirror) -> Result<Xf, String>;
    pub fn apply(&self, p: Pt) -> Pt;
    /// `self` after `inner`.
    pub fn compose(&self, inner: &Xf) -> Xf;
}

/// A library pin's direction (body end from the connection point), in
/// the library's Y-down coordinates after the Y negation: 0 -> (1, 0),
/// 90 -> (0, -1), 180 -> (-1, 0), 270 -> (0, 1).
pub fn pin_dir(angle_deg: i32) -> Result<Pt, String>;
```

```rust
// src/sheet.rs
use crate::geom::{Iu, Pt, Xf};

pub struct Schematic {
    pub root_uuid: String,
    /// One page per sheet instance, in page-number order.
    pub pages: Vec<Page>,
    pub warnings: Vec<String>,
}

pub struct Page {
    /// The instance's page number ("1" for the root).
    pub number: String,
    /// The names path, as the netlist writes it ("/", "/LED ring/").
    pub names: String,
    /// The sheet uuid path without the root, as the netlist's `tstamps`
    /// ("/", "/2b7db82f-.../").
    pub tstamps: String,
    /// The file, relative to the root's directory.
    pub file: String,
    /// The paper size.
    pub paper: (Iu, Iu),
    pub symbols: Vec<Sym>,
    pub wires: Vec<(Pt, Pt)>,
    pub labels: Vec<Label>,
    pub no_connects: Vec<Pt>,
    pub notes: Vec<Note>,
    pub sheets: Vec<SheetBox>,
    /// Top-level rectangles, polylines, circles and arcs (outside any
    /// symbol), in sheet coordinates.
    pub graphics: Vec<Graphic>,
}

/// KiCad's stroke type of a graphic item (`default` reads as `Solid`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dash {
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
}

pub struct Graphic {
    pub shape: Shape,
    pub dash: Dash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    None,
    Global,
    Local,
}

pub struct Sym {
    pub uuid: String,
    pub lib_id: String,
    /// The reference of this instance path ("R40"; "#PWR012" for power).
    pub reference: String,
    pub unit: u32,
    pub unit_count: u32,
    pub power: Power,
    pub value: String,
    pub at: Pt,
    pub xf: Xf,
    /// In sheet coordinates.
    pub shapes: Vec<Shape>,
    pub pins: Vec<Pin>,
    pub fields: Vec<Field>,
}

pub struct Pin {
    pub number: String,
    pub name: String,
    /// The electrical type ("input", "power_in", ...).
    pub etype: String,
    /// The connection point, in sheet coordinates.
    pub at: Pt,
    /// The body end, in sheet coordinates.
    pub root: Pt,
    pub hidden: bool,
    pub show_name: bool,
    pub show_number: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    None,
    Outline,
    Background,
}

pub enum Shape {
    Polyline { pts: Vec<Pt>, fill: Fill },
    Rect { a: Pt, b: Pt, fill: Fill },
    Circle { c: Pt, r: Iu, fill: Fill },
    Arc { start: Pt, mid: Pt, end: Pt },
    Text { at: Pt, text: String, size: Iu },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

pub struct Field {
    pub name: String,
    pub text: String,
    /// The displayed anchor (the file's position).
    pub at: Pt,
    pub size: Iu,
    pub align: HAlign,
    pub vertical: bool,
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelKind {
    Local,
    Global,
}

pub struct Label {
    pub kind: LabelKind,
    pub text: String,
    pub at: Pt,
    pub angle: i32,
    /// A global label's shape ("input", "output", "bidirectional", ...).
    pub shape: Option<String>,
    pub size: Iu,
}

pub struct Note {
    /// One entry per line of the text (split at its newlines).
    pub lines: Vec<String>,
    pub at: Pt,
    pub angle: i32,
    pub size: Iu,
    pub align: HAlign,
    /// `(justify ... top)`; otherwise centred vertically.
    pub valign_top: bool,
    pub bold: bool,
    pub italic: bool,
}

pub struct SheetBox {
    pub name: String,
    pub file: String,
    pub at: Pt,
    pub size: Pt,
    /// The page number of the instance it opens.
    pub page: String,
}

/// Read the hierarchy from its root file. Refuses a cycle, a version the
/// gate refuses, and a missing child file; ignores unknown heads (a
/// warning each).
pub fn read_schematic(root: &std::path::Path) -> Result<Schematic, String>;

/// The same from file texts keyed by the path relative to the root's
/// directory (for tests and fixtures).
pub fn read_schematic_texts(
    files: &std::collections::BTreeMap<String, String>,
    root: &str,
) -> Result<Schematic, String>;
```

```rust
// src/check.rs
use std::collections::BTreeMap;

/// One component as `board.bbm` (or, in `bb-kicad`'s own tests, a
/// netlist) gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartPins {
    /// The names path of its sheet ("/LED ring/").
    pub sheet: String,
    /// Every pin number of the component -> its net (`None`: unconnected).
    pub pins: BTreeMap<String, Option<String>>,
}

/// By reference.
pub type Parts = BTreeMap<String, PartPins>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrossCheck {
    pub components: usize,
    /// Pins of `Parts` (connected or not).
    pub pins: usize,
    pub pins_drawn: usize,
    /// Checks 1-4 of ADR-017 D9, one line each, in a stable order.
    pub problems: Vec<String>,
}

impl CrossCheck {
    /// No problem: the board is drawn, otherwise shown as a table.
    pub fn drawable(&self) -> bool;
}

pub fn cross_check(s: &crate::sheet::Schematic, parts: &Parts) -> CrossCheck;
```

```rust
// src/svg.rs
/// What to put on the drawing: the board's parts with their pins' board
/// nets (from `board.bbm`).
pub struct Annot<'a> {
    pub board: &'a str,
    pub parts: &'a crate::check::Parts,
}

pub struct SvgOpts {
    /// Write the empty value slots (`<text class="pv">`).
    pub value_slots: bool,
}

/// The pin element's id: `p-<board>-<ref>-<pin>`, each component escaped
/// (`[A-Za-z0-9.]` kept, every other byte as `_XX`, D9).
pub fn pin_id(board: &str, reference: &str, pin: &str) -> String;

/// One page as a complete SVG document (deterministic bytes).
pub fn render_page(page: &crate::sheet::Page, annot: &Annot<'_>, opts: &SvgOpts) -> String;
```

### B. The stop view and the grant mirror (`engines/cpu-renode`, crate `bb_cpu_renode`)

`gdb.rs` exports `StopView`, `StopPhase`, `HaltView`, `HaltReason`,
`WatchKind` and `SharedStopView` exactly as in D3, and:

```rust
impl GdbProxy {
    /// The stop view (ADR-017 D3); `None` unless started with `inspect`.
    pub fn stop_view(&self) -> Option<SharedStopView>;
    /// Internal (the engine's `run_to`): `from_ns` is new.
    pub fn before_run_for(&self, from_ns: u64, g_ns: u64) -> Result<(), String>;
}

// Pure functions, unit-tested (private to the crate is fine):
/// The reason of a `T` packet; `HaltReason::Other` for one it cannot parse.
fn parse_halt_reason(t_packet: &[u8]) -> HaltReason;
/// r15 from a `g` reply or a `p f` reply (after `unrle`).
fn parse_pc_g(reply: &[u8]) -> Option<u32>;
fn parse_pc_p(reply: &[u8]) -> Option<u32>;
/// The r15 a debugger writes: a `P f=<v>` packet, or word 15 of `G <regs>`.
fn parse_pc_write(packet: &[u8]) -> Option<u32>;
```

`GdbProxy::start` gains a parameter `inspect: bool` (its only caller is
the engine).

`lib.rs`:

```rust
pub struct RenodeConfig {
    // ...every existing field...
    /// ADR-017: publish the stop view (with `gdb`) and the grant mirror.
    /// Every constructor sets it to `false`.
    pub inspect: bool,
}

/// ADR-017 D4, exactly as written there.
#[derive(Clone, Debug, Default)]
pub struct CpuInspect {
    pub seq: u64,
    pub grant_ns: Option<(u64, u64)>,
    pub start_levels: Vec<bbcore::Level>,
    pub start_pwm_owned: Vec<bool>,
    pub events: Vec<protocol::GpioEvent>,
}

/// A GPIO change the kernel has not been given yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingEdge {
    /// The GPIO descriptor (the index into `RenodeEngine::pin_names`).
    pub pin: usize,
    pub t: bbcore::Time,
    pub level: bbcore::Level,
}

/// The pending changes of `v`, converted as `advance_inner` will convert
/// them (ADR-017 D4): `lattice_edge_time`, then `arbitrate` per pin from
/// `start_levels` and `start_pwm_owned`. `t` equals the later `pin_edge`
/// record's time.
pub fn pending_edges(v: &CpuInspect, quantum_ns: u64) -> Vec<PendingEdge>;

impl RenodeEngine {
    /// With `inspect` and `gdb`: the proxy's stop view.
    pub fn gdb_stop_view(&self) -> Option<gdb::SharedStopView>;
    /// With `inspect`: the grant mirror.
    pub fn cpu_inspect(&self) -> Option<std::sync::Arc<std::sync::Mutex<CpuInspect>>>;
    /// The engine-side pin names, by GPIO descriptor.
    pub fn pin_names(&self) -> Vec<String>;
    /// The lattice cell (`--renode-quantum`) in ns.
    pub fn quantum_ns(&self) -> u64;
}
```

`protocol.rs`: `GpioEvent` derives `Clone`, and

```rust
impl Client {
    /// Mirror every GPIO event received into `m` too (ADR-017 D4); the
    /// only push is in `server_request`, and `restore_events` does not
    /// push.
    pub fn set_mirror(&mut self, m: Option<std::sync::Arc<std::sync::Mutex<crate::CpuInspect>>>);
    /// The events received and not yet taken (`take_events`), in order.
    pub fn buffered_events(&self) -> &[GpioEvent];
}
```

### C. The analog engine (`engines/analog-ngspice`)

No new API (D5). The CLI uses what exists:

```rust
pub struct NgspiceConfig {
    // ...
    pub outputs: Vec<OutputBinding>,
    // ...
}
pub struct OutputBinding {
    /// Engine-side pin name: "#inspect:<node>" for the inspector.
    pub pin: String,
    /// Circuit node name.
    pub node: String,
}
```

### D. The kernel (`bbcore`)

```rust
// src/probe.rs, in `trait NetSampler` (D6):
/// The run's assertion evaluator, for an observer that is not an output
/// (the board inspector, ADR-017 D6); a pure read. Default: `None`.
fn assertions(&self) -> Option<&crate::assert::Assertions> {
    None
}

// src/scheduler.rs: `WindowSampler` gains
//     assertions: Option<&'a Assertions>,
// set from `self.assertions.as_ref()` in step 5, and implements the method.
// `Probe` is unchanged.
```

```rust
// src/assert.rs (D8)
/// One assertion at an instant, for an observer: a pure read of the
/// evaluator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expectation {
    pub name: String,
    /// `Kind::name()`.
    pub kind: &'static str,
    /// The quantity's nets (`range`, `settle`, analog `at`).
    pub signal: Option<Signal>,
    pub state: ExpectState,
    /// `range`: the quantity at `t` (µV).
    pub value_uv: Option<i64>,
    /// `range`: the window's extremes so far `(µV, t)`.
    pub lo: Option<(i64, Time)>,
    pub hi: Option<(i64, Time)>,
    /// `range`: the window has already failed; `settle`: the open
    /// instance is past its deadline and its last entry into the band is
    /// missing or after the deadline.
    pub failed_so_far: bool,
    /// `settle`: the open instance's absolute band (µV).
    pub band_uv: Option<(Option<i64>, Option<i64>)>,
    /// `at`: the last instance `(value, t, held)`.
    pub last: Option<(i64, Time, bool)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpectState {
    /// The window is not open at `t`, or its `while` level does not hold.
    Inactive { why: String },
    In,
    Out,
    /// A `settle` instance before its deadline.
    Settling { deadline: Time },
    /// `at`: instants only.
    Instants,
    /// `edge_timing`, `count`, `frequency`, `log`, `event`.
    Records,
    NotEvaluable { why: String },
    /// The window closed; its record's verdict.
    Decided(AssertOutcome),
}

impl Assertions {
    /// Every assertion's state at `t` (the end of the last window), with
    /// the kernel's net values at `t`. In spec order.
    pub fn expectations(&self, t: Time, nets: &NetValues) -> Vec<Expectation>;
}
```

`AssertOutcome` already derives `Eq` (`bbcore/src/event.rs:122`).

### E. The CLI-side assembly (`cli/src/inspect/`)

```rust
// mod.rs
pub struct Prepared {
    pub map: InspectMap,
    /// The analog outputs of D5, in node order.
    pub outputs: Vec<bb_analog_ngspice::OutputBinding>,
    /// `board.json`, canonical.
    pub board_json: String,
    /// Route ("sheet/main/5.svg") -> SVG.
    pub sheets: std::collections::BTreeMap<String, String>,
    /// Empty when the image has no usable `.symtab`.
    pub symbols: crate::image::Symbols,
    /// The estimate of D5, in MB (printed at startup).
    pub save_mb: u64,
}

/// What `prepare` reads. `run` builds it from its `FrontEnd` before
/// `fe.asserts` is moved out (at 3be30cf `cli/src/main.rs:1129`).
pub struct Inputs<'a> {
    /// `prepare` reads the project's `board.bbm` from here (current:
    /// `bb run` has already refused a stale one).
    pub project_dir: &'a std::path::Path,
    /// The CPU target's reference (`main:U10`).
    pub target: &'a str,
    pub scope: &'a crate::elab::InspectScope,
    pub asserts: &'a [bbcore::assert::Spec],
    /// `(kernel net, SPICE node)` of the analog nets the assertions read.
    pub assert_nodes: &'a [(String, String)],
    pub binds: &'a [crate::devices::Bind],
    /// The run's ELF image; a symbol problem gives no symbol, never an
    /// error.
    pub image: &'a std::path::Path,
    /// `--for` and the lattice cell, for the memory estimate of D5.
    pub duration: bbcore::Time,
    pub quantum: bbcore::Time,
}

/// The bound of D1 on the estimate of D5.
pub const INSPECT_SAVE_MAX_MB: u64 = 2048;

/// After elaboration, before any engine starts. Errors only for what
/// fails the run (a bad option, the memory bound); a schematic problem
/// gives a table.
pub fn prepare(i: &Inputs<'_>) -> Result<Prepared, String>;

pub struct Sources {
    pub stop: Option<bb_cpu_renode::gdb::SharedStopView>,
    pub cpu: Option<std::sync::Arc<std::sync::Mutex<bb_cpu_renode::CpuInspect>>>,
    pub pin_names: Vec<String>,
    pub quantum_ns: u64,
    pub gdb: Option<std::sync::Arc<std::sync::Mutex<bb_cpu_renode::gdb::GdbStatus>>>,
}

/// Stops its server in `shutdown`, and in `Drop` if `shutdown` was not
/// called (D1, D10).
pub struct Inspector { /* the server and the kernel cell */ }

impl Prepared {
    /// Bind 127.0.0.1:<port>, draw the token, start the server.
    pub fn start(self, port: u16, src: Sources) -> Result<Inspector, String>;
}

impl Inspector {
    /// "http://127.0.0.1:<port>/<token>/".
    pub fn url(&self) -> String;
    /// The probe to pass to `Scheduler::run`, last.
    pub fn probe(&self) -> probe::InspectProbe;
    /// Stop the server; the number of requests answered.
    pub fn shutdown(self) -> u64;
}

// map.rs
pub struct InspectMap {
    pub boards: Vec<MapBoard>,
    /// By board net (display name).
    pub nets: std::collections::BTreeMap<String, MapNet>,
    /// By (board, reference, pin number).
    pub pins: std::collections::BTreeMap<(String, String, String), MapPin>,
    pub parts: Vec<MapPart>,
    /// The kernel nets the probe copies, sorted.
    pub kernel_nets: Vec<String>,
    /// A package-limit assertion's name -> (board, reference, pin).
    pub limit_pins: std::collections::BTreeMap<String, (String, String, String)>,
}
pub enum NetScope {
    Analog,
    DigitalOnly,
    OutOfScope,
    Unconnected,
    Ground,
}
pub struct MapBoard {
    pub name: String,
    /// The board's ground net (display name).
    pub ground: String,
    /// The root `.kicad_sch` (D9), if one was found.
    pub root: Option<std::path::PathBuf>,
    /// The board's parts from `board.bbm`, for the drawing and the
    /// cross-check.
    pub parts: bb_kicad::check::Parts,
}
pub struct MapNet {
    pub board: String,
    pub scope: NetScope,
    /// The lower-case deck node.
    pub node: Option<String>,
    /// The kernel net whose value the net shows (`#inspect:<node>`, or a
    /// digital-only net's driver).
    pub kernel: Option<String>,
    pub why: Option<String>,
}
pub struct MapPin {
    pub name: String,
    pub net: Option<String>,
    /// An MCU or device pin's own kernel net (`U10.P1.04`).
    pub kernel: Option<String>,
    /// Its output enable's kernel net (`U10.P0.06#oe`), when bound.
    pub oe: Option<String>,
    /// The node a bench open fault moved it onto (`bb_fault0`); its value
    /// is then `#inspect:<that node>`, never its net's (D5).
    pub fault_node: Option<String>,
}
pub struct MapPart {
    pub board: String,
    pub reference: String,
    /// "analog", "out_of_scope", "not_simulated", "cpu" or "device".
    pub status: String,
    pub why: Option<String>,
}

// probe.rs
#[derive(Clone, Debug, Default)]
pub struct KernelView {
    pub gen: u64,
    pub prev: bbcore::Time,
    /// `t_a`.
    pub now: bbcore::Time,
    /// By `InspectMap::kernel_nets`.
    pub values: Vec<Option<bbcore::PinSignal>>,
    pub expect: Vec<bbcore::assert::Expectation>,
    pub ended: bool,
    /// Internal problems the probe met (D6); it never returns an error.
    pub problems: Vec<String>,
}
pub struct InspectProbe { /* the cell and the net index */ }
impl bbcore::Probe for InspectProbe { /* D6 */ }

// snapshot.rs
/// Copies of the three cells from one read (D10).
pub struct Cells {
    pub k: KernelView,
    pub stop: Option<bb_cpu_renode::gdb::StopView>,
    pub cpu: Option<bb_cpu_renode::CpuInspect>,
    /// The second pass found the three counters unchanged.
    pub consistent: bool,
}

/// The seqlock-style read of D10 (at most 5 attempts).
pub fn read_cells(
    k: &std::sync::Mutex<KernelView>,
    stop: Option<&std::sync::Mutex<bb_cpu_renode::gdb::StopView>>,
    cpu: Option<&std::sync::Mutex<bb_cpu_renode::CpuInspect>>,
) -> Cells;

/// `X-Bb-Version` of `c`: `<kernel gen>.<stop seq>.<cpu seq>`.
pub fn version(c: &Cells) -> String;

/// `snapshot.json` (D11) from one read; pure. `settled` is false unless
/// `c.consistent` and D7's other conditions hold.
pub fn snapshot(
    map: &InspectMap,
    c: &Cells,
    pin_names: &[String],
    quantum_ns: u64,
    debug_mark: Option<&str>,
    symbols: &crate::image::Symbols,
) -> bbcore::cjson::Json;

// server.rs
pub enum Route {
    Page,
    Script,
    Style,
    Board,
    /// "main/5" for `sheet/main/5.svg`.
    Sheet(String),
    Snapshot { since: Option<String>, wait_ms: u64 },
}
/// 400, 404, 405, 421, 431 and 503 (D10).
pub enum Reject {
    BadRequest,
    NotFound,
    MethodNotAllowed,
    WrongHost,
    TooLarge,
    Busy,
}
/// Parse one request head against the token; pure. The `Host` check is
/// on the host name only (D10). The `bool` is true for `HEAD`. (`Busy` is
/// decided by the accept thread, not here.)
pub fn route(head: &[u8], token: &str) -> Result<(Route, bool), Reject>;

// cli/src/image.rs
#[derive(Clone, Debug, Default)]
pub struct Symbols { /* (address, name, size), sorted */ }
/// An `Err` is reported as a warning by `prepare`, which then uses
/// `Symbols::default()` (no symbol).
pub fn elf_symbols(elf: &[u8]) -> Result<Symbols, String>;
impl Symbols {
    /// "name" or "name+0x<offset>"; `None` outside every function.
    pub fn describe(&self, pc: u32) -> Option<String>;
}
```

`RunPlan` (`cli/src/elab.rs`) gains `pub inspect_scope: InspectScope`,
filled on every project run and read only by `inspect::prepare`; `run`'s
`FrontEnd` carries it as `Option<InspectScope>` (`None` for a board
file). Its builder is infallible: no `?` and no panic path, only inserts
of data the elaborator already holds.

```rust
#[derive(Clone, Debug, Default)]
pub struct InspectScope {
    /// Board net (display name) -> its lower-case deck node, for every net
    /// in the analog scope (`nodes_used`), node `0` included.
    pub nodes: std::collections::BTreeMap<String, String>,
    /// Digital-only net (ADR-014 D4) -> its driver's kernel net.
    pub digital_only: std::collections::BTreeMap<String, String>,
    /// Board net -> why it has no deck node.
    pub out_of_scope: std::collections::BTreeMap<String, String>,
    /// Package-limit assertion name -> (board, reference, pin number),
    /// recorded where the assertion is generated (`elab.rs:3699`).
    pub limit_pins: std::collections::BTreeMap<String, (String, String, String)>,
    /// (board, reference, pin number) -> the node a bench open fault moved
    /// the pin onto (`bb_fault<k>`), recorded where `opened` is built
    /// (`elab.rs:1206-1248`).
    pub opened: std::collections::BTreeMap<(String, String, String), String>,
}
```

### F. The JSON resources

Every field is present in every object (a missing value is `null`);
times are fs, voltages µV, as integers; arrays are sorted by their first
key.

**`board.json`**, `schema: "bb-inspect-board/0"`:

| Field | Type |
| --- | --- |
| `schema` | `"bb-inspect-board/0"` |
| `boards[]` | `{board, ground, drawn: bool, problems: [str], warnings: [str], pages: [{page, names, file, svg, w_iu, h_iu}]}`; `svg` is the route `sheet/<board>/<page>.svg`; `warnings` includes a symbol problem of the image (D11). Amendment 1: `pages[]` gains `sheet`, the page's key (its position, from 0), and `svg` is `sheet/<board>/<sheet>.svg` |
| `nets[]` | `{net, board, scope: "analog"\|"digital_only"\|"out_of_scope"\|"unconnected"\|"ground", node: str\|null, kernel: str\|null, why: str\|null}` |
| `pins[]` | `{id, board, ref, pin, name, net: str\|null, kernel: str\|null, oe: str\|null, page: str\|null, hidden: bool, fault: str\|null}`; `fault` is the node a bench open fault moved the pin onto (D5). Amendment 1: and `sheet: str\|null`, the key of the page that draws it |
| `parts[]` | `{board, ref, status: "analog"\|"out_of_scope"\|"not_simulated"\|"cpu"\|"device", why: str\|null}` |
| `expect[]` | `{name, kind, nets: [str], ref_nets: [str], pin_id: str\|null, min: int\|null, max: int\|null, unit: "uv"\|"fs"\|"count", window: str, msg: str\|null}` (Amendment 1: `nets` and `ref_nets` are board nets for every kind, and `kernel_nets: [str]` is added); a package limit is the one with a `pin_id` (its name starts with `limit:`). The run's specs do not record whether an assertion came from the bench or a file, so there is no `source` |
| `cpu` | `{target, image, arch: "cortex-m"}`; `image` is a file name, never a path |

**`snapshot.json`**, `schema: "bb-inspect/0"`:

| Field | Type |
| --- | --- |
| `schema` | `"bb-inspect/0"` |
| `state` | `"starting"\|"waiting"\|"running"\|"stepping"\|"halted"\|"ended"` |
| `settled` | bool (D7): a consistent read, `halted` or `waiting`, `t_h` known, not asleep, `grant.from == t_a <= t_h < grant.to`, the open `RUN_FOR` inside the grant |
| `kernel` | `{gen, t_fs, prev_fs}` |
| `cpu` | `{target, debugger: bool, debug_mark: str\|null, grant: {from_fs, to_fs}\|null, run_for: {from_fs, to_fs}\|null, halt: {...}\|null, pending: [{kernel, pin, level, t_fs}]}`; `pending[].t_fs` is the converted time, equal to the later `pin_edge` record's (D4) |
| `cpu.halt` | `{epoch, reason: "reset"\|"attach"\|"interrupt"\|"breakpoint"\|"watchpoint"\|"step"\|"other", kind: "sw"\|"hw"\|"write"\|"read"\|"access"\|null, addr: int\|null, stop: str\|null, t_fs: int\|null, asleep: bool\|null, pc: int\|null, symbol: str\|null}`; `stop` is the `T` packet's text |
| `lag_fs` | int or null |
| `nets[]` | `{net, uv: int\|null, level: 0\|1\|null, edge_fs: int\|null}`: every board net with a value at `t_a` |
| `kernel_nets[]` | `{kernel, uv: int\|null, level: 0\|1\|null, edge_fs: int\|null}`: MCU and device pin nets with their `#oe` nets, ADC nets |
| `pin_values[]` | `{id, uv: int\|null, why: str}`: pins whose value is not their net's (a bench open fault, D5; `why` "bench fault: open") |
| `status[]` | `{net, status: "in"\|"out"\|"none", marks: ["failed_earlier"\|"settling"], by: [str]}`: every net with an applying expectation or a mark |
| `pin_status[]` | `{id, status, marks, by}`: only pins with an expectation of their own (package limits) |
| `expect[]` | `{name, state: "inactive"\|"in"\|"out"\|"settling"\|"instants"\|"records"\|"not_evaluable"\|"decided", verdict: "pass"\|"fail"\|"not_evaluable"\|null, value_uv, lo: {uv, t_fs}\|null, hi: {uv, t_fs}\|null, failed_so_far: bool, band: {min_uv, max_uv}\|null, last: {value, t_fs, held}\|null, deadline_fs: int\|null, why: str\|null}` |
| `problems` | `[str]`: the probe's internal problems (D6), usually empty |

A net or pin absent from `status` and `pin_status` has the status
`none`. A pin listed in `pin_values` takes no status from its net.

## Review notes

Two critics reviewed the first draft on 2026-12-18. Each issue was
checked against the code at 3be30cf, the Renode 1.17.0 source (tag
v1.17.0, renode-infrastructure 066a7f1), KiCad 9's `sch_painter.cpp` and
the measured traces before it was applied. Notes 1.x are the first
review's (passivity and the CPU side), notes 2.x the second's
(buildability). None was rejected outright. Three were applied in a
different form than proposed or only in part (1.4, 2.1, 2.3), each with
its reason.

**First review.**

- **1.1 A CPU asleep in WFI is not frozen** (major). Applied. Confirmed:
  `gdb.rs:41-45` says an asleep CPU lets time flow, R1 retries on
  `halted` (`gdb.rs:1236-1238`), and the draft set `t_ns` from any info
  reply and from the `RUN_FOR` start after an end park. The info reply
  now sets `t_ns` only under R1's own park predicate (`may_resume`);
  asleep, it sets `asleep` and reads again after 2 ms; after an end park
  the next `RUN_FOR` sends an info read instead of assuming its start;
  `settled` requires the CPU not asleep (D3, D7). G1 replays a step into
  WFI, and G7 steps over the spike's `wfi`.
- **1.2 Exchange step 5 is normative** (major). Applied as proposed: the
  inspector reads the evaluator through `NetSampler::assertions` on the
  sampler `on_window` already receives, so step 5 still calls only
  `on_window` ("Normative changes", D6). The ruling is question 7, which
  must be answered before stream C starts; if the approver rules it a
  spec change, implementation stops, as the task requires. Only stream
  C's `bbcore` change waits for the ruling.
- **1.3 Torn reads of the three cells** (major). Applied: a seqlock-style
  read with a second pass over the three counters, at most 5 attempts,
  then `settled` false; `settled` also requires `grant.from == t_a <= t_h
  < grant.to` and the open `RUN_FOR` inside the grant; the long-poll
  version comes from the accepted read (D7, D10; `snapshot::read_cells`
  in Interfaces E). A unit test feeds mismatched cells.
- **1.4 The reset halt when GDB attaches before the first `RUN_FOR`**
  (major). Applied, in a simpler form: at the first `RUN_FOR`, when no
  automatic continue is due, the `Reset` halt begins at once, in phase
  `halted` if a debugger is attached (the critic proposed waiting for the
  answer to `?`). No resume has been forwarded and a CPU in single-step
  mode executes nothing without one, so the halt is a fact at that
  point. The general fallback in `settled` was applied as proposed.
  Confirmed: `main.rs:1758-1777` prints the GDB line before ngspice
  starts, and in the E1 trace the accept came 86 ms after the first
  `RUN_FOR`.
- **1.5 A pin a bench open fault moved** (major). Applied: such a pin
  shows its own node's value (an added `#inspect:` output), with the
  reason "bench fault: open" and no net status (D5, D8, D11;
  `InspectScope::opened`, `MapPin::fault_node`, `pins[].fault`,
  `pin_values[]`). Confirmed at `elab.rs:1206-1248` and 1307. A unit test
  maps `examples/bench`'s `stimulus.toml`, whose fault opens C1.1.
- **1.6 Attach halts are rarely at the grant's start on E1** (major).
  Applied: D7 states where each kind of halt parks, and G5 now requires
  `grant.from == t_a <= t_h < grant.to` and `lag_fs == t_h - t_a`, with
  the pending list equal to the reference's CPU edges in `(t_a, t_h]`.
  Which case occurred is reported, not gated.
- **1.7 PWM arbitration** (minor; also 2.15). Applied by reusing the
  engine's own `arbitrate` from the grant start's levels and PWM
  ownership (`CpuInspect::start_pwm_owned`), which also drops two changes
  that cancel at one instant (D4). A pin whose ownership changes inside
  the grant is a stated limit of the pending list.
- **1.8 Events that arrive between grants** (minor). Applied: the mirror
  is seeded with the carried events and `Client::buffered_events()`;
  `set_mirror` follows `Client::reverse` at once in a reconnect, and
  `restore_events` does not push (D4). A unit test seeds a buffered
  brown-out event.
- **1.9 One timer for two purposes** (minor). Applied: `info_at` is the
  info read's own timer, `step_in_flight` a flag, and a stale info reply
  does nothing but re-arm `info_at` (D3). A unit test checks that no R1
  read and no resume follow an info reply or timeout.
- **1.10 Two exact checks were not exact** (minor). Applied: LSW-3's
  value is compared within 1 µV (the evaluator rounds the difference,
  `nets.csv` each net), and the pending list against the CPU engine's
  `pin_edge` records only (G4).
- **1.11 The info read in marked runs was checked only on the spike**
  (minor). Applied: G4's B0 runs B's session without `--inspect`, and
  every file of `--out` must be byte-identical; "all pass" is replaced by
  B's `assert` records equalling B0's.
- **1.12 New code that could fail a good run** (minor). Applied: the
  probe never returns an error or panics and records problems in its
  cell; the scope builder is infallible; a symbol problem gives no
  symbol; `Inspector` shuts down in `Drop` too (D1, D6, D11).
- **1.13 Unbounded memory** (minor). Applied with a bound: the estimate
  is printed and a run over 2048 MB is refused; the node filter stays
  out of this build (D1, D5, question 6).
- **1.14 The mirror check at the breakpoint was vacuous** (minor).
  Applied: G7 adds a stop after the handler's store to `GPIOA_BSRR` and
  requires exactly that event. G7 is local now (note 2.4).
- **1.15 A stale PC after a register write, and unparsed stops** (minor).
  Applied: a `P f=` or `G` write sets the PC when Renode answers `OK`;
  an unparsed `T` is `HaltReason::Other`, with the packet's text in the
  view (D3, Interfaces B).
- **1.16 Which time a pending edge shows** (minor). Applied: the
  converted time, equal to the later `pin_edge` record; the raw stamp is
  not served (D4).
- **1.17 A tristated MCU pin** (minor). Applied: the `#oe` kernel nets
  are in the probe's list, and a pin with `oe` 0 is labelled `Hi-Z` (D4,
  D12).
- **1.18 The pipelining argument needed its source** (minor). Applied
  after reading the source: `GdbStub.cs` 119-218 and 328-390 and
  `MonitorCommand.cs` 25-44 at v1.17.0 (D3). G7 runs `info registers`,
  `bt` and `x/32x $sp` at each stop and requires GDB's transcript to be
  byte-identical with the inspector off.
- **1.19 The held-drive branch** (minor; also 2.9). Applied: the mirror
  push is only in `server_request`, which both receive loops call; the
  refusal with the held drive comes through `--gdb`, with a unit test
  after the merge; line citations are re-anchored by function name after
  `p2/held` merges (D3, plan "Integration"). *(Done at the merge,
  Amendment 2.)*

**Second review.**

- **2.1 No `.net` file on the `kicad =` route** (major). Applied, with
  one change: confirmed at `importers/kicad/src/cli.rs:113-159`, so
  `sheetmap.rs` is gone and the cross-check runs against `Parts` from
  `board.bbm` (`check.rs`). `Parts` is keyed by reference, not by names
  path and reference as proposed, because a unit of a multi-unit part may
  sit on another sheet; check 1 then asks for at least one unit on the
  component's own sheet. What the reference key gives up against uuids
  is stated in D9.
- **2.2 The value slot's geometry** (major). Applied: confirmed in KiCad
  9's `sch_painter.cpp` 903-931 (text across the pin, only on long pins).
  The slot is parallel to its pin at 1.0 mm with a halo, a label is at
  most 6 characters, the long form is in the tooltip, an empty slot
  replaces "-", and G5 checks that no two slots overlap (D9, D12).
- **2.3 Almost every pin grey on E1** (major). Applied in part: a
  committed `asserts/e1-rails.toml` with `+3V3`, `VSYS` and
  `VSYS_SENSE`, each limit with its source (D8). Not applied: the
  proposed VLED and LED_DIN_R assertions while LED_PWR_EN is high. VLED's
  turn-on ramp after LED_PWR_EN rises lies inside such a window, so a
  VLED minimum would fail by design on the correct-order run; LED_DIN is
  already coloured by LSW-3 and VLED by LSW-2 at the second stop; and no
  rule with a source bounds LED_DIN_R apart from LSW-3's.
- **2.4 A Renode and GDB test in `cargo-test`** (major). Applied:
  `stop_view.rs` is `#[ignore]` and runs as `make stop-view-test`, local
  (G7); G1 gains a synthetic replay of GDB's step-over, which no measured
  trace contains.
- **2.5 B's probes were refused** (major). Applied: confirmed at
  `bb.toml:80-81` and `elab.rs:3191-3193`; B, B0 and R probe the 53 nets
  of the bench's `[analog] nets` that are not ground and not the
  project's own probes (G4).
- **2.6 The replay traces lived in a scratch directory** (minor).
  Applied: trimmed excerpts are committed under
  `engines/cpu-renode/tests/fixtures/gdb/` and owned by stream B.
- **2.7 `bb-cli` is a binary crate** (minor). Applied: confirmed in
  `cli/Cargo.toml`; the SVG equality test is a unit test in
  `cli/src/inspect/schematic.rs`, and `cli/tests/inspect.rs` is dropped.
- **2.8 The scheduler test needs the mocks** (minor). Applied:
  `bbcore/tests/scheduler.rs` joins stream C's files.
- **2.9 The held-drive track** (minor). See 1.19.
- **2.10 Top-level graphics and multi-line notes** (minor). Applied:
  confirmed (5, 5, 7, 7, 8, 6 and 6 top-level rectangles; notes with
  newlines, left and top justified, bold and italic). `Page::graphics`,
  `Graphic`, `Dash`, and `Note`'s lines, alignment and style
  (Interfaces A).
- **2.11 An expectation's source, and when `prepare` runs** (minor).
  Applied: `source` is dropped from `board.json` (a package limit is
  recognisable by its `pin_id`), and `prepare` takes an `Inputs` struct
  that `run` builds before it moves the assertion specs (Interfaces E).
- **2.12 Scope for a first version** (minor). Applied:
  `make schematic-orient-erc` is cut (no `kicad-cli` on this host; the
  fixture stays, and KiCad's confirmation of the mirror rule is an open
  point, G3), and so are the search box and the cross-sheet
  highlighting. The click highlight goes too, since the keep list did not
  name it, and with it the net attributes on labels and power symbols
  (D9, D12, D13).
- **2.13 The `Host` port and 503s** (minor). Applied: only the host name
  is checked, the page retries a 503, and the WSL2 instructions are
  written only after the forwarding is checked on the WSL2 host (D10,
  Docs).
- **2.14 A settle instance that entered its band late** (minor).
  Applied: `failed_so_far` when the last entry is missing or after the
  deadline, the verdict's own rule (`settle_outcome`,
  `assert.rs:1330-1351`). The `ended` field the critic also named is
  never set on an open instance (an ended one moves to the settled list,
  `assert.rs:1168`), so it is not part of the rule.
- **2.15 PWM arbitration** (minor). See 1.7.
- **2.16 Colliding pin ids** (minor). Applied: `-` and `_` are escaped
  inside id components, and G1 has the colliding pair (D9).

## Amendments

### Amendment 1: the implementation's departures, and question 7 (2026-12-18)

The implementation departs from the text above in the points below, after
a review of the uncommitted change. No `spec/` file, no protocol message,
no record and no output file changes. The SVGs, and so
`tests/golden/schematic/`, do not change.

**Question 7, and the `bbcore` pieces built before its ruling.** The text
says that question 7 must be answered before stream C changes `bbcore`.
Stream C built the four pieces before the ruling, under default 7: the
defaulted `NetSampler::assertions` (`bbcore/src/probe.rs`), the field
`WindowSampler.assertions` (`bbcore/src/scheduler.rs`), and
`Assertions::expectations` with `Expectation` and `ExpectState`, and the
private `State.verdict` (`bbcore/src/assert.rs`). They are what D6 and D8
describe: step 5 still calls only `on_window`, the evaluator is borrowed
immutably after the exchange's records are written, `expectations` is a
pure read, `verdict` is read only by it, and `bbcore/tests/scheduler.rs`
shows the records, `nets.csv` and `nets.vcd` byte-identical with and
without an observer. This amendment first said that the change would not
merge until the approver ruled, with two outcomes:

- if the approver rules that the read is not a change to
  `spec/time-grant.md`, the ruling is recorded here and nothing else
  changes;
- if the approver rules that it is one, the amendment of
  `spec/time-grant.md` and its ADR come first. Until then the four pieces
  are reverted: `cli/src/inspect/expect.rs` then reads no expectation, the
  probe records `expect::NOT_READABLE` as a problem, and no net or pin is
  coloured. The colour checks of G4 and G5 cannot pass without the
  evaluator, so they would wait for the spec change with it; no other
  part of the inspector depends on the four pieces.

**The ruling (approver decision 7, 2026-12-18).** The read is not a
change to `spec/time-grant.md`, the first outcome above. The ruling is
recorded here and nothing else changes: the four `bbcore` pieces stay as
built, no `spec/` file changes, and the colours come from the run's own
evaluator, as D6 and D8 describe. The second outcome does not apply.

**Sheets are routed by their position (D9, D10, D11; Interfaces E and
F).** KiCad's page number is free text: it can be missing (the reader
warns and uses the empty string), repeated by two sheet instances, or
contain characters that are not a plain route name. Routed by it, a sheet
could be advertised and never served, or one SVG could replace another.
Now:

- each page has a key, its position in page order from 0, in decimal;
  `sheet/<board>/<key>.svg` serves it, and `Prepared::sheets` and
  `State::sheets` are keyed by `<board>/<key>`;
- `boards[].pages[]` gains `sheet` (the key) before `page`, which stays
  KiCad's page number and is shown only; `svg` is the route by the key;
- `pins[]` gains `sheet` (the key of the page that draws the pin, or
  `null`) beside `page`;
- a missing or repeated page number is a line of `boards[].warnings`
  that names the sheets; the sheets are still drawn and served;
- a drawing's sheet links still carry KiCad's page number (the SVG is
  unchanged). The page follows a link when exactly one page of the board
  carries that number and says why otherwise. A sheet that does not load
  is shown as a message with the reason (the HTTP status, a parse error),
  never as silence.

`inspect::schematic::tests::free_text_page_numbers_route_by_position`
renumbers E1's main board (a repeated number, a missing one, and one with
spaces, `?` and `#`) and requires seven pages, seven distinct SVGs under
seven keys, and the two warnings.

**`expect[].nets` are board nets for every kind (D11, Interfaces F).** A
digital reference was written as its raw kernel net (`U10.P1.04`), so the
page, which matches `nets` against a pin's board net, never listed LSW-2
or FW-6.4 on the pins of `LED_PWR_EN`, and the field's meaning depended
on the kind. Now `nets` and `ref_nets` hold board nets only: an analog
kernel net's by its deck node, as before, and a digital one's by the
pins bound to it (an MCU or device pin's own net, or the net of the pin
whose `#oe` it is) and the digital-only nets it drives
(`InspectMap::digital_nets`). A kernel net that reaches no board net adds
none. A new field `kernel_nets: [str]` lists the kernel nets the
assertion reads, as the run names them. `expect[]` is then
`{name, kind, nets, ref_nets, kernel_nets, pin_id, min, max, unit,
window, msg}`. `inspect::map::tests::expect_nets_are_board_nets` checks
all six assertions of `asserts/e1.toml` on E1 cold.

**The long-poll's wait reads three counters (D10).** It read the whole
snapshot (`read_cells`, a clone of each cell) every 20 ms to compute the
version. It now copies the kernel view's `gen` and the two `seq` counters
under their locks, without a clone (`snapshot::version_now`); the full
read runs once the version differs or the wait ends, and the reply's
version still comes from that read. This shortens the time a waiting
handler holds the CPU mirror's lock, which the kernel thread takes for
every GPIO event (wall time only; no result depends on it).

**The ELF symbol reader checks every offset (D11).** Offsets taken from
the file were added without a check, so a section header table within 4
bytes of `u64::MAX` panicked a debug build in `prepare`, before any engine
started. Every such addition is now checked and an overflow is an error,
which `prepare` turns into a warning and no symbol, as D11 requires.
`image::tests::symbols_with_offsets_near_the_top` covers it.

**Interfaces changed during the implementation, recorded here.**

- `InspectScope::parts: BTreeMap<(board, reference), (status, why)>`,
  filled by the elaborator: `("analog", None)` for an instance in the
  deck, `("out_of_scope", Some(reason))` for one it left out. `MapPart`'s
  status needs the elaborator's own decision (a bench exclusion, no view
  at the rung), which `board.bbm` does not give.
- `Expect::ClientRegs(id, RegRead, epoch)` carries the halt epoch in
  which the debugger read or wrote r15, and the reply sets the PC only if
  the stop view is still halted in that epoch, so a reply that arrives
  after a resume never sets a later halt's PC.

**Search (D12, D13).** The page has a net search: typed text lists the
board nets whose names contain it, with their value or level, their
status and buttons that open the sheets that draw their pins. It is no
longer among the items D13 lists as not built. The click highlight and
the highlighting of a net across sheets are still not built.

**`VSENSE-AIN` (D8, G4).** It is not in `asserts/e1-rails.toml`, because
the nRF52840 PS section for the I/O pin's absolute maximum (VDD + 0.3 V)
could not be checked in this pass, not because the PS does not state it.
So the rails file colours `+3V3` and `VSYS`, and G4's check that
`VSYS_SENSE`'s pins are `in` is not built. Both come with the assertion
once its section is cited.

**The gate (G4).** The review found three checks of `make inspect-api`
that could not fail; they are replaced:

- the tight-loop client must read at least 200 snapshots and see at least
  50 exchanges, with no failed read while the listener is open (a failed
  read counts unless the listener has closed: the run's end), `t_a`
  advancing and never going back, and it must stop at the run's end;
- the port check after the run stays: it shows that no process `bb`
  started kept the listener. The check that the `bb` process is gone after
  `wait`, true by construction, is dropped. That the server stops and
  joins its threads before the summary is the unit test
  `inspect::tests::server_on_loopback`: with a long-poll in flight and a
  connection that sends nothing, no `bb-inspect` thread exists and the
  port is closed when `shutdown` returns;
- as G4 says, the gate reports P1's simulation time and peak RSS against
  P0's (reported, not gated; the five runs are parallel, and P1 also
  serves the tight-loop client, so the figures are indicative);
- the gate's own requests to the loopback listener never use
  `$http_proxy`.

**Budgets.** The budget of `inspect-api` (+30 s) is on the baseline host,
where it has not been measured. On a 4-CPU host, as a `make test` step on
a warm pool and under the measurement lock, N = 3: 31.1, 35.7 and 38.3 s
(median 35.7 s, 19 % over; the five E1 runs share four CPUs, and P1, with
the tight-loop client, is the long pole). This amendment first said that
the change would not merge before the step was measured on the baseline
host under the lock, and that it would move to the nightly tier if it
took more than 30 s there. Approver decision 3 (2026-12-18) moved it to
the nightly tier on this measurement instead, until it is measured on
the baseline host, so the change does not wait for that measurement, and
`make test` gains no step from it. The `cargo-test` addition is within
its +5 s: the renderer's tests 0.29 s, the CLI's `inspect::` tests
1.25 s (1 s of it the shutdown test's grace for an idle connection), and
under 0.1 s for the rest.

**Docs.** The AGENTS.md repo map now lists `cli/src/inspect/`, the new
`bb-kicad` modules, `tests/golden/schematic/` and
`engines/cpu-renode/tests/fixtures/gdb/`, and `site/guide/viewing.md`
points to the inspector. The WSL2 paragraph of `site/guide/debugging.md`
is not written: it must be checked on the WSL2 host first (Docs), and
this pass ran on a Linux host without WSL2.

### Amendment 2: the merge with held step 1 (2026-12-18)

`p2/held` (held step 1, ADR-003 Amendments 13 and 14) was merged into
this change (merge commit 0d84eb9 on `p2/inspect`). The inspector's
outputs, records and `spec/` files do not change.

**The drive.** `--inspect` needs `--gdb`, and `--gdb` keeps the
`run-for` drive (ADR-003 Amendment 13, the predicate's clause 2), so an
inspected run always runs on `run-for`. Which clause says so depends on
the run's grants, because the predicate takes its clauses in order and
clause 1 (every grant one lattice cell) comes first. `--gdb` turns the
kernel's lookahead off (ADR-008 D10), which makes a feedback board
one-cell but leaves an acyclic board at `--max-quantum`. On a one-cell
run (a feedback board such as E1, or any board with `--max-quantum`
equal to `--renode-quantum`), `--renode-drive held` is refused through
`--gdb`'s clause, and `auto` picks `run-for` and says why on stderr. On
a run that is not one-cell (an acyclic board at bb's defaults), `held`
is refused through clause 1, whose remedy names the one-cell reference
or `run-for` (the one-cell reference then meets `--gdb`'s clause), and
`auto` picks `run-for` without a line, as it does on every run that is
not one-cell. `set_debug` in `cli/src/main.rs` puts `--gdb` and
`--inspect` on the CPU engine's configuration, for `run` and for the
unit test D1 asks for, `tests::inspect_runs_on_the_run_for_drive`. That
test checks `held`, `auto` and `run-for` with `--gdb` and `--inspect` on
a one-cell run and on an acyclic run at 10 ms grants, and, as its
control, that the same one-cell run without them runs held. The
`--inspect` help, its row in `site/reference/cli.md` and
`site/guide/debugging.md` say that the run is on `run-for`, which is
true in both cases. *(2026-12-19, after held step 3 was merged into this
line with the PCB view, merge commit 80423a2: since ADR-003 Amendment
15 `bb run`'s default drive is `auto`, so an inspected run without
`--renode-drive` takes `auto`, which picks `run-for` as above: on E1, a
feedback board made one-cell by `--gdb`, with `auto`'s line on stderr
before GDB's line. `make inspect-api`'s reference run R has no `--gdb`
and runs at bb's defaults, lookahead on, so it is not one-cell and runs
`run-for` without a line. No inspector gate changed: its `--gdb` runs
are compared with each other, with the `run-for` goldens and, at B's and
S's first stop, with R's `nets.csv`, and R takes `run-for` under the old
default and under `auto` alike, so no compared run changed its drive.)*

**The grant mirror in the held drive (D4).** The mirror is fed in both
drives, not refused in the held one. Its reset is at the start of
`advance_inner` and its push is in `Client::server_request`, and both
drives use them: the held drive's `Client::next_held` answers the GPIO
events of a chunk through `server_request`, as `Client::run_for` does.
A held advance is one cell. The events stamped at a chunk's end that
arrive after its last hold arrive in the next advance, after the reset,
stamped at its start, as carried events do, and `pending_edges` converts
them as `advance_inner` does. In a `bb run` the mirror is read only with
`--gdb`, so only on `run-for`. The engine still accepts `inspect` with
the held drive (with no stop view, which needs `gdb`), and its tests use
that. `held_inputs_equal_run_for` in `engines/cpu-renode/tests/held.rs`
gains two cases with `inspect`: the `RUN_FOR` drive and the held drive
at K = 50. Each gives the reference's event stream, and after each of
its 300 advances the mirror covers exactly that grant and its pending
edges equal the transitions the engine then reports (PA6's three edges
in all). A negative control, the pending edges computed on a 20 us
lattice, fails at the first edge. Comments on `CpuInspect`, at the reset
in `advance_inner` and on `Client::set_mirror` record this.

PA6 is toggled by the EXTI ISR, which runs inside a cell, so those cases
never receive an event between a chunk's last hold answer and its
`RUN_FOR`'s answer (`finish_chunk`), the one path of the mirror that
only the held drive has (the merge's review). `held_nrf_ppi_equals_run_for`
therefore runs its held case at K = 100 with a reconnect every 500
messages with `inspect`. The `nrf_ppi` image's PPI channel toggles P0.14
by a stock synced-state action at every whole millisecond, which is a
K = 100 chunk's end, so all 19 of its edges arrive through
`finish_chunk`, and where one of the run's three reconnects follows at
that chunk start, the new client gets them back without a second push.
The run gives the reference's event stream, and after each of its 2 000
advances the mirror covers that grant and its pending edges equal the
transitions the engine then reports: 38 edges, P0.14's 19 at their
grant's start. The test requires every P0.14 edge to be stamped at a
K = 100 chunk's end. A negative control, the mirror detached from the
client inside `finish_chunk` only, fails at the first P0.14 edge (the
grant (1 000 us, 1 010 us]) with 19 edges mirrored, P0.16's alone.

**The plan check.** `run` binds the inspector's outputs (D5) before held
step 1's check of the cyclic classification against the kernel's plan
(`Scheduler::plan_from_bindings`), so that check covers them. No engine
reads them, so they cannot make a board cyclic.

**Citations.** D3 and D4 now cite functions in place of line numbers at
3be30cf (review note 1.19). The other sections keep their line numbers
at 3be30cf, the commit this ADR was written against.

**Tiers.** `make nightly` and `nightly.yml` run both `make held-equiv`
and `make inspect-api`.

**Budget.** The two cases add 3.1 s to the `held` test binary in
`cargo-test`: a median of 34.1 s against 31.0 s without them (N = 3,
interleaved, under the measurement lock, on the 4-CPU host). With the
inspector's own 1.6 s, the `cargo-test` addition stays within its +5 s.
The `nrf_ppi` case adds no Renode and no measurable time: the `held`
binary took 31.97, 37.13 and 30.07 s with it against 33.18, 37.75 and
30.28 s without it (medians 32.0 s and 33.2 s; N = 3, interleaved, under
the measurement lock, on the same host). Its first form, two more
`nrf_ppi` runs (the `RUN_FOR` drive and K = 1, both with `inspect`),
added 2.8 s (medians 35.8 s against 33.0 s), which would have taken the
addition to 7.5 s, so the mirror check moved onto the existing K = 100
run.

**The merge's review** (2026-12-18, four minor findings). 1. "The
drive" said that `held` is refused through `--gdb`'s clause on every
inspected run; that holds on a one-cell run only. The paragraph, D1's
note, `set_debug`'s comment and the unit test's comment now say which
clause applies, and the test gains the acyclic run at 10 ms grants. 2.
No test sent the mirror an event through `finish_chunk`; the `nrf_ppi`
case above does. 3. AGENTS.md's status line named O0b but not this ADR;
it now names both. 4. Nothing checked that `nightly.yml` runs the
Makefile's `NIGHTLY_STEPS`; `make workflows-check` now requires the two
to name the same targets in the same order, with three edited copies of
`nightly.yml` as its negative controls (a gap that predates this change,
fixed in its own commit).

### Amendment 3: the PCB view (proposed 2026-12-18)

The approver asked for the layout view that D13 listed as not built
(2026-12-18: a PCB view in the inspector, its pads coloured by voltage
from each pad's own net). This amendment designs it. The inspector's
outputs, records, `spec/` files, options and `make test` steps do not
change. The vendoring of the two layouts needed the approver's word
before it was pushed; it is recorded under V below.

**What it is.** The layout of each board, drawn from its `.kicad_pcb`
as two static SVGs, the board seen from the front (`top`) and from the
back (`bottom`). Each pad is linked to its pin, and each copper item
(pad, track, via, zone fill) carries its board net. The page colours
them from the same `snapshot.json` as the sheets. A pad of a part pin
shows exactly what that pin's label shows on its sheet (D12), from the
same function. A track, a via or a zone shows its net's value. D13's
first item, "A PCB view. The layout is not read.", is replaced by this
amendment; the rest of D13 stands.

**V. The layouts (the approver's word needed).**
`examples/dial-me-spinner/kicad/main/dial-me-spinner-main.kicad_pcb`
(2 414 489 bytes) and `kicad/base/dial-me-spinner-base.kicad_pcb`
(396 650 bytes) are vendored from the reference commit `6854d25` by
`git archive`, bytes unchanged, like the schematics. Each has a line in
`SOURCE` and an entry in `scripts/dms_vendor.sh`, and `make dms-source`
checks them: 22 files, each equal to its `commit:path` in the
dial-me-spinner repository. Phase 1 approver decision A (plan Q2) named
the `.net`, `.kicad_sch` and `.kicad_pro` files only. **Question V:**
may the two `.kicad_pcb` files be vendored under decision A's terms
(distributed with breadboard.dev under Apache-2.0)? **Approver's
answer (2026-12-18): yes.** The layouts are vendored under decision A's
terms, and they are pushed with the PCB view once its gates are green.

**Where the layout comes from.** As D9 finds the schematic: the
`x.kicad_pcb` next to the board's source, `kicad = "x.kicad_pro"` or
`netlist = "x.net"`. No `bb.toml` key is added. A board without a
layout has no layout tab and a note says why; a layout that does not
read, has a version this `bb` refuses, or fails the cross-check below
shows its reasons in place of the drawing. None of these fails the run.
The layout is read at startup, before the run, like the sheets. It is
not board content: `bb open` does not read it, and `board.bbm` and
`bb.lock` do not change. `bb run` stays read-only on the project.

**Reading (`bb-kicad`, `pcb.rs`).** The S-expression reader of the
sheets reads the file:

- **The version gate** (`check_pcb_version`): KiCad 9 (20241229) up to
  KiCad 10 (20260206) are supported. KiCad 6 to 8 read with a warning
  ("untested"). An older file is refused, and so is a newer one: each
  newer KiCad needs its own amendment, as ADR-007 D2 says for netlists.
- **Nets in both forms.** KiCad 10 writes `(net "GND")`; KiCad 9 writes
  `(net 3 "GND")` and a net table. The name is the item's last string.
  An item without a net, or with the empty name, has none.
- **What is read.** The layer table (the copper layers in stack order);
  the footprints (side, position, angle, the `Reference` property, the
  pads and the Fab-layer graphics); the pads (number, type, shape, `at`,
  size, layers including `*.Cu` and `F&B.Cu`, `roundrect_rratio`,
  drill and its `offset`, net, and whether its `pintype` contains
  `no_connect`); the tracks (`segment`, and `arc` by its three points);
  the vias; the copper zones' `filled_polygon`s, arcs in their points
  included (keepouts are skipped); the graphics on a copper layer of the
  stack (board `gr_*` and footprint `fp_*`), which are copper with their
  nets (class `cug`); and the board outline (`Edge.Cuts` lines, arcs,
  circles, rectangles and polygons, on the board and in footprints). A
  track or a graphic with a solder-mask opening, which KiCad 9 and 10
  write with `(layers "F.Cu" "F.Mask")` in place of `(layer ..)` (tracks
  from file version 20241007, shapes from 20241010), is on the layer it
  names that is not a mask layer (KiCad's `SetLayerSet`; the mask is not
  drawn). KiCad 10's rounded rectangle (`(radius r)`, file version
  20250829) keeps its radius, clamped as KiCad clamps it to half the
  shorter side, and is drawn with `rx` and `ry`. A drill with no size
  (KiCad writes `(drill (offset x y))` for an SMD pad whose copper is
  offset) is read, and only `thru_hole` and `np_thru_hole` pads keep a
  hole, as in KiCad.
  A group or a generated item (a tuning pattern) only lists its
  members, which are read as items of their own.
- **What is not drawn.** Silkscreen, board and footprint texts,
  dimensions, images, curves, custom pad primitives (their anchor shape
  is drawn), trapezoid deltas and chamfers (drawn as rectangles), the
  per-layer shapes of pad stacks (a pad or via with a pad stack is drawn
  with its front shape), KiCad 10's hatched fills of a graphic (`hatch`,
  `reverse_hatch`, `cross_hatch`; drawn solid), and zones on no copper
  layer. Each kind is listed once, with its count, among the layout's
  warnings.
- **Lengths and angles.** Lengths become integer nanometres. A length
  with more than six decimals is a problem. Angles become integer
  thousandths of a degree, rounded half away from zero from the exact
  decimal in integers. KiCad 7 to 10 write an angle with C's `%.10g`
  (`EDA_UNIT_UTILS::FormatAngle`): a drifted or computed angle has up to
  ten significant digits (the base layout has `39.99999553` on a text),
  and a non-zero angle below 0.0001 degree comes in exponent form
  (`1e-05`, or a rotate-and-back drift such as `-1.421085472e-14`). So
  an angle's mantissa may have up to 20 decimals and an exponent of up to
  three digits, which shifts its decimal point before the rounding; `nan`
  and `inf` are refused.

**Geometry without trigonometry.** In the file, a pad's position is in
its footprint's frame and its angle is in the board's frame. A
back-side footprint is stored already flipped, so no mirror is applied
to it. Both facts were measured before this amendment, and the copper
self-check below gates them. A pad's `(drill ... (offset x y))` is
its copper shape's offset in the pad's frame (KiCad's
`PAD::ShapePos`): the copper and the value slot are drawn there, and the
hole at the pad's position. The SVG keeps the file's numbers and lets
the browser rotate:

- a pad is `<g class="pad" ... transform="translate(x y) rotate(-a)
  translate(px py) rotate(-(pa - a))">`, its footprint's frame and then
  its own, a direct child of its layer's pads group or of the last
  `through` group (below); the difference
  is taken to (-180, 180] degrees, and a zero rotation is left out;
- footprints are grouped only in the Fab layer, `<g data-ref="<ref>"
  transform="translate(x y) rotate(-a)">`; a copper graphic or an
  `Edge.Cuts` item held by a footprint gets its own `<g
  transform="translate(x y) rotate(-a)">` inside its layer's group;
- a pad's value slot is counter-rotated by `rotate(pa)` (and
  `scale(-1 1)` in the bottom view), so its text stands upright.

SVG turns clockwise where KiCad turns counter-clockwise, hence the
minus. Every number in the output comes from integer arithmetic:

- the roundrect radius is `rratio x min(w, h)` in integers, rounded half
  away from zero to 1 nm (`rratio` is read exactly to 16 decimals: KiCad
  writes it with `FormatDouble2Str`, up to ten significant digits, such as
  the base layout's `0.1923076923`, and up to 16 decimals at or below
  0.0001);
- an arc's radius and flags come from its three points through IEEE 754
  `+ - x / sqrt` (which round the same everywhere), rounded to 1 nm.

No `sin`, `cos` or `atan2` reaches an output byte. Coordinates are
written as exact decimal millimetres.

**The SVGs.**

- **Routes.** `pcb/<board>/top.svg` and `pcb/<board>/bottom.svg`
  (`GET` and `HEAD`, the same token, `Host` check and headers as the
  sheets; anything else is 404). They are rendered once at startup.
- **The view box.** The outline's bounding box plus a 1 mm margin, or
  the items' box when there is no outline. An `Edge.Cuts` item (or, for
  the items' box, a copper graphic) held by a footprint at an angle that
  is not a multiple of 90 degrees counts as the circle about the
  footprint's origin through its farthest corner, and without an outline
  each footprint counts as the circle about its origin that holds its
  pads: an exact box would need trigonometry. So the box can be larger
  than the exact one, and board.json's `w_nm` and `h_nm` are the view
  box's size, not the board's (the unit test
  `pcb::tests::view_box_of_a_turned_footprint_edge`). Neither vendored
  layout has such an item.
- **`top`** draws the copper layers from the back to the front (B.Cu,
  inner layers in reverse stack order, F.Cu), then the pads that span
  layers, F.Fab and the references.
- **`bottom`** is the board seen from behind. It is mirrored about the
  box's vertical centre line (`<g transform="matrix(-1 0 0 1 X 0)">`)
  and draws from F.Cu to B.Cu, then the pads that span layers and
  B.Fab. Its value slots and
  references carry `scale(-1 1)`, so their text reads left to right.
- **Groups.** Each layer is drawn in `<g class="layer"
  data-layer="F.Cu">`; a copper layer in two such groups, its items
  (zones, copper graphics, tracks) and then its pads, with the vias that
  face the viewer on it between them in a group `data-layer="through"`
  (below). The classes are `outline`, `zone`, `cug`, `trk`, `via`,
  `pad` (a pad's group), `cu` (a pad's copper shape, inside its `g.pad`),
  `hole`, `pv` (a pad's value slot, see Pads), `fab` and `ref`, styled by
  the page (no `style` attribute or element, as in D9).
- **Copper nets.** Every copper item carries `data-net`: the board net
  of its PCB net, which is the name the importer gives it (ADR-007 D7:
  `<board>:<name>` in a project of more than one board). It is empty
  when the item has no net or its net is not a board net.
- **Pads.** A pad is `<g class="pad" id="..." data-pin="..."
  data-net="..." data-ref="..." data-pad="...">` with its shape, its
  hole and an empty value slot `<text class="pv">`. Only pads on a
  copper layer are drawn: a paste-only aperture (no copper, no number,
  no net) is counted but not drawn, main's 4 (U40's and U41's, on
  B.Paste) and base's 8 (on F.Paste), so each main view has 695 pads
  and each base view 94. Its id is
  `d-<board>-<ref>-<pad>`, each part escaped as in `pin_id` (D9). When a
  (reference, pad number) pair occurs more than once on the board,
  every occurrence gets `-<k>`, its 0-based place in file order (a
  switch with two pads `1`). `data-pin` is the pin's D9 id when
  `board.bbm`'s part has that pin, otherwise empty (mounting holes,
  fiducials).
- **References.** Each footprint on the side seen is labelled by a
  `<text class="ref">` at its origin, upright and reading left to right.
- **The file.** The root's `data-file` is the layout's file name only,
  so one layout gives the same bytes however the project names its
  directory.
- **Items that span layers.** A via, and a pad whose copper is on more
  than one copper layer (a through-hole pad, an unplated hole on `*.Cu`
  or `F&B.Cu`), is drawn once, so its id stays unique, outside every
  copper layer's group, in a group `<g class="layer"
  data-layer="through">`. A via goes in the one of the layer of its span
  that faces the viewer (its front layer from the front, its back layer
  from the back), written between that layer's items and its pads and
  left out where no via faces on a layer: so a pad and its value stand
  over a via in it, and a blind or buried via stays under every nearer
  layer it does not reach. The pads go in the last such group, after
  the copper layers (so over all of them). A group's presentation colour
  is its layer's, the last one's the facing side's. Each item carries
  `data-span`, its copper layers in stack order: a via's from its front
  layer to its back one (`<g data-span="F.Cu In1.Cu In2.Cu B.Cu">`
  holding the via and its hole), a pad's as its layer list names them
  (on the pad's group). The page shows it while any layer of its span is
  shown (below). Main has 366 vias and 32 such pads (27 plated, 5
  unplated), base 123 and 7 (4 and 3); every via of both goes through,
  so each view has two `through` groups, the vias' after the facing
  layer's items. One case is left: with the facing layer switched off, a
  via sits over the next layer's pads, so a via inside one of them would
  cover its value (neither layout has one; the drawing order is fixed,
  the switches are not).
- **Bytes.** For each copper layer, in drawing order: its items group
  (its zone fills, then its copper graphics, then its tracks), the
  `through` group of the vias that face the viewer on it (when there is
  one), and its pads group (the pads whose copper is on that layer
  alone), each kind in file order, so the pads are drawn over the pours
  and the vias. Then the last `through` group, the pads that span
  layers in file order; the Fab group holds each footprint's graphics
  (footprints in file order), then the board's own; the outline and
  reference groups hold theirs in file order.
  Attributes are in a fixed order, with no date, path or tool string. The
  same file and parts give the same bytes on every host.

**The cross-check** (`cross_check_pcb`, against the same `Parts` as
D9). A pad's board net is its PCB net's, with one rule: KiCad's
netlist updater gives the second and later pads of one footprint's
no-connect pin the nets `<net>_1`, `<net>_2`, ...
(`BOARD_NETLIST_UPDATER::updateComponentPadConnections`, KiCad 9 and 10,
which may skip a suffix that names a schematic net, so any digits), and
no netlist has them. On a pad whose `pintype` contains `no_connect`, a
net that is not a board net but is a board net's name followed by `_`
and digits is that board net: for the comparison with its pin, for the
count of copper nets that are no board nets, and for its `data-net`. A
connector's two mounting pads of one no-connect pin, and KiCad 10's
stacked no-connect pins, are drawn so. These are **problems**; any one
of them means the layout is not drawn, and its reasons are listed on
its tab:

- a part's pad whose board net is not its pin's net;
- a part's pad that has a net but whose number is not one of the part's
  pins;
- a part pin with no pad on a footprint of that part;
- a part reference on more than one footprint.

These are **warnings**:

- a part with no footprint ("not on the layout");
- a copper item whose PCB net is not a board net.

A footprint that is not a part (a mounting hole, a fiducial, a logo) is
drawn, and board.json counts it. On the two boards: main has 209
footprints, 699 pads, 2 436 tracks, 366 vias, 84 fill polygons and 8
footprints that are not parts (2 holes, 6 fiducials). Base has 25, 102,
284, 123, 8 and 4. Neither has a problem or a warning beyond the
undrawn kinds.

**board.json.** Each board gains `pcb`. It is `null` without a layout,
or else:

`{"file", "drawn", "problems", "warnings", "views": [{"side": "top",
"svg"}, {"side": "bottom", "svg"}], "w_nm", "h_nm", "footprints",
"pads", "extra_footprints", "layers"}`

`svg` is `null` when the layout is not drawn. `layers` is the board's
copper layers in stack order (F.Cu first), from which the page builds
its layer switches. `file` is the layout as the project names it,
never an absolute path: a source given as an absolute path, or one
that leaves the project directory, is named by its path inside the
project, or else by its file name. The schematic's label follows the
same rule (it had the same hole), and so do its child sheets: `bb-kicad`'s
`read_schematic` names each relative to the root's directory, an
absolute Sheetfile too when it lies inside that directory, and a file
outside it by its file name alone, in its pages (board.json's
`pages[].file`), its sheet boxes (the sheet SVG's `File:` text), its
warnings and its message for a child sheet that is missing or does not
read; the full path is only the reader's key for opening the file (the
unit tests `inspect::schematic::tests::a_missing_child_sheet_is_named_relative`
and `an_absolute_sheetfile_is_named_without_its_path`, on a project at
an absolute path, and `sheet::tests::absolute_sheet_files_are_named_without_their_path`,
with a relative child of an outside file and a missing Windows path).
Whether KiCad writes an absolute Sheetfile (for a file on another
drive, say) is not verified here; the reader takes one either way.
board.json stays canonical JSON and static.

**The page.**

- **Tabs.** Each drawn board gets a tab "layout" after its sheets, with
  a front/back switch.
- **Status mode** (the default). A net's copper and a pin's pad take
  the D12 status colours (the same `merge` of the net's and the pin's
  states). Copper with no status, or with D12's grey (no expectation
  applies), is a neutral copper tone of its layer (front, back or
  inner), never green or red.
- **Voltage mode.** One blue ramp from light (0 V) to dark (the scale's
  top), in 13 bins. The top is the highest analog value on the board at
  this snapshot, rounded up to 0.5 V, and the legend shows it. Ground
  is 0 V. A digital-only net shows a hatch for its level (light 0, dark
  1). No value is grey.
- **Pads.** Each pad of a part pin goes through D12's `pinView`, so its
  slot text, glyph, `data-uv`, `data-level`, `data-status`,
  `data-marks` and `data-why` equal the pin's label on its sheet. Other
  copper takes its net's value.
- **Value text** shows when the view is at most 20 mm across, or with a
  "values" switch, on the nearest copper layer shown (F.Cu from the
  front, B.Cu from the back, unless switched off), so that a value of
  the far side never stands over a near pad, and no via or track of
  its own or a farther layer stands over it. A value is drawn at its
  slot's size, made smaller where the text with its glyph would be
  wider than its pad along its line, so that the values of neighbouring
  pads never run together; while the values show, the Fab lines and the
  references fade.
- **Highlighting.** Hovering or clicking a pad or a track highlights its
  net's copper and shows D12's tooltip lines in the side panel. The net
  list gains a "layout" link.
- **Switches** for the board's copper layers (from its layer table),
  Fab and the references. The inner layers start hidden. A layer's
  switch hides its groups; an item that spans layers stays while any
  layer of its span is shown, takes the neutral tone of the nearest of
  them shown, and shows its value when that is the nearest copper layer
  shown of all. So with F.Cu switched off from the front, every via and
  through-hole pad stays, in the back's tone, with the values of B.Cu.
  A layout that is not drawn shows its reasons and none of these tools.
  A mode chosen while a layout loads applies to its chrome at once and
  to its drawing when it arrives.
- **The legend.** In status mode, the status colours with their
  glyphs, and the three copper tones in place of the sheets' grey. In
  voltage mode, the ramp with ticks in volts, the hatch and grey, each
  named.
- **Nothing new is needed.** No new resource kind beyond the two SVGs,
  no dependency, and the CSP is unchanged (the hatch pattern is created
  through the DOM).

**Passivity and determinism.** The layout is read before the run and
changes no output of it. `inspect-api`'s P0 now runs on a copy of the
project that includes the layout and must still give the committed
hashes. The SVG bytes are a pure function of the file and the parts.

**Gates.**

- **G1 (`cargo-test`, `bb-kicad`).**
  - Unit tests in `pcb.rs`: the version gate, both net forms, every pad
    shape and type, the id rule with repeated pads, the undrawn-kind
    warnings, and the integer roundrect and arc arithmetic.
  - Hand-written fixtures in `importers/kicad/tests/fixtures/pcb/`:
    `orient.kicad_pcb` (KiCad 10's net form): one footprint at each of
    0, 90, 180, 270 and -165 degrees on each side, every pad shape, an
    arc, a via and a zone, solder-mask openings on a track and a copper
    polygon, a rounded rectangle (the outline's and a copper one's) and
    a hatched fill, with the expected SVG fragments, the group order (each
    copper layer's items, its vias, its pads; then the spanning pads, from
    both sides) and every spanning item's `data-span`; an inline 4-layer
    layout (`via_order`): a through via inside an SMD pad, which comes
    after its layer's track and before the pad, and two blind vias under
    pads of other nets, In1.Cu-B.Cu (from the front in In1.Cu's slot,
    before every F.Cu group) and F.Cu-In2.Cu (from the back in In2.Cu's);
    `orient9.kicad_pcb` (KiCad
    9, 20241229): the numbered net form and the net table on pads,
    tracks, vias and a zone, and the view box without an outline;
    `noconnect.kicad_pcb`: a no-connect pin's two mounting pads (`X`,
    `X_1`), a stacked no-connect pin on three pads (`X`, `X_1`, `X_2`),
    and a no-connect pad on a board net that ends in `_1`, which keeps
    it; its negative controls (the same `_1` without the pin type, and a
    suffix of a name that is no board net) are problems.
  - `importers/kicad/tests/pcb.rs` on the two vendored layouts: the
    counts above, and the cross-check against each board's parts from
    its vendored netlist (no problem).
  - **The copper self-check**, in f64 in the test only. Every track
    endpoint that lies within a pad on its layer lies within a pad of
    its own net (none fails). The endpoints on no pad, via or track
    number exactly main 4 and base 0 (GND stubs into the pour). Two
    negative controls must fail it: the footprint rotation's sign
    flipped (323 endpoints on another net's pad), and back-side
    footprints mirrored again (211).
  - The SVG goldens `tests/golden/pcb/dms-{main,base}.sha256` (both
    views), with every pad id unique, every part pin's pad present
    with its `data-pin`, every via once, with its span, in the `through`
    group between its facing layer's items and pads, every spanning pad
    once, with its span, in the last `through` group, nothing else in
    either and no span anywhere else; its negative controls (a track
    moved into the last `through` group, a zone fill into the vias', the
    vias drawn after the pads) each fail it. `make pcb-golden-update`
    rewrites them, as `schematic-golden-update` does the sheets'.
- **G4 (`make inspect-api`, nightly).** board.json's `pcb` entry (drawn,
  both views); both SVGs served with the token, 404 without it and for
  an unknown side; the pad count and every pin's pad; and, at B's stops,
  the snapshot's values on the pads' nets.
- **G5 (`make inspect-test`, local).** At each page check (S's two
  stops and W's stop), the layout from the front and from the back, in
  both modes (the colour checks of +3V3 and VLED below read the front):
  - every pad with a `data-pin` shows the same text, level and status as
    that pin's label on its sheet;
  - +3V3's pads and tracks are red at stop 1 (`e1-red.toml`);
  - VLED's copper is in the ramp's bin for the snapshot's own value:
    above the lightest bin at stop 1 (`regulator_disable`, 35.22 ms,
    VLED about 2.97 V) and in the lightest bin at stop 2
    (`regulator_enable`, VLED about 0.11 V);
  - the legend is drawn (in status mode the three copper tones, not
    the grey); values show when zoomed in, only on the nearest copper
    layer shown (F.Cu from the front, B.Cu from the back, checked from
    both sides by the drawing order and by the page's own mark), each
    within its pad's width along its line, no two overlapping, and each
    shown on the canvas hit-tested at its centre: the item there is its
    own pad (its text or copper), not a via, a track or another pad
    (another pad of the same footprint and number, which shows the same
    value, is counted and allowed);
  - the layer switches, from both sides: the inner layers start off;
    the facing layer switched off hides its group alone, and every via
    and pad that spans layers stays, in the tone of the nearest of its
    layers shown, with the values of the next layer, its through-hole
    pads' among them; an inner layer switched on shows its groups alone;
    and with the facing layer off and that inner layer on, the inner
    layer is the nearest shown: every item that spans it is shown in the
    inner tone (checked on at least one item), and the values shown are
    those of the pads that span it, and no other;
  - a mode chosen while the layout loads: a page entered from a sheet,
    the layout's drawing held back by a Playwright route until Voltage
    has been pressed (pressed once the route holds the request, while
    the tools show and no layout is on the canvas, so the press always
    falls inside the load); the drawing is painted in voltage mode and
    the mode hook, the pressed button and the legend say voltage too;
  - the digital-only hatch: E1's runs have no digital-only net, so a
    second page is fed `board.json` and `snapshot.json` (Playwright's
    routes) with two analog nets made digital-only, at 0 and at 1; in
    voltage mode their pads and copper take the hatch of their level,
    painted with the page's patterns, and the legend shows both;
  - the bottom view is mirrored, and every value text is upright and
    reads left to right (its screen matrix has no rotation or
    reflection);
  - there is no console error;
  - screenshots: the whole board, top and bottom, in both modes, and a
    detail of the LED rail's load switch and D101.

  At W's stop, LED_DIN's pads are red.

  A page check runs the sheets on the page as it opens and the layout on
  a second page of the same browser context at the same time: two copies
  of the page on the same halted snapshot, which share no state (the
  page keeps none in storage). The layout's page takes the path of one
  page that checks the sheets and then the layout: it enters the layout
  from the last sheet and, after the click that holds a net, leaves the
  layout with the net held for the first sheet (leaving clears the
  selection), waiting until that sheet shows and has settled and the
  tasks queued on the way have run, so that a console or page error on
  the way, synchronous or not, fails the check. The pages' reads run
  beside the sheets, and so do the checks made on them at once; each
  layout view's checks of its pads, its copper items and the legend,
  made in node, wait for the sheets (a pad is compared with its pin's
  label on its sheet), in their place in the layout's order. The
  problems and screenshots are listed in the order of the one page's
  check: the sheets', the layout's, the hatch's, the mode's, then the
  leaving's. The hatch's and the mode's pages open after the layout's
  page has closed (the server's `MAX_HANDLERS`). No step waits a fixed
  time: a wheel resolves once the page's wheel handler (a blocking one)
  has run, and the pointer's leaving is waited for by its effect (no
  highlight, no tooltip).

**Budgets.** `cargo-test` +2 s, `inspect-api` +2 s (the layout's read
at startup, five runs), `inspect-test` +20 s; each is recorded as
measured in AGENTS.md's budget table.

**Docs.**

- `site/guide/debugging.md`: the layout tab, its modes and legend.
- AGENTS.md: `pcb-golden-update` in the targets table, the
  `inspect-api` and `inspect-test` rows, and the repo map (`pcb.rs`,
  `tests/golden/pcb/`, `tests/fixtures/pcb/`).

`make docs-sync` is unaffected: no option or `make test` step changes.

**Measured** (2026-12-18, on a 4-CPU VM, not the baseline host; idle,
under the measurement lock; A is a `git archive` export of 7c45d81, the
commit before the implementation, in its own target directory, and B
this tree; N = 3 interleaved, medians):

- **G1.** The copper self-check holds on both layouts: of main's 4 872
  track ends 998 lie on a pad, none on a pad of another net, 667 on a
  via, 3 203 on a track and 4 on nothing (the GND stubs); of base's 568
  ends 158 lie on a pad (none of another net), 70 on a via, 340 on a
  track and none on nothing. Its negative controls fail it on main with
  exactly the prototype's counts, 323 (rotation sign flipped) and 211
  (back side mirrored again), which the test now requires. Every drawn
  pad of both layouts, in both views, lies where the prototype's
  `RotatePoint` puts it (positions within 2e-5 mm, angles exact, read
  back from Chromium's own transforms), and every value text and
  reference is upright. The goldens were rewritten twice, byte-identical.
- **`cargo-test`: +0.86 s** (budget +2 s). The test binaries this
  change touches, 1.64 s against 2.49 s: the new `tests/pcb.rs` 0.33 s,
  `bb`'s unit tests 1.34 s against 1.85 s (the `inspect::pcb` tests
  read and draw the main layout in a debug build), `bb-kicad`'s `pcb::`
  unit tests under 0.01 s.
- **`inspect-api`: +2.0 s** (budget +2 s), on a warm 5-slot pool:
  33.1 s against 35.1 s, within each side's spread of 7-8 s (A 26.6 to
  34.1 s, B 28.3 to 36.3 s; three more runs of B alone 26.9, 31.3 and
  29.5 s, against the 31.1-38.3 s recorded when it was a `make test`
  step).
- **`inspect-test`: +16.9 s** (budget +20 s): 92.1 s against 109.0 s,
  15.9 s of it in the S, W, T phase (the wall time of its three
  parallel runs, simulation included: 32.4 s against 48.3 s), where S's
  two stops and W's stop run the page checks (the layout in four views
  and 8 screenshots at each) and T runs none; the api runs and the
  repeats do not change.

The screenshots showed two faults that the gates did not catch, now
fixed and gated (G5): a value text wider than a small pad ran into its
neighbour's (D101's 0.7 mm pads at a 1.1 mm pitch), and the values of
the far side's pads stood over the near side's where parts sit on both
sides (C10 under J20). The page now fits each value to its pad's chord
along its line and shows values on the nearest copper layer shown only;
G5 requires every value as drawn within its pad, no two overlapping and
none of a farther layer shown. The status legend now names the three
copper tones in place of the sheets' grey, which the layout does not
use.

**Review fixes (2026-12-19).** A second read-only review confirmed 14
findings (three of them one fault, the spanning items' layer); each is
fixed at its cause, and the text above now says what the bytes and the
gates do:

- **Items that span layers.** A via or a through-hole pad was drawn only
  in the group of the layer facing the viewer, so switching that layer
  off removed every via and through-hole pad, with their values, from
  the layers still shown. They are now drawn once in the `through` group
  with `data-span`, and the page shows each while a layer of its span is
  shown (above). G1 requires every via and spanning pad there with its
  span (main 366 and 32, base 123 and 7); G5 switches the facing layer
  off from both sides, and an inner layer on.
- **The reader.** A no-connect pin's second pad (`<net>_1`) is its pin's
  net; a track or shape with a solder-mask opening (`(layers "F.Cu"
  "F.Mask")`) is read (a masked track used to fail the whole read, a
  masked shape was dropped silently); KiCad 10's rounded rectangle keeps
  its radius and a hatched fill is drawn solid and counted; an angle in
  `%.10g`'s exponent form and a corner ratio with 16 decimals read. Each
  has its fixture case; `noconnect.kicad_pcb` is new.
- **The schematic's child sheets** are named relative to the root when
  their Sheetfile is (an absolute Sheetfile kept its full path until the
  second review fixes, below).
- **The page.** A layout that is not drawn shows its reasons without the
  layout's tools.
- **G5.** The nearest layer is now checked from the back as well, by the
  drawing order and by the page's own mark, and the digital-only hatch is
  checked on a page fed two analog nets as digital-only (it was claimed
  but never ran: E1's runs have no digital-only net).
- **The text.** The pad transforms, the view box's approximation, the
  fixtures and the attribution of `inspect-test`'s time.

Three negative controls, each a scratch mutation of the served `app.js`
through a Playwright route (not committed), make `make inspect-test`
fail at every page check: the spans ignored (the spanning items' tones
and their values with the facing layer off), the hatch patterns not added
(the pattern check), and the values' layer fixed on F.Cu (the back's
checks). Measured on the same 4-CPU VM, not an A/B: `inspect-test` 104.7
and 115.0 s (its own wall time; the S, W, T phase 48.8 and 52.2 s),
against the 106.5-113.2 s (48.0-52.0 s) of the three runs measured
above; `inspect-api` 32.7 s. The SVG goldens were rewritten twice,
byte-identical, and the four views looked at whole and with the facing
layer off.

**Second review fixes (2026-12-19).** A third read-only review of the
fix commit confirmed eight findings (two of them one fault, the vias'
place); each is fixed at its cause, and the text above says what the
bytes and the gates now do:

- **The vias' place.** The first fix drew every via in the one
  `through` group after all the copper, so a via stood over the facing
  layer's pads and their values, and took the pointer there, and a blind
  via of the far side stood over near copper it does not reach. A via is
  now drawn between its facing layer's items and pads, in a `through`
  group of its own, outside the layer's groups (so a layer's switch
  still leaves it to its span), and a copper layer is drawn in two
  groups for it; the pads that span layers keep the last `through`
  group. G1's `via_order` (a via inside an SMD pad, blind In1.Cu-B.Cu
  and F.Cu-In2.Cu vias under pads of other nets, from both sides) fails
  on the first fix's renderer; G1's group checks now require that order
  and nothing else in either `through` group, with three negative
  controls; G5 hit-tests every value shown (1 655 at each page check;
  105 of them stand under a larger pad of the same pin, a mounting
  hole's ring of stitching pads, which shows the same value). The page
  needed no change beyond reading a layer's names once.
- **A mode chosen while the layout loads** left the chrome in the old
  mode: `setMode` refreshed it only when a layout was already on the
  canvas. It now does whenever the layout is drawn; G5 presses Voltage
  while the drawing is held back.
- **G5's layer switches** never made an inner layer the nearest shown;
  they now also switch the facing layer off with an inner layer on.
- **An absolute Sheetfile** reached board.json's `pages[].file`, the
  sheet SVG's `data-file` and `File:` text and the problems verbatim,
  against D11 (the first fix had closed only the relative case). The
  reader now names it relative to the root's directory when it lies
  inside it, else by its file name, keeping the full path only as its
  key for opening the file (above).
- **The text.** The class list (`cu`, `pv`), G5's lead (every page
  check, both sides) and G1's.

Negative controls, as before scratch mutations through a Playwright
route (not committed): `setMode`'s old guard fails exactly the mode
check, and a span's layer chosen among the outer layers only fails
exactly the new inner-layer state, from both sides, at every page check
(17 problems at each); a via added over C32's pad 2 in the served front
view fails exactly the hit test (with the values switch and with
In1.Cu on). The SVG goldens were rewritten twice, byte-identical, and
the front view looked at (U2's detail: the vias over their tracks, under
the pads and their values). Measured on the same 4-CPU VM, not an
A/B: `make inspect-test` 116.8 and 121.0 s (its own wall time; the S,
W, T phase 57.3 and 57.1 s), against 104.7 and 115.0 s at the first
fix; the new checks run in the page checks, three at a time (the mode
check then held a drawing back 1.5 s, no longer since the page check's
time below; the inner-layer state and the hit tests add a few seconds
each); `inspect-api` 29.0 s.

**The page check's time (2026-12-19).** The page checks were most of
`inspect-test`'s overrun of its +20 s, and their time went to round
trips that each wait for a frame of the large layout, to fixed waits
and to serializing large results, not to the checks' own reads. Four
changes to `scripts/inspect_page.js` keep every check, every item set
and every screenshot: the layout on a second page beside the sheets
(G5 above); no fixed wait after a wheel, and the waits for the pointer's
leaving on its effect; the mode check's drawing held until Voltage has
been pressed in place of 1.5 s; and the three largest reads (each
sheet's labels, each layout view's pads and copper, the layer state)
returned as one JSON string, parsed in node, with NaN, the infinities,
-0 and undefined tagged and put back. At each of the gate's three page
checks the new check's `page.json` (counts, problems, the layout's
summary, the hatch, the screenshots' list) equals the old one's and its
23 screenshots are byte-identical. Seven negative controls, scratch
mutations served through a Playwright route on the context (so to every
page), give the same problems in the same order with the old check and
the new at S's first stop, and each makes `make inspect-test` fail
exactly its three page checks, on its own check alone: `setMode`'s old
guard (the mode check), a span's layer among the outer layers only (the
inner-layer state, from both sides), a via over C32's pad 2 (the hit
test, with the values switch and with In1.Cu on), the spans ignored,
the hatch patterns not added, the values' layer fixed on F.Cu, and the
values not fitted to their pads. Its review found one step lost: the
layout's page closed without leaving the layout, so a console error on
leaving it with a net held no longer failed the check (the one page
had left it for the first sheet after the hatch's and the mode's
checks). The layout's page now leaves it that way, entering it from
the last sheet as the one page did (G5 above), and waits for the first
sheet to show and settle and for the tasks queued on the way; its
problems are listed last, as the one page's were. That control (an
error logged on leaving the layout with a net held) gives the old
check's one problem at S's first stop and fails `make inspect-test`'s
three page checks alone; an error logged a task later, and an
exception that leaves the sheet unshown, which the old check missed,
now fail it too.

**Re-measured (2026-12-19)**, after the review fixes, on the same 4-CPU
VM, idle, under the measurement lock, against the same export of
7c45d81, N = 3 interleaved, medians:

- **`cargo-test`: +0.72 s** (budget +2 s) at cdb6782, 1.59 s against
  2.31 s; no Rust file changed after it.
- **`inspect-api`: no measurable change** (budget +2 s) at cdb6782,
  32.4 s against 31.9 s; `scripts/inspect_test.py` did not change
  after it.
- **`inspect-test`: +8.2 s** (budget +20 s) at c9bedd0, 88.0 s against
  96.2 s (83.8, 88.0, 97.3 s against 96.2, 90.7, 100.8 s; the load 0.7
  before the first run and 6-8 from the runs themselves); 7.7 s of it in
  the S, W, T phase (31.2 s against 38.9 s). At cdb6782, with the
  review rounds' checks and before the page check's time above, the
  same A/B gave 86.5 s against 112.8 s, +26.3 s: 31 % over the budget,
  a review finding, which the page check's time resolves with the same
  checks.

These replace the figures measured on 2026-12-18 above, which were
taken before the review rounds.
