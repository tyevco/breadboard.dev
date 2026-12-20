//! `bb`: Breadboard command-line interface.
//!
//! Phase 0 command:
//!
//! ```text
//! bb run --netlist <board.cir> --firmware <elf> --target <ref> --for <time>
//!        --probe net:<NET> [--probe net:<NET> ...] --out <dir>
//!        [--max-quantum 10ms] [--renode-quantum 10us] [--sample-rate 100kHz] [--seed 0]
//!        [--renode <path>] [--verify edges] [--no-verify] [--engine-order mcu-first]
//!        [--lookahead on|off]
//! ```
//!
//! Writes `<out>/events.jsonl`, `<out>/nets.csv` and `<out>/nets.vcd`, and
//! prints the wall-clock time to stdout (never into the output files, which
//! must stay byte-identical across runs).
//!
//! The kernel advances engines in the plan order it builds from the bindings
//! (ADR-003 D3). When the MCU only drives the analog engine (the spike), it
//! advances first, and every MCU edge of a grant (its trace) reaches ngspice
//! before ngspice advances through it, at its exact Renode timestamp. When
//! ngspice only drives MCU inputs (`digital_in`, `examples/feedback-open`),
//! ngspice goes first and Renode applies each thresholded transition at
//! `ceil_L(t)`. With both (a feedback loop, `examples/feedback`) the grants
//! are one Renode quantum. The registration order does not matter
//! (`--engine-order`).
//!
//! A board with a feedback loop loads Renode's lookahead plugin
//! (ADR-003 D5) whether `--lookahead` is on or off, so both runs have the
//! same platform. Lookahead is on by default for such boards (ADR-003 plan
//! step 8): the kernel lifts the loop cap while the sleeping MCU promises to
//! stay quiet (`quiet_until`); lookahead changes only the grant partition,
//! never the results. `--lookahead off` gives the one-cell reference.
//!
//! An `adc_in` pin (ADR-003 D6; `platform=stm32f072`, `examples/adc`) is an
//! MCU input too: ngspice pushes the node at the lattice points where the
//! delivered whole millivolts change (`--adc-push every`: at every lattice
//! point, the reference) and Renode sets each value on the ADC channel
//! while paused there. With lookahead, a push stops ngspice early.
//!
//! With `BB_RENODE_POOL` set (`bb pool run`, ADR-004 Part B) the Renode
//! engine leases a pre-warmed Renode from that pool when one is idle and
//! starts one fresh otherwise; `--renode-pool off` ignores the pool. The
//! outputs are the same either way.
//!
//! `--renode-drive` (ADR-003 Amendment 13) chooses how Renode is advanced:
//! `run-for`, one `RUN_FOR` per advance; `held`, for a run whose every
//! grant is one lattice cell, one `RUN_FOR` per chunk of cells with Renode
//! held at every lattice point; `auto` (the default since held step 3,
//! Amendment 15), `held` when the run may use it. The CLI decides with the engine's predicate
//! (`bb_cpu_renode::held_eligible`) before any engine starts, and checks its
//! cyclic classification against the kernel's plan before the first grant.
//! A held run starts Renode fresh. The outputs are the same in either
//! drive; a held run fails (and `run-for` completes) when something other
//! than bb resets the machine (the reset fence, Amendment 13 rule 3).
//! `--operating-point` and `--elaborate-only` start no engine and choose no
//! drive.
//!
//! Phase 1 M3 (ADR-006): a board file's part may come from a package
//! (`*bb part U1 package=st/stm32f103c8`), its pin models from the
//! package's `pins.toml`; such a board needs a current `bb.lock` next to it
//! (`bb open <board.cir>`), which `bb run` checks and never writes. `bb pkg`
//! lints and tests packages.

mod asserts;
mod board;
mod devices;
mod elab;
mod flash;
mod image;
mod import;
mod inspect;
mod names;
mod open;
mod pkg;
mod platforms;
mod pool;
mod probe_cmd;
mod project;
mod registry;
mod test_cmd;

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use bb_analog_ngspice::{
    AdcOutputBinding, AdcPush, DigitalOutputBinding, Drive, InputBinding, NgspiceConfig,
    NgspiceEngine, OutputBinding, Watchdog,
};
use bb_cpu_renode::{
    find_renode, held_eligible, Drive as RenodeDrive, GrantFacts, HeldFacts, HeldRefusal,
    LookaheadCfg, PinCnfAudit, PinCnfExpect, PinDirection, PinSpec, Platform, RenodeConfig,
    RenodeEngine, Transport, Verify,
};
use bbcore::{
    AdcIn, AdcKey, CsvWriter, Direction, Engine, EventSink, Level, PinSignal, PinSignals, Probe,
    Scheduler, SchedulerConfig, Time, VcdKind, VcdWriter,
};
use board::PinKind;

const USAGE: &str = "\
usage: bb run --netlist <board.cir> --firmware <elf> --target <ref> --for <time>
              --probe net:<NET> [--probe net:<NET> ...] --out <dir>
       bb run [--project <dir>] --for <time> [--bench <bench.toml>] [--fidelity fast|pi]
              [--probe net:<name|alias|pin> ...] --out <dir> [--allow-unqualified <pkg:view>]
              [--max-quantum 10ms] [--renode-quantum 10us] [--sample-rate 100kHz] [--seed 0]
              [--renode <path>] [--verify edges] [--no-verify] [--engine-order mcu-first]
              [--lookahead on|off] [--adc-push change|every]
              [--renode-pool env|off] [--renode-drive auto|held|run-for]
              [--uart-log on|off]
              [--gdb <port> [--gdb-wait on|off] [--inspect <port>]]
              [--ngspice-watchdog 200000,10000] [--ngspice-lattice-snap on|off]
              [--assert <file.toml> ...] [--image <instance>=<file.elf> ...]
              [--pi-oe pin-cnf|fixed] [--operating-point] [--limits]
       bb test <file.toml> --out <dir> [--jobs N] [--pool auto|env|off]   (bb test --help)
       bb assert <run-dir> --assert <file.toml> [--assert ...] [--bench <bench.toml>]
              [--out <file>]
       bb pool run|start|stop|status ...   (bb pool --help)
       bb open [<dir>|<.kicad_pro>|<.net>|<board.cir>] [--check] [--update-lock] [--offline]   (bb open --help)
       bb flash --target <instance> <file.elf> [--kind elf] [--project <dir>]
       bb probe [--list] [net:<name> ...] [--project <dir>]
       bb pkg lint|test|migrate|tree|pack|unpack|value ...   (bb pkg --help)
       bb registry init|publish|yank|remove|snapshot|check|verify ...   (bb registry --help)

  --netlist    board file: SPICE body plus *bb directives (examples/spike/board.cir).
                 Parts given by package= need a current bb.lock next to it
                 (bb open <board.cir>, ADR-006 D8)
  --project    a bb.toml project (ADR-007; the default when --netlist is not
                 given: the current directory). Reads board.bbm, which must be
                 current (`bb open`), the firmware from [targets] (`bb flash`),
                 [[bind]] pins and [probes]; writes run.json too. Never writes
                 into the project
  --bench      bench file (supplies, loads, temperature, analog scope, option
                 set; ADR-007 D5). Default: no sources, every net in scope,
                 option set phase0
  --assert     an assertion file: a bb-bench/1 file of [[assert]] tables only
                 (ADR-010 D5, Amendment 3), added to the bench's assertions;
                 for a board file too (its nets are the board file's, MCU and
                 device pins as <ref>.<pin>). Repeatable. Each assertion's
                 verdict is an assert record of events.jsonl at its window's
                 close; a failing assertion does not fail the run. `bb assert`
                 evaluates the record-only kinds again on a finished run
  --image      a project: run <file.elf> on <instance> in place of bb.toml's
                 [targets] image (bb test's case targets, ADR-010 D8,
                 Amendment 5); its image hash is computed and recorded in
                 run.json as a flashed one's. bb.toml is not written.
                 Repeatable (one per instance)
  --fidelity   the analog fidelity rung of a project's views: fast (the
                 default) or pi (ADR-009 D1); wins over the bench's fidelity.
                 At pi every MCU digital_out drives from its rail (the net
                 of the package's [power] io_rail, or the binding's rail)
                 through zout, and goes high-Z (rhiz, default 100 MOhm) while
                 its output enable oe is 0 (ADR-009 D5)
  --pi-oe      what drives a pi digital_out's oe (ADR-009 D5): pin-cnf (the
                 default) reads PIN_CNF.DIR on the nRF52840 from the engine's
                 write hook, so a pin is high-Z until firmware makes it an
                 output; fixed (and every other platform): oe = 1. Changes
                 results; recorded in run.json pi_glue
  --limits     a project at fast: assert the package limits too (ADR-009 D3),
                 as they are at pi always: each pins.toml [[limits]] bound
                 and each supply pin's power{vmin, vmax} becomes a range
                 assertion limit:<board>:<ref>.<pin>:<key> over the run
                 (imax: not_evaluable). Reads only; recorded in run.json
                 (limits, limits_flag)
  --operating-point
                 build the run's analog deck and glue, solve its DC operating
                 point (ADR-015 D4: no transient-op fallback), report, and
                 stop without starting the CPU. At pi every digital_out is
                 high-Z (oe = 0), an MCU's state after reset: gate G9 of
                 ADR-009. A board file takes --fidelity pi only here: its
                 outputs get the pi glue with a stand-in rail at voh
  --elaborate-only
                 a project: elaborate (checks, deck, probes) and write
                 <out>/deck.cir and run.json, then stop without starting any
                 engine; a board file: write the analog engine's netlist as
                 <out>/deck.cir, then stop
  --allow-unqualified
                 run a view that is not lattice-qualified for (lattice, option
                 set) (ADR-006 D6; recorded in run.json). Repeatable
  --firmware     ELF loaded into the target MCU
  --target       part reference the firmware runs on (e.g. U1)
  --for          simulated duration, e.g. 500ms
  --probe        net to record; a circuit net (analog volts) or an MCU pin net
                 <ref>.<pin> (digital level). Repeatable; order = CSV column order
  --out          output directory (events.jsonl, nets.csv, nets.vcd)
  --max-quantum  cap on the length of one grant (default 10ms); a multiple of
                 the Renode quantum. A pure cap: it bounds the wall time of
                 one Renode RUN_FOR, buffered edges and output latency, and
                 never changes results. It no longer sets Renode's quantum
                 (ADR-003 D2, D4). A board with a feedback loop runs in grants
                 of one Renode quantum, except where --lookahead lifts that
  --renode-quantum
                 Renode's global quantum, the grant lattice L (default 10us):
                 every grant boundary is a multiple of it, firmware timing,
                 edge stamps and MCU inputs resolve to it, and ngspice steps at
                 most L and lands on every multiple of it. Run configuration:
                 changing it changes results (ADR-003 D2)
  --sample-rate  nets.csv and nets.vcd sample rate (default 100kHz). Samples
                 never change the grant partition; inside a grant analog nets
                 are interpolated between solver points and digital nets read
                 from the edge trace
  --seed         Renode emulation seed (default 0)
  --renode       path to the renode launcher (default: $BB_RENODE, PATH, ~/.local/bin)
  --verify       when to cross-check Renode's virtual time and pin states against
                 the engine: every (each grant), edges (grants with an edge or
                 input, and the end; default) or final (end only). Pure reads:
                 outputs are identical in every mode
  --no-verify    alias for --verify final
  --engine-order registration order: mcu-first (default) or analog-first. The
                 advance order comes from the bindings, so outputs are
                 identical either way (ADR-003 D3; a test knob)
  --lookahead    CPU lookahead for boards with a feedback loop (ADR-003 D5):
                 on (the default whenever the lookahead plugin is loaded) or
                 off. With on, grants grow past one Renode quantum while the
                 MCU sleeps in WFI with nothing pending and promises to stay
                 quiet until its next timer event; the promise is audited and
                 a broken one fails the run. Changes only the grant records,
                 never the results: off is the one-cell reference. Such
                 boards load Renode's lookahead plugin in both modes
  --lookahead-plugin
                 auto (default: boards with a feedback loop), always or never.
                 The plugin is inert, so outputs are identical (a test knob)
  --adc-push     when an adc_in pin's value reaches the MCU's ADC (ADR-003
                 D6): change (default), at the lattice points where its whole
                 millivolts change, which is all Renode's ADC converts; or
                 every lattice point, with the value in whole microvolts
                 (the reference of the equivalence gate). The MCU sees the
                 same conversions either way (a test knob)
  --renode-pool  env (default): lease a pre-warmed Renode from the pool in
                 $BB_RENODE_POOL when one is idle (`bb pool run`, ADR-004),
                 else start Renode fresh; off: always fresh. A held run
                 (held, or auto, the default, on an eligible one-cell run)
                 and a --gdb run always start fresh. Never changes the
                 outputs
  --renode-drive auto (default), held or run-for: how Renode is advanced.
                 run-for runs one RUN_FOR per advance. held (one-cell runs
                 only: --max-quantum equal to --renode-quantum, or a
                 feedback board with lookahead off; not with --gdb or a
                 brown-out input; a held run never leases from the pool)
                 runs one RUN_FOR per chunk of cells and holds Renode at
                 every lattice point by External Control's time-elapsed
                 callback; auto picks held when the run may use it, else
                 run-for. Never changes the outputs (ADR-003 Amendment 13).
                 A held run, auto's included, fails if something other than
                 bb resets the machine (a firmware reset or a watchdog),
                 which run-for completes: use --renode-drive run-for there
  --uart-log     on (default) or off: on the nRF52840, every line the firmware
                 writes to UARTE0/1 becomes an info log record at the time of
                 its last byte (ADR-008 D8)
  --gdb          debug the firmware with GDB: a GDB remote server on
                 127.0.0.1:<port> (0: a free port; printed) in front of
                 Renode's stub (ADR-008 D10). `target remote :<port>`. Forces
                 lookahead off, starts Renode fresh (no pool). Attaching,
                 halting, reading registers and RAM and detaching change no
                 output; a breakpoint or watchpoint stop, a step, a write or a
                 peripheral read can, and the first one marks the run (a
                 warn log record; run.json debug: true for a --gdb project
                 run). Never compare a marked run against a reference.
                 Virtual time stops while the CPU is halted; no grant runs
                 past it
  --gdb-wait     on (default): the CPU waits at reset until a debugger has
                 attached and continued (or detached), like QEMU's -S; off:
                 the run starts at once and a debugger may attach at any
                 time (the CPU halts at its next slice boundary)
  --inspect      with --gdb, on a project: while the run lasts, serve a
                 read-only view of the board at
                 http://127.0.0.1:<port>/<token>/ (0: a free port; the URL
                 with its per-run token is printed). Its KiCad sheets with
                 each pin labelled by its net's value at the last exchange,
                 coloured by the run's assertions, each board's layout where
                 it has one (its .kicad_pcb, from the front and the back)
                 with its pads and copper coloured the same way or by
                 voltage, and the CPU's halt (reason, virtual time, PC and
                 symbol), for reading while GDB holds the CPU (ADR-017).
                 Reads only: the outputs are those of the same run without
                 it, and run.json does not record it. Like --gdb, it runs
                 on the run-for drive (--renode-drive held is refused;
                 auto, the default, picks run-for)
  --ngspice-watchdog
                 <points per cell>,<points without progress> (default
                 200000,10000): ngspice's progress watchdog (ADR-015 D1). A
                 lattice cell that takes more accepted solver points, or more
                 consecutive points that do not advance the time by a whole
                 fs, fails the run with NoProgress:ngspice instead of hanging.
                 Counts, not wall time, so the failure is deterministic; a
                 board that needs more says so here (recorded in run.json)
  --ngspice-lattice-snap
                 on (default) or off: ngspice's lattice snap (ADR-015
                 Amendment 4). A solver step that would land just short of
                 the grant or the next lattice point lands on it. off is the
                 step clamp before H2, kept only to reproduce the SAADC stall
                 (make ngspice-stall); it changes results (recorded in
                 run.json as ngspice_lattice_snap: \"off\")";

struct RunArgs {
    /// `--netlist`: a Phase 0 board file; `None`: a project.
    netlist: Option<PathBuf>,
    firmware: Option<PathBuf>,
    target: Option<String>,
    project: Option<PathBuf>,
    bench: Option<PathBuf>,
    /// `--fidelity` as given; `None`: the bench's, else `fast` (ADR-009 D1).
    fidelity: Option<String>,
    allow_unqualified: Vec<String>,
    /// `--elaborate-only`: write deck.cir and run.json, run nothing.
    elaborate_only: bool,
    duration: Time,
    probes: Vec<String>,
    out: PathBuf,
    max_quantum: Time,
    renode_quantum: Time,
    sample_period: Time,
    seed: i32,
    renode: Option<PathBuf>,
    verify: Verify,
    engine_order: EngineOrder,
    /// `--lookahead`; `None` = the default, on whenever the plugin is
    /// loaded (ADR-003 plan step 8).
    lookahead: Option<bool>,
    plugin: PluginMode,
    adc_push: AdcPush,
    /// `--renode-pool env` (true, the default) or `off`.
    renode_pool: bool,
    /// `--renode-drive` (ADR-003 Amendment 13).
    renode_drive: DriveChoice,
    /// `--renode-transport` (the librenode trial, hidden from the usage),
    /// else `BB_RENODE_TRANSPORT`, else `tcp`.
    renode_transport: Transport,
    /// `--uart-log on` (true, the default) or `off` (ADR-008 D8).
    uart_log: bool,
    /// `--gdb <port>` (ADR-008 D10).
    gdb: Option<u16>,
    /// `--gdb-wait on` (true, the default) or `off`.
    gdb_wait: bool,
    /// `--inspect <port>` (ADR-017 D1).
    inspect: Option<u16>,
    /// `--ngspice-watchdog` (ADR-015 D1).
    watchdog: Watchdog,
    /// `--ngspice-lattice-snap on` (true, the default) or `off` (ADR-015
    /// Amendment 4).
    lattice_snap: bool,
    /// `--assert` files (ADR-010 Amendment 3).
    asserts: Vec<PathBuf>,
    /// `--image <instance>=<file>`: a project's image in place of
    /// `[targets]` (ADR-010 D8, Amendment 5).
    images: Vec<(String, PathBuf)>,
    /// `--pi-oe fixed` (ADR-009 D5): `oe = 1` on every pi digital_out.
    pi_oe_fixed: bool,
    /// `--operating-point` (ADR-009 G9): solve the deck's DC operating
    /// point, every pi digital_out high-Z, and stop.
    operating_point: bool,
    /// `--limits` (ADR-009 D3): a project's package limits as assertions at
    /// fast too.
    limits: bool,
}

/// `--ngspice-watchdog <points per cell>,<points without progress>`.
fn parse_watchdog(s: &str) -> Result<Watchdog, String> {
    let (a, b) = s
        .split_once(',')
        .ok_or_else(|| format!("{s:?}: expected <points per cell>,<points without progress>"))?;
    let n = |x: &str| {
        x.trim()
            .parse::<u64>()
            .ok()
            .filter(|&v| v > 0)
            .ok_or_else(|| format!("{s:?}: {x:?} is not a positive integer"))
    };
    Ok(Watchdog {
        max_points_per_cell: n(a)?,
        max_points_without_progress: n(b)?,
    })
}

fn parse_adc_push(s: &str) -> Result<AdcPush, String> {
    match s {
        "change" => Ok(AdcPush::OnChange),
        "every" => Ok(AdcPush::EveryLattice),
        _ => Err(format!("{s:?}: expected change or every")),
    }
}

/// When to load Renode's lookahead plugin (`--lookahead-plugin`). The plugin
/// is inert (ADR-003 step 5), so the choice must not change any output.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum PluginMode {
    /// Boards whose binding graph has a feedback loop.
    Auto,
    Always,
    Never,
}

