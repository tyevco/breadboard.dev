#!/usr/bin/env python3
"""The board inspector's gates (ADR-017 G4, G5): `bb run --gdb --inspect`.

    inspect_test.py api  --bb BB --gdb GDB --out DIR --work DIR
        (make inspect-api, in the nightly tier: ADR-017 approver decision 3)
    inspect_test.py test --bb BB --gdb GDB --out DIR --work DIR
                         [--repeats N] [--screens DIR] [--node NODE]
        (make inspect-test, local only: Playwright and Chromium)

Every run is E1 at the cold bench on a copy of the dial-me-spinner project
in --work, made like `scripts/dms_rail.sh prepare` (proj-ok, proj-wrong,
each image recorded with `bb flash`) plus the main board's seven
`.kicad_sch` sheets, so the inspector draws the schematic. A is `--assert
asserts/e1.toml --assert asserts/e1-rails.toml`; N probes every net of the
bench's [analog] nets that is neither GND nor among the project's [probes],
so every net in the scope is a column of nets.csv. The CPU is never pooled
(--gdb starts Renode fresh).

`api` (G4), five runs in parallel:

- P0: --gdb 0, 120 ms; GDB attaches at reset and detaches.
- P1: P0 with --inspect 0. While the CPU waits at reset, every route is
  fetched (the snapshot settled, `waiting` with a `reset` halt at 0, lag 0,
  its values equal to P1's nets.csv row 0) and the listener is probed;
  then GDB attaches and detaches while a client reads snapshot.json in a
  tight loop until the run ends (at least 200 reads and 50 exchanges, no
  failed read while the listener is open, the kernel's t_a advancing).
  PASSIVITY: P1's nets.csv, events.jsonl, nets.vcd and non-grant records
  equal tests/golden/dms-rail/ok-cold, every file of P1's --out equals
  P0's (run.json and deck.cir included) and there is no other file; no
  debug mark; the inspector's summary line; the port closed after the run.
  Reported, not gated: P1's simulation time and peak RSS against P0's
  (ADR-017 D5, G4; the runs are parallel, so the figures are indicative).
- B: --gdb 0 --inspect 0 A N, 80 ms; GDB: break regulator_disable,
  continue, a fetch, tbreak regulator_enable, continue, a fetch, delete,
  detach (scripts/inspect_fetch.py from GDB's shell). At the first stop:
  reason breakpoint, the PC GDB shows and its symbol, the grant and t_a,
  t_a <= t_h < grant end, every analog value equal to the uV to R's and to
  B's own nets.csv at t_a, the MCU levels and the pending list from B's
  pin_edge records, every pin with a value or a reason (every pin on an
  analog net with a value), the colours (LSW-3 in and its value, the rails
  in, VLED none, LSW-2 inactive, LED-DATA-V4's last instance), the debug
  mark. At the second: LSW-2 past its deadline and in, VLED in, the values
  equal to B's nets.csv.
- B0: B's session without --inspect and without the fetches: every file of
  B's --out equals B0's.
- R: no GDB, 80 ms, A N: every assertion of e1-rails.toml passes.

`test` (G5) runs `api`, then, in parallel:

- S: B's session with the deliberately violated tests/inspect/e1-red.toml
  added, and at each stop scripts/inspect_page.js loads the page in
  headless Chromium (its checks, and screenshots at deviceScaleFactor 2 of
  the page and of every sheet an expectation reads, in --screens): green
  (LED_DIN, VSYS by their assertions), red (+3V3 by 3V3-RED) and grey
  (VLED) pins, labels equal to the snapshot, no overlap, no console error;
- W, the negative control (proj-wrong): break regulator_disable, continue,
  tbreak gpio_nrfx_pin_configure, continue: LSW-3 out with failed_so_far,
  LED_DIN's pins red, VLED's with the settling mark, the page's checks, and
  the run's final LSW-3 record fail;
- T, an attach halt: --gdb-wait off, GDB attaches mid-run: reason attach,
  grant.from == t_a <= t_h < grant.to, lag = t_h - t_a, the pending list
  equal to the CPU's pin_edge records in (t_a, t_h], no mark, and the four
  committed hashes after detach (where the CPU parked is reported);
- the B session --repeats times (default 5): each stop's snapshot.json
  byte-identical across the repeats and B's.
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
import tomllib
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from decimal import Decimal
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROJ = ROOT / "examples/dial-me-spinner"
GOLD = ROOT / "tests/golden/dms-rail/ok-cold/outputs.sha256"
RED = ROOT / "tests/inspect/e1-red.toml"
A = ["--assert", str(PROJ / "asserts/e1.toml"), "--assert", str(PROJ / "asserts/e1-rails.toml")]
ELF = {"ok": "led_rail.elf", "wrong": "led_rail_wrong_order.elf"}
CPU = "U10"  # the CPU engine's name: its pin_edge drivers are U10.<pin>
MS = 10**12
FAILS = []
LOCK = threading.Lock()
RUNS = []  # every bb started, killed at the end if a failure left one waiting for its debugger


def ok(msg):
    with LOCK:
        print(f"inspect: PASS: {msg}", flush=True)


def bad(msg):
    with LOCK:
        print(f"inspect: FAIL: {msg}", flush=True)
        FAILS.append(msg)


def check(cond, msg, detail=""):
    if cond:
        ok(msg)
    else:
        bad(f"{msg}{': ' + detail if detail else ''}")
    return bool(cond)


def ms(fs):
    if fs is None:
        return "none"
    s = f"{Decimal(fs) / MS:f}"
    return (s.rstrip("0").rstrip(".") if "." in s else s) + " ms"


# --- The project copies ---------------------------------------------------------------------------


def prepare(bb, work):
    work.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, DMS_RAIL_WORK=str(work))
    with open(work / "prepare.log", "w") as log:
        subprocess.run(["bash", str(ROOT / "scripts/dms_rail.sh"), "prepare", bb], env=env, check=True,
                       stdout=log, stderr=subprocess.STDOUT)
    sheets = sorted((PROJ / "kicad/main").glob("*.kicad_sch"))
    for fw in ELF:
        for s in sheets:
            shutil.copy(s, work / f"proj-{fw}/kicad/main/")
    return len(sheets)


def extra_probes(proj):
    bench = tomllib.loads((proj / "bench/cold.toml").read_text())
    have = tomllib.loads((proj / "bb.toml").read_text())["probes"]["nets"]
    nets = [n for n in bench["analog"]["nets"] if n != "GND" and n not in have]
    return nets, [x for n in nets for x in ("--probe", f"net:{n}")]


# --- One bb run with GDB --------------------------------------------------------------------------


class Run:
    def __init__(self, a, name, fw, dur, extra=(), gdb=True, wait=True, inspect=False):
        self.a, self.name, self.fw = a, name, fw
        self.proj = a.work / f"proj-{fw}"
        self.elf = self.proj / "firmware/prebuilt" / ELF[fw]
        self.out = a.out / name
        if self.out.exists():
            shutil.rmtree(self.out)
        for f in a.out.glob(f"{name}.*"):
            if f.is_file():
                f.unlink()
        cmd = [a.bb, "run", "--project", str(self.proj), "--bench", str(self.proj / "bench/cold.toml"),
               "--for", dur, "--out", str(self.out), *extra]
        if gdb:
            cmd += ["--gdb", "0"] + ([] if wait else ["--gdb-wait", "off"])
        if inspect:
            cmd += ["--inspect", "0"]
        self.cmd = cmd
        self.port = self.url = None
        self.err = []
        self.ready = threading.Event()
        self.want_url = inspect
        self.t0 = time.monotonic()
        self.stdout = open(f"{self.out}.stdout", "w")
        self.p = subprocess.Popen(cmd, stdout=self.stdout, stderr=subprocess.PIPE, text=True)
        RUNS.append(self.p)
        threading.Thread(target=self._read_err, daemon=True).start()
        if gdb and not self.ready.wait(180):
            self.p.kill()
            raise RuntimeError(f"{name}: no GDB port")

    def _read_err(self):
        with open(f"{self.out}.stderr", "w") as log:
            for line in self.p.stderr:
                log.write(line)
                log.flush()
                self.err.append(line)
                m = re.search(r"listening on 127\.0\.0\.1:(\d+)", line)
                if m:
                    self.port = int(m.group(1))
                m = re.match(r"bb run: inspector: (http://127\.0\.0\.1:\d+/[0-9a-f]+/) ", line)
                if m:
                    self.url = m.group(1)
                if self.port and (self.url or not self.want_url):
                    self.ready.set()
        self.ready.set()

    def gdb(self, lines, tag="gdb"):
        script = Path(f"{self.out}.{tag}.gdb")
        script.write_text("\n".join(["set pagination off", "set confirm off", "set remotetimeout 60",
                                     f"target remote :{self.port}", *lines]) + "\n")
        with open(f"{self.out}.{tag}.log", "w") as log:
            g = subprocess.run([self.a.gdb, "-nx", "-batch", "-x", str(script), str(self.elf)],
                               stdout=log, stderr=subprocess.STDOUT, timeout=900)
        self.gdb_rc = g.returncode
        return Path(f"{self.out}.{tag}.log").read_text()

    def finish(self, timeout=900):
        try:
            self.rc = self.p.wait(timeout)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.rc = self.p.wait()
        self.wall = time.monotonic() - self.t0
        self.stdout.close()
        time.sleep(0.05)
        self.log = Path(f"{self.out}.stdout").read_text()
        return self

    def fetch(self, tag, svgs=False):
        """The GDB `shell` line that fetches the snapshot at a stop."""
        return (f"shell {sys.executable} {ROOT / 'scripts/inspect_fetch.py'} '{self.url}' "
                f"{self.a.out / 'snap'} {self.name}.{tag}{' --svgs' if svgs else ''}")

    def page(self, tag, screens):
        """The GDB `shell` line that checks the page at a stop (G5)."""
        sc = f" --screens {screens}" if screens else ""
        return (f"shell {self.a.node} {ROOT / 'scripts/inspect_page.js'} '{self.url}' "
                f"{self.a.out / 'page'} {self.name}.{tag}{sc} --dsf 2")

    def snap(self, tag):
        f = self.a.out / "snap" / f"{self.name}.{tag}.fetch.json"
        res = json.loads(f.read_text()) if f.exists() else {"ok": False, "why": "no fetch result"}
        body = (self.a.out / "snap" / f"{self.name}.{tag}.snapshot.json")
        return res, (json.loads(body.read_bytes()) if body.exists() else None)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def hashes(out):
    out = Path(out)
    ng = b"".join(l for l in (out / "events.jsonl").read_bytes().splitlines(keepends=True)
                  if b'"type":"grant"' not in l)
    h = {f: sha(out / f) for f in ("nets.csv", "events.jsonl", "nets.vcd")}
    h["non-grant-records"] = hashlib.sha256(ng).hexdigest()
    return h


def golden():
    return {l.split()[1]: l.split()[0] for l in GOLD.read_text().splitlines() if l.strip()}


def same_dirs(a, b):
    fa = sorted(p.name for p in Path(a).iterdir())
    fb = sorted(p.name for p in Path(b).iterdir())
    if fa != fb:
        return f"files {fa} against {fb}"
    diff = [f for f in fa if Path(a, f).read_bytes() != Path(b, f).read_bytes()]
    return f"differ: {diff}" if diff else None


def csv_at(out, t_fs):
    """nets.csv's row at t_fs: column name -> uV (exact, from the six decimals)."""
    with open(Path(out) / "nets.csv") as f:
        head = f.readline().rstrip("\n").split(",")
        for line in f:
            row = line.rstrip("\n").split(",")
            if int(row[0]) == t_fs:
                return {n: int(Decimal(v) * 1_000_000) for n, v in zip(head[1:], row[1:])}
    return None


