//! The in-process Renode transport (the librenode trial,
//! `bb_cpu_renode::inproc`) against the TCP transport, on Renode 1.17.1.
//!
//! librenode starts one .NET runtime per process, which cannot be started
//! again, so every test re-executes this test binary as a child process
//! (`child_<test>`, run only with `BB_INPROC_CHILD=<test>`): the child may
//! run a TCP engine first (a separate Renode process), then its one
//! in-process engine, and compare them. Every test is `#[ignore]`; run them
//! serially with `make inproc-test` (each child holds about 0.5 GB):
//!
//! ```text
//! cargo test -p bb-cpu-renode --test inproc -- --ignored --test-threads=1
//! ```
//!
//! The Renode used is `RENODE_1171` (default
//! `~/.local/opt/renode-1.17.1/renode`) for both transports, and
//! `RENODE_1170` (default `~/.local/opt/renode-1.17.0/renode`) for the
//! refusal. Missing ones skip, unless `BB_REQUIRE_RENODE=1`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bb_cpu_renode::{
    console, inproc, BadAck, Drive, Fault, HeldStats, PinDirection, PinSpec, RenodeConfig,
    RenodeEngine, Transport, Verify,
};
use bbcore::{
    Direction, Engine, EngineError, EventSink, Level, PinSignal, PinSignals, Scheduler,
    SchedulerConfig, Time, Transition,
};

const L: Time = Time::from_us(10);
const CHILD_ENV: &str = "BB_INPROC_CHILD";
const CHILD_OK: &str = "INPROC-CHILD-OK";
/// Linux's `SA_RESTORER` (x86_64; the libc crate does not export it).
const SA_RESTORER: libc::c_int = 0x0400_0000;

fn skip(msg: &str) -> bool {
    let required = std::env::var("BB_REQUIRE_RENODE").is_ok_and(|v| v == "1");
    assert!(!required, "BB_REQUIRE_RENODE=1 but {msg}");
    eprintln!("SKIP: {msg}");
    true
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/root".into()))
}

/// Renode 1.17.1's launcher, if installed.
fn renode_1171() -> Option<PathBuf> {
    let p = std::env::var_os("RENODE_1171")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/opt/renode-1.17.1/renode"));
    if p.is_file() {
        Some(p)
    } else {
        skip(&format!(
            "no Renode 1.17.1 at {} (RENODE_1171)",
            p.display()
        ));
        None
    }
}

/// Renode 1.17.0's launcher, if installed.
fn renode_1170() -> Option<PathBuf> {
    let p = std::env::var_os("RENODE_1170")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/opt/renode-1.17.0/renode"));
    if p.is_file() {
        Some(p)
    } else {
        skip(&format!(
            "no Renode 1.17.0 at {} (RENODE_1170)",
            p.display()
        ));
        None
    }
}

/// `<dir>/build/<name>.elf` (`dir` relative to this crate), built on demand.
fn firmware(dir: &str, name: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(dir);
    let ok = Command::new("make")
        .arg("-s")
        .arg("-C")
        .arg(&dir)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        skip("building the gate firmware failed (arm-none-eabi-gcc: `make setup`)");
        return None;
    }
    Some(dir.join(format!("build/{name}.elf")))
}

/// The STM32F103 with `examples/spike/firmware/build/<name>.elf` (PA5 out),
/// on Renode 1.17.1 over TCP.
fn stm32(name: &str) -> Option<RenodeConfig> {
    let r = renode_1171()?;
    let elf = firmware("../../examples/spike/firmware", name)?;
    let mut c = RenodeConfig::stm32f103(r, elf);
    c.name = "U1".into();
    c.quantum = L;
    c.pool = None;
    Some(c)
}

/// `cfg` in process.
fn inproc(cfg: &RenodeConfig) -> RenodeConfig {
    let mut c = cfg.clone();
    c.transport = Transport::Inproc;
    c.pool = None;
    c
}

/// `cfg` in the held drive to `t_end` at K = `k`.
fn held(cfg: &RenodeConfig, t_end: Time, k: u64) -> RenodeConfig {
    let mut c = cfg.clone();
    c.drive = Drive::Held;
    c.run_end = Some(t_end);
    c.held_chunk_cells = k;
    c.pool = None;
    c
}

// --- The child harness.

fn in_child(name: &str) -> bool {
    std::env::var(CHILD_ENV).as_deref() == Ok(name)
}

