//! ADR-017 (the board inspector), passivity end to end: a short E1 run with
//! `--gdb 0 --gdb-wait off --inspect 0` and no debugger stop gives every
//! file of `--out` (`events.jsonl`, `nets.csv`, `nets.vcd`, `run.json`,
//! `deck.cir`) byte-identical to the same run without `--inspect`, while a
//! client reads the inspector's routes and requests `snapshot.json` in a
//! loop until the run ends. The listener is gone after the run.
//!
//! It starts Renode twice (fresh: `--gdb` never uses the pool), so it is
//! `#[ignore]` like the engine's stop view test (ADR-017 Budgets: no Renode
//! test joins `cargo-test`): `BB_REQUIRE_RENODE=1 cargo test -p bb-cli
//! --test inspect -- --ignored`. The full gate is `make inspect-api` (G4).

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

fn bb() -> &'static str {
    env!("CARGO_BIN_EXE_bb")
}

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of E1's project with its main board's schematic, at
/// `<tmp>/examples/dial-me-spinner` beside a `<tmp>/packages` link to the
/// first-party directory (so bb.lock's `path+` sources hold). The committed
/// project is never the argument of a run with GDB (ADR-017).
fn e1_copy() -> (Tmp, PathBuf) {
    let root = std::env::temp_dir().join(format!("bb-inspect-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let repo = common::repo();
    std::os::unix::fs::symlink(repo.join("packages"), root.join("packages")).unwrap();
    let from = repo.join("examples/dial-me-spinner");
    let d = root.join("examples/dial-me-spinner");
    for sub in ["bench", "kicad/main", "firmware/prebuilt"] {
        std::fs::create_dir_all(d.join(sub)).unwrap();
    }
    for f in ["bb.toml", "board.bbm", "bb.lock", "bench/cold.toml"] {
        std::fs::copy(from.join(f), d.join(f)).unwrap();
    }
    for e in std::fs::read_dir(from.join("kicad/main")).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with(".kicad_sch") || name.ends_with(".net") {
            std::fs::copy(&p, d.join("kicad/main").join(&name)).unwrap();
        }
    }
    std::fs::copy(
        from.join("firmware/prebuilt/led_rail.elf"),
        d.join("firmware/prebuilt/led_rail.elf"),
    )
    .unwrap();
    (Tmp(root), d)
}

fn args(d: &Path, out: &Path, inspect: bool) -> Vec<String> {
    let mut a: Vec<String> = [
        "run",
        "--project",
        &d.to_string_lossy(),
        "--bench",
        &d.join("bench/cold.toml").to_string_lossy(),
        "--for",
        "20ms",
        "--gdb",
        "0",
        "--gdb-wait",
        "off",
        "--out",
        &out.to_string_lossy(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if inspect {
        a.extend(["--inspect".to_string(), "0".to_string()]);
    }
    a
}

/// One GET on the inspector: `(status, headers, body)`.
fn get(port: u16, path: &str) -> Option<(u16, String, String)> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(15))).ok()?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").ok()?;
    let mut text = String::new();
    s.read_to_string(&mut text).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status = head.split(' ').nth(1)?.parse().ok()?;
    Some((status, head.to_string(), body.to_string()))
}

fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read(&p).unwrap(),
            )
        })
        .collect();
    v.sort();
    v
}

