//! `BB_PROFILE`: passive wall-time and event counters (Phase A
//! measurements; stderr only).
//!
//! One switch, read once per process ([`mode`]). Off (unset, empty, `0` or
//! `off`): every profile field in the kernel and the engines is `None`, no
//! [`Instant`] is read and nothing extra is asked of any engine. On, the
//! counters are written only by the profiling code and read only by the
//! printers (`Drop`), which write `bb profile: <scope>.<key> <value>` lines
//! to stderr after the run (in `bb run`, once `nets.csv`, `nets.vcd` and
//! `events.jsonl` are flushed). No counter feeds a decision and none
//! reaches an output file, so results are byte-identical with and without
//! it (invariant 1 is about results; an `Instant` here only measures, like
//! `spin_until`'s).

use std::collections::BTreeMap;
use std::fmt::Display;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The environment variable.
pub const ENV: &str = "BB_PROFILE";

/// The profiling mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// No profiling (the default).
    Off,
    /// Counters, histograms and per-call wall times; no per-solver-point
    /// `Instant` in ngspice.
    Counts,
    /// `Counts` plus per-accepted-point wall times in ngspice.
    Full,
}

impl Mode {
    /// `None`, empty, `0` or `off`: [`Mode::Off`]; `counts`:
    /// [`Mode::Counts`]; anything else: [`Mode::Full`].
    pub fn parse(v: Option<&std::ffi::OsStr>) -> Mode {
        match v.map(|s| s.to_string_lossy()) {
            None => Mode::Off,
            Some(s) => match s.trim() {
                "" | "0" | "off" => Mode::Off,
                "counts" => Mode::Counts,
                _ => Mode::Full,
            },
        }
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Counts => "counts",
            Mode::Full => "full",
        }
    }
}

static MODE: OnceLock<Mode> = OnceLock::new();

/// The process's mode: `BB_PROFILE`, read once.
pub fn mode() -> Mode {
    *MODE.get_or_init(|| Mode::parse(std::env::var_os(ENV).as_deref()))
}

/// Whether profiling is on.
pub fn enabled() -> bool {
    mode() != Mode::Off
}

/// Whether per-accepted-point wall times are taken (ngspice).
pub fn per_point() -> bool {
    mode() == Mode::Full
}

/// `Some(Instant::now())` iff `on`.
#[inline]
pub fn tick(on: bool) -> Option<Instant> {
    on.then(Instant::now)
}