def records(out, kind):
    out_ = []
    for l in (Path(out) / "events.jsonl").read_text().splitlines():
        r = json.loads(l)
        if r.get("type") == kind:
            out_.append(r)
    return out_


def marks(out):
    """The run's debug marks: `warn` records "debug run: GDB" (ADR-008 Amendment 7). run.json's
    `debug: true` is every --gdb run's, marked or not."""
    return [r for r in records(out, "log") if r.get("level") == "warn" and "debug run: GDB" in r.get("msg", "")]


# --- The checks of a snapshot ---------------------------------------------------------------------


def by(arr, key):
    return {x[key]: x for x in arr}


def check_pins(tag, board, snap, analog_nets):
    """Every pin has a value or a reason; every pin on an analog net a value."""
    nets = by(board["nets"], "net")
    nv, kv, pv = by(snap["nets"], "net"), by(snap["kernel_nets"], "kernel"), by(snap["pin_values"], "id")
    novalue, noreason = [], []
    for p in board["pins"]:
        n = nets.get(p["net"]) if p["net"] else None
        has = False
        if p["fault"]:
            has = pv.get(p["id"], {}).get("uv") is not None
        elif n and n["scope"] == "ground":
            has = True
        elif n and n["scope"] == "analog":
            has = nv.get(n["net"], {}).get("uv") is not None
        elif n and n["scope"] == "digital_only":
            has = nv.get(n["net"], {}).get("level") is not None
        if p["kernel"] and kv.get(p["kernel"], {}).get("level") is not None:
            has = True
        if not has:
            reason = (n and (n["why"] or n["scope"] != "analog")) or not p["net"]
            if not reason:
                noreason.append(p["id"])
        bare = (n["net"].rsplit("/", 1)[-1] if n else None)
        if n and bare in analog_nets and not has and not p["fault"]:
            novalue.append(p["id"])
    check(not noreason, f"{tag}: every one of the {len(board['pins'])} pins has a value or a reason",
          str(noreason[:5]))
    check(not novalue, f"{tag}: every pin on a net of the bench's [analog] nets has a value", str(novalue[:5]))