#[test]
#[ignore = "starts Renode twice; run with --ignored (ADR-017 G4 is make inspect-api)"]
fn inspect_without_a_stop_changes_no_output() {
    if !common::have_renode() {
        return;
    }
    let (_tmp, d) = e1_copy();
    let out0 = d.join("out-p0");
    let out1 = d.join("out-p1");
    let env = common::repo().join("packages");

    // P0: the same run without the inspector, in parallel.
    let p0 = Command::new(bb())
        .args(args(&d, &out0, false))
        .env("BB_FIRST_PARTY_PACKAGES", &env)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // P1: with the inspector; read its URL from stderr.
    let mut p1 = Command::new(bb())
        .args(args(&d, &out1, true))
        .env("BB_FIRST_PARTY_PACKAGES", &env)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(p1.stderr.take().unwrap());
    let mut stderr = String::new();
    let mut url = None;
    loop {
        let mut l = String::new();
        if err.read_line(&mut l).unwrap() == 0 {
            break;
        }
        stderr.push_str(&l);
        if let Some(u) = l.strip_prefix("bb run: inspector: http://127.0.0.1:") {
            // The line never matches GDB's `listening on` (gdb_gate.py and
            // the VS Code template take the GDB port from it).
            assert!(!l.contains("listening on"), "{l}");
            assert!(l.trim_end().ends_with("/ (read-only; ADR-017)"), "{l}");
            url = Some(u.split(' ').next().unwrap().to_string());
            break;
        }
    }
    let url = url.unwrap_or_else(|| panic!("no inspector URL on stderr:\n{stderr}"));
    let (port, rest) = url.split_once('/').unwrap();
    let port: u16 = port.parse().unwrap();
    let base = format!("/{rest}");
    assert_eq!(base.len(), 34, "/<32 hex>/: {base}");

    // The routes, while the run lasts.
    let (st, head, board) = get(port, &format!("{base}board.json")).expect("board.json");
    assert_eq!(st, 200, "{head}");
    assert!(head.contains("Content-Security-Policy: default-src 'none'"));
    assert!(!head.to_ascii_lowercase().contains("access-control"));
    let b = bbcore::cjson::Json::parse(&board).unwrap();
    assert_eq!(
        b.get("schema").unwrap().as_str(),
        Some("bb-inspect-board/0")
    );
    let pins = b.get("pins").unwrap().as_arr().unwrap();
    assert_eq!(pins.len(), 657);
    let boards = b.get("boards").unwrap().as_arr().unwrap();
    assert_eq!(
        boards[0].get("drawn").unwrap().as_bool(),
        Some(true),
        "{board:.400}"
    );
    let (st, _, svg) = get(port, &format!("{base}sheet/main/5.svg")).unwrap();
    assert_eq!(st, 200);
    assert!(svg.starts_with("<svg ") && svg.contains("class=\"pv\""));
    let (st, _, page) = get(port, &base).unwrap();
    assert_eq!(st, 200);
    assert!(page.contains("app.js"));
    assert_eq!(get(port, "/board.json").unwrap().0, 404, "no token");
    // The hammer: snapshot.json in a loop until the run ends.
    let mut snapshots = 0;
    let mut last = String::new();
    while let Some((st, head, body)) = get(port, &format!("{base}snapshot.json")) {
        assert_eq!(st, 200, "{head}");
        assert!(head.contains("X-Bb-Version: "), "{head}");
        let s = bbcore::cjson::Json::parse(&body).unwrap();
        assert_eq!(s.get("schema").unwrap().as_str(), Some("bb-inspect/0"));
        assert!(s.get("lag_fs").is_some());
        snapshots += 1;
        last = body;
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(snapshots >= 1, "no snapshot read while the run lasted");
    // The stream's rest, then the exit.
    let mut rest_err = String::new();
    err.read_to_string(&mut rest_err).unwrap();
    stderr.push_str(&rest_err);
    let o1 = p1.wait_with_output().unwrap();
    let o0 = p0.wait_with_output().unwrap();
    let so1 = String::from_utf8_lossy(&o1.stdout);
    assert!(o1.status.success(), "P1 failed:\n{so1}\n{stderr}");
    assert!(
        o0.status.success(),
        "P0 failed:\n{}{}",
        String::from_utf8_lossy(&o0.stdout),
        String::from_utf8_lossy(&o0.stderr)
    );
    assert!(stderr.contains("node vectors saved, at least"), "{stderr}");
    let answered = so1
        .lines()
        .find_map(|l| {
            l.strip_prefix("bb run: inspector: ")
                .and_then(|r| r.strip_suffix(" requests answered (reads only)"))
        })
        .unwrap_or_else(|| panic!("no inspector summary:\n{so1}"));
    let n: u64 = answered.parse().unwrap();
    assert!(n >= 4 + snapshots, "{n} answered, {snapshots} snapshots");
    // No stop: no debug mark, and the outputs are the run's without the
    // inspector, every file byte for byte, and no other file.
    assert!(so1.contains("no stop inside a slice and no write"), "{so1}");
    let (f0, f1) = (files(&out0), files(&out1));
    let names: Vec<&str> = f1.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "deck.cir",
            "events.jsonl",
            "nets.csv",
            "nets.vcd",
            "run.json"
        ]
    );
    assert_eq!(f0.len(), f1.len());
    for ((n0, b0), (n1, b1)) in f0.iter().zip(&f1) {
        assert_eq!(n0, n1);
        assert!(b0 == b1, "{n0} differs with --inspect");
    }
    assert!(!String::from_utf8_lossy(&f1[4].1).contains("inspect"));
    // The last snapshot the run served said where it was.
    assert!(last.contains("\"schema\":\"bb-inspect/0\""));
    // The listener is gone.
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}
