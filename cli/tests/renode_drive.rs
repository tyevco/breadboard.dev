//! `bb run --renode-drive auto|held|run-for` and `bb test`'s run option
//! `renode_drive` end to end (ADR-003 Amendment 13, held step 1; `auto` is
//! the default since held step 3b, Amendment 15):
//!
//! - the spike at one-cell grants gives the same `nets.csv`, `nets.vcd`
//!   and whole `events.jsonl` in the `run-for` drive, held, under `auto`
//!   and with no `--renode-drive` (the default, `auto`), and every held run
//!   prints the engine's summary line with one hold per cell and the
//!   single t = 0 hold;
//! - an explicit `held` at bb's defaults (10 ms grants), or with `--gdb`,
//!   is refused before any output is written, as is an invalid test knob
//!   `BB_RENODE_HELD_CHUNK` under `held` and under `auto` on a one-cell
//!   run; `--elaborate-only` chooses no drive; a held run never leases,
//!   even with `$BB_RENODE_POOL` set;
//! - a project's `run.json` records `options.renode_drive: "held"` on a
//!   held run (a feedback board with `--lookahead off`, under `auto` and
//!   under the default) and nothing else differs from the `run-for` run's;
//! - W2 binds the brown-out input `#bor`: `held` is refused before any
//!   output;
//! - `bb test`: a case's `renode_drive` reaches its run and its reference.
//!
//! What `auto` does with a run it may not drive held (`run-for`, with no
//! line when the run is not one-cell, with its reason otherwise) is the
//! unit test `drive_selection` (`cli/src/main.rs`); end to end, on the
//! spike at bb's defaults and on every brown-out board's references, it is
//! `make held-equiv` (nightly), which also compares the drives on every
//! committed reference.
//!
//! Tiers (ADR-003 Amendment 14): the refusals start no Renode and run in
//! `cargo-test`. The tests that start Renode (ten runs since held step
//! 3b: the spike's drives, the project's `run.json`, `bb test`'s runs) are
//! `#[ignore]`d and run by `make held-equiv` in the nightly tier, because
//! on the 4-CPU VM of held step 1 they took `cargo-test`'s addition past
//! HG1's 30 s budget; step 3's HG2 brings the CLI's held runs into `make
//! test`.
//!
//! Needs Renode and arm-none-eabi-gcc (`BB_REQUIRE_RENODE=1`: fail instead
//! of skip).

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::*;

fn bb() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bb"))
}

/// A scratch directory, removed when dropped.
struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("bb-renode-drive-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn outputs(dir: &Path) -> Vec<Vec<u8>> {
    ["nets.csv", "nets.vcd", "events.jsonl"]
        .iter()
        .map(|f| std::fs::read(dir.join(f)).unwrap_or_else(|e| panic!("{f}: {e}")))
        .collect()
}

