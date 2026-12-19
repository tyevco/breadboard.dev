//! GDB passthrough (`bb run --gdb <port>`, ADR-008 D10 and Amendment 7).
//!
//! Renode 1.17.0's own GDB stub (`machine StartGdbServer <port> false`)
//! listens on every interface, takes one client, and leaves the engine's
//! time control exposed: a step while no `RUN_FOR` is running calls
//! `emulation.StartAll()` (`BaseCPU.Step`), which starts Renode's
//! free-running time loop; Ctrl-C pauses the CPU in the middle of a slice
//! and can leave a `RUN_FOR` open for ever; `monitor` reaches every Renode
//! command; and its stop replies race the resume packets (a step-wait `S05`
//! can arrive after a `c` and be taken as its reply). So the engine never
//! hands that port to a debugger. It runs this proxy between the stub and a
//! debugger, listening on `127.0.0.1` only.
//!
//! # Who gets the stub (Amendment 8)
//!
//! The stub's internal port is bound on every interface too
//! (`SocketServerProvider.Start`: `IPAddress.Any`, hard-coded in 1.17.0),
//! and the stub serves whichever client its listener accepts first. So the
//! session script does not start the stub. It runs `gdb_stub.py`
//! ([`GDB_STUB_PY`]): a listener of its own on the internal port, with an
//! accept hook attached before it listens. The listener binds port 0 and
//! logs the port the OS gave it, which the proxy reads: a port bb chose and
//! released before Renode bound it could be taken by another process in
//! between (ADR-008 Amendment 13). The hook creates the stub (the
//! `StartGdbServer(terminal, cpus)` variant, for a terminal that already
//! has its client) only for the connection whose remote endpoint the proxy
//! wrote to the workdir after its connect returned; every other connection
//! is shut down before any byte of it is read, and logged. The proxy
//! ([`GdbProxy::start`]) waits for the hook's `stub <its endpoint>` line,
//! then for a reply to a ping on that connection, before the first
//! `RUN_FOR`; otherwise the run fails. While the proxy's connection is
//! open, Renode's listener accepts nothing (it serves one client at a
//! time), and the engine kills Renode before closing it.
//!
//! # What the proxy knows about Renode
//!
//! While the proxy is connected, Renode keeps the CPU in single-step mode
//! except after a `c`. A CPU in single-step mode executes nothing without a
//! step command: it waits (*parks*) at the top of its loop, usually sending
//! an `S05`. It parks at the start of a `RUN_FOR` (after the mode was set
//! between two `RUN_FOR`s), after a breakpoint (a `T05`, then an `S05`) and
//! after every step. A parked CPU holds the `RUN_FOR` open
//! (`SingleStepBlocking`, the default), so virtual time stops, unless it
//! parked after the last instruction of the `RUN_FOR`'s time: then the
//! `RUN_FOR` ends (an *end park*), and the CPU parks again at the start of
//! the next one, measured without an `S05`. A CPU asleep in WFI is halted:
//! time flows without it until it wakes. Renode's stub writes every packet
//! through one FIFO queue, so its stop replies and command replies arrive in
//! the order they were produced.
//!
//! # Rules
//!
//! - **R1, the resume barrier.** A `c` or `s` (from the debugger, or the
//!   proxy's own continue when no debugger holds the CPU) reaches Renode
//!   only when a state read says the CPU is parked inside a running
//!   `RUN_FOR` that cannot end without it: a Python monitor command reads
//!   the CPU's time handle (`SourceSideActive`: Renode's time source is
//!   running; `TotalElapsedTime`, written by the CPU thread before it
//!   parks) and `IsHalted`, and the resume is forwarded only if the source is
//!   active, the CPU is not halted and its time is before the `RUN_FOR`'s
//!   end. Otherwise the resume is held and the read repeated (after an
//!   `S05`, at the next `RUN_FOR`, or every 2 ms while a `RUN_FOR` is open).
//!   So a step never reaches Renode outside a running `RUN_FOR` (no
//!   `StartAll`, no free-run), and a `c` never resumes a paused CPU between
//!   two `RUN_FOR`s.
//! - **R2, stop replies.** A step's reply is the proxy's own `S05`, sent when
//!   Renode has finished the step (a `qC` sent after the `s` is answered only
//!   then: `Step` blocks Renode's receive thread); Renode's `S05`s are never
//!   forwarded. After a `c`, the debugger gets the first `T` (a breakpoint or
//!   watchpoint), or an `S02` once a requested halt has parked the CPU. The
//!   proxy answers `?` itself, once the CPU is parked.
//! - **R3, Ctrl-C and attach** never reach Renode as a pause. The proxy
//!   switches the CPU to single-step mode (`sysbus.cpu ExecutionMode
//!   SingleStep`) between two `RUN_FOR`s, so the CPU parks at the start of
//!   the next one: a slice boundary, which changes no result.
//! - **R4, detach** (`D`, `k`, or the connection closing) removes the
//!   debugger's breakpoints and watchpoints and continues the CPU; the proxy
//!   keeps Renode's connection, and another debugger may attach later.
//! - **R5, refused packets:** `monitor` (`qRcmd`), reverse execution (`bc`,
//!   `bs`), `vRun`, continue or step with an address or signal, and
//!   Renode's TRACE32 extensions. `vCont` is advertised (with
//!   `vContSupported+` in the `qSupported` reply) and mapped onto `c` and
//!   `s`: without it GDB 15 single-steps in software, a temporary breakpoint
//!   and a continue per step.
//!
//! # Debug marking
//!
//! A stop inside a slice ends Renode's time slice early, and that changes
//! later edge stamps (measured, Amendment 7). The proxy records each
//! operation that can change results: a breakpoint or watchpoint stop, a
//! step, inserting a breakpoint or watchpoint, a register or memory write,
//! and a read of the peripheral or system address range (a register read
//! can have side effects). The engine turns the first one into a `warn` log
//! record; attaching, halting at a slice boundary, reading registers and
//! RAM and detaching change nothing and leave no mark.
//!
//! # The stop view (ADR-017 D3)
//!
//! Started with `inspect` (`bb run --inspect`), the brain also publishes
//! what it has decided about the CPU's stop state as a [`StopView`]: the
//! phase, the open `RUN_FOR`, and the current halt with its reason, the
//! CPU's virtual time while it is parked in it, whether the CPU sleeps in
//! WFI, and its PC from the debugger's own register reads and writes. Only
//! the brain writes the view; a reader locks, clones and unlocks. In a
//! breakpoint, watchpoint or step epoch (each of which marks the run) the
//! brain sends one more state read after the park, the *info read*: R1's
//! monitor command under its own tag, repeated every 2 ms while the CPU
//! sleeps and at the next `RUN_FOR` after an end park. It never decides a
//! resume, and it never calls R1's read or forwards a `c` or `s`. Attach,
//! reset and Ctrl-C halts take their time from R1's own read and add no
//! packet. Without `inspect` the brain publishes nothing and sends no
//! packet it would not send otherwise.

use std::collections::{BTreeSet, VecDeque};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// `bb run --gdb`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GdbConfig {
    /// The port the proxy listens on, on `127.0.0.1` (0: any free port).
    pub port: u16,
    /// Hold the CPU at reset until a debugger has attached (and continued,
    /// or detached), like QEMU's `-S`. Otherwise the run starts at once and
    /// a debugger may attach at any time.
    pub wait: bool,
}

/// Environment variable naming a file the proxy writes every packet to (a
/// diagnostic; never an output of the run).
pub const GDB_TRACE_ENV: &str = "BB_GDB_TRACE";

/// A test knob: milliseconds the proxy waits before it connects to Renode's
/// internal stub port, so that a gate can connect there first (never set in
/// normal use; it changes no output).
pub const STUB_DELAY_ENV: &str = "BB_GDB_STUB_DELAY_MS";

/// How long the proxy waits for the hook's `ready` (or `error`) line. The
/// session script runs [`GDB_STUB_PY`] before it connects External Control,
/// and the proxy starts only after that connection, so the line is already
/// in the log: the script turns its own failures into an `error` line too.
/// The grace covers only a hook that could not write its log (ADR-008
/// Amendment 13).
const STUB_READY_GRACE: Duration = Duration::from_secs(2);

/// The session script's line that runs [`GDB_STUB_PY`]: `bb_gdb_stub` with
/// the machine, the proxy's endpoint file, the hook's log and the hook's
/// wait for the proxy (ms). No port: the hook's listener binds port 0 and
/// logs the one it got (ADR-008 Amendment 13).
pub(crate) fn stub_call(py: &str, proxy_file: &str, log_file: &str, wait_ms: u128) -> String {
    format!(
        "python \"exec(open('{py}').read()); bb_gdb_stub(monitor.Machine, '{proxy_file}', '{log_file}', {wait_ms})\"\n"
    )
}

/// The Renode side of the stub handshake ("Who gets the stub"), written to
/// the engine's workdir and run by the session script.
pub const GDB_STUB_PY: &str = include_str!("gdb_stub.py");

/// The handshake's files, in the engine's private workdir.
#[derive(Clone, Debug)]
pub struct StubHandshake {
    /// The proxy writes its connection's local endpoint here.
    pub proxy_file: PathBuf,
    /// `gdb_stub.py` logs each accepted connection here.
    pub log_file: PathBuf,
}

/// What the proxy observed, for the run summary and the debug mark.
#[derive(Clone, Debug, Default)]
pub struct GdbStatus {
    /// Debugger connections accepted.
    pub sessions: u64,
    /// Operations that can change results ([`GdbProxy`], "Debug marking").
    pub perturbations: u64,
    /// The first of them.
    pub first: Option<String>,
    /// Connections to Renode's internal stub port other than the proxy's,
    /// shut down before Renode read a byte of them (`addr:port`).
    pub refused: Vec<String>,
}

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

