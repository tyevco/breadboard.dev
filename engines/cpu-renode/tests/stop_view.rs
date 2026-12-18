//! ADR-017 G7 (`make stop-view-test`): the stop view (D3) and the grant
//! mirror (D4) of the Renode engine with a real GDB, without the CLI.
//!
//! The spike's blinky (`examples/spike`, STM32F103) is driven by the engine
//! alone in the spike's 10 ms grants, 200 ms, with `--gdb` (waiting at
//! reset). GDB in batch mode breaks at `SysTick_Handler` (GDB places the
//! breakpoint at 0x08000094, the handler's store to `GPIOA_BSRR`), reads
//! registers, the backtrace and the stack at each stop, steps over the
//! store, continues to the second hit, deletes the breakpoint, steps until
//! the CPU has executed the `wfi` of `main`, and continues to the end of
//! the run. At each stop a `shell` checkpoint holds GDB while the test
//! reads the view. The same session runs with and without `inspect`.
//!
//! Measured here (2026-12-18): a single-stepped `wfi` does not put Renode
//! 1.17.0's CPU to sleep. The step returns with the CPU parked at the next
//! instruction, 10 ns later, and every state read says it is not halted.
//! ADR-017 D3 expected the CPU asleep until its next interrupt; the test
//! checks what Renode does, and the asleep case of the info read is
//! covered by the unit test `gdb::tests::step_into_wfi`.
//!
//! Needs Renode, the firmware and a GDB for ARM (`make setup`; `GDB=`
//! overrides `gdb-multiarch`). The tests are `#[ignore]`: `cargo-test` does
//! not run them. Run them with `make stop-view-test`, or
//! `BB_REQUIRE_RENODE=1 cargo test -p bb-cpu-renode --test stop_view --
//! --ignored`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bb_cpu_renode::gdb::{GdbConfig, HaltReason, SharedStopView, StopPhase, StopView};
use bb_cpu_renode::{
    find_renode, pending_edges, CpuInspect, PendingEdge, RenodeConfig, RenodeEngine,
};
use bbcore::{Engine, Level, PinSignal, Time};

const GRANT: Time = Time::from_ms(10);
const T_END: Time = Time::from_ms(200);
/// GDB's breakpoint at `SysTick_Handler`: the `str.w` to `GPIOA_BSRR`.
const STORE: u32 = 0x0800_0094;
/// The instruction after it.
const AFTER_STORE: u32 = 0x0800_0098;
/// The `wfi` of `main`.
const WFI: u32 = 0x0800_00d6;

/// `BB_REQUIRE_RENODE=1` turns a SKIP into a failure.
fn skip(msg: &str) {
    let required = std::env::var("BB_REQUIRE_RENODE").is_ok_and(|v| v == "1");
    assert!(!required, "BB_REQUIRE_RENODE=1 but {msg}");
    eprintln!("SKIP: {msg}");
}