def status_of(snap, board, short):
    """The colour status of the board net whose name ends in /<short> (or is <short>)."""
    st = by(snap["status"], "net")
    for n in board["nets"]:
        if n["net"] == short or n["net"].endswith("/" + short):
            s = st.get(n["net"])
            return (s["status"], s["marks"]) if s else ("none", [])
    return (None, [])


def pin_statuses(snap, board, short):
    """The statuses of every pin on that net, as the page computes them."""
    st, ps = by(snap["status"], "net"), by(snap["pin_status"], "id")
    rank = {"out": 2, "in": 1, "none": 0}
    out = set()
    for p in board["pins"]:
        if not p["net"] or not (p["net"] == short or p["net"].endswith("/" + short)):
            continue
        s = "none"
        for x in ((None if p["fault"] else st.get(p["net"])), ps.get(p["id"])):
            if x and rank[x["status"]] > rank[s]:
                s = x["status"]
        out.add(s)
    return out


def check_values(tag, snap, ref_out, ref_name):
    ta = snap["kernel"]["t_fs"]
    row = csv_at(ref_out, ta)
    if row is None:
        return bad(f"{tag}: {ref_name}'s nets.csv has no row at t_a {ms(ta)}")
    nv = by(snap["nets"], "net")
    diff, n = [], 0
    for col, uv in row.items():
        s = nv.get(col)
        if s is None or s["uv"] is None:
            diff.append(f"{col}: no value in the snapshot")
            continue
        n += 1
        if s["uv"] != uv:
            diff.append(f"{col}: {s['uv']} uV against {uv} uV")
    check(not diff and n >= 1,
          f"{tag}: all {n} analog values at t_a {ms(ta)} equal {ref_name}'s nets.csv to the uV",
          "; ".join(diff[:6]))
    return row


def check_cpu_levels(tag, snap, out):
    """The MCU pin levels at t_a and the pending list, from the run's pin_edge records."""
    ta = snap["kernel"]["t_fs"]
    th = snap["cpu"]["halt"]["t_fs"]
    edges = [r for r in records(out, "pin_edge") if r["driver"].startswith(CPU + ".")]
    lv = {}
    for r in edges:
        if r["t_fs"] <= ta:
            lv[r["net"]] = r["level"]
    kv = by(snap["kernel_nets"], "kernel")
    wrong = [f"{k}: {kv.get(k, {}).get('level')} against {v}" for k, v in lv.items()
             if kv.get(k, {}).get("level") != v]
    check(not wrong and lv, f"{tag}: the MCU pin levels at t_a ({len(lv)} pins) equal the run's pin_edge "
          "records at or before t_a", "; ".join(wrong))
    want = sorted((r["net"], r["t_fs"], r["level"]) for r in edges if ta < r["t_fs"] <= th)
    got = sorted((p["kernel"], p["t_fs"], p["level"]) for p in snap["cpu"]["pending"])
    check(got == want, f"{tag}: the pending list equals the CPU's pin_edge records in (t_a, t_h]: "
          f"{[(k, ms(t), l) for k, t, l in got]}", f"{got} against {want}")
    return got


def expect_state(snap, name):
    return by(snap["expect"], "name").get(name)


def gdb_pcs(log):
    return [int(x, 16) for x in re.findall(r"^HALT pc=(0x[0-9a-f]+)", log, re.M)]


# --- api: G4 --------------------------------------------------------------------------------------


def http_raw(port, req, timeout=5):
    s = socket.create_connection(("127.0.0.1", port), timeout=timeout)
    s.sendall(req)
    data = b""
    try:
        while True:
            c = s.recv(65536)
            if not c:
                break
            data += c
    finally:
        s.close()
    head = data.split(b"\r\n\r\n", 1)[0].decode("latin-1")
    status = int(head.split(" ", 2)[1]) if head.startswith("HTTP/1.") else None
    return status, head, data