struct ChildOut {
    stdout: String,
    stderr: String,
    wall: Duration,
}

/// Run `child_<name>` in a new process of this binary (at most 300 s) and
/// require it to pass.
fn parent(name: &str) -> Option<ChildOut> {
    renode_1171()?;
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        &format!("child_{name}"),
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ])
    .env(CHILD_ENV, name)
    .env_remove("BB_RENODE_POOL")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    bb_cpu_renode::die_with_parent(&mut cmd);
    let t0 = Instant::now();
    let mut child = cmd.spawn().expect("spawn the child");
    let (mut so, mut se) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let out = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut so, &mut s);
        s
    });
    let err = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut se, &mut s);
        s
    });
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if t0.elapsed() > Duration::from_secs(300) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{name}: the child ran past 300 s");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let wall = t0.elapsed();
    let (stdout, stderr) = (out.join().unwrap(), err.join().unwrap());
    eprintln!("--- child {name}: {status} in {wall:?}\n{stdout}\n--- stderr\n{stderr}");
    // The workdirs a child's engine kept (a run left stopped keeps its
    // workdir for diagnosis): the test's own, removed once reported.
    for l in stderr.lines() {
        if let Some((_, p)) = l.split_once("Renode workdir kept for diagnosis: ") {
            let p = Path::new(p.trim());
            if p.starts_with(std::env::temp_dir()) && p.is_dir() {
                let _ = std::fs::remove_dir_all(p);
            }
        }
    }
    assert!(status.success(), "{name}: the child failed ({status})");
    assert!(
        stdout.contains(&format!("{CHILD_OK} {name}")),
        "{name}: the child did not finish (skipped?)"
    );
    Some(ChildOut {
        stdout,
        stderr,
        wall,
    })
}

fn child_done(name: &str) {
    println!("{CHILD_OK} {name}");
}

/// The time since `t0` at which the child dropped its engine, as printed.
fn dropped_at(o: &ChildOut) -> f64 {
    o.stdout
        .lines()
        .find_map(|l| l.split_once("DROPPED-AT ").map(|(_, v)| v))
        .and_then(|v| v.trim().parse().ok())
        .expect("a DROPPED-AT line")
}

// --- Runs under the kernel.

/// A [`RenodeEngine`] that reports its counters at the end of the run.
struct Probe {
    e: RenodeEngine,
    out: Arc<Mutex<Counters>>,
}

#[derive(Clone, Debug, Default)]
struct Counters {
    held: Option<HeldStats>,
    reconnects: u64,
    run_for_calls: u64,
    in_process: bool,
}

impl Engine for Probe {
    fn name(&self) -> &str {
        self.e.name()
    }
    fn next_safe_time(&mut self, now: Time) -> Time {
        self.e.next_safe_time(now)
    }
    fn advance_to(&mut self, t: Time) -> Result<(), EngineError> {
        self.e.advance_to(t)
    }
    fn read_outputs(&mut self) -> Result<PinSignals, EngineError> {
        self.e.read_outputs()
    }
    fn apply_inputs(&mut self, inputs: &PinSignals) -> Result<(), EngineError> {
        self.e.apply_inputs(inputs)
    }
    fn read_output_trace(&mut self) -> Result<Option<Vec<Transition>>, EngineError> {
        self.e.read_output_trace()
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
    fn drain_logs(&mut self) -> Vec<bbcore::LogRecord> {
        self.e.drain_logs()
    }
    fn drain_resets(&mut self) -> Vec<bbcore::ResetRecord> {
        self.e.drain_resets()
    }
    fn quiet_until(&mut self, now: Time) -> Time {
        self.e.quiet_until(now)
    }
    fn input_is_sampled(&self, pin: &str) -> bool {
        self.e.input_is_sampled(pin)
    }
    fn end_of_run(&mut self) -> Result<(), EngineError> {
        let r = self.e.end_of_run();
        *self.out.lock().unwrap() = Counters {
            held: self.e.held_stats(),
            reconnects: self.e.ec_reconnects(),
            run_for_calls: self.e.run_for_calls(),
            in_process: self.e.in_process(),
        };
        r
    }
}

/// Drives `OUT` through `edges` (time, level) as a trace.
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
    /// The whole event stream, `grant` records included, or the error.
    events: Result<Vec<u8>, String>,
    counters: Counters,
}

