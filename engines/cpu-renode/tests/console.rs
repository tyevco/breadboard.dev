//! The Renode console driver (ADR-004 Part B, plan step 2) against a real
//! Renode 1.17.0: batches end at their sync line, errors are visible,
//! `Clear` disposes a machine, the output reaches the lease log, and the
//! External Control server's life cycle that the pool depends on. The
//! Renode 1.17.1 trial (never merged without an ADR) adds the emulation
//! mode's life cycle and the client's reconnect, each on whichever Renode
//! runs (`BB_RENODE`), and branches the one fact 1.17.1 changed.
//!
//! Needs Renode and the spike firmware like `blinky.rs`: with
//! `BB_REQUIRE_RENODE=1` a missing tool fails the test instead of skipping.

use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use bb_cpu_renode::console::{Console, COMMAND_ERROR};
use bb_cpu_renode::ec::{self, EcListener, RECONNECT_OK};
use bb_cpu_renode::protocol::Client;
use bb_cpu_renode::version::{self, EmulationMode, RenodeVersion};
use bb_cpu_renode::{find_renode, STM32F103_OFFLINE_REPL};

const T: Duration = Duration::from_secs(60);

fn skip(msg: &str) {
    let required = std::env::var("BB_REQUIRE_RENODE").is_ok_and(|v| v == "1");
    assert!(!required, "BB_REQUIRE_RENODE=1 but {msg}");
    eprintln!("SKIP: {msg}");
}

fn workdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bb-console-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn blinky() -> Option<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/spike/firmware");
    let ok = Command::new("make")
        .args(["-s", "-C"])
        .arg(&dir)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        skip("building the spike firmware failed (run `make setup`)");
        return None;
    }
    Some(std::fs::canonicalize(dir.join("build/blinky.elf")).unwrap())
}

fn console(dir: &std::path::Path) -> Option<Console> {
    console_version(dir).map(|(c, _)| c)
}

/// A console Renode and its release ([`version::resolve`]).
fn console_version(dir: &std::path::Path) -> Option<(Console, RenodeVersion)> {
    let Some(renode) = find_renode() else {
        skip("renode not installed (run `make setup`, or set BB_RENODE)");
        return None;
    };
    let v = version::resolve(&renode);
    eprintln!("Renode {v} ({})", renode.display());
    Some((
        Console::spawn(&renode, dir, T).expect("spawn console renode"),
        v,
    ))
}

fn port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A session like the engine's: the offline STM32F103, the blinky ELF, the
/// determinism settings and an External Control server.
fn session(dir: &std::path::Path, elf: &std::path::Path, port: u16) -> PathBuf {
    session_ending(
        dir,
        elf,
        &format!("session-{port}.resc"),
        &format!("emulation CreateExternalControlServer \"bb\" {port}\n"),
    )
}

/// The same session in `dir/name`, ending with `last` (empty: no External
/// Control line).
fn session_ending(dir: &std::path::Path, elf: &std::path::Path, name: &str, last: &str) -> PathBuf {
    let repl = dir.join("platform.repl");
    std::fs::write(&repl, STM32F103_OFFLINE_REPL).unwrap();
    let s = dir.join(name);
    std::fs::write(
        &s,
        format!(
            "mach create \"bb\"\n\
             machine LoadPlatformDescription @{}\n\
             sysbus LoadELF @{}\n\
             emulation SetSeed 0\n\
             emulation SetGlobalQuantum \"0.000010000\"\n\
             emulation SetGlobalSerialExecution true\n\
             emulation SetGlobalAdvanceImmediately true\n\
             logLevel 2\n\
             {last}",
            repl.display(),
            elf.display()
        ),
    )
    .unwrap();
    s
}

fn wait(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    f()
}