impl HaltReason {
    /// The epochs whose time the info read finds: those that mark the run
    /// anyway (ADR-008 Amendment 7). Reset, attach and Ctrl-C halts take
    /// their time from R1's read and never add a packet.
    fn reads_info(self) -> bool {
        matches!(
            self,
            HaltReason::Breakpoint { .. }
                | HaltReason::Watchpoint { .. }
                | HaltReason::Step
                | HaltReason::Other
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchKind {
    Write,
    Read,
    Access,
}

pub type SharedStopView = Arc<Mutex<StopView>>;

/// The reason of a `T` packet; `HaltReason::Other` for one it cannot parse.
/// The packet is `T` with a two-digit signal, then `name:value;` pairs; the
/// stop reasons are `swbreak:`, `hwbreak:` and `watch:`, `rwatch:`,
/// `awatch:` with the data address in hex (GDB's "Stop Reply Packets").
fn parse_halt_reason(t_packet: &[u8]) -> HaltReason {
    let Some(rest) = t_packet.strip_prefix(b"T") else {
        return HaltReason::Other;
    };
    if rest.len() < 2 || !rest[..2].iter().all(u8::is_ascii_hexdigit) {
        return HaltReason::Other;
    }
    let Ok(pairs) = std::str::from_utf8(&rest[2..]) else {
        return HaltReason::Other;
    };
    for pair in pairs.split(';').filter(|p| !p.is_empty()) {
        let Some((name, value)) = pair.split_once(':') else {
            return HaltReason::Other;
        };
        let kind = match name {
            "swbreak" => return HaltReason::Breakpoint { hw: false },
            "hwbreak" => return HaltReason::Breakpoint { hw: true },
            "watch" => WatchKind::Write,
            "rwatch" => WatchKind::Read,
            "awatch" => WatchKind::Access,
            _ => continue,
        };
        if !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return HaltReason::Other;
        }
        return match u64::from_str_radix(value, 16) {
            Ok(addr) => HaltReason::Watchpoint { kind, addr },
            Err(_) => HaltReason::Other,
        };
    }
    HaltReason::Other
}

/// A 32-bit register value as the remote protocol writes it: eight hex
/// digits in target byte order (little-endian on Cortex-M); `None` for
/// anything else (`xxxxxxxx`, an unavailable register, included).
fn le_word(hex: &[u8]) -> Option<u32> {
    if hex.len() != 8 || !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let b = hex_decode(hex);
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// r15 from a `g` reply (after `unrle`): hex characters 120..128, word 15
/// of Renode's `org.gnu.gdb.arm.m-profile` layout. `None` for an error
/// (`E01`), a short reply or an unavailable value.
fn parse_pc_g(reply: &[u8]) -> Option<u32> {
    let r = unrle(reply);
    le_word(r.get(120..128)?)
}

/// r15 from a `pf` reply (after `unrle`). `None` for an error or an
/// unavailable value.
fn parse_pc_p(reply: &[u8]) -> Option<u32> {
    le_word(&unrle(reply))
}

/// The r15 a debugger writes: a `P f=<v>` packet, or word 15 of `G <regs>`.
/// `None` for another register or a value it cannot parse.
fn parse_pc_write(packet: &[u8]) -> Option<u32> {
    match packet.first()? {
        b'P' => {
            let s = std::str::from_utf8(&packet[1..]).ok()?;
            let (reg, value) = s.split_once('=')?;
            (u32::from_str_radix(reg, 16).ok()? == 15)
                .then(|| le_word(value.as_bytes()))
                .flatten()
        }
        b'G' => le_word(packet.get(121..129)?),
        _ => None,
    }
}

/// A debugger packet that reads or writes r15 (ADR-017 D3): `g`, `pf`,
/// `Pf=<v>` and `G <regs>`, with the value a write sets.
fn reg_access(p: &[u8]) -> Option<RegRead> {
    let reg15 = |s: &[u8]| {
        std::str::from_utf8(s)
            .ok()
            .and_then(|s| u32::from_str_radix(s, 16).ok())
            == Some(15)
    };
    match p.first()? {
        b'g' if p.len() == 1 => Some(RegRead::G),
        b'p' if reg15(&p[1..]) => Some(RegRead::Pc),
        b'P' => {
            let eq = p.iter().position(|&b| b == b'=')?;
            reg15(&p[1..eq]).then(|| RegRead::WritePc(parse_pc_write(p)))
        }
        b'G' => Some(RegRead::WritePc(parse_pc_write(p))),
        _ => None,
    }
}

/// The hook's decision so far, from its log ("Who gets the stub").
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// The stub was created for the proxy's connection; the connections
    /// refused before it.
    Ours(Vec<String>),
    /// No decision for the proxy's connection yet.
    Pending,
    /// The run must not start.
    Failed(String),
}

fn stub_verdict(log: &str, me: &str) -> Verdict {
    let mut refused = Vec::new();
    for line in log.lines() {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        match word {
            "ready" => {}
            "refused" if rest == me => {
                return Verdict::Failed(format!(
                    "Renode's GDB stub hook refused bb's own connection {me}"
                ))
            }
            "refused" => refused.push(rest.to_string()),
            "stub" if rest == me => return Verdict::Ours(refused),
            "stub" => {
                return Verdict::Failed(format!(
                    "Renode's GDB stub was given to {rest}, not to bb's proxy ({me})"
                ))
            }
            "error" => return Verdict::Failed(format!("Renode's GDB stub hook failed: {rest}")),
            _ => {
                return Verdict::Failed(format!(
                    "unexpected line in Renode's GDB stub log: {line:?}"
                ))
            }
        }
    }
    Verdict::Pending
}

/// The internal port of the hook's `ready <port>` line, `None` before it,
/// or the hook's `error` (its listener did not start). Renode's listener
/// binds port 0, so only this line names the port (ADR-008 Amendment 13).
fn stub_ready(log: &str) -> Result<Option<u16>, String> {
    for line in log.lines() {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        match word {
            "ready" => {
                return match rest.parse::<u16>() {
                    Ok(p) if p != 0 => Ok(Some(p)),
                    _ => Err(format!("Renode's GDB stub log: bad ready line {line:?}")),
                }
            }
            "error" => return Err(format!("Renode's GDB stub hook failed: {rest}")),
            _ => {}
        }
    }
    Ok(None)
}

/// Connect to Renode's internal stub port, once the hook has logged it,
/// and make sure the stub serves this connection and no other ("Who gets
/// the stub"). Returns the connection and the connections refused before
/// it.
fn claim_stub(hs: &StubHandshake, deadline: Instant) -> Result<(TcpStream, Vec<String>), String> {
    // Without a `ready` or `error` line the hook could not write its log:
    // fail now, not at the startup timeout.
    let grace = deadline.min(Instant::now() + STUB_READY_GRACE);
    let stub_port = loop {
        let log = std::fs::read_to_string(&hs.log_file).unwrap_or_default();
        match stub_ready(&log)? {
            Some(p) => break p,
            None if Instant::now() >= grace => {
                return Err(format!(
                    "Renode's GDB stub hook wrote no `ready` or `error` line (its log: {:?})",
                    log.trim_end()
                ))
            }
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    };
    if let Some(ms) = std::env::var(STUB_DELAY_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        std::thread::sleep(Duration::from_millis(ms));
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], stub_port));
    let renode = loop {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
            Ok(s) if s.local_addr().ok() != s.peer_addr().ok() => break s,
            Ok(_) | Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2))
            }
            Ok(_) => return Err(format!("GDB stub on port {stub_port}: self-connect")),
            Err(e) => return Err(format!("no GDB stub on port {stub_port}: {e}")),
        }
    };
    let me = renode.local_addr().map_err(|e| e.to_string())?.to_string();
    // Atomic: the hook reads the file as soon as it exists.
    let mut tmp = hs.proxy_file.clone().into_os_string();
    tmp.push(".tmp");
    std::fs::write(&tmp, &me)
        .and_then(|_| std::fs::rename(&tmp, &hs.proxy_file))
        .map_err(|e| format!("{}: {e}", hs.proxy_file.display()))?;
    let refused = loop {
        let log = std::fs::read_to_string(&hs.log_file).unwrap_or_default();
        match stub_verdict(&log, &me) {
            Verdict::Ours(r) => break r,
            Verdict::Failed(e) => return Err(e),
            Verdict::Pending if Instant::now() >= deadline => {
                return Err(format!(
                    "Renode's GDB stub was not given to bb's proxy ({me}) in time; its log: {:?}",
                    log.trim_end()
                ))
            }
            Verdict::Pending => std::thread::sleep(Duration::from_millis(2)),
        }
    };
    // A round trip: the stub answers on this connection.
    let wait = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_secs(1));
    renode
        .set_read_timeout(Some(wait))
        .map_err(|e| e.to_string())?;
    (&renode)
        .write_all(&frame(PING))
        .map_err(|e| format!("GDB stub: {e}"))?;
    let mut parser = Parser::default();
    let mut buf = [0u8; 512];
    'reply: loop {
        let n = match (&renode).read(&mut buf) {
            Ok(0) => return Err("GDB stub: the connection closed before the first reply".into()),
            Ok(n) => n,
            Err(e) => return Err(format!("GDB stub: no reply on bb's connection: {e}")),
        };
        for w in parser.feed(&buf[..n]) {
            if let Wire::Packet(p) = w {
                if !is_stop(&p) {
                    break 'reply;
                }
            }
        }
    }
    renode.set_read_timeout(None).map_err(|e| e.to_string())?;
    Ok((renode, refused))
}

/// The proxy, owned by the Renode engine.
pub struct GdbProxy {
    tx: Sender<Ev>,
    port: u16,
    status: Arc<Mutex<GdbStatus>>,
    brain: Option<JoinHandle<()>>,
    listener: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    /// ADR-017 D3: the stop view, with `inspect`.
    view: Option<SharedStopView>,
}

/// The monitor command that reads the CPU's state for R1:
/// `<elapsed ns> <source active> <halted>`.
const STATE_QUERY: &str = "python \"c = monitor.Machine.SystemBus.GetCPUs()[0]; \
     print('%d %s %s' % (c.TimeHandle.TotalElapsedTime.Ticks, c.TimeHandle.SourceSideActive, c.IsHalted))\"";
/// The monitor command that makes the CPU park at its next slice boundary.
const HALT_COMMAND: &str = "sysbus.cpu ExecutionMode SingleStep";
/// The ping: a read with a one-packet reply and no effect.
const PING: &[u8] = b"qC";
/// How often R1 reads the CPU's state again while a resume is held, and
/// how often the info read repeats while the CPU sleeps (ADR-017 D3).
const RETRY: Duration = Duration::from_millis(2);
/// How long after a `T` the info read waits for the park's `S05` before it
/// is sent anyway (ADR-017 D3).
const INFO_AFTER_T: Duration = Duration::from_millis(50);

impl GdbProxy {
    /// Connect to Renode's stub on the internal port its listener logged
    /// (`ready <port>` in `gdb-stub.log`, ADR-008 Amendment 13), make sure
    /// it is this connection's and no other's ("Who gets the stub"), and listen
    /// for a debugger. Renode switches the CPU to single-step mode when it
    /// creates the stub, so the CPU parks at the start of the first
    /// `RUN_FOR`. With `inspect` (`bb run --inspect`, ADR-017 D3) the brain
    /// also publishes the [`StopView`]; without it nothing of that exists.
    pub fn start(
        cfg: &GdbConfig,
        hs: &StubHandshake,
        deadline: Instant,
        inspect: bool,
    ) -> Result<GdbProxy, String> {
        let (renode, refused) = claim_stub(hs, deadline)?;
        for peer in &refused {
            eprintln!(
                "bb run: GDB: refused a connection from {peer} to Renode's internal GDB stub port \
                 before bb's proxy took it: it never reached the stub (Renode 1.17.0 listens on \
                 every interface; ADR-008 Amendment 8)"
            );
        }
        renode.set_nodelay(true).map_err(|e| e.to_string())?;
        let listener = TcpListener::bind(("127.0.0.1", cfg.port)).map_err(|e| {
            format!(
                "--gdb {}: cannot listen on 127.0.0.1:{}: {e}",
                cfg.port, cfg.port
            )
        })?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let trace = match std::env::var_os(GDB_TRACE_ENV) {
            Some(p) => Some(std::io::BufWriter::new(std::fs::File::create(&p).map_err(
                |e| {
                    format!(
                        "{GDB_TRACE_ENV}={}: {e}",
                        std::path::Path::new(&p).display()
                    )
                },
            )?)),
            None => None,
        };
        let trace = trace.map(|w| Box::new(w) as Box<dyn Write + Send>);
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(GdbStatus {
            refused,
            ..GdbStatus::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let view = inspect.then(SharedStopView::default);

        let r = renode.try_clone().map_err(|e| e.to_string())?;
        let txr = tx.clone();
        std::thread::Builder::new()
            .name("bb-gdb-renode".into())
            .spawn(move || read_packets(r, |e| txr.send(Ev::Renode(e)).is_ok()))
            .map_err(|e| e.to_string())?;

        let txl = tx.clone();
        let stopl = stop.clone();
        let listener = std::thread::Builder::new()
            .name("bb-gdb-listen".into())
            .spawn(move || {
                for s in listener.incoming() {
                    if stopl.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Ok(s) = s {
                        if txl.send(Ev::Accept(s)).is_err() {
                            break;
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        let brain = Brain::new(
            renode,
            tx.clone(),
            cfg.wait,
            status.clone(),
            trace,
            view.clone(),
        );
        let brain = std::thread::Builder::new()
            .name("bb-gdb".into())
            .spawn(move || brain.run(rx))
            .map_err(|e| e.to_string())?;
        Ok(GdbProxy {
            tx,
            port,
            status,
            brain: Some(brain),
            listener: Some(listener),
            stop,
            view,
        })
    }

    /// The port the proxy listens on (`127.0.0.1`).
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The shared session summary.
    pub fn status(&self) -> Arc<Mutex<GdbStatus>> {
        self.status.clone()
    }

    /// The stop view (ADR-017 D3); `None` unless started with `inspect`.
    pub fn stop_view(&self) -> Option<SharedStopView> {
        self.view.clone()
    }

    /// Called right before a `RUN_FOR` from `from_ns` (Renode's time) to
    /// `g_ns`. Applies a pending halt (Ctrl-C, attach) while Renode is
    /// paused.
    pub fn before_run_for(&self, from_ns: u64, g_ns: u64) -> Result<(), String> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.tx
            .send(Ev::Before {
                from_ns,
                g_ns,
                reply,
            })
            .map_err(|_| "GDB proxy stopped".to_string())?;
        rx.recv().map_err(|_| "GDB proxy stopped".to_string())?
    }

    /// Called right after a `RUN_FOR` returned. Returns the first operation
    /// that can change results since the last call, if any.
    pub fn after_run_for(&self) -> Result<Option<String>, String> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.tx
            .send(Ev::After { reply })
            .map_err(|_| "GDB proxy stopped".to_string())?;
        rx.recv().map_err(|_| "GDB proxy stopped".to_string())?
    }

    /// End the session: a debugger waiting for a stop reply gets `W00`
    /// (the run is over), and every connection is closed.
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.tx.send(Ev::Shutdown);
        if let Some(b) = self.brain.take() {
            let _ = b.join();
        }
        // Unblock the accept loop.
        let _ = TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], self.port)),
            Duration::from_millis(200),
        );
        if let Some(l) = self.listener.take() {
            let _ = l.join();
        }
    }
}

impl Drop for GdbProxy {
    fn drop(&mut self) {
        self.shutdown();
    }
}

enum Ev {
    Renode(Wire),
    Accept(TcpStream),
    Client(u64, Wire),
    Before {
        from_ns: u64,
        g_ns: u64,
        reply: SyncSender<Result<(), String>>,
    },
    After {
        reply: SyncSender<Result<Option<String>, String>>,
    },
    Shutdown,
}

/// One item read from a GDB remote-protocol stream.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Wire {
    Packet(Vec<u8>),
    /// The interrupt byte (0x03, Ctrl-C).
    Interrupt,
    Eof,
}

/// Read packets until EOF; `send` returns false to stop.
fn read_packets(mut s: TcpStream, mut send: impl FnMut(Wire) -> bool) {
    let mut parser = Parser::default();
    let mut buf = [0u8; 4096];
    loop {
        let n = match s.read(&mut buf) {
            Ok(0) | Err(_) => {
                send(Wire::Eof);
                return;
            }
            Ok(n) => n,
        };
        for w in parser.feed(&buf[..n]) {
            if !send(w) {
                return;
            }
        }
    }
}