/// One-cell run of `cfg` to `t_end` under the kernel, every output pin bound
/// to a net of its name; with `drive`, a [`Driver`] into the input pin
/// `drive.0`; with `fault`, the fault armed first.
fn run(
    cfg: &RenodeConfig,
    t_end: Time,
    drive: Option<(&str, &[(Time, Level)])>,
    fault: Option<Fault>,
) -> Run {
    let engine = RenodeEngine::start(cfg).expect("start renode");
    run_engine(engine, cfg, t_end, drive, fault)
}

/// [`run`] with an engine already started from `cfg`.
fn run_engine(
    mut engine: RenodeEngine,
    cfg: &RenodeConfig,
    t_end: Time,
    drive: Option<(&str, &[(Time, Level)])>,
    fault: Option<Fault>,
) -> Run {
    assert_eq!(engine.in_process(), cfg.transport == Transport::Inproc);
    if let Some(f) = fault {
        engine.inject_fault(f);
    }
    let out = Arc::new(Mutex::new(Counters::default()));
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
            out: out.clone(),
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
    let r = sched.run(t_end, &mut sink, &mut []);
    drop(sched);
    let counters = out.lock().unwrap().clone();
    Run {
        events: r.map(|_| sink.into_inner()).map_err(|e| e.to_string()),
        counters,
    }
}

/// The TCP run and the in-process run of `cfg` give the same whole event
/// stream; returns both runs' counters.
fn same_on_both(
    what: &str,
    cfg: &RenodeConfig,
    t_end: Time,
    drive: Option<(&str, &[(Time, Level)])>,
) -> (Counters, Counters) {
    let tcp = run(cfg, t_end, drive, None);
    let inp = run(&inproc(cfg), t_end, drive, None);
    let (a, b) = (
        tcp.events.expect("the TCP run"),
        inp.events.expect("the in-process run"),
    );
    assert!(!tcp.counters.in_process && inp.counters.in_process);
    eprintln!(
        "{what}: {} bytes of events; tcp {:?}; inproc {:?}",
        a.len(),
        tcp.counters,
        inp.counters
    );
    assert!(a == b, "{what}: the event streams differ");
    (tcp.counters, inp.counters)
}

/// The held counters of a clean in-process held run.
fn check_held_inproc(what: &str, c: &Counters, t_end: Time, k: u64) {
    let st = c.held.unwrap_or_else(|| panic!("{what}: no held counters"));
    assert_eq!(
        st.holds,
        t_end.as_fs() / L.as_fs(),
        "{what}: one hold per cell"
    );
    assert_eq!(st.stray, 1, "{what}: one t = 0 hold");
    assert_eq!(
        (st.registrations, st.reconnects),
        (1, 0),
        "{what}: one registration, no reconnect"
    );
    assert_eq!(st.chunk_cells, k, "{what}: K");
    assert_eq!(c.reconnects, 0);
}

/// The warning and error lines of a `renode.log`, as `held.rs` and
/// `scripts/check_held_equiv.py` normalise them, as a sorted set.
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

/// The External Control warning and error lines of a `renode.log`.
fn ec_log_lines(log: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(log).unwrap_or_else(|e| panic!("{}: {e}", log.display()));
    text.lines()
        .filter(|l| l.contains("[ERROR] bb:") || l.contains("[WARNING] bb:"))
        .map(String::from)
        .collect()
}

/// `BAD_ANSWER_LINES` of `scripts/check_held_equiv.py` (as `held.rs`).
fn gate_bad_answer_lines() -> Vec<(String, String)> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/check_held_equiv.py");
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let body = text
        .split_once("BAD_ANSWER_LINES = {\n")
        .and_then(|(_, b)| b.split_once("\n}"))
        .expect("BAD_ANSWER_LINES in scripts/check_held_equiv.py")
        .0;
    body.lines()
        .filter_map(|l| {
            let (k, v) = l.trim().strip_suffix(',')?.split_once(": ")?;
            Some((k.trim_matches('"').into(), v.trim_matches('"').into()))
        })
        .collect()
}

fn from_level(line: &str) -> &str {
    let i = line
        .find("[ERROR] ")
        .or_else(|| line.find("[WARNING] "))
        .unwrap_or(0);
    &line[i..]
}

fn log_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bb-inproc-log-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn mapped(lib: &str) -> bool {
    std::fs::read_to_string("/proc/self/maps")
        .unwrap_or_default()
        .contains(lib)
}

