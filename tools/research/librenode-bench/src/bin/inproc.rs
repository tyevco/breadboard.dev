//! Renode 1.17.1 in this process through librenode (DNNE native interface):
//! the spike's blinky driven by in-process External Control requests.
//!
//! ```text
//! inproc runfor  --cells N --warm W --out <json> --edges <file>
//! inproc held    --cells N --warm W --out <json> --edges <file>
//! inproc coexist --order ngspice-only|ngspice-first|renode-first --cells N
//!                --dir <dir> [--edges-in <file>]
//! inproc probe   --order renode-only|ngspice-first|renode-first --dir <dir>
//! ```
use std::ffi::{c_char, c_void, CStr, CString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use librenode_bench::*;

type ReqHandler = unsafe extern "C" fn(*mut c_void, *const u8, u32, *mut c_void);
type RespHandler = unsafe extern "C" fn(*mut c_void, *const u8, u32);

// librenode.h (Renode 1.17.1, platform-lib/linux-x64): RenodeStatus is a C
// enum (int): 0 success, 1 command error, 2 quit requested, -1 exception.
extern "C" {
    fn renode_init(script: *const c_char, telnet: i32, robot: i32) -> i32;
    fn renode_exec_command(cmd: *const c_char) -> i32;
    fn renode_exec_command_ex(
        cmd: *const c_char,
        out: *mut c_char,
        out_size: i32,
        err: *mut c_char,
        err_size: i32,
    ) -> i32;
    fn renode_external_control_open(
        name: *const c_char,
        handler: ReqHandler,
        ctx: *mut c_void,
        serialize: u8,
        ep: *mut *mut c_void,
    ) -> i32;
    fn renode_external_control_request(
        ep: *mut c_void,
        msg: *const u8,
        size: u32,
        handler: RespHandler,
        ctx: *mut c_void,
    ) -> i32;
    fn renode_external_control_respond(token: *mut c_void, msg: *const u8, size: u32) -> i32;
    fn renode_external_control_close(ep: *mut c_void) -> i32;
}

/// What the request handler (Renode -> host) writes. Reached only through
/// the raw pointer handed to Renode; main reads it between requests.
struct Ctx {
    main_tid: i64,
    foreign_tid: u64,
    cur_cell: u64,
    edges: Vec<Edge>,
    holds: Vec<Instant>,
    hold_ns: Vec<u64>,
    bad: Vec<String>,
    respond_failures: u64,
}

unsafe extern "C" fn on_request(ctx: *mut c_void, msg: *const u8, size: u32, token: *mut c_void) {
    let now = Instant::now();
    let c = &mut *(ctx as *mut Ctx);
    let m = std::slice::from_raw_parts(msg, size as usize);
    if gettid() != c.main_tid {
        c.foreign_tid += 1;
    }
    if m.len() < 3 {
        c.bad.push(format!("short request {m:?}"));
        return;
    }
    let cmd = u16::from_le_bytes([m[0], m[1]]);
    let ty = m[2];
    let data = &m[3..];
    let mut answer = [m[0], m[1], TYPE_SUCCESS];
    match (cmd, ty) {
        (CMD_TIME_ELAPSED, TYPE_EVENT_REQUEST) if data.len() == 12 => {
            c.holds.push(now);
            c.hold_ns.push(u64::from_le_bytes(data[4..12].try_into().unwrap()));
            c.cur_cell = c.holds.len() as u64 - 1;
        }
        (CMD_GPIO, TYPE_EVENT_REQUEST) => match parse_gpio_event(data) {
            Some((_, t, s)) => c.edges.push(Edge {
                time_ns: t,
                state: s,
                delivered_cell: c.cur_cell,
            }),
            None => c.bad.push(format!("bad GPIO event {data:?}")),
        },
        _ => {
            c.bad.push(format!("unexpected request cmd {cmd} type {ty}"));
            answer[2] = TYPE_INVALID;
        }
    }
    if renode_external_control_respond(token, answer.as_ptr(), 3) != 0 {
        c.respond_failures += 1;
    }
}

unsafe extern "C" fn on_response(ctx: *mut c_void, msg: *const u8, size: u32) {
    let v = &mut *(ctx as *mut Vec<u8>);
    v.clear();
    v.extend_from_slice(std::slice::from_raw_parts(msg, size as usize));
}

struct Renode {
    ep: *mut c_void,
    ctx: *mut Ctx,
    resp: Vec<u8>,
}

impl Renode {
    /// One request; the response payload's data on success.
    fn request(&mut self, p: &[u8]) -> Result<&[u8], String> {
        let rc = unsafe {
            renode_external_control_request(
                self.ep,
                p.as_ptr(),
                p.len() as u32,
                on_response,
                (&mut self.resp as *mut Vec<u8>).cast(),
            )
        };
        if rc != 0 {
            return Err(format!("renode_external_control_request returned {rc}"));
        }
        let r = &self.resp;
        if r.len() < 3 || r[0..2] != p[0..2] {
            return Err(format!("bad response {r:?} to {p:?}"));
        }
        if r[2] != TYPE_SUCCESS {
            return Err(format!(
                "command {} answered type {}: {}",
                u16::from_le_bytes([p[0], p[1]]),
                r[2],
                String::from_utf8_lossy(&r[3..])
            ));
        }
        Ok(&self.resp[3..])
    }

    fn ctx(&mut self) -> &mut Ctx {
        // Only between requests: Renode calls on_request only inside one.
        unsafe { &mut *self.ctx }
    }

    fn get_time(&mut self) -> Result<u64, String> {
        let d = self.request(&payload(CMD_GET_TIME, &0u64.to_le_bytes()))?;
        Ok(u64::from_le_bytes(d.try_into().map_err(|_| "GET_TIME size")?))
    }
}

fn exec(cmd: &str) -> (i32, String, String) {
    let c = CString::new(cmd).unwrap();
    let mut out = vec![0 as c_char; 1 << 16];
    let mut err = vec![0 as c_char; 1 << 16];
    let rc = unsafe {
        renode_exec_command_ex(
            c.as_ptr(),
            out.as_mut_ptr(),
            out.len() as i32,
            err.as_mut_ptr(),
            err.len() as i32,
        )
    };
    let s = |b: &[c_char]| unsafe { CStr::from_ptr(b.as_ptr()) }.to_string_lossy().trim().to_string();
    (rc, s(&out), s(&err))
}

fn exec_ok(cmd: &str) -> String {
    let (rc, out, err) = exec(cmd);
    if rc != 0 {
        eprintln!("inproc: `{cmd}` returned {rc}: {out} {err}");
        std::process::exit(3);
    }
    out
}

/// `python "exec(open(<file>).read())"` with `code` written to `file`.
fn python_file(file: &Path, code: &str) -> (i32, String, String) {
    std::fs::write(file, code).unwrap();
    exec(&format!("python \"exec(open('{}').read())\"", file.display()))
}

const RUNTIME_INFO_PY: &str = "import clr\nimport System\n\
print('runtime %s servergc %s gc %d %d %d' % (System.Environment.Version, \
System.Runtime.GCSettings.IsServerGC, System.GC.CollectionCount(0), \
System.GC.CollectionCount(1), System.GC.CollectionCount(2)))\n";

const GC_PY: &str = "import clr\nimport System\n\
System.GC.Collect()\nSystem.GC.WaitForPendingFinalizers()\nSystem.GC.Collect()\n\
print('forced gc %d %d %d' % (System.GC.CollectionCount(0), System.GC.CollectionCount(1), \
System.GC.CollectionCount(2)))\n";

const PROBE_PY: &str = "import clr\nimport System\n\
from System.Runtime.InteropServices import Marshal\n\
try:\n    v = Marshal.ReadInt32(System.IntPtr.Zero)\n    print('probe: no fault, read %d' % v)\n\
except System.Exception as e:\n    print('probe: caught %s' % e.GetType().FullName)\n";

/// Start Renode in this process, load bb's spike session, open an in-process
/// External Control endpoint and register the PA5 event. Returns the
/// endpoint and the startup instants (init, session, ready) from `t0`.
fn start_renode(t0: Instant, emode: Option<&str>) -> (Renode, [f64; 3]) {
    let rc = unsafe { renode_init(std::ptr::null(), -1, -1) };
    if rc != 0 {
        eprintln!("inproc: renode_init returned {rc}");
        std::process::exit(3);
    }
    let t_init = secs(t0);
    for l in session_lines(emode) {
        exec_ok(&l);
    }
    let t_session = secs(t0);
    let ctx = Box::into_raw(Box::new(Ctx {
        main_tid: gettid(),
        foreign_tid: 0,
        cur_cell: 0,
        edges: Vec::new(),
        holds: Vec::new(),
        hold_ns: Vec::new(),
        bad: Vec::new(),
        respond_failures: 0,
    }));
    let name = CString::new("bench").unwrap();
    let mut ep: *mut c_void = std::ptr::null_mut();
    let rc = unsafe { renode_external_control_open(name.as_ptr(), on_request, ctx.cast(), 0, &mut ep) };
    if rc != 0 {
        eprintln!("inproc: renode_external_control_open returned {rc}");
        std::process::exit(3);
    }
    let mut r = Renode {
        ep,
        ctx,
        resp: Vec::with_capacity(64),
    };
    let md = i32::from_le_bytes(
        r.request(&payload(CMD_GET_MACHINE, &get_machine_data("bb")))
            .unwrap()
            .try_into()
            .unwrap(),
    );
    let gpio = i32::from_le_bytes(
        r.request(&payload(CMD_GPIO, &gpio_instance_data(md, "gpioPortA")))
            .unwrap()
            .try_into()
            .unwrap(),
    );
    r.request(&payload(CMD_GPIO, &gpio_register_data(gpio, 5, 0)))
        .unwrap();
    (r, [t_init, t_session, secs(t0)])
}

fn stop_renode(r: &mut Renode) -> serde_json::Value {
    let close = unsafe { renode_external_control_close(r.ep) };
    let q = CString::new("quit").unwrap();
    let quit = unsafe { renode_exec_command(q.as_ptr()) };
    serde_json::json!({"close": close, "quit": quit})
}

fn self_maps() -> serde_json::Value {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let mut libs: Vec<&str> = maps
        .lines()
        .filter_map(|l| l.split_whitespace().nth(5))
        .filter(|p| {
            p.contains("librenode") || p.contains("libcoreclr") || p.contains("libngspice")
                || p.contains("translate-arm-m") || p.contains("libclrjit")
        })
        .collect();
    libs.sort();
    libs.dedup();
    serde_json::json!(libs)
}

fn bench(a: &Args, mode: &str) {
    let t0 = Instant::now();
    let load = loadavg();
    let warm = a.num("--warm", 2000);
    let cells = a.num("--cells", 20000);
    let total = warm + cells;
    let tiered_pgo = std::env::var("DOTNET_TieredPGO").ok();
    let emode = emulation_mode(a);
    let (mut r, startup) = start_renode(t0, emode.as_deref());
    let dir = PathBuf::from(a.get("--out").expect("--out")).with_extension("d");
    std::fs::create_dir_all(&dir).unwrap();
    let info_before = python_file(&dir.join("info.py"), RUNTIME_INFO_PY);
    let ru0 = rusage_self();
    let mut runfor_ns = Vec::with_capacity(cells as usize);
    let mut gettime_ns = Vec::with_capacity(cells as usize);
    let mut cell_ns = Vec::new();
    let t_loop = Instant::now();
    let mut errors: Vec<String> = Vec::new();
    let mut held_tail_ns: Option<u64> = None;
    match mode {
        "runfor" => {
            let run = payload(CMD_RUN_FOR, &CELL_NS.to_le_bytes());
            let gt = payload(CMD_GET_TIME, &0u64.to_le_bytes());
            for k in 0..total {
                r.ctx().cur_cell = k;
                let a0 = Instant::now();
                if let Err(e) = r.request(&run) {
                    errors.push(format!("cell {k}: {e}"));
                    break;
                }
                let a1 = Instant::now();
                let t = match r.request(&gt) {
                    Ok(d) => u64::from_le_bytes(d.try_into().unwrap()),
                    Err(e) => {
                        errors.push(format!("cell {k}: {e}"));
                        break;
                    }
                };
                let a2 = Instant::now();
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
        }
        "held" => {
            r.request(&payload(CMD_TIME_ELAPSED, &0i32.to_le_bytes()))
                .unwrap();
            let run = payload(CMD_RUN_FOR, &(total * CELL_NS).to_le_bytes());
            if let Err(e) = r.request(&run) {
                errors.push(e);
            }
            let end = Instant::now();
            let c = r.ctx();
            for (k, ns) in c.hold_ns.iter().enumerate() {
                if *ns != k as u64 * CELL_NS {
                    errors.push(format!("hold {k} at {ns} ns"));
                    break;
                }
            }
            if c.holds.len() as u64 != total + 1 {
                errors.push(format!("{} holds, expected {}", c.holds.len(), total + 1));
            }
            held_tail_ns = c.holds.last().map(|h| (end - *h).as_nanos() as u64);
            let all = held_cells(&c.holds);
            cell_ns = all.into_iter().skip(warm as usize).collect();
        }
        "free" => {
            // Renode's own cost per cell: one RUN_FOR over every cell, no
            // hold registered (the floor under the held drive).
            let run = payload(CMD_RUN_FOR, &(total * CELL_NS).to_le_bytes());
            let a0 = Instant::now();
            if let Err(e) = r.request(&run) {
                errors.push(e);
            }
            cell_ns.push((a0.elapsed().as_nanos() as u64) / total);
        }
        _ => unreachable!(),
    }
    let loop_s = secs(t_loop);
    let ru1 = rusage_self();
    let end_time = r.get_time();
    let info_after = python_file(&dir.join("info.py"), RUNTIME_INFO_PY);
    let mode_after = python_file(&dir.join("mode.py"), MODE_PY);
    let status = proc_status("self");
    let threads = thread_names();
    let maps = self_maps();
    let c = r.ctx();
    write_edges(Path::new(a.get("--edges").expect("--edges")), &c.edges);
    let out = serde_json::json!({
        "transport": "inproc",
        "mode": mode,
        "warm": warm,
        "cells": cells,
        "loadavg_before": load,
        "emulation_mode_arg": emode,
        "emulation_mode_after": mode_after.1,
        "dotnet_tieredpgo": tiered_pgo,
        "startup_s": {"init": startup[0], "session": startup[1], "ready": startup[2]},
        "cell": stats(&cell_ns),
        "runfor": stats(&runfor_ns),
        "gettime": stats(&gettime_ns),
        "loop_s": loop_s,
        "end_time_ns": end_time.as_ref().ok(),
        "end_time_expected_ns": total * CELL_NS,
        "edges": edges_json(&c.edges),
        "holds": c.holds.len(),
        "held_tail_us": held_tail_ns.map(|n| n as f64 / 1000.0),
        "handler_foreign_tid_calls": c.foreign_tid,
        "respond_failures": c.respond_failures,
        "bad": c.bad,
        "errors": errors,
        "rusage_before_loop": ru0,
        "rusage_after_loop": ru1,
        "status": status,
        "thread_count": threads.len(),
        "threads": threads,
        "maps": maps,
        "runtime_before": info_before.1,
        "runtime_after": info_after.1,
        "total_s": secs(t0),
    });
    let ok = errors.is_empty() && c.bad.is_empty() && end_time == Ok(total * CELL_NS);
    let mut f = std::fs::File::create(a.get("--out").unwrap()).unwrap();
    writeln!(f, "{out}").unwrap();
    let stop = stop_renode(&mut r);
    println!("{}", serde_json::json!({"ok": ok, "stop": stop, "median_cell_us": out["cell"]["median_us"]}));
    std::io::stdout().flush().unwrap();
    std::process::exit(if ok { 0 } else { 1 });
}

// ---------------------------------------------------------------------------
// Coexistence with libngspice
// ---------------------------------------------------------------------------

fn sig_name(s: i32) -> String {
    let rt = libc::SIGRTMIN();
    match s {
        libc::SIGSEGV => "SEGV".into(),
        libc::SIGBUS => "BUS".into(),
        libc::SIGILL => "ILL".into(),
        libc::SIGFPE => "FPE".into(),
        libc::SIGTRAP => "TRAP".into(),
        libc::SIGABRT => "ABRT".into(),
        libc::SIGINT => "INT".into(),
        libc::SIGQUIT => "QUIT".into(),
        libc::SIGTERM => "TERM".into(),
        libc::SIGHUP => "HUP".into(),
        libc::SIGCHLD => "CHLD".into(),
        libc::SIGPIPE => "PIPE".into(),
        libc::SIGCONT => "CONT".into(),
        libc::SIGUSR1 => "USR1".into(),
        libc::SIGUSR2 => "USR2".into(),
        s if s >= rt => format!("RTMIN+{}", s - rt),
        s => format!("{s}"),
    }
}

fn sig_dump() -> serde_json::Value {
    let rt = libc::SIGRTMIN();
    let sigs = [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGTRAP,
        libc::SIGABRT,
        libc::SIGINT,
        libc::SIGQUIT,
        libc::SIGTERM,
        libc::SIGHUP,
        libc::SIGCHLD,
        libc::SIGPIPE,
        libc::SIGCONT,
        libc::SIGUSR1,
        libc::SIGUSR2,
        rt,
        rt + 1,
        rt + 2,
        rt + 3,
    ];
    let mut m = serde_json::Map::new();
    for s in sigs {
        let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
        unsafe { libc::sigaction(s, std::ptr::null(), &mut old) };
        let h = old.sa_sigaction;
        let who = match h {
            0 => "SIG_DFL".to_string(),
            1 => "SIG_IGN".to_string(),
            _ => {
                let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
                if unsafe { libc::dladdr(h as *const c_void, &mut info) } != 0 {
                    let f = if info.dli_fname.is_null() {
                        "?".into()
                    } else {
                        unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy().into_owned()
                    };
                    let f = f.rsplit('/').next().unwrap_or("").to_string();
                    let sym = if info.dli_sname.is_null() {
                        format!("+{:#x}", h - info.dli_fbase as usize)
                    } else {
                        unsafe { CStr::from_ptr(info.dli_sname) }.to_string_lossy().into_owned()
                    };
                    format!("{f}:{sym}")
                } else {
                    format!("{h:#x}")
                }
            }
        };
        let fl = old.sa_flags;
        let mut names = Vec::new();
        for (bit, n) in [
            (libc::SA_SIGINFO, "SIGINFO"),
            (libc::SA_ONSTACK, "ONSTACK"),
            (libc::SA_RESTART, "RESTART"),
            (libc::SA_NODEFER, "NODEFER"),
            (libc::SA_RESETHAND, "RESETHAND"),
        ] {
            if fl & bit != 0 {
                names.push(n);
            }
        }
        m.insert(sig_name(s), serde_json::json!(format!("{who} [{}]", names.join("|"))));
    }
    serde_json::Value::Object(m)
}

fn rc_engine(cells: u64) -> bb_analog_ngspice::NgspiceEngine {
    use bb_analog_ngspice::{Drive, InputBinding, NgspiceConfig, NgspiceEngine};
    use bbcore::{DigitalOut, Level, Time};
    let body = "R1 PA5 OUT 1k\nC1 OUT 0 100n\n.options RELTOL=1e-5 VNTOL=1e-8 ABSTOL=1e-13\n";
    let l = Time::from_ns(CELL_NS);
    let mut cfg = NgspiceConfig::new(body, Time::from_ns(cells * CELL_NS), l);
    cfg.lattice = Some(l);
    cfg.inputs.push(InputBinding {
        pin: "PA5".into(),
        source: "V_PA5".into(),
        drive: Drive::Digital {
            model: DigitalOut::STM32_GPIO_3V3,
            initial: Level::Low,
        },
        glue_node: Some("PA5".into()),
    });
    cfg.probes = vec!["OUT".into(), "PA5".into()];
    NgspiceEngine::new(cfg).expect("ngspice engine")
}

fn read_edges(p: &str) -> Vec<(u64, bool)> {
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .map(|l| {
            let mut it = l.split_whitespace();
            (
                it.next().unwrap().parse().unwrap(),
                it.next().unwrap() == "1",
            )
        })
        .collect()
}

fn coexist(a: &Args) {
    use bbcore::{Engine, Level, PinSignal, PinSignals, Time, Transition};
    let t0 = Instant::now();
    let order = a.get("--order").expect("--order").to_string();
    let cells = a.num("--cells", 22000);
    let dir = PathBuf::from(a.get("--dir").expect("--dir"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut dumps = serde_json::Map::new();
    dumps.insert("0-start".into(), sig_dump());
    let mut eng = None;
    if order == "ngspice-first" || order == "ngspice-only" {
        eng = Some(rc_engine(cells));
        dumps.insert("1-after-ngspice".into(), sig_dump());
    }
    let mut renode = None;
    if order != "ngspice-only" {
        let (r, _) = start_renode(t0, emulation_mode(a).as_deref());
        renode = Some(r);
        dumps.insert("2-after-renode".into(), sig_dump());
    }
    if order == "renode-first" {
        eng = Some(rc_engine(cells));
        dumps.insert("3-after-ngspice".into(), sig_dump());
    }
    let mut eng = eng.unwrap();
    let file_edges = a.get("--edges-in").map(read_edges).unwrap_or_default();
    let csv_path = dir.join(format!("{order}.csv"));
    let mut csv = std::io::BufWriter::new(std::fs::File::create(&csv_path).unwrap());
    writeln!(csv, "t_fs,OUT,PA5").unwrap();
    writeln!(
        csv,
        "0,{:.9e},{:.9e}",
        eng.voltage("OUT").unwrap(),
        eng.voltage("PA5").unwrap()
    )
    .unwrap();
    let mut base: PinSignals = [("PA5".to_string(), PinSignal::digital(Level::Low, Time::ZERO))]
        .into_iter()
        .collect();
    let run = payload(CMD_RUN_FOR, &CELL_NS.to_le_bytes());
    let mut seen = 0usize;
    let mut errors: Vec<String> = Vec::new();
    let mut gc = serde_json::Value::Null;
    let mut threads_mid = Vec::new();
    let mut applied: Vec<(u64, bool)> = Vec::new();
    let warm = a.num("--warm", 2000);
    let mut renode_ns: Vec<u64> = Vec::new();
    let mut spice_ns: Vec<u64> = Vec::new();
    let mut cell_ns: Vec<u64> = Vec::new();
    let t_loop = Instant::now();
    let mut ru0 = serde_json::Value::Null;
    for k in 0..cells {
        if k == warm {
            ru0 = rusage_self();
        }
        let c0 = Instant::now();
        let now_ns = k * CELL_NS;
        let g_ns = now_ns + CELL_NS;
        // (stamp ns, level, reported fs): bb's lattice +1 fs rule
        // (engines/cpu-renode/src/lib.rs, "Edges"): a stamp on a lattice
        // point is reported 1 fs after it, any other stamp exactly.
        let fs_of = |s: u64| -> u64 { s * 1_000_000 + u64::from(s % CELL_NS == 0) };
        let mut new: Vec<(u64, bool, u64)> = Vec::new();
        if let Some(r) = renode.as_mut() {
            r.ctx().cur_cell = k;
            if let Err(e) = r.request(&run) {
                errors.push(format!("cell {k}: {e}"));
                break;
            }
            let c = r.ctx();
            for e in &c.edges[seen..] {
                new.push((e.time_ns, e.state, fs_of(e.time_ns)));
            }
            seen = c.edges.len();
        } else {
            new.extend(
                file_edges
                    .iter()
                    .map(|(t, s)| (*t, *s, fs_of(*t)))
                    .filter(|(_, _, f)| now_ns * 1_000_000 < *f && *f <= g_ns * 1_000_000),
            );
        }
        for (t, _, f) in &new {
            if *f <= now_ns * 1_000_000 || *f > g_ns * 1_000_000 {
                errors.push(format!("edge stamped {t} ns delivered in cell ({now_ns}, {g_ns}] ns"));
            }
        }
        let c1 = Instant::now();
        if k == cells / 2 {
            if renode.is_some() {
                let (rc, out, err) = python_file(&dir.join(format!("{order}-gc.py")), GC_PY);
                gc = serde_json::json!({"rc": rc, "out": out, "err": err});
            }
            threads_mid = thread_names();
        }
        let c2 = Instant::now();
        if !new.is_empty() {
            let trace: Vec<Transition> = new
                .iter()
                .map(|(_, s, f)| {
                    let tt = Time::from_fs(*f);
                    let lv = if *s { Level::High } else { Level::Low };
                    Transition {
                        t: tt,
                        pin: "PA5".into(),
                        signal: PinSignal::digital(lv, tt),
                    }
                })
                .collect();
            if let Err(e) = eng.apply_input_trace(&base, &trace) {
                errors.push(format!("cell {k}: apply: {e}"));
                break;
            }
            for tr in &trace {
                base.insert(tr.pin.clone(), tr.signal);
            }
            applied.extend(new.iter().map(|(_, s, f)| (*f, *s)));
        }
        let g = Time::from_ns(g_ns);
        if let Err(e) = eng.advance_to(g) {
            errors.push(format!("cell {k}: ngspice: {e}"));
            break;
        }
        writeln!(
            csv,
            "{},{:.9e},{:.9e}",
            g.as_fs(),
            eng.sample("OUT", g).unwrap(),
            eng.sample("PA5", g).unwrap()
        )
        .unwrap();
        let c3 = Instant::now();
        if k >= warm && k != cells / 2 {
            renode_ns.push((c1 - c0).as_nanos() as u64);
            spice_ns.push((c3 - c2).as_nanos() as u64);
            cell_ns.push((c3 - c0).as_nanos() as u64);
        }
    }
    let loop_s = secs(t_loop);
    let ru1 = rusage_self();
    csv.flush().unwrap();
    drop(csv);
    let end_time = renode.as_mut().map(|r| r.get_time());
    dumps.insert("4-end".into(), sig_dump());
    let threads_end = thread_names();
    let edges: Vec<Edge> = match renode.as_mut() {
        Some(r) => r.ctx().edges.clone(),
        None => Vec::new(),
    };
    if renode.is_some() {
        write_edges(&dir.join(format!("{order}.edges")), &edges);
    }
    let out = serde_json::json!({
        "order": order,
        "cells": cells,
        "loadavg_before": loadavg(),
        "csv": csv_path,
        "solver_points": eng.solver_points(),
        "loop_s": loop_s,
        "cell": stats(&cell_ns),
        "renode_runfor": stats(&renode_ns),
        "ngspice": stats(&spice_ns),
        "rusage_before_loop": ru0,
        "rusage_after_loop": ru1,
        "applied_edges": applied,
        "edges": edges_json(&edges),
        "end_time_ns": end_time.map(|t| t.ok()),
        "gc": gc,
        "errors": errors,
        "sigactions": dumps,
        "threads_mid": threads_mid,
        "threads_end": threads_end,
        "maps": self_maps(),
        "status": proc_status("self"),
        "wall_s": secs(t0),
        "handler_foreign_tid_calls": renode.as_mut().map(|r| r.ctx().foreign_tid),
        "bad": renode.as_mut().map(|r| r.ctx().bad.clone()),
    });
    std::fs::write(dir.join(format!("{order}.json")), format!("{out:#}\n")).unwrap();
    let stop = renode.as_mut().map(stop_renode);
    println!(
        "{}",
        serde_json::json!({"order": out["order"], "errors": out["errors"], "stop": stop})
    );
    std::io::stdout().flush().unwrap();
    std::process::exit(if out["errors"].as_array().unwrap().is_empty() { 0 } else { 1 });
}

/// The fault probe: initialise in `order`, then make managed code read
/// address 0 (CoreCLR turns the SIGSEGV into an exception only if its
/// handler is still installed with SA_SIGINFO).
fn probe(a: &Args) {
    let t0 = Instant::now();
    let order = a.get("--order").expect("--order").to_string();
    let dir = PathBuf::from(a.get("--dir").expect("--dir"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut keep = None;
    if order == "ngspice-first" {
        keep = Some(rc_engine(10));
    }
    let _ = start_renode(t0, emulation_mode(a).as_deref());
    if order == "renode-first" {
        // `--restore`: save every signal's action before ngSpice_Init and
        // put it back after (the workaround for its signal() round trip).
        let restore = a.0.iter().any(|x| x == "--restore");
        let sigs: Vec<i32> = (1..libc::SIGRTMAX())
            .filter(|s| *s != libc::SIGKILL && *s != libc::SIGSTOP)
            .collect();
        let saved: Vec<(i32, libc::sigaction)> = sigs
            .iter()
            .map(|s| {
                let mut o: libc::sigaction = unsafe { std::mem::zeroed() };
                unsafe { libc::sigaction(*s, std::ptr::null(), &mut o) };
                (*s, o)
            })
            .collect();
        keep = Some(rc_engine(10));
        if restore {
            for (s, o) in &saved {
                unsafe { libc::sigaction(*s, o, std::ptr::null_mut()) };
            }
            println!("probe {order}: restored {} signal actions after ngSpice_Init", saved.len());
        }
    }
    let before = sig_dump();
    println!("probe {order}: SEGV before = {} ILL before = {}", before["SEGV"], before["ILL"]);
    std::io::stdout().flush().unwrap();
    let (rc, out, err) = python_file(&dir.join(format!("probe-{order}.py")), PROBE_PY);
    println!("probe {order}: rc {rc} out {out:?} err {err:?}");
    std::io::stdout().flush().unwrap();
    drop(keep);
    std::process::exit(0);
}

fn main() {
    let a = Args::from_env();
    match a.pos(1) {
        Some(m @ ("runfor" | "held" | "free")) => bench(&a, &m.to_string()),
        Some("coexist") => coexist(&a),
        Some("probe") => probe(&a),
        _ => {
            eprintln!("usage: inproc runfor|held|coexist|probe ...");
            std::process::exit(2);
        }
    }
}