/// GDB remote serial protocol framing (acks are dropped; checksums are not
/// checked: TCP is reliable).
#[derive(Default)]
struct Parser {
    state: PState,
    payload: Vec<u8>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum PState {
    #[default]
    Idle,
    Body,
    Sum(u8),
}

impl Parser {
    fn feed(&mut self, bytes: &[u8]) -> Vec<Wire> {
        let mut out = Vec::new();
        for &b in bytes {
            match self.state {
                PState::Idle => match b {
                    b'$' => {
                        self.payload.clear();
                        self.state = PState::Body;
                    }
                    0x03 => out.push(Wire::Interrupt),
                    _ => {} // '+', '-', noise
                },
                PState::Body => {
                    if b == b'#' {
                        self.state = PState::Sum(0);
                    } else {
                        self.payload.push(b);
                    }
                }
                PState::Sum(k) => {
                    if k == 0 {
                        self.state = PState::Sum(1);
                    } else {
                        self.state = PState::Idle;
                        out.push(Wire::Packet(std::mem::take(&mut self.payload)));
                    }
                }
            }
        }
        out
    }
}

/// `$payload#cs`.
fn frame(payload: &[u8]) -> Vec<u8> {
    let sum = payload.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    let mut v = Vec::with_capacity(payload.len() + 4);
    v.push(b'$');
    v.extend_from_slice(payload);
    v.extend_from_slice(format!("#{sum:02x}").as_bytes());
    v
}

/// Expand run-length encoding (`x*n`: `n - 29` more copies of `x`).
fn unrle(p: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(p.len());
    let mut i = 0;
    while i < p.len() {
        if p[i] == b'*' && i + 1 < p.len() {
            if let Some(&last) = out.last() {
                for _ in 0..(p[i + 1] as usize).saturating_sub(29) {
                    out.push(last);
                }
            }
            i += 2;
        } else {
            out.push(p[i]);
            i += 1;
        }
    }
    out
}

fn hex_decode(s: &[u8]) -> Vec<u8> {
    s.chunks(2)
        .filter_map(|c| std::str::from_utf8(c).ok())
        .filter_map(|c| u8::from_str_radix(c, 16).ok())
        .collect()
}

fn hex_encode(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

/// A stop reply from the stub (`S`, `T`, `W`, `X`): asynchronous. No reply
/// to a packet the proxy forwards starts with one of these (`?` is answered
/// by the proxy itself).
fn is_stop(p: &[u8]) -> bool {
    matches!(p.first(), Some(b'S' | b'T' | b'W' | b'X'))
}

/// The address ranges whose reads go to peripheral or system registers on
/// the Cortex-M targets (peripherals, Breadboard's host ports, the PPB).
fn touches_registers(addr: u64, len: u64) -> bool {
    let end = addr.saturating_add(len.max(1));
    let ranges = [
        (0x4000_0000u64, 0x6000_0000u64),
        (0xE000_0000, 0x1_0000_0000),
    ];
    ranges.iter().any(|&(a, b)| addr < b && end > a)
}

/// Renode's `qSupported` reply as the proxy offers it: without the reverse
/// execution it refuses (R5), and with `vContSupported+`. Without that
/// feature GDB must assume the target cannot single-step, and GDB 15 then
/// steps in software (a temporary breakpoint and a continue per step).
fn supported_reply(p: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(p);
    let mut f: Vec<&str> = s
        .split(';')
        .filter(|x| !x.is_empty() && !x.starts_with("Reverse") && !x.starts_with("vContSupported"))
        .collect();
    f.push("vContSupported+");
    f.join(";").into_bytes()
}

/// The CPU state R1 reads: elapsed ns, time source running, halted (WFI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CpuState {
    t_ns: u64,
    active: bool,
    halted: bool,
}

fn parse_state(out: &[u8]) -> Option<CpuState> {
    let s = String::from_utf8_lossy(out);
    let mut w = s.split_whitespace();
    let t_ns = w.next()?.parse().ok()?;
    let b = |x: Option<&str>| match x? {
        "True" => Some(true),
        "False" => Some(false),
        _ => None,
    };
    Some(CpuState {
        t_ns,
        active: b(w.next())?,
        halted: b(w.next())?,
    })
}

/// R1: may a resume reach Renode now? The CPU must be parked in a running
/// `RUN_FOR` that ends at `g_ns`, and not at its end.
fn may_resume(st: CpuState, g_ns: u64) -> bool {
    st.active && !st.halted && st.t_ns < g_ns
}

/// How a packet from the debugger is handled.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Class {
    /// Forward; the reply goes back to the debugger.
    Forward,
    /// Forward and record a possible change of results.
    ForwardPerturbing(&'static str),
    /// Answer with this payload without forwarding.
    Answer(Vec<u8>),
    /// `monitor`: refused with a message.
    RefuseMonitor,
    Continue,
    Step,
    Question,
    Detach,
    Kill,
    InsertPoint,
    RemovePoint,
}

fn classify(p: &[u8]) -> Class {
    let s = String::from_utf8_lossy(p);
    let s = s.as_ref();
    match s {
        "?" => return Class::Question,
        "c" => return Class::Continue,
        "s" => return Class::Step,
        "k" => return Class::Kill,
        _ => {}
    }
    if s == "D" || s.starts_with("D;") {
        return Class::Detach;
    }
    if s.starts_with("qRcmd,") {
        return Class::RefuseMonitor;
    }
    // vCont: advertised (see `supported_reply`) and mapped onto `s` and `c`. One
    // CPU, all-stop: any step action is a step, else a continue; signals
    // are ignored, as Renode ignores them.
    if s == "vCont?" {
        return Class::Answer(b"vCont;c;C;s;S".to_vec());
    }
    if let Some(actions) = s.strip_prefix("vCont;") {
        let kinds: Vec<u8> = actions
            .split(';')
            .filter_map(|a| a.bytes().next())
            .collect();
        if kinds.iter().any(|k| matches!(k, b's' | b'S')) {
            return Class::Step;
        }
        if !kinds.is_empty() && kinds.iter().all(|k| matches!(k, b'c' | b'C')) {
            return Class::Continue;
        }
        return Class::Answer(b"E01".to_vec());
    }
    // Continue/step at an address or with a signal, reverse execution,
    // restarts, Renode's TRACE32 packets.
    let refused = [
        "bc", "bs", "vRun", "Qtrace32", "qtrace32", "vAttach", "vKill",
    ];
    if refused.iter().any(|r| s.starts_with(r))
        || matches!(
            s.as_bytes().first(),
            Some(b'c' | b's' | b'C' | b'S' | b'R' | b'!')
        )
    {
        return Class::Answer(Vec::new());
    }
    match s.as_bytes().first() {
        Some(b'Z') => Class::InsertPoint,
        Some(b'z') => Class::RemovePoint,
        Some(b'M' | b'X' | b'P' | b'G') => Class::ForwardPerturbing("a register or memory write"),
        Some(b'm') => {
            let r = s[1..].split_once(',').and_then(|(a, l)| {
                Some((
                    u64::from_str_radix(a, 16).ok()?,
                    u64::from_str_radix(l, 16).ok()?,
                ))
            });
            match r {
                Some((a, l)) if touches_registers(a, l) => {
                    Class::ForwardPerturbing("a read of a peripheral or system register")
                }
                _ => Class::Forward,
            }
        }
        _ => Class::Forward,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resume {
    /// The debugger's `c` (`auto`: the proxy's own, no debugger attached).
    Continue {
        auto: bool,
    },
    Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Halt {
    None,
    /// Wanted (Ctrl-C, attach): applied before the next `RUN_FOR`.
    Requested,
    /// The CPU is in single-step mode and parks at the next slice boundary.
    Applied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CState {
    Stopped,
    Running(Resume),
}

struct ClientConn {
    id: u64,
    out: TcpStream,
    state: CState,
    /// `?` was asked before the CPU parked: answered at the park.
    question: bool,
    /// A stop reply was sent to this debugger.
    told: bool,
    last_stop: Vec<u8>,
    /// Breakpoints and watchpoints this debugger inserted (`type,addr,kind`).
    points: BTreeSet<String>,
}

enum Expect {
    /// The reply goes to the debugger with this id.
    Client(u64),
    /// Renode's `qSupported` reply, edited by [`supported_reply`].
    Supported(u64),
    /// The reply to an insertion or removal: on `OK` the point set changes.
    Point(u64, bool, String),
    /// The reply is dropped.
    Drop,
    StepDone(u64),
    Rcmd(RcmdFor, Vec<u8>),
    /// ADR-017 D3: a read or write of r15 by the debugger with this id, in
    /// the halt epoch `.2`. The reply goes to the debugger unchanged, then
    /// sets the stop view's PC.
    ClientRegs(u64, RegRead, u64),
}

#[derive(Clone, Copy)]
enum RcmdFor {
    Halt,
    State(u64),
    /// ADR-017 D3: the info read, sent at the brain's `gen` in the halt
    /// epoch `epoch`.
    Info {
        gen: u64,
        epoch: u64,
    },
}

/// What a register packet of the debugger tells about r15 (ADR-017 D3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegRead {
    /// `g`: r15 is word 15 of the reply.
    G,
    /// `pf`: the reply is r15.
    Pc,
    /// `Pf=<v>` or `G <regs>`: r15 is the written value once Renode answers
    /// `OK` (`None`: the value could not be parsed).
    WritePc(Option<u32>),
}

/// The stop view's state on the brain (ADR-017 D3). Exists only with
/// `inspect`; every write point goes through it, so without `inspect` the
/// brain behaves exactly as before.
struct Track {
    shared: SharedStopView,
    /// The brain's copy; its `seq` is the published one's.
    view: StopView,
    /// True until the first `RUN_FOR`.
    first_run_for: bool,
    /// A resume has been forwarded at least once.
    resumed: bool,
    /// A step was forwarded and its `StepDone` has not arrived. The phase
    /// cannot stand in for it: a `T` during a step sets `Halted` while the
    /// step's reply is still outstanding (and Renode's `Step` blocks the
    /// stub's receive thread).
    step_in_flight: bool,
    /// The current epoch wants an info read at the next trigger.
    info_due: bool,
    info_in_flight: bool,
    /// The info read's own timer: 50 ms after a `T` (if no `S05` follows),
    /// 2 ms while the CPU sleeps or after a reply that came too early.
    info_at: Option<Instant>,
}

impl Track {
    fn new(shared: SharedStopView) -> Track {
        Track {
            shared,
            view: StopView::default(),
            first_run_for: true,
            resumed: false,
            step_in_flight: false,
            info_due: false,
            info_in_flight: false,
            info_at: None,
        }
    }

    /// A new halt epoch, in phase `Halted`. Whatever the old epoch wanted
    /// of the info read is dropped (a reply still in flight is dropped by
    /// its epoch).
    fn begin(
        &mut self,
        reason: HaltReason,
        stop: Option<String>,
        t_ns: Option<u64>,
        asleep: Option<bool>,
    ) {
        self.view.halts += 1;
        self.view.halt = Some(HaltView {
            epoch: self.view.halts,
            reason,
            stop,
            t_ns,
            asleep,
            pc: None,
        });
        self.view.phase = StopPhase::Halted;
        self.info_due = false;
        self.info_at = None;
    }

    /// The current halt if the CPU is halted in epoch `epoch`.
    fn halted_in(&mut self, epoch: u64) -> Option<&mut HaltView> {
        if self.view.phase != StopPhase::Halted {
            return None;
        }
        self.view.halt.as_mut().filter(|h| h.epoch == epoch)
    }

    /// The current epoch still needs its time from an info read.
    fn wants_time(&self) -> bool {
        self.view.phase == StopPhase::Halted
            && self
                .view
                .halt
                .as_ref()
                .is_some_and(|h| h.t_ns.is_none() && h.reason.reads_info())
    }

    /// Lock, copy if a field changed (`seq + 1`), unlock. Returns whether it
    /// published.
    fn publish(&mut self) -> bool {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        self.view.seq = s.seq;
        if *s == self.view {
            return false;
        }
        self.view.seq = s.seq + 1;
        *s = self.view.clone();
        true
    }
}

struct Brain {
    renode: TcpStream,
    renode_ok: bool,
    tx: Sender<Ev>,
    expect: VecDeque<Expect>,
    client: Option<ClientConn>,
    next_client: u64,
    /// `--gdb-wait on`, until the first debugger attaches.
    wait_for_first: bool,
    /// The end (ns) of the open `RUN_FOR`.
    run_for: Option<u64>,
    /// Incremented at each `RUN_FOR` start and end.
    gen: u64,
    /// The CPU is in single-step mode.
    stepping: bool,
    /// A state read found the CPU parked since the last resume or `RUN_FOR`
    /// boundary.
    parked: bool,
    held: Option<Resume>,
    /// A state read is in flight.
    checking: bool,
    /// When to read the state again.
    retry_at: Option<Instant>,
    halt: Halt,
    /// The engine waits for the halt command's reply.
    engine: Option<SyncSender<Result<(), String>>>,
    /// The first change-of-results operation since the last `RUN_FOR` end.
    perturbed: Option<String>,
    status: Arc<Mutex<GdbStatus>>,
    trace: Option<Box<dyn Write + Send>>,
    t0: Instant,
    /// ADR-017 D3: the stop view, with `inspect`.
    track: Option<Track>,
}

impl Brain {
    fn new(
        renode: TcpStream,
        tx: Sender<Ev>,
        wait: bool,
        status: Arc<Mutex<GdbStatus>>,
        trace: Option<Box<dyn Write + Send>>,
        view: Option<SharedStopView>,
    ) -> Brain {
        Brain {
            renode,
            renode_ok: true,
            tx,
            expect: VecDeque::new(),
            client: None,
            next_client: 0,
            wait_for_first: wait,
            run_for: None,
            gen: 0,
            stepping: true,
            parked: false,
            held: None,
            checking: false,
            retry_at: None,
            halt: Halt::None,
            engine: None,
            perturbed: None,
            status,
            trace,
            t0: Instant::now(),
            track: view.map(Track::new),
        }
    }

    fn run(mut self, rx: Receiver<Ev>) {
        loop {
            let ev = match self.next_timer() {
                Some(at) => {
                    let wait = at.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(wait) {
                        Ok(ev) => ev,
                        Err(RecvTimeoutError::Timeout) => {
                            self.on_timers(Instant::now());
                            self.publish();
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match rx.recv() {
                    Ok(ev) => ev,
                    Err(_) => break,
                },
            };
            if !self.handle(ev) {
                break;
            }
        }
        self.ended();
        if let Some(mut c) = self.client.take() {
            if matches!(c.state, CState::Running(_)) {
                let _ = c.out.write_all(&frame(b"W00"));
            }
            let _ = c.out.flush();
            let _ = c.out.shutdown(Shutdown::Both);
        }
        let _ = self.renode.shutdown(Shutdown::Both);
    }

    /// One event of the loop; false to stop. Publishes the stop view after
    /// it (ADR-017 D3).
    fn handle(&mut self, ev: Ev) -> bool {
        match ev {
            Ev::Renode(Wire::Packet(p)) => self.on_renode(p),
            Ev::Renode(Wire::Eof) => {
                self.log("renode", b"EOF");
                self.renode_ok = false;
                if let Some(r) = self.engine.take() {
                    let _ = r.send(Err("Renode closed the GDB stub connection".into()));
                }
                self.ended();
            }
            Ev::Renode(Wire::Interrupt) => {}
            Ev::Accept(s) => self.on_accept(s),
            Ev::Client(id, w) => {
                if self.client.as_ref().is_some_and(|c| c.id == id) {
                    match w {
                        Wire::Packet(p) => self.on_client(p),
                        Wire::Interrupt => self.on_interrupt(),
                        Wire::Eof => self.release("connection closed"),
                    }
                }
            }
            Ev::Before {
                from_ns,
                g_ns,
                reply,
            } => self.on_before(from_ns, g_ns, reply),
            Ev::After { reply } => self.on_after(reply),
            Ev::Shutdown => return false,
        }
        self.publish();
        true
    }

    /// The earlier of R1's retry and the info read's timer.
    fn next_timer(&self) -> Option<Instant> {
        let info = self.track.as_ref().and_then(|t| t.info_at);
        match (self.retry_at, info) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Handle only the timers that expired at `now`: R1's retry reads the
    /// state for R1 (as before ADR-017); the info timer sends the info read
    /// and never calls `try_settle`, `settled` or `forward`.
    fn on_timers(&mut self, now: Instant) {
        if self.retry_at.is_some_and(|at| at <= now) {
            self.retry_at = None;
            self.try_settle();
        }
        let mut info = false;
        if let Some(t) = self.track.as_mut() {
            if t.info_at.is_some_and(|at| at <= now) {
                t.info_at = None;
                t.info_due = true;
                info = true;
            }
        }
        if info {
            self.try_info();
        }
    }

    /// The proxy stopped (ADR-017 D3: `phase = Ended`).
    fn ended(&mut self) {
        if let Some(t) = self.track.as_mut() {
            t.view.phase = StopPhase::Ended;
            t.view.halt = None;
            t.info_due = false;
            t.info_at = None;
        }
        self.publish();
    }

    fn publish(&mut self) {
        let Some(t) = self.track.as_mut() else { return };
        if t.publish() {
            let v = format!("{:?}", t.view);
            self.log("view", v.as_bytes());
        }
    }

    fn log(&mut self, dir: &str, p: &[u8]) {
        if let Some(f) = self.trace.as_mut() {
            let _ = writeln!(
                f,
                "{:10.6} {dir} {} [run_for={:?} stepping={} parked={} held={:?} halt={:?}]",
                self.t0.elapsed().as_secs_f64(),
                String::from_utf8_lossy(&p[..p.len().min(200)]).escape_debug(),
                self.run_for,
                self.stepping,
                self.parked,
                self.held,
                self.halt
            );
        }
    }

    fn send_renode(&mut self, p: &[u8], expect: Option<Expect>) {
        self.log("->renode", p);
        if !self.renode_ok {
            return;
        }
        if self.renode.write_all(&frame(p)).is_err() {
            self.renode_ok = false;
            if let Some(r) = self.engine.take() {
                let _ = r.send(Err("cannot write to Renode's GDB stub".into()));
            }
            return;
        }
        if let Some(e) = expect {
            self.expect.push_back(e);
        }
    }

    fn send_client(&mut self, p: &[u8]) {
        self.log("->gdb", p);
        let ok = match self.client.as_mut() {
            Some(c) => c.out.write_all(&frame(p)).is_ok(),
            None => true,
        };
        if !ok {
            self.release("write failed");
        }
    }

    /// Tell the debugger the CPU stopped (`reply`).
    fn tell_stop(&mut self, reply: &[u8]) {
        if let Some(c) = self.client.as_mut() {
            c.state = CState::Stopped;
            c.last_stop = reply.to_vec();
            c.told = true;
            c.question = false;
        }
        self.send_client(reply);
    }

    fn note(&mut self, what: &str) {
        if self.perturbed.is_none() {
            self.perturbed = Some(what.to_string());
        }
        let mut s = self.status.lock().unwrap_or_else(|e| e.into_inner());
        s.perturbations += 1;
        if s.first.is_none() {
            s.first = Some(what.to_string());
        }
    }

    fn on_before(&mut self, from_ns: u64, g_ns: u64, reply: SyncSender<Result<(), String>>) {
        self.log("engine", format!("before RUN_FOR to {g_ns} ns").as_bytes());
        if !self.renode_ok {
            let _ = reply.send(Err("Renode's GDB stub connection is closed".into()));
            return;
        }
        // ADR-017 D3. The first RUN_FOR: with no automatic continue due
        // (the negation of the condition under which `settled` queues it),
        // the CPU, in single-step mode since the stub's creation, parks at
        // its start having executed nothing: a reset halt.
        let auto_due = !(self.wait_for_first || self.client.is_some());
        let debugger = self.client.is_some();
        if let Some(t) = self.track.as_mut() {
            t.view.run_for = Some((from_ns, g_ns));
            if t.first_run_for {
                t.first_run_for = false;
                if auto_due {
                    t.view.phase = StopPhase::Running;
                } else {
                    t.begin(HaltReason::Reset, None, Some(from_ns), Some(false));
                    if !debugger {
                        t.view.phase = StopPhase::Waiting;
                    }
                }
            } else if t.wants_time() {
                // An end park, or a CPU asleep through the last RUN_FOR.
                t.info_due = true;
            }
        }
        self.gen += 1;
        self.run_for = Some(g_ns);
        self.parked = false;
        if self.halt == Halt::Requested {
            // R3: single-step mode while Renode is paused; the CPU parks at
            // the start of this RUN_FOR.
            self.engine = Some(reply);
            let cmd = format!("qRcmd,{}", hex_encode(HALT_COMMAND));
            self.send_renode(
                cmd.as_bytes(),
                Some(Expect::Rcmd(RcmdFor::Halt, Vec::new())),
            );
        } else {
            let _ = reply.send(Ok(()));
            self.try_settle();
        }
        self.try_info();
    }

    fn on_after(&mut self, reply: SyncSender<Result<Option<String>, String>>) {
        self.log("engine", b"after RUN_FOR");
        self.gen += 1;
        self.run_for = None;
        self.parked = false;
        self.retry_at = None;
        if let Some(t) = self.track.as_mut() {
            t.view.run_for = None;
            // An end park, or a CPU asleep through the RUN_FOR: either way
            // virtual time moved.
            if t.view.phase == StopPhase::Halted {
                if let Some(h) = t.view.halt.as_mut() {
                    h.t_ns = None;
                }
            }
        }
        let _ = reply.send(if self.renode_ok {
            Ok(self.perturbed.take())
        } else {
            Err("Renode's GDB stub connection is closed".into())
        });
    }

    fn on_accept(&mut self, s: TcpStream) {
        if self.client.is_some() {
            eprintln!("bb run: GDB: a second debugger connection was refused (one at a time)");
            let _ = s.shutdown(Shutdown::Both);
            return;
        }
        let Ok(r) = s.try_clone() else { return };
        let _ = s.set_nodelay(true);
        self.next_client += 1;
        let id = self.next_client;
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new()
            .name("bb-gdb-client".into())
            .spawn(move || read_packets(r, |w| tx.send(Ev::Client(id, w)).is_ok()));
        if spawned.is_err() {
            return;
        }
        self.log("accept", id.to_string().as_bytes());
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions += 1;
        self.client = Some(ClientConn {
            id,
            out: s,
            state: CState::Stopped,
            question: false,
            told: false,
            last_stop: b"S05".to_vec(),
            points: BTreeSet::new(),
        });
        self.wait_for_first = false;
        // The debugger takes the CPU: no automatic continue, and a running
        // CPU is halted at the next slice boundary.
        if self.held == Some(Resume::Continue { auto: true }) {
            self.held = None;
        }
        if !self.stepping && self.halt == Halt::None {
            self.halt = Halt::Requested;
        }
        // ADR-017 D3: the debugger now holds a CPU waiting at reset (the
        // same epoch).
        if let Some(t) = self.track.as_mut() {
            t.view.debugger = true;
            if t.view.phase == StopPhase::Waiting {
                t.view.phase = StopPhase::Halted;
            }
        }
    }

    fn on_client(&mut self, p: Vec<u8>) {
        self.log("gdb->", &p);
        if let Some(c) = self.client.as_mut() {
            let _ = c.out.write_all(b"+");
        }
        let id = self.client.as_ref().map(|c| c.id).unwrap_or(0);
        // ADR-017 D3: a read or write of r15 tells the stop view the PC.
        let regs = self
            .track
            .as_ref()
            .and_then(|t| reg_access(&p).map(|r| (r, t.view.halts)));
        let client_expect = |id| match regs {
            Some((r, epoch)) => Expect::ClientRegs(id, r, epoch),
            None => Expect::Client(id),
        };
        let class = classify(&p);
        match class {
            Class::Question => {
                let told = self
                    .client
                    .as_ref()
                    .is_some_and(|c| c.told && c.state == CState::Stopped);
                if told || self.parked {
                    let s = self
                        .client
                        .as_ref()
                        .map(|c| c.last_stop.clone())
                        .unwrap_or_default();
                    self.tell_stop(&s);
                } else {
                    // Answered once the CPU is parked (it may still run to
                    // its next slice boundary after an attach).
                    if let Some(c) = self.client.as_mut() {
                        c.question = true;
                    }
                    self.try_settle();
                }
            }
            Class::Continue | Class::Step => {
                let r = if class == Class::Step {
                    Resume::Step
                } else {
                    Resume::Continue { auto: false }
                };
                if let Some(c) = self.client.as_mut() {
                    c.state = CState::Running(r);
                }
                self.held = Some(r);
                self.try_settle();
            }
            Class::Detach => {
                self.send_client(b"OK");
                self.release("detach");
            }
            Class::Kill => self.release("kill"),
            Class::RefuseMonitor => {
                let msg = "bb: monitor commands are refused under bb run --gdb: they reach \
                           Renode's time control (ADR-008 D10)\n";
                self.send_client(format!("O{}", hex_encode(msg)).as_bytes());
                self.send_client(b"E01");
            }
            Class::Answer(a) => self.send_client(&a),
            Class::InsertPoint | Class::RemovePoint => {
                let insert = class == Class::InsertPoint;
                if insert {
                    self.note("a breakpoint or watchpoint insertion");
                }
                let spec = String::from_utf8_lossy(&p[1..]).into_owned();
                self.send_renode(&p, Some(Expect::Point(id, insert, spec)));
            }
            Class::ForwardPerturbing(what) => {
                self.note(what);
                self.send_renode(&p, Some(client_expect(id)));
            }
            Class::Forward if p.starts_with(b"qSupported") => {
                self.send_renode(&p, Some(Expect::Supported(id)))
            }
            Class::Forward => self.send_renode(&p, Some(client_expect(id))),
        }
    }

    fn on_interrupt(&mut self) {
        self.log("gdb->", b"^C");
        let running = self
            .client
            .as_ref()
            .is_some_and(|c| c.state == CState::Running(Resume::Continue { auto: false }));
        if !running {
            return;
        }
        if self.held.is_some() {
            // The CPU never left its park.
            self.held = None;
            self.tell_stop(b"S02");
            return;
        }
        if self.halt == Halt::None {
            self.halt = Halt::Requested;
        }
    }

    /// R4: remove the debugger's points and let the CPU run.
    fn release(&mut self, why: &str) {
        let Some(c) = self.client.take() else { return };
        self.log("release", why.as_bytes());
        if let Some(t) = self.track.as_mut() {
            t.view.debugger = false;
        }
        let _ = c.out.shutdown(Shutdown::Both);
        for spec in &c.points {
            let z = format!("z{spec}");
            self.send_renode(z.as_bytes(), Some(Expect::Drop));
        }
        self.held = None;
        if self.halt == Halt::Requested {
            self.halt = Halt::None;
        }
        if self.stepping {
            self.held = Some(Resume::Continue { auto: true });
            self.try_settle();
        }
    }

    fn on_renode(&mut self, p: Vec<u8>) {
        self.log("renode->", &p);
        if self.renode_ok {
            let _ = self.renode.write_all(b"+");
        }
        if is_stop(&p) {
            self.on_stop(p);
            return;
        }
        let Some(front) = self.expect.front_mut() else {
            return; // unexpected; dropped
        };
        if let Expect::Rcmd(_, out) = front {
            let p = unrle(&p);
            if p.first() == Some(&b'O') && p != b"OK" {
                out.extend(hex_decode(&p[1..]));
                return;
            }
        }
        let e = self.expect.pop_front().expect("front");
        match e {
            Expect::Client(id) => {
                if self.client.as_ref().is_some_and(|c| c.id == id) {
                    self.send_client(&p);
                }
            }
            Expect::ClientRegs(id, r, epoch) => {
                if self.client.as_ref().is_some_and(|c| c.id == id) {
                    self.send_client(&p);
                }
                if let Some(h) = self.track.as_mut().and_then(|t| t.halted_in(epoch)) {
                    match r {
                        RegRead::G => h.pc = parse_pc_g(&p).or(h.pc),
                        RegRead::Pc => h.pc = parse_pc_p(&p).or(h.pc),
                        RegRead::WritePc(v) if p == b"OK" => h.pc = v,
                        RegRead::WritePc(_) => {}
                    }
                }
            }
            Expect::Supported(id) => {
                if self.client.as_ref().is_some_and(|c| c.id == id) {
                    let reply = supported_reply(&p);
                    self.send_client(&reply);
                }
            }
            Expect::Point(id, insert, spec) => {
                if let Some(c) = self.client.as_mut().filter(|c| c.id == id) {
                    if p == b"OK" {
                        if insert {
                            c.points.insert(spec);
                        } else {
                            c.points.remove(&spec);
                        }
                    }
                    self.send_client(&p);
                } else if insert && p == b"OK" {
                    // Its debugger left before the reply: R4 removes it.
                    let z = format!("z{spec}");
                    self.send_renode(z.as_bytes(), Some(Expect::Drop));
                }
            }
            Expect::Drop => {}
            Expect::StepDone(id) => {
                // ADR-017 D3: a new epoch; the parks arrived before this
                // reply (measured), so the info read is sent at once.
                if let Some(t) = self.track.as_mut() {
                    t.step_in_flight = false;
                    t.begin(HaltReason::Step, None, None, None);
                    t.info_due = true;
                }
                // Renode's `Step` has returned: the instruction executed.
                let stepping_client = self
                    .client
                    .as_ref()
                    .is_some_and(|c| c.id == id && c.state == CState::Running(Resume::Step));
                if stepping_client {
                    self.tell_stop(b"S05");
                }
                self.try_settle();
                self.try_info();
            }
            Expect::Rcmd(RcmdFor::Halt, _) => {
                self.halt = Halt::Applied;
                self.stepping = true;
                if let Some(r) = self.engine.take() {
                    let _ = r.send(if p == b"OK" {
                        Ok(())
                    } else {
                        Err(format!("GDB halt: {}", String::from_utf8_lossy(&p)))
                    });
                }
                self.try_settle();
            }
            Expect::Rcmd(RcmdFor::State(gen), out) => {
                self.checking = false;
                let st = parse_state(&out);
                self.log(
                    "cpu-state",
                    format!("{st:?} (gen {gen}, now {})", self.gen).as_bytes(),
                );
                if gen != self.gen {
                    self.try_settle();
                    return;
                }
                let (Some(st), Some(g)) = (st, self.run_for) else {
                    if st.is_none() {
                        eprintln!(
                            "bb run: GDB: unexpected CPU state reply {:?}",
                            String::from_utf8_lossy(&out)
                        );
                    }
                    return;
                };
                if may_resume(st, g) {
                    self.settled(st);
                } else if st.active && st.t_ns >= g {
                    // An end park: the CPU parks again at the start of the
                    // next RUN_FOR (`on_before` reads again).
                } else {
                    // Not started yet, or asleep in WFI: read again soon.
                    self.retry_at = Some(Instant::now() + RETRY);
                }
            }
            Expect::Rcmd(RcmdFor::Info { gen, epoch }, out) => self.on_info(gen, epoch, &out),
        }
    }

    /// ADR-017 D3: the info read's reply. It sets the epoch's time only
    /// under R1's own park predicate, and never calls `settled`, `forward`
    /// or `try_settle`.
    fn on_info(&mut self, gen: u64, epoch: u64, out: &[u8]) {
        let st = parse_state(out);
        self.log(
            "cpu-info",
            format!("{st:?} (gen {gen}, now {}, epoch {epoch})", self.gen).as_bytes(),
        );
        let (now_gen, g) = (self.gen, self.run_for);
        let Some(t) = self.track.as_mut() else { return };
        t.info_in_flight = false;
        let current = match (st, g) {
            (Some(st), Some(g)) if gen == now_gen => t.halted_in(epoch).map(|h| (h, st, g)),
            _ => None,
        };
        let Some((h, st, g)) = current else {
            // Dropped: another RUN_FOR, another epoch, not halted, or no
            // parse. Read again later if this epoch still lacks its time.
            if t.wants_time() {
                t.info_at = Some(Instant::now() + RETRY);
            }
            return;
        };
        h.asleep = Some(st.halted);
        if may_resume(st, g) {
            // Parked inside the running RUN_FOR before its end.
            h.t_ns = Some(st.t_ns);
        } else if st.active && !st.halted && st.t_ns >= g {
            // An end park: the next RUN_FOR's `on_before` reads again.
        } else {
            // Asleep in WFI (the board runs until the CPU wakes), or the
            // RUN_FOR has not started: read again in 2 ms.
            t.info_at = Some(Instant::now() + RETRY);
        }
    }

    /// The CPU is parked in the open RUN_FOR (R1's read `st`): answer `?`,
    /// finish a halt, forward the held resume.
    fn settled(&mut self, st: CpuState) {
        self.parked = true;
        if self.halt == Halt::Applied {
            self.halt = Halt::None;
            let ctrl_c = self
                .client
                .as_ref()
                .is_some_and(|c| c.state == CState::Running(Resume::Continue { auto: false }));
            // ADR-017 D3: the halt R3 applied begins an epoch.
            if let Some(t) = self.track.as_mut() {
                let reason = if ctrl_c {
                    HaltReason::Interrupt
                } else {
                    HaltReason::Attach
                };
                t.begin(reason, None, Some(st.t_ns), Some(false));
            }
            if ctrl_c {
                self.tell_stop(b"S02");
            }
        }
        // ADR-017 D3, the fallback: a stopped debugger holds a parked CPU
        // that no epoch describes.
        let stopped = self
            .client
            .as_ref()
            .is_some_and(|c| c.state == CState::Stopped);
        if let Some(t) = self.track.as_mut() {
            let shown = matches!(t.view.phase, StopPhase::Halted | StopPhase::Waiting);
            if stopped && !shown {
                let reason = if t.resumed {
                    HaltReason::Attach
                } else {
                    HaltReason::Reset
                };
                t.begin(reason, None, Some(st.t_ns), Some(false));
            }
        }
        if self.client.as_ref().is_some_and(|c| c.question) {
            let s = self
                .client
                .as_ref()
                .map(|c| c.last_stop.clone())
                .unwrap_or_default();
            self.tell_stop(&s);
        }
        if self.client.is_none() && !self.wait_for_first && self.held.is_none() {
            self.held = Some(Resume::Continue { auto: true });
        }
        if let Some(r) = self.held.take() {
            self.forward(r);
        }
    }

    fn on_stop(&mut self, p: Vec<u8>) {
        match p[0] {
            b'T' => {
                // ADR-017 D3: a new epoch; the info read waits for the
                // park's S05 (at most 50 ms).
                if let Some(t) = self.track.as_mut() {
                    let text = String::from_utf8_lossy(&p).into_owned();
                    t.begin(parse_halt_reason(&p), Some(text), None, None);
                    t.info_due = true;
                    t.info_at = Some(Instant::now() + INFO_AFTER_T);
                }
                // A breakpoint or watchpoint: the CPU is in single-step mode
                // and parks next.
                self.stepping = true;
                self.parked = false;
                self.note("a breakpoint or watchpoint stop");
                if self.halt == Halt::Requested {
                    self.halt = Halt::None;
                }
                let running = self
                    .client
                    .as_ref()
                    .is_some_and(|c| c.state == CState::Running(Resume::Continue { auto: false }));
                if running {
                    self.tell_stop(&p);
                }
                self.try_settle();
            }
            b'S' => {
                // A park (S05) is only a hint to read the CPU's state; a
                // pause (S02) never comes from a debugger request.
                self.try_settle();
                self.try_info();
            }
            _ => {
                // W/X: the target ended (Renode sends these only on an abort).
                let running = self
                    .client
                    .as_ref()
                    .is_some_and(|c| c.state != CState::Stopped);
                if running {
                    self.send_client(&p);
                }
            }
        }
    }

    /// Something waits for the CPU to be parked: a held resume, a `?`, a
    /// halt (or, with no debugger, the automatic continue).
    fn waiting(&self) -> bool {
        self.held.is_some()
            || self.halt == Halt::Applied
            || self.client.as_ref().is_some_and(|c| c.question)
            || (self.client.is_none() && !self.wait_for_first)
    }

    /// R1: read the CPU's state if something waits for a park.
    fn try_settle(&mut self) {
        if !self.waiting()
            || self.checking
            || self.run_for.is_none()
            || !self.stepping
            || !self.renode_ok
        {
            return;
        }
        self.checking = true;
        self.retry_at = None;
        let cmd = format!("qRcmd,{}", hex_encode(STATE_QUERY));
        let gen = self.gen;
        self.send_renode(
            cmd.as_bytes(),
            Some(Expect::Rcmd(RcmdFor::State(gen), Vec::new())),
        );
    }

    /// ADR-017 D3: send the info read if it is due and may be sent: Renode's
    /// connection is up, a `RUN_FOR` is open, the CPU is halted in an epoch
    /// whose time only this read finds and is still unknown, no step is in
    /// flight (Renode's `Step` blocks the stub's receive thread) and no
    /// info read is. Otherwise it stays due for the next trigger (an `S05`,
    /// its timer, the next `RUN_FOR`). It is R1's monitor command, so
    /// Renode sees nothing it does not see in every `--gdb` run.
    fn try_info(&mut self) {
        let (renode_ok, run_for, gen) = (self.renode_ok, self.run_for, self.gen);
        let Some(t) = self.track.as_mut() else { return };
        if !t.info_due || t.info_in_flight || t.step_in_flight || !renode_ok || run_for.is_none() {
            return;
        }
        if !t.wants_time() {
            // Halted with its time known, or not an epoch the info read
            // serves: nothing to read.
            if t.view.phase == StopPhase::Halted {
                t.info_due = false;
            }
            return;
        }
        let epoch = t.view.halts;
        t.info_due = false;
        t.info_in_flight = true;
        t.info_at = None;
        let cmd = format!("qRcmd,{}", hex_encode(STATE_QUERY));
        self.send_renode(
            cmd.as_bytes(),
            Some(Expect::Rcmd(RcmdFor::Info { gen, epoch }, Vec::new())),
        );
    }

    fn forward(&mut self, r: Resume) {
        self.parked = false;
        // ADR-017 D3: the halt ends.
        if let Some(t) = self.track.as_mut() {
            t.view.halt = None;
            t.view.phase = match r {
                Resume::Continue { .. } => StopPhase::Running,
                Resume::Step => StopPhase::Stepping,
            };
            t.resumed = true;
            t.info_due = false;
            t.info_at = None;
            if r == Resume::Step {
                t.step_in_flight = true;
            }
        }
        match r {
            Resume::Continue { .. } => {
                self.stepping = false;
                self.send_renode(b"c", None);
            }
            Resume::Step => {
                self.note("a single-step");
                self.stepping = true;
                let id = self.client.as_ref().map(|c| c.id).unwrap_or(0);
                self.send_renode(b"s", None);
                self.send_renode(PING, Some(Expect::StepDone(id)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_round_trips() {
        assert_eq!(frame(b"OK"), b"$OK#9a".to_vec());
        let mut p = Parser::default();
        let mut w = p.feed(b"+$qSupported:multiprocess+#c6$?#3");
        w.extend(p.feed(b"f\x03-$c#63"));
        assert_eq!(
            w,
            vec![
                Wire::Packet(b"qSupported:multiprocess+".to_vec()),
                Wire::Packet(b"?".to_vec()),
                Wire::Interrupt,
                Wire::Packet(b"c".to_vec()),
            ]
        );
    }

    #[test]
    fn rle_and_hex() {
        assert_eq!(unrle(b"0* "), b"0000".to_vec());
        assert_eq!(hex_decode(b"35300d0a"), b"50\r\n".to_vec());
        assert_eq!(hex_encode("ab"), "6162");
    }

    #[test]
    fn packets_are_classified() {
        assert_eq!(classify(b"?"), Class::Question);
        assert_eq!(classify(b"c"), Class::Continue);
        assert_eq!(classify(b"s"), Class::Step);
        assert_eq!(classify(b"D"), Class::Detach);
        assert_eq!(classify(b"D;1"), Class::Detach);
        assert_eq!(classify(b"k"), Class::Kill);
        assert_eq!(classify(b"qRcmd,7374617274"), Class::RefuseMonitor);
        for refused in [
            "bc", "bs", "vRun;", "c8000094", "s8000094", "C05", "S05", "R00", "!",
        ] {
            assert_eq!(
                classify(refused.as_bytes()),
                Class::Answer(Vec::new()),
                "{refused}"
            );
        }
        assert_eq!(
            classify(b"vCont?"),
            Class::Answer(b"vCont;c;C;s;S".to_vec())
        );
        assert_eq!(classify(b"vCont;c"), Class::Continue);
        assert_eq!(classify(b"vCont;c:1"), Class::Continue);
        assert_eq!(classify(b"vCont;s:1;c"), Class::Step);
        assert_eq!(classify(b"vCont;S05:1"), Class::Step);
        assert_eq!(classify(b"vCont;t"), Class::Answer(b"E01".to_vec()));
        assert_eq!(classify(b"qSupported:swbreak+"), Class::Forward);
        assert_eq!(classify(b"qSymbol::"), Class::Forward);
        assert_eq!(classify(b"Z0,8000094,2"), Class::InsertPoint);
        assert_eq!(classify(b"z0,8000094,2"), Class::RemovePoint);
        assert!(matches!(
            classify(b"M20000000,4:00000000"),
            Class::ForwardPerturbing(_)
        ));
        assert!(matches!(
            classify(b"P0=00000000"),
            Class::ForwardPerturbing(_)
        ));
        assert_eq!(classify(b"m20000000,10"), Class::Forward);
        assert_eq!(classify(b"m8000094,4"), Class::Forward);
        assert!(matches!(
            classify(b"m40010800,10"),
            Class::ForwardPerturbing(_)
        ));
        assert!(matches!(
            classify(b"me000e010,4"),
            Class::ForwardPerturbing(_)
        ));
        assert!(matches!(
            classify(b"m3ffffffc,8"),
            Class::ForwardPerturbing(_)
        ));
        assert_eq!(classify(b"g"), Class::Forward);
        assert_eq!(classify(b"p f"), Class::Forward);
    }

    #[test]
    fn supported_reply_offers_vcont_steps() {
        let r = supported_reply(
            b"PacketSize=1024;qXfer:features:read+;swbreak+;hwbreak+;ReverseStep+;ReverseContinue+",
        );
        assert_eq!(
            String::from_utf8(r).unwrap(),
            "PacketSize=1024;qXfer:features:read+;swbreak+;hwbreak+;vContSupported+"
        );
    }

    #[test]
    fn stop_replies_are_recognised() {
        for s in ["S05", "T05swbreak:;", "W00", "X06"] {
            assert!(is_stop(s.as_bytes()), "{s}");
        }
        for r in ["OK", "QC1", "E01", "", "l<?xml", "00ff", "PacketSize=400"] {
            assert!(!is_stop(r.as_bytes()), "{r}");
        }
    }

    /// Amendment 8: the run starts only once the hook gave the stub to the
    /// proxy's own connection; a connection that got it first, a refusal of
    /// the proxy or a hook error fails the run; refused strangers are
    /// reported.
    #[test]
    fn stub_goes_to_the_proxy_only() {
        let me = "127.0.0.1:40550";
        assert_eq!(stub_verdict("", me), Verdict::Pending);
        assert_eq!(stub_verdict("ready 45991\n", me), Verdict::Pending);
        assert_eq!(
            stub_verdict("ready 45991\nrefused 127.0.0.1:40542\n", me),
            Verdict::Pending
        );
        assert_eq!(
            stub_verdict(
                "ready 45991\nrefused 127.0.0.1:40542\nrefused 10.0.0.7:5000\nstub 127.0.0.1:40550\n",
                me
            ),
            Verdict::Ours(vec!["127.0.0.1:40542".into(), "10.0.0.7:5000".into()])
        );
        assert_eq!(
            stub_verdict("ready 45991\nstub 127.0.0.1:40550\n", me),
            Verdict::Ours(vec![])
        );
        for bad in [
            "ready 45991\nstub 127.0.0.1:40542\n",
            "ready 45991\nrefused 127.0.0.1:40550\n",
            "ready 45991\nerror Could not start\n",
            "ready 45991\ngarbage\n",
        ] {
            assert!(
                matches!(stub_verdict(bad, me), Verdict::Failed(_)),
                "{bad:?}"
            );
        }
        // The hook's log words are the ones this parser knows.
        for w in ["\"ready ", "\"stub ", "\"refused ", "\"error "] {
            assert!(GDB_STUB_PY.contains(w), "{w}");
        }
    }

    /// Amendment 13: the internal port is the one the hook's listener bound
    /// (port 0) and logged; a listener that did not start fails the run at
    /// once instead of at the startup timeout.
    #[test]
    fn stub_port_from_the_log() {
        // The session script's call passes exactly the script's parameters.
        let call = stub_call("/w/gdb_stub.py", "/w/gdb-proxy", "/w/gdb-stub.log", 120000);
        let args = |s: &str, open: &str| {
            let a = &s[s.find(open).unwrap() + open.len()..];
            a[..a.find(')').unwrap()].split(", ").count()
        };
        assert_eq!(
            args(&call, "bb_gdb_stub("),
            args(GDB_STUB_PY, "def bb_gdb_stub(")
        );
        assert!(call.ends_with(
            "bb_gdb_stub(monitor.Machine, '/w/gdb-proxy', '/w/gdb-stub.log', 120000)\"\n"
        ));
        assert_eq!(stub_ready(""), Ok(None));
        assert_eq!(stub_ready("ready 45991\n"), Ok(Some(45991)));
        assert_eq!(
            stub_ready("refused 127.0.0.1:40542\nready 45991\n"),
            Ok(Some(45991))
        );
        for bad in [
            "error listener: Unable to create '0.0.0.0:0' socket\n",
            "ready 0\n",
            "ready x\n",
            "ready\n",
            "ready 70000\n",
        ] {
            assert!(stub_ready(bad).is_err(), "{bad:?}");
        }
        // The script binds port 0, logs the port it got, and logs a listener
        // that did not start; bb passes it no port.
        for w in [
            "terminal.Start(0)",
            "terminal.Port",
            "\"error listener: ",
            "\"error script: ",
        ] {
            assert!(GDB_STUB_PY.contains(w), "{w}");
        }
        assert!(GDB_STUB_PY.contains("def bb_gdb_stub(machine, proxy_file, log_file, wait_ms):"));
    }

    /// R1: a resume reaches Renode only with the time source running, the
    /// CPU awake and its time before the RUN_FOR's end.
    #[test]
    fn resume_barrier() {
        let st = parse_state(b"139875 True False\r\r\n").unwrap();
        assert_eq!(
            st,
            CpuState {
                t_ns: 139_875,
                active: true,
                halted: false
            }
        );
        assert!(may_resume(st, 140_000));
        assert!(!may_resume(st, 139_875), "an end park");
        let idle = parse_state(b"140000 False False").unwrap();
        assert!(!may_resume(idle, 150_000), "RUN_FOR not running yet");
        let wfi = parse_state(b"140000 True True").unwrap();
        assert!(!may_resume(wfi, 150_000), "asleep in WFI");
        assert!(parse_state(b"Traceback").is_none());
    }

    // ---- ADR-017 D3: the stop view ------------------------------------

    /// The `T` stop reasons, and `Other` for a packet this build cannot
    /// parse.
    #[test]
    fn halt_reasons() {
        assert_eq!(
            parse_halt_reason(b"T05swbreak:;"),
            HaltReason::Breakpoint { hw: false }
        );
        assert_eq!(
            parse_halt_reason(b"T05hwbreak:;"),
            HaltReason::Breakpoint { hw: true }
        );
        assert_eq!(
            parse_halt_reason(b"T05watch:20000000;"),
            HaltReason::Watchpoint {
                kind: WatchKind::Write,
                addr: 0x2000_0000
            }
        );
        assert_eq!(
            parse_halt_reason(b"T05thread:01;rwatch:2000a4f0;"),
            HaltReason::Watchpoint {
                kind: WatchKind::Read,
                addr: 0x2000_a4f0
            }
        );
        assert_eq!(
            parse_halt_reason(b"T05awatch:40010810;"),
            HaltReason::Watchpoint {
                kind: WatchKind::Access,
                addr: 0x4001_0810
            }
        );
        for other in [
            &b"T05"[..],
            b"T05thread:01;",
            b"T05watch:;",
            b"T05watch:zz;",
            b"T05watch:+20;",
            b"T05swbreak",
            b"TX5swbreak:;",
            b"T",
            b"S05",
        ] {
            assert_eq!(
                parse_halt_reason(other),
                HaltReason::Other,
                "{}",
                String::from_utf8_lossy(other)
            );
        }
    }

    /// GDB's run-length encoding of a reply (`x*n`), for the tests: runs of
    /// 4 to 97 copies, avoiding the counts that would encode as `#` or `$`.
    fn rle(s: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < s.len() {
            let mut n = 1;
            while i + n < s.len() && s[i + n] == s[i] && n < 97 {
                n += 1;
            }
            let n = if n == 7 || n == 8 { 6 } else { n };
            out.push(s[i]);
            if n >= 4 {
                out.push(b'*');
                out.push(29 + (n - 1) as u8);
            } else {
                out.extend(std::iter::repeat_n(s[i], n - 1));
            }
            i += n;
        }
        out
    }

    /// The PC of the spike trace's real `g` reply, of the same reply
    /// run-length encoded, of `pf` replies, and of writes; none of an error
    /// or an unavailable value.
    #[test]
    fn pc_from_register_packets() {
        let g = b"00000000000000002000000000000140000000000000000000000000000000000000000000000000000000000000000000000000d84f0020f9ffffff94000008";
        assert_eq!(parse_pc_g(g), Some(0x0800_0094));
        let packed = rle(g);
        assert!(packed.len() < g.len() && packed.contains(&b'*'));
        assert_eq!(unrle(&packed), g.to_vec());
        assert_eq!(parse_pc_g(&packed), Some(0x0800_0094));
        assert_eq!(parse_pc_g(b"E01"), None);
        assert_eq!(parse_pc_g(&g[..120]), None);
        let mut x = g.to_vec();
        x[120..128].copy_from_slice(b"xxxxxxxx");
        assert_eq!(parse_pc_g(&x), None);
        assert_eq!(parse_pc_p(b"94000008"), Some(0x0800_0094));
        assert_eq!(parse_pc_p(b"b4370000"), Some(0x37b4));
        assert_eq!(parse_pc_p(b"E01"), None);
        assert_eq!(parse_pc_p(b"xxxxxxxx"), None);
        assert_eq!(parse_pc_write(b"Pf=98000008"), Some(0x0800_0098));
        assert_eq!(parse_pc_write(b"P0f=98000008"), Some(0x0800_0098));
        assert_eq!(parse_pc_write(b"P1f=98000008"), None);
        assert_eq!(parse_pc_write(b"Pf=9800"), None);
        let mut gw = b"G".to_vec();
        gw.extend_from_slice(g);
        assert_eq!(parse_pc_write(&gw), Some(0x0800_0094));
        assert_eq!(parse_pc_write(b"G0000"), None);
        assert_eq!(reg_access(b"g"), Some(RegRead::G));
        assert_eq!(reg_access(b"pf"), Some(RegRead::Pc));
        assert_eq!(reg_access(b"p1f"), None);
        assert_eq!(reg_access(b"p19"), None);
        assert_eq!(
            reg_access(b"Pf=a0000008"),
            Some(RegRead::WritePc(Some(0x0800_00a0)))
        );
        assert_eq!(reg_access(b"Pf=zz"), Some(RegRead::WritePc(None)));
        assert_eq!(reg_access(b"P0=00000000"), None);
        assert_eq!(reg_access(&gw), Some(RegRead::WritePc(Some(0x0800_0094))));
        assert_eq!(reg_access(b"m8000094,4"), None);
        assert_eq!(reg_access(b"qC"), None);
    }

    /// The brain's trace log, in memory.
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl Write for Log {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A connected loopback pair: the near end for the brain, the far end
    /// read and discarded by a thread, so that the brain's writes never
    /// block (the fake stub and the fake debugger).
    fn pair() -> (TcpStream, JoinHandle<()>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let near = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (mut far, _) = l.accept().unwrap();
        let drain = std::thread::spawn(move || {
            let mut b = [0u8; 4096];
            while matches!(far.read(&mut b), Ok(n) if n > 0) {}
        });
        (near, drain)
    }

    /// One trace line: its direction or event and its packet (as the log
    /// writes it: escaped, at most 200 bytes). The wall time and the state
    /// suffix are optional.
    fn trace_line(line: &str) -> (&str, &str) {
        let mut rest = line.trim_start();
        if let Some((first, r)) = rest.split_once(' ') {
            if first.parse::<f64>().is_ok() {
                rest = r;
            }
        }
        if let Some(i) = rest.rfind(" [run_for=") {
            rest = &rest[..i];
        }
        rest.split_once(' ').unwrap_or((rest, ""))
    }

    /// The inverse of `str::escape_debug` (as `Brain::log` writes packets).
    fn unescape(s: &str) -> Vec<u8> {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match it.next().expect("escape") {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '0' => out.push('\0'),
                'u' => {
                    assert_eq!(it.next(), Some('{'));
                    let hex: String = it.by_ref().take_while(|c| *c != '}').collect();
                    let v = u32::from_str_radix(&hex, 16).expect("hex");
                    out.push(char::from_u32(v).expect("char"));
                }
                other => out.push(other),
            }
        }
        out.into_bytes()
    }

    /// The state query's text as Renode answers it (`O<hex>`, then `OK`).
    fn rcmd_output(text: &str) -> Vec<u8> {
        let hex: String = format!("{text}\r\r\n")
            .bytes()
            .map(|b| format!("{b:02X}"))
            .collect();
        format!("O{hex}").into_bytes()
    }

    /// A brain driven synchronously through `Brain::handle`, with a fake
    /// stub: every packet it sends is in its own trace log (read back
    /// here), and Renode's replies are fed by the test.
    struct Harness {
        brain: Brain,
        _rx: Receiver<Ev>,
        log: Log,
        view: Option<SharedStopView>,
        /// Every published view, in order.
        views: Vec<StopView>,
        drains: Vec<JoinHandle<()>>,
        client: u64,
        last_to: u64,
        /// Replies for the info reads of a trace replay, in order.
        infos: VecDeque<String>,
        /// Info replies delivered.
        info_replies: usize,
    }

    impl Harness {
        fn new(inspect: bool, wait: bool) -> Harness {
            let (renode, drain) = pair();
            let (tx, rx) = mpsc::channel();
            let log = Log::default();
            let view = inspect.then(SharedStopView::default);
            let brain = Brain::new(
                renode,
                tx,
                wait,
                Arc::default(),
                Some(Box::new(log.clone())),
                view.clone(),
            );
            Harness {
                brain,
                _rx: rx,
                log,
                view,
                views: Vec::new(),
                drains: vec![drain],
                client: 0,
                last_to: 0,
                infos: VecDeque::new(),
                info_replies: 0,
            }
        }

        fn record(&mut self) {
            if let Some(v) = &self.view {
                let v = v.lock().unwrap().clone();
                if self.views.last().map(|l| l.seq) != Some(v.seq) {
                    self.views.push(v);
                }
            }
        }

        fn ev(&mut self, ev: Ev) {
            assert!(self.brain.handle(ev));
            self.record();
        }

        fn before(&mut self, from: u64, to: u64) {
            let (reply, _rx) = mpsc::sync_channel(1);
            self.ev(Ev::Before {
                from_ns: from,
                g_ns: to,
                reply,
            });
            self.last_to = to;
        }

        fn after(&mut self) {
            let (reply, _rx) = mpsc::sync_channel(1);
            self.ev(Ev::After { reply });
        }

        fn accept(&mut self) {
            let (s, drain) = pair();
            self.drains.push(drain);
            self.ev(Ev::Accept(s));
            self.client = self.brain.next_client;
        }

        fn gdb(&mut self, p: &[u8]) {
            let id = self.client;
            self.ev(Ev::Client(id, Wire::Packet(p.to_vec())));
        }

        fn renode(&mut self, p: &[u8]) {
            self.ev(Ev::Renode(Wire::Packet(p.to_vec())));
        }

        /// The kind of the oldest request Renode has not answered.
        fn front(&self) -> &'static str {
            match self.brain.expect.front() {
                None => "none",
                Some(Expect::Rcmd(RcmdFor::Info { .. }, _)) => "info",
                Some(Expect::Rcmd(RcmdFor::State(_), _)) => "state",
                Some(Expect::Rcmd(RcmdFor::Halt, _)) => "halt",
                Some(Expect::StepDone(_)) => "step",
                Some(Expect::ClientRegs(..)) => "regs",
                Some(_) => "client",
            }
        }

        /// Answer the oldest request, a monitor command of kind `kind`,
        /// with `text`.
        fn rcmd(&mut self, kind: &str, text: &str) {
            assert_eq!(self.front(), kind, "answering {text:?}");
            if kind == "info" {
                self.info_replies += 1;
            }
            self.renode(&rcmd_output(text));
            self.renode(b"OK");
        }

        /// Fire the timers as if `after` had passed.
        fn timers(&mut self, after: Duration) {
            self.brain.on_timers(Instant::now() + after);
            self.brain.publish();
            self.record();
        }

        /// Answer every info read at the front with the replay's next
        /// reply (Renode answers in request order).
        fn answer_infos(&mut self) {
            while self.front() == "info" {
                let text = self
                    .infos
                    .pop_front()
                    .expect("an info read the test did not expect");
                self.rcmd("info", &text);
            }
        }

        /// Replay a trace's debugger, Renode and engine lines.
        fn replay(&mut self, text: &str) {
            for line in text.lines() {
                if let Some(c) = line.strip_prefix('#') {
                    if let Some((_, n)) = c.split_once("ends at ") {
                        self.last_to = n.trim_end_matches(" ns.").parse().unwrap();
                    }
                    continue;
                }
                let (dir, payload) = trace_line(line);
                match dir {
                    "engine" if payload == "after RUN_FOR" => self.after(),
                    "engine" => {
                        let to = payload
                            .strip_prefix("before RUN_FOR to ")
                            .and_then(|s| s.strip_suffix(" ns"))
                            .and_then(|s| s.parse().ok())
                            .unwrap_or_else(|| panic!("engine line {line:?}"));
                        let from = self.last_to;
                        self.before(from, to);
                    }
                    "accept" => self.accept(),
                    "gdb->" if payload == "^C" => {
                        let id = self.client;
                        self.ev(Ev::Client(id, Wire::Interrupt));
                    }
                    "gdb->" => self.gdb(&unescape(payload)),
                    "renode->" => {
                        let p = unescape(payload);
                        if !is_stop(&p) {
                            self.answer_infos();
                        }
                        self.renode(&p);
                    }
                    "renode" => {
                        assert_eq!(payload, "EOF");
                        self.ev(Ev::Renode(Wire::Eof));
                    }
                    // The brain's own sends and notes.
                    _ => {}
                }
                self.answer_infos();
            }
        }

        /// The brain's log so far, as `(dir, packet)`.
        fn sent(&self, dir: &str) -> Vec<String> {
            let log = String::from_utf8(self.log.0.lock().unwrap().clone()).unwrap();
            log.lines()
                .map(trace_line)
                .filter(|(d, _)| *d == dir)
                .map(|(_, p)| p.to_string())
                .collect()
        }

        /// Info reads sent so far (answered or still in flight).
        fn info_reads(&self) -> usize {
            self.info_replies
                + self
                    .brain
                    .expect
                    .iter()
                    .filter(|e| matches!(e, Expect::Rcmd(RcmdFor::Info { .. }, _)))
                    .count()
        }

        fn shown(&self) -> Vec<String> {
            self.views.iter().map(show).collect()
        }

        fn last(&self) -> StopView {
            self.views.last().cloned().unwrap_or_default()
        }

        fn finish(self) {
            let _ = self.brain.renode.shutdown(Shutdown::Both);
            if let Some(c) = &self.brain.client {
                let _ = c.out.shutdown(Shutdown::Both);
            }
            drop(self.brain);
            for d in self.drains {
                d.join().unwrap();
            }
        }
    }

    /// One line per view, for the expected lists.
    fn show(v: &StopView) -> String {
        let opt = |o: Option<String>| o.unwrap_or_else(|| "-".into());
        let run_for = opt(v.run_for.map(|(a, b)| format!("({a},{b}]")));
        let halt = opt(v.halt.as_ref().map(|h| {
            format!(
                " #{} {:?}{} t={} asleep={} pc={}",
                h.epoch,
                h.reason,
                h.stop.as_ref().map_or(String::new(), |s| format!(" {s}")),
                opt(h.t_ns.map(|t| t.to_string())),
                opt(h.asleep.map(|a| a.to_string())),
                opt(h.pc.map(|p| format!("{p:#x}"))),
            )
        }));
        format!(
            "{:?} dbg={} run_for={run_for} halts={}{}",
            v.phase,
            u8::from(v.debugger),
            v.halts,
            if v.halt.is_some() {
                halt
            } else {
                String::new()
            }
        )
    }

    /// The state query (R1's, and the info read's) as the log writes it.
    fn state_query_logged() -> String {
        let cmd = format!("qRcmd,{}", hex_encode(STATE_QUERY));
        String::from_utf8_lossy(&cmd.as_bytes()[..cmd.len().min(200)])
            .escape_debug()
            .to_string()
    }

    /// `got` is `want` with `extra` state queries inserted (the info reads).
    fn with_extra_queries(got: &[String], want: &[String], extra: usize) {
        let q = state_query_logged();
        let (mut j, mut n) = (0, 0);
        for (i, g) in got.iter().enumerate() {
            if j < want.len() && *g == want[j] {
                j += 1;
            } else if *g == q {
                n += 1;
            } else {
                panic!("sent {i}: {g:?}, the trace has {:?}", want.get(j));
            }
        }
        assert_eq!(
            j,
            want.len(),
            "the trace's packet {:?} was not sent",
            want.get(j)
        );
        assert_eq!(n, extra, "info reads");
    }

    const SPIKE_TRACE: &str = include_str!("../tests/fixtures/gdb/spike-bp.trace");
    const E1_TRACE: &str = include_str!("../tests/fixtures/gdb/e1-bp.trace");

    /// Replay a trace with and without `inspect`: with it, the debugger's
    /// transcript and Renode's packets are the trace's, plus exactly
    /// `infos.len()` info reads; without it, exactly the trace's, and no
    /// view. Returns the published views.
    fn replay_both(trace: &str, infos: &[&str]) -> Vec<String> {
        let want = |dir: &str| -> Vec<String> {
            trace
                .lines()
                .filter(|l| !l.starts_with('#'))
                .map(trace_line)
                .filter(|(d, _)| *d == dir)
                .map(|(_, p)| p.to_string())
                .collect()
        };
        let mut off = Harness::new(false, true);
        off.replay(trace);
        assert_eq!(off.sent("->gdb"), want("->gdb"));
        assert_eq!(off.sent("->renode"), want("->renode"));
        assert!(off.view.is_none() && off.views.is_empty());
        assert_eq!(off.info_reads(), 0);
        assert!(off.sent("view").is_empty() && off.sent("cpu-info").is_empty());
        off.finish();

        let mut on = Harness::new(true, true);
        on.infos = infos.iter().map(|s| s.to_string()).collect();
        on.replay(trace);
        assert!(on.infos.is_empty(), "info replies left: {:?}", on.infos);
        assert_eq!(on.info_reads(), infos.len());
        assert_eq!(on.sent("->gdb"), want("->gdb"), "GDB's transcript");
        with_extra_queries(&on.sent("->renode"), &want("->renode"), infos.len());
        // `seq` counts the publications.
        for (k, v) in on.views.iter().enumerate() {
            assert_eq!(v.seq, k as u64 + 1);
        }
        let shown = on.shown();
        on.finish();
        shown
    }

    /// G1: the spike session (break SysTick_Handler, a stepi, a second hit,
    /// detach), replayed. Every published view is listed.
    #[test]
    fn spike_trace_replay() {
        let views = replay_both(
            SPIKE_TRACE,
            &[
                "50000050 True False",
                "50000060 True False",
                "100000040 True False",
            ],
        );
        let mut want = vec![
            "Waiting dbg=0 run_for=(0,10000000] halts=1 #1 Reset t=0 asleep=false pc=-".to_string(),
            "Halted dbg=1 run_for=(0,10000000] halts=1 #1 Reset t=0 asleep=false pc=-".into(),
            "Halted dbg=1 run_for=(0,10000000] halts=1 #1 Reset t=0 asleep=false pc=0x8000044"
                .into(),
            "Running dbg=1 run_for=(0,10000000] halts=1".into(),
            "Running dbg=1 run_for=- halts=1".into(),
        ];
        for k in 1..5u64 {
            want.push(format!(
                "Running dbg=1 run_for=({},{}] halts=1",
                k * 10_000_000,
                (k + 1) * 10_000_000
            ));
            want.push("Running dbg=1 run_for=- halts=1".into());
        }
        want.extend([
            "Running dbg=1 run_for=(50000000,60000000] halts=1".to_string(),
            "Halted dbg=1 run_for=(50000000,60000000] halts=2 #2 Breakpoint { hw: false } T05swbreak:; t=- asleep=- pc=-".into(),
            "Halted dbg=1 run_for=(50000000,60000000] halts=2 #2 Breakpoint { hw: false } T05swbreak:; t=- asleep=- pc=0x8000094".into(),
            "Halted dbg=1 run_for=(50000000,60000000] halts=2 #2 Breakpoint { hw: false } T05swbreak:; t=50000050 asleep=false pc=0x8000094".into(),
            "Stepping dbg=1 run_for=(50000000,60000000] halts=2".into(),
            // The step's reply; the info read is answered next.
            "Halted dbg=1 run_for=(50000000,60000000] halts=3 #3 Step t=- asleep=- pc=-".into(),
            "Halted dbg=1 run_for=(50000000,60000000] halts=3 #3 Step t=50000060 asleep=false pc=-".into(),
            "Halted dbg=1 run_for=(50000000,60000000] halts=3 #3 Step t=50000060 asleep=false pc=0x8000098".into(),
            "Running dbg=1 run_for=(50000000,60000000] halts=3".into(),
            "Running dbg=1 run_for=- halts=3".into(),
        ]);
        for k in 6..10u64 {
            want.push(format!(
                "Running dbg=1 run_for=({},{}] halts=3",
                k * 10_000_000,
                (k + 1) * 10_000_000
            ));
            want.push("Running dbg=1 run_for=- halts=3".into());
        }
        want.extend([
            "Running dbg=1 run_for=(100000000,110000000] halts=3".to_string(),
            // Here the park's S05 came before GDB's `g`.
            "Halted dbg=1 run_for=(100000000,110000000] halts=4 #4 Breakpoint { hw: false } T05swbreak:; t=- asleep=- pc=-".into(),
            "Halted dbg=1 run_for=(100000000,110000000] halts=4 #4 Breakpoint { hw: false } T05swbreak:; t=100000040 asleep=false pc=-".into(),
            "Halted dbg=1 run_for=(100000000,110000000] halts=4 #4 Breakpoint { hw: false } T05swbreak:; t=100000040 asleep=false pc=0x8000094".into(),
            "Halted dbg=0 run_for=(100000000,110000000] halts=4 #4 Breakpoint { hw: false } T05swbreak:; t=100000040 asleep=false pc=0x8000094".into(),
            "Running dbg=0 run_for=(100000000,110000000] halts=4".into(),
            "Running dbg=0 run_for=- halts=4".into(),
        ]);
        for k in 11..20u64 {
            want.push(format!(
                "Running dbg=0 run_for=({},{}] halts=4",
                k * 10_000_000,
                (k + 1) * 10_000_000
            ));
            want.push("Running dbg=0 run_for=- halts=4".into());
        }
        want.push("Ended dbg=0 run_for=- halts=4".into());
        assert_eq!(views, want);
    }

    /// G1: E1 (Zephyr on the nRF52840, one-cell grants): break
    /// regulator_disable, the stop, detach. Every published view is listed.
    #[test]
    fn e1_trace_replay() {
        let views = replay_both(E1_TRACE, &["35229000 True False"]);
        let mut want = vec![
            "Waiting dbg=0 run_for=(0,10000] halts=1 #1 Reset t=0 asleep=false pc=-".to_string(),
            "Halted dbg=1 run_for=(0,10000] halts=1 #1 Reset t=0 asleep=false pc=-".into(),
        ];
        want.extend([
            // z_arm_reset, the ELF's entry point (0x9c5 with the Thumb bit).
            "Halted dbg=1 run_for=(0,10000] halts=1 #1 Reset t=0 asleep=false pc=0x9c4".to_string(),
            "Running dbg=1 run_for=(0,10000] halts=1".into(),
            "Running dbg=1 run_for=- halts=1".into(),
        ]);
        for k in 3519..3522u64 {
            want.push(format!(
                "Running dbg=1 run_for=({},{}] halts=1",
                k * 10_000,
                (k + 1) * 10_000
            ));
            want.push("Running dbg=1 run_for=- halts=1".into());
        }
        want.extend([
            "Running dbg=1 run_for=(35220000,35230000] halts=1".to_string(),
            "Halted dbg=1 run_for=(35220000,35230000] halts=2 #2 Breakpoint { hw: false } T05swbreak:; t=- asleep=- pc=-".into(),
            "Halted dbg=1 run_for=(35220000,35230000] halts=2 #2 Breakpoint { hw: false } T05swbreak:; t=- asleep=- pc=0x37b4".into(),
            "Halted dbg=1 run_for=(35220000,35230000] halts=2 #2 Breakpoint { hw: false } T05swbreak:; t=35229000 asleep=false pc=0x37b4".into(),
            "Halted dbg=0 run_for=(35220000,35230000] halts=2 #2 Breakpoint { hw: false } T05swbreak:; t=35229000 asleep=false pc=0x37b4".into(),
            "Running dbg=0 run_for=(35220000,35230000] halts=2".into(),
            "Running dbg=0 run_for=- halts=2".into(),
            "Running dbg=0 run_for=(35230000,35240000] halts=2".into(),
            "Running dbg=0 run_for=- halts=2".into(),
        ]);
        assert_eq!(views, want);
    }

    /// A brain at a breakpoint in the RUN_FOR (50 ms, 60 ms] with its time
    /// known (50 000 050 ns): GDB attached at reset, continued, `T05`, the
    /// park's `S05` and the info read.
    fn at_breakpoint(inspect: bool) -> Harness {
        let mut h = Harness::new(inspect, true);
        h.before(0, 10_000_000);
        h.renode(b"S05");
        h.accept();
        h.gdb(b"?");
        h.rcmd("state", "0 True False");
        h.gdb(b"Z0,8000094,2");
        assert_eq!(h.front(), "client");
        h.renode(b"OK");
        h.gdb(b"vCont;c");
        h.rcmd("state", "0 True False");
        h.after();
        h.before(10_000_000, 60_000_000);
        h.renode(b"T05swbreak:;");
        h.renode(b"S05");
        if inspect {
            h.rcmd("info", "50000050 True False");
            let v = h.last();
            assert_eq!(v.phase, StopPhase::Halted);
            assert_eq!(v.halt.as_ref().unwrap().t_ns, Some(50_000_050));
        }
        assert_eq!(h.front(), "none");
        h
    }

    /// The resumes the brain sent Renode (`c`, `s`).
    fn resumes(h: &Harness) -> Vec<String> {
        h.sent("->renode")
            .into_iter()
            .filter(|p| p == "c" || p == "s")
            .collect()
    }

    /// G1: GDB's step-over of a continue from a breakpoint (`z0`, a step,
    /// `Z0`, `vCont;c`): one `Step` epoch, exactly one info read, and no
    /// resume the debugger did not send.
    #[test]
    fn step_over_continue() {
        let mut h = at_breakpoint(true);
        let reads = h.info_reads();
        h.gdb(b"z0,8000094,2");
        h.renode(b"OK");
        h.gdb(b"vCont;s:1");
        h.rcmd("state", "50000050 True False");
        assert_eq!(h.last().phase, StopPhase::Stepping);
        assert_eq!(h.front(), "step");
        h.renode(b"S05");
        h.renode(b"S05");
        assert_eq!(
            h.info_reads(),
            reads,
            "no info read while a step is in flight"
        );
        h.renode(b"QC1");
        let v = h.last();
        assert_eq!((v.phase, v.halts), (StopPhase::Halted, 3));
        assert_eq!(v.halt.as_ref().unwrap().reason, HaltReason::Step);
        h.rcmd("info", "50000060 True False");
        assert_eq!(h.last().halt.unwrap().t_ns, Some(50_000_060));
        h.gdb(b"Z0,8000094,2");
        h.renode(b"OK");
        h.gdb(b"vCont;c");
        h.rcmd("state", "50000060 True False");
        assert_eq!(h.last().phase, StopPhase::Running);
        assert_eq!(h.info_reads(), reads + 1);
        assert_eq!(resumes(&h), ["c", "s", "c"]);
        let steps = h
            .views
            .iter()
            .filter_map(|v| v.halt.as_ref())
            .filter(|x| x.reason == HaltReason::Step)
            .map(|x| x.epoch)
            .collect::<BTreeSet<_>>();
        assert_eq!(steps.len(), 1);
        h.finish();
    }

    /// G1: a debugger before the first RUN_FOR holds the CPU at reset: a
    /// `Reset` halt in phase `Halted`, never `Running`. With `--gdb-wait
    /// on` and no debugger: `Waiting`, then `Halted` in the same epoch at
    /// the accept.
    #[test]
    fn reset_halts() {
        let mut h = Harness::new(true, false);
        h.accept();
        h.gdb(b"?");
        assert_eq!(h.front(), "none", "no R1 read before a RUN_FOR");
        h.before(0, 10_000);
        h.rcmd("state", "0 True False");
        assert_eq!(h.sent("->gdb").last().map(String::as_str), Some("S05"));
        assert!(h.views.iter().all(|v| v.phase != StopPhase::Running));
        assert_eq!(
            h.shown(),
            [
                "Starting dbg=1 run_for=- halts=0",
                "Halted dbg=1 run_for=(0,10000] halts=1 #1 Reset t=0 asleep=false pc=-",
            ]
        );
        h.finish();

        let mut h = Harness::new(true, true);
        h.before(0, 10_000);
        h.renode(b"S05");
        assert_eq!(h.front(), "none");
        h.accept();
        assert_eq!(
            h.shown(),
            [
                "Waiting dbg=0 run_for=(0,10000] halts=1 #1 Reset t=0 asleep=false pc=-",
                "Halted dbg=1 run_for=(0,10000] halts=1 #1 Reset t=0 asleep=false pc=-",
            ]
        );
        h.finish();

        // Without --gdb-wait and without a debugger the CPU runs at once;
        // a debugger that attaches while R1 still holds the CPU at reset
        // gets the fallback's `Reset` halt.
        let mut h = Harness::new(true, false);
        h.before(0, 10_000);
        assert_eq!(h.last().phase, StopPhase::Running);
        assert_eq!(h.front(), "state");
        h.accept();
        h.gdb(b"?");
        h.rcmd("state", "0 True False");
        assert_eq!(
            h.shown(),
            [
                "Running dbg=0 run_for=(0,10000] halts=0",
                "Running dbg=1 run_for=(0,10000] halts=0",
                "Halted dbg=1 run_for=(0,10000] halts=1 #1 Reset t=0 asleep=false pc=-",
            ]
        );
        assert!(resumes(&h).is_empty());
        h.finish();
    }

    /// G1: a step into WFI: the CPU is asleep, not settled, and read again
    /// 2 ms later (on the info read's own timer); then parked at its wake.
    #[test]
    fn step_into_wfi() {
        let mut h = at_breakpoint(true);
        h.gdb(b"vCont;s:1");
        h.rcmd("state", "50000050 True False");
        h.renode(b"QC1");
        h.rcmd("info", "50000052 True True");
        let halt = h.last().halt.unwrap();
        assert_eq!((halt.t_ns, halt.asleep), (None, Some(true)));
        assert_eq!(h.front(), "none");
        assert!(h.brain.track.as_ref().unwrap().info_at.is_some());
        let sent = h.sent("->renode").len();
        h.timers(RETRY + Duration::from_millis(1));
        assert_eq!(h.sent("->renode").len(), sent + 1);
        assert_eq!(h.front(), "info");
        h.rcmd("info", "55000000 True False");
        let halt = h.last().halt.unwrap();
        assert_eq!((halt.t_ns, halt.asleep), (Some(55_000_000), Some(false)));
        assert!(h.brain.track.as_ref().unwrap().info_at.is_none());
        h.finish();
    }

    /// G1: an end park clears the time; the next RUN_FOR sends the info
    /// read, which finds the CPU parked at its start.
    #[test]
    fn end_park_reads_at_next_run_for() {
        let mut h = Harness::new(true, true);
        h.before(0, 10_000);
        h.accept();
        h.gdb(b"vCont;c");
        h.rcmd("state", "0 True False");
        h.after();
        h.before(10_000, 20_000);
        h.renode(b"T05swbreak:;");
        h.renode(b"S05");
        h.rcmd("info", "20000 True False");
        assert_eq!(h.last().halt.unwrap().t_ns, None, "an end park");
        h.after();
        assert_eq!(h.front(), "none");
        h.before(20_000, 30_000);
        assert_eq!(h.front(), "info");
        h.rcmd("info", "20000 True False");
        let v = h.last();
        assert_eq!(v.halt.unwrap().t_ns, Some(20_000));
        assert_eq!(v.run_for, Some((20_000, 30_000)));
        h.finish();
    }

    /// G1: a stale info reply (another RUN_FOR, another epoch) is dropped
    /// and only re-arms the timer.
    #[test]
    fn stale_info_replies_are_dropped() {
        // Another RUN_FOR: the reply was read before the RUN_FOR ended.
        let mut h = Harness::new(true, true);
        h.before(0, 10_000);
        h.accept();
        h.gdb(b"vCont;c");
        h.rcmd("state", "0 True False");
        h.renode(b"T05swbreak:;");
        h.renode(b"S05");
        assert_eq!(h.front(), "info");
        h.after();
        h.rcmd("info", "5000 True False");
        assert_eq!(h.last().halt.unwrap().t_ns, None);
        assert!(h.brain.track.as_ref().unwrap().info_at.is_some());
        h.before(10_000, 20_000);
        h.rcmd("info", "10000 True False");
        assert_eq!(h.last().halt.unwrap().t_ns, Some(10_000));
        h.finish();

        // Another epoch: a T arrives while the info read of the last one
        // is in flight.
        let mut h = Harness::new(true, true);
        h.before(0, 10_000);
        h.accept();
        h.gdb(b"vCont;c");
        h.rcmd("state", "0 True False");
        h.renode(b"T05swbreak:;");
        h.renode(b"S05");
        h.renode(b"T05watch:20000000;");
        h.rcmd("info", "5000 True False");
        let halt = h.last().halt.unwrap();
        assert_eq!((halt.epoch, halt.t_ns), (3, None));
        assert_eq!(
            halt.reason,
            HaltReason::Watchpoint {
                kind: WatchKind::Write,
                addr: 0x2000_0000
            }
        );
        h.renode(b"S05");
        h.rcmd("info", "6000 True False");
        assert_eq!(h.last().halt.unwrap().t_ns, Some(6_000));
        h.finish();
    }

    /// G1: neither an info reply nor the info timer sends R1's read or a
    /// resume.
    #[test]
    fn info_reads_never_resume() {
        let mut h = Harness::new(true, true);
        h.before(0, 10_000);
        h.accept();
        h.gdb(b"vCont;c");
        h.rcmd("state", "0 True False");
        h.renode(b"T05swbreak:;");
        // No S05: the 50 ms fallback sends the info read.
        assert_eq!(h.front(), "none");
        let n = h.sent("->renode").len();
        h.timers(INFO_AFTER_T + Duration::from_millis(1));
        assert_eq!(h.sent("->renode").len(), n + 1);
        assert_eq!(h.front(), "info");
        assert!(!h.brain.checking && h.brain.retry_at.is_none());
        h.rcmd("info", "5000 True True");
        assert_eq!(h.sent("->renode").len(), n + 1);
        h.timers(RETRY + Duration::from_millis(1));
        assert_eq!(h.sent("->renode").len(), n + 2);
        h.rcmd("info", "6000 True False");
        assert_eq!(h.sent("->renode").len(), n + 2);
        assert!(!h.brain.checking && h.brain.retry_at.is_none() && h.brain.held.is_none());
        assert_eq!(resumes(&h), ["c"]);
        h.finish();
    }

    /// G1: a `Pf=` write answered `OK` sets the PC; one answered `E01`
    /// leaves it; a `g` reply that is an error leaves it too.
    #[test]
    fn register_writes_set_the_pc() {
        let mut h = at_breakpoint(true);
        h.gdb(b"pf");
        assert_eq!(h.front(), "regs");
        h.renode(b"94000008");
        assert_eq!(h.last().halt.unwrap().pc, Some(0x0800_0094));
        h.gdb(b"Pf=a0000008");
        h.renode(b"OK");
        assert_eq!(h.last().halt.unwrap().pc, Some(0x0800_00a0));
        h.gdb(b"Pf=b0000008");
        h.renode(b"E01");
        assert_eq!(h.last().halt.unwrap().pc, Some(0x0800_00a0));
        h.gdb(b"g");
        h.renode(b"E01");
        assert_eq!(h.last().halt.unwrap().pc, Some(0x0800_00a0));
        h.gdb(b"P1=00000000");
        assert_eq!(h.front(), "client");
        h.renode(b"OK");
        assert_eq!(h.last().halt.unwrap().pc, Some(0x0800_00a0));
        // The debugger saw every reply unchanged.
        let gdb = h.sent("->gdb");
        assert_eq!(gdb[gdb.len() - 5..], ["94000008", "OK", "E01", "E01", "OK"]);
        h.finish();
    }

    /// G1: without `inspect` the brain publishes nothing and sends no info
    /// read; its packets are those of the same session with it, minus the
    /// info reads.
    #[test]
    fn inspect_off_sends_nothing_new() {
        let session = |inspect: bool| {
            let mut h = at_breakpoint(inspect);
            h.gdb(b"g");
            h.renode(b"00000000000000002000000000000140000000000000000000000000000000000000000000000000000000000000000000000000d84f0020f9ffffff94000008");
            h.gdb(b"vCont;s:1");
            h.rcmd("state", "50000050 True False");
            h.renode(b"S05");
            h.renode(b"QC1");
            if inspect {
                h.rcmd("info", "50000060 True False");
            }
            h.gdb(b"vCont;c");
            h.rcmd("state", "50000060 True False");
            h.gdb(b"D");
            h.after();
            h.renode(b"S05");
            let out = (h.sent("->renode"), h.sent("->gdb"), h.info_reads());
            assert_eq!(h.view.is_some(), inspect);
            assert_eq!(h.views.is_empty(), !inspect);
            h.finish();
            out
        };
        let (off_r, off_g, off_i) = session(false);
        let (on_r, on_g, on_i) = session(true);
        assert_eq!((off_i, on_i), (0, 2));
        assert_eq!(off_g, on_g);
        with_extra_queries(&on_r, &off_r, 2);
    }
}