#[test]
fn batches_errors_clear_and_log() {
    let dir = workdir("batch");
    let Some(mut c) = console(&dir) else { return };
    // A batch ends at its sync line; the output holds the echo.
    let out = c.run(&["Clear"], T).unwrap();
    assert!(!out.contains(COMMAND_ERROR), "{out}");
    // A failing command inside an include is reported, and the console goes
    // on with the next batch.
    let bad = dir.join("bad.resc");
    std::fs::write(
        &bad,
        "mach create \"x\"\nmachine LoadPlatformDescription @/nonexistent/bb.repl\n",
    )
    .unwrap();
    let out = c.run(&[&format!("include @{}", bad.display())], T).unwrap();
    assert!(out.contains(COMMAND_ERROR), "{out}");
    // An unknown command is reported, the sync line after it still answers.
    let out = c.run(&["bb_no_such_command"], T).unwrap();
    assert!(
        out.contains("No such command or device: bb_no_such_command"),
        "{out}"
    );
    // Clear disposes the machine that the failed include created.
    let out = c.run(&["Clear"], T).unwrap();
    assert!(out.contains("x: Disposed"), "{out}");
    let out = c.run(&["mach"], T).unwrap();
    assert!(out.contains("No machine selected"), "{out}");
    // Log routing: the output goes to the lease's log while it is set.
    let log = dir.join("renode.log");
    c.set_log(Some(std::fs::File::create(&log).unwrap()));
    c.run(&["bb_logged_command"], T).unwrap();
    c.set_log(None);
    c.run(&["bb_not_logged"], T).unwrap();
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("bb_logged_command"), "{text}");
    assert!(!text.contains("bb_not_logged"), "{text}");
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the pool's end of lease relies on (ADR-004 Amendment 2): after the
/// client disconnects, Renode 1.17.0's server listens again on the same
/// port (`ExternalControlSocket.Disconnect(Unconnected)` restarts it, bound
/// to 0.0.0.0), and `Clear` with the server in that state releases it. A
/// second session in the same process gives the same time and pin state.
///
/// Renode 1.17.1 keeps the listening socket open while a client is
/// connected (it closes it only in `Disconnect`, 1.17.1
/// `ExternalControlSocket.cs:216-228`; 1.17.0 closes it on `Accept`), so
/// that one assertion is branched on the version: each keeps its fact. bb
/// itself runs Renode as the client (ADR-015 D5), so neither reaches a run.
#[test]
fn external_control_relisten_and_clear() {
    let Some(elf) = blinky() else { return };
    let dir = workdir("ec");
    let Some((mut c, v)) = console_version(&dir) else {
        return;
    };
    let mut first = None;
    for round in 0..2 {
        let p = port();
        let s = session(&dir, &elf, p);
        let out = c
            .run(
                &["Clear", "logLevel 1", &format!("include @{}", s.display())],
                T,
            )
            .unwrap();
        assert!(!out.contains(COMMAND_ERROR), "{out}");
        assert!(
            c.listening_ports().contains(&p),
            "server listens after the include"
        );
        let stream = TcpStream::connect(("127.0.0.1", p)).unwrap();
        let mut cl = Client::handshake(stream, T).unwrap();
        let md = cl.get_machine("bb").unwrap();
        let gpio = cl.get_gpio(md, "gpioPortA").unwrap();
        cl.gpio_register_event(gpio, 5, 0).unwrap();
        cl.run_for(20_000_000).unwrap();
        let t = cl.get_time().unwrap();
        let events = cl.take_events();
        assert_eq!(t, 20_000_000);
        if v < version::V1_17_1 {
            // Accepting closed the listening socket.
            assert!(
                !c.listening_ports().contains(&p),
                "no listener while connected"
            );
        } else {
            // 1.17.1 keeps it until the disconnect.
            assert!(
                c.listening_ports().contains(&p),
                "Renode {v}: the listener stays open while connected"
            );
        }
        cl.close();
        drop(cl);
        assert!(
            wait(Duration::from_secs(5), || c.listening_ports().contains(&p)),
            "round {round}: Renode listens again after the disconnect"
        );
        let out = c.run(&["Clear"], T).unwrap();
        assert!(!out.contains(COMMAND_ERROR), "{out}");
        assert!(
            wait(Duration::from_secs(5), || !c.listening_ports().contains(&p)),
            "round {round}: Clear releases the listener"
        );
        match &first {
            None => first = Some(events),
            Some(f) => assert_eq!(f, &events, "second session differs from the first"),
        }
    }
    assert!(c.listening_ports().is_empty(), "{:?}", c.listening_ports());
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The emulation mode in the monitor's Python, as one line.
const MODE_PY: &str = "python \"from Antmicro.Renode.Core import EmulationManager; \
print('bb-emulation-mode %s' % EmulationManager.Instance.CurrentEmulation.Mode)\"";

/// The mode [`MODE_PY`] printed (the echo of the command is skipped).
fn read_mode(c: &mut Console) -> String {
    let out = c.run(&[MODE_PY], T).unwrap();
    assert!(!out.contains(COMMAND_ERROR), "{out}");
    out.lines()
        .filter_map(|l| l.split_once("bb-emulation-mode ").map(|(_, m)| m.trim()))
        .find(|m| !m.starts_with('%'))
        .unwrap_or_else(|| panic!("no mode printed: {out:?}"))
        .to_string()
}

/// The Renode 1.17.1 trial: the session line bb writes
/// ([`version::mode_line`]) sets the mode, and `Clear` (a pool lease's
/// first command, ADR-004 "Lease") puts Renode's default back, so a leased
/// run gets only its own session's mode. On any Renode: 1.17.0 has the
/// same setter (1.17.0 `Emulation.cs:580-598`; 1.17.1 `:652-670`).
#[test]
fn emulation_mode_is_set_and_cleared() {
    let dir = workdir("mode");
    let Some(mut c) = console(&dir) else { return };
    assert_eq!(read_mode(&mut c), "SynchronizedIO", "Renode's default");
    let line = version::mode_line(Some(EmulationMode::SynchronizedTimers));
    let out = c.run(&[line.trim_end()], T).unwrap();
    assert!(!out.contains(COMMAND_ERROR), "{out}");
    assert_eq!(read_mode(&mut c), "SynchronizedTimers");
    let out = c.run(&["Clear"], T).unwrap();
    assert!(!out.contains(COMMAND_ERROR), "{out}");
    assert_eq!(read_mode(&mut c), "SynchronizedIO", "Clear resets the mode");
    let line = version::mode_line(Some(EmulationMode::SynchronizedIO));
    let out = c.run(&[line.trim_end()], T).unwrap();
    assert!(!out.contains(COMMAND_ERROR), "{out}");
    assert_eq!(read_mode(&mut c), "SynchronizedIO");
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

/// External Control threads of `pid` (what `ec::wait_ec_closed` counts).
fn ec_threads(pid: u32) -> usize {
    ec::ec_threads(std::path::Path::new(&format!("/proc/{pid}/task")))
}

/// The External Control client's reconnect as the engine and the pool do
/// it (ADR-004 Amendment 8, ADR-015 Amendment 2), with the command for the
/// Renode that runs ([`ec::reconnect_py`]: `RestartConnection` on 1.17.0,
/// the state reset and `StartConnection` on 1.17.1, the trial): two
/// `ExternalControl*` threads while connected and none once Renode has
/// disposed of the client (the names `ec::wait_ec_closed` relies on), one
/// client restarted, and PA5's events arriving once on the new connection
/// without being registered again. A reconnect sent while the client is
/// connected restarts nothing.
#[test]
fn external_control_client_reconnects() {
    let Some(elf) = blinky() else { return };
    let dir = workdir("client");
    let Some((mut c, v)) = console_version(&dir) else {
        return;
    };
    let pid = c.pid();
    let s = session_ending(&dir, &elf, "session-client.resc", "");
    let out = c
        .run(
            &["Clear", "logLevel 1", &format!("include @{}", s.display())],
            T,
        )
        .unwrap();
    assert!(!out.contains(COMMAND_ERROR), "{out}");
    let mut l = EcListener::bind().unwrap();
    // The command blocks the console until CHECK_VERSION is answered.
    c.send_line(&ec::create_client_line(l.port())).unwrap();
    let accept = |l: &mut EcListener| {
        l.accept_from(pid, Instant::now() + T, Duration::from_millis(1), || Ok(()))
            .unwrap()
    };
    let mut cl = Client::accept_reverse(accept(&mut l), T).unwrap();
    let md = cl.get_machine("bb").unwrap();
    let gpio = cl.get_gpio(md, "gpioPortA").unwrap();
    cl.gpio_register_event(gpio, 5, 0).unwrap();
    cl.run_for(120_000_000).unwrap();
    assert_eq!(cl.get_time().unwrap(), 120_000_000);
    let first = cl.take_events();
    assert!(
        wait(Duration::from_secs(5), || ec_threads(pid) == 2),
        "Renode {v}: {} External Control threads while connected, expected 2",
        ec_threads(pid)
    );
    let cmd = ec::reconnect_py(v);
    // Connected: nothing to restart (1.17.1's filter wants a disposed
    // client; 1.17.0's RestartConnection is not sent here, it would
    // restart a live connection).
    if v >= version::V1_17_1 {
        let out = c.run(&[cmd], T).unwrap();
        assert!(out.contains("bb-ec-reconnect 0"), "{out}");
    }
    cl.close();
    drop(cl);
    assert!(
        ec::wait_ec_closed(pid, Duration::from_secs(5)),
        "Renode {v}: the client's threads did not end ({} left)",
        ec_threads(pid)
    );
    assert_eq!(ec_threads(pid), 0);
    let out = c.run(&[cmd], T).unwrap();
    assert!(
        out.contains(RECONNECT_OK) && !out.contains(COMMAND_ERROR),
        "Renode {v}: {out}"
    );
    let mut cl = Client::reverse(accept(&mut l), T).unwrap();
    // Descriptors belong to the handlers: fetched again, as the engine does.
    cl.get_machine("bb").unwrap();
    cl.run_for(120_000_000).unwrap();
    assert_eq!(cl.get_time().unwrap(), 240_000_000);
    let second = cl.take_events();
    assert!(
        wait(Duration::from_secs(5), || ec_threads(pid) == 2),
        "Renode {v}: {} External Control threads after the reconnect",
        ec_threads(pid)
    );
    // SysTick toggles PA5 every 50 ms: two edges in each 120 ms window,
    // each reported once, alternating from where the first window ended.
    let last = first.last().expect("PA5 edges before the reconnect");
    assert_eq!(second.len(), 2, "Renode {v}: {second:?} after {first:?}");
    for (k, e) in second.iter().enumerate() {
        assert_eq!(e.descriptor, 0);
        assert!(e.time_ns > 120_000_000 && e.time_ns <= 240_000_000, "{e:?}");
        assert_eq!(e.state, (k % 2 == 0) != last.state, "{second:?}");
    }
    assert!(second[0].time_ns < second[1].time_ns, "{second:?}");
    cl.close();
    drop(cl);
    assert!(ec::wait_ec_closed(pid, Duration::from_secs(5)));
    let out = c.run(&["Clear"], T).unwrap();
    assert!(!out.contains(COMMAND_ERROR), "{out}");
    assert_eq!(ec_threads(pid), 0);
    assert!(c.listening_ports().is_empty(), "{:?}", c.listening_ports());
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}