def listener(r):
    """The listener's rules (D10), probed while the CPU waits at reset."""
    port = int(r.url.split(":")[2].split("/")[0])
    tok = r.url.rstrip("/").rsplit("/", 1)[1]
    ss = subprocess.run(["ss", "-ltnH"], capture_output=True, text=True).stdout
    locs = [l.split()[3] for l in ss.splitlines() if l.split() and l.split()[3].endswith(f":{port}")]
    check(locs == [f"127.0.0.1:{port}"], f"P1: the inspector listens on 127.0.0.1:{port} only", str(locs))
    H = f"Host: 127.0.0.1:{port}\r\n".encode()
    cases = [
        ("no token", b"GET /snapshot.json HTTP/1.1\r\n" + H + b"\r\n", 404),
        ("a wrong token", b"GET /0123/snapshot.json HTTP/1.1\r\n" + H + b"\r\n", 404),
        ("a foreign Host", f"GET /{tok}/snapshot.json HTTP/1.1\r\nHost: inspector.example:{port}\r\n\r\n".encode(), 421),
        ("localhost with another port", f"GET /{tok}/snapshot.json HTTP/1.1\r\nHost: localhost:1\r\n\r\n".encode(), 200),
        ("POST", f"POST /{tok}/snapshot.json HTTP/1.1\r\n".encode() + H + b"Content-Length: 0\r\n\r\n", 405),
        ("%2e%2e", f"GET /{tok}/%2e%2e/snapshot.json HTTP/1.1\r\n".encode() + H + b"\r\n", 404),
        ("..", f"GET /{tok}/../{tok}/snapshot.json HTTP/1.1\r\n".encode() + H + b"\r\n", 404),
        ("a body", f"GET /{tok}/snapshot.json HTTP/1.1\r\n".encode() + H + b"Content-Length: 4\r\n\r\nabcd", 400),
    ]
    acao = []
    for what, req, want in cases:
        st, head, _ = http_raw(port, req)
        check(st == want, f"P1: listener: {what} gives {want}", f"got {st}")
        if "access-control-allow-origin" in head.lower():
            acao.append(what)
    for path in ("", "app.js", "app.css", "board.json", "snapshot.json"):
        st, head, _ = http_raw(port, f"GET /{tok}/{path} HTTP/1.1\r\n".encode() + H + b"\r\n")
        if "access-control-allow-origin" in head.lower():
            acao.append(path or "index")
        if path == "":
            check(st == 200 and "content-security-policy" in head.lower(),
                  "P1: the page is served with its Content-Security-Policy", head)
    check(not acao, "P1: no reply carries Access-Control-Allow-Origin", str(acao))
    return port


# Every request goes to the loopback listener bb printed, never through
# $http_proxy (urllib would send http://127.0.0.1 to a proxy unless no_proxy
# lists it, and make test-offline's namespace has no proxy to reach).
LOOPBACK = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def get(url, timeout=15):
    with LOOPBACK.open(url, timeout=timeout) as r:
        return r.read()


def summary(run):
    """bb's own summary of a run: the simulation time and the peak RSS (reported only)."""
    m = re.search(r"^bb run: wall time [\d.]+ s total \(([\d.]+) s engine startup, ([\d.]+) s simulation\)",
                  run.log, re.M)
    k = re.search(r"^bb run: peak RSS (\d+) kB", run.log, re.M)
    return (float(m.group(2)) if m else None, int(k.group(1)) if k else None)


