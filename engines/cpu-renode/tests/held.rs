//! ADR-003 Amendment 13 (HG1): the held Renode drive against the `RUN_FOR`
//! drive, on the engine's own gate firmware.
//!
//! - The STM32F103 blinky and busy-loop firmware one-cell in both drives,
//!   through the kernel with its `grant` records: at K = 1, 100 and 1000
//!   the whole event stream is identical, with one registration, one t = 0
//!   hold and one hold per cell; at K = 100 with a reconnect every 500
//!   messages and a cross-check after every cell, the registrations are the
//!   reconnects plus one.
//! - Inputs: sub-cell pulses into the `exti_pulse` firmware's EXTI line,
//!   applied while Renode is held, give the `RUN_FOR` drive's edges, at K
//!   = 1000, 50 and 1 (an input in a chunk's last hold) and at K = 50 with
//!   a reconnect at every chunk start.
//! - The nRF52840 `nrf_ppi` image (a PPI task, the stock synced-state
//!   deferral the amendment's rule 2 names) one-cell in both drives, and
//!   held at K = 100 with a reconnect every 500 messages: byte for byte.
//! - The board inspector's grant mirror (ADR-017 D4) in both drives: on
//!   `exti_pulse` (an ISR's edges, received inside a cell) and on
//!   `nrf_ppi` at K = 100 with reconnects (the PPI task's edges, stamped
//!   at a chunk's end and received after its last hold), the mirror's
//!   pending edges equal the engine's transitions after every advance.
//! - Rule 3, the reset fence: `nrf_reset.elf` requests `SYSRESETREQ` in the
//!   cell where an input rises. With the fence off the drives diverge as the
//!   source predicts (the input survives the reset in the `RUN_FOR` drive
//!   and is lost in the held drive); with the fence on, the held run fails
//!   with the fence's message.
//! - The refusals: the predicate's clauses, a pool, the run's end, K, a
//!   longer grant, a fault, an advance past the run's end, `end_of_run`
//!   before the run's end (Renode stays held), and a reconnect with a chunk
//!   in flight.
//! - `Fault::BadHoldAck`, the `renode.log` check's negative controls: an
//!   `InvalidCommand`, an `Error` and a wrong id change no output and are
//!   flagged by the log check, and the first External Control line of
//!   each is the line `make held-equiv`'s log check plants for it
//!   (`BAD_ANSWER_LINES` in `scripts/check_held_equiv.py`); a second answer
//!   is flagged too. The clean
//!   held run and the "noop" engine-test configuration (every hold answered
//!   at once, one cell per `RUN_FOR`) equal the `RUN_FOR` drive, and the
//!   clean log has the `RUN_FOR` log's warning and error lines.
//!
//! The drop with a chunk in flight and the JIT profile are in `held_drop.rs`
//! (it sets `BB_CACHE_DIR`, so it runs alone in its own binary).
//!
//! Needs Renode and arm-none-eabi-gcc like `blinky.rs` (`BB_REQUIRE_RENODE`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bb_cpu_renode::{
    find_renode, held_eligible, pending_edges, BadAck, CpuInspect, Drive, Fault, GrantFacts,
    HeldFacts, HeldRefusal, HeldStats, PendingEdge, PinDirection, PinSpec, RenodeConfig,
    RenodeEngine, Verify,
};
use bbcore::{
    Direction, Engine, EngineError, Event, EventSink, Level, LogRecord, PinSignal, PinSignals,
    ResetRecord, Scheduler, SchedulerConfig, SolverPoint, Time, Transition,
};

/// The default grant lattice (`--renode-quantum`).
const L: Time = Time::from_us(10);

static BUILD: Mutex<()> = Mutex::new(());

fn skip(msg: &str) {
    let required = std::env::var("BB_REQUIRE_RENODE").is_ok_and(|v| v == "1");
    assert!(!required, "BB_REQUIRE_RENODE=1 but {msg}");
    eprintln!("SKIP: {msg}");
}

/// `<dir>/build/<name>.elf` (`dir` relative to this crate), built on demand.
fn firmware(dir: &str, name: &str) -> Option<PathBuf> {
    let _g = BUILD.lock().unwrap_or_else(|e| e.into_inner());
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(dir);
    let elf = dir.join(format!("build/{name}.elf"));
    let ok = Command::new("make")
        .arg("-s")
        .arg("-C")
        .arg(&dir)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        let have_gcc = Command::new("arm-none-eabi-gcc")
            .arg("--version")
            .output()
            .is_ok();
        assert!(!have_gcc, "building {} failed", elf.display());
        skip("arm-none-eabi-gcc not installed (run `make setup`)");
        return None;
    }
    Some(elf)
}

fn renode() -> Option<PathBuf> {
    let r = find_renode();
    if r.is_none() {
        skip("renode not installed (run `make setup`, or set BB_RENODE)");
    }
    r
}

/// The STM32F103 with `examples/spike/firmware/build/<name>.elf` (PA5 out).
fn stm32(name: &str) -> Option<RenodeConfig> {
    let r = renode()?;
    let elf = firmware("../../examples/spike/firmware", name)?;
    let mut cfg = RenodeConfig::stm32f103(r, elf);
    cfg.quantum = L;
    Some(cfg)
}

/// Breadboard's nRF52840 with `tests/firmware/nrf52840/build/<name>.elf`.
fn nrf(name: &str, pins: Vec<PinSpec>) -> Option<RenodeConfig> {
    let r = renode()?;
    let elf = firmware("tests/firmware/nrf52840", name)?;
    let mut cfg = RenodeConfig::nrf52840(r, elf);
    cfg.name = "U1".into();
    cfg.pins = pins;
    cfg.quantum = L;
    Some(cfg)
}

/// `cfg` in the held drive to `t_end` at K = `k`. A held run never leases,
/// so the pool that `make cargo-test` names is dropped.
fn held(cfg: &RenodeConfig, t_end: Time, k: u64) -> RenodeConfig {
    let mut c = cfg.clone();
    c.drive = Drive::Held;
    c.run_end = Some(t_end);
    c.held_chunk_cells = k;
    c.pool = None;
    c
}

/// A private directory for `renode.log` copies (`RenodeConfig::log_copy`).
fn log_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bb-held-log-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// The External Control warning and error lines of a `renode.log` (the
/// client is named `bb`, `ec::create_client_line`).
fn ec_log_lines(log: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(log).unwrap_or_else(|e| panic!("{}: {e}", log.display()));
    text.lines()
        .filter(|l| l.contains("[ERROR] bb:") || l.contains("[WARNING] bb:"))
        .map(String::from)
        .collect()
}