fn dur_ns(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// A wall-time accumulator: calls, total and longest.
#[derive(Default, Clone, Copy, Debug)]
pub struct Acc {
    pub n: u64,
    pub ns: u128,
    pub max_ns: u64,
}

impl Acc {
    pub fn add(&mut self, d: Duration) {
        self.add_ns(dur_ns(d));
    }

    pub fn add_ns(&mut self, ns: u64) {
        self.n += 1;
        self.ns += u128::from(ns);
        self.max_ns = self.max_ns.max(ns);
    }

    /// Add the time since `t0`, if any.
    #[inline]
    pub fn tock(&mut self, t0: Option<Instant>) {
        if let Some(t0) = t0 {
            self.add(t0.elapsed());
        }
    }

    /// Add the time since `t0`, if any, and return it in ns (0 without).
    #[inline]
    pub fn tock_ns(&mut self, t0: Option<Instant>) -> u64 {
        match t0 {
            Some(t0) => {
                let ns = dur_ns(t0.elapsed());
                self.add_ns(ns);
                ns
            }
            None => 0,
        }
    }
}

/// A histogram of integer values (ordered; no hashing).
#[derive(Default, Clone, Debug)]
pub struct Hist(BTreeMap<u64, u64>);

impl Hist {
    pub fn add(&mut self, v: u64) {
        self.add_n(v, 1);
    }

    pub fn add_n(&mut self, v: u64, k: u64) {
        if k > 0 {
            *self.0.entry(v).or_insert(0) += k;
        }
    }

    /// Number of values.
    pub fn n(&self) -> u64 {
        self.0.values().sum()
    }

    /// Sum of the values.
    pub fn sum(&self) -> u128 {
        self.0
            .iter()
            .map(|(v, c)| u128::from(*v) * u128::from(*c))
            .sum()
    }

    pub fn min(&self) -> u64 {
        self.0.keys().next().copied().unwrap_or(0)
    }

    pub fn max(&self) -> u64 {
        self.0.keys().next_back().copied().unwrap_or(0)
    }

    /// Nearest-rank quantile: the `ceil(q * n)`-th smallest value (q in
    /// permille; 0 for an empty histogram).
    pub fn quantile(&self, q_permille: u32) -> u64 {
        let n = self.n();
        if n == 0 {
            return 0;
        }
        let rank = (u128::from(n) * u128::from(q_permille))
            .div_ceil(1000)
            .max(1);
        let mut seen = 0u128;
        for (v, c) in &self.0 {
            seen += u128::from(*c);
            if seen >= rank {
                return *v;
            }
        }
        self.max()
    }

    /// `v:c,v:c,...` in value order.
    pub fn dist(&self) -> String {
        if self.0.is_empty() {
            return "-".into();
        }
        self.0
            .iter()
            .map(|(v, c)| format!("{v}:{c}"))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The values and their counts, in value order.
    pub fn iter(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.0.iter().map(|(v, c)| (*v, *c))
    }
}

/// A key part: `[A-Za-z0-9_:/@+-]` kept, anything else (`.` included)
/// becomes `_`.
pub fn key_part(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "_:/@+-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "_".into()
    } else {
        s
    }
}

static HEADER: AtomicBool = AtomicBool::new(false);

/// The cost (ns) of one `Instant::now()`: 10 000 back-to-back reads.
fn instant_ns() -> u64 {
    const N: u32 = 10_000;
    let t0 = Instant::now();
    let mut last = t0;
    for _ in 0..N {
        last = std::hint::black_box(Instant::now());
    }
    dur_ns(last.duration_since(t0)) / u64::from(N)
}

/// One block of profile lines, printed at once.
pub struct Out {
    scope: String,
    lines: Vec<String>,
    reads: u64,
}

impl Out {
    /// A block for `scope` (already a valid key, e.g. built with
    /// [`key_part`]).
    pub fn new(scope: &str) -> Out {
        Out {
            scope: scope.to_string(),
            lines: Vec::new(),
            reads: 0,
        }
    }

    /// `<scope>.<key> <v>`.
    pub fn u(&mut self, key: &str, v: impl Display) {
        self.lines.push(format!("{}.{key} {v}", self.scope));
    }

    /// `.n`, `.ns`, `.max_ns` of an accumulator.
    pub fn acc(&mut self, key: &str, a: &Acc) {
        self.u(&format!("{key}.n"), a.n);
        self.u(&format!("{key}.ns"), a.ns);
        self.u(&format!("{key}.max_ns"), a.max_ns);
        self.reads += 2 * a.n;
    }

    /// The summary of a histogram and its distribution.
    pub fn hist(&mut self, key: &str, h: &Hist) {
        self.u(&format!("{key}.n"), h.n());
        self.u(&format!("{key}.sum"), h.sum());
        self.u(&format!("{key}.min"), h.min());
        self.u(&format!("{key}.p50"), h.quantile(500));
        self.u(&format!("{key}.p90"), h.quantile(900));
        self.u(&format!("{key}.p99"), h.quantile(990));
        self.u(&format!("{key}.max"), h.max());
        self.u(&format!("{key}.dist"), h.dist());
    }

    /// Add to the block's count of `Instant` reads (for timings recorded
    /// without an [`Acc`]).
    pub fn add_reads(&mut self, n: u64) {
        self.reads += n;
    }

    /// Write the block to stderr (the process header first, once). Errors
    /// are ignored.
    pub fn emit(self) {
        let mut text = String::new();
        if !HEADER.swap(true, Ordering::Relaxed) {
            text.push_str("bb profile: profile.version 1\n");
            text.push_str(&format!("bb profile: profile.mode {}\n", mode().name()));
            text.push_str(&format!(
                "bb profile: profile.instant_ns {}\n",
                instant_ns()
            ));
        }
        text.push_str(&format!("bb profile: begin {}\n", self.scope));
        for l in &self.lines {
            text.push_str("bb profile: ");
            text.push_str(l);
            text.push('\n');
        }
        text.push_str(&format!(
            "bb profile: {}.instant_reads_approx {}\n",
            self.scope, self.reads
        ));
        text.push_str(&format!("bb profile: end {}\n", self.scope));
        let _ = std::io::stderr().lock().write_all(text.as_bytes());
    }
}

/// The phases of `bb run` (the `bb` block), printed when dropped.
pub struct Phases {
    t0: Instant,
    last: Instant,
    marks: Vec<(&'static str, Duration)>,
}

impl Phases {
    /// `Some` iff profiling is on.
    pub fn new() -> Option<Phases> {
        enabled().then(|| {
            let t = Instant::now();
            Phases {
                t0: t,
                last: t,
                marks: Vec::new(),
            }
        })
    }

    /// End the phase `name` now.
    pub fn mark(p: &mut Option<Phases>, name: &'static str) {
        if let Some(p) = p {
            let t = Instant::now();
            p.marks.push((name, t.duration_since(p.last)));
            p.last = t;
        }
    }
}

impl Drop for Phases {
    fn drop(&mut self) {
        let mut o = Out::new("bb");
        for (name, d) in &self.marks {
            o.u(&format!("{name}.ns"), d.as_nanos());
        }
        o.u("total.ns", self.t0.elapsed().as_nanos());
        o.add_reads(self.marks.len() as u64 + 2);
        o.emit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn parse_modes() {
        assert_eq!(Mode::parse(None), Mode::Off);
        for v in ["", "0", "off"] {
            assert_eq!(Mode::parse(Some(OsStr::new(v))), Mode::Off, "{v:?}");
        }
        assert_eq!(Mode::parse(Some(OsStr::new("counts"))), Mode::Counts);
        for v in ["1", "full", "yes", "on"] {
            assert_eq!(Mode::parse(Some(OsStr::new(v))), Mode::Full, "{v:?}");
        }
    }

    #[test]
    fn hist_nearest_rank() {
        let mut h = Hist::default();
        assert_eq!(h.quantile(500), 0);
        for v in 1..=10 {
            h.add(v);
        }
        assert_eq!(h.n(), 10);
        assert_eq!(h.sum(), 55);
        assert_eq!(h.quantile(500), 5);
        assert_eq!(h.quantile(900), 9);
        assert_eq!(h.quantile(990), 10);
        assert_eq!(h.quantile(1000), 10);
        assert_eq!(h.quantile(0), 1);
        h.add_n(3, 0);
        assert_eq!(h.n(), 10);
        assert_eq!(h.dist(), "1:1,2:1,3:1,4:1,5:1,6:1,7:1,8:1,9:1,10:1");
        let mut g = Hist::default();
        g.add_n(0, 7);
        g.add_n(4, 3);
        assert_eq!(g.quantile(500), 0);
        assert_eq!(g.quantile(800), 4);
        assert_eq!((g.min(), g.max()), (0, 4));
    }

    #[test]
    fn key_parts() {
        assert_eq!(key_part("U1"), "U1");
        assert_eq!(key_part("a.b c"), "a_b_c");
        assert_eq!(key_part("main:U10@1+x-y/z"), "main:U10@1+x-y/z");
        assert_eq!(key_part(""), "_");
    }

    #[test]
    fn out_lines_match_the_grammar() {
        let mut o = Out::new("engine.ngspice");
        let mut a = Acc::default();
        a.add(Duration::from_nanos(5));
        a.add_ns(7);
        o.acc("advance_to", &a);
        let mut h = Hist::default();
        h.add(3);
        o.hist("per_cell", &h);
        o.u("x", 1);
        for l in &o.lines {
            let (k, v) = l.split_once(' ').expect("key value");
            assert!(!v.is_empty() && !v.contains(char::is_whitespace), "{l}");
            assert!(
                k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.:/@+-".contains(c)),
                "{l}"
            );
            assert!(k.starts_with("engine.ngspice."), "{l}");
        }
        assert_eq!(a.n, 2);
        assert_eq!(a.ns, 12);
        assert_eq!(a.max_ns, 7);
        assert_eq!(o.reads, 4);
    }
}