def api(a):
    nets, N = extra_probes(a.work / "proj-ok")
    analog = set(tomllib.loads((a.work / "proj-ok/bench/cold.toml").read_text())["analog"]["nets"])
    check(len(nets) == 53, f"N: {len(nets)} extra probes (the bench's [analog] nets but GND and the project's)")
    BP = ["break regulator_disable", "continue", 'printf "HALT pc=%#x\\n", $pc']
    BP2 = ["tbreak regulator_enable", "continue", 'printf "HALT pc=%#x\\n", $pc']
    res = {}

    def p0():
        r = Run(a, "P0", "ok", "120ms")
        r.gdb(["detach"])
        res["P0"] = r.finish()

    def p1():
        r = Run(a, "P1", "ok", "120ms", inspect=True)
        if not r.url:
            bad("P1: bb printed no inspector URL")
            r.gdb(["detach"])
            res["P1"] = r.finish()
            return
        # At reset, before any debugger: every route, the snapshot settled.
        snap = None
        for _ in range(200):
            snap = json.loads(get(r.url + "snapshot.json"))
            if snap["settled"]:
                break
            time.sleep(0.05)
        h = snap["cpu"]["halt"] or {}
        check(snap["settled"] and snap["state"] == "waiting" and h.get("reason") == "reset"
              and h.get("t_fs") == 0 and snap["lag_fs"] == 0 and snap["kernel"]["t_fs"] == 0,
              "P1: at reset the snapshot is settled, waiting, with a reset halt at 0 and lag 0",
              json.dumps({k: snap[k] for k in ("state", "settled", "lag_fs", "kernel")}) + json.dumps(h))
        (a.out / "P1.reset.snapshot.json").write_bytes(json.dumps(snap).encode())
        board = json.loads(get(r.url + "board.json"))
        n_svg = 0
        for b in board["boards"]:
            for pg in b["pages"]:
                if pg["svg"]:
                    svg = get(r.url + pg["svg"])
                    n_svg += svg.startswith(b"<svg") and svg.rstrip().endswith(b"</svg>")
        check(n_svg == 7 and all(b["drawn"] for b in board["boards"]),
              f"P1: board.json parses and all {n_svg} sheets are served and drawn",
              json.dumps([b["problems"] for b in board["boards"]]))
        for path in ("", "app.js", "app.css"):
            check(len(get(r.url + path)) > 100, f"P1: {path or 'the page'} is served")
        res["P1.reset"] = snap
        res["P1.port"] = listener(r)
        # The hammer: snapshot.json in a tight loop until the run ends. A
        # failed read counts as an error unless the listener is gone (the
        # run's end: bb stops the server before its summary); the reads must
        # see the kernel advance.
        stop = threading.Event()
        n = {"ok": 0, "err": 0, "why": [], "gens": set(), "t_fs": [], "running": 0, "end": None}
        port = int(r.url.split(":")[2].split("/")[0])

        def hammer():
            while not stop.is_set():
                try:
                    s = json.loads(get(r.url + "snapshot.json", timeout=5))
                except Exception as e:  # noqa: BLE001
                    # A shutdown closes the listener within microseconds of
                    # dropping a last connection; 50 ms later an open port
                    # means a real failure.
                    time.sleep(0.05)
                    if not port_open(port):
                        n["end"] = "the listener closed"
                        return
                    n["err"] += 1
                    if len(n["why"]) < 5:
                        n["why"].append(f"{type(e).__name__}: {e}")
                    continue
                n["ok"] += 1
                n["gens"].add(s["kernel"]["gen"])
                n["t_fs"].append(s["kernel"]["t_fs"])
                n["running"] += s["state"] == "running"
                if s["state"] == "ended":
                    n["end"] = "a snapshot in state ended"
                    return
            # Stopped by the gate after bb exited, between two reads.
            if n["end"] is None and not port_open(port):
                n["end"] = "the listener closed"

        t = threading.Thread(target=hammer, daemon=True)
        t.start()
        r.gdb(["detach"])
        res["P1"] = r.finish()
        stop.set()
        t.join(10)
        n["alive"] = t.is_alive()
        res["P1.hammer"] = n

    def b():
        r = Run(a, "B", "ok", "80ms", extra=[*A, *N], inspect=True)
        res["B.gdb"] = r.gdb([*BP, r.fetch("stop1", svgs=True), *BP2, r.fetch("stop2"), "delete", "detach"])
        res["B"] = r.finish()

    def b0():
        r = Run(a, "B0", "ok", "80ms", extra=[*A, *N])
        res["B0.gdb"] = r.gdb([*BP, *BP2, "delete", "detach"])
        res["B0"] = r.finish()

    def rr():
        r = Run(a, "R", "ok", "80ms", extra=[*A, *N], gdb=False)
        res["R"] = r.finish()

    t0 = time.monotonic()
    with ThreadPoolExecutor(5) as ex:
        for f in [ex.submit(x) for x in (p1, b, b0, p0, rr)]:
            f.result()
    print(f"inspect: api runs: {time.monotonic() - t0:.1f} s (P0 {res['P0'].wall:.1f} s, P1 "
          f"{res['P1'].wall:.1f} s, B {res['B'].wall:.1f} s, B0 {res['B0'].wall:.1f} s, R "
          f"{res['R'].wall:.1f} s)", flush=True)
    for k in ("P0", "P1", "B", "B0", "R"):
        if not check(res[k].rc == 0, f"{k}: bb run exits 0", "".join(res[k].err[-5:])):
            return res

    # P1: passivity.
    P0, P1 = res["P0"], res["P1"]
    reset_row = csv_at(P1.out, 0)
    nv = by(res["P1.reset"]["nets"], "net")
    diff = [c for c, uv in reset_row.items() if nv.get(c, {}).get("uv") != uv]
    check(not diff, f"P1: at reset the snapshot's values equal nets.csv row 0 ({len(reset_row)} probed nets)",
          str(diff))
    g, hP1, hP0 = golden(), hashes(P1.out), hashes(P0.out)
    check(hP1 == g, "P1 (--inspect, no stop): nets.csv, events.jsonl, nets.vcd and the non-grant records "
          "equal the committed tests/golden/dms-rail/ok-cold hashes", json.dumps(hP1))
    check(hP0 == g, "P0 (no --inspect): the committed ok-cold hashes", json.dumps(hP0))
    d = same_dirs(P1.out, P0.out)
    check(d is None, f"P1: every file of --out ({', '.join(sorted(p.name for p in P1.out.iterdir()))}) "
          "is byte-identical to P0's, and there is no other file", d or "")
    check(not marks(P1.out) and "no stop inside a slice" in P1.log,
          "P1: no debug mark (no debug warn record; bb reports no stop inside a slice)")
    hm = res["P1.hammer"]
    ts = hm["t_fs"]
    check(hm["ok"] >= HAMMER_MIN and hm["err"] == 0 and not hm["alive"] and hm["end"] is not None,
          f"P1: the hammer read {hm['ok']} snapshots (at least {HAMMER_MIN}) with no failed read while bb "
          f"served, and stopped at the run's end ({hm['end']})",
          f"{hm['err']} failed reads: {hm['why']}" if hm["err"] else f"still reading: {hm['alive']}")
    check(len(hm["gens"]) >= HAMMER_MIN_GENS and ts and max(ts) > min(ts) and ts == sorted(ts)
          and hm["running"] > 0,
          f"P1: the hammer's reads saw the kernel advance while the run lasted ({len(hm['gens'])} exchanges, "
          f"t_a from {ms(min(ts)) if ts else '-'} to {ms(max(ts)) if ts else '-'}, never backwards; "
          f"{hm['running']} reads while running)")
    m = re.search(r"^bb run: inspector: (\d+) requests answered \(reads only\)$", P1.log, re.M)
    check(m and int(m.group(1)) >= hm["ok"],
          f"P1: the summary's inspector line ({m.group(1) if m else 'none'} requests answered; the hammer "
          f"read {hm['ok']} snapshots while the run lasted)")
    # The listener is not kept by any process bb started (Renode, ngspice's
    # threads): bb's own exit is not what closes it. That bb stops the server
    # and joins every bb-inspect thread before its summary is the unit test
    # inspect::tests::server_on_loopback (cargo-test).
    check(not port_open(res["P1.port"]), f"P1: port {res['P1.port']} is closed after the run, by no "
          "process bb started")
    (s0, k0), (s1, k1) = summary(P0), summary(P1)
    print(f"inspect: reported (not gated; parallel runs, P1 also serves the hammer): P1 (--inspect) "
          f"simulation {s1} s and peak RSS {k1} kB, against P0 (no --inspect) {s0} s and {k0} kB",
          flush=True)

    # B against B0: the inspector's reads change nothing in a marked run.
    d = same_dirs(res["B"].out, res["B0"].out)
    check(d is None, "B (--inspect, two breakpoints, the fetches) against B0 (the same session without "
          "--inspect): every file of --out byte-identical", d or "")
    check(res["B.gdb"].count("HALT pc=") == 2 and res["B0.gdb"].count("HALT pc=") == 2,
          "B and B0: GDB stopped twice")

    # R: the rails file passes.
    rails = {x["name"]: x for x in records(res["R"].out, "assert")}
    check(all(rails.get(n, {}).get("outcome") == "pass" for n in ("3V3-VDD", "VSYS-VIN")),
          "R: every assertion of e1-rails.toml passes (3V3-VDD, VSYS-VIN)",
          json.dumps({n: rails.get(n, {}).get("msg") for n in ("3V3-VDD", "VSYS-VIN")}))

    stops_b(a, res["B"], res["R"], res["B.gdb"], analog, red=False)
    return res


