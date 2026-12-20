//! Shared parts of the in-process (librenode) and External Control (TCP)
//! benchmarks: the session (as bb's engine writes it for the spike), the
//! External Control payloads (bb's `protocol.rs` layout, without the 6-byte
//! TCP envelope), statistics and process figures.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The grant lattice: one cell is 10 us (bb's default `--renode-quantum`).
pub const CELL_NS: u64 = 10_000;

pub const CMD_RUN_FOR: u16 = 1;
pub const CMD_GET_TIME: u16 = 2;
pub const CMD_GET_MACHINE: u16 = 3;
pub const CMD_GPIO: u16 = 5;
pub const CMD_TIME_ELAPSED: u16 = 7;

pub const TYPE_REQUEST: u8 = 0;
pub const TYPE_EVENT_REQUEST: u8 = 1;
pub const TYPE_SUCCESS: u8 = 2;
pub const TYPE_INVALID: u8 = 3;

pub const GPIO_REGISTER_EVENT: i8 = 2;

/// The checkout whose platform and firmware the session loads: `BB_WT`, or
/// the checkout this crate sits in (tools/research/librenode-bench).
pub fn worktree() -> PathBuf {
    match std::env::var("BB_WT") {
        Ok(p) => PathBuf::from(p),
        Err(_) => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."),
    }
}

/// The session bb's Renode engine writes for the spike on the `run-for`
/// drive (engines/cpu-renode/src/lib.rs, the `session.resc` format; seen in
/// a kept bb workdir of the Timing stage): no plugin, no lookahead block.
/// The platform and the firmware are bb's (stm32f103-offline.repl,
/// examples/spike/firmware/build/blinky.elf). The TCP side appends
/// `emulation CreateExternalControlClient "bb" <port>` as bb does.
pub fn session_lines(mode: Option<&str>) -> Vec<String> {
    let wt = worktree();
    let mut v: Vec<String> = vec![
        "mach create \"bb\"".into(),
        format!(
            "machine LoadPlatformDescription @{}",
            wt.join("engines/cpu-renode/platforms/stm32f103-offline.repl").display()
        ),
        format!(
            "sysbus LoadELF @{}",
            wt.join("examples/spike/firmware/build/blinky.elf").display()
        ),
        "emulation SetSeed 0".into(),
        "emulation SetGlobalQuantum \"0.000010000\"".into(),
        "emulation SetGlobalSerialExecution true".into(),
        "emulation SetGlobalAdvanceImmediately true".into(),
        "logLevel 2".into(),
    ];
    // Round 2 lead (not in bb's session): `--emulation-mode M` sets
    // Renode's emulation mode before the machine runs (Emulation.cs `Mode`,
    // the monitor's property syntax as in Renode's own
    // tests/unit-tests/emulation-mode.robot). Inserted before `logLevel 2`.
    if let Some(m) = mode {
        let at = v.len() - 1;
        v.insert(at, format!("emulation Mode {m}"));
    }
    v
}

/// `--emulation-mode SynchronizedIO|SynchronizedTimers`, or none (bb's
/// session: no mode line, Renode's default SynchronizedIO).
pub fn emulation_mode(a: &Args) -> Option<String> {
    let m = a.get("--emulation-mode")?;
    assert!(
        m == "SynchronizedIO" || m == "SynchronizedTimers",
        "--emulation-mode SynchronizedIO|SynchronizedTimers"
    );
    Some(m.to_string())
}

/// Python for the monitor that prints the emulation's mode as Renode holds
/// it after the run (one line starting `emulation mode `).
pub const MODE_PY: &str = "import clr\nfrom Antmicro.Renode.Core import EmulationManager\n\
print('emulation mode %s' % EmulationManager.Instance.CurrentEmulation.Mode)\n";

/// A request payload: u16 command, u8 type 0, data.
pub fn payload(cmd: u16, data: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(3 + data.len());
    p.extend_from_slice(&cmd.to_le_bytes());
    p.push(TYPE_REQUEST);
    p.extend_from_slice(data);
    p
}

pub fn get_machine_data(name: &str) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend_from_slice(&(name.len() as u32).to_le_bytes());
    d.extend_from_slice(name.as_bytes());
    d
}

pub fn gpio_instance_data(md: i32, name: &str) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend_from_slice(&(-1i32).to_le_bytes());
    d.extend_from_slice(&md.to_le_bytes());
    d.extend_from_slice(&(name.len() as u32).to_le_bytes());
    d.extend_from_slice(name.as_bytes());
    d
}

pub fn gpio_register_data(gpio: i32, pin: i32, descriptor: i32) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend_from_slice(&gpio.to_le_bytes());
    d.extend_from_slice(&GPIO_REGISTER_EVENT.to_le_bytes());
    d.extend_from_slice(&pin.to_le_bytes());
    d.extend_from_slice(&descriptor.to_le_bytes());
    d
}

/// One GPIO event: Renode's timestamp, the level, and the cell (0-based
/// index of the RUN_FOR in the runfor mode, of the hold interval in the
/// held mode) in which the host received it.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub time_ns: u64,
    pub state: bool,
    pub delivered_cell: u64,
}

/// Parse a GPIO event's data (bb's layout: i32 descriptor, u64 time, u8
/// state, padding).
pub fn parse_gpio_event(data: &[u8]) -> Option<(i32, u64, bool)> {
    if data.len() < 13 {
        return None;
    }
    let d = i32::from_le_bytes(data[0..4].try_into().ok()?);
    let t = u64::from_le_bytes(data[4..12].try_into().ok()?);
    Some((d, t, data[12] != 0))
}

pub fn write_edges(path: &Path, edges: &[Edge]) {
    let mut f = std::fs::File::create(path).expect("edges file");
    for e in edges {
        writeln!(f, "{} {}", e.time_ns, u8::from(e.state)).unwrap();
    }
}