fn text(o: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

/// Run each command in its own thread (each starts its own Renode).
fn run_all(cmds: Vec<Command>) -> Vec<Output> {
    let handles: Vec<_> = cmds
        .into_iter()
        .map(|mut c| std::thread::spawn(move || c.output().expect("spawn bb")))
        .collect();
    handles.into_iter().map(|h| h.join().unwrap()).collect()
}

/// The held engine's summary line for a fresh run of `cells` one-cell
/// grants at the default K (ADR-003 Amendment 13).
fn held_summary(cells: u64) -> String {
    format!(
        "U1: held drive: mode=held k=1000 holds={cells} chunks={} registrations=1 stray=1 \
         reconnects=0 resets=0 (ADR-003 Amendment 13)",
        cells.div_ceil(1000)
    )
}

/// The spike for 10 ms (1 000 cells) into `out`, with `args`; no pool.
fn spike(elf: &Path, out: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(bb());
    c.current_dir(repo())
        .arg("run")
        .args(["--netlist", "examples/spike/board.cir", "--firmware"])
        .arg(elf)
        .args(["--target", "U1", "--for", "10ms", "--probe", "net:LED_A"])
        .args(args)
        .arg("--out")
        .arg(out)
        .env_remove("BB_RENODE_POOL");
    c
}

/// The spike's one-cell run in each drive, and with no `--renode-drive`
/// (the default, `auto`): the same outputs, the held summary, a fresh
/// Renode whatever the pool (nightly, `make held-equiv`).
#[test]
#[ignore = "starts Renode four times; run by `make held-equiv` (nightly)"]
fn board_file_drives() {
    if !have_renode() {
        return;
    }
    let Some(elf) = spike_elf() else { return };
    let t = Tmp::new("spike");
    let d = |n: &str| t.0.join(n);
    let one = ["--max-quantum", "10us"];
    let mut held = spike(
        &elf,
        &d("held"),
        &[&one[..], &["--renode-drive", "held"]].concat(),
    );
    // A pool that does not exist: a held run never asks it.
    held.env("BB_RENODE_POOL", t.0.join("no-such-pool.sock"));
    let o = run_all(vec![
        spike(
            &elf,
            &d("rf"),
            &[&one[..], &["--renode-drive", "run-for"]].concat(),
        ),
        held,
        spike(
            &elf,
            &d("auto"),
            &[&one[..], &["--renode-drive", "auto"]].concat(),
        ),
        spike(&elf, &d("default"), &one),
    ]);
    for (name, o) in ["rf", "held", "auto", "default"].iter().zip(&o) {
        let (so, se) = text(o);
        assert!(o.status.success(), "{name}: {so}{se}");
    }
    let rf = outputs(&d("rf"));
    let summary = held_summary(1000);
    for (name, o) in [("held", &o[1]), ("auto", &o[2]), ("default", &o[3])] {
        // The whole events.jsonl too: every grant is one cell in both.
        assert!(
            outputs(&d(name)) == rf,
            "{name}: outputs differ from run-for"
        );
        let (so, se) = text(o);
        assert!(se.contains(&summary), "{name}: no held summary in {se}");
        assert!(so.contains("bb run: renode: started fresh"), "{name}: {so}");
    }
    let (_, se) = text(&o[1]);
    assert!(se.contains("a held run never leases"), "{se}");
    let (so, se) = text(&o[0]);
    assert!(
        !se.contains("held drive:") && !se.contains("Renode drive"),
        "rf: {se}"
    );
    assert!(!so.contains("held drive:"), "rf: {so}");
}

/// Refused before any engine starts and any output is written (no Renode
/// starts here: `cargo-test`).
#[test]
fn board_file_refusals() {
    if !have_renode() {
        return;
    }
    let Some(elf) = spike_elf() else { return };
    let t = Tmp::new("spike-refusals");
    let d = |n: &str| t.0.join(n);
    let one = ["--max-quantum", "10us"];
    for (name, args, why) in [
        (
            "held10",
            vec!["--renode-drive", "held"],
            "a grant may be longer than one lattice cell",
        ),
        (
            "gdb",
            vec![
                "--max-quantum",
                "10us",
                "--renode-drive",
                "held",
                "--gdb",
                "0",
            ],
            "--gdb keeps the run-for drive",
        ),
    ] {
        let o = spike(&elf, &d(name), &args).output().unwrap();
        let (so, se) = text(&o);
        assert!(!o.status.success(), "{name}: {so}{se}");
        assert!(
            se.contains(&format!("--renode-drive held: {why}"))
                && se.contains("ADR-003 Amendment 13"),
            "{name}: {se}"
        );
        assert!(!d(name).exists(), "{name}: an output directory was made");
        assert!(!se.contains("GDB: listening"), "{name}: {se}");
    }
    // The held drive's own configuration (the test knob K) is checked with
    // the predicate, before any output, under held and under auto when
    // auto would run held.
    for (name, drive) in [("k0-held", "held"), ("k0-auto", "auto")] {
        let mut c = spike(
            &elf,
            &d(name),
            &[&one[..], &["--renode-drive", drive]].concat(),
        );
        let o = c.env("BB_RENODE_HELD_CHUNK", "0").output().unwrap();
        let (so, se) = text(&o);
        assert!(!o.status.success(), "{name}: {so}{se}");
        assert!(
            se.contains(&format!(
                "--renode-drive {drive}: the held Renode drive: K = 0 cells per chunk"
            )),
            "{name}: {se}"
        );
        assert!(!d(name).exists(), "{name}: an output directory was made");
    }
    // --elaborate-only starts no engine and chooses no drive, so an
    // explicit held at bb's defaults is not refused there.
    let o = spike(
        &elf,
        &d("elab"),
        &["--renode-drive", "held", "--elaborate-only"],
    )
    .output()
    .unwrap();
    let (so, se) = text(&o);
    assert!(o.status.success(), "elab: {so}{se}");
    assert!(d("elab").join("deck.cir").exists(), "elab: {so}");
    let o = spike(&elf, &d("bad"), &["--renode-drive", "lockstep"])
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(
        text(&o).1.contains("expected auto, held or run-for"),
        "{}",
        text(&o).1
    );
    assert!(!d("bad").exists());
}

/// examples/feedback's firmware, built on demand.
fn feedback_elf() -> Option<PathBuf> {
    let dir = repo().join("examples/feedback/firmware");
    let ok = Command::new("make")
        .args(["-s", "-C"])
        .arg(&dir)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        skip("building the feedback firmware failed (run `make setup`)");
        return None;
    }
    Some(dir.join("build/feedback.elf"))
}

