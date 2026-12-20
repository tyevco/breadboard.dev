//! The same spike session driven over External Control (TCP), as bb's
//! engine drives it: Renode connects out to a 127.0.0.1 listener
//! (`CreateExternalControlClient`), and bb's own `protocol::Client` sends
//! the requests.
//!
//! ```text
//! tcp runfor|held --cells N --warm W --out <json> --edges <file>
//! ```
//! The launcher is `$BB_RENODE` (bb's lookup, `find_renode`).
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use bb_cpu_renode::ec::{create_client_line, EcListener};
use bb_cpu_renode::protocol::{Client, Held};
use librenode_bench::*;

const RUNTIME_INFO_PY: &str = "import clr\nimport System\n\
print('runtime %s servergc %s gc %d %d %d' % (System.Environment.Version, \
System.Runtime.GCSettings.IsServerGC, System.GC.CollectionCount(0), \
System.GC.CollectionCount(1), System.GC.CollectionCount(2)))\n";

fn take(client: &mut Client, edges: &mut Vec<Edge>, cell: u64) {
    for e in client.take_events() {
        edges.push(Edge {
            time_ns: e.time_ns,
            state: e.state,
            delivered_cell: cell,
        });
    }
}

/// Send a python file to the monitor through stdin and wait for its line
/// (starting with `prefix`) in the log.
fn monitor_python(
    stdin: &mut std::process::ChildStdin,
    log: &Path,
    file: &Path,
    code: &str,
    prefix: &str,
    skip: usize,
) -> Option<String> {
    std::fs::write(file, code).ok()?;
    writeln!(stdin, "python \"exec(open('{}').read())\"", file.display()).ok()?;
    stdin.flush().ok()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let s = std::fs::read_to_string(log).unwrap_or_default();
        let hits: Vec<&str> = s.lines().filter(|l| l.contains(prefix)).collect();
        if hits.len() > skip {
            return Some(hits[skip].trim().to_string());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

fn main() {
    let a = Args::from_env();
    let mode = a.pos(1).expect("runfor|held").to_string();
    assert!(mode == "runfor" || mode == "held", "runfor|held");
    let t0 = Instant::now();
    let load = loadavg();
    let warm = a.num("--warm", 2000);
    let cells = a.num("--cells", 20000);
    let total = warm + cells;
    let out_path = PathBuf::from(a.get("--out").expect("--out"));
    let dir = out_path.with_extension("d");
    std::fs::create_dir_all(&dir).unwrap();
    let renode = bb_cpu_renode::find_renode().expect("no renode launcher ($BB_RENODE)");
    let renode_canon = std::fs::canonicalize(&renode).unwrap();

    let mut lst = EcListener::bind().unwrap();
    let emode = emulation_mode(&a);
    let mut script = session_lines(emode.as_deref()).join("\n");
    script.push('\n');
    script.push_str(&create_client_line(lst.port()));
    script.push('\n');
    let script_path = dir.join("session.resc");
    std::fs::write(&script_path, script).unwrap();
    let log_path = dir.join("renode.log");
    let log = std::fs::File::create(&log_path).unwrap();

    let t_spawn = Instant::now();
    let mut child = bb_cpu_renode::renode_command(&renode)
        .args(["--disable-xwt", "--plain", "--console", "--port", "-1"])
        .arg(&script_path)
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .expect("spawn renode");
    let pid = child.id();
    let mut stdin = child.stdin.take().unwrap();
    let stream = lst
        .accept_from(
            pid,
            Instant::now() + Duration::from_secs(120),
            Duration::from_millis(5),
            || Ok(()),
        )
        .expect("accept");
    let t_accept = secs(t_spawn);
    let mut client = Client::accept_reverse(stream, Duration::from_secs(60)).unwrap();
    let exe = std::fs::read_link(format!("/proc/{pid}/exe"))
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let md = client.get_machine("bb").unwrap();
    let gpio = client.get_gpio(md, "gpioPortA").unwrap();
    client.gpio_register_event(gpio, 5, 0).unwrap();
    let t_ready = secs(t_spawn);

    let ru0 = rusage_self();
    let rcpu0 = proc_cpu(pid);
    let mut edges: Vec<Edge> = Vec::new();
    let mut runfor_ns = Vec::with_capacity(cells as usize);
    let mut gettime_ns = Vec::with_capacity(cells as usize);
    let mut cell_ns = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut holds_n = 0usize;
    let mut held_tail_ns: Option<u64> = None;
    let t_loop = Instant::now();
    if mode == "runfor" {
        for k in 0..total {
            let a0 = Instant::now();
            if let Err(e) = client.run_for(CELL_NS) {
                errors.push(format!("cell {k}: {e}"));
                break;
            }
            let a1 = Instant::now();
            let t = match client.get_time() {
                Ok(t) => t,
                Err(e) => {
                    errors.push(format!("cell {k}: {e}"));
                    break;
                }
            };
            let a2 = Instant::now();
            take(&mut client, &mut edges, k);
            if t != (k + 1) * CELL_NS {
                errors.push(format!("cell {k}: GET_TIME {t}"));
                break;
            }
            if k >= warm {
                runfor_ns.push((a1 - a0).as_nanos() as u64);
                gettime_ns.push((a2 - a1).as_nanos() as u64);
                cell_ns.push((a2 - a0).as_nanos() as u64);
            }
        }
    } else {
        client.register_time_elapsed(0).unwrap();
        let mut holds: Vec<Instant> = Vec::with_capacity(total as usize + 1);
        let id = client.send_run_for(total * CELL_NS).unwrap();
        let end;
        loop {
            match client.next_held(id) {
                Ok(Held::Hold { mid, ns, .. }) => {
                    let now = Instant::now();
                    let k = holds.len() as u64;
                    take(&mut client, &mut edges, k.saturating_sub(1));
                    if ns != k * CELL_NS {
                        errors.push(format!("hold {k} at {ns} ns"));
                    }
                    holds.push(now);
                    client.ack_hold(mid).unwrap();
                }
                Ok(Held::RunForDone) => {
                    end = Instant::now();
                    let k = holds.len() as u64;
                    take(&mut client, &mut edges, k.saturating_sub(1));
                    break;
                }
                Err(e) => {
                    errors.push(format!("{e}"));
                    end = Instant::now();
                    break;
                }
            }
        }
        holds_n = holds.len();
        held_tail_ns = holds.last().map(|h| (end - *h).as_nanos() as u64);
        if holds_n as u64 != total + 1 {
            errors.push(format!("{holds_n} holds, expected {}", total + 1));
        }
        cell_ns = held_cells(&holds)
            .into_iter()
            .skip(warm as usize)
            .collect();
    }
    let loop_s = secs(t_loop);
    let ru1 = rusage_self();
    let rcpu1 = proc_cpu(pid);
    let end_time = client.get_time().ok();
    let rstatus = proc_status(&pid.to_string());
    let info = monitor_python(
        &mut stdin,
        &log_path,
        &dir.join("info.py"),
        RUNTIME_INFO_PY,
        "runtime ",
        0,
    );
    let mode_after = monitor_python(
        &mut stdin,
        &log_path,
        &dir.join("mode.py"),
        MODE_PY,
        "emulation mode ",
        0,
    );
    write_edges(Path::new(a.get("--edges").expect("--edges")), &edges);
    let ok = errors.is_empty() && end_time == Some(total * CELL_NS);
    let out = serde_json::json!({
        "transport": "tcp",
        "mode": mode,
        "warm": warm,
        "cells": cells,
        "loadavg_before": load,
        "emulation_mode_arg": emode,
        "emulation_mode_after": mode_after,
        "renode": renode.display().to_string(),
        "renode_canonical": renode_canon.display().to_string(),
        "renode_exe": exe,
        "renode_pid": pid,
        "startup_s": {"accept": t_accept, "ready": t_ready},
        "cell": stats(&cell_ns),
        "runfor": stats(&runfor_ns),
        "gettime": stats(&gettime_ns),
        "loop_s": loop_s,
        "end_time_ns": end_time,
        "end_time_expected_ns": total * CELL_NS,
        "edges": edges_json(&edges),
        "holds": holds_n,
        "held_tail_us": held_tail_ns.map(|n| n as f64 / 1000.0),
        "errors": errors,
        "messages_sent": client.messages_sent(),
        "rusage_before_loop": ru0,
        "rusage_after_loop": ru1,
        "renode_cpu_before_loop": rcpu0,
        "renode_cpu_after_loop": rcpu1,
        "renode_status": rstatus,
        "client_status": proc_status("self"),
        "runtime_after": info,
        "total_s": secs(t0),
    });
    let mut f = std::fs::File::create(&out_path).unwrap();
    writeln!(f, "{out}").unwrap();
    client.close();
    let _ = child.kill();
    let _ = child.wait();
    drop(stdin);
    println!("{}", serde_json::json!({"ok": ok, "median_cell_us": out["cell"]["median_us"]}));
    std::process::exit(if ok { 0 } else { 1 });
}