fn workdirs_of_this_process() -> Vec<String> {
    let prefix = format!("bb-renode-{}-", std::process::id());
    std::fs::read_dir(std::env::temp_dir())
        .map(|d| {
            d.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.starts_with(&prefix))
                .collect()
        })
        .unwrap_or_default()
}

// --- The tests.

/// Renode 1.17.0 has no in-process External Control: refused before
/// anything is loaded or written.
#[test]
#[ignore]
fn refuses_1170() {
    if renode_1170().is_some() {
        parent("refuses_1170");
    }
}
#[test]
#[ignore]
fn child_refuses_1170() {
    if !in_child("refuses_1170") {
        return;
    }
    let (Some(r), Some(mut c)) = (renode_1170(), stm32("blinky")) else {
        return;
    };
    c.renode = r;
    let e = RenodeEngine::start(&inproc(&c)).err().expect("refused");
    let e = e.to_string();
    assert!(
        e.contains("needs Renode 1.17.1 or later") && e.contains("is 1.17.0"),
        "{e}"
    );
    // The library names (the target directory's name holds "librenode").
    assert!(!mapped("/librenode.so"), "librenode mapped");
    assert!(!mapped("/libcoreclr.so"), "CoreCLR mapped");
    assert!(workdirs_of_this_process().is_empty(), "a workdir written");
    child_done("refuses_1170");
}

