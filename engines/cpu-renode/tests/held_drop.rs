//! ADR-003 Amendment 13 (HG1): an error in another engine while the held
//! drive has a chunk in flight. The kernel returns before its Done loop, so
//! the Renode engine never reaches `end_of_run`; its `Drop` must kill
//! Renode at once (closing the connection would let Renode run past the
//! grant and then deadlock it), never take the JIT-gather path, and keep
//! the work directory. A clean held run in the same cache then gathers and
//! publishes exactly one JIT profile.
//!
//! The test sets `BB_CACHE_DIR` to a private directory, so it is the only
//! test of this binary. Needs Renode and arm-none-eabi-gcc like `blinky.rs`
//! (`BB_REQUIRE_RENODE`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use bb_cpu_renode::{find_renode, Drive, RenodeConfig, RenodeEngine};
use bbcore::{
    Direction, Engine, EngineError, EventSink, PinSignals, Scheduler, SchedulerConfig, Time,
};

const L: Time = Time::from_us(10);

fn skip(msg: &str) {
    let required = std::env::var("BB_REQUIRE_RENODE").is_ok_and(|v| v == "1");
    assert!(!required, "BB_REQUIRE_RENODE=1 but {msg}");
    eprintln!("SKIP: {msg}");
}

fn blinky() -> Option<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/spike/firmware");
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
        assert!(!have_gcc, "building the blinky firmware failed");
        skip("arm-none-eabi-gcc not installed (run `make setup`)");
        return None;
    }
    Some(dir.join("build/blinky.elf"))
}

/// An engine that fails its advance to `fail_at`.
struct Failing {
    now: Time,
    fail_at: Time,
}

impl Engine for Failing {
    fn name(&self) -> &str {
        "mock"
    }
    fn next_safe_time(&mut self, _now: Time) -> Time {
        Time::MAX
    }
    fn advance_to(&mut self, t: Time) -> Result<(), EngineError> {
        if t >= self.fail_at {
            return Err(EngineError::Other(
                "mock engine: a deliberate failure".into(),
            ));
        }
        self.now = t;
        Ok(())
    }
    fn read_outputs(&mut self) -> Result<PinSignals, EngineError> {
        Ok(PinSignals::new())
    }
    fn apply_inputs(&mut self, _: &PinSignals) -> Result<(), EngineError> {
        Ok(())
    }
}

/// The JIT profiles (`*.prof`) in `dir`.
fn profiles(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.ends_with(".prof"))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn held_drop_with_a_chunk_in_flight_kills_renode() {
    let Some(renode) = find_renode() else {
        skip("renode not installed (run `make setup`, or set BB_RENODE)");
        return;
    };
    let Some(elf) = blinky() else { return };
    let cache = std::env::temp_dir().join(format!("bb-held-drop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    // The only test of this binary (see the module doc): no other thread
    // reads the environment while it changes.
    std::env::set_var("BB_CACHE_DIR", &cache);
    std::env::remove_var("BB_RENODE_JIT_PROFILE");
    let jit = cache.join("renode-jit");
    let t_end = Time::from_ms(2);
    let mut cfg = RenodeConfig::stm32f103(renode, elf);
    cfg.quantum = L;
    cfg.drive = Drive::Held;
    cfg.run_end = Some(t_end);
    cfg.pool = None;

    // The other engine fails at 0.5 ms: Renode, first in the plan order, is
    // then held at 0.5 ms inside its first chunk (to 2 ms).
    let engine = RenodeEngine::start(&cfg).expect("start renode");
    let pid = engine.renode_pid();
    let workdir = engine.workdir().to_path_buf();
    let mut sched = Scheduler::new(SchedulerConfig {
        max_quantum: L,
        loop_quantum: None,
        lookahead: false,
        log_grants: false,
        event_sampling: None,
    })
    .unwrap();
    let id = sched.add_engine(Box::new(engine)).unwrap();
    sched.bind(id, "PA5", "PA5", Direction::Output).unwrap();
    sched
        .add_engine(Box::new(Failing {
            now: Time::ZERO,
            fail_at: Time::from_us(500),
        }))
        .unwrap();
    let mut sink = EventSink::new(Vec::new());
    let err = sched
        .run(t_end, &mut sink, &mut [])
        .unwrap_err()
        .to_string();
    assert!(err.contains("a deliberate failure"), "{err}");
    assert_eq!(sched.now(), Time::from_us(490));
    assert!(jit.is_dir(), "the run gathers a JIT profile (empty cache)");
    let t0 = Instant::now();
    drop(sched);
    let dropped = t0.elapsed();
    eprintln!("held drop with a chunk in flight: {dropped:?}");
    assert!(dropped < Duration::from_secs(2), "Drop took {dropped:?}");
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "Renode (pid {pid}) is still there"
    );
    assert!(
        workdir.join("renode.log").is_file(),
        "the work directory was not kept"
    );
    assert_eq!(
        profiles(&jit),
        Vec::<String>::new(),
        "a JIT profile was published"
    );
    let _ = std::fs::remove_dir_all(&workdir);

    // A clean held run in the same cache gathers and publishes one profile.
    let mut e = RenodeEngine::start(&cfg).expect("start renode");
    let workdir = e.workdir().to_path_buf();
    let mut now = Time::ZERO;
    while now < t_end {
        e.next_safe_time(now);
        now = now + L;
        e.advance_to(now).unwrap();
    }
    e.end_of_run().unwrap();
    drop(e);
    assert!(!workdir.exists(), "a clean run keeps no work directory");
    let p = profiles(&jit);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(!p[0].contains(".tmp-"), "{p:?}");
    let _ = std::fs::remove_dir_all(&cache);
}