/// The warning and error lines of a `renode.log`, timestamps and the
/// collapsed-repeat suffix stripped, without Renode's `Thread has been
/// woken up` diagnostic (both drives emit it; ADR-003 Amendment 13), as a
/// sorted set.
fn warning_set(log: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(log).unwrap_or_else(|e| panic!("{}: {e}", log.display()));
    let mut v: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let l = l.strip_prefix("(bb) ").unwrap_or(l);
            let rest = l.strip_prefix('[')?.split_once("] ")?.1;
            (rest.starts_with("[WARNING]") || rest.starts_with("[ERROR]")).then(|| rest.to_string())
        })
        .filter(|l| !l.contains("Thread has been woken up"))
        .map(|l| match l.rsplit_once(" (") {
            Some((head, n)) if n.trim_end_matches(')').parse::<u64>().is_ok() => head.into(),
            _ => l,
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// A [`RenodeEngine`] under the kernel, reporting its held counters at the
/// end of the run. Every method delegates. With `inspect` it also checks
/// the grant mirror ([`MirrorCheck`]).
struct Probe {
    e: RenodeEngine,
    stats: Arc<Mutex<Option<HeldStats>>>,
    mirror: Option<MirrorCheck>,
}

/// ADR-017 D4 in either drive: right after each advance, before the kernel
/// reads the engine's trace, the grant mirror covers exactly that grant and
/// its pending edges are the transitions the engine then reports for it.
struct MirrorCheck {
    m: Arc<Mutex<CpuInspect>>,
    names: Vec<String>,
    quantum_ns: u64,
    /// The grant start, and the grant's own start with the pending edges
    /// read after its advance.
    from: Time,
    pending: Option<(Time, Vec<PendingEdge>)>,
    out: Arc<Mutex<MirrorStats>>,
}

#[derive(Clone, Debug, Default)]
struct MirrorStats {
    /// Grants checked, and the pending edges among them.
    grants: u64,
    edges: u64,
    /// The pending edges 1 fs after their grant's start (lattice rule 1):
    /// GPIO events stamped at the grant start, which the `RUN_FOR` drive
    /// carries from the last grant's end and the held drive receives after
    /// the hold there (at a chunk's end, in `finish_chunk`), both after the
    /// mirror's reset.
    at_start: u64,
    /// The first disagreement, if any.
    mismatch: Option<String>,
}

impl MirrorCheck {
    fn after_advance(&mut self, t: Time) {
        let v = self.m.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let want = Some((self.from.as_fs() / 1_000_000, t.as_fs() / 1_000_000));
        if v.grant_ns != want {
            self.fail(format!("mirror grant {:?}, expected {want:?}", v.grant_ns));
        }
        if self.pending.is_some() {
            self.fail(format!(
                "({}, {t}]: the last trace was never read",
                self.from
            ));
        }
        self.pending = Some((self.from, pending_edges(&v, self.quantum_ns)));
        self.from = t;
    }

    fn after_trace(&mut self, trace: &[Transition]) {
        let Some((start, pending)) = self.pending.take() else {
            return; // the kernel's initial read, before any advance
        };
        let reported: Vec<(String, Time, Level)> = trace
            .iter()
            .map(|tr| match tr.signal {
                PinSignal::Digital { level, .. } => (tr.pin.clone(), tr.t, level),
                ref s => panic!("{}: an analog transition {s:?}", tr.pin),
            })
            .collect();
        let mirrored: Vec<(String, Time, Level)> = pending
            .iter()
            .map(|p| (self.names[p.pin].clone(), p.t, p.level))
            .collect();
        let mut o = self.out.lock().unwrap();
        o.grants += 1;
        o.edges += mirrored.len() as u64;
        let at_start = start + Time::from_fs(1);
        o.at_start += pending.iter().filter(|p| p.t == at_start).count() as u64;
        if mirrored != reported && o.mismatch.is_none() {
            o.mismatch = Some(format!(
                "grant ending {}: pending {mirrored:?}, reported {reported:?}",
                self.from
            ));
        }
    }

    fn fail(&self, msg: String) {
        let mut o = self.out.lock().unwrap();
        if o.mismatch.is_none() {
            o.mismatch = Some(msg);
        }
    }
}

impl Engine for Probe {
    fn name(&self) -> &str {
        self.e.name()
    }
    fn next_safe_time(&mut self, now: Time) -> Time {
        self.e.next_safe_time(now)
    }
    fn advance_to(&mut self, t: Time) -> Result<(), EngineError> {
        self.e.advance_to(t)?;
        if let Some(m) = &mut self.mirror {
            m.after_advance(t);
        }
        Ok(())
    }
    fn read_outputs(&mut self) -> Result<PinSignals, EngineError> {
        self.e.read_outputs()
    }
    fn apply_inputs(&mut self, inputs: &PinSignals) -> Result<(), EngineError> {
        self.e.apply_inputs(inputs)
    }
    fn read_output_trace(&mut self) -> Result<Option<Vec<Transition>>, EngineError> {
        let tr = self.e.read_output_trace()?;
        if let Some(m) = &mut self.mirror {
            m.after_trace(tr.as_deref().unwrap_or_default());
        }
        Ok(tr)
    }
    fn apply_input_trace(
        &mut self,
        base: &PinSignals,
        trace: &[Transition],
    ) -> Result<(), EngineError> {
        self.e.apply_input_trace(base, trace)
    }
    fn grant_lattice(&self) -> Option<Time> {
        self.e.grant_lattice()
    }
    fn sample_output(&self, pin: &str, t: Time) -> Option<PinSignal> {
        self.e.sample_output(pin, t)
    }
    fn solver_points(&self, pin: &str) -> Option<Vec<SolverPoint>> {
        self.e.solver_points(pin)
    }
    fn drain_logs(&mut self) -> Vec<LogRecord> {
        self.e.drain_logs()
    }
    fn drain_resets(&mut self) -> Vec<ResetRecord> {
        self.e.drain_resets()
    }
    fn quiet_until(&mut self, now: Time) -> Time {
        self.e.quiet_until(now)
    }
    fn input_is_sampled(&self, pin: &str) -> bool {
        self.e.input_is_sampled(pin)
    }
    fn input_ends_promise(&self, pin: &str) -> bool {
        self.e.input_ends_promise(pin)
    }
    fn can_stop_early(&self) -> bool {
        self.e.can_stop_early()
    }
    fn advance_until(&mut self, t: Time, watch: &[String]) -> Result<Time, EngineError> {
        // Not called in a one-cell run (lookahead off); a mirror check
        // would need the stop time.
        assert!(self.mirror.is_none(), "advance_until with a mirror check");
        self.e.advance_until(t, watch)
    }
    fn end_of_run(&mut self) -> Result<(), EngineError> {
        let r = self.e.end_of_run();
        *self.stats.lock().unwrap() = self.e.held_stats();
        r
    }
}

/// Drives `OUT` through `edges` (time, level), any number per grant, as a
/// trace (ADR-003 D3); `t_safe` is unbounded.
struct Driver {
    edges: Vec<(Time, Level)>,
    now: Time,
    level: Level,
    edge_time: Time,
    trace: Vec<Transition>,
}

impl Engine for Driver {
    fn name(&self) -> &str {
        "drv"
    }
    fn next_safe_time(&mut self, _now: Time) -> Time {
        Time::MAX
    }
    fn advance_to(&mut self, t: Time) -> Result<(), EngineError> {
        self.trace.clear();
        for &(at, level) in &self.edges {
            if self.now < at && at <= t {
                self.level = level;
                self.edge_time = at;
                self.trace.push(Transition {
                    t: at,
                    pin: "OUT".into(),
                    signal: PinSignal::digital(level, at),
                });
            }
        }
        self.now = t;
        Ok(())
    }
    fn read_outputs(&mut self) -> Result<PinSignals, EngineError> {
        let mut m = PinSignals::new();
        m.insert("OUT".into(), PinSignal::digital(self.level, self.edge_time));
        Ok(m)
    }
    fn read_output_trace(&mut self) -> Result<Option<Vec<Transition>>, EngineError> {
        Ok(Some(self.trace.clone()))
    }
    fn apply_inputs(&mut self, _: &PinSignals) -> Result<(), EngineError> {
        Ok(())
    }
}

struct Run {
    /// The whole event stream, `grant` records included.
    events: Vec<u8>,
    held: Option<HeldStats>,
    /// With `cfg.inspect`: the grant mirror's check ([`MirrorCheck`]).
    mirror: Option<MirrorStats>,
    wall_s: f64,
}

impl Run {
    fn edges(&self) -> Vec<(String, u64, u8)> {
        String::from_utf8(self.events.clone())
            .unwrap()
            .lines()
            .filter_map(|l| match Event::from_line(l).unwrap() {
                Event::PinEdge {
                    t_fs, net, level, ..
                } => Some((net, t_fs.as_fs(), level)),
                _ => None,
            })
            .collect()
    }
}

/// One-cell run of `cfg` under the kernel to `t_end`: every output pin of
/// `cfg` bound to a net of its name; with `drive`, a [`Driver`] into the
/// input pin `drive.0`. `grant` records on.
fn run(cfg: &RenodeConfig, t_end: Time, drive: Option<(&str, &[(Time, Level)])>) -> Run {
    let engine = RenodeEngine::start(cfg).expect("start renode");
    assert_eq!(engine.drive(), cfg.drive);
    let stats = Arc::new(Mutex::new(None));
    let mirror_out = Arc::new(Mutex::new(MirrorStats::default()));
    let mirror = engine.cpu_inspect().map(|m| MirrorCheck {
        m,
        names: engine.pin_names(),
        quantum_ns: engine.quantum_ns(),
        from: Time::ZERO,
        pending: None,
        out: mirror_out.clone(),
    });
    assert_eq!(
        mirror.is_some(),
        cfg.inspect,
        "cpu_inspect() with inspect only"
    );
    let mut sched = Scheduler::new(SchedulerConfig {
        max_quantum: L,
        loop_quantum: None,
        lookahead: false,
        log_grants: true,
        event_sampling: None,
    })
    .unwrap();
    let id = sched
        .add_engine(Box::new(Probe {
            e: engine,
            stats: stats.clone(),
            mirror,
        }))
        .unwrap();
    for p in &cfg.pins {
        if p.direction == PinDirection::Output {
            sched.bind(id, &p.name, &p.name, Direction::Output).unwrap();
        }
    }
    if let Some((pin, edges)) = drive {
        let d = sched
            .add_engine(Box::new(Driver {
                edges: edges.to_vec(),
                now: Time::ZERO,
                level: Level::Low,
                edge_time: Time::ZERO,
                trace: Vec::new(),
            }))
            .unwrap();
        sched.bind(d, "OUT", pin, Direction::Output).unwrap();
        sched.bind(id, pin, pin, Direction::Input).unwrap();
    }
    let mut sink = EventSink::new(Vec::new());
    let t0 = Instant::now();
    let summary = sched.run(t_end, &mut sink, &mut []).expect("run");
    let wall_s = t0.elapsed().as_secs_f64();
    assert_eq!(summary.now, t_end);
    assert_eq!(summary.grants, t_end.as_fs() / L.as_fs(), "one-cell grants");
    drop(sched);
    let held = *stats.lock().unwrap();
    let mirror = cfg.inspect.then(|| mirror_out.lock().unwrap().clone());
    Run {
        events: sink.into_inner(),
        held,
        mirror,
        wall_s,
    }
}

/// The held counters of a clean held run to `t_end` at K = `k`.
fn check_held(name: &str, r: &Run, t_end: Time, k: u64) {
    let st = r.held.unwrap_or_else(|| panic!("{name}: no held counters"));
    let cells = t_end.as_fs() / L.as_fs();
    assert_eq!(st.holds, cells, "{name}: one hold per cell");
    assert_eq!(st.stray, 1, "{name}: exactly one t = 0 hold");
    assert_eq!(
        st.registrations,
        st.reconnects + 1,
        "{name}: one registration per connection"
    );
    assert_eq!(st.chunk_cells, k, "{name}: K");
    assert_eq!(st.resets, 0, "{name}: no machine reset");
}

/// HG1: the blinky (sleeps between SysTick interrupts) and the busy-loop
/// firmware (never sleeps) one-cell in both drives: at K = 1, 100 and 1000
/// the whole event stream, `grant` records included, equals the `RUN_FOR`
/// drive's; one registration, one t = 0
/// hold, one hold per cell, `ceil(cells / K)` chunks. At K = 100 with a
/// reconnect every 500 messages and a cross-check after every cell, the
/// same bytes with one registration per connection.
#[test]
fn held_equals_run_for_at_every_k() {
    let (Some(blinky), Some(busy)) = (stm32("blinky"), stm32("busyloop")) else {
        return;
    };
    // The blinky's first edge is at 50 ms + 1 fs.
    let t_end = Time::from_ms(51);
    let cells = t_end.as_fs() / L.as_fs();
    let mut reconnecting = held(&blinky, t_end, 100);
    reconnecting.ec_messages_per_connection = 500;
    reconnecting.verify = Verify::Every;
    let cases: Vec<(&str, RenodeConfig, u64)> = vec![
        ("blinky run-for", blinky.clone(), 0),
        ("blinky K=1000", held(&blinky, t_end, 1000), 1000),
        ("blinky K=100", held(&blinky, t_end, 100), 100),
        ("blinky K=1", held(&blinky, t_end, 1), 1),
        ("blinky K=100 reconnecting", reconnecting, 100),
        ("busyloop run-for", busy.clone(), 0),
        ("busyloop K=1000", held(&busy, t_end, 1000), 1000),
    ];
    let runs: Vec<Run> = std::thread::scope(|s| {
        let h: Vec<_> = cases
            .iter()
            .map(|(_, c, _)| s.spawn(move || run(c, t_end, None)))
            .collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for ((name, _, _), r) in cases.iter().zip(&runs) {
        eprintln!(
            "{name}: wall {:.2} s, {} edges, held {:?}",
            r.wall_s,
            r.edges().len(),
            r.held
        );
    }
    let (blinky_ref, busy_ref) = (&runs[0], &runs[5]);
    assert!(blinky_ref.held.is_none() && busy_ref.held.is_none());
    assert_eq!(blinky_ref.edges().len(), 1, "blinky: the 50 ms edge");
    assert!(
        busy_ref.edges().len() >= 30,
        "busy loop: {:?}",
        busy_ref.edges()
    );
    for ((name, cfg, k), r) in cases.iter().zip(&runs) {
        if cfg.drive == Drive::RunFor {
            continue;
        }
        let reference = if name.starts_with("blinky") {
            blinky_ref
        } else {
            busy_ref
        };
        assert!(
            r.events == reference.events,
            "{name}: the event stream differs from the RUN_FOR drive's"
        );
        check_held(name, r, t_end, *k);
        let st = r.held.unwrap();
        if st.reconnects == 0 {
            assert_eq!(st.chunks, cells.div_ceil(*k), "{name}: chunks");
        }
    }
    let rc = runs[4].held.unwrap();
    assert!(rc.reconnects >= 10, "only {} reconnects", rc.reconnects);
    assert_eq!(rc.registrations, rc.reconnects + 1);
}

/// HG1: inputs applied while Renode is held. The `exti_pulse` firmware
/// latches sub-cell pulses on PB0 through EXTI and toggles PA6 in its ISR;
/// every transition is applied at `ceil_L(t)`, in order, by `SET_STATE`s
/// sent as nested requests inside the hold. The held run's whole event
/// stream equals the `RUN_FOR` drive's, with a cross-check after every
/// cell. The inputs take effect at cells 101, 201, 250 and 260: at K =
/// 1000 all inside one chunk; at K = 50 the one at cell 250 in a chunk's
/// last hold, after which the chunk's `RUN_FOR` ends and the next starts;
/// at K = 1 every input in a chunk's last hold; and at K = 50 with a
/// reconnect at every chunk start (after cells 50, 100, ..., 250), the
/// inputs at cells 101 and 201 on a fresh connection and the one at cell
/// 250 just before a reconnect.
///
/// ADR-017 D4 in both drives: with `inspect` (the board inspector's grant
/// mirror), the `RUN_FOR` drive and the held drive at K = 50 give the same
/// event stream, and after every advance the mirror covers that grant and
/// its pending edges are the transitions the engine then reports, PA6's
/// three among them. (`--inspect` needs `--gdb`, which keeps a run on the
/// `RUN_FOR` drive; the mirror's feed does not depend on the drive.)
#[test]
fn held_inputs_equal_run_for() {
    let Some(r) = renode() else { return };
    let Some(elf) = firmware("tests/firmware", "exti_pulse") else {
        return;
    };
    let mut cfg = RenodeConfig::stm32f103(r, elf);
    cfg.quantum = L;
    cfg.verify = Verify::Every;
    cfg.pins = vec![
        PinSpec::stm32("PB0", PinDirection::Input).unwrap(),
        PinSpec::stm32("PA6", PinDirection::Output).unwrap(),
    ];
    let ns = Time::from_ns;
    let edges = [
        (Time::from_us(1002), Level::High),
        (Time::from_us(1005), Level::Low),
        (Time::from_ms(2) + ns(3), Level::High),
        (Time::from_ms(2) + ns(7), Level::Low),
        (Time::from_us(2500), Level::High),
        (Time::from_us(2600), Level::Low),
    ];
    let t_end = Time::from_ms(3);
    let mut reconnecting = held(&cfg, t_end, 50);
    // Each 50-cell chunk sends more than 100 messages (a hold answer and
    // the cross-check's reads per cell), so every chunk start after the
    // first reconnects.
    reconnecting.ec_messages_per_connection = 100;
    let mut inspecting = cfg.clone();
    inspecting.inspect = true;
    let cases = [
        ("run-for", cfg.clone(), 0),
        ("K=1000", held(&cfg, t_end, 1000), 1000),
        ("K=50", held(&cfg, t_end, 50), 50),
        ("K=1", held(&cfg, t_end, 1), 1),
        ("K=50 reconnecting", reconnecting, 50),
        ("run-for inspect", inspecting.clone(), 0),
        ("K=50 inspect", held(&inspecting, t_end, 50), 50),
    ];
    let runs: Vec<Run> = std::thread::scope(|s| {
        let h: Vec<_> = cases
            .iter()
            .map(|(_, c, _)| s.spawn(move || run(c, t_end, Some(("PB0", &edges)))))
            .collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let pa6: Vec<_> = runs[0]
        .edges()
        .into_iter()
        .filter(|e| e.0 == "PA6")
        .collect();
    eprintln!("exti_pulse PA6 edges: {pa6:?}");
    assert_eq!(pa6.len(), 3, "one ISR toggle per pulse: {pa6:?}");
    for ((name, c, k), r) in cases[1..].iter().zip(&runs[1..]) {
        eprintln!(
            "exti_pulse {name}: held {:?}, mirror {:?}",
            r.held, r.mirror
        );
        assert!(
            r.events == runs[0].events,
            "{name}: the event stream differs"
        );
        if c.drive == Drive::Held {
            check_held(&format!("exti_pulse {name}"), r, t_end, *k);
        }
        assert_eq!(r.mirror.is_some(), c.inspect, "{name}");
        if let Some(m) = &r.mirror {
            assert_eq!(m.mismatch, None, "{name}: the grant mirror");
            assert_eq!(m.grants, t_end.as_fs() / L.as_fs(), "{name}: every grant");
            assert_eq!(m.edges, 3, "{name}: PA6's edges, each pending once");
        }
    }
    let rc = runs[4].held.unwrap();
    assert_eq!(
        rc.reconnects, 5,
        "a reconnect at every chunk start after the first: {rc:?}"
    );
}

/// HG1: the nRF52840 `nrf_ppi` image, whose PPI channel runs GPIOTE's
/// task as a stock synced-state action at the lattice point after each
/// TIMER1 compare (the PPI deferral's positive control, ADR-003 Amendment
/// 13, "The order at a boundary"). One-cell in both drives, and held at K =
/// 100 with a reconnect every 500 messages: the whole event stream equal.
///
/// ADR-017 D4 at a held chunk's end: the reconnecting run has `inspect`
/// (the board inspector's grant mirror). P0.14's GPIO events are stamped
/// at a whole millisecond, a K = 100 chunk's end, by an action that runs
/// after the hold there, so they reach the client between the chunk's last
/// hold answer and its `RUN_FOR`'s answer (`finish_chunk`), in the next
/// advance, after the mirror's reset; where a reconnect follows at that
/// chunk start, the new client gets them back without a second push. The
/// run gives the reference's event stream, and after every advance the
/// mirror covers that grant and its pending edges are the transitions the
/// engine then reports: every P0.14 and P0.16 edge, P0.14's at their
/// grant's start. (The `RUN_FOR` drive's mirror, and the one-cell chunk of
/// K = 1, are `held_inputs_equal_run_for`'s.)
#[test]
fn held_nrf_ppi_equals_run_for() {
    let pins = vec![
        PinSpec::nrf("P0.14", PinDirection::Output).unwrap(),
        PinSpec::nrf("P0.16", PinDirection::Output).unwrap(),
    ];
    let Some(cfg) = nrf("nrf_ppi", pins) else {
        return;
    };
    let t_end = Time::from_ms(20);
    let k_reconnecting = 100;
    let mut reconnecting = held(&cfg, t_end, k_reconnecting);
    reconnecting.ec_messages_per_connection = 500;
    reconnecting.inspect = true;
    let cases = [
        ("nrf-ppi run-for", cfg.clone(), 0),
        ("nrf-ppi K=1000", held(&cfg, t_end, 1000), 1000),
        (
            "nrf-ppi K=100 reconnecting inspect",
            reconnecting,
            k_reconnecting,
        ),
    ];
    let runs: Vec<Run> = std::thread::scope(|s| {
        let h: Vec<_> = cases
            .iter()
            .map(|(_, c, _)| s.spawn(move || run(c, t_end, None)))
            .collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let edges = runs[0].edges();
    let ppi = edges.iter().filter(|e| e.0 == "P0.14").count();
    let cpu = edges.iter().filter(|e| e.0 == "P0.16").count();
    // The edges stamped at a point of the lattice `every`, so reported
    // 1 fs after it (lattice rule 1).
    let stamped_on = |pin: &str, every: Time| {
        edges
            .iter()
            .filter(|e| e.0 == pin && e.1 % every.as_fs() == 1)
            .count()
    };
    let chunk = Time::from_fs(k_reconnecting * L.as_fs());
    let (ppi_on_lattice, cpu_on_lattice) = (stamped_on("P0.14", L), stamped_on("P0.16", L));
    eprintln!(
        "nrf-ppi: {} edges ({ppi} by PPI, {ppi_on_lattice} of them 1 fs after a lattice \
         point, {} after a K = {k_reconnecting} chunk's end; {cpu} by the CPU, \
         {cpu_on_lattice})",
        edges.len(),
        stamped_on("P0.14", chunk)
    );
    assert!(ppi >= 19, "PPI edges: {ppi}");
    assert_eq!(
        stamped_on("P0.14", chunk),
        ppi,
        "every PPI edge stamped at a K = {k_reconnecting} chunk's end"
    );
    for ((name, c, k), r) in cases[1..].iter().zip(&runs[1..]) {
        eprintln!("{name}: held {:?}, mirror {:?}", r.held, r.mirror);
        assert!(
            r.events == runs[0].events,
            "{name}: the event stream differs"
        );
        if c.drive == Drive::Held {
            check_held(name, r, t_end, *k);
        }
        assert_eq!(r.mirror.is_some(), c.inspect, "{name}");
        if let Some(m) = &r.mirror {
            assert_eq!(m.mismatch, None, "{name}: the grant mirror");
            assert_eq!(m.grants, t_end.as_fs() / L.as_fs(), "{name}: every grant");
            assert_eq!(
                m.edges,
                (ppi + cpu) as u64,
                "{name}: P0.14's and P0.16's edges, each pending once"
            );
            assert_eq!(
                m.at_start,
                (ppi_on_lattice + cpu_on_lattice) as u64,
                "{name}: P0.14's edges pending at their grant's start"
            );
        }
    }
    assert!(runs[2].held.unwrap().reconnects >= 2, "{:?}", runs[2].held);
}

/// What a run of `nrf_reset.elf` gave: its edges, or the error that ended
/// it, and the held counters.
struct ResetRun {
    edges: Vec<(Time, String, bool)>,
    err: Option<String>,
    held: Option<HeldStats>,
}

/// `nrf_reset.elf` one cell at a time to `t_end`, P0.11 rising at `rise`
/// (delivered in the trace of its grant, as the kernel delivers it).
fn drive_reset(cfg: &RenodeConfig, t_end: Time, rise: Time) -> ResetRun {
    let mut e = RenodeEngine::start(cfg).expect("start renode");
    let mut out = ResetRun {
        edges: Vec::new(),
        err: None,
        held: None,
    };
    let base: PinSignals = [(
        "P0.11".to_string(),
        PinSignal::digital(Level::Low, Time::ZERO),
    )]
    .into_iter()
    .collect();
    e.apply_inputs(&base).unwrap();
    let mut now = Time::ZERO;
    while now < t_end {
        e.next_safe_time(now);
        let g = now + L;
        let trace: Vec<Transition> = if now < rise && rise <= g {
            vec![Transition {
                t: rise,
                pin: "P0.11".into(),
                signal: PinSignal::digital(Level::High, rise),
            }]
        } else {
            Vec::new()
        };
        e.apply_input_trace(&PinSignals::new(), &trace).unwrap();
        if let Err(err) = e.advance_to(g) {
            out.err = Some(err.to_string());
            out.held = e.held_stats();
            return out;
        }
        for tr in e.read_output_trace().unwrap().unwrap() {
            out.edges
                .push((tr.t, tr.pin, tr.signal.level() == Some(Level::High)));
        }
        now = g;
    }
    if let Err(err) = e.end_of_run() {
        out.err = Some(err.to_string());
    }
    out.held = e.held_stats();
    out
}

/// HG1, ADR-003 Amendment 13 rule 3: a firmware reset and an input change
/// due at one lattice point. `nrf_reset.elf` requests `SYSRESETREQ` from
/// TIMER1's interrupt at about 1.004 ms; Renode queues the reset to the
/// next synced state, the lattice point 1.01 ms, where P0.11's rise at
/// 1.006 ms takes effect too. The second boot raises P0.13 at 1.01 ms (in
/// every run: the reset itself is not moved) and copies P0.11 to P0.15.
/// - `RUN_FOR` drive: the reset runs inside the `RUN_FOR`, before bb's
///   input, so the input survives and P0.15 rises.
/// - Held, the fence off (an engine-test configuration): bb's input runs
///   inside the hold, before the reset, which clears the GPIO port's input
///   levels, so the input is lost and P0.15 stays low: the divergence the
///   source predicts.
/// - Held, the fence on (bb's configuration): the run fails with the
///   fence's message.
#[test]
fn held_reset_fence() {
    let pins = vec![
        PinSpec::nrf("P0.11", PinDirection::Input).unwrap(),
        PinSpec::nrf("P0.13", PinDirection::Output).unwrap(),
        PinSpec::nrf("P0.15", PinDirection::Output).unwrap(),
    ];
    let Some(cfg) = nrf("nrf_reset", pins) else {
        return;
    };
    let t_end = Time::from_ms(2);
    let rise = Time::from_us(1006);
    let mut no_fence = held(&cfg, t_end, 1000);
    no_fence.held_test.no_reset_fence = true;
    let fenced = held(&cfg, t_end, 1000);
    let cases = [cfg.clone(), no_fence, fenced];
    let runs: Vec<ResetRun> = std::thread::scope(|s| {
        let h: Vec<_> = cases
            .iter()
            .map(|c| s.spawn(move || drive_reset(c, t_end, rise)))
            .collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let at = Time::from_us(1010) + Time::from_fs(1);
    let (run_for, unfenced, fenced) = (&runs[0], &runs[1], &runs[2]);
    eprintln!(
        "nrf-reset: run-for {:?}; held, fence off {:?} ({:?}); held, fence on: {:?}",
        run_for.edges, unfenced.edges, unfenced.held, fenced.err
    );
    assert!(run_for.err.is_none(), "{:?}", run_for.err);
    assert_eq!(
        run_for.edges,
        vec![(at, "P0.13".into(), true), (at, "P0.15".into(), true)],
        "RUN_FOR drive: the reset at 1.01 ms, then the input, which survives"
    );
    assert!(unfenced.err.is_none(), "{:?}", unfenced.err);
    assert_eq!(
        unfenced.edges,
        vec![(at, "P0.13".into(), true)],
        "held drive: the input, then the reset at 1.01 ms, which clears it"
    );
    assert_eq!(unfenced.held.unwrap().resets, 1);
    let err = fenced.err.as_deref().expect("the fence must fail the run");
    assert!(
        err.contains("machine was reset at 1010000 ns by something other than bb")
            && err.contains("--renode-drive run-for"),
        "{err}"
    );
}

/// HG1: the eligibility predicate's clauses, in order, and the engine's
/// refusals at its start (before any Renode is started).
#[test]
fn held_predicate_and_start_refusals() {
    let one = GrantFacts {
        lattice: L,
        max_quantum: L,
        cyclic: false,
        lookahead: true,
        loop_quantum: None,
    };
    let facts = |grants| HeldFacts {
        grants: Some(grants),
        gdb: false,
        brown_out: false,
        fault: false,
    };
    assert_eq!(held_eligible(&facts(one)), Ok(()));
    let long = GrantFacts {
        max_quantum: Time::from_ms(10),
        ..one
    };
    assert_eq!(held_eligible(&facts(long)), Err(HeldRefusal::NotOneCell));
    // A feedback loop with the kernel's lookahead off is one-cell; with it
    // on (a promise may lift the cap), or a longer loop quantum, it is not.
    let looped = GrantFacts {
        cyclic: true,
        lookahead: false,
        ..long
    };
    assert_eq!(held_eligible(&facts(looped)), Ok(()));
    for g in [
        GrantFacts {
            lookahead: true,
            ..looped
        },
        GrantFacts {
            loop_quantum: Some(Time::from_us(20)),
            ..looped
        },
        GrantFacts {
            cyclic: false,
            ..looped
        },
    ] {
        assert_eq!(
            held_eligible(&facts(g)),
            Err(HeldRefusal::NotOneCell),
            "{g:?}"
        );
    }
    assert_eq!(
        held_eligible(
            &GrantFacts {
                loop_quantum: Some(L),
                ..looped
            }
            .into_facts()
        ),
        Ok(())
    );
    // The first reason wins.
    let all = HeldFacts {
        grants: Some(long),
        gdb: true,
        brown_out: true,
        fault: true,
    };
    assert_eq!(held_eligible(&all), Err(HeldRefusal::NotOneCell));
    let all = HeldFacts {
        grants: Some(one),
        ..all
    };
    assert_eq!(held_eligible(&all), Err(HeldRefusal::Gdb));
    let all = HeldFacts { gdb: false, ..all };
    assert_eq!(held_eligible(&all), Err(HeldRefusal::BrownOut));
    let all = HeldFacts {
        brown_out: false,
        ..all
    };
    assert_eq!(held_eligible(&all), Err(HeldRefusal::Fault));
    assert_eq!(
        held_eligible(&HeldFacts {
            grants: None,
            fault: false,
            ..all
        }),
        Ok(())
    );

    // The engine's start: nothing is spawned for any of these.
    let Some(cfg) = stm32("blinky") else { return };
    let t_end = Time::from_ms(1);
    let ok = held(&cfg, t_end, 1000);
    let refused = |c: &RenodeConfig, want: &str| {
        let err = RenodeEngine::start(c).err().expect("refused").to_string();
        assert!(err.contains(want), "expected {want:?} in: {err}");
        assert!(err.contains("ADR-003 Amendment 13"), "{err}");
    };
    let mut c = ok.clone();
    c.gdb = Some(bb_cpu_renode::gdb::GdbConfig {
        port: 0,
        wait: false,
    });
    refused(&c, "--gdb keeps the run-for drive");
    let mut c = ok.clone();
    c.platform = bb_cpu_renode::Platform::Nrf52840Bb;
    c.pins.push(PinSpec::nrf_bor());
    refused(&c, "a brown-out input (#bor) is bound");
    assert_eq!(
        held_eligible(&c.held_facts(Some(one))),
        Err(HeldRefusal::BrownOut)
    );
    let mut c = ok.clone();
    c.pool = Some(std::env::temp_dir().join("bb-held-no-such-pool.sock"));
    refused(&c, "a held run never leases from a Renode pool");
    let mut c = ok.clone();
    c.run_end = None;
    refused(&c, "it needs the run's end");
    let mut c = ok.clone();
    c.run_end = Some(Time::from_us(1005));
    refused(&c, "not a positive multiple of the lattice");
    let mut c = ok.clone();
    c.run_end = Some(Time::ZERO);
    refused(&c, "not a positive multiple of the lattice");
    for k in [0, 10_001] {
        let mut c = ok.clone();
        c.held_chunk_cells = k;
        refused(&c, &format!("K = {k} cells per chunk"));
    }
    assert_eq!(ok.held_facts(None).grants, None);
}

/// A [`HeldFacts`] from a [`GrantFacts`] alone (no other clause).
trait IntoFacts {
    fn into_facts(self) -> HeldFacts;
}

impl IntoFacts for GrantFacts {
    fn into_facts(self) -> HeldFacts {
        HeldFacts {
            grants: Some(self),
            gdb: false,
            brown_out: false,
            fault: false,
        }
    }
}

/// HG1: the held engine's refusals while running. A reconnect before the
/// first chunk is allowed; a grant of two cells is refused before Renode is
/// touched; a reconnect with a chunk in flight is refused; an armed fault
/// (other than `BadHoldAck`) is refused; `end_of_run` before the run's end
/// fails before the open hold is answered, so Renode stays held at the last
/// grant (its time read inside the hold). A second engine runs to its end
/// (100 holds, one chunk, one registration, one t = 0 hold) with the
/// lookahead plugin armed and enabled but no promise, then an advance past
/// the end (a resumed run) is refused.
#[test]
fn held_runtime_refusals() {
    let Some(cfg) = stm32("blinky") else { return };
    let t_end = Time::from_ms(1);
    let c = held(&cfg, t_end, 1000);
    let mut e = RenodeEngine::start(&c).expect("start renode");
    assert_eq!(e.drive(), Drive::Held);
    e.reconnect_external_control()
        .expect("no chunk in flight before the first advance");
    e.next_safe_time(Time::ZERO);
    let err = e.advance_to(L + L).unwrap_err().to_string();
    assert!(err.contains("is not one lattice cell"), "{err}");
    e.advance_to(L).unwrap();
    let err = e.reconnect_external_control().unwrap_err().to_string();
    assert!(err.contains("while a chunk's RUN_FOR"), "{err}");
    e.inject_fault(Fault::RunForExtraNs {
        at: Time::ZERO,
        ns: 1,
    });
    let err = e.advance_to(L + L).unwrap_err().to_string();
    assert!(err.contains("an injected engine fault is armed"), "{err}");
    // The held drive's own negative control is accepted (here it never
    // fires: the 1000th answer is not reached).
    e.inject_fault(Fault::BadHoldAck {
        nth: 1000,
        kind: BadAck::InvalidCommand,
    });
    let mut now = L;
    while now < Time::from_us(500) {
        now = now + L;
        e.advance_to(now).unwrap();
    }
    let st = e.held_stats().unwrap();
    assert_eq!((st.holds, st.stray, st.chunks), (50, 1, 1), "{st:?}");
    assert_eq!((st.registrations, st.reconnects), (1, 1), "{st:?}");
    let err = e.end_of_run().unwrap_err().to_string();
    assert!(
        err.contains(
            "the run ended at 500000 ns, but the engine was started for a run to \
                      1000000 ns"
        ),
        "{err}"
    );
    assert_eq!(
        e.query_renode_time_ns().unwrap(),
        500_000,
        "Renode stays held"
    );
    drop(e);

    // With the lookahead plugin armed and enabled, the held drive still
    // gives no promise (ADR-003 Amendment 13, "No promise"), although the
    // blinky sleeps in WFI between SysTick interrupts.
    let mut c = c.clone();
    c.lookahead.plugin = true;
    c.lookahead.enabled = true;
    let mut e = RenodeEngine::start(&c).expect("start renode");
    assert!(e.lookahead_startup().is_some_and(|s| s.self_test_ok()));
    let mut now = Time::ZERO;
    while now < t_end {
        e.next_safe_time(now);
        assert_eq!(e.quiet_until(now), now, "a promise in the held drive");
        now = now + L;
        e.advance_to(now).unwrap();
    }
    assert_eq!(e.lookahead_stats().reads, 0, "the block was read");
    e.end_of_run().unwrap();
    assert_eq!(e.query_renode_time_ns().unwrap(), 1_000_000);
    let st = e.held_stats().unwrap();
    assert_eq!(
        (
            st.holds,
            st.chunks,
            st.registrations,
            st.stray,
            st.reconnects
        ),
        (100, 1, 1, 1, 0),
        "{st:?}"
    );
    e.next_safe_time(now);
    let err = e.advance_to(now + L).unwrap_err().to_string();
    assert!(err.contains("past the run's end"), "{err}");
}

/// HG1: `Fault::BadHoldAck`, the `renode.log` check's negative controls
/// (ADR-003 Amendment 13, "Fences and rules"). On the busy-loop firmware,
/// the 200th hold answer sent as `InvalidCommand`, as `Error` or under a
/// wrong id: Renode releases the hold all the same, so the event stream
/// equals the clean held run's and the `RUN_FOR` drive's, and the log
/// check flags the run (an External Control error line). A second answer
/// to one hold is flagged too; its outputs are not compared. The clean held
/// run and the "noop" configuration equal the `RUN_FOR` drive, and their
/// logs have no External Control line and the `RUN_FOR` log's warning and
/// error lines.
#[test]
fn held_bad_hold_answers_show_in_renode_log() {
    let Some(mut cfg) = stm32("busyloop") else {
        return;
    };
    let t_end = Time::from_ms(10);
    let logs = log_dir("badack");
    cfg.io_timeout = Duration::from_secs(30);
    // One engine name (it is in the records), a log directory per case.
    let named = |name: &str, c: &RenodeConfig| {
        let mut c = c.clone();
        c.name = "U1".into();
        c.log_copy = Some(logs.join(name));
        c
    };
    let mut run_for = named("runfor", &cfg);
    run_for.pool = None;
    let kinds = [
        ("clean", None),
        ("invalid", Some(BadAck::InvalidCommand)),
        ("error", Some(BadAck::Error)),
        ("wrongid", Some(BadAck::WrongId)),
        ("twice", Some(BadAck::Twice)),
        // The "noop" engine-test configuration: every hold answered at
        // once, one cell per RUN_FOR (the spike's bisect rung).
        ("noop", None),
    ];
    let mut cases = vec![(run_for, None)];
    for (name, kind) in kinds {
        let mut c = named(name, &held(&cfg, t_end, 100));
        c.held_test.noop = name == "noop";
        cases.push((c, kind));
    }
    let mut runs: Vec<Result<Vec<u8>, String>> = std::thread::scope(|s| {
        let h: Vec<_> = cases
            .iter()
            .map(|(c, kind)| s.spawn(move || run_faulted(c, t_end, *kind)))
            .collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let reference = runs.remove(0).expect("the RUN_FOR run");
    let gate_lines = gate_bad_answer_lines();
    let rf_log = logs.join("runfor/U1.renode.log");
    assert!(
        ec_log_lines(&rf_log).is_empty(),
        "{:?}",
        ec_log_lines(&rf_log)
    );
    for ((name, kind), r) in kinds.iter().zip(&runs) {
        let log = logs.join(format!("{name}/U1.renode.log"));
        let lines = ec_log_lines(&log);
        eprintln!(
            "bad hold answer {name}: run {}, External Control log lines {lines:?}",
            match r {
                Ok(_) => "ok".to_string(),
                Err(e) => format!("failed: {e:.120}"),
            }
        );
        match kind {
            None => {
                assert!(lines.is_empty(), "{name}: {lines:?}");
                assert_eq!(warning_set(&log), warning_set(&rf_log), "{name}");
                assert!(r.as_ref().unwrap() == &reference, "{name}");
            }
            Some(BadAck::Twice) => {
                assert!(!lines.is_empty(), "{name}: the log check missed it");
            }
            Some(_) => {
                assert!(!lines.is_empty(), "{name}: the log check missed it");
                assert!(
                    r.as_ref().expect("a single wrong answer fails nothing") == &reference,
                    "{name}: a single wrong answer changed the outputs"
                );
                // The gate's control for this kind is the line this run
                // left first.
                let gate_kind = if *name == "wrongid" { "wrong id" } else { name };
                let (_, want) = gate_lines
                    .iter()
                    .find(|(k, _)| k == gate_kind)
                    .unwrap_or_else(|| panic!("{name}: no BAD_ANSWER_LINES entry {gate_kind:?}"));
                assert!(
                    from_level(&lines[0]).starts_with(want.as_str()),
                    "{name}: the first External Control line {:?} does not start with \
                     scripts/check_held_equiv.py's BAD_ANSWER_LINES[{gate_kind:?}] {want:?}",
                    lines[0]
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(&logs);
}

/// `BAD_ANSWER_LINES` of `scripts/check_held_equiv.py`, the lines that
/// `make held-equiv`'s log check plants in its negative controls: the wrong
/// hold answer's kind and the first External Control line Renode logs for
/// it. Read from the script, so that a drift between the gate's controls
/// and what the real `Fault::BadHoldAck` runs leave fails HG1.
fn gate_bad_answer_lines() -> Vec<(String, String)> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/check_held_equiv.py");
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let body = text
        .split_once("BAD_ANSWER_LINES = {\n")
        .and_then(|(_, b)| b.split_once("\n}"))
        .expect("BAD_ANSWER_LINES in scripts/check_held_equiv.py")
        .0;
    let lines: Vec<(String, String)> = body
        .lines()
        .filter_map(|l| {
            let (k, v) = l.trim().strip_suffix(',')?.split_once(": ")?;
            Some((k.trim_matches('"').into(), v.trim_matches('"').into()))
        })
        .collect();
    assert_eq!(lines.len(), 3, "BAD_ANSWER_LINES: {lines:?}");
    lines
}

/// A `renode.log` line from its level on (`[ERROR] bb: ...`): the form of
/// `BAD_ANSWER_LINES`.
fn from_level(line: &str) -> &str {
    let i = line
        .find("[ERROR] ")
        .or_else(|| line.find("[WARNING] "))
        .unwrap_or(0);
    &line[i..]
}

/// [`run`] with `Fault::BadHoldAck` at the 200th answer; the event stream
/// or the error.
fn run_faulted(cfg: &RenodeConfig, t_end: Time, kind: Option<BadAck>) -> Result<Vec<u8>, String> {
    let mut e = RenodeEngine::start(cfg).expect("start renode");
    if let Some(kind) = kind {
        e.inject_fault(Fault::BadHoldAck { nth: 200, kind });
    }
    let mut sched = Scheduler::new(SchedulerConfig {
        max_quantum: L,
        loop_quantum: None,
        lookahead: false,
        log_grants: true,
        event_sampling: None,
    })
    .unwrap();
    let id = sched.add_engine(Box::new(e)).unwrap();
    sched.bind(id, "PA5", "PA5", Direction::Output).unwrap();
    let mut sink = EventSink::new(Vec::new());
    let r = sched.run(t_end, &mut sink, &mut []);
    drop(sched);
    r.map(|_| sink.into_inner()).map_err(|e| e.to_string())
}
