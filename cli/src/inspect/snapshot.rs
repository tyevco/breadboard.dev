//! `snapshot.json` (ADR-017 D7, D8, D10, D11; Interfaces E and F): the
//! board's state now, from one consistent read of the three cells.
//!
//! A pure function of the cells and the map: integers only (fs, µV),
//! `BTreeMap` order, no wall clock, no path, and no counter that depends on
//! wall time in the body (the long-poll version is a header).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use bb_cpu_renode::gdb::{HaltReason, HaltView, StopPhase, StopView, WatchKind};
use bb_cpu_renode::CpuInspect;
use bbcore::cjson::Json;
use bbcore::event::AssertOutcome;
use bbcore::{volts_to_microvolts, PinSignal};

use super::expect::ExpectState;
use super::map::{inspect_net, InspectMap, NetScope};
use super::probe::KernelView;

/// The page's reason for a pin an open fault moved (D5, D12).
pub const FAULT_WHY: &str = "bench fault: open";

/// Copies of the three cells from one read (D10).
pub struct Cells {
    pub k: KernelView,
    pub stop: Option<StopView>,
    pub cpu: Option<CpuInspect>,
    /// The second pass found the three counters unchanged.
    pub consistent: bool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The seqlock-style read of D10 (at most 5 attempts): clone each cell
/// under its own lock, one after another, then read the three counters
/// again. Unchanged counters mean each cell was constant over an interval
/// covering the moment between the two passes, so the clones show one
/// instant.
pub fn read_cells(
    k: &Mutex<KernelView>,
    stop: Option<&Mutex<StopView>>,
    cpu: Option<&Mutex<CpuInspect>>,
) -> Cells {
    let mut attempt = 0;
    loop {
        attempt += 1;
        let kv = lock(k).clone();
        let sv = stop.map(|m| lock(m).clone());
        let cv = cpu.map(|m| lock(m).clone());
        let consistent = lock(k).gen == kv.gen
            && stop.map(|m| lock(m).seq) == sv.as_ref().map(|s| s.seq)
            && cpu.map(|m| lock(m).seq) == cv.as_ref().map(|c| c.seq);
        if consistent || attempt >= 5 {
            return Cells {
                k: kv,
                stop: sv,
                cpu: cv,
                consistent,
            };
        }
    }
}

/// `X-Bb-Version` of `c`: `<kernel gen>.<stop seq>.<cpu seq>`.
pub fn version(c: &Cells) -> String {
    version_text(
        c.k.gen,
        c.stop.as_ref().map_or(0, |s| s.seq),
        c.cpu.as_ref().map_or(0, |x| x.seq),
    )
}

fn version_text(gen: u64, stop: u64, cpu: u64) -> String {
    format!("{gen}.{stop}.{cpu}")
}

/// The current version from the three counters alone, for the long-poll's
/// wait (D10): each lock is held only to copy one integer, and no cell is
/// cloned, so a waiting handler adds no work under the CPU mirror's lock,
/// which the kernel thread takes for every GPIO event. The reply's version
/// still comes from the accepted [`read_cells`].
pub fn version_now(
    k: &Mutex<KernelView>,
    stop: Option<&Mutex<StopView>>,
    cpu: Option<&Mutex<CpuInspect>>,
) -> String {
    let gen = lock(k).gen;
    let stop = stop.map_or(0, |m| lock(m).seq);
    let cpu = cpu.map_or(0, |m| lock(m).seq);
    version_text(gen, stop, cpu)
}

fn ns_fs(ns: u64) -> i128 {
    i128::from(ns) * 1_000_000
}

fn int(v: impl Into<i128>) -> Json {
    Json::Int(v.into())
}

fn opt_int(v: Option<impl Into<i128>>) -> Json {
    v.map_or(Json::Null, |x| Json::Int(x.into()))
}

fn opt_str(v: Option<&str>) -> Json {
    v.map_or(Json::Null, Json::str)
}

fn strs<'a>(v: impl IntoIterator<Item = &'a str>) -> Json {
    Json::Arr(v.into_iter().map(Json::str).collect())
}

/// `(uv, level, edge_fs)` of a value.
fn value_fields(v: Option<&PinSignal>) -> (Json, Json, Json) {
    match v {
        Some(PinSignal::Analog { volts }) => {
            (int(volts_to_microvolts(*volts)), Json::Null, Json::Null)
        }
        Some(PinSignal::Digital { level, edge_time }) => {
            (Json::Null, int(level.as_bit()), int(edge_time.as_fs()))
        }
        None => (Json::Null, Json::Null, Json::Null),
    }
}