# The hammer's least reads and exchanges seen: E1's 120 ms are 12 000
# one-cell exchanges under --gdb, read for about 10 s.
HAMMER_MIN = 200
HAMMER_MIN_GENS = 50


def port_open(port):
    try:
        socket.create_connection(("127.0.0.1", port), timeout=1).close()
        return True
    except OSError:
        return False


def stops_b(a, B, R, gdb_log, analog, red):
    """The checks of B's two stops (G4), on B's (or S's) saved snapshots."""
    tag = B.name
    pcs = gdb_pcs(gdb_log)
    r1, s1 = B.snap("stop1")
    r2, s2 = B.snap("stop2")
    for t, r in (("stop1", r1), ("stop2", r2)):
        check(r["ok"] and r.get("reads_equal"), f"{tag}: {t}: the snapshot is settled with a PC, and two more "
              "reads during the halt are byte-identical", str(r.get("why")))
    if not (r1["ok"] and r2["ok"]) or len(pcs) != 2:
        return bad(f"{tag}: no usable stops (GDB PCs {pcs})")
    board = json.loads((a.out / "snap" / f"{tag}.stop1.board.json").read_bytes())
    h = s1["cpu"]["halt"]
    check(s1["state"] == "halted" and h["reason"] == "breakpoint" and h["kind"] == "sw"
          and h["stop"] == "T05swbreak:;",
          f"{tag}: stop1: halted, reason breakpoint (sw, {h['stop']})", json.dumps(h))
    check(h["pc"] == pcs[0] and h["symbol"] == "regulator_disable+0x4",
          f"{tag}: stop1: PC {h['pc']:#x} {h['symbol']} equals GDB's $pc {pcs[0]:#x}", json.dumps(h))
    ta, th = s1["kernel"]["t_fs"], h["t_fs"]
    gr = s1["cpu"]["grant"]
    check(gr == {"from_fs": 35220 * 10**9, "to_fs": 35230 * 10**9} and ta == 35220 * 10**9,
          f"{tag}: stop1: the grant ({ms(gr['from_fs'])}, {ms(gr['to_fs'])}] and t_a {ms(ta)}")
    check(ta <= th < gr["to_fs"] and s1["lag_fs"] == th - ta,
          f"{tag}: stop1: t_a <= t_h ({ms(th)}) < the grant's end, lag {ms(s1['lag_fs'])}")
    rowR = check_values(f"{tag}: stop1", s1, R.out, "R")
    check_values(f"{tag}: stop1", s1, B.out, tag)
    pend = check_cpu_levels(f"{tag}: stop1", s1, B.out)
    check(any(k == "U10.P0.06" and l == 0 for k, _, l in pend),
          f"{tag}: stop1: P0.06 driven low inside the open grant is pending")
    check_pins(f"{tag}: stop1", board, s1, {n.rsplit("/", 1)[-1] for n in analog} - {"GND"})
    l3 = expect_state(s1, "LSW-3")
    want = rowR["/LED ring/LED_DIN"] - rowR["VLED"] if rowR else None
    check(l3 and l3["state"] == "in" and want is not None and abs(l3["value_uv"] - want) <= 1,
          f"{tag}: stop1: LSW-3 in at {l3 and l3['value_uv']} uV, within 1 uV of R's LED_DIN - VLED ({want} uV)",
          json.dumps(l3))
    for net in ("LED_DIN", "VSYS"):
        check(pin_statuses(s1, board, net) == {"in"} and status_of(s1, board, net)[0] == "in",
              f"{tag}: stop1: {net}'s pins are green (in)", str(pin_statuses(s1, board, net)))
    v3 = "out" if red else "in"
    check(pin_statuses(s1, board, "+3V3") == {v3},
          f"{tag}: stop1: +3V3's pins are {'red (out: 3V3-RED, the deliberate violation)' if red else 'green (in)'}",
          str(pin_statuses(s1, board, "+3V3")))
    if red:
        rd = expect_state(s1, "3V3-RED")
        vd = expect_state(s1, "3V3-VDD")
        check(rd and rd["state"] == "out" and vd and vd["state"] == "in",
              f"{tag}: stop1: 3V3-RED out and 3V3-VDD in on the same net: the net is out (out wins)")
    check(pin_statuses(s1, board, "VLED") == {"none"}, f"{tag}: stop1: VLED's pins are grey (none)",
          str(pin_statuses(s1, board, "VLED")))
    l2 = expect_state(s1, "LSW-2")
    check(l2 and l2["state"] == "inactive", f"{tag}: stop1: LSW-2 inactive (no LED_PWR_EN fall yet)", json.dumps(l2))
    v4 = expect_state(s1, "LED-DATA-V4")
    rec = {x["name"]: x for x in records(B.out, "assert")}.get("LED-DATA-V4")
    check(v4 and v4["state"] == "instants" and v4["last"] and rec and v4["last"]["value"] == rec["value"]
          and v4["last"]["held"] and ms(v4["last"]["t_fs"]) in rec["msg"],
          f"{tag}: stop1: LED-DATA-V4's last instance ({v4 and v4['last']}) is the run's final record's",
          json.dumps(v4))
    check(s1["cpu"]["debug_mark"] is not None, f"{tag}: stop1: the debug mark is shown "
          f"({s1['cpu']['debug_mark']})")
    # stop2: the next regulator_enable, a new epoch.
    h2 = s2["cpu"]["halt"]
    check(h2["epoch"] > h["epoch"] and h2["reason"] == "breakpoint" and h2["pc"] == pcs[1]
          and (h2["symbol"] or "").startswith("regulator_enable"),
          f"{tag}: stop2: a new epoch, breakpoint at {h2['pc']:#x} {h2['symbol']} (GDB {pcs[1]:#x}), "
          f"t_a {ms(s2['kernel']['t_fs'])}", json.dumps(h2))
    l2 = expect_state(s2, "LSW-2")
    check(l2 and l2["state"] == "in" and l2["band"] is not None and not l2["failed_so_far"],
          f"{tag}: stop2: LSW-2 past its deadline and in its band "
          f"({l2 and l2['value_uv']} uV, band {l2 and l2['band']})", json.dumps(l2))
    check(pin_statuses(s2, board, "VLED") == {"in"}, f"{tag}: stop2: VLED's pins are green (in)",
          str(pin_statuses(s2, board, "VLED")))
    check_values(f"{tag}: stop2", s2, B.out, tag)
    check_pins(f"{tag}: stop2", board, s2, {n.rsplit("/", 1)[-1] for n in analog} - {"GND"})