pub fn edges_json(edges: &[Edge]) -> serde_json::Value {
    serde_json::Value::Array(
        edges
            .iter()
            .map(|e| serde_json::json!([e.time_ns, u8::from(e.state), e.delivered_cell]))
            .collect(),
    )
}

/// Per-cell nanoseconds to summary statistics (us).
pub fn stats(v: &[u64]) -> serde_json::Value {
    if v.is_empty() {
        return serde_json::Value::Null;
    }
    let mut s = v.to_vec();
    s.sort_unstable();
    let pct = |p: f64| -> f64 {
        let i = ((s.len() - 1) as f64 * p).round() as usize;
        s[i] as f64 / 1000.0
    };
    let sum: u128 = s.iter().map(|&x| u128::from(x)).sum();
    serde_json::json!({
        "n": s.len(),
        "median_us": pct(0.5),
        "p10_us": pct(0.1),
        "p90_us": pct(0.9),
        "p99_us": pct(0.99),
        "mean_us": (sum as f64 / s.len() as f64) / 1000.0,
        "min_us": s[0] as f64 / 1000.0,
        "max_us": *s.last().unwrap() as f64 / 1000.0,
        "sum_s": sum as f64 / 1e9,
        "hist_us": hist(&s),
    })
}

/// Counts of a sorted sample in bins of [lo, hi) microseconds.
pub fn hist(sorted: &[u64]) -> serde_json::Value {
    const EDGES: [u64; 16] = [0, 5, 10, 15, 20, 30, 50, 75, 100, 150, 200, 300, 500, 1000, 5000, u64::MAX];
    let mut m = serde_json::Map::new();
    for w in EDGES.windows(2) {
        let (lo, hi) = (w[0] * 1000, w[1].saturating_mul(1000));
        let n = sorted.iter().filter(|&&x| x >= lo && x < hi).count();
        let key = if w[1] == u64::MAX { format!("{}+", w[0]) } else { format!("{}-{}", w[0], w[1]) };
        m.insert(key, serde_json::json!(n));
    }
    serde_json::Value::Object(m)
}

pub fn rusage_self() -> serde_json::Value {
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut r) };
    let tv = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    serde_json::json!({
        "utime_s": tv(r.ru_utime),
        "stime_s": tv(r.ru_stime),
        "nvcsw": r.ru_nvcsw,
        "nivcsw": r.ru_nivcsw,
        "maxrss_kb": r.ru_maxrss,
    })
}

/// A process's VmHWM, VmRSS and Threads from /proc/<pid>/status.
pub fn proc_status(pid: &str) -> serde_json::Value {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let get = |k: &str| -> Option<u64> {
        s.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
    };
    serde_json::json!({
        "vmhwm_kb": get("VmHWM:"),
        "vmrss_kb": get("VmRSS:"),
        "threads": get("Threads:"),
    })
}

/// utime and stime (s) of a process from /proc/<pid>/stat (clock ticks).
pub fn proc_cpu(pid: u32) -> serde_json::Value {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    // Fields after the last ')': state is field 3; utime 14, stime 15.
    let rest = s.rsplit_once(')').map(|x| x.1).unwrap_or("");
    let f: Vec<&str> = rest.split_whitespace().collect();
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    let g = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).map(|x| x / hz);
    // rest[0] is field 3 (state), so field n is rest[n - 3].
    serde_json::json!({"utime_s": g(14 - 3), "stime_s": g(15 - 3)})
}

pub fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// The thread names of this process (/proc/self/task/*/comm), sorted.
pub fn thread_names() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir("/proc/self/task")
        .map(|d| {
            d.filter_map(|e| e.ok())
                .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
                .map(|s| s.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn gettid() -> i64 {
    unsafe { libc::syscall(libc::SYS_gettid) }
}

/// Simple argument access: `--key value`.
pub struct Args(pub Vec<String>);

impl Args {
    /// The arguments, every value of a path option (`--out`, `--edges`,
    /// `--dir`, `--edges-in`) made absolute against the starting directory:
    /// Renode's Monitor changes the whole process's directory to the Renode
    /// root when it is created (Monitor.cs:69, SetBasePath).
    pub fn from_env() -> Args {
        let cwd = std::env::current_dir().expect("cwd");
        let mut v: Vec<String> = std::env::args().collect();
        for i in 1..v.len() {
            if matches!(v[i - 1].as_str(), "--out" | "--edges" | "--dir" | "--edges-in") {
                let p = std::path::Path::new(&v[i]);
                if p.is_relative() {
                    v[i] = cwd.join(p).display().to_string();
                }
            }
        }
        Args(v)
    }
    pub fn pos(&self, i: usize) -> Option<&str> {
        self.0.get(i).map(|s| s.as_str())
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.0
            .iter()
            .position(|a| a == k)
            .and_then(|i| self.0.get(i + 1))
            .map(|s| s.as_str())
    }
    pub fn num(&self, k: &str, d: u64) -> u64 {
        self.get(k).map(|v| v.parse().expect("a number")).unwrap_or(d)
    }
}

/// Seconds since `t0`.
pub fn secs(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64()
}

/// Per-cell durations of the held mode: `holds[k]` is the instant of the
/// hold at k cells (k = 0 the hold at t = 0; Renode 1.17.1 also holds at the
/// RUN_FOR's end, so a run of n cells has n + 1 holds); cell k (1-based)
/// lasted holds[k] - holds[k-1].
pub fn held_cells(holds: &[Instant]) -> Vec<u64> {
    let mut v = Vec::with_capacity(holds.len());
    for k in 1..holds.len() {
        v.push((holds[k] - holds[k - 1]).as_nanos() as u64);
    }
    v
}