fn phase_str(p: StopPhase) -> &'static str {
    match p {
        StopPhase::Starting => "starting",
        StopPhase::Waiting => "waiting",
        StopPhase::Running => "running",
        StopPhase::Stepping => "stepping",
        StopPhase::Halted => "halted",
        StopPhase::Ended => "ended",
    }
}

/// The state of the run: the stop view's phase, `ended` once the kernel
/// view says the run is over.
fn state(c: &Cells) -> &'static str {
    if c.k.ended {
        return "ended";
    }
    match &c.stop {
        Some(s) => phase_str(s.phase),
        None if c.k.gen == 0 => "starting",
        None => "running",
    }
}

/// D7: a consistent read; halted (or waiting at reset); `t_h` known and the
/// CPU not asleep; `grant.from == t_a <= t_h < grant.to`; the open
/// `RUN_FOR` inside the grant.
pub fn settled(c: &Cells) -> bool {
    if !c.consistent || c.k.gen == 0 || c.k.ended {
        return false;
    }
    let Some(st) = &c.stop else { return false };
    if !matches!(st.phase, StopPhase::Halted | StopPhase::Waiting) {
        return false;
    }
    let Some(h) = &st.halt else { return false };
    if h.asleep == Some(true) {
        return false;
    }
    let Some(th) = h.t_ns else { return false };
    let Some((p, g)) = c.cpu.as_ref().and_then(|x| x.grant_ns) else {
        return false;
    };
    let ta = i128::from(c.k.now.as_fs());
    let th = ns_fs(th);
    if !(ns_fs(p) == ta && ta <= th && th < ns_fs(g)) {
        return false;
    }
    matches!(st.run_for, Some((a, b)) if p <= a && b <= g)
}

fn halt_json(h: &HaltView, symbols: &crate::image::Symbols) -> Json {
    let (reason, kind, addr) = match h.reason {
        HaltReason::Reset => ("reset", None, None),
        HaltReason::Attach => ("attach", None, None),
        HaltReason::Interrupt => ("interrupt", None, None),
        HaltReason::Breakpoint { hw } => ("breakpoint", Some(if hw { "hw" } else { "sw" }), None),
        HaltReason::Watchpoint { kind, addr } => (
            "watchpoint",
            Some(match kind {
                WatchKind::Write => "write",
                WatchKind::Read => "read",
                WatchKind::Access => "access",
            }),
            Some(addr),
        ),
        HaltReason::Step => ("step", None, None),
        HaltReason::Other => ("other", None, None),
    };
    Json::obj([
        ("epoch", int(h.epoch)),
        ("reason", Json::str(reason)),
        ("kind", opt_str(kind)),
        ("addr", opt_int(addr)),
        ("stop", opt_str(h.stop.as_deref())),
        ("t_fs", h.t_ns.map_or(Json::Null, |t| Json::Int(ns_fs(t)))),
        ("asleep", h.asleep.map_or(Json::Null, Json::Bool)),
        ("pc", opt_int(h.pc)),
        (
            "symbol",
            opt_str(h.pc.and_then(|pc| symbols.describe(pc)).as_deref()),
        ),
    ])
}

/// The colour status of a net or pin (D8): `out` if any applying
/// expectation is out, else `in` if one applies, with the marks beside.
#[derive(Default)]
struct Acc {
    out: bool,
    inn: bool,
    failed_earlier: bool,
    settling: bool,
    by: BTreeSet<String>,
}

impl Acc {
    fn json(&self, key: &str, id: &str) -> Json {
        let status = if self.out {
            "out"
        } else if self.inn {
            "in"
        } else {
            "none"
        };
        let mut marks = Vec::new();
        if self.failed_earlier {
            marks.push("failed_earlier");
        }
        if self.settling {
            marks.push("settling");
        }
        Json::obj([
            (key, Json::str(id)),
            ("status", Json::str(status)),
            ("marks", strs(marks)),
            ("by", strs(self.by.iter().map(String::as_str))),
        ])
    }
}