# --- test: G5 -------------------------------------------------------------------------------------


def page_ok(a, r, tag):
    f = a.out / "page" / f"{r.name}.{tag}.page.json"
    if not f.exists():
        return bad(f"{r.name}: {tag}: the page check wrote no result")
    p = json.loads(f.read_text())
    c = p["counts"]
    check(p["ok"], f"{r.name}: {tag}: the page in Chromium: {c['slots']} labels equal the snapshot "
          f"({c['filled']} values, {c['why']} reasons), {c['pages']} sheets, no overlap, the legend's "
          f"colours, no console error, no other origin; {len(c['screens'])} screenshots",
          "; ".join(p["problems"][:8]))
    return p


def test(a):
    analog = set(tomllib.loads((a.work / "proj-ok/bench/cold.toml").read_text())["analog"]["nets"])
    _, N = extra_probes(a.work / "proj-ok")
    BP = ["break regulator_disable", "continue", 'printf "HALT pc=%#x\\n", $pc']
    BP2 = ["tbreak regulator_enable", "continue", 'printf "HALT pc=%#x\\n", $pc']
    res = {}

    def s():
        r = Run(a, "S", "ok", "80ms", extra=[*A, "--assert", str(RED), *N], inspect=True)
        res["S.gdb"] = r.gdb([*BP, r.fetch("stop1", svgs=True), r.page("stop1", a.screens), *BP2,
                              r.fetch("stop2"), r.page("stop2", a.screens), "delete", "detach"])
        res["S"] = r.finish()

    def w():
        r = Run(a, "W", "wrong", "80ms", extra=[*A, *N], inspect=True)
        res["W.gdb"] = r.gdb(["break regulator_disable", "continue", 'printf "HALT pc=%#x\\n", $pc',
                              "tbreak gpio_nrfx_pin_configure", "continue", 'printf "HALT pc=%#x\\n", $pc',
                              r.fetch("stop2", svgs=False), r.page("stop2", a.screens), "delete", "detach"])
        res["W"] = r.finish()

    def t():
        r = Run(a, "T", "ok", "120ms", wait=False, inspect=True)
        # Attach mid-run: once the circuit is past 10 ms.
        for _ in range(600):
            try:
                if json.loads(get(r.url + "snapshot.json"))["kernel"]["t_fs"] >= 10 * MS:
                    break
            except Exception:  # noqa: BLE001
                pass
            time.sleep(0.02)
        res["T.gdb"] = r.gdb(['printf "HALT pc=%#x\\n", $pc', r.fetch("attach"), "detach"])
        res["T"] = r.finish()

    def rep(i):
        r = Run(a, f"B{i}", "ok", "80ms", extra=[*A, *N], inspect=True)
        res[f"B{i}.gdb"] = r.gdb([*BP, r.fetch("stop1"), *BP2, r.fetch("stop2"), "delete", "detach"])
        res[f"B{i}"] = r.finish()

    t0 = time.monotonic()
    with ThreadPoolExecutor(3) as ex:
        for f in [ex.submit(x) for x in (s, w, t)]:
            f.result()
    print(f"inspect: S, W, T: {time.monotonic() - t0:.1f} s", flush=True)
    t1 = time.monotonic()
    with ThreadPoolExecutor(min(a.repeats, 5)) as ex:
        for f in [ex.submit(rep, i) for i in range(1, a.repeats + 1)]:
            f.result()
    print(f"inspect: {a.repeats} repeats: {time.monotonic() - t1:.1f} s", flush=True)
    for k in ("S", "W", "T", *(f"B{i}" for i in range(1, a.repeats + 1))):
        check(res[k].rc == 0, f"{k}: bb run exits 0", "".join(res[k].err[-5:]))

    # S: B's checks with the red file, and the page at both stops.
    stops_b(a, res["S"], a.R, res["S.gdb"], analog, red=True)
    for tag in ("stop1", "stop2"):
        page_ok(a, res["S"], tag)
    srec = {x["name"]: x for x in records(res["S"].out, "assert")}
    check(srec.get("3V3-RED", {}).get("outcome") == "fail",
          "S: the run's 3V3-RED record fails, as the colour showed")

    # W: the negative control.
    rW, sW = res["W"].snap("stop2")
    if check(rW["ok"], "W: the snapshot at gpio_nrfx_pin_configure is settled with a PC", str(rW.get("why"))):
        boardW = json.loads((a.out / "snap" / "W.stop2.board.json").read_bytes())
        l3 = expect_state(sW, "LSW-3")
        check(l3 and l3["state"] == "out" and l3["failed_so_far"],
              f"W: LSW-3 out ({l3 and l3['value_uv']} uV) with failed_so_far at {ms(sW['kernel']['t_fs'])}",
              json.dumps(l3))
        check(pin_statuses(sW, boardW, "LED_DIN") == {"out"} and status_of(sW, boardW, "LED_DIN")[0] == "out",
              "W: LED_DIN's pins are red (out)", str(pin_statuses(sW, boardW, "LED_DIN")))
        st, vmarks = status_of(sW, boardW, "VLED")
        l2 = expect_state(sW, "LSW-2")
        check("settling" in vmarks and l2 and l2["state"] == "settling",
              f"W: VLED's pins carry the settling mark of LSW-2 (status {st}, marks {vmarks})", json.dumps(l2))
        page_ok(a, res["W"], "stop2")
    wrec = {x["name"]: x for x in records(res["W"].out, "assert")}
    check(wrec.get("LSW-3", {}).get("outcome") == "fail",
          f"W: the run's final LSW-3 record fails ({wrec.get('LSW-3', {}).get('msg', '')[:90]})")

    # T: the attach halt.
    rT, sT = res["T"].snap("attach")
    pcs = gdb_pcs(res["T.gdb"])
    if check(rT["ok"], "T: the attach halt's snapshot is settled with a PC", str(rT.get("why"))):
        h, g, ta = sT["cpu"]["halt"], sT["cpu"]["grant"], sT["kernel"]["t_fs"]
        check(h["reason"] == "attach" and h["pc"] == (pcs[0] if pcs else None),
              f"T: reason attach, PC {h['pc']:#x} {h['symbol']} (GDB {[hex(x) for x in pcs]})", json.dumps(h))
        check(g["from_fs"] == ta <= h["t_fs"] < g["to_fs"] and sT["lag_fs"] == h["t_fs"] - ta,
              f"T: grant.from == t_a ({ms(ta)}) <= t_h ({ms(h['t_fs'])}) < grant.to, lag {ms(sT['lag_fs'])}")
        check_cpu_levels("T", sT, res["T"].out)
        check(sT["cpu"]["debug_mark"] is None and not marks(res["T"].out), "T: no debug mark")
        where = "at the RUN_FOR's start (t_h = t_a)" if h["t_fs"] == ta else "inside the RUN_FOR (t_h > t_a)"
        print(f"inspect: REPORT: T: the attach halt parked {where}; t_a {ms(ta)}, t_h {ms(h['t_fs'])}",
              flush=True)
    check(hashes(res["T"].out) == golden(), "T: after detach, the four committed ok-cold hashes")

    # Repeats: each stop's snapshot byte-identical across the sessions.
    for tag in ("stop1", "stop2"):
        bodies = {}
        for name in ["B", *(f"B{i}" for i in range(1, a.repeats + 1))]:
            f = a.out / "snap" / f"{name}.{tag}.snapshot.json"
            bodies[name] = f.read_bytes() if f.exists() else None
        ref = bodies["B"]
        diff = [n for n, x in bodies.items() if x != ref or x is None]
        check(not diff, f"repeats: {tag}'s snapshot.json byte-identical across B and {a.repeats} repeats "
              f"({len(ref or b'')} bytes)", str(diff))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["api", "test"])
    ap.add_argument("--bb", required=True)
    ap.add_argument("--gdb", required=True)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--work", required=True, type=Path)
    ap.add_argument("--repeats", type=int, default=int(os.environ.get("INSPECT_REPEATS", "5")))
    ap.add_argument("--screens", type=Path, default=None)
    ap.add_argument("--node", default=os.environ.get("NODE", "node"))
    a = ap.parse_args()
    a.out = a.out.resolve()
    a.work = a.work.resolve()
    if a.mode == "test":
        a.screens = (a.screens or a.out / "screens").resolve()
        probe = subprocess.run([a.node, "-e", "require('playwright')"], capture_output=True, text=True)
        if probe.returncode != 0:
            sys.exit("inspect-test: Playwright is not available to node (node -e \"require('playwright')\" "
                     "fails). Install it (npm install playwright, with Chromium) or set NODE_PATH; "
                     "make inspect-api runs the HTTP half without a browser")
    if a.out.exists():
        shutil.rmtree(a.out)
    for d in ("snap", "page"):
        (a.out / d).mkdir(parents=True, exist_ok=True)
    t0 = time.monotonic()
    n = prepare(a.bb, a.work)
    check(n == 7, f"the project copies in {a.work}, with the main board's {n} sheets")
    try:
        res = api(a)
        a.R = res.get("R")
        if a.mode == "test" and not FAILS:
            test(a)
    except Exception as e:  # noqa: BLE001 (a crash of the gate is a failure, never a pass)
        bad(f"the gate stopped: {type(e).__name__}: {e}")
    finally:
        left = [p for p in RUNS if p.poll() is None]
        for p in left:
            p.kill()
            p.wait()
        if left:
            bad(f"{len(left)} bb runs were still running at the end and were killed")
    wall = time.monotonic() - t0
    print(f"inspect: wall time {wall:.1f} s", flush=True)
    if FAILS:
        print(f"inspect-{a.mode}: FAIL ({len(FAILS)} checks)", flush=True)
        sys.exit(1)
    print(f"inspect-{a.mode}: PASS", flush=True)


if __name__ == "__main__":
    main()