/// A project's run.json records the held drive, and only it, under `auto`
/// and under the default (nightly, `make held-equiv`).
#[test]
#[ignore = "starts Renode three times; run by `make held-equiv` (nightly)"]
fn project_run_json_names_the_held_drive_only() {
    if !have_renode() {
        return;
    }
    let Some(elf) = feedback_elf() else { return };
    let t = Tmp::new("project");
    // examples/bench: U1 drives the circuit and reads BTN (a feedback
    // loop), so --lookahead off makes every grant one cell.
    let run = |name: &str, args: &[&str]| {
        let mut c = Command::new(bb());
        c.current_dir(repo())
            .args(["run", "--project", "examples/bench"])
            .args([
                "--bench",
                "examples/bench/bench/digital-pwl.toml",
                "--image",
            ])
            .arg(format!("U1={}", elf.display()))
            .args(["--for", "10ms", "--lookahead", "off"])
            .args(args)
            .arg("--out")
            .arg(t.0.join(name))
            .env_remove("BB_RENODE_POOL");
        c
    };
    let o = run_all(vec![
        run("rf", &["--renode-drive", "run-for"]),
        run("auto", &["--renode-drive", "auto"]),
        run("default", &[]),
    ]);
    for o in &o {
        let (so, se) = text(o);
        assert!(o.status.success(), "{so}{se}");
    }
    for (name, o) in [("auto", &o[1]), ("default", &o[2])] {
        assert!(
            text(o).1.contains(&held_summary(1000)),
            "{name}: {}",
            text(o).1
        );
        assert!(
            outputs(&t.0.join("rf")) == outputs(&t.0.join(name)),
            "{name}"
        );
    }
    assert!(!text(&o[0]).1.contains("held drive:"));
    let rj = |n: &str| std::fs::read_to_string(t.0.join(n).join("run.json")).unwrap();
    let rf = rj("rf");
    assert!(!rf.contains("renode_drive"), "{rf}");
    // Canonical JSON: the key sorts before renode_quantum_fs, and before
    // renode_emulation_mode where the session got an emulation Mode line
    // (the Renode 1.17.1 trial: by default on 1.17.1, never on 1.17.0).
    let key = "\"renode_drive\":\"held\",";
    let next = if rf.contains("\"renode_emulation_mode\":") {
        "\"renode_emulation_mode\""
    } else {
        "\"renode_quantum_fs\""
    };
    for name in ["auto", "default"] {
        let held = rj(name);
        assert_eq!(held.matches(key).count(), 1, "{name}: {held}");
        assert!(held.contains(&format!("{key}{next}")), "{name}: {held}");
        assert_eq!(held.replace(key, ""), rf, "{name}");
    }
}