/// The GDB for ARM: `GDB`, else `gdb-multiarch`, else `arm-none-eabi-gdb`.
fn gdb_binary() -> Option<String> {
    let cands = match std::env::var("GDB") {
        Ok(g) if !g.is_empty() => vec![g],
        _ => vec!["gdb-multiarch".into(), "arm-none-eabi-gdb".into()],
    };
    cands.into_iter().find(|g| {
        Command::new(g)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

fn blinky() -> Option<PathBuf> {
    let elf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/spike/firmware/build/blinky.elf");
    if !elf.is_file() {
        let ok = Command::new("make")
            .arg("-C")
            .arg(elf.parent().and_then(Path::parent).expect("firmware dir"))
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            skip(&format!("{} missing (run `make firmware`)", elf.display()));
            return None;
        }
    }
    Some(elf)
}

/// What the test read at one checkpoint.
#[derive(Clone, Debug)]
struct Seen {
    name: String,
    view: Option<StopView>,
    mirror: Option<CpuInspect>,
    pending: Vec<PendingEdge>,
}

/// What the engine thread recorded at one grant end.
#[derive(Clone, Debug)]
struct GrantEnd {
    p: Time,
    g: Time,
    view: Option<StopView>,
}

struct Session {
    transcript: String,
    edges: Vec<(Time, String, Level)>,
    grants: Vec<GrantEnd>,
    seen: Vec<Seen>,
    pin_names: Vec<String>,
}

/// Poll the shared view until `ok` holds (at most `limit`).
fn wait_view(view: &SharedStopView, limit: Duration, ok: impl Fn(&StopView) -> bool) -> StopView {
    let t0 = Instant::now();
    loop {
        let v = view.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if ok(&v) || t0.elapsed() > limit {
            return v;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Halted with its time and PC known.
fn settled(v: &StopView) -> bool {
    v.phase == StopPhase::Halted
        && v.halt
            .as_ref()
            .is_some_and(|h| h.t_ns.is_some() && h.pc.is_some() && h.asleep == Some(false))
}

fn session(renode: PathBuf, elf: PathBuf, gdb: &str, inspect: bool) -> Session {
    let dir = std::env::temp_dir().join(format!(
        "bb-stop-view-{}-{}",
        std::process::id(),
        u8::from(inspect)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // The engine lives on its own thread (it spawned Renode there) and
    // advances in 10 ms grants; a halted CPU holds a RUN_FOR open.
    let (tx, rx) = mpsc::channel();
    let symbols = elf.clone();
    let engine = std::thread::spawn(move || {
        let mut cfg = RenodeConfig::stm32f103(renode, elf);
        cfg.pool = None;
        cfg.gdb = Some(GdbConfig {
            port: 0,
            wait: true,
        });
        cfg.inspect = inspect;
        let mut e = RenodeEngine::start(&cfg).expect("start renode");
        let view = e.gdb_stop_view();
        let mirror = e.cpu_inspect();
        tx.send((
            e.gdb_port().expect("a GDB port"),
            view.clone(),
            mirror,
            e.pin_names(),
            e.quantum_ns(),
        ))
        .unwrap();
        let mut edges = Vec::new();
        let mut grants = Vec::new();
        let mut t = Time::ZERO;
        while t < T_END {
            let g = t + GRANT;
            let safe = e.next_safe_time(t);
            assert!(safe >= g, "t_safe {safe} before {g}");
            e.advance_to(g).expect("advance");
            for tr in e.read_output_trace().expect("trace").unwrap_or_default() {
                let PinSignal::Digital { level, .. } = tr.signal else {
                    panic!("{tr:?}");
                };
                edges.push((tr.t, tr.pin.clone(), level));
            }
            grants.push(GrantEnd {
                p: t,
                g,
                view: view
                    .as_ref()
                    .map(|v| v.lock().unwrap_or_else(|e| e.into_inner()).clone()),
            });
            t = g;
        }
        // The proxy's shutdown tells the running debugger `W00`.
        drop(e);
        (edges, grants)
    });
    let (port, view, mirror, pin_names, quantum_ns) = rx
        .recv_timeout(Duration::from_secs(180))
        .expect("engine start");
    assert_eq!(view.is_some(), inspect, "stop_view() with inspect only");
    assert_eq!(mirror.is_some(), inspect, "cpu_inspect() with inspect only");

    let checkpoint = |name: &str| {
        format!(
            "shell touch {d}/at-{name}; while [ ! -e {d}/go-{name} ]; do sleep 0.01; done",
            d = dir.display()
        )
    };
    let regs = "info registers\nbt\nx/32x $sp";
    let script = format!(
        "set pagination off\nset confirm off\nset remotetimeout 60\n\
         target remote 127.0.0.1:{port}\n\
         x/12i SysTick_Handler\nx/i {WFI:#x}\n\
         break SysTick_Handler\ncontinue\n{regs}\n{hit1}\n\
         while $pc != {AFTER_STORE:#x}\n  stepi\nend\n{regs}\n{store}\n\
         continue\n{regs}\n{hit2}\n\
         delete\nwhile $pc != {WFI:#x}\n  stepi\nend\nstepi\n{wfi}\n\
         continue\n",
        hit1 = checkpoint("hit1"),
        store = checkpoint("store"),
        hit2 = checkpoint("hit2"),
        wfi = checkpoint("wfi"),
    );
    let script_path = dir.join("session.gdb");
    std::fs::write(&script_path, script).unwrap();
    let out_path = dir.join("gdb.out");
    let err_path = dir.join("gdb.err");
    let mut child = Command::new(gdb)
        .args(["-nx", "-batch", "-x"])
        .arg(&script_path)
        .arg(&symbols)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out_path).unwrap())
        .stderr(std::fs::File::create(&err_path).unwrap())
        .spawn()
        .expect("start GDB");
    let transcript = || {
        let mut t = std::fs::read_to_string(&out_path).unwrap_or_default();
        t.push_str("--- stderr ---\n");
        t.push_str(&std::fs::read_to_string(&err_path).unwrap_or_default());
        t
    };

    let mut seen = Vec::new();
    for name in ["hit1", "store", "hit2", "wfi"] {
        let at = dir.join(format!("at-{name}"));
        let t0 = Instant::now();
        while !at.exists() {
            if let Some(st) = child.try_wait().expect("GDB") {
                panic!(
                    "GDB exited ({st}) before checkpoint {name}:\n{}",
                    transcript()
                );
            }
            assert!(
                t0.elapsed() < Duration::from_secs(180),
                "GDB never reached checkpoint {name}:\n{}",
                transcript()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let v = view
            .as_ref()
            .map(|view| wait_view(view, Duration::from_secs(60), settled));
        let m = mirror
            .as_ref()
            .map(|m| m.lock().unwrap_or_else(|e| e.into_inner()).clone());
        let pending = m
            .as_ref()
            .map(|m| pending_edges(m, quantum_ns))
            .unwrap_or_default();
        seen.push(Seen {
            name: name.into(),
            view: v,
            mirror: m,
            pending,
        });
        std::fs::write(dir.join(format!("go-{name}")), b"").unwrap();
    }
    let status = child.wait().expect("GDB");
    let (edges, grants) = engine.join().expect("engine thread");
    let transcript = transcript();
    assert!(status.success(), "GDB failed:\n{transcript}");
    let _ = std::fs::remove_dir_all(&dir);
    Session {
        transcript,
        edges,
        grants,
        seen,
        pin_names,
    }
}

fn halt(v: &Option<StopView>) -> bb_cpu_renode::gdb::HaltView {
    v.as_ref()
        .and_then(|v| v.halt.clone())
        .unwrap_or_else(|| panic!("no halt in {v:?}"))
}

#[test]
#[ignore = "needs Renode and GDB; run with make stop-view-test"]
fn stop_view_follows_a_gdb_session() {
    let Some(renode) = find_renode() else {
        skip("renode not installed (run `make setup`, or set BB_RENODE)");
        return;
    };
    let Some(gdb) = gdb_binary() else {
        skip("no GDB for ARM (gdb-multiarch; run `make setup`, or set GDB)");
        return;
    };
    let Some(elf) = blinky() else { return };

    let on = session(renode.clone(), elf.clone(), &gdb, true);
    eprintln!("GDB transcript (inspect on):\n{}", on.transcript);
    for s in &on.seen {
        eprintln!(
            "checkpoint {}: {:?}\n  mirror {:?}\n  pending {:?}",
            s.name, s.view, s.mirror, s.pending
        );
    }
    for g in &on.grants {
        eprintln!("grant ({}, {}]: {:?}", g.p, g.g, g.view);
    }

    // The breakpoint is the store to GPIOA_BSRR; the wfi is main's.
    assert!(
        on.transcript
            .lines()
            .any(|l| l.contains("<SysTick_Handler+16>")
                && l.contains("str.w")
                && l.contains("[r3, #2064]")),
        "0x08000094 is not the store to GPIOA_BSRR"
    );
    assert!(
        on.transcript
            .lines()
            .any(|l| l.contains("0x80000d6") && l.contains("wfi")),
        "0x080000d6 is not main's wfi"
    );

    let pa5 = on
        .pin_names
        .iter()
        .position(|n| n == "PA5")
        .expect("PA5 bound");
    let [hit1, store, hit2, wfi] = &on.seen[..] else {
        panic!("{} checkpoints", on.seen.len());
    };

    // The two breakpoint halts at the values measured through `bb run`.
    for (s, t, epoch_before) in [(hit1, 50_000_050, None), (hit2, 100_000_040, Some(store))] {
        let h = halt(&s.view);
        assert_eq!(h.reason, HaltReason::Breakpoint { hw: false }, "{}", s.name);
        assert_eq!(h.stop.as_deref(), Some("T05swbreak:;"));
        assert_eq!(h.t_ns, Some(t), "{}: the halt time", s.name);
        assert_eq!(h.pc, Some(STORE), "{}: the PC", s.name);
        assert_eq!(h.asleep, Some(false));
        let v = s.view.as_ref().unwrap();
        assert!(v.debugger);
        if let Some(prev) = epoch_before {
            assert!(h.epoch > halt(&prev.view).epoch);
        }
    }
    // Before the store: nothing in the mirror of the grant (50 ms, 60 ms].
    let m1 = hit1.mirror.as_ref().expect("mirror");
    assert_eq!(m1.grant_ns, Some((50_000_000, 60_000_000)));
    assert!(m1.events.is_empty(), "{:?}", m1.events);
    assert!(hit1.pending.is_empty());

    // After the step over the store: a Step halt, the PC after it, and
    // the mirror holding exactly that GPIO event (PA5 set).
    let hs = halt(&store.view);
    assert_eq!(hs.reason, HaltReason::Step);
    assert_eq!(hs.pc, Some(AFTER_STORE));
    let t_h = Time::from_ns(hs.t_ns.expect("the step's time"));
    let ms = store.mirror.as_ref().expect("mirror");
    assert_eq!(ms.grant_ns, Some((50_000_000, 60_000_000)));
    assert_eq!(ms.events.len(), 1, "{:?}", ms.events);
    assert_eq!(
        (ms.events[0].descriptor, ms.events[0].state),
        (pa5 as i32, true)
    );
    assert_eq!(store.pending.len(), 1, "{:?}", store.pending);
    // ... and the pending edge is the transition the engine then reported
    // for (p, t_h].
    let p = Time::from_ms(50);
    let later: Vec<PendingEdge> = on
        .edges
        .iter()
        .filter(|(t, ..)| *t > p && *t <= t_h)
        .map(|(t, pin, level)| PendingEdge {
            pin: on.pin_names.iter().position(|n| n == pin).unwrap(),
            t: *t,
            level: *level,
        })
        .collect();
    assert_eq!(store.pending, later);
    eprintln!("the store's edge: pending {:?}, t_h {t_h}", store.pending);

    // Running after each continue: every grant end between the store and
    // the second hit, and after the wake park.
    let at = |g: u64| {
        on.grants
            .iter()
            .find(|x| x.g == Time::from_ms(g))
            .and_then(|x| x.view.clone())
            .expect("a grant end")
    };
    for g in [60, 70, 80, 90, 100] {
        assert_eq!(at(g).phase, StopPhase::Running, "grant end {g} ms");
        assert!(at(g).halt.is_none());
    }
    // After the steps to and over main's wfi: a Step halt, parked (not
    // asleep: Renode 1.17.0 does not sleep on a single-stepped wfi) at the
    // instruction after it, four instructions after the second hit.
    let hw = halt(&wfi.view);
    assert_eq!(hw.reason, HaltReason::Step);
    assert_eq!(hw.pc, Some(WFI + 2), "the PC after main's wfi");
    assert_eq!(hw.t_ns, Some(100_000_080), "the time after main's wfi");
    assert_eq!(hw.asleep, Some(false));
    assert_eq!(
        wfi.view.as_ref().unwrap().run_for,
        Some((100_000_000, 110_000_000))
    );
    assert_eq!(hw.epoch, halt(&hit2.view).epoch + 4, "one epoch per step");
    // Running after the last continue, to the end of the run.
    for g in [110, 120, 130, 140, 150] {
        assert_eq!(at(g).phase, StopPhase::Running, "grant end {g} ms");
    }
    for g in [160, 170, 180, 190, 200] {
        assert_eq!(at(g).phase, StopPhase::Running, "grant end {g} ms");
    }

    // The same session without inspect: no view, no mirror, GDB's
    // transcript byte-identical and the same pin edges.
    let off = session(renode, elf, &gdb, false);
    assert!(off
        .seen
        .iter()
        .all(|s| s.view.is_none() && s.mirror.is_none()));
    assert!(off.grants.iter().all(|g| g.view.is_none()));
    assert_eq!(off.transcript, on.transcript, "GDB's transcript");
    assert_eq!(off.edges, on.edges, "the pin edges");
}