impl std::str::FromStr for PluginMode {
    type Err = String;
    fn from_str(s: &str) -> Result<PluginMode, String> {
        match s {
            "auto" => Ok(PluginMode::Auto),
            "always" => Ok(PluginMode::Always),
            "never" => Ok(PluginMode::Never),
            _ => Err(format!("{s:?}: expected auto, always or never")),
        }
    }
}

fn parse_on_off(s: &str) -> Result<bool, String> {
    match s {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("{s:?}: expected on or off")),
    }
}

/// `--renode-drive` (ADR-003 Amendment 13): how Renode is advanced. The
/// drive never changes the outputs.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum DriveChoice {
    /// `run-for`: one `RUN_FOR` per advance.
    RunFor,
    /// `held`: Renode's held drive; refused before any engine starts and
    /// before any output is written when the run may not use it.
    Held,
    /// `auto` (the default since held step 3, ADR-003 Amendment 15):
    /// `held` when the run may use it, else `run-for`.
    Auto,
}

impl DriveChoice {
    /// The option's value as written.
    fn as_str(self) -> &'static str {
        match self {
            DriveChoice::RunFor => "run-for",
            DriveChoice::Held => "held",
            DriveChoice::Auto => "auto",
        }
    }
}

impl std::str::FromStr for DriveChoice {
    type Err = String;
    fn from_str(s: &str) -> Result<DriveChoice, String> {
        match s {
            "run-for" => Ok(DriveChoice::RunFor),
            "held" => Ok(DriveChoice::Held),
            "auto" => Ok(DriveChoice::Auto),
            _ => Err(format!("{s:?}: expected auto, held or run-for")),
        }
    }
}

/// The Renode drive of a run (ADR-003 Amendment 13, "Selection"), from the
/// choice and the run's facts, by the engine's predicate
/// ([`bb_cpu_renode::held_eligible`]). Returns the drive and, for `auto` on
/// a one-cell run that another clause keeps on `run-for`, the line that
/// says so on stderr; a run that is not one-cell is simply `run-for` under
/// `auto`. An explicit `held` that fails the predicate is an error with the
/// reason and its remedy.
fn select_drive(
    choice: DriveChoice,
    facts: &HeldFacts,
) -> Result<(RenodeDrive, Option<String>), String> {
    match (choice, held_eligible(facts)) {
        (DriveChoice::RunFor, _) => Ok((RenodeDrive::RunFor, None)),
        (DriveChoice::Held | DriveChoice::Auto, Ok(())) => Ok((RenodeDrive::Held, None)),
        (DriveChoice::Held, Err(r)) => Err(format!(
            "--renode-drive held: {r}; {} (ADR-003 Amendment 13)",
            r.remedy()
        )),
        (DriveChoice::Auto, Err(HeldRefusal::NotOneCell)) => Ok((RenodeDrive::RunFor, None)),
        (DriveChoice::Auto, Err(r)) => Ok((
            RenodeDrive::RunFor,
            Some(format!("bb run: Renode drive run-for (auto: {r})")),
        )),
    }
}

/// `--gdb` and `--inspect` on the CPU engine's configuration. `--inspect`
/// needs `--gdb`, and `--gdb` keeps the `RUN_FOR` drive (ADR-003 Amendment
/// 13), so an inspected run always runs on it: [`select_drive`] refuses
/// `held` and `auto` picks `run-for`. On a one-cell run that is `--gdb`'s
/// clause, and `auto` says why. On a run that is not one-cell (an acyclic
/// board at bb's defaults: `--gdb` turns the kernel's lookahead off, which
/// makes only a feedback board one-cell), the predicate's first clause
/// comes first, and `auto` picks `run-for` without a line, as on every run
/// that is not one-cell.
fn set_debug(rcfg: &mut RenodeConfig, a: &RunArgs) {
    rcfg.gdb = a.gdb.map(|port| bb_cpu_renode::gdb::GdbConfig {
        port,
        wait: a.gdb_wait,
    });
    // ADR-017 D3, D4: the stop view and the grant mirror, for --inspect.
    rcfg.inspect = a.inspect.is_some();
}

/// Registration order of the two engines (`--engine-order`). It must not
/// change any output (ADR-003 D3); the option exists for that gate.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum EngineOrder {
    McuFirst,
    AnalogFirst,
}

impl std::str::FromStr for EngineOrder {
    type Err = String;
    fn from_str(s: &str) -> Result<EngineOrder, String> {
        match s {
            "mcu-first" => Ok(EngineOrder::McuFirst),
            "analog-first" => Ok(EngineOrder::AnalogFirst),
            _ => Err(format!("{s:?}: expected mcu-first or analog-first")),
        }
    }
}

/// Parse `<number>[.<frac>]<unit>` with unit Hz, kHz, MHz or GHz into an exact
/// sample period in femtoseconds.
fn parse_rate(s: &str) -> Result<Time, String> {
    let t = s.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .ok_or_else(|| format!("sample rate {s:?}: missing unit (Hz, kHz, MHz, GHz)"))?;
    let (num, unit) = t.split_at(split);
    let mult: u128 = match unit {
        "Hz" => 1,
        "kHz" => 1_000,
        "MHz" => 1_000_000,
        "GHz" => 1_000_000_000,
        _ => return Err(format!("sample rate {s:?}: unknown unit {unit:?}")),
    };
    let (i, f) = num.split_once('.').unwrap_or((num, ""));
    if (i.is_empty() && f.is_empty()) || f.contains('.') {
        return Err(format!("sample rate {s:?}: bad number"));
    }
    let digits: u128 = format!("{i}{f}")
        .parse()
        .map_err(|_| format!("sample rate {s:?}: bad number"))?;
    let scale = 10u128
        .checked_pow(u32::try_from(f.len()).map_err(|_| "too many digits".to_string())?)
        .ok_or_else(|| format!("sample rate {s:?}: too many digits"))?;
    // period = 1 / (digits / scale * mult) s = scale * 1e15 / (digits * mult) fs
    let den = digits
        .checked_mul(mult)
        .filter(|d| *d > 0)
        .ok_or_else(|| format!("sample rate {s:?} must be > 0"))?;
    let num = scale * 1_000_000_000_000_000u128;
    if !num.is_multiple_of(den) {
        return Err(format!(
            "sample rate {s:?}: period is not a whole number of femtoseconds"
        ));
    }
    let fs = u64::try_from(num / den).map_err(|_| format!("sample rate {s:?} too low"))?;
    Ok(Time::from_fs(fs))
}

fn need<T>(o: Option<T>, n: &str) -> Result<T, String> {
    o.ok_or_else(|| format!("{n} is required"))
}

/// The rungs a run can be at (ADR-009 D1): `fast` and, from milestone P1,
/// `pi`. `si` and `em` are Phase 3's.
fn check_fidelity(f: &str) -> Result<(), String> {
    match f {
        "fast" | "pi" => Ok(()),
        "si" | "em" => Err(format!(
            "{f}: the {f} rung is not implemented (Phase 3); this build runs fast and pi"
        )),
        _ => Err(format!("{f:?}: expected fast or pi")),
    }
}

fn parse_args(args: &[String]) -> Result<RunArgs, String> {
    // The unit tests read no environment (BB_RENODE_TRANSPORT): they pass
    // their own to parse_args_env.
    // A non-UTF-8 value is kept (lossily): it then fails to parse, never
    // silently counts as unset.
    #[cfg(not(test))]
    let env = |k: &str| std::env::var_os(k).map(|v| v.to_string_lossy().into_owned());
    #[cfg(test)]
    let env = |_: &str| None;
    parse_args_env(args, env)
}