/// W2 binds the brown-out input #bor (ADR-003 Amendment 13, the static
/// brown-out rule): an explicit held is refused before any output (no
/// Renode starts). `auto`'s fallback on it is `make held-equiv`'s (above).
#[test]
fn brown_out_keeps_run_for() {
    if !have_renode() {
        return;
    }
    let t = Tmp::new("w2");
    let dms = repo().join("examples/dial-me-spinner");
    let run = |name: &str, drive: &str| {
        // Refused before any engine starts: Renode is never started here.
        Command::new(bb())
            .current_dir(repo())
            .args(["run", "--project", "examples/dial-me-spinner/w2"])
            .args(["--bench", "examples/dial-me-spinner/w2/bench/w2-old.toml"])
            .arg("--image")
            .arg(format!(
                "main:U10={}",
                dms.join("firmware/prebuilt/w2_old_rule.elf").display()
            ))
            .args([
                "--for",
                "1ms",
                "--max-quantum",
                "10us",
                "--renode-drive",
                drive,
            ])
            .arg("--out")
            .arg(t.0.join(name))
            .env_remove("BB_RENODE_POOL")
            .output()
            .unwrap()
    };
    let why = "a brown-out input (#bor) is bound, and a brown-out keeps the run-for drive";
    let o = run("held", "held");
    let (so, se) = text(&o);
    assert!(!o.status.success(), "{so}{se}");
    assert!(se.contains(&format!("--renode-drive held: {why}")), "{se}");
    assert!(!t.0.join("held").exists(), "an output directory was made");
}

/// `bb test`: a case's renode_drive (over `[defaults]`) reaches its run and
/// its reference (nightly, `make held-equiv`). (Which value wins over
/// `[defaults]` is the unit test `renode_drive_run_option` in
/// `cli/src/test_cmd.rs`; that the drives give byte-identical one-cell runs
/// is `board_file_drives`.)
#[test]
#[ignore = "starts Renode three times; run by `make held-equiv` (nightly)"]
fn bb_test_passes_the_drive() {
    if !have_renode() {
        return;
    }
    let Some(elf) = spike_elf() else { return };
    let t = Tmp::new("bbtest");
    let board = repo().join("examples/spike/board.cir");
    let file = t.0.join("t.toml");
    std::fs::write(
        &file,
        format!(
            r#"schema = "bb-test/0"
board = "{}"

[defaults]
for = "10ms"
probes = ["LED_A"]
targets = {{ U1 = "{}" }}
renode_drive = "auto"

[[case]]
name = "held"
max_quantum = "10us"
renode_drive = "held"

[[case]]
name = "long"
reference = true
"#,
            board.display(),
            elf.display()
        ),
    )
    .unwrap();
    let out = t.0.join("out");
    let o = Command::new(bb())
        .arg("test")
        .arg(&file)
        .arg("--out")
        .arg(&out)
        .args(["--pool", "off", "--jobs", "4"])
        .env_remove("BB_RENODE_POOL")
        .output()
        .unwrap();
    let (so, se) = text(&o);
    assert!(o.status.success(), "{so}{se}");
    let log = |n: &str| std::fs::read_to_string(out.join(format!("{n}.log"))).unwrap();
    let summary = held_summary(1000);
    // held, and long's one-cell reference (auto, from [defaults]), run
    // held; long itself (10 ms grants, auto) run-for.
    for n in ["held", "long-ref"] {
        assert!(log(n).contains(&summary), "{n}: {}", log(n));
    }
    assert!(
        !log("long").contains("held drive:"),
        "long: {}",
        log("long")
    );
    let tj = std::fs::read_to_string(out.join("test.json")).unwrap();
    assert!(tj.contains("equivalence"), "{tj}");
}

/// `bb test`: an explicit held on a case at bb's defaults reaches its run,
/// which is refused before any engine starts (`cargo-test`).
#[test]
fn bb_test_refuses_an_explicit_held() {
    if !have_renode() {
        return;
    }
    let Some(elf) = spike_elf() else { return };
    let t = Tmp::new("bbtest-refused");
    let board = repo().join("examples/spike/board.cir");
    let bad = t.0.join("bad.toml");
    std::fs::write(
        &bad,
        format!(
            r#"schema = "bb-test/0"
board = "{}"

[[case]]
name = "refused"
for = "10ms"
probes = ["LED_A"]
targets = {{ U1 = "{}" }}
renode_drive = "held"
"#,
            board.display(),
            elf.display()
        ),
    )
    .unwrap();
    let out = t.0.join("bad");
    let o = Command::new(bb())
        .arg("test")
        .arg(&bad)
        .arg("--out")
        .arg(&out)
        .args(["--pool", "off"])
        .env_remove("BB_RENODE_POOL")
        .output()
        .unwrap();
    assert!(!o.status.success());
    let l = std::fs::read_to_string(out.join("refused.log")).unwrap();
    assert!(
        l.contains("--renode-drive held: a grant may be longer than one lattice cell"),
        "{l}"
    );
}