/// `snapshot.json` (D11) from one read; pure. `settled` is false unless
/// `c.consistent` and D7's other conditions hold.
pub fn snapshot(
    map: &InspectMap,
    c: &Cells,
    pin_names: &[String],
    quantum_ns: u64,
    debug_mark: Option<&str>,
    symbols: &crate::image::Symbols,
) -> Json {
    let k = &c.k;
    let ta = i128::from(k.now.as_fs());
    let value_of = |kernel: &str| -> Option<&PinSignal> {
        let i = map
            .kernel_nets
            .binary_search_by(|x| x.as_str().cmp(kernel))
            .ok()?;
        k.values.get(i)?.as_ref()
    };

    // The CPU.
    let halt = c.stop.as_ref().and_then(|s| s.halt.as_ref());
    let t_h = halt.and_then(|h| h.t_ns).map(ns_fs);
    let mut pending: Vec<(String, i128, u8, String)> = Vec::new();
    if let Some(cpu) = &c.cpu {
        for e in bb_cpu_renode::pending_edges(cpu, quantum_ns) {
            let pin = pin_names.get(e.pin).cloned().unwrap_or_default();
            let kernel = map.cpu_kernel.get(&pin).cloned().unwrap_or_default();
            pending.push((kernel, i128::from(e.t.as_fs()), e.level.as_bit(), pin));
        }
    }
    pending.sort();
    let cpu = Json::obj([
        ("target", Json::str(&map.target)),
        (
            "debugger",
            Json::Bool(c.stop.as_ref().is_some_and(|s| s.debugger)),
        ),
        ("debug_mark", opt_str(debug_mark)),
        (
            "grant",
            c.cpu
                .as_ref()
                .and_then(|x| x.grant_ns)
                .map_or(Json::Null, |(p, g)| {
                    Json::obj([
                        ("from_fs", Json::Int(ns_fs(p))),
                        ("to_fs", Json::Int(ns_fs(g))),
                    ])
                }),
        ),
        (
            "run_for",
            c.stop
                .as_ref()
                .and_then(|s| s.run_for)
                .map_or(Json::Null, |(a, b)| {
                    Json::obj([
                        ("from_fs", Json::Int(ns_fs(a))),
                        ("to_fs", Json::Int(ns_fs(b))),
                    ])
                }),
        ),
        ("halt", halt.map_or(Json::Null, |h| halt_json(h, symbols))),
        (
            "pending",
            Json::Arr(
                pending
                    .iter()
                    .map(|(kernel, t, level, pin)| {
                        Json::obj([
                            (
                                "kernel",
                                if kernel.is_empty() {
                                    Json::Null
                                } else {
                                    Json::str(kernel)
                                },
                            ),
                            ("pin", Json::str(pin)),
                            ("level", int(*level)),
                            ("t_fs", Json::Int(*t)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]);

    // The board nets with a value at t_a.
    let mut nets = Vec::new();
    for (name, n) in &map.nets {
        let (uv, level, edge) = match (n.scope, n.kernel.as_deref()) {
            (NetScope::Ground, _) => (int(0), Json::Null, Json::Null),
            (_, Some(kn)) => match value_of(kn) {
                Some(v) => value_fields(Some(v)),
                None => continue,
            },
            _ => continue,
        };
        nets.push(Json::obj([
            ("net", Json::str(name)),
            ("uv", uv),
            ("level", level),
            ("edge_fs", edge),
        ]));
    }
    // The MCU and device pin nets, their `#oe` nets, the ADC nets.
    let mut kernel_nets = Vec::new();
    for kn in map
        .kernel_nets
        .iter()
        .filter(|kn| !kn.starts_with(super::map::INSPECT_PREFIX))
    {
        let Some(v) = value_of(kn) else { continue };
        let (uv, level, edge) = value_fields(Some(v));
        kernel_nets.push(Json::obj([
            ("kernel", Json::str(kn)),
            ("uv", uv),
            ("level", level),
            ("edge_fs", edge),
        ]));
    }
    // Pins whose value is not their net's: an open fault's own node (D5).
    let mut pin_values = Vec::new();
    for ((b, r, n), p) in &map.pins {
        let Some(node) = &p.fault_node else { continue };
        let uv = match value_of(&inspect_net(node)) {
            Some(PinSignal::Analog { volts }) => int(volts_to_microvolts(*volts)),
            _ => Json::Null,
        };
        pin_values.push(Json::obj([
            ("id", Json::str(bb_kicad::svg::pin_id(b, r, n))),
            ("uv", uv),
            ("why", Json::str(FAULT_WHY)),
        ]));
    }

    // The colour status of nets and pins (D8).
    let mut net_acc: BTreeMap<String, Acc> = BTreeMap::new();
    let mut pin_acc: BTreeMap<String, Acc> = BTreeMap::new();
    for e in &k.expect {
        if !matches!(e.kind, "range" | "settle") {
            continue;
        }
        let (inn, out, settling) = match &e.state {
            ExpectState::In => (true, false, false),
            ExpectState::Out => (false, true, false),
            ExpectState::Settling { .. } if e.kind == "settle" => (false, false, true),
            _ => continue,
        };
        let apply = |a: &mut Acc| {
            a.inn |= inn;
            a.out |= out;
            a.settling |= settling;
            a.failed_earlier |= inn && e.failed_so_far;
            a.by.insert(e.name.clone());
        };
        if let Some((b, r, n)) = map.limit_pins.get(&e.name) {
            // A package limit colours its one pin only.
            apply(pin_acc.entry(bb_kicad::svg::pin_id(b, r, n)).or_default());
            continue;
        }
        let Some(sig) = &e.signal else { continue };
        for bn in map.assert_nets.get(&sig.net).into_iter().flatten() {
            apply(net_acc.entry(bn.clone()).or_default());
        }
    }
    let status: Vec<Json> = net_acc.iter().map(|(n, a)| a.json("net", n)).collect();
    let pin_status: Vec<Json> = pin_acc.iter().map(|(n, a)| a.json("id", n)).collect();

    // Every expectation's state, by name.
    let mut expect: Vec<(&str, Json)> = Vec::new();
    for e in &k.expect {
        let (state, verdict, deadline, why) = match &e.state {
            ExpectState::Inactive { why } => ("inactive", None, None, Some(why.as_str())),
            ExpectState::In => ("in", None, None, None),
            ExpectState::Out => ("out", None, None, None),
            ExpectState::Settling { deadline } => {
                ("settling", None, Some(i128::from(deadline.as_fs())), None)
            }
            ExpectState::Instants => ("instants", None, None, None),
            ExpectState::Records => ("records", None, None, None),
            ExpectState::NotEvaluable { why } => ("not_evaluable", None, None, Some(why.as_str())),
            ExpectState::Decided(o) => (
                "decided",
                Some(match o {
                    AssertOutcome::Pass => "pass",
                    AssertOutcome::Fail => "fail",
                    AssertOutcome::NotEvaluable => "not_evaluable",
                }),
                None,
                None,
            ),
        };
        let ext = |x: Option<(i64, bbcore::Time)>| {
            x.map_or(Json::Null, |(uv, t)| {
                Json::obj([("uv", int(uv)), ("t_fs", int(t.as_fs()))])
            })
        };
        expect.push((
            e.name.as_str(),
            Json::obj([
                ("name", Json::str(&e.name)),
                ("state", Json::str(state)),
                ("verdict", opt_str(verdict)),
                ("value_uv", opt_int(e.value_uv)),
                ("lo", ext(e.lo)),
                ("hi", ext(e.hi)),
                ("failed_so_far", Json::Bool(e.failed_so_far)),
                (
                    "band",
                    e.band_uv.map_or(Json::Null, |(lo, hi)| {
                        Json::obj([("min_uv", opt_int(lo)), ("max_uv", opt_int(hi))])
                    }),
                ),
                (
                    "last",
                    e.last.map_or(Json::Null, |(v, t, held)| {
                        Json::obj([
                            ("value", int(v)),
                            ("t_fs", int(t.as_fs())),
                            ("held", Json::Bool(held)),
                        ])
                    }),
                ),
                ("deadline_fs", deadline.map_or(Json::Null, Json::Int)),
                ("why", opt_str(why)),
            ]),
        ));
    }
    // Stable: equal names keep the evaluator's (spec) order.
    expect.sort_by(|a, b| a.0.cmp(b.0));

    let lag = match t_h {
        Some(th) if th >= ta && k.gen > 0 => Json::Int(th - ta),
        _ => Json::Null,
    };
    Json::obj([
        ("schema", Json::str("bb-inspect/0")),
        ("state", Json::str(state(c))),
        ("settled", Json::Bool(settled(c))),
        (
            "kernel",
            Json::obj([
                ("gen", int(k.gen)),
                ("t_fs", int(k.now.as_fs())),
                ("prev_fs", int(k.prev.as_fs())),
            ]),
        ),
        ("cpu", cpu),
        ("lag_fs", lag),
        ("nets", Json::Arr(nets)),
        ("kernel_nets", Json::Arr(kernel_nets)),
        ("pin_values", Json::Arr(pin_values)),
        ("status", Json::Arr(status)),
        ("pin_status", Json::Arr(pin_status)),
        (
            "expect",
            Json::Arr(expect.into_iter().map(|e| e.1).collect()),
        ),
        ("problems", strs(k.problems.iter().map(String::as_str))),
    ])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::elab::InspectScope;
    use crate::inspect::expect::Expectation;
    use crate::inspect::map;
    use bbcore::assert::Signal;
    use bbcore::{Level, Time};

    /// A small board: VLED and LED_DIN analog (LED_DIN with two names on
    /// one node in a tied system), GND ground, U10's P0.06 on LED_DIN_MCU,
    /// C1.1 opened by a bench fault, U2 with a package limit on its VIN pin.
    pub(crate) fn small_map() -> InspectMap {
        let bbm = bbcore::board::Board::parse(
            r#"{"boards":[{"ground":"GND","id":"main"}],"instances":[
{"board":"main","fields":{},"footprint":"f","lib":"l","part":"p","pins":[{"name":"P0.06","net":"LED_DIN_MCU","number":"22"},{"name":"GND","net":"GND","number":"1"}],"ref":"U10","resolution":{"stage":"bb_part"},"sheet":"/","status":"ok","value_text":"x","package":{"id":"a/b","tree":"sha256:00","version":"0.1.0"}},
{"board":"main","fields":{},"footprint":"f","lib":"l","part":"p","pins":[{"name":"","net":"VLED","number":"1"},{"name":"","net":"GND","number":"2"}],"ref":"C1","resolution":{"stage":"generic"},"sheet":"/","status":"ok","value_text":"1u","package":{"id":"generic/capacitor","tree":"sha256:00","version":"0.2.0"}},
{"board":"main","fields":{},"footprint":"f","lib":"l","part":"p","pins":[{"name":"VIN","net":"VLED","number":"1"},{"name":"OUT","net":"LED_DIN","number":"2"}],"ref":"U2","resolution":{"stage":"mpn"},"sheet":"/","status":"ok","value_text":"x","package":{"id":"ti/x","tree":"sha256:00","version":"0.1.0"}}
],"nets":[
{"board":"main","name":"GND","nodes":[{"pin":"1","ref":"U10"},{"pin":"2","ref":"C1"}],"spice":"0"},
{"board":"main","name":"LED_DIN","nodes":[{"pin":"2","ref":"U2"}],"spice":"LED_DIN"},
{"board":"main","name":"LED_DIN_MCU","nodes":[{"pin":"22","ref":"U10"}],"spice":"LED_DIN_MCU"},
{"board":"main","name":"VLED","nodes":[{"pin":"1","ref":"C1"},{"pin":"1","ref":"U2"}],"spice":"VLED"}
],"platforms":[],"probes":[],"schema":"bb-board/1"}"#,
        )
        .unwrap();
        let mut scope = InspectScope::default();
        for (n, node) in [("GND", "0"), ("LED_DIN", "led_din"), ("VLED", "vled")] {
            scope.nodes.insert(n.into(), node.into());
        }
        scope.out_of_scope.insert(
            "LED_DIN_MCU".into(),
            "outside the bench's [analog] nets".into(),
        );
        scope
            .opened
            .insert(("main".into(), "C1".into(), "1".into()), "bb_fault0".into());
        scope.limit_pins.insert(
            "limit:main:U2.VIN:max".into(),
            ("main".into(), "U2".into(), "1".into()),
        );
        let binds = vec![
            crate::devices::Bind {
                engine: crate::devices::CPU,
                pin: "P0.06".into(),
                net: "U10.P0.06".into(),
                dir: bbcore::Direction::Output,
            },
            crate::devices::Bind {
                engine: crate::devices::CPU,
                pin: "P0.06#oe".into(),
                net: "U10.P0.06#oe".into(),
                dir: bbcore::Direction::Output,
            },
        ];
        map::build(
            &bbm,
            &scope,
            &binds,
            "main:U10",
            &[
                ("LED_DIN".into(), "LED_DIN".into()),
                ("VLED".into(), "VLED".into()),
            ],
        )
    }

    fn expect(name: &str, kind: &'static str, net: &str, state: ExpectState) -> Expectation {
        Expectation {
            name: name.into(),
            kind,
            signal: Some(Signal {
                net: net.into(),
                minus: None,
            }),
            state,
            value_uv: None,
            lo: None,
            hi: None,
            failed_so_far: false,
            band_uv: None,
            last: None,
        }
    }

    fn kv(map: &InspectMap, gen: u64, now: Time) -> KernelView {
        let mut values = vec![None; map.kernel_nets.len()];
        for (i, k) in map.kernel_nets.iter().enumerate() {
            values[i] = match k.as_str() {
                "#inspect:vled" => Some(PinSignal::analog(2.971510)),
                "#inspect:led_din" => Some(PinSignal::analog(3.291818)),
                "#inspect:bb_fault0" => Some(PinSignal::analog(0.000123)),
                "U10.P0.06" => Some(PinSignal::digital(Level::High, Time::from_us(30190))),
                "U10.P0.06#oe" => Some(PinSignal::digital(Level::High, Time::ZERO)),
                _ => None,
            };
        }
        KernelView {
            gen,
            prev: Time::from_us(35210),
            now,
            values,
            ..KernelView::default()
        }
    }

    /// A halted CPU in the grant (35.22 ms, 35.23 ms] at 35.221 375 ms, at
    /// pc 0x37b4, with P0.06 driven low inside the grant.
    fn halted_cells(map: &InspectMap) -> Cells {
        let stop = StopView {
            seq: 7,
            phase: StopPhase::Halted,
            debugger: true,
            run_for: Some((35_220_000, 35_230_000)),
            halt: Some(HaltView {
                epoch: 2,
                reason: HaltReason::Breakpoint { hw: false },
                stop: Some("T05swbreak:;".into()),
                t_ns: Some(35_221_375),
                asleep: Some(false),
                pc: Some(0x37b4),
            }),
            halts: 2,
        };
        let cpu = CpuInspect {
            seq: 3,
            grant_ns: Some((35_220_000, 35_230_000)),
            start_levels: vec![Level::High],
            start_pwm_owned: vec![false],
            events: vec![bb_cpu_renode::protocol::GpioEvent {
                descriptor: 0,
                time_ns: 35_221_375,
                state: false,
            }],
        };
        Cells {
            k: kv(map, 3523, Time::from_us(35220)),
            stop: Some(stop),
            cpu: Some(cpu),
            consistent: true,
        }
    }

    fn symbols() -> crate::image::Symbols {
        let elf = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../examples/dial-me-spinner/firmware/prebuilt/led_rail.elf"),
        )
        .unwrap();
        crate::image::elf_symbols(&elf).unwrap()
    }

    fn get<'a>(j: &'a Json, path: &[&str]) -> &'a Json {
        let mut x = j;
        for p in path {
            x = x.get(p).unwrap_or_else(|| panic!("no {p} in {x:?}"));
        }
        x
    }

    /// ADR-017 G1: the snapshot's field set (every field present), its
    /// canonical bytes, the halt with its PC and symbol, the pending edge
    /// converted as the engine converts it, the lag, the values in µV.
    #[test]
    fn snapshot_fields_and_bytes() {
        let map = small_map();
        let c = halted_cells(&map);
        let pins = vec!["P0.06".to_string()];
        let s = snapshot(&map, &c, &pins, 10_000, Some("breakpoint stop"), &symbols());
        let keys: Vec<&str> = s
            .as_obj()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "schema",
                "state",
                "settled",
                "kernel",
                "cpu",
                "lag_fs",
                "nets",
                "kernel_nets",
                "pin_values",
                "status",
                "pin_status",
                "expect",
                "problems"
            ]
        );
        assert_eq!(get(&s, &["state"]).as_str(), Some("halted"));
        assert_eq!(get(&s, &["settled"]).as_bool(), Some(true));
        assert_eq!(
            get(&s, &["kernel", "t_fs"]).as_int(),
            Some(35_220_000_000_000)
        );
        assert_eq!(get(&s, &["lag_fs"]).as_int(), Some(1_375_000_000));
        let h = get(&s, &["cpu", "halt"]);
        assert_eq!(get(h, &["reason"]).as_str(), Some("breakpoint"));
        assert_eq!(get(h, &["kind"]).as_str(), Some("sw"));
        assert_eq!(get(h, &["pc"]).as_int(), Some(0x37b4));
        assert_eq!(get(h, &["symbol"]).as_str(), Some("regulator_disable+0x4"));
        assert_eq!(get(h, &["stop"]).as_str(), Some("T05swbreak:;"));
        assert_eq!(get(h, &["addr"]), &Json::Null);
        assert_eq!(
            get(&s, &["cpu", "grant", "from_fs"]).as_int(),
            Some(35_220_000_000_000)
        );
        assert_eq!(
            get(&s, &["cpu", "debug_mark"]).as_str(),
            Some("breakpoint stop")
        );
        // P0.06 to 0 at 35.221375 ms, converted as the engine converts it
        // (`lattice_edge_time`: the time of its later pin_edge record).
        let p = &get(&s, &["cpu", "pending"]).as_arr().unwrap()[0];
        assert_eq!(get(p, &["kernel"]).as_str(), Some("U10.P0.06"));
        assert_eq!(get(p, &["pin"]).as_str(), Some("P0.06"));
        assert_eq!(get(p, &["level"]).as_int(), Some(0));
        let want = bb_cpu_renode::pending_edges(c.cpu.as_ref().unwrap(), 10_000)[0].t;
        assert_eq!(get(p, &["t_fs"]).as_int(), Some(i128::from(want.as_fs())));
        // Board nets: GND 0 V by definition, VLED and LED_DIN in µV; the
        // net outside the scope has no value.
        let nets = get(&s, &["nets"]).as_arr().unwrap();
        let names: Vec<&str> = nets
            .iter()
            .map(|n| get(n, &["net"]).as_str().unwrap())
            .collect();
        assert_eq!(names, ["GND", "LED_DIN", "VLED"]);
        assert_eq!(get(&nets[2], &["uv"]).as_int(), Some(2_971_510));
        assert_eq!(get(&nets[0], &["uv"]).as_int(), Some(0));
        // The MCU pin and its output enable.
        let kn = get(&s, &["kernel_nets"]).as_arr().unwrap();
        assert_eq!(kn.len(), 2);
        assert_eq!(get(&kn[0], &["kernel"]).as_str(), Some("U10.P0.06"));
        assert_eq!(get(&kn[0], &["level"]).as_int(), Some(1));
        assert_eq!(get(&kn[0], &["edge_fs"]).as_int(), Some(30_190_000_000_000));
        // The opened pin's own node.
        let pv = get(&s, &["pin_values"]).as_arr().unwrap();
        assert_eq!(get(&pv[0], &["id"]).as_str(), Some("p-main-C1-1"));
        assert_eq!(get(&pv[0], &["uv"]).as_int(), Some(123));
        assert_eq!(get(&pv[0], &["why"]).as_str(), Some(FAULT_WHY));
        // Canonical bytes, twice the same.
        let a = s.to_canonical();
        assert_eq!(
            a,
            snapshot(&map, &c, &pins, 10_000, Some("breakpoint stop"), &symbols()).to_canonical()
        );
        assert!(
            a.starts_with("{\"cpu\":{\"debug_mark\":\"breakpoint stop\","),
            "{a}"
        );
        assert!(Json::parse(&a).is_ok());
    }

    /// D8's colour order: `out` over `in` over none; `failed_earlier` and
    /// `settling` as marks; a range colours its net (every board net on its
    /// node) but not its reference; a package limit colours its pin only;
    /// record kinds, `at` and inactive windows colour nothing.
    #[test]
    fn colour_order_and_marks() {
        let map = small_map();
        let mut c = halted_cells(&map);
        let mut lsw3 = expect("LSW-3", "range", "LED_DIN", ExpectState::In);
        lsw3.signal.as_mut().unwrap().minus = Some("VLED".into());
        let mut early = expect("early", "range", "LED_DIN", ExpectState::In);
        early.failed_so_far = true;
        c.k.expect = vec![
            lsw3,
            early,
            expect(
                "LSW-2",
                "settle",
                "VLED",
                ExpectState::Settling {
                    deadline: Time::from_ms(36),
                },
            ),
            expect("V4", "at", "VLED", ExpectState::Instants),
            expect(
                "off",
                "range",
                "VLED",
                ExpectState::Inactive {
                    why: "opens at 50 ms".into(),
                },
            ),
            expect("limit:main:U2.VIN:max", "range", "VLED", ExpectState::Out),
        ];
        let s = snapshot(
            &map,
            &c,
            &[],
            10_000,
            None,
            &crate::image::Symbols::default(),
        );
        let st = get(&s, &["status"]).as_arr().unwrap();
        assert_eq!(st.len(), 2, "{st:?}");
        assert_eq!(get(&st[0], &["net"]).as_str(), Some("LED_DIN"));
        assert_eq!(get(&st[0], &["status"]).as_str(), Some("in"));
        assert_eq!(
            get(&st[0], &["marks"]).to_canonical_inline(),
            "[\"failed_earlier\"]"
        );
        assert_eq!(
            get(&st[0], &["by"]).to_canonical_inline(),
            "[\"LSW-3\",\"early\"]"
        );
        assert_eq!(get(&st[1], &["net"]).as_str(), Some("VLED"));
        assert_eq!(get(&st[1], &["status"]).as_str(), Some("none"));
        assert_eq!(
            get(&st[1], &["marks"]).to_canonical_inline(),
            "[\"settling\"]"
        );
        let ps = get(&s, &["pin_status"]).as_arr().unwrap();
        assert_eq!(ps.len(), 1);
        assert_eq!(get(&ps[0], &["id"]).as_str(), Some("p-main-U2-1"));
        assert_eq!(get(&ps[0], &["status"]).as_str(), Some("out"));
        // An out beside an in on one net: out.
        c.k.expect
            .push(expect("LSW-3b", "range", "LED_DIN", ExpectState::Out));
        let s = snapshot(
            &map,
            &c,
            &[],
            10_000,
            None,
            &crate::image::Symbols::default(),
        );
        let st = get(&s, &["status"]).as_arr().unwrap();
        assert_eq!(get(&st[0], &["status"]).as_str(), Some("out"));
        // The expectations, by name, with their states.
        let ex = get(&s, &["expect"]).as_arr().unwrap();
        let names: Vec<&str> = ex
            .iter()
            .map(|e| get(e, &["name"]).as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "LSW-2",
                "LSW-3",
                "LSW-3b",
                "V4",
                "early",
                "limit:main:U2.VIN:max",
                "off"
            ]
        );
        assert_eq!(get(&ex[0], &["state"]).as_str(), Some("settling"));
        assert_eq!(
            get(&ex[0], &["deadline_fs"]).as_int(),
            Some(36_000_000_000_000)
        );
        assert_eq!(get(&ex[6], &["why"]).as_str(), Some("opens at 50 ms"));
    }

    /// D7, D10, review note 1.3: cells that do not belong together are
    /// never settled: an old epoch with a new grant (t_a past the halt), a
    /// new epoch with an old grant (the halt past the grant), t_h outside
    /// the grant, a counter changed between the two passes, a CPU asleep,
    /// an end park (t_h unknown), a RUN_FOR outside the grant, a running
    /// CPU.
    #[test]
    fn mismatched_cells_are_not_settled() {
        let map = small_map();
        let ok = halted_cells(&map);
        assert!(settled(&ok));
        let check = |f: &dyn Fn(&mut Cells)| {
            let mut c = halted_cells(&map);
            f(&mut c);
            assert!(!settled(&c));
        };
        // An old halt with the next grant's exchange.
        check(&|c| {
            c.k.now = Time::from_us(35230);
            c.cpu.as_mut().unwrap().grant_ns = Some((35_230_000, 35_240_000));
        });
        // A new halt with the old grant.
        check(&|c| {
            c.stop.as_mut().unwrap().halt.as_mut().unwrap().t_ns = Some(35_231_000);
        });
        // t_h before t_a.
        check(&|c| {
            c.stop.as_mut().unwrap().halt.as_mut().unwrap().t_ns = Some(35_219_999);
        });
        // t_a is not the grant's start.
        check(&|c| c.k.now = Time::from_us(35210));
        check(&|c| c.consistent = false);
        check(&|c| c.stop.as_mut().unwrap().halt.as_mut().unwrap().asleep = Some(true));
        check(&|c| c.stop.as_mut().unwrap().halt.as_mut().unwrap().t_ns = None);
        check(&|c| c.stop.as_mut().unwrap().run_for = Some((35_230_000, 35_240_000)));
        check(&|c| c.stop.as_mut().unwrap().run_for = None);
        check(&|c| c.stop.as_mut().unwrap().phase = StopPhase::Running);
        check(&|c| c.cpu = None);
        check(&|c| c.k.ended = true);
        // A reset halt at t = 0 is settled: t_h = t_a = 0.
        let mut r = halted_cells(&map);
        r.k.now = Time::ZERO;
        r.cpu.as_mut().unwrap().grant_ns = Some((0, 10_000));
        let st = r.stop.as_mut().unwrap();
        st.phase = StopPhase::Waiting;
        st.run_for = Some((0, 10_000));
        let h = st.halt.as_mut().unwrap();
        (h.reason, h.t_ns) = (HaltReason::Reset, Some(0));
        assert!(settled(&r));
        let s = snapshot(
            &map,
            &r,
            &[],
            10_000,
            None,
            &crate::image::Symbols::default(),
        );
        assert_eq!(get(&s, &["state"]).as_str(), Some("waiting"));
        assert_eq!(get(&s, &["lag_fs"]).as_int(), Some(0));
    }

    /// D10: the read of three cells, and the version header.
    #[test]
    fn read_cells_and_version() {
        let map = small_map();
        let c = halted_cells(&map);
        let k = Mutex::new(c.k.clone());
        let s = Mutex::new(c.stop.clone().unwrap());
        let x = Mutex::new(c.cpu.clone().unwrap());
        let r = read_cells(&k, Some(&s), Some(&x));
        assert!(r.consistent);
        assert_eq!(version(&r), "3523.7.3");
        // The long-poll's counters-only read gives the same version.
        assert_eq!(version_now(&k, Some(&s), Some(&x)), "3523.7.3");
        let r = read_cells(&k, None, None);
        assert_eq!(version(&r), "3523.0.0");
        assert_eq!(version_now(&k, None, None), "3523.0.0");
        assert_eq!(state(&r), "running");
        lock(&k).gen += 1;
        lock(&x).seq += 1;
        assert_eq!(version_now(&k, Some(&s), Some(&x)), "3524.7.4");
    }
}