/// [`parse_args`] with the environment read through `env` (the tests pass
/// their own).
fn parse_args_env(
    args: &[String],
    env: impl Fn(&str) -> Option<String>,
) -> Result<RunArgs, String> {
    let mut netlist = None;
    let mut firmware = None;
    let mut target = None;
    let mut project = None;
    let mut bench = None;
    let mut fidelity: Option<String> = None;
    let mut allow_unqualified = Vec::new();
    let mut elaborate_only = false;
    let mut duration = None;
    let mut probes = Vec::new();
    let mut out = None;
    let mut max_quantum = Time::from_ms(10);
    let mut renode_quantum = Time::from_us(10);
    let mut sample_period = Time::from_us(10);
    let mut seed = 0i32;
    let mut renode = None;
    let mut verify = Verify::Edges;
    let mut engine_order = EngineOrder::McuFirst;
    let mut lookahead = None;
    let mut plugin = PluginMode::Auto;
    let mut adc_push = AdcPush::OnChange;
    let mut uart_log = true;
    let mut renode_pool = true;
    let mut renode_drive = DriveChoice::Auto;
    let mut renode_transport = None;
    let mut gdb = None;
    let mut gdb_wait = None;
    let mut inspect = None;
    let mut watchdog = Watchdog::default();
    let mut lattice_snap = true;
    let mut asserts = Vec::new();
    let mut images: Vec<(String, PathBuf)> = Vec::new();
    let mut pi_oe_fixed = false;
    let mut operating_point = false;
    let mut limits = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match a.as_str() {
            "--netlist" => netlist = Some(PathBuf::from(val(a)?)),
            "--firmware" => firmware = Some(PathBuf::from(val(a)?)),
            "--target" => target = Some(val(a)?),
            "--project" => project = Some(PathBuf::from(val(a)?)),
            "--bench" => bench = Some(PathBuf::from(val(a)?)),
            "--assert" => asserts.push(PathBuf::from(val(a)?)),
            "--image" => {
                let v = val(a)?;
                let (inst, file) = v
                    .split_once('=')
                    .filter(|(i, f)| !i.is_empty() && !f.is_empty())
                    .ok_or_else(|| format!("--image {v:?}: expected <instance>=<file.elf>"))?;
                if images.iter().any(|(i, _)| i == inst) {
                    return Err(format!("--image {inst}: given twice"));
                }
                images.push((inst.to_string(), PathBuf::from(file)));
            }
            "--fidelity" => fidelity = Some(val(a)?),
            "--allow-unqualified" => allow_unqualified.push(val(a)?),
            "--elaborate-only" => elaborate_only = true,
            "--operating-point" => operating_point = true,
            "--limits" => limits = true,
            "--pi-oe" => {
                pi_oe_fixed = match val(a)?.as_str() {
                    "pin-cnf" => false,
                    "fixed" => true,
                    v => return Err(format!("--pi-oe: {v:?}: expected pin-cnf or fixed")),
                }
            }
            "--for" => duration = Some(val(a)?.parse::<Time>().map_err(|e| format!("--for: {e}"))?),
            "--probe" => {
                let v = val(a)?;
                let net = v
                    .strip_prefix("net:")
                    .filter(|n| !n.is_empty())
                    .ok_or_else(|| format!("--probe {v:?}: expected net:<NET>"))?;
                if probes.iter().any(|p: &String| p == net) {
                    return Err(format!("--probe {v}: given twice"));
                }
                probes.push(net.to_string());
            }
            "--out" => out = Some(PathBuf::from(val(a)?)),
            "--max-quantum" => {
                max_quantum = val(a)?
                    .parse::<Time>()
                    .map_err(|e| format!("--max-quantum: {e}"))?
            }
            "--renode-quantum" => {
                renode_quantum = val(a)?
                    .parse::<Time>()
                    .map_err(|e| format!("--renode-quantum: {e}"))?
            }
            "--sample-rate" => sample_period = parse_rate(&val(a)?)?,
            "--seed" => {
                seed = val(a)?
                    .parse()
                    .map_err(|_| "--seed: expected an i32".to_string())?
            }
            "--renode" => renode = Some(PathBuf::from(val(a)?)),
            "--verify" => verify = val(a)?.parse().map_err(|e| format!("--verify: {e}"))?,
            "--no-verify" => verify = Verify::Final,
            "--engine-order" => {
                engine_order = val(a)?
                    .parse()
                    .map_err(|e| format!("--engine-order: {e}"))?
            }
            "--lookahead" => {
                lookahead = Some(parse_on_off(&val(a)?).map_err(|e| format!("--lookahead: {e}"))?)
            }
            "--lookahead-plugin" => {
                plugin = val(a)?
                    .parse()
                    .map_err(|e| format!("--lookahead-plugin: {e}"))?
            }
            "--adc-push" => {
                adc_push = parse_adc_push(&val(a)?).map_err(|e| format!("--adc-push: {e}"))?
            }
            "--uart-log" => {
                uart_log = match val(a)?.as_str() {
                    "on" => true,
                    "off" => false,
                    v => return Err(format!("--uart-log: {v:?}: expected on or off")),
                }
            }
            "--gdb" => {
                gdb = Some(
                    val(a)?
                        .parse::<u16>()
                        .map_err(|_| "--gdb: expected a TCP port (0-65535)".to_string())?,
                )
            }
            "--gdb-wait" => {
                gdb_wait = Some(parse_on_off(&val(a)?).map_err(|e| format!("--gdb-wait: {e}"))?)
            }
            "--inspect" => {
                inspect = Some(
                    val(a)?
                        .parse::<u16>()
                        .map_err(|_| "--inspect: expected a TCP port (0-65535)".to_string())?,
                )
            }
            "--ngspice-watchdog" => {
                watchdog =
                    parse_watchdog(&val(a)?).map_err(|e| format!("--ngspice-watchdog: {e}"))?
            }
            "--ngspice-lattice-snap" => {
                lattice_snap =
                    parse_on_off(&val(a)?).map_err(|e| format!("--ngspice-lattice-snap: {e}"))?
            }
            "--renode-pool" => {
                renode_pool = match val(a)?.as_str() {
                    "env" => true,
                    "off" => false,
                    v => return Err(format!("--renode-pool: {v:?}: expected env or off")),
                }
            }
            "--renode-drive" => {
                renode_drive = val(a)?
                    .parse()
                    .map_err(|e| format!("--renode-drive: {e}"))?
            }
            // The librenode trial (bb_cpu_renode::inproc): not in the usage.
            "--renode-transport" => {
                renode_transport = Some(
                    val(a)?
                        .parse::<Transport>()
                        .map_err(|e| format!("--renode-transport: {e}"))?,
                )
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let duration: Time = need(duration, "--for")?;
    if duration.is_zero() {
        return Err("--for must be > 0".into());
    }
    if renode_quantum.is_zero() || !renode_quantum.as_fs().is_multiple_of(1_000_000) {
        return Err("--renode-quantum must be a positive whole number of ns".into());
    }
    if max_quantum.is_zero() || !max_quantum.as_fs().is_multiple_of(renode_quantum.as_fs()) {
        return Err(format!(
            "--max-quantum {max_quantum} must be a positive multiple of --renode-quantum {renode_quantum}"
        ));
    }
    if !duration.as_fs().is_multiple_of(renode_quantum.as_fs()) {
        return Err(format!(
            "--for {duration} must be a multiple of --renode-quantum {renode_quantum}"
        ));
    }
    if netlist.is_some() {
        if probes.is_empty() {
            return Err("at least one --probe is required".into());
        }
        if project.is_some() || bench.is_some() || !allow_unqualified.is_empty() {
            return Err(
                "--project, --bench and --allow-unqualified are for projects, not --netlist".into(),
            );
        }
        need(firmware.as_ref(), "--firmware")?;
        need(target.as_ref(), "--target")?;
        if !images.is_empty() {
            return Err(
                "--image is for a project; a board file takes --firmware and --target".into(),
            );
        }
    } else if firmware.is_some() || target.is_some() {
        return Err(
            "a project takes its firmware and target from bb.toml [targets] (`bb flash`, ADR-007 D7);              --firmware and --target are for --netlist"
                .into(),
        );
    }
    if let Some(f) = &fidelity {
        check_fidelity(f).map_err(|e| format!("--fidelity {e}"))?;
        if netlist.is_some() && f != "fast" && !operating_point {
            return Err(format!(
                "--fidelity {f}: a board file's SPICE body has no views to choose a rung for \
                 (the fidelity dial selects a project's package views, ADR-009 D1)"
            ));
        }
    }
    if lookahead == Some(true) && plugin == PluginMode::Never {
        return Err("--lookahead on needs the lookahead plugin (--lookahead-plugin never)".into());
    }
    if gdb.is_some() && lookahead == Some(true) {
        return Err(
            "--gdb forces lookahead off: a debugger-halted CPU breaks the lookahead promises \
             (ADR-008 D10)"
                .into(),
        );
    }
    if gdb.is_none() && gdb_wait.is_some() {
        return Err("--gdb-wait needs --gdb".into());
    }
    // The librenode trial: the option, else the variable, else tcp.
    let renode_transport = match renode_transport {
        Some(t) => t,
        None => match env(bb_cpu_renode::inproc::TRANSPORT_ENV).filter(|v| !v.is_empty()) {
            Some(v) => v
                .parse::<Transport>()
                .map_err(|e| format!("{}: {e}", bb_cpu_renode::inproc::TRANSPORT_ENV))?,
            None => Transport::Tcp,
        },
    };
    if renode_transport == Transport::Inproc && gdb.is_some() {
        return Err(bb_cpu_renode::inproc::GDB_REFUSAL.to_string());
    }
    // ADR-017 D1: the board inspector shows a project's board while GDB
    // holds the CPU.
    if let Some(ip) = inspect {
        if gdb.is_none() {
            return Err(
                "--inspect needs --gdb: it shows the board while the firmware is halted (ADR-017 D1)"
                    .into(),
            );
        }
        if netlist.is_some() {
            return Err(
                "--inspect: a board file has neither a schematic nor board.bbm; the inspector \
                 shows a project (ADR-017 D1)"
                    .into(),
            );
        }
        if elaborate_only || operating_point {
            return Err(format!(
                "--inspect: {} starts no run, so there is nothing to inspect (ADR-017 D1)",
                if elaborate_only {
                    "--elaborate-only"
                } else {
                    "--operating-point"
                }
            ));
        }
        if ip != 0 && gdb == Some(ip) {
            return Err(format!(
                "--inspect {ip}: the same port as --gdb; give another, or 0 for a free one \
                 (ADR-017 D1)"
            ));
        }
    }
    if limits && netlist.is_some() {
        return Err(
            "--limits: a project's package limits (ADR-009 D3); a board file has none".into(),
        );
    }
    Ok(RunArgs {
        netlist,
        firmware,
        target,
        project,
        bench,
        fidelity,
        allow_unqualified,
        elaborate_only,
        duration,
        probes,
        out: need(out, "--out")?,
        max_quantum,
        renode_quantum,
        sample_period,
        seed,
        renode,
        verify,
        engine_order,
        lookahead,
        plugin,
        adc_push,
        renode_pool,
        renode_drive,
        renode_transport,
        uart_log,
        gdb,
        gdb_wait: gdb_wait.unwrap_or(true),
        inspect,
        watchdog,
        lattice_snap,
        asserts,
        images,
        pi_oe_fixed,
        operating_point,
        limits,
    })
}

/// Output writers buffer 1 MiB: every write(2) to a slow file system
/// (WSL's /mnt/c: up to ~10 ms each under host load) is paid during the
/// simulation, and an 8 KiB buffer made ~200 of them for the spike's
/// nets.csv (ADR-004 Amendment 7). The bytes written are the same.
const OUTPUT_BUFFER: usize = 1 << 20;

fn create(path: &PathBuf) -> Result<BufWriter<File>, String> {
    File::create(path)
        .map(|f| BufWriter::with_capacity(OUTPUT_BUFFER, f))
        .map_err(|e| format!("create {}: {e}", path.display()))
}

/// One loading `adc_in` (ADR-008 D7) and its generated glue.
struct LoadGlue {
    /// The bound pin (`P0.02`) and its circuit net (the pad).
    pin: String,
    net: String,
    /// The SAADC input.
    channel: i32,
    /// The CPU engine's toggle output (`P0.02#smp`), its kernel net
    /// (`U1.P0.02#smp`) and the full name `U1.P0.02#smp`.
    cpu_pin: String,
    kernel_net: String,
    cpu_pin_full: String,
    /// The generated glue net the toggle drives (`__smp_U1_P0_02`) and the
    /// view's observe node (`__hold_U1_P0_02`).
    smp_node: String,
    hold_node: String,
    /// The package and its pin_load view.
    package: String,
    view: String,
}

/// A CPU state output's drive into its supply_load state node (ADR-009
/// D4, glue rule 12): 0 V / 1 V, 1 ns edges, no output resistance (the
/// view's B source reads the node).
const STATE_DRIVE: bbcore::DigitalOut = bbcore::DigitalOut {
    voh: 1.0,
    vol: 0.0,
    rise: Time::from_ns(1),
    fall: Time::from_ns(1),
    zout: 0.0,
};

/// The `#smp` toggle's drive into its glue net (ADR-008 D7): 0 V / 1 V,
/// 1 ns edges, no output resistance (the view's edge detector is the only
/// load).
const SMP_DRIVE: bbcore::DigitalOut = bbcore::DigitalOut {
    voh: 1.0,
    vol: 0.0,
    rise: Time::from_ns(1),
    fall: Time::from_ns(1),
    zout: 0.0,
};

/// A name with every character other than an ASCII letter or digit
/// replaced by `_` (glue rule 3).
fn spice_name(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// The loading `adc_in` bindings of a board (ADR-008 D7).
fn load_glue(board: &board::Board, pins: &[&board::PinBinding]) -> Result<Vec<LoadGlue>, String> {
    let mut out = Vec::new();
    for p in pins {
        let PinKind::Adc {
            net,
            channel,
            load: Some(view),
            ..
        } = &p.kind
        else {
            continue;
        };
        let part = board
            .parts
            .iter()
            .find(|x| x.reference == p.part)
            .ok_or_else(|| format!("{}: no part {}", p.pin, p.part))?;
        let package = part
            .package
            .clone()
            .ok_or_else(|| format!("{}.{}: load={view} needs a package part", p.part, p.pin))?;
        let id = spice_name(&format!("{}_{}", p.part, p.pin));
        out.push(LoadGlue {
            pin: p.pin.clone(),
            net: net.clone(),
            channel: *channel,
            cpu_pin: format!("{}#smp", p.pin),
            kernel_net: format!("{}.{}#smp", p.part, p.pin),
            cpu_pin_full: format!("{}.{}#smp", p.part, p.pin),
            smp_node: format!("__smp_{id}"),
            hold_node: format!("__hold_{id}"),
            package,
            view: view.clone(),
        });
    }
    Ok(out)
}

/// The run's kernel bindings (without the analog probes): the MCU's pins
/// and loads in the Phase 0 order, then the device pins (ADR-006 D7,
/// Amendment 6; spec/package.md section 12). `direct` maps a directly routed
/// input's kernel net to its driver's (`devices::direct_inputs`).
fn engine_binds(
    mcu_pins: &[&board::PinBinding],
    dev_pins: &[&board::PinBinding],
    loads: &[LoadGlue],
    direct: &std::collections::BTreeMap<String, String>,
    stim: &elab::Stimulus,
    digital_only: &std::collections::BTreeSet<String>,
) -> Vec<devices::Bind> {
    use devices::{Bind, ANALOG, BENCH, CPU, DEVICES};
    let bench_mcu = stim.mcu_pins();
    let b = |engine, pin: &str, net: &str, dir| Bind {
        engine,
        pin: pin.to_string(),
        net: net.to_string(),
        dir,
    };
    // An output on a digital-only net (ADR-014 D4) has no glue: the analog
    // engine does not consume it.
    let glued = |k: &PinKind| !matches!(k, PinKind::Out { net, .. } if digital_only.contains(net));
    let mut out = Vec::new();
    for p in mcu_pins {
        let k = p.kernel_net();
        match p.kind {
            PinKind::Out { .. } if !glued(&p.kind) => {
                out.push(b(CPU, &p.pin, &k, Direction::Output));
            }
            PinKind::Out { .. } => {
                out.push(b(CPU, &p.pin, &k, Direction::Output));
                out.push(b(ANALOG, &k, &k, Direction::Input));
            }
            PinKind::OutUnconnected => out.push(b(CPU, &p.pin, &k, Direction::Output)),
            PinKind::In { .. } if direct.contains_key(&k) => {
                out.push(b(CPU, &p.pin, &direct[&k], Direction::Input));
            }
            // A bench stimulus into the MCU (ADR-010 D4): the bench engine
            // drives the pin's kernel net; the circuit net is not read.
            PinKind::In { .. } if bench_mcu.contains(&k) => {
                out.push(b(BENCH, &k, &k, Direction::Output));
                out.push(b(CPU, &p.pin, &k, Direction::Input));
            }
            PinKind::In { .. } | PinKind::Adc { .. } => {
                out.push(b(ANALOG, &k, &k, Direction::Output));
                out.push(b(CPU, &p.pin, &k, Direction::Input));
            }
        }
    }
    // The bench engine's sources in the circuit (a triggered action, its
    // `Drive::Timed` input of the analog engine) and its trigger inputs.
    for s in &stim.analog {
        out.push(b(BENCH, s, s, Direction::Output));
        out.push(b(ANALOG, s, s, Direction::Input));
    }
    let mut seen = std::collections::BTreeSet::new();
    for t in &stim.triggers {
        if seen.insert(t.input.clone()) {
            out.push(b(BENCH, &t.input, &t.input, Direction::Input));
        }
    }
    for l in loads {
        out.push(b(CPU, &l.cpu_pin, &l.kernel_net, Direction::Output));
        out.push(b(ANALOG, &l.kernel_net, &l.kernel_net, Direction::Input));
    }
    // The device engine's pins are `<ref>.<pin>`, its kernel nets too.
    for p in dev_pins {
        let k = p.kernel_net();
        match p.kind {
            PinKind::Out { .. } if !glued(&p.kind) => {
                out.push(b(DEVICES, &k, &k, Direction::Output));
            }
            PinKind::Out { .. } => {
                out.push(b(DEVICES, &k, &k, Direction::Output));
                out.push(b(ANALOG, &k, &k, Direction::Input));
            }
            PinKind::OutUnconnected => out.push(b(DEVICES, &k, &k, Direction::Output)),
            PinKind::In { .. } if direct.contains_key(&k) => {
                out.push(b(DEVICES, &k, &direct[&k], Direction::Input));
            }
            PinKind::In { .. } | PinKind::Adc { .. } => {
                out.push(b(ANALOG, &k, &k, Direction::Output));
                out.push(b(DEVICES, &k, &k, Direction::Input));
            }
        }
    }
    out
}

/// The SPICE text of the loads (glue rule 9, ADR-008 D7): the pin_load
/// views' definitions, then one instance per load, its ports in the view's
/// order (pad: the pin's net; ctrl: the toggle's glue net; observe: the
/// hold node; pin: the net of that package pin's binding, which for the
/// SAADC's `VDD` is the VDD input's `adc_in`), with the view's params.
fn load_deck(board: &board::Board, loads: &[LoadGlue]) -> Result<String, String> {
    use bbpkg::package::Port;
    let mut views: Vec<(String, String)> = Vec::new();
    let mut instances = Vec::new();
    for l in loads {
        let pkg = board
            .packages
            .iter()
            .find(|p| p.part.id == l.package)
            .ok_or_else(|| format!("package {} not loaded", l.package))?;
        let v = pkg
            .part
            .analog
            .iter()
            .find(|v| v.name == l.view && v.kind == "pin_load")
            .ok_or_else(|| format!("{}: no pin_load view {}", l.package, l.view))?;
        let path = pkg.dir.join(&v.file);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("{}: {}: {e}", l.package, path.display()))?;
        let label = format!("{}:{}", l.package, l.view);
        if !views.iter().any(|(n, _)| *n == label) {
            views.push((label, text));
        }
        let mut nodes = Vec::new();
        for port in &v.ports {
            nodes.push(match port {
                Port::Pad => l.net.clone(),
                Port::Ctrl { .. } => l.smp_node.clone(),
                Port::Observe { .. } => l.hold_node.clone(),
                Port::OtherPin { pin } => board
                    .pins
                    .iter()
                    .find(|b| b.pin == *pin && matches!(b.kind, PinKind::Adc { .. }))
                    .and_then(|b| match &b.kind {
                        PinKind::Adc { net, .. } => Some(net.clone()),
                        _ => None,
                    })
                    .ok_or_else(|| {
                        format!(
                            "{}: the load view {} needs the net of pin {pin}: bind it \
                             (`*bb pin <part>.{pin} net=<net> model=adc_in vref=<V>`, the SAADC's \
                             {pin} input)",
                            l.pin, l.view
                        )
                    })?,
                Port::Pin(n) => {
                    return Err(format!("{}: a circuit port {n} in a pin_load view", l.view))
                }
                Port::State { state } => {
                    return Err(format!(
                        "{}: a supply_load state port #{state} in a pin_load view",
                        l.view
                    ))
                }
            });
        }
        let params: String = v
            .params
            .iter()
            .map(|(k, val)| format!(" {k}={}", spice_value(val)))
            .collect();
        instances.push(format!(
            "X_bbload_{} {} {}{}{}",
            spice_name(l.cpu_pin_full.trim_end_matches("#smp")),
            nodes.join(" "),
            v.subckt,
            if params.is_empty() { "" } else { " params:" },
            params
        ));
    }
    let defs = bbpkg::spice::assemble(&views)?;
    Ok(format!(
        "* bb: loading adc_in (ADR-008 D7, glue rule 9)\n{defs}\n{}\n",
        instances.join("\n")
    ))
}

/// The pi glue of one MCU `digital_out` (ADR-009 D5) whose `oe` is the
/// pin's `PIN_CNF.DIR`: the CPU engine's `<pin>#oe` output and its kernel
/// net, which drives the glue's `oe` source.
struct PiOe {
    cpu_pin: String,
    kernel_net: String,
}

/// The `oe` and level drives of the pi glue: 0 V / 1 V control nodes ramped
/// over the output's own rise and fall, no output resistance (the B sources
/// are the only load).
fn unit_drive(m: &bbcore::DigitalOut) -> bbcore::DigitalOut {
    bbcore::DigitalOut {
        voh: 1.0,
        vol: 0.0,
        rise: m.rise,
        fall: m.fall,
        zout: 0.0,
    }
}

/// The pi glue of the MCU's `digital_out` pins (ADR-009 D5, milestone P2;
/// glue rule 11 of spec/pin-model.md), in pin order: per pin the ramped
/// level `s` and the output enable `oe` as control nodes, two linear B
/// conductances of `zout` to the rail and to the low side, and the high-Z
/// leakage `rhiz` to the low side:
///
/// ```text
/// V_bb_<id>     __pi_s_<id>  0 dc 0 external
/// V_bb_<id>_oe  __pi_oe_<id> 0 dc 0 external      (PIN_CNF.DIR; fixed: dc 1)
/// B_bb_<id>_hi  <rail> <net> I = V(__pi_oe_<id>)*V(__pi_s_<id>)*(V(<rail>)-V(<net>))/<zout>
/// B_bb_<id>_lo  <net>  <vss> I = V(__pi_oe_<id>)*(1-V(__pi_s_<id>))*(V(<net>)-V(<vss>))/<zout>
/// R_bb_<id>_hz  <net>  <vss> <rhiz>
/// ```
///
/// A board file's stand-in rail is `V_bb_<id>_rail __pi_rail_<id> 0 dc
/// <voh>`. With `op` (`--operating-point`) every `oe` is 0. Returns the
/// deck text, the analog engine's inputs and the `PIN_CNF.DIR` sources.
fn pi_glue_deck(
    board: &board::Board,
    pins: &[&board::PinBinding],
    oe_dir: bool,
    op: bool,
) -> Result<(String, Vec<InputBinding>, Vec<PiOe>), String> {
    let mut text = String::new();
    let mut inputs = Vec::new();
    let mut oes = Vec::new();
    for p in pins {
        let PinKind::Out { net, model } = &p.kind else {
            continue;
        };
        let k = p.kernel_net();
        let Some(g) = board.pi_glue.get(&k) else {
            continue;
        };
        if model.zout <= 0.0 {
            return Err(format!(
                "{k}: zout = {}: a pi digital_out needs zout > 0 (ADR-009 D5)",
                model.zout
            ));
        }
        let id = spice_name(&format!("{}_{}", p.part, p.pin));
        let (s, oe) = (format!("__pi_s_{id}"), format!("__pi_oe_{id}"));
        let rail = match &g.rail {
            board::PiRail::Net { node, .. } => node.clone(),
            board::PiRail::StandIn => {
                let r = format!("__pi_rail_{id}");
                text.push_str(&format!("V_bb_{id}_rail {r} 0 dc {:e}\n", model.voh));
                r
            }
        };
        let low = |n: &str| {
            if g.vss == "0" {
                format!("V({n})")
            } else {
                format!("(V({n})-V({}))", g.vss)
            }
        };
        text.push_str(&format!("V_bb_{id} {s} 0 dc 0 external\n"));
        inputs.push(InputBinding {
            pin: k.clone(),
            source: format!("V_bb_{id}"),
            drive: Drive::Digital {
                model: unit_drive(model),
                initial: Level::Low,
            },
            glue_node: None,
        });
        if oe_dir {
            text.push_str(&format!("V_bb_{id}_oe {oe} 0 dc 0 external\n"));
            let kn = format!("{k}#oe");
            inputs.push(InputBinding {
                pin: kn.clone(),
                source: format!("V_bb_{id}_oe"),
                drive: Drive::Digital {
                    model: unit_drive(model),
                    initial: Level::Low,
                },
                glue_node: None,
            });
            oes.push(PiOe {
                cpu_pin: format!("{}#oe", p.pin),
                kernel_net: kn,
            });
        } else {
            text.push_str(&format!(
                "V_bb_{id}_oe {oe} 0 dc {}\n",
                if op { 0 } else { 1 }
            ));
        }
        let z = format!("{:e}", model.zout);
        text.push_str(&format!(
            "B_bb_{id}_hi {rail} {net} I = V({oe})*V({s})*(V({rail})-V({net}))/{z}\n"
        ));
        text.push_str(&format!(
            "B_bb_{id}_lo {net} {} I = V({oe})*(1-V({s}))*{}/{z}\n",
            g.vss,
            low(net)
        ));
        text.push_str(&format!("R_bb_{id}_hz {net} {} {:e}\n", g.vss, g.rhiz));
    }
    if !text.is_empty() {
        text.insert_str(0, "* bb: pi digital_out glue (ADR-009 D5, glue rule 11)\n");
    }
    Ok((text, inputs, oes))
}

/// A view parameter value (the package value grammar) as a SPICE number.
fn spice_value(v: &str) -> String {
    match bbpkg::value::parse_number(v) {
        Ok(d) => format!("{}", d.to_f64()),
        Err(_) => v.to_string(),
    }
}

fn run(a: RunArgs) -> Result<(), String> {
    // Parts may come from packages (ADR-006): resolved on the search path,
    // and checked against the board's bb.lock, which bb run never writes.
    // Two front ends, one run plan (ADR-007 D9): a Phase 0 board file, or a
    // project's board.bbm elaborated with its bench and bindings.
    let fe = front_end(&a)?;
    // A project's elaboration: deck.cir and run.json. (A board file's is
    // below, once the analog engine's netlist is assembled.)
    if let (true, Some(rj)) = (a.elaborate_only, fe.run_json.clone()) {
        fs::create_dir_all(&a.out).map_err(|e| format!("create {}: {e}", a.out.display()))?;
        fs::write(a.out.join("deck.cir"), &fe.board.spice)
            .map_err(|e| format!("write deck.cir: {e}"))?;
        fs::write(
            a.out.join("run.json"),
            bbcore::cjson::Json::Obj(rj).to_canonical(),
        )
        .map_err(|e| format!("write run.json: {e}"))?;
        println!(
            "bb run: elaborated (no engine started): {} probes; deck.cir and run.json in {}",
            fe.probes.len(),
            a.out.display()
        );
        return Ok(());
    }
    let board = fe.board;
    let firmware = fe.firmware;
    let probes = fe.probes;
    let assert_specs = fe.asserts;
    let fe_assert_nodes = fe.assert_nodes;
    let part = board
        .parts
        .iter()
        .find(|p| p.reference == fe.target)
        .ok_or_else(|| format!("--target {}: no such part in the board file", fe.target))?;
    if part.is_device() {
        return Err(format!(
            "--target {}: a device part; the target is the board's CPU part",
            fe.target
        ));
    }
    if board.parts.iter().filter(|p| !p.is_device()).count() != 1 {
        return Err("a board has exactly one CPU part (plus any number of device parts)".into());
    }
    let mcu_pins: Vec<&board::PinBinding> = board
        .pins
        .iter()
        .filter(|p| p.part == part.reference)
        .collect();
    if mcu_pins.is_empty() {
        return Err(format!("part {} has no *bb pin bindings", part.reference));
    }
    // ADR-006 D7, Amendment 6: the device parts and their pins, and the
    // digital inputs that read another digital engine's output directly.
    let device_parts: Vec<&board::Part> = board.parts.iter().filter(|p| p.is_device()).collect();
    let dev_pins: Vec<&board::PinBinding> = board
        .pins
        .iter()
        .filter(|p| device_parts.iter().any(|d| d.reference == p.part))
        .collect();
    let direct = devices::direct_inputs(&board);
    // MCU pin nets carrying a digital level, and those carrying an ADC
    // input's pushed value (ADR-003 D6). A directly routed input has no net
    // of its own (it reads its driver's); device pins have theirs.
    let digital_nets: Vec<String> = mcu_pins
        .iter()
        .chain(dev_pins.iter())
        .filter(|p| !matches!(p.kind, PinKind::Adc { .. }))
        .filter(|p| !direct.contains_key(&p.kernel_net()))
        .map(|p| p.kernel_net())
        .collect();
    let adc_nets: Vec<String> = mcu_pins
        .iter()
        .filter(|p| matches!(p.kind, PinKind::Adc { .. }))
        .map(|p| p.kernel_net())
        .collect();

    // --- CPU engine.
    let renode = match &a.renode {
        Some(p) => p.clone(),
        None => find_renode().ok_or("renode not found (run `make setup` or pass --renode)")?,
    };
    let mut rcfg = RenodeConfig::stm32f103(renode, firmware.clone());
    rcfg.name = part.reference.clone();
    rcfg.quantum = a.renode_quantum;
    rcfg.seed = a.seed;
    rcfg.verify = a.verify;
    // ADR-004 Part B: only $BB_RENODE_POOL names a pool (approver decision 4).
    // --gdb (ADR-008 D10) always starts Renode fresh.
    rcfg.pool = if a.renode_pool && a.gdb.is_none() {
        bb_cpu_renode::pool::from_env()
    } else {
        None
    };
    set_debug(&mut rcfg, &a);
    rcfg.transport = a.renode_transport;
    // The STM32F072's ADC: Breadboard's model on its overlay (ADR-005 D6:
    // bbAdc, BbStm32Timer TRGO; pushes keyed by code12 and delivered as
    // timed inputs). Renode's stock platform (`--adc-model stock`) was
    // removed in Phase 2 H6 (ADR-015 D9).
    let (adc_name, adc_key) = (bb_cpu_renode::BB_ADC_NAME, AdcKey::Code12);
    if part.platform == "stm32f072" {
        rcfg.platform = Platform::Stm32f072Bb;
    }
    for p in &mcu_pins {
        if let PinKind::Adc { model, .. } = &p.kind {
            // Breadboard's model converts 12 bits against its 3.3 V
            // reference (the overlay's referenceVoltage, ADR-005 D5.2).
            if part.platform == "stm32f072" && (model.vref != 3.3 || model.bits != 12) {
                return Err(format!(
                    "{}.{}: adc_in vref={} bits={}: Breadboard's STM32F072 ADC model needs \
                     vref=3.3 bits=12",
                    p.part, p.pin, model.vref, model.bits
                ));
            }
        }
    }
    // Breadboard's nRF52840 (Phase 1 M2, ADR-008 D1/D2): pins P<port>.<nn>,
    // and the end-of-run PIN_CNF audit (D4) of every pin bound to a circuit
    // net. A board file names no drive set, so DRIVE is checked only for
    // open drain against digital_out until package bindings name one.
    let nrf = part.platform == "nrf52840";
    let pin_spec = if nrf { PinSpec::nrf } else { PinSpec::stm32 };
    if nrf {
        rcfg.platform = Platform::Nrf52840Bb;
        rcfg.pin_cnf_audit = match &board.audit {
            // A project (Phase 1 M6): each bound pin with the drive of its
            // parameter set, and the unbound GPIOs on analog-scope nets.
            Some(list) => list
                .iter()
                .map(|(pin, e)| {
                    let expect = match e {
                        board::AuditExpect::Out(d) => PinCnfExpect::DigitalOut {
                            drive: d.as_deref().map(str::parse).transpose()?,
                        },
                        board::AuditExpect::In => PinCnfExpect::DigitalIn,
                        board::AuditExpect::Unbound => PinCnfExpect::Unbound,
                    };
                    Ok(PinCnfAudit {
                        pin: pin.clone(),
                        expect,
                    })
                })
                .collect::<Result<_, String>>()?,
            None => mcu_pins
                .iter()
                .filter_map(|p| {
                    let expect = match p.kind {
                        PinKind::Out { .. } => PinCnfExpect::DigitalOut { drive: None },
                        PinKind::In { .. } => PinCnfExpect::DigitalIn,
                        PinKind::OutUnconnected | PinKind::Adc { .. } => return None,
                    };
                    Some(PinCnfAudit {
                        pin: p.pin.clone(),
                        expect,
                    })
                })
                .collect(),
        };
    }
    // The nRF52840's SAADC (ADR-008 D7): pushes are raw uV timed inputs.
    let adc_name = if nrf {
        bb_cpu_renode::BB_SAADC_NAME
    } else {
        adc_name
    };
    rcfg.pins = mcu_pins
        .iter()
        .map(|p| match p.kind {
            PinKind::In { .. } => pin_spec(&p.pin, PinDirection::Input),
            PinKind::Out { .. } | PinKind::OutUnconnected => pin_spec(&p.pin, PinDirection::Output),
            PinKind::Adc { channel, .. } => Ok(PinSpec::adc(&p.pin, adc_name, channel)),
        })
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    // ADR-008 D7, the loading adc_in: per loaded pin, the CPU engine's
    // `<pin>#smp` toggle (one edge per acquisition) drives a generated glue
    // net through a rule-1 EXTERNAL source; the package's pin_load view sits
    // on the pad, and the pushed value is the view's observe node (V(hold)).
    let loads = load_glue(&board, &mcu_pins)?;
    // ADR-009 D5 (milestone P2): at pi, the MCU's digital_out pins in the
    // rail-tracking, tristate form (none at fast). On the nRF52840 each
    // one's oe is its PIN_CNF.DIR, a `<pin>#oe` output of the CPU engine
    // from its PIN_CNF write hook; elsewhere (or --pi-oe fixed) oe = 1.
    let oe_dir = nrf && !a.pi_oe_fixed;
    let (pi_deck, pi_inputs, pi_oes) = pi_glue_deck(&board, &mcu_pins, oe_dir, a.operating_point)?;
    // ADR-009 D7 (milestone P5): with --pi-oe fixed every oe is `dc 1`, so a
    // brown-out's hold cannot make the outputs high-Z (D5: "always 0 while
    // held in reset" needs the PIN_CNF.DIR source). Said, not silent.
    if a.pi_oe_fixed && board.pof.as_ref().is_some_and(|p| p.bor.is_some()) && !pi_deck.is_empty() {
        eprintln!(
            "bb run: warning: --pi-oe fixed: the digital_out pins keep driving while the brownout \
             detector holds the CPU in reset (ADR-009 D5, D7: high-Z in reset needs the PIN_CNF.DIR \
             oe source)"
        );
    }
    // The assertions' nets (ADR-010 D5): a project's are resolved by its
    // elaboration; a board file's are its own names (an MCU or device pin's
    // kernel net `<ref>.<pin>` is digital, any other name a circuit node).
    let (assert_specs, assert_nodes) = match fe_assert_nodes {
        Some(n) => (assert_specs, n),
        None => {
            let digital: Vec<&String> = digital_nets
                .iter()
                .chain(loads.iter().map(|l| &l.kernel_net))
                .collect();
            let is_pin =
                |n: &str| digital.iter().any(|d| *d == n) || adc_nets.iter().any(|d| d == n);
            asserts::resolve(assert_specs, |n, u| match u {
                asserts::Use::Digital if digital.iter().any(|d| *d == n) => {
                    Ok((n.to_string(), None))
                }
                asserts::Use::Digital => Err("not a digital net of the board file (an edge, a \
                                              level or a count reads a bound MCU or device pin, \
                                              <ref>.<pin>)"
                    .to_string()),
                asserts::Use::Analog if is_pin(n) => {
                    Err("a pin's net; an analog check reads a circuit node".to_string())
                }
                asserts::Use::Analog => Ok((n.to_string(), Some(n.to_string()))),
            })?
        }
    };
    for l in &loads {
        rcfg.pins
            .push(PinSpec::adc_sample(&l.cpu_pin, adc_name, l.channel));
    }
    for o in &pi_oes {
        rcfg.pins
            .push(PinSpec::nrf_oe(&o.cpu_pin).map_err(|e| e.to_string())?);
    }
    // ADR-009 Amendment 12: the regulator the target's idd view draws,
    // checked against the firmware's DCDCEN at the run's end.
    rcfg.regulator_dcdc = board.regulator_dcdc;
    // ADR-009 D4 (milestone P3): the CPU state outputs into the target's
    // supply_load (at pi; none otherwise).
    for c in &board.cpu_states {
        rcfg.pins
            .push(PinSpec::nrf_state(&c.cpu_pin).map_err(|e| e.to_string())?);
    }
    // ADR-009 D6 (milestone P4): the POWER model's #pofen output and its
    // #pofwarn input (the comparator's output, glue rule 13).
    if let Some(p) = &board.pof {
        rcfg.pins
            .push(PinSpec::nrf_state("#pofen").map_err(|e| e.to_string())?);
        rcfg.pins.push(PinSpec::nrf_pofwarn());
        // ADR-009 D7 (milestone P5): the brownout detector's #bor input.
        if p.bor.is_some() {
            rcfg.pins.push(PinSpec::nrf_bor());
        }
    }
    rcfg.adc_trace = mcu_pins
        .iter()
        .filter(|p| matches!(p.kind, PinKind::Adc { trace: true, .. }))
        .map(|p| p.pin.clone())
        .collect();
    // ADR-008 D8: the firmware's UARTE lines become log records.
    rcfg.uart_log = nrf && a.uart_log;
    // ADR-008 Amendment 9: a PWM channel's pin changes are the bound output
    // pin's (arbitrated with its GPIO level), from the host port's ring.
    rcfg.pwm = nrf;
    // ADR-003 D5: the binding graph has a feedback loop when the MCU both
    // drives the circuit and reads it (U1 -> ngspice and ngspice -> U1; one
    // MCU and one analog engine in Phase 1). Such boards load the lookahead
    // plugin, with --lookahead off as well, so both modes run the same
    // platform. Checked against the kernel's plan before the first grant
    // (ADR-003 Amendment 13). A loading adc_in is both (its #smp toggle
    // drives the circuit).
    // With device parts (ADR-006 D7, Amendment 6) the loop may be the CPU
    // and a device (E3: PWM edges in, HOME_N out); the plugin is loaded when
    // the CPU is in a loop.
    let stim = &fe.stimulus;
    let bench_mcu = stim.mcu_pins();
    let mut binds = engine_binds(
        &mcu_pins,
        &dev_pins,
        &loads,
        &direct,
        stim,
        &board.digital_only,
    );
    // The supply_load's CPU state sources (ADR-009 D4): `#<state>` of the
    // CPU engine into the analog engine, like the oe sources below.
    for c in &board.cpu_states {
        binds.push(devices::Bind {
            engine: devices::CPU,
            pin: c.cpu_pin.clone(),
            net: c.kernel_net.clone(),
            dir: Direction::Output,
        });
        binds.push(devices::Bind {
            engine: devices::ANALOG,
            pin: c.kernel_net.clone(),
            net: c.kernel_net.clone(),
            dir: Direction::Input,
        });
    }
    // The power-fail comparator (ADR-009 D6): `#pofen` of the CPU engine
    // into no engine, and the comparator's output, thresholded by the analog
    // engine, into the CPU engine's `#pofwarn`.
    if let Some(p) = &board.pof {
        binds.push(devices::Bind {
            engine: devices::CPU,
            pin: "#pofen".into(),
            net: p.pofen_net.clone(),
            dir: Direction::Output,
        });
        binds.push(devices::Bind {
            engine: devices::ANALOG,
            pin: p.kernel_net.clone(),
            net: p.kernel_net.clone(),
            dir: Direction::Output,
        });
        binds.push(devices::Bind {
            engine: devices::CPU,
            pin: "#pofwarn".into(),
            net: p.kernel_net.clone(),
            dir: Direction::Input,
        });
        // The brownout detector's output into the CPU engine's `#bor`
        // (ADR-009 D7).
        if let Some((_, net)) = &p.bor {
            binds.push(devices::Bind {
                engine: devices::ANALOG,
                pin: net.clone(),
                net: net.clone(),
                dir: Direction::Output,
            });
            binds.push(devices::Bind {
                engine: devices::CPU,
                pin: "#bor".into(),
                net: net.clone(),
                dir: Direction::Input,
            });
        }
    }
    // The pi glue's oe sources (ADR-009 D5): `<pin>#oe` of the CPU engine
    // into the analog engine, like a loading adc_in's `#smp`.
    for o in &pi_oes {
        binds.push(devices::Bind {
            engine: devices::CPU,
            pin: o.cpu_pin.clone(),
            net: o.kernel_net.clone(),
            dir: Direction::Output,
        });
        binds.push(devices::Bind {
            engine: devices::ANALOG,
            pin: o.kernel_net.clone(),
            net: o.kernel_net.clone(),
            dir: Direction::Input,
        });
    }
    let (cyclic, in_cycle) = devices::cycles(devices::ENGINES, &binds);
    let plugin = match a.plugin {
        PluginMode::Auto => in_cycle[devices::CPU],
        PluginMode::Always => true,
        PluginMode::Never => false,
    };
    // ADR-003 plan step 8: lookahead is on by default wherever the plugin
    // is loaded (boards with a feedback loop); `--lookahead off` gives the
    // one-cell reference. Without the plugin there is no promise to give.
    // ADR-008 D10: --gdb forces lookahead off (the one-cell grants of a
    // feedback board; the plugin stays loaded, so the platform is the same).
    let lookahead = a.gdb.is_none() && a.lookahead.unwrap_or(plugin);
    rcfg.lookahead = LookaheadCfg {
        plugin,
        enabled: lookahead && plugin,
        ..LookaheadCfg::default()
    };
    // The kernel's configuration. Its lookahead is the bare flag, not the
    // plugin's: without the plugin a cyclic board still takes long grants
    // from another engine's promise (a device's, ADR-014).
    let sched_cfg = SchedulerConfig {
        max_quantum: a.max_quantum,
        loop_quantum: None, // one Renode quantum (ADR-003 D4)
        lookahead,
        log_grants: true,
        event_sampling: None,
    };
    // --- Device engine (ADR-006 D7, Amendment 6): every device part, in
    // reference order, seeded from the run seed; it stops early on the grant
    // lattice, as the analog engine does.
    let mut device_engine = if device_parts.is_empty() {
        None
    } else {
        let mut parts = Vec::new();
        for d in &device_parts {
            let def = bbdev::find(&d.platform)
                .ok_or_else(|| format!("{}: device {} not provided", d.reference, d.platform))?;
            parts.push(bbdev::DevicePart {
                reference: d.reference.clone(),
                device: def.instantiate(&d.params)?,
            });
        }
        Some(
            bbdev::DeviceEngine::new(
                bbdev::DeviceEngineConfig {
                    name: "devices".into(),
                    seed: a.seed as i64 as u64,
                    stop_lattice: Some(a.renode_quantum),
                },
                parts,
            )
            .map_err(|e| format!("devices: {e}"))?,
        )
    };
    let dev_initial: PinSignals = match device_engine.as_mut() {
        Some(e) => e.read_outputs().map_err(|e| format!("devices: {e}"))?,
        None => PinSignals::new(),
    };

    // --- Analog engine: the board's SPICE body plus generated pin glue.
    // ADR-003 D2: TMAX is the lattice, not min(max_quantum, sample period),
    // and ngspice lands on every lattice point, so its solver points do not
    // depend on the grant partition or the sample rate.
    let mut netlist = board.spice.clone();
    if !loads.is_empty() || !pi_deck.is_empty() {
        // The board body up to its `.end`, then the loads (glue rule 9) and
        // the pi glue (glue rule 11).
        let mut body: Vec<&str> = Vec::new();
        for l in board.spice.lines() {
            if l.trim().eq_ignore_ascii_case(".end") {
                break;
            }
            body.push(l);
        }
        netlist = body.join("\n");
        netlist.push('\n');
        if !loads.is_empty() {
            netlist.push_str(&load_deck(&board, &loads)?);
        }
        netlist.push_str(&pi_deck);
    }
    // ADR-015 D3: the deck's B/E/G expressions against ngspice 42's function
    // table before ngspice reads them (a three-argument min() segfaults it).
    let lint = bbpkg::bexpr::check(&netlist);
    if !lint.is_empty() {
        return Err(format!(
            "the deck's expressions (ADR-015 D3):\n  {}",
            lint.join("\n  ")
        ));
    }
    let mut ncfg = NgspiceConfig::new(netlist, a.duration, a.renode_quantum);
    ncfg.lattice = Some(a.renode_quantum);
    for l in &loads {
        ncfg.inputs.push(InputBinding {
            pin: l.kernel_net.clone(),
            source: format!("V_bb_{}", spice_name(&l.cpu_pin_full)),
            drive: Drive::Digital {
                model: SMP_DRIVE,
                initial: Level::Low,
            },
            glue_node: Some(l.smp_node.clone()),
        });
    }
    // The pi glue's level and oe inputs (ADR-009 D5).
    ncfg.inputs.extend(pi_inputs);
    // The supply_load's state inputs (ADR-009 D4): 0 V / 1 V, 1 ns edges.
    for c in &board.cpu_states {
        ncfg.inputs.push(InputBinding {
            pin: c.kernel_net.clone(),
            source: c.source.clone(),
            drive: Drive::Digital {
                model: STATE_DRIVE,
                initial: c.initial,
            },
            glue_node: None,
        });
    }
    // The power-fail comparator's output (ADR-009 D6, glue rule 13).
    if let Some(p) = &board.pof {
        ncfg.digital_outputs.push(DigitalOutputBinding {
            pin: p.kernel_net.clone(),
            node: p.node.clone(),
            model: board::POFWARN_IN,
        });
        // ADR-009 D7: the brownout detector's output, the same thresholds.
        if let Some((node, net)) = &p.bor {
            ncfg.digital_outputs.push(DigitalOutputBinding {
                pin: net.clone(),
                node: node.clone(),
                model: board::POFWARN_IN,
            });
        }
    }
    for p in &mcu_pins {
        match &p.kind {
            // An output on a digital-only net (ADR-014 D4): no glue.
            PinKind::Out { net, .. } if board.digital_only.contains(net) => {}
            // At pi: the glue above.
            PinKind::Out { .. } if board.pi_glue.contains_key(&p.kernel_net()) => {}
            // An MCU output into the circuit: EXTERNAL source + zout glue.
            PinKind::Out { net, model } => ncfg.inputs.push(InputBinding {
                pin: p.kernel_net(),
                // nRF pin names carry a '.' (P0.13): V_bb_U1_P0_13.
                source: format!("V_bb_{}_{}", p.part, p.pin.replace('.', "_")),
                drive: Drive::Digital {
                    model: *model,
                    initial: Level::Low,
                },
                glue_node: Some(net.clone()),
            }),
            // An MCU input on a device's output reads the device's kernel
            // net directly (ADR-006 Amendment 6): no threshold, no cin.
            PinKind::In { .. } if direct.contains_key(&p.kernel_net()) => {}
            // A bench stimulus into the MCU (ADR-010 D4): no threshold, no
            // cin; the bench engine drives the kernel net.
            PinKind::In { .. } if bench_mcu.contains(&p.kernel_net()) => {}
            // An MCU input: ngspice thresholds the node (ADR-003 D3) and
            // adds cin.
            PinKind::In { net, model } => ncfg.digital_outputs.push(DigitalOutputBinding {
                pin: p.kernel_net(),
                node: net.clone(),
                model: *model,
            }),
            // An MCU ADC input: ngspice pushes the node's value at lattice
            // points (ADR-003 D6).
            // A loading adc_in pushes V(hold), the view's observe node
            // (ADR-008 D7); the nRF52840's key is raw uV.
            PinKind::Adc { net, model, .. } => ncfg.adc_outputs.push(AdcOutputBinding {
                pin: p.kernel_net(),
                node: loads
                    .iter()
                    .find(|l| l.pin == p.pin)
                    .map_or_else(|| net.clone(), |l| l.hold_node.clone()),
                model: AdcIn {
                    key: if nrf { model.key } else { adc_key },
                    ..*model
                },
            }),
            PinKind::OutUnconnected => {}
        }
    }
    // Device pins (ADR-006 D7, Amendment 6): an output into the circuit is
    // rule-1 glue, starting at the device's own initial level; an input not
    // routed directly is thresholded like an MCU input.
    for p in &dev_pins {
        match &p.kind {
            PinKind::Out { net, .. } if board.digital_only.contains(net) => {}
            PinKind::Out { net, model } => ncfg.inputs.push(InputBinding {
                pin: p.kernel_net(),
                source: format!("V_bb_{}", spice_name(&p.kernel_net())),
                drive: Drive::Digital {
                    model: *model,
                    initial: dev_initial
                        .get(&p.kernel_net())
                        .and_then(PinSignal::level)
                        .unwrap_or(Level::Low),
                },
                glue_node: Some(net.clone()),
            }),
            PinKind::In { .. } if direct.contains_key(&p.kernel_net()) => {}
            PinKind::In { net, model } => ncfg.digital_outputs.push(DigitalOutputBinding {
                pin: p.kernel_net(),
                node: net.clone(),
                model: *model,
            }),
            PinKind::OutUnconnected => {}
            PinKind::Adc { .. } => {
                return Err(format!(
                    "{}: a device pin is digital_in or digital_out",
                    p.kernel_net()
                ))
            }
        }
    }
    ncfg.adc_push = a.adc_push;
    ncfg.watchdog = a.watchdog;
    ncfg.lattice_snap = a.lattice_snap;
    if !a.lattice_snap {
        eprintln!(
            "bb run: warning: --ngspice-lattice-snap off: ngspice's step clamp before ADR-015 \
             Amendment 4, kept only to reproduce the SAADC stall; the results differ from the \
             committed references"
        );
    }
    // The bench (ADR-010 D3, D4): its tables, handed over once, and the
    // sources a triggered action drives through the bench engine.
    ncfg.tables = stim.tables.clone();
    for o in stim.outputs.iter().filter(|o| stim.analog.contains(&o.pin)) {
        let bbbench::Value::Volts(initial) = o.initial else {
            return Err(format!("internal: bench source {} is not analog", o.pin));
        };
        ncfg.inputs.push(InputBinding {
            pin: o.pin.clone(),
            source: o.pin.clone(),
            drive: Drive::Timed { initial },
            glue_node: None,
        });
    }
    let bench_engine = if stim.engine() {
        Some(
            bbbench::BenchEngine::new(bbbench::BenchConfig {
                name: bbbench::ENGINE_NAME.into(),
                stop_lattice: Some(a.renode_quantum),
                outputs: stim.outputs.clone(),
                triggers: stim.triggers.clone(),
            })
            .map_err(|e| format!("bench: {e}"))?,
        )
    } else {
        None
    };
    // An analog probe: its name in the outputs (a Phase 0 node name, or a
    // project net's display name) and its ngspice node (ADR-007 D6).
    let analog_probes: Vec<(&String, String)> = probes
        .iter()
        .filter(|p| !digital_nets.contains(&p.name) && !adc_nets.contains(&p.name))
        .map(|p| (&p.name, p.node.clone().unwrap_or_else(|| p.name.clone())))
        .collect();
    // An analog net an assertion reads and nothing probes: an output of the
    // analog engine for its solver points (ADR-010 D6), in no output file.
    let assert_outputs: Vec<&(String, String)> = assert_nodes
        .iter()
        .filter(|(k, _)| !analog_probes.iter().any(|(n, _)| *n == k))
        .collect();
    for (n, node) in &analog_probes {
        ncfg.outputs.push(OutputBinding {
            pin: (*n).clone(),
            node: node.clone(),
        });
    }
    for (k, node) in &assert_outputs {
        ncfg.outputs.push(OutputBinding {
            pin: k.clone(),
            node: node.clone(),
        });
    }
    // ADR-017 D5: the board inspector's analog outputs, one per deck node
    // of a board net in the scope (and per open fault's node), after every
    // other output and in no output file; and D1's memory bound, before any
    // engine starts.
    let prepared = match a.inspect {
        Some(_) => {
            let fi = fe
                .inspect
                .as_ref()
                .ok_or("internal: --inspect without a project (ADR-017 D1)")?;
            let p = inspect::prepare(&inspect::Inputs {
                project_dir: &fi.dir,
                target: &fi.target,
                scope: &fi.scope,
                asserts: &assert_specs,
                assert_nodes: &assert_nodes,
                binds: &binds,
                image: &firmware,
                duration: a.duration,
                quantum: a.renode_quantum,
            })?;
            for o in &p.outputs {
                let taken = binds.iter().any(|b| b.net == o.pin)
                    || analog_probes.iter().any(|(n, _)| **n == o.pin)
                    || assert_outputs.iter().any(|(k, _)| *k == o.pin);
                if taken {
                    return Err(format!(
                        "internal: the kernel net {} exists already (ADR-017 D5)",
                        o.pin
                    ));
                }
                ncfg.outputs.push(OutputBinding {
                    pin: o.pin.clone(),
                    node: o.node.clone(),
                });
            }
            Some(p)
        }
        None => None,
    };

    if a.operating_point {
        // ADR-009 G9 (milestone P2) with ADR-015 D4's fail-fast: the deck's
        // DC operating point, every input at its initial value (at pi every
        // digital_out high-Z), no transient-op fallback; no engine runs.
        let t0 = Instant::now();
        bb_analog_ngspice::operating_point(&ncfg)
            .map_err(|e| format!("operating point at {}: {e}", fe.fidelity))?;
        println!(
            "bb run: operating point solved at {} ({} pi digital_out(s) high-Z, oe = 0; {} \
             input(s) at their initial values) in {:.2} s",
            fe.fidelity,
            board.pi_glue.len(),
            ncfg.inputs.len(),
            t0.elapsed().as_secs_f64()
        );
        return Ok(());
    }
    if a.elaborate_only {
        // A board file's elaboration (milestone S's deck gate): the netlist
        // the analog engine would read (the board's SPICE, its package
        // views and the glue), and no engine starts.
        fs::create_dir_all(&a.out).map_err(|e| format!("create {}: {e}", a.out.display()))?;
        fs::write(a.out.join("deck.cir"), &ncfg.netlist)
            .map_err(|e| format!("write deck.cir: {e}"))?;
        println!(
            "bb run: elaborated (no engine started): the analog netlist in {}",
            a.out.join("deck.cir").display()
        );
        return Ok(());
    }
    // ADR-003 Amendment 13, "Selection": Renode's drive, chosen once no
    // engine-less mode (--operating-point, --elaborate-only) has returned,
    // and before any engine starts and any output is written, from the
    // kernel's configuration, this classification of the plan (checked
    // against the kernel's before the first grant, below), --gdb and a
    // brown-out input (the #bor pin is among rcfg.pins by now). An explicit
    // held that fails the predicate is refused here; auto says why it falls
    // back. A run that will run held has its own configuration checked here
    // too (the run's end and the test knob BB_RENODE_HELD_CHUNK), so that a
    // bad knob is refused before any output under held and auto alike.
    let held_facts = rcfg.held_facts(Some(GrantFacts {
        lattice: a.renode_quantum,
        max_quantum: sched_cfg.max_quantum,
        cyclic,
        lookahead: sched_cfg.lookahead,
        loop_quantum: sched_cfg.loop_quantum,
    }));
    let (drive, drive_note) = select_drive(a.renode_drive, &held_facts)?;
    if let Some(n) = drive_note {
        eprintln!("{n}");
    }
    if drive == RenodeDrive::Held {
        rcfg.drive = RenodeDrive::Held;
        // The held drive's last chunk ends at the run's end, fixed now.
        rcfg.run_end = Some(a.duration);
        rcfg.held_run_check().map_err(|e| {
            format!(
                "--renode-drive {}: the held Renode drive: {e} (ADR-003 Amendment 13)",
                a.renode_drive.as_str()
            )
        })?;
        // A held run never leases: it starts Renode fresh whatever
        // --renode-pool says (ADR-003 Amendment 13, decision 13), so its
        // drive never depends on whether a lease was free.
        if rcfg.pool.take().is_some() {
            eprintln!(
                "bb run: Renode drive held: Renode starts fresh; a held run never leases from \
                 the pool in $BB_RENODE_POOL (ADR-003 Amendment 13)"
            );
        }
    }
    // The librenode trial (bb_cpu_renode::inproc): Renode in this process.
    // Its refusals before any output (the engine checks again), the .NET
    // environment while bb is single-threaded, and no pool lease.
    let inproc = a.renode_transport == Transport::Inproc;
    if inproc {
        bb_cpu_renode::inproc::precheck(&rcfg.name, &rcfg.renode)?;
        bb_cpu_renode::inproc::prepare_env();
        if rcfg.pool.take().is_some() {
            eprintln!(
                "bb run: Renode transport inproc: Renode starts in this process; an in-process \
                 run never leases from the pool in $BB_RENODE_POOL"
            );
        }
    }
    fs::create_dir_all(&a.out).map_err(|e| format!("create {}: {e}", a.out.display()))?;
    if fe.run_json.is_some() {
        // A project's elaborated deck, for review (its sha256 is in run.json).
        fs::write(a.out.join("deck.cir"), &board.spice)
            .map_err(|e| format!("write deck.cir: {e}"))?;
    }
    let wall = Instant::now();
    if inproc {
        // ngspice before librenode: ngSpice_Init re-installs SIGSEGV with
        // signal(), which would drop CoreCLR's SA_SIGINFO (the librenode
        // trial; checked after the analog engine's start).
        bb_analog_ngspice::init_library().map_err(|e| format!("start ngspice: {e}"))?;
    }
    let cpu = RenodeEngine::start(&rcfg).map_err(|e| format!("start Renode: {e}"))?;
    // The Renode 1.17.1 trial: the release that ran and the emulation mode
    // line its session got, for run.json.
    let (renode_version, emulation_mode) = (cpu.renode_version(), cpu.emulation_mode());
    let pin_cnf = cpu.pin_cnf_findings();
    let gdb_status = cpu.gdb_status();
    if let Some(port) = cpu.gdb_port() {
        eprintln!(
            "bb run: GDB: listening on 127.0.0.1:{port} (`target remote :{port}`); {}",
            if a.gdb_wait {
                "the CPU waits at reset until a debugger attaches and continues"
            } else {
                "the run starts now; attach at any time"
            }
        );
    }
    // ADR-017 D1, D10: the inspector's server, once the CPU engine (and
    // with it the GDB proxy's stop view) exists; its line after GDB's, and
    // never with GDB's `listening on` (gdb_gate.py and the VS Code
    // template match that).
    let inspect_outputs: Vec<String> = prepared
        .as_ref()
        .map(|p| p.outputs.iter().map(|o| o.pin.clone()).collect())
        .unwrap_or_default();
    let inspector = match prepared {
        Some(p) => {
            let (n, mb) = (p.outputs.len(), p.save_mb);
            let i = p.start(
                a.inspect.unwrap_or(0),
                inspect::Sources {
                    stop: cpu.gdb_stop_view(),
                    cpu: cpu.cpu_inspect(),
                    pin_names: cpu.pin_names(),
                    quantum_ns: cpu.quantum_ns(),
                    gdb: cpu.gdb_status(),
                },
            )?;
            eprintln!("bb run: inspector: {} (read-only; ADR-017)", i.url());
            eprintln!(
                "bb run: inspector: {n} node vectors saved, at least {mb} MB over the run \
                 (ADR-017 D5)"
            );
            Some(i)
        }
        None => None,
    };
    let renode_how = if cpu.leased() {
        format!("leased from the pool (pid {})", cpu.renode_pid())
    } else if cpu.in_process() {
        // The librenode trial: "started fresh" kept (no lease), with the
        // transport named.
        format!(
            "started fresh in process through librenode (pid {}, bb's own)",
            cpu.renode_pid()
        )
    } else {
        format!("started fresh (pid {})", cpu.renode_pid())
    };
    let deck_text = ncfg.netlist.clone();
    let analog = NgspiceEngine::new(ncfg).map_err(|e| match &e {
        // ADR-015 D4: name the views on the nodes ngspice names.
        bbcore::EngineError::OperatingPoint { nodes, .. } => format!(
            "start ngspice: {e}{}",
            op_views(&deck_text, nodes, &board.packages)
        ),
        _ => format!("start ngspice: {e}"),
    })?;
    let analog_name = analog.name().to_string();
    if inproc {
        bb_cpu_renode::inproc::check_fault_handlers()?;
    }
    let startup_s = wall.elapsed().as_secs_f64();

    let mut sched = Scheduler::new(sched_cfg).map_err(|e| e.to_string())?;
    // Per-grant plans, for the lookahead line of the run summary only
    // (diagnostics; they never reach the output files).
    sched.record_plans(lookahead);
    // Registration order only breaks ties (plan order, record order); the
    // advance order comes from the bindings (ADR-003 D3).
    // The device engine is registered last in both orders (ADR-006
    // Amendment 6). The bench engine is registered first in both orders
    // (ADR-010 Amendment 1): inside a feedback loop it then advances before
    // the analog engine (the lattice-bound CPU goes first, ADR-003 D3), so a
    // triggered source change reaches the analog engine before it advances,
    // and its records sort before the others at equal times in either
    // order.
    let bench_id = match bench_engine {
        Some(e) => Some(sched.add_engine(Box::new(e)).map_err(|e| e.to_string())?),
        None => None,
    };
    let (cpu_id, an_id) = match a.engine_order {
        EngineOrder::McuFirst => {
            let c = sched.add_engine(Box::new(cpu)).map_err(|e| e.to_string())?;
            let n = sched
                .add_engine(Box::new(analog))
                .map_err(|e| e.to_string())?;
            (c, n)
        }
        EngineOrder::AnalogFirst => {
            let n = sched
                .add_engine(Box::new(analog))
                .map_err(|e| e.to_string())?;
            let c = sched.add_engine(Box::new(cpu)).map_err(|e| e.to_string())?;
            (c, n)
        }
    };
    let dev_id = match device_engine {
        Some(e) => Some(sched.add_engine(Box::new(e)).map_err(|e| e.to_string())?),
        None => None,
    };
    let bind = |s: &mut Scheduler, id, pin: &str, net: &str, d| {
        s.bind(id, pin, net, d).map_err(|e| e.to_string())
    };
    // In the order of the Phase 0 loop (MCU pins, then the loads), so a
    // board without devices binds exactly as before; device pins after.
    for b in &binds {
        let id = match b.engine {
            devices::CPU => cpu_id,
            devices::ANALOG => an_id,
            devices::BENCH => bench_id.ok_or("internal: a bench binding without a bench engine")?,
            _ => dev_id.ok_or("internal: a device binding without a device engine")?,
        };
        bind(&mut sched, id, &b.pin, &b.net, b.dir)?;
    }
    for (n, _) in &analog_probes {
        bind(&mut sched, an_id, n, n, Direction::Output)?;
    }
    for (k, _) in &assert_outputs {
        bind(&mut sched, an_id, k, k, Direction::Output)?;
    }
    // ADR-017 D5: the inspector's outputs, after the assertions'; no
    // engine reads them, so the plan and every grant stay the same.
    for k in &inspect_outputs {
        bind(&mut sched, an_id, k, k, Direction::Output)?;
    }
    // The classification that chose the drive and the plugin, checked
    // against the plan the kernel's first run builds from these bindings,
    // before the first grant and before events.jsonl, nets.csv and nets.vcd
    // are created (ADR-003 Amendment 13; the --out directory, and a
    // project's deck.cir, exist by now): a held run never meets its
    // one-cell check mid-run because of a wrong prediction. The
    // inspector's outputs above are among the bindings it checks; no
    // engine reads them, so they cannot make a board cyclic.
    let kernel_plan = sched.plan_from_bindings();
    if kernel_plan.cyclic != cyclic {
        return Err(format!(
            "internal: the board was classified as {} but the kernel's plan is {}",
            if cyclic { "cyclic" } else { "acyclic" },
            if kernel_plan.cyclic {
                "cyclic"
            } else {
                "acyclic"
            }
        ));
    }
    let with_asserts = !assert_specs.is_empty();
    if with_asserts {
        let a8s = bbcore::assert::Assertions::new(assert_specs, a.duration, &fe.fidelity)?;
        sched.set_assertions(a8s).map_err(|e| e.to_string())?;
    }

    let mut sink = EventSink::new(create(&a.out.join("events.jsonl"))?);
    // Sampled, not aligned: sample instants never become grant boundaries
    // (ADR-002 Amendment 3), and both files are taken at fixed instants
    // inside each grant window, so they do not depend on the grant
    // partition (ADR-003 D3).
    let mut csv = CsvWriter::sampled(
        create(&a.out.join("nets.csv"))?,
        a.sample_period,
        probes.iter().map(|p| p.name.clone()).collect(),
    )
    .map_err(|e| e.to_string())?;
    let mut vcd_vars: Vec<(&str, VcdKind)> = Vec::new();
    let mut vcd_refs: Vec<String> = Vec::new();
    for p in &probes {
        let kind = if digital_nets.contains(&p.name) {
            VcdKind::Wire
        } else {
            VcdKind::Real
        };
        vcd_vars.push((p.name.as_str(), kind));
        // A project's analog nets are referenced by their SPICE names
        // (spec/event-stream.md); Phase 0 names are their own.
        vcd_refs.push(p.node.clone().unwrap_or_else(|| p.name.clone()));
    }
    for n in digital_nets
        .iter()
        .chain(loads.iter().map(|l| &l.kernel_net))
    {
        if !probes.iter().any(|p| &p.name == n) {
            vcd_vars.push((n.as_str(), VcdKind::Wire));
            vcd_refs.push(n.clone());
        }
    }
    let mut vcd = VcdWriter::sampled(create(&a.out.join("nets.vcd"))?, &vcd_vars, a.sample_period)
        .and_then(|v| v.with_references(&vcd_refs))
        .map_err(|e| e.to_string())?;

    // ADR-017 D6: the inspector's probe, last; it adds no boundary.
    let mut inspect_probe = inspector.as_ref().map(inspect::Inspector::probe);
    let t_run = Instant::now();
    let summary = {
        let mut probes: Vec<&mut dyn Probe> = vec![&mut csv, &mut vcd];
        if let Some(p) = inspect_probe.as_mut() {
            probes.push(p);
        }
        let r = sched.run(a.duration, &mut sink, &mut probes);
        // On an error, the records of every completed grant are written
        // before the error is reported (ADR-003 D4).
        for p in probes.iter_mut() {
            p.finish().map_err(|e| format!("write outputs: {e}"))?;
        }
        sink.flush().map_err(|e| format!("write events: {e}"))?;
        r.map_err(|e| format!("simulation failed: {e}"))?
    };
    // ADR-008 D4: the end-of-run PIN_CNF audit (nRF52840), read after the
    // last grant; each disagreement is a `log` record at t_end.
    let findings = pin_cnf
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .unwrap_or_default();
    for f in &findings {
        eprintln!("bb run: {}: {:?}: {}", part.reference, f.level, f.msg);
        sink.emit(&bbcore::Event::Log {
            t_fs: summary.now,
            source: part.reference.clone(),
            level: f.level,
            msg: f.msg.clone(),
        })
        .map_err(|e| format!("write events: {e}"))?;
    }
    sink.flush().map_err(|e| format!("write events: {e}"))?;
    let run_s = t_run.elapsed().as_secs_f64();
    let engine_name = |i: usize| -> &str {
        if i == cpu_id.index() {
            part.reference.as_str()
        } else if Some(i) == dev_id.map(|d| d.index()) {
            "devices"
        } else if Some(i) == bench_id.map(|d| d.index()) {
            bbbench::ENGINE_NAME
        } else {
            analog_name.as_str()
        }
    };
    let plan = match sched.plan() {
        Some(p) => {
            let names = p
                .order
                .iter()
                .map(|&i| engine_name(i))
                .collect::<Vec<_>>()
                .join(" -> ");
            format!("{names}{}", if p.cyclic { ", feedback loop" } else { "" })
        }
        None => String::new(),
    };
    // Lookahead diagnostics (ADR-003 D5): grants with a Query and quiet
    // grants. Every quiet grant was audited; a broken promise would have
    // failed the run with PromiseBroken above. ADR-014: the quiet sets used,
    // with their counts, and how many of their grants had a producer stop
    // early.
    let plans = sched.plan_log();
    let queries = plans.iter().filter(|p| !p.queried.is_empty()).count();
    let quiet = plans.iter().filter(|p| !p.quiet.is_empty()).count();
    let mut quiet_sets: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for p in plans.iter().filter(|p| !p.quiet.is_empty()) {
        let key = p
            .quiet
            .iter()
            .map(|&i| engine_name(i))
            .collect::<Vec<_>>()
            .join("+");
        let e = quiet_sets.entry(key).or_default();
        e.0 += 1;
        e.1 += usize::from(p.stop.is_some());
    }
    let quiet_sets = quiet_sets
        .iter()
        .map(|(k, (n, s))| format!("{{{k}}} {n} ({s} with an early stop)"))
        .collect::<Vec<_>>()
        .join(", ");
    drop(sched); // stops Renode and releases ngspice

    // ADR-017 D1: the inspector's server stops with the run.
    let inspect_answered = inspector.map(inspect::Inspector::shutdown);
    let total_s = wall.elapsed().as_secs_f64();

    // ADR-008 D10: what the debugger did.
    let gdb = gdb_status.map(|s| s.lock().unwrap_or_else(|e| e.into_inner()).clone());
    if let Some(mut rj) = fe.run_json {
        if a.gdb.is_some() {
            // A --gdb run is a debug run (spec/project.md section 6).
            rj.push(("debug".into(), bbcore::cjson::Json::Bool(true)));
        }
        let mut options = vec![
            (
                "for_fs",
                bbcore::cjson::Json::Int(a.duration.as_fs() as i128),
            ),
            (
                "max_quantum_fs",
                bbcore::cjson::Json::Int(a.max_quantum.as_fs() as i128),
            ),
            (
                "renode_quantum_fs",
                bbcore::cjson::Json::Int(a.renode_quantum.as_fs() as i128),
            ),
            (
                "sample_period_fs",
                bbcore::cjson::Json::Int(a.sample_period.as_fs() as i128),
            ),
            ("seed", bbcore::cjson::Json::Int(a.seed as i128)),
            ("fidelity", bbcore::cjson::Json::str(&fe.fidelity)),
            ("lookahead", bbcore::cjson::Json::Bool(lookahead)),
            ("lookahead_plugin", bbcore::cjson::Json::Bool(plugin)),
            (
                "adc_push",
                bbcore::cjson::Json::str(match a.adc_push {
                    AdcPush::OnChange => "change",
                    AdcPush::EveryLattice => "every",
                }),
            ),
            (
                "verify",
                bbcore::cjson::Json::str(format!("{:?}", a.verify).to_lowercase()),
            ),
            (
                "engine_order",
                bbcore::cjson::Json::str(match a.engine_order {
                    EngineOrder::McuFirst => "mcu-first",
                    EngineOrder::AnalogFirst => "analog-first",
                }),
            ),
            (
                "allow_unqualified",
                bbcore::cjson::Json::Arr(
                    a.allow_unqualified
                        .iter()
                        .map(bbcore::cjson::Json::str)
                        .collect(),
                ),
            ),
            (
                "ngspice_watchdog",
                bbcore::cjson::Json::obj([
                    (
                        "max_points_per_cell",
                        bbcore::cjson::Json::Int(i128::from(a.watchdog.max_points_per_cell)),
                    ),
                    (
                        "max_points_without_progress",
                        bbcore::cjson::Json::Int(i128::from(
                            a.watchdog.max_points_without_progress,
                        )),
                    ),
                ]),
            ),
            (
                "probes",
                bbcore::cjson::Json::Arr(
                    probes
                        .iter()
                        .map(|p| bbcore::cjson::Json::str(&p.name))
                        .collect(),
                ),
            ),
        ];
        if a.gdb.is_some() {
            options.push(("gdb", bbcore::cjson::Json::Bool(true)));
            options.push(("gdb_wait", bbcore::cjson::Json::Bool(a.gdb_wait)));
        }
        if !a.lattice_snap {
            // ADR-015 Amendment 4: only when off, so every other run's
            // run.json is unchanged.
            options.push(("ngspice_lattice_snap", bbcore::cjson::Json::str("off")));
        }
        if drive == RenodeDrive::Held {
            // ADR-003 Amendment 13 (open point 5): only a held run records
            // its drive, so every run-for run's run.json is unchanged. K is
            // not recorded: it changes no output.
            options.push(("renode_drive", bbcore::cjson::Json::str(drive.as_str())));
        }
        if let Some(m) = emulation_mode {
            // The Renode 1.17.1 trial: only when the session got an
            // `emulation Mode` line (by default on 1.17.1, never on 1.17.0
            // without BB_RENODE_EMULATION_MODE), so every 1.17.0 run's
            // run.json is unchanged. Not in spec/project.md section 6: the
            // trial is never merged without an ADR.
            options.push((
                "renode_emulation_mode",
                bbcore::cjson::Json::str(m.as_str()),
            ));
        }
        rj.push(("options".into(), bbcore::cjson::Json::obj(options)));
        rj.push((
            "versions".into(),
            bbcore::cjson::Json::obj([
                ("bb", bbcore::cjson::Json::str(env!("CARGO_PKG_VERSION"))),
                // The release that ran (the 1.17.1 trial): the pinned
                // platforms::RENODE_VERSION on 1.17.0. The locks keep
                // recording the pin (platforms[].renode).
                (
                    "renode",
                    bbcore::cjson::Json::str(renode_version.to_string()),
                ),
            ]),
        ));
        let text = bbcore::cjson::Json::Obj(rj).to_canonical();
        fs::write(a.out.join("run.json"), text).map_err(|e| format!("write run.json: {e}"))?;
    }
    let mut so = std::io::stdout().lock();
    for f in &fe.flagged {
        let _ = writeln!(
            so,
            "bb run: note: view {f}: not checked against a datasheet or a measurement (see run.json)"
        );
    }
    let _ = writeln!(
        so,
        "bb run: simulated {} in {} grants (max quantum {}, renode quantum {}, plan {plan}, \
         lookahead {}{})",
        summary.now,
        summary.grants,
        a.max_quantum,
        a.renode_quantum,
        if lookahead { "on" } else { "off" },
        if plugin { ", plugin loaded" } else { "" }
    );
    if lookahead {
        let _ = writeln!(
            so,
            "bb run: lookahead: {queries} grants with a Query, {quiet} quiet grants, \
             0 promises broken"
        );
        if quiet > 0 {
            let _ = writeln!(so, "bb run: lookahead: quiet sets: {quiet_sets}");
        }
    }
    let _ = writeln!(so, "bb run: renode: {renode_how}");
    if let Some(g) = &gdb {
        let _ = match &g.first {
            Some(first) => writeln!(
                so,
                "bb run: GDB: debug run: debugger sessions {}, operations that can change \
                 results {} (first: {first}); the outputs carry a debug mark (ADR-008 D10)",
                g.sessions, g.perturbations
            ),
            None => writeln!(
                so,
                "bb run: GDB: debugger sessions {}, no stop inside a slice and no write: the \
                 outputs are those of a run without GDB",
                g.sessions
            ),
        };
        if !g.refused.is_empty() {
            let _ = writeln!(
                so,
                "bb run: GDB: {} other connection(s) to Renode's internal stub port refused \
                 before bb's proxy took it ({}); none reached the stub (ADR-008 Amendment 8)",
                g.refused.len(),
                g.refused.join(", ")
            );
        }
    }
    if let Some(n) = inspect_answered {
        let _ = writeln!(so, "bb run: inspector: {n} requests answered (reads only)");
    }
    if with_asserts {
        // The verdicts (ADR-010 D7), read back from the stream.
        let text = fs::read_to_string(a.out.join("events.jsonl"))
            .map_err(|e| format!("read events.jsonl: {e}"))?;
        let recs: Vec<bbcore::Event> = text
            .lines()
            .filter(|l| l.starts_with("{\"type\":\"assert\""))
            .filter_map(|l| bbcore::Event::from_line(l).ok())
            .collect();
        for r in &recs {
            if let bbcore::Event::Assert {
                name, outcome, msg, ..
            } = r
            {
                let o = match outcome {
                    bbcore::event::AssertOutcome::Pass => "pass",
                    bbcore::event::AssertOutcome::Fail => "FAIL",
                    bbcore::event::AssertOutcome::NotEvaluable => "not evaluable",
                };
                let _ = writeln!(so, "bb run: assert {name}: {o}: {msg}");
            }
        }
        let _ = writeln!(so, "bb run: assertions: {}", assert_summary(&recs));
    }
    let _ = writeln!(
        so,
        "bb run: wall time {total_s:.2} s total ({startup_s:.2} s engine startup, {run_s:.2} s simulation); outputs in {}",
        a.out.display()
    );
    // ADR-015 G2: bb's own peak memory (ngspice runs in this process;
    // Renode is a separate one). A report, never part of the outputs.
    if let Some(kb) = peak_rss_kb() {
        let _ = writeln!(so, "bb run: peak RSS {kb} kB (bb's VmHWM)");
    }
    Ok(())
}

/// ADR-015 D4: the views on the nodes an operating-point failure names.
/// A subcircuit-internal node (`xu1.n2`) belongs to its instance's view; a
/// top-level node to every instance connected to it. Each instance is named
/// with its subckt and, where a package provides that subckt, the package
/// and view. Empty when no instance is found.
fn op_views(deck: &str, nodes: &[String], packages: &[bbpkg::package::Package]) -> String {
    let mut by_subckt: std::collections::BTreeMap<String, String> = Default::default();
    for p in packages {
        for v in &p.part.analog {
            by_subckt
                .entry(v.subckt.to_ascii_lowercase())
                .or_insert_with(|| format!("{} view {}", p.part.id, v.name));
        }
    }
    // Instances: name -> (nodes, subckt), from the logical lines.
    let mut logical: Vec<String> = Vec::new();
    for raw in deck.lines() {
        let l = raw.trim();
        if l.starts_with('*') || l.is_empty() {
            continue;
        }
        match l.strip_prefix('+') {
            Some(rest) if !logical.is_empty() => {
                let last = logical.last_mut().expect("non-empty");
                last.push(' ');
                last.push_str(rest);
            }
            _ => logical.push(l.to_string()),
        }
    }
    let mut inst: Vec<(String, Vec<String>, String)> = Vec::new();
    for l in &logical {
        let toks: Vec<&str> = l
            .split_whitespace()
            .take_while(|t| !t.eq_ignore_ascii_case("params:") && !t.contains('='))
            .collect();
        if toks.len() >= 2 && toks[0].starts_with(['x', 'X']) {
            let sub = toks[toks.len() - 1].to_ascii_lowercase();
            let ns = toks[1..toks.len() - 1]
                .iter()
                .map(|n| n.to_ascii_lowercase())
                .collect();
            inst.push((toks[0].to_ascii_lowercase(), ns, sub));
        }
    }
    let label = |(name, _, sub): &(String, Vec<String>, String)| match by_subckt.get(sub) {
        Some(v) => format!("{name} (.subckt {sub}: {v})"),
        None => format!("{name} (.subckt {sub})"),
    };
    let mut parts = Vec::new();
    for n in nodes {
        let on: Vec<String> = match n.split_once('.') {
            Some((head, _)) => inst.iter().filter(|i| i.0 == head).map(label).collect(),
            None => inst
                .iter()
                .filter(|i| i.1.iter().any(|x| x == n))
                .map(label)
                .collect(),
        };
        if !on.is_empty() {
            parts.push(format!("{n}: {}", on.join(", ")));
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("; the views on those nodes: {}", parts.join("; "))
    }
}

/// This process's peak resident set size (`VmHWM` of `/proc/self/status`,
/// kB), where the platform has one.
fn peak_rss_kb() -> Option<u64> {
    let s = fs::read_to_string("/proc/self/status").ok()?;
    s.lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
}

/// What one run executes, from either front end (ADR-007 D9).
struct FrontEnd {
    board: board::Board,
    target: String,
    firmware: PathBuf,
    probes: Vec<elab::ProbeSpec>,
    /// A project's run.json content (none for a Phase 0 board file).
    run_json: Option<Vec<(String, bbcore::cjson::Json)>>,
    flagged: Vec<String>,
    /// What a project's bench drives (ADR-010 D3, D4); empty for a board
    /// file.
    stimulus: elab::Stimulus,
    /// The run's assertions (ADR-010 D5); a project's with the kernel's
    /// nets (`assert_nodes` the analog ones), a board file's as written
    /// (resolved in `run`).
    asserts: Vec<bbcore::assert::Spec>,
    assert_nodes: Option<Vec<(String, String)>>,
    /// The rung the run is at: `--fidelity`, else the bench's, else `fast`
    /// (ADR-009 D1).
    fidelity: String,
    /// A project's view for the board inspector (ADR-017); `None` for a
    /// board file.
    inspect: Option<InspectFront>,
}

/// What the board inspector needs from a project's front end (ADR-017).
struct InspectFront {
    dir: PathBuf,
    /// The CPU target, qualified (`main:U10`).
    target: String,
    scope: elab::InspectScope,
}

/// The `--assert` files: their assertions, and `(file name, text)` for
/// run.json.
fn assert_files(
    paths: &[PathBuf],
) -> Result<(Vec<bbcore::assert::Spec>, Vec<bbcore::cjson::Json>), String> {
    let mut specs = Vec::new();
    let mut json = Vec::new();
    for p in paths {
        let (s, text) = asserts::read_file(p)?;
        specs.extend(s);
        json.push(bbcore::cjson::Json::Obj(vec![
            (
                "file".into(),
                bbcore::cjson::Json::str(elab::bench_label(p)),
            ),
            ("text".into(), bbcore::cjson::Json::str(text)),
        ]));
    }
    Ok((specs, json))
}

/// `--image <instance>=<file>` (ADR-010 D8, Amendment 5): the file, an ELF,
/// replaces the `[targets]` image of that instance (a `[targets]` key with
/// the same reference, on the same board where both name one), or is added,
/// with its image hash computed as `bb flash` would write it. Nothing is
/// written; `elab::plan` then checks the target as for a flashed image.
fn image_overrides(p: &mut project::Project, images: &[(String, PathBuf)]) -> Result<(), String> {
    let split = |k: &str| match k.split_once(':') {
        Some((b, r)) => (Some(b.to_string()), r.to_string()),
        None => (None, k.to_string()),
    };
    for (inst, file) in images {
        let bytes =
            fs::read(file).map_err(|e| format!("--image {inst}: {}: {e}", file.display()))?;
        let hash = image::elf_image_hash(&bytes)
            .map_err(|e| format!("--image {inst}: {}: {e}", file.display()))?;
        let (b, r) = split(inst);
        p.targets.retain(|(k, _)| {
            let (kb, kr) = split(k);
            !(kr == r && (kb.is_none() || b.is_none() || kb == b))
        });
        let abs = std::path::absolute(file)
            .map_err(|e| format!("--image {inst}: {}: {e}", file.display()))?;
        p.targets.push((
            inst.clone(),
            vec![project::Image {
                file: abs.to_string_lossy().into_owned(),
                kind: "elf".into(),
                hash,
                offset: None,
            }],
        ));
    }
    Ok(())
}

fn front_end(a: &RunArgs) -> Result<FrontEnd, String> {
    if let Some(netlist) = &a.netlist {
        // Parts may come from packages (ADR-006): resolved on the search
        // path, and checked against the board's bb.lock, which bb run never
        // writes.
        // A registry package comes from the cache by its locked tree hash;
        // bb run never fetches (ADR-011 D4).
        let (mut board, lock_warnings) = open::board_for_run(netlist)?;
        // `--operating-point --fidelity pi` (ADR-009 G9, milestone P2): a
        // board file names no rail, so each output's pi glue drives from a
        // stand-in at its voh; with oe = 0 the rail carries no current.
        let fidelity = a.fidelity.clone().unwrap_or_else(|| "fast".into());
        if fidelity == "pi" {
            for p in &board.pins {
                // A digital-only net (ADR-014 D4) has no analog glue, as on
                // the project route (elab.rs).
                if matches!(&p.kind, PinKind::Out { net, .. } if !board.digital_only.contains(net))
                    && Some(p.part.as_str()) == a.target.as_deref()
                {
                    board.pi_glue.insert(
                        p.kernel_net(),
                        board::PiGlue {
                            rail: board::PiRail::StandIn,
                            vss: "0".into(),
                            rhiz: board::RHIZ_DEFAULT,
                        },
                    );
                }
            }
        }
        for w in &board.warnings {
            eprintln!("bb run: warning: {}: {w}", netlist.display());
        }
        for w in lock_warnings {
            eprintln!("bb run: warning: {w}");
        }
        let firmware = a.firmware.clone().expect("checked");
        if !firmware.is_file() {
            return Err(format!("firmware {} not found", firmware.display()));
        }
        // A digital-only net (ADR-014 D4) has no analog value: its level is
        // its driver's kernel net, as on the project route (ADR-013 D1).
        for n in &a.probes {
            if board.digital_only.iter().any(|d| d.eq_ignore_ascii_case(n)) {
                let driver = board
                    .pins
                    .iter()
                    .find(|p| {
                        matches!(&p.kind, board::PinKind::Out { net, .. }
                            if net.eq_ignore_ascii_case(n))
                    })
                    .map(board::PinBinding::kernel_net)
                    .unwrap_or_default();
                return Err(format!(
                    "--probe net:{n}: a digital-only net (ADR-014 D4); probe its driver's pin \
                     {driver}"
                ));
            }
        }
        let (asserts, _) = assert_files(&a.asserts)?;
        return Ok(FrontEnd {
            asserts,
            assert_nodes: None,
            board,
            target: a.target.clone().expect("checked"),
            firmware,
            probes: a
                .probes
                .iter()
                .map(|n| elab::ProbeSpec {
                    name: n.clone(),
                    node: None,
                })
                .collect(),
            run_json: None,
            flagged: Vec::new(),
            stimulus: elab::Stimulus::default(),
            fidelity,
            inspect: None,
        });
    }
    // A project: read-only (ADR-007 D7). board.bbm and bb.lock must be what
    // `bb open` would write now.
    let dir = import::project_dir(a.project.as_deref())?;
    let mut p = project::Project::read(&dir)?;
    if let Some(h) = &p.schema_hint {
        eprintln!("bb run: warning: {h}");
    }
    let lock = bbpkg::lock::Lock::read(&dir.join("bb.lock"), &bbpkg::schema::Registry::current())?;
    if let Some(h) = lock.as_ref().and_then(bbpkg::lock::Lock::hint) {
        eprintln!("bb run: warning: {h}");
    }
    let mut res = registry::resolver(Some(&p), bbpkg::registry::Access::Locked)?;
    let imp = import::import(&p, import::Mode::Run, lock.as_ref(), &mut res)?;
    for w in imp.warnings.iter().chain(&res.warnings) {
        eprintln!("bb run: warning: {w}");
    }
    let bbm_path = dir.join(import::BOARD_FILE);
    let on_disk = fs::read(&bbm_path)
        .map_err(|e| format!("read {}: {e}: run `bb open`", bbm_path.display()))?;
    if on_disk != imp.board.to_text().as_bytes() {
        return Err(format!(
            "{} is not current (a source, package or bb.toml changed): run `bb open` (ADR-007 D7)",
            bbm_path.display()
        ));
    }
    for w in open::project_path_warnings(&dir, lock.as_ref(), &imp.locked_packages) {
        eprintln!("bb run: warning: {w}");
    }
    let d = imp.drift(lock.as_ref());
    if !d.is_empty() {
        return Err(format!(
            "{} does not match the packages and platforms (ADR-006 D8): {}; run `bb open`",
            dir.join("bb.lock").display(),
            d.iter()
                .map(|x| x.describe())
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    image_overrides(&mut p, &a.images)?;
    let bench = match &a.bench {
        Some(b) => project::Bench::read(b)?,
        None => project::Bench::empty(),
    };
    let (extra, files_json) = assert_files(&a.asserts)?;
    // ADR-009 D1: the command line wins over the bench's fidelity.
    let fidelity = a
        .fidelity
        .clone()
        .or_else(|| bench.fidelity.clone())
        .unwrap_or_else(|| "fast".into());
    let plan = elab::plan(&elab::PlanArgs {
        project: &p,
        imp: &imp,
        bench: &bench,
        bench_name: a.bench.as_deref().map(elab::bench_label),
        fidelity: &fidelity,
        lattice: a.renode_quantum,
        allow_unqualified: &a.allow_unqualified,
        cli_probes: &a.probes,
        extra_asserts: &extra,
        pi_oe_fixed: a.pi_oe_fixed,
        limits: a.limits,
        run_end: Some(a.duration),
    })?;
    for w in &plan.warnings {
        eprintln!("bb run: warning: {w}");
    }
    let mut run_json = plan.run_json;
    if !files_json.is_empty() {
        // The assertion files (ADR-010 Amendment 3), like the bench's text.
        run_json.push((
            "assert_files".to_string(),
            bbcore::cjson::Json::Arr(files_json),
        ));
    }
    let inspect = InspectFront {
        dir: dir.clone(),
        target: format!("{}:{}", p.simulate, plan.target),
        scope: plan.inspect_scope,
    };
    Ok(FrontEnd {
        inspect: Some(inspect),
        asserts: plan.asserts,
        assert_nodes: Some(plan.assert_nodes),
        board: plan.board,
        target: plan.target,
        firmware: plan.firmware,
        probes: plan.probes,
        run_json: Some(run_json),
        flagged: plan.flagged,
        stimulus: plan.stimulus,
        fidelity,
    })
}

/// `bb assert <run-dir> --assert <file> ... [--bench <file>] [--out <file>]`
/// (ADR-010 Amendment 3): evaluate assertions again on a finished run's
/// `events.jsonl`. The kinds that read only records (edges, logs, resets)
/// give what the run would give; the kinds that read solver points are
/// `not_evaluable` here. The nets are the kernel's as written (an MCU pin
/// is `<ref>.<pin>`). Prints the `assert` records (or writes them to
/// `--out`) and a summary line on stderr.
fn assert_main(args: &[String]) -> Result<(), String> {
    let mut dir = None;
    let mut files = Vec::new();
    let mut bench = None;
    let mut out = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--assert" => files.push(PathBuf::from(val()?)),
            "--bench" => bench = Some(PathBuf::from(val()?)),
            "--out" => out = Some(PathBuf::from(val()?)),
            s if !s.starts_with("--") && dir.is_none() => dir = Some(PathBuf::from(s)),
            s => return Err(format!("unknown argument {s:?}")),
        }
    }
    let dir = dir.ok_or("bb assert: give the run directory")?;
    let mut specs = match &bench {
        Some(b) => project::Bench::read(b)?.asserts,
        None => Vec::new(),
    };
    specs.extend(assert_files(&files)?.0);
    if specs.is_empty() {
        return Err("bb assert: no assertion (give --assert or a --bench with [[assert]])".into());
    }
    let path = dir.join("events.jsonl");
    let text = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut events = Vec::new();
    for (k, l) in text.lines().enumerate() {
        let ev = bbcore::Event::from_line(l)
            .map_err(|e| format!("{}:{}: {e}", path.display(), k + 1))?;
        events.push(ev);
    }
    // The run's end: its last grant's end.
    let t_end = events
        .iter()
        .filter_map(|e| match e {
            bbcore::Event::Grant { until_fs, .. } => Some(*until_fs),
            _ => None,
        })
        .max()
        .ok_or_else(|| {
            format!(
                "{}: no grant record (not a bb run's events)",
                path.display()
            )
        })?;
    let recs = bbcore::assert::replay(specs, &events, t_end, "fast")?;
    let mut sink = EventSink::new(Vec::new());
    for r in &recs {
        sink.emit(r).map_err(|e| e.to_string())?;
    }
    let buf = sink.into_inner();
    match &out {
        Some(o) => fs::write(o, &buf).map_err(|e| format!("write {}: {e}", o.display()))?,
        None => std::io::stdout()
            .write_all(&buf)
            .map_err(|e| e.to_string())?,
    }
    eprintln!("bb assert: {}", assert_summary(&recs));
    Ok(())
}

/// `3 pass, 1 fail (LSW-3), 0 not evaluable`.
fn assert_summary(recs: &[bbcore::Event]) -> String {
    use bbcore::event::AssertOutcome;
    let mut n = [0usize; 3];
    let mut failed = Vec::new();
    for r in recs {
        if let bbcore::Event::Assert { outcome, name, .. } = r {
            match outcome {
                AssertOutcome::Pass => n[0] += 1,
                AssertOutcome::Fail => {
                    n[1] += 1;
                    failed.push(name.as_str());
                }
                AssertOutcome::NotEvaluable => n[2] += 1,
            }
        }
    }
    format!(
        "{} pass, {} fail{}, {} not evaluable",
        n[0],
        n[1],
        if failed.is_empty() {
            String::new()
        } else {
            format!(" ({})", failed.join(", "))
        },
        n[2]
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // `bb run --help` and `bb assert --help`: their usage is bb's own.
        Some("run" | "assert") if args[1..].iter().any(|a| a == "-h" || a == "--help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("run") => match parse_args(&args[1..]) {
            Err(e) => {
                eprintln!("bb: {e}");
                ExitCode::FAILURE
            }
            Ok(a) => match run(a) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("bb: {e}");
                    // A failed run's memory too (ADR-015 G1: the stall
                    // repro ends in bounded memory).
                    if let Some(kb) = peak_rss_kb() {
                        eprintln!("bb run: peak RSS {kb} kB (bb's VmHWM)");
                    }
                    ExitCode::FAILURE
                }
            },
        },
        Some("assert") => match assert_main(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("bb: {e}");
                ExitCode::FAILURE
            }
        },
        Some("test") => test_cmd::main(&args[1..]),
        Some("pool") => pool::main(&args[1..]),
        Some("open") => open::main(&args[1..]),
        Some("flash") => flash::main(&args[1..]),
        Some("probe") => probe_cmd::main(&args[1..]),
        Some("pkg") => pkg::main(&args[1..]),
        Some("registry") => registry::main(&args[1..]),
        Some("-h" | "--help" | "help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR-009 D5 / G9 (milestone P2): the pi glue's text, and its DC
    /// operating point with oe = 0 on a net whose only DC path is the glue
    /// (examples/feedback's RC: PA5 -> 1k -> SENSE -> 1 uF): it solves with
    /// the high-Z leakage and fails without it (the negative control: the
    /// gate is not vacuous), and it solves with oe = 1.
    #[test]
    fn pi_glue_text_and_high_z_operating_point() {
        let text = "* rc\n*bb part U1 engine=renode platform=stm32f103\n\
                    *bb pin U1.PA5 net=PA5 model=digital_out voh=3.3 vol=0 rise=5ns fall=7ns \
                    zout=25\nR2 PA5 SENSE 1k\nC1 SENSE 0 1u\n.end\n";
        let mut board = board::parse(text).unwrap();
        board.pi_glue.insert(
            "U1.PA5".into(),
            board::PiGlue {
                rail: board::PiRail::StandIn,
                vss: "0".into(),
                rhiz: board::RHIZ_DEFAULT,
            },
        );
        let pins: Vec<&board::PinBinding> = board.pins.iter().collect();
        let (deck, inputs, oes) = pi_glue_deck(&board, &pins, false, true).unwrap();
        assert_eq!(
            deck,
            "* bb: pi digital_out glue (ADR-009 D5, glue rule 11)\n\
             V_bb_U1_PA5_rail __pi_rail_U1_PA5 0 dc 3.3e0\n\
             V_bb_U1_PA5 __pi_s_U1_PA5 0 dc 0 external\n\
             V_bb_U1_PA5_oe __pi_oe_U1_PA5 0 dc 0\n\
             B_bb_U1_PA5_hi __pi_rail_U1_PA5 PA5 I = \
             V(__pi_oe_U1_PA5)*V(__pi_s_U1_PA5)*(V(__pi_rail_U1_PA5)-V(PA5))/2.5e1\n\
             B_bb_U1_PA5_lo PA5 0 I = V(__pi_oe_U1_PA5)*(1-V(__pi_s_U1_PA5))*V(PA5)/2.5e1\n\
             R_bb_U1_PA5_hz PA5 0 1e8\n"
        );
        assert!(oes.is_empty());
        assert_eq!(inputs.len(), 1);
        let Drive::Digital { model, initial } = inputs[0].drive else {
            panic!("{:?}", inputs[0].drive)
        };
        assert_eq!(
            (model.voh, model.vol, model.rise, model.fall, model.zout, initial),
            (
                1.0,
                0.0,
                Time::from_ns(5),
                Time::from_ns(7),
                0.0,
                Level::Low
            )
        );
        let body = text.trim_end().trim_end_matches(".end");
        let op = |deck: &str| {
            let mut c = NgspiceConfig::new(
                format!("{body}{deck}"),
                Time::from_us(10),
                Time::from_us(10),
            );
            c.inputs = inputs.clone();
            bb_analog_ngspice::operating_point(&c)
        };
        op(&deck).expect("oe = 0 with the high-Z leakage");
        let no_hz: String = deck
            .lines()
            .filter(|l| !l.starts_with("R_bb_U1_PA5_hz"))
            .map(|l| format!("{l}\n"))
            .collect();
        let e = op(&no_hz).expect_err("oe = 0 without a DC path must fail");
        assert!(
            e.to_string().to_lowercase().contains("pa5")
                || e.to_string().to_lowercase().contains("sense"),
            "{e}"
        );
        let (on, ..) = pi_glue_deck(&board, &pins, false, false).unwrap();
        assert!(on.contains("V_bb_U1_PA5_oe __pi_oe_U1_PA5 0 dc 1\n"));
        op(&on).expect("oe = 1");
    }

    #[test]
    fn watchdog_option_and_op_views() {
        // ADR-015 D1: --ngspice-watchdog <per cell>,<without progress>.
        let w = parse_watchdog("5000,300").unwrap();
        assert_eq!(
            (w.max_points_per_cell, w.max_points_without_progress),
            (5000, 300)
        );
        assert!(parse_watchdog("5000").is_err());
        assert!(parse_watchdog("0,10").is_err());
        // ADR-015 D4: an operating-point failure's nodes name the instances on
        // them: an internal node its instance, a top-level node every
        // instance connected to it.
        let deck = "* board\nXU1 VIN OUT GND lsw params: ron=1\nXU2 OUT\n+ 0 load\nR1 OUT 0 1k\n";
        let v = op_views(
            deck,
            &["xu1.ct".into(), "out".into(), "nowhere".into()],
            &[],
        );
        assert_eq!(
            v,
            "; the views on those nodes: xu1.ct: xu1 (.subckt lsw); out: xu1 (.subckt lsw), xu2 \
             (.subckt load)"
        );
        assert_eq!(op_views(deck, &["vin2".into()], &[]), "");
    }

    #[test]
    fn rates_are_exact() {
        assert_eq!(parse_rate("1MHz").unwrap(), Time::from_us(1));
        assert_eq!(parse_rate("100kHz").unwrap(), Time::from_us(10));
        assert_eq!(parse_rate("10kHz").unwrap(), Time::from_us(100));
        assert_eq!(parse_rate("2.5MHz").unwrap(), Time::from_ns(400));
        assert!(parse_rate("3Hz").is_err()); // 333.33.. ms is not whole fs
        assert!(parse_rate("0Hz").is_err());
        assert!(parse_rate("10").is_err());
    }

    /// The librenode trial: `--renode-transport` (hidden from the usage),
    /// else `BB_RENODE_TRANSPORT`, else tcp; `--gdb` refused in process.
    #[test]
    fn renode_transport_option_and_variable() {
        let v: Vec<String> = "--netlist b.cir --firmware f.elf --target U1 --for 10ms \
             --probe net:PA5 --out out"
            .split(' ')
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        let none = |_: &str| None;
        let var = |val: &'static str| {
            move |k: &str| (k == bb_cpu_renode::inproc::TRANSPORT_ENV).then(|| val.to_string())
        };
        let with = |extra: &[&str]| {
            let mut w = v.clone();
            w.extend(extra.iter().map(|s| s.to_string()));
            w
        };
        assert_eq!(
            parse_args_env(&v, none).unwrap().renode_transport,
            Transport::Tcp
        );
        assert_eq!(
            parse_args_env(&v, var("inproc")).unwrap().renode_transport,
            Transport::Inproc
        );
        assert_eq!(
            parse_args_env(&v, var("")).unwrap().renode_transport,
            Transport::Tcp,
            "an empty variable is unset"
        );
        let tcp = with(&["--renode-transport", "tcp"]);
        assert_eq!(
            parse_args_env(&tcp, var("inproc"))
                .unwrap()
                .renode_transport,
            Transport::Tcp,
            "the option over the variable"
        );
        let inproc = with(&["--renode-transport", "inproc"]);
        assert_eq!(
            parse_args_env(&inproc, var("tcp"))
                .unwrap()
                .renode_transport,
            Transport::Inproc
        );
        assert_eq!(
            parse_args_env(&with(&["--renode-transport", "socket"]), none)
                .err()
                .unwrap(),
            "--renode-transport: tcp or inproc, not 'socket'"
        );
        assert_eq!(
            parse_args_env(&v, var("local")).err().unwrap(),
            "BB_RENODE_TRANSPORT: tcp or inproc, not 'local'"
        );
        assert!(
            parse_args_env(&tcp, var("local")).is_ok(),
            "the variable is not read when the option is given"
        );
        // A non-UTF-8 value reaches parse_args_env lossily (U+FFFD) and is
        // refused, never taken as unset.
        assert_eq!(
            parse_args_env(&v, var("in\u{FFFD}proc")).err().unwrap(),
            "BB_RENODE_TRANSPORT: tcp or inproc, not 'in\u{FFFD}proc'"
        );
        // --gdb is refused in process, from the option and the variable.
        let g = with(&["--gdb", "0", "--renode-transport", "inproc"]);
        let e = parse_args_env(&g, none).err().unwrap();
        assert!(
            e.starts_with("--gdb is not supported with --renode-transport inproc"),
            "{e}"
        );
        let g = with(&["--gdb", "0"]);
        assert!(parse_args_env(&g, var("inproc")).is_err());
        assert!(parse_args_env(&g, none).is_ok());
        // Hidden from the usage (the docs site names every option of it).
        assert!(!USAGE.contains("--renode-transport"));
        assert!(!USAGE.contains("BB_RENODE_TRANSPORT"));
    }

    #[test]
    fn args_parse() {
        let v: Vec<String> = "--netlist b.cir --firmware f.elf --target U1 --for 500ms \
             --probe net:LED_A --probe net:PA5 --out out --sample-rate 1MHz"
            .split(' ')
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        let a = parse_args(&v).unwrap();
        assert_eq!(a.duration, Time::from_ms(500));
        assert_eq!(a.probes, vec!["LED_A", "PA5"]);
        assert_eq!(a.netlist.as_deref(), Some(std::path::Path::new("b.cir")));
        assert_eq!(a.max_quantum, Time::from_ms(10));
        assert_eq!(a.renode_quantum, Time::from_us(10));
        let mut q = v.clone();
        q.extend([
            "--max-quantum".into(),
            "1ms".into(),
            "--renode-quantum".into(),
            "100us".into(),
        ]);
        let qa = parse_args(&q).unwrap();
        assert_eq!(
            (qa.max_quantum, qa.renode_quantum),
            (Time::from_ms(1), Time::from_us(100))
        );
        let mut off = v.clone();
        off.extend(["--max-quantum".into(), "15us".into()]);
        assert!(parse_args(&off).is_err(), "max quantum off the lattice");
        assert_eq!(a.sample_period, Time::from_us(1));
        assert_eq!(a.verify, Verify::Edges);
        let mut v2 = v.clone();
        v2.extend(["--verify".to_string(), "every".to_string()]);
        assert_eq!(parse_args(&v2).unwrap().verify, Verify::Every);
        v2.push("--no-verify".into());
        assert_eq!(parse_args(&v2).unwrap().verify, Verify::Final);
        let mut v3 = v.clone();
        v3.extend(["--verify".to_string(), "sometimes".to_string()]);
        assert!(parse_args(&v3).is_err());
        let mut bad = v.clone();
        bad.push("--bogus".into());
        assert!(parse_args(&bad).is_err());
        assert_eq!(a.engine_order, EngineOrder::McuFirst);
        let mut o = v.clone();
        o.extend(["--engine-order".into(), "analog-first".into()]);
        assert_eq!(
            parse_args(&o).unwrap().engine_order,
            EngineOrder::AnalogFirst
        );
        o.extend(["--engine-order".into(), "random".into()]);
        assert!(parse_args(&o).is_err());
        // Default: on wherever the plugin is loaded (decided in run()).
        assert!(a.lookahead.is_none() && a.plugin == PluginMode::Auto);
        let mut la = v.clone();
        la.extend(["--lookahead".into(), "on".into()]);
        assert_eq!(parse_args(&la).unwrap().lookahead, Some(true));
        la.extend(["--lookahead-plugin".into(), "always".into()]);
        assert_eq!(parse_args(&la).unwrap().plugin, PluginMode::Always);
        la.extend(["--lookahead-plugin".into(), "never".into()]);
        assert!(parse_args(&la).is_err(), "on without the plugin");
        let mut lo = v.clone();
        lo.extend(["--lookahead".into(), "off".into()]);
        assert_eq!(parse_args(&lo).unwrap().lookahead, Some(false));
        let mut ln = v.clone();
        ln.extend(["--lookahead-plugin".into(), "never".into()]);
        assert!(
            parse_args(&ln).unwrap().lookahead.is_none(),
            "default without the plugin"
        );
        let mut lb = v.clone();
        lb.extend(["--lookahead".into(), "maybe".into()]);
        assert!(parse_args(&lb).is_err());
        assert!(a.renode_pool, "default: the pool in $BB_RENODE_POOL");
        let mut po = v.clone();
        po.extend(["--renode-pool".into(), "off".into()]);
        assert!(!parse_args(&po).unwrap().renode_pool);
        po.extend(["--renode-pool".into(), "always".into()]);
        assert!(parse_args(&po).is_err());
        // ADR-008 D10: --gdb <port>, waiting at reset by default; it forces
        // lookahead off, so an explicit `--lookahead on` is refused.
        assert_eq!((a.gdb, a.gdb_wait), (None, true));
        let mut g = v.clone();
        g.extend(["--gdb".into(), "3333".into()]);
        let ga = parse_args(&g).unwrap();
        assert_eq!((ga.gdb, ga.gdb_wait), (Some(3333), true));
        let mut gw = g.clone();
        gw.extend(["--gdb-wait".into(), "off".into()]);
        assert!(!parse_args(&gw).unwrap().gdb_wait);
        let mut gl = g.clone();
        gl.extend(["--lookahead".into(), "on".into()]);
        assert!(parse_args(&gl).is_err(), "--gdb with --lookahead on");
        let mut glo = g.clone();
        glo.extend(["--lookahead".into(), "off".into()]);
        assert!(parse_args(&glo).is_ok());
        let mut gb = v.clone();
        gb.extend(["--gdb".into(), "70000".into()]);
        assert!(parse_args(&gb).is_err(), "not a port");
        let mut wo = v.clone();
        wo.extend(["--gdb-wait".into(), "on".into()]);
        assert!(parse_args(&wo).is_err(), "--gdb-wait without --gdb");
        // ADR-003 Amendment 13: --renode-drive, auto by default since held
        // step 3 (Amendment 15).
        assert_eq!(a.renode_drive, DriveChoice::Auto);
        for (s, d) in [
            ("run-for", DriveChoice::RunFor),
            ("held", DriveChoice::Held),
            ("auto", DriveChoice::Auto),
        ] {
            let mut rd = v.clone();
            rd.extend(["--renode-drive".into(), s.into()]);
            assert_eq!(parse_args(&rd).unwrap().renode_drive, d);
        }
        let mut rb = v.clone();
        rb.extend(["--renode-drive".into(), "lockstep".into()]);
        let e = parse_args(&rb).err().expect("an unknown drive");
        assert!(e.contains("--renode-drive") && e.contains("run-for"), "{e}");
        let mut rn = v.clone();
        rn.push("--renode-drive".into());
        assert!(parse_args(&rn).is_err(), "no value");
    }

    /// ADR-003 Amendment 13, "Selection": the drive by the engine's
    /// predicate. run-for is always run-for; held runs held or is refused
    /// with the reason and its remedy; auto runs held when it may, is
    /// simply run-for on a run that is not one-cell, and on a one-cell run
    /// that another clause keeps on run-for says why.
    #[test]
    fn drive_selection() {
        let l = Time::from_us(10);
        let grants = |max_quantum: Time, cyclic: bool, lookahead: bool| GrantFacts {
            lattice: l,
            max_quantum,
            cyclic,
            lookahead,
            loop_quantum: None,
        };
        let facts = |g: GrantFacts, gdb: bool, brown_out: bool| HeldFacts {
            grants: Some(g),
            gdb,
            brown_out,
            fault: false,
        };
        let ten_ms = Time::from_ms(10);
        // One cell: --max-quantum = L, or a feedback board with the
        // kernel's lookahead off.
        let one_cell = [
            grants(l, false, false),
            grants(l, true, true),
            grants(ten_ms, true, false),
        ];
        // Not one cell: bb's defaults on an acyclic board, a feedback
        // board with lookahead on, an acyclic board with lookahead off.
        let longer = [
            grants(ten_ms, false, true),
            grants(ten_ms, true, true),
            grants(ten_ms, false, false),
        ];
        for g in one_cell {
            let f = facts(g, false, false);
            assert_eq!(
                select_drive(DriveChoice::Held, &f).unwrap(),
                (RenodeDrive::Held, None)
            );
            assert_eq!(
                select_drive(DriveChoice::Auto, &f).unwrap(),
                (RenodeDrive::Held, None)
            );
            assert_eq!(
                select_drive(DriveChoice::RunFor, &f).unwrap(),
                (RenodeDrive::RunFor, None)
            );
            // --gdb and a brown-out input: held refused, auto falls back
            // and says why.
            for (gdb, bor, why) in [(true, false, "--gdb"), (false, true, "#bor")] {
                let f = facts(g, gdb, bor);
                let e = select_drive(DriveChoice::Held, &f).unwrap_err();
                assert!(
                    e.starts_with("--renode-drive held: ")
                        && e.contains(why)
                        && e.contains("--renode-drive run-for")
                        && e.contains("ADR-003 Amendment 13"),
                    "{e}"
                );
                let (d, note) = select_drive(DriveChoice::Auto, &f).unwrap();
                assert_eq!(d, RenodeDrive::RunFor);
                let note = note.expect("auto says why");
                assert!(
                    note.starts_with("bb run: Renode drive run-for (auto: ") && note.contains(why),
                    "{note}"
                );
                assert_eq!(
                    select_drive(DriveChoice::RunFor, &f).unwrap(),
                    (RenodeDrive::RunFor, None)
                );
            }
        }
        for g in longer {
            let f = facts(g, false, false);
            let e = select_drive(DriveChoice::Held, &f).unwrap_err();
            assert!(
                e.contains("longer than one lattice cell") && e.contains("--max-quantum"),
                "{e}"
            );
            // auto: simply run-for, with no line.
            assert_eq!(
                select_drive(DriveChoice::Auto, &f).unwrap(),
                (RenodeDrive::RunFor, None)
            );
            // Not one cell comes first: with --gdb too, auto says nothing.
            assert_eq!(
                select_drive(DriveChoice::Auto, &facts(g, true, true)).unwrap(),
                (RenodeDrive::RunFor, None)
            );
        }
    }

    /// ADR-017 D1: `--inspect <port>` and its refusals, beside `--gdb`'s.
    /// (The memory bound is refused after elaboration, `inspect::prepare`;
    /// its test is in `inspect`.)
    #[test]
    fn inspect_option_and_refusals() {
        let with = |extra: &str| {
            let v: Vec<String> = format!("--for 1ms --out out {extra}")
                .split(' ')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
            parse_args(&v)
        };
        assert_eq!(with("").unwrap().inspect, None);
        let a = with("--gdb 0 --inspect 0").unwrap();
        assert_eq!((a.gdb, a.inspect), (Some(0), Some(0)), "both free ports");
        let a = with("--gdb 3333 --inspect 3334 --gdb-wait off").unwrap();
        assert_eq!(
            (a.gdb, a.inspect, a.gdb_wait),
            (Some(3333), Some(3334), false)
        );
        let err = |extra: &str, want: &str| {
            let e = with(extra)
                .err()
                .unwrap_or_else(|| panic!("{extra}: accepted"));
            assert!(e.contains(want), "{extra}: {e}");
        };
        err(
            "--inspect 0",
            "--inspect needs --gdb: it shows the board while the firmware is halted",
        );
        err("--inspect 0", "ADR-017 D1");
        err("--gdb 0 --inspect 70000", "--inspect: expected a TCP port");
        err("--gdb 0 --inspect", "--inspect needs a value");
        err("--gdb 3333 --inspect 3333", "the same port as --gdb");
        err(
            "--gdb 0 --inspect 0 --elaborate-only",
            "--elaborate-only starts no run",
        );
        err(
            "--gdb 0 --inspect 0 --operating-point",
            "--operating-point starts no run",
        );
        err(
            "--gdb 0 --inspect 0 --netlist b.cir --firmware f.elf --target U1 --probe net:A",
            "a board file has neither a schematic nor board.bbm",
        );
        // The usage names the option; the URL line (`bb run: inspector:
        // http://...`) is printed by `run`, never in the usage.
        assert!(!USAGE.contains("inspector: http") && USAGE.contains("[--inspect <port>]"));
    }

    /// ADR-017 D1 with the held drive (ADR-003 Amendment 13): `--inspect`
    /// needs `--gdb`, which keeps the `RUN_FOR` drive, so an inspected run
    /// always runs on it. On a one-cell run that could otherwise run held,
    /// `--renode-drive held` is refused through `--gdb`'s clause and `auto`
    /// picks `run-for` and says why; the same run without `--gdb` and
    /// `--inspect` runs held. On a run that is not one-cell (an acyclic
    /// board at bb's defaults, which `--gdb` leaves at 10 ms grants), the
    /// predicate's first clause refuses `held` before `--gdb`'s, and `auto`
    /// picks `run-for` without a line.
    #[test]
    fn inspect_runs_on_the_run_for_drive() {
        let l = Time::from_us(10);
        let one_cell = GrantFacts {
            lattice: l,
            max_quantum: l,
            cyclic: false,
            lookahead: false,
            loop_quantum: None,
        };
        // An acyclic board at bb's defaults under --gdb: the kernel's
        // lookahead is off (ADR-008 D10), which does not cap an acyclic
        // plan's grants, so they stay at --max-quantum.
        let acyclic_defaults = GrantFacts {
            max_quantum: Time::from_ms(10),
            ..one_cell
        };
        assert!(one_cell.one_cell() && !acyclic_defaults.one_cell());
        let parsed = |args: &str, extra: &str, choice: &str, g: GrantFacts| {
            let v: Vec<String> = format!("--for 1ms --out out {args} {extra}")
                .split(' ')
                .chain(["--renode-drive", choice])
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
            let a = parse_args(&v).unwrap();
            let mut rcfg = RenodeConfig::stm32f103(PathBuf::from("renode"), PathBuf::from("f.elf"));
            set_debug(&mut rcfg, &a);
            (a.renode_drive, rcfg.held_facts(Some(g)))
        };
        let facts =
            |extra: &str, choice: &str| parsed("--max-quantum 10us", extra, choice, one_cell);
        let at_defaults = |extra: &str, choice: &str| parsed("", extra, choice, acyclic_defaults);
        for extra in [
            "--gdb 0 --inspect 0",
            "--gdb 3333 --inspect 3334 --gdb-wait off",
        ] {
            // Not one cell: clause 1 refuses held first, with its remedy
            // (the one-cell reference or run-for); auto is run-for, silent.
            let (choice, f) = at_defaults(extra, "held");
            assert!(f.gdb, "{extra}: --gdb reaches the predicate");
            let e = select_drive(choice, &f).unwrap_err();
            assert!(
                e.starts_with("--renode-drive held: ")
                    && e.contains("longer than one lattice cell")
                    && !e.contains("--gdb")
                    && e.contains("--renode-drive run-for"),
                "{extra}: {e}"
            );
            let (choice, f) = at_defaults(extra, "auto");
            assert_eq!(
                select_drive(choice, &f).unwrap(),
                (RenodeDrive::RunFor, None),
                "{extra}"
            );
            let (choice, f) = at_defaults(extra, "run-for");
            assert_eq!(
                select_drive(choice, &f).unwrap(),
                (RenodeDrive::RunFor, None)
            );
            // One cell: --gdb's clause.
            let (choice, f) = facts(extra, "held");
            assert!(f.gdb, "{extra}: --gdb reaches the predicate");
            let e = select_drive(choice, &f).unwrap_err();
            assert!(
                e.starts_with("--renode-drive held: ")
                    && e.contains("--gdb")
                    && e.contains("--renode-drive run-for"),
                "{extra}: {e}"
            );
            let (choice, f) = facts(extra, "auto");
            let (d, note) = select_drive(choice, &f).unwrap();
            assert_eq!(d, RenodeDrive::RunFor, "{extra}");
            assert!(note.is_some_and(|n| n.contains("--gdb")), "{extra}");
            let (choice, f) = facts(extra, "run-for");
            assert_eq!(
                select_drive(choice, &f).unwrap(),
                (RenodeDrive::RunFor, None)
            );
        }
        // The control: the same one-cell run without them may run held.
        let (choice, f) = facts("", "held");
        assert!(!f.gdb);
        assert_eq!(select_drive(choice, &f).unwrap(), (RenodeDrive::Held, None));
    }
}