/// An install without librenode: refused before anything is written.
#[test]
#[ignore]
fn refuses_missing_lib() {
    parent("refuses_missing_lib");
}
#[test]
#[ignore]
fn child_refuses_missing_lib() {
    if !in_child("refuses_missing_lib") {
        return;
    }
    let Some(mut c) = stm32("blinky") else { return };
    let d = std::env::temp_dir().join(format!("bb-inproc-fake-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("renode"), "").unwrap();
    std::fs::write(d.join("Renode.deps.json"), "\"Renode/1.17.1\"").unwrap();
    c.renode = d.join("renode");
    let e = RenodeEngine::start(&inproc(&c)).err().expect("refused");
    let e = e.to_string();
    assert!(e.contains("no librenode at"), "{e}");
    assert!(!mapped("/libcoreclr.so"));
    assert!(workdirs_of_this_process().is_empty(), "a workdir written");
    let _ = std::fs::remove_dir_all(&d);
    child_done("refuses_missing_lib");
}

/// A session that fails in process (an image Renode cannot load) says
/// why, as the TCP console does in `renode.log`: the included script's
/// error reaches the start error, its workdir is removed and Renode quits
/// (gate 5, A3: before the fix the error ended in "(status 1): ").
#[test]
#[ignore]
fn session_failure_names_its_cause() {
    parent("session_failure_names_its_cause");
}
#[test]
#[ignore]
fn child_session_failure_names_its_cause() {
    if !in_child("session_failure_names_its_cause") {
        return;
    }
    let Some(mut c) = stm32("blinky") else { return };
    let bad = std::env::temp_dir().join(format!("bb-inproc-notelf-{}.elf", std::process::id()));
    std::fs::write(&bad, "not an ELF\n").unwrap();
    c.firmware = bad.clone();
    let t = Instant::now();
    let e = RenodeEngine::start(&inproc(&c))
        .err()
        .expect("a start failure");
    let e = e.to_string();
    assert!(e.contains("the session failed (status 1)"), "{e}");
    assert!(
        e.contains("There was an error executing command 'sysbus LoadELF")
            && e.contains("Could not load ELF from path"),
        "the session's own error: {e}"
    );
    assert!(t.elapsed() < Duration::from_secs(30), "{:?}", t.elapsed());
    assert!(workdirs_of_this_process().is_empty(), "the workdir removed");
    let e2 = RenodeEngine::start(&inproc(&c)).err().expect("no restart");
    assert!(e2.to_string().contains("cannot be started again"), "{e2}");
    let _ = std::fs::remove_file(&bad);
    child_done("session_failure_names_its_cause");
}

/// The blinky one-cell on the `RUN_FOR` drive, 60 ms: the whole event
/// stream and the `RUN_FOR` count equal to the TCP engine's.
#[test]
#[ignore]
fn spike_run_for_equals_tcp() {
    parent("spike_run_for_equals_tcp");
}
#[test]
#[ignore]
fn child_spike_run_for_equals_tcp() {
    if !in_child("spike_run_for_equals_tcp") {
        return;
    }
    let Some(c) = stm32("blinky") else { return };
    let (t, i) = same_on_both("blinky run-for", &c, Time::from_ms(60), None);
    assert_eq!(t.run_for_calls, i.run_for_calls);
    assert_eq!(i.run_for_calls, 6000);
    assert_eq!(i.reconnects, 0);
    child_done("spike_run_for_equals_tcp");
}

/// The blinky held at K = 1000, 60 ms: equal to the TCP held run; one
/// registration, no reconnect, one t = 0 hold, a hold per cell.
#[test]
#[ignore]
fn spike_held_k1000_equals_tcp() {
    parent("spike_held_k1000_equals_tcp");
}
#[test]
#[ignore]
fn child_spike_held_k1000_equals_tcp() {
    if !in_child("spike_held_k1000_equals_tcp") {
        return;
    }
    let Some(c) = stm32("blinky") else { return };
    let t_end = Time::from_ms(60);
    let (_, i) = same_on_both("blinky K=1000", &held(&c, t_end, 1000), t_end, None);
    check_held_inproc("blinky K=1000", &i, t_end, 1000);
    child_done("spike_held_k1000_equals_tcp");
}

/// The blinky held at K = 1 (one cell per `RUN_FOR`), 20 ms.
#[test]
#[ignore]
fn spike_held_k1_equals_tcp() {
    parent("spike_held_k1_equals_tcp");
}
#[test]
#[ignore]
fn child_spike_held_k1_equals_tcp() {
    if !in_child("spike_held_k1_equals_tcp") {
        return;
    }
    let Some(c) = stm32("blinky") else { return };
    let t_end = Time::from_ms(20);
    let (_, i) = same_on_both("blinky K=1", &held(&c, t_end, 1), t_end, None);
    check_held_inproc("blinky K=1", &i, t_end, 1);
    child_done("spike_held_k1_equals_tcp");
}

/// `held.rs`'s inputs case: sub-cell pulses into the `exti_pulse`
/// firmware's EXTI line, applied while Renode is held (at chunk and cell
/// boundaries, K = 50), with a cross-check after every cell.
#[test]
#[ignore]
fn exti_inputs_held_equals_tcp() {
    parent("exti_inputs_held_equals_tcp");
}
#[test]
#[ignore]
fn child_exti_inputs_held_equals_tcp() {
    if !in_child("exti_inputs_held_equals_tcp") {
        return;
    }
    let Some(r) = renode_1171() else { return };
    let Some(elf) = firmware("tests/firmware", "exti_pulse") else {
        return;
    };
    let mut c = RenodeConfig::stm32f103(r, elf);
    c.name = "U1".into();
    c.quantum = L;
    c.verify = Verify::Every;
    c.pins = vec![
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
    let (_, i) = same_on_both(
        "exti_pulse K=50",
        &held(&c, t_end, 50),
        t_end,
        Some(("PB0", &edges)),
    );
    check_held_inproc("exti_pulse K=50", &i, t_end, 50);
    child_done("exti_inputs_held_equals_tcp");
}

/// `held.rs`'s `nrf_ppi` image (a PPI task, a stock synced-state action;
/// GPIO events of nested requests), held at K = 100, 20 ms.
#[test]
#[ignore]
fn nrf_ppi_held_equals_tcp() {
    parent("nrf_ppi_held_equals_tcp");
}
#[test]
#[ignore]
fn child_nrf_ppi_held_equals_tcp() {
    if !in_child("nrf_ppi_held_equals_tcp") {
        return;
    }
    let Some(r) = renode_1171() else { return };
    let Some(elf) = firmware("tests/firmware/nrf52840", "nrf_ppi") else {
        return;
    };
    let mut c = RenodeConfig::nrf52840(r, elf);
    c.name = "U1".into();
    c.quantum = L;
    c.pool = None;
    c.pins = vec![
        PinSpec::nrf("P0.14", PinDirection::Output).unwrap(),
        PinSpec::nrf("P0.16", PinDirection::Output).unwrap(),
    ];
    let t_end = Time::from_ms(20);
    let (_, i) = same_on_both("nrf_ppi K=100", &held(&c, t_end, 100), t_end, None);
    check_held_inproc("nrf_ppi K=100", &i, t_end, 100);
    child_done("nrf_ppi_held_equals_tcp");
}

/// A reconnect every 2 000 messages over 10 000 cells: the TCP engine
/// reconnects, the in-process one never does; the same event stream.
#[test]
#[ignore]
fn ec_messages_ignored() {
    parent("ec_messages_ignored");
}
#[test]
#[ignore]
fn child_ec_messages_ignored() {
    if !in_child("ec_messages_ignored") {
        return;
    }
    let Some(mut c) = stm32("blinky") else { return };
    c.ec_messages_per_connection = 2000;
    let (t, i) = same_on_both("blinky reconnecting", &c, Time::from_ms(100), None);
    assert!(t.reconnects >= 4, "TCP reconnects {}", t.reconnects);
    assert_eq!(i.reconnects, 0, "in process");
    child_done("ec_messages_ignored");
}

/// One runtime per process: a second engine while the first lives, and a
/// new one after it, are refused.
#[test]
#[ignore]
fn second_engine_refused() {
    parent("second_engine_refused");
}
#[test]
#[ignore]
fn child_second_engine_refused() {
    if !in_child("second_engine_refused") {
        return;
    }
    let Some(c) = stm32("blinky") else { return };
    let c = inproc(&c);
    let first = RenodeEngine::start(&c).expect("the first in-process engine");
    let e = RenodeEngine::start(&c)
        .err()
        .expect("a second one")
        .to_string();
    assert!(e.contains("a second in-process Renode engine"), "{e}");
    drop(first);
    let e = RenodeEngine::start(&c)
        .err()
        .expect("a restart")
        .to_string();
    assert!(e.contains("cannot be started again"), "{e}");
    child_done("second_engine_refused");
}

/// A drop with a held chunk in flight leaves Renode stopped (no kill in
/// process) and keeps the workdir; the drop and the process exit after it
/// are prompt. The hold at the latest grant is open on T0 before the drop
/// and still open, unanswered, 500 ms after it, with no frame from
/// Renode's side meanwhile: Renode never runs past the latest grant.
#[test]
#[ignore]
fn drop_with_chunk_in_flight() {
    let Some(o) = parent("drop_with_chunk_in_flight") else {
        return;
    };
    assert!(
        o.stderr
            .contains("Renode left stopped in this process with a held chunk in flight"),
        "the stderr line"
    );
    assert!(o.stderr.contains("Renode workdir kept for diagnosis"));
    assert!(o.stdout.contains("OPEN-HOLD 0x8"), "the open hold reported");
    let exit_after = o.wall.as_secs_f64() - dropped_at(&o);
    eprintln!("drop_with_chunk_in_flight: the process exited {exit_after:.3} s after the drop");
    assert!(exit_after < 5.0, "exit {exit_after} s after the drop");
    let kept = o
        .stdout
        .lines()
        .find_map(|l| l.split_once("WORKDIR ").map(|(_, v)| v))
        .expect("the workdir");
    assert!(
        o.stderr.contains(&format!(
            "Renode workdir kept for diagnosis: {}",
            kept.trim()
        )),
        "the kept workdir reported"
    );
    assert!(!Path::new(kept.trim()).exists(), "removed by the parent");
}
#[test]
#[ignore]
fn child_drop_with_chunk_in_flight() {
    if !in_child("drop_with_chunk_in_flight") {
        return;
    }
    let t0 = Instant::now();
    let Some(c) = stm32("blinky") else { return };
    let t_end = Time::from_ms(60);
    let mut e = RenodeEngine::start(&inproc(&held(&c, t_end, 1000))).unwrap();
    for k in 1..=5u64 {
        let now = Time::from_fs((k - 1) * L.as_fs());
        let _ = e.next_safe_time(now);
        e.advance_to(now + L).unwrap();
    }
    let wd = e.workdir().to_path_buf();
    // The hold at the latest grant: open, on T0, unanswered.
    let host = inproc::host_thread().expect("Renode's host thread");
    let open = inproc::open_requests();
    assert_eq!(open.len(), 1, "one open Renode request: {open:?}");
    assert!(open[0].0 & 0x8000 != 0, "a Renode request's id: {open:?}");
    assert_eq!(open[0].1, host, "the hold is on T0: {open:?}");
    let sent = inproc::frames_to_engine();
    let d = Instant::now();
    drop(e);
    assert!(d.elapsed() < Duration::from_secs(5), "{:?}", d.elapsed());
    assert!(wd.is_dir(), "the workdir is kept");
    // Renode stays parked at that hold: still open, never answered, and
    // nothing more from Renode's side.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(inproc::open_requests(), open, "the hold after the drop");
    assert_eq!(inproc::frames_to_engine(), sent, "no frame after the drop");
    println!(
        "OPEN-HOLD {:#06x} on T0 {host}; {sent} frames to the engine",
        open[0].0
    );
    println!("WORKDIR {}", wd.display());
    println!("DROPPED-AT {:.3}", t0.elapsed().as_secs_f64());
    child_done("drop_with_chunk_in_flight");
}

/// `Fault::BadHoldAck` `InvalidCommand` and `Error`: Renode releases the
/// hold, as over TCP; the outputs equal the clean TCP run's and the
/// `renode.log` line is the one `make held-equiv`'s log check plants.
fn bad_answer_passes(name: &str, kind: BadAck, gate_kind: &str) {
    let Some(c) = stm32("busyloop") else { return };
    let t_end = Time::from_ms(10);
    let logs = log_dir(name);
    let mut c = held(&c, t_end, 100);
    c.io_timeout = Duration::from_secs(30);
    let clean = run(&c, t_end, None, None).events.expect("the TCP run");
    let mut ci = inproc(&c);
    ci.log_copy = Some(logs.clone());
    let r = run(&ci, t_end, None, Some(Fault::BadHoldAck { nth: 200, kind }));
    assert!(r.events.expect("a single wrong answer fails nothing") == clean);
    let lines = ec_log_lines(&logs.join("U1.renode.log"));
    eprintln!("{name}: External Control log lines {lines:?}");
    let want = gate_bad_answer_lines()
        .into_iter()
        .find(|(k, _)| k == gate_kind)
        .expect("a BAD_ANSWER_LINES entry")
        .1;
    assert!(
        lines
            .first()
            .is_some_and(|l| from_level(l).starts_with(&want)),
        "{name}: {lines:?} against {want:?}"
    );
    let _ = std::fs::remove_dir_all(&logs);
}

#[test]
#[ignore]
fn bad_answer_invalid_command() {
    parent("bad_answer_invalid_command");
}
#[test]
#[ignore]
fn child_bad_answer_invalid_command() {
    if !in_child("bad_answer_invalid_command") {
        return;
    }
    bad_answer_passes("invalid", BadAck::InvalidCommand, "invalid");
    child_done("bad_answer_invalid_command");
}

#[test]
#[ignore]
fn bad_answer_error() {
    parent("bad_answer_error");
}
#[test]
#[ignore]
fn child_bad_answer_error() {
    if !in_child("bad_answer_error") {
        return;
    }
    bad_answer_passes("error", BadAck::Error, "error");
    child_done("bad_answer_error");
}

/// `WrongId` and `Twice` break the in-process transport: the run fails at
/// that answer (there is no id for Renode to log).
fn bad_answer_breaks(kind: BadAck) {
    let Some(c) = stm32("busyloop") else { return };
    let t_end = Time::from_ms(10);
    let mut c = inproc(&held(&c, t_end, 100));
    c.io_timeout = Duration::from_secs(30);
    let r = run(&c, t_end, None, Some(Fault::BadHoldAck { nth: 200, kind }));
    let e = r.events.expect_err("the run fails");
    eprintln!("{kind:?}: {e:.300}");
    assert!(
        e.contains("in-process External Control") && e.contains("answer id"),
        "{e}"
    );
}

#[test]
#[ignore]
fn bad_answer_wrong_id() {
    let Some(o) = parent("bad_answer_wrong_id") else {
        return;
    };
    assert!(o.stderr.contains("Renode left stopped in this process"));
}
#[test]
#[ignore]
fn child_bad_answer_wrong_id() {
    if !in_child("bad_answer_wrong_id") {
        return;
    }
    bad_answer_breaks(BadAck::WrongId);
    child_done("bad_answer_wrong_id");
}

#[test]
#[ignore]
fn bad_answer_twice() {
    let Some(o) = parent("bad_answer_twice") else {
        return;
    };
    assert!(o.stderr.contains("Renode left stopped in this process"));
}
#[test]
#[ignore]
fn child_bad_answer_twice() {
    if !in_child("bad_answer_twice") {
        return;
    }
    bad_answer_breaks(BadAck::Twice);
    child_done("bad_answer_twice");
}

/// The process-wide effects: the working directory and bb's five signal
/// actions unchanged, CoreCLR's fault handlers intact, nothing listening,
/// no Renode line on stdout, and `renode.log` with the TCP run's warning
/// set (the spike's `sysbus` warnings among them).
#[test]
#[ignore]
fn process_effects() {
    let Some(o) = parent("process_effects") else {
        return;
    };
    for l in o.stdout.lines() {
        assert!(
            !l.contains("[INFO]") && !l.contains("[WARNING]") && !l.contains("[ERROR]"),
            "a Renode line on stdout: {l}"
        );
    }
}
#[test]
#[ignore]
fn child_process_effects() {
    if !in_child("process_effects") {
        return;
    }
    let Some(c) = stm32("blinky") else { return };
    let t_end = Time::from_ms(60);
    let logs = log_dir("effects");
    let mut c = c;
    c.log_copy = Some(logs.join("tcp"));
    let tcp = run(&c, t_end, None, None).events.expect("the TCP run");
    let sigs = [
        libc::SIGINT,
        libc::SIGTERM,
        libc::SIGHUP,
        libc::SIGQUIT,
        libc::SIGPIPE,
    ];
    let action = |s: libc::c_int| unsafe {
        let mut a: libc::sigaction = std::mem::zeroed();
        libc::sigaction(s, std::ptr::null(), &mut a);
        // glibc adds SA_RESTORER to an action it installs.
        (a.sa_sigaction, a.sa_flags & !SA_RESTORER)
    };
    let before: Vec<_> = sigs.iter().map(|&s| action(s)).collect();
    let cwd = std::env::current_dir().unwrap();
    let mut ci = inproc(&c);
    ci.log_copy = Some(logs.join("inproc"));
    let e = RenodeEngine::start(&ci).expect("start in process");
    assert_eq!(
        std::env::current_dir().unwrap(),
        cwd,
        "the working directory"
    );
    let after: Vec<_> = sigs.iter().map(|&s| action(s)).collect();
    assert_eq!(after, before, "bb's signal actions");
    inproc::check_fault_handlers().expect("CoreCLR's fault handlers");
    assert!(mapped("/libcoreclr.so") && mapped("/librenode.so"));
    let ports = console::listening_ports(std::process::id());
    assert!(ports.is_empty(), "listening: {ports:?}");
    let i = run_engine(e, &ci, t_end, None, None);
    assert!(
        i.events.expect("the in-process run") == tcp,
        "the event streams"
    );
    assert_eq!(
        std::env::current_dir().unwrap(),
        cwd,
        "the working directory"
    );
    let (lt, li) = (
        logs.join("tcp/U1.renode.log"),
        logs.join("inproc/U1.renode.log"),
    );
    let (wt, wi) = (warning_set(&lt), warning_set(&li));
    eprintln!("tcp warnings {wt:?}\ninproc warnings {wi:?}");
    assert!(
        wi.iter().any(|l| l.starts_with("[WARNING] sysbus:")),
        "the spike's sysbus warnings in the in-process log"
    );
    assert_eq!(wi, wt, "the warning sets");
    assert!(!tcp.is_empty());
    let _ = std::fs::remove_dir_all(&logs);
    child_done("process_effects");
}

/// A clean drop quits Renode: no workdir and no Renode temporary directory
/// left, and the process exits within 2 s of the drop.
#[test]
#[ignore]
fn clean_exit() {
    let Some(o) = parent("clean_exit") else {
        return;
    };
    let exit_after = o.wall.as_secs_f64() - dropped_at(&o);
    eprintln!("clean_exit: the process exited {exit_after:.3} s after the drop");
    assert!(exit_after < 2.0, "exit {exit_after} s after the drop");
}
#[test]
#[ignore]
fn child_clean_exit() {
    if !in_child("clean_exit") {
        return;
    }
    let t0 = Instant::now();
    let Some(c) = stm32("blinky") else { return };
    let t_end = Time::from_ms(20);
    let r = run(&inproc(&held(&c, t_end, 1000)), t_end, None, None);
    r.events.expect("the run");
    println!("DROPPED-AT {:.3}", t0.elapsed().as_secs_f64());
    assert!(workdirs_of_this_process().is_empty(), "a workdir left");
    let tmp = std::env::temp_dir().join(format!("renode-{}", std::process::id()));
    assert!(!tmp.exists(), "{} left", tmp.display());
    child_done("clean_exit");
}
