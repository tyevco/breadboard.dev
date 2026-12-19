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
`.kicad_sch` sheets and its `.kicad_pcb` layout, so the inspector draws
the schematic and the layout (ADR-017 Amendment 3). A is `--assert
asserts/e1.toml --assert asserts/e1-rails.toml`; N probes every net of the
bench's [analog] nets that is neither GND nor among the project's [probes],
so every net in the scope is a column of nets.csv. The CPU is never pooled
(--gdb starts Renode fresh).

`api` (G4), five runs in parallel:

- P0: --gdb 0, 120 ms; GDB attaches at reset and detaches.
- P1: P0 with --inspect 0. While the CPU waits at reset, every route is
  fetched (the snapshot settled, `waiting` with a `reset` halt at 0, lag 0,
  its values equal to P1's nets.csv row 0), the layout's entry in
  board.json is checked (drawn, both views, 209 footprints, 699 pads, 8
  footprints that are not parts, no cross-check warning of a copper net
  that is no board net) and both its SVGs fetched (with the token; 404
  without it, for an unknown side and for an unknown board (E1 has one;
  a board of the project without a layout is the unit test
  inspect::tests::board_without_a_layout); 695 pads each, all but the four
  paste apertures, every pad id once, every part pin's pad there with its
  data-pin), and the listener is probed;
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
  mark, and on the layout (its top view as served at the stop) every drawn
  pad on its net of the .kicad_pcb (read by this script's own reader: the
  same pads by reference and number, each net a board net, a pad without
  a net empty), a part pin's pad on its pin's net, and every pad on an
  analog net with the snapshot's value of its net, equal to R's nets.csv
  at t_a. At the second: LSW-2 past its deadline and in, VLED in, the
  values equal to B's nets.csv, and the pads' values again (against B's
  nets.csv).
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
  and the layout (ADR-017 Amendment 3) from the front and the back in both
  modes, with its screenshots: at stop 1 +3V3's pads and copper red, VLED's
  copper in the bin of its rail value (2.97 V, the rail is on before
  regulator_disable turns it off), at stop 2 VLED's in the ramp's lightest
  bin (the rail has decayed);
- W, the negative control (proj-wrong): break regulator_disable, continue,
  tbreak gpio_nrfx_pin_configure, continue: LSW-3 out with failed_so_far,
  LED_DIN's pins red, VLED's with the settling mark, the page's checks (on
  the layout too: LED_DIN's pads red), and the run's final LSW-3 record
  fail;
- T, an attach halt: --gdb-wait off, GDB attaches mid-run: reason attach,
  grant.from == t_a <= t_h < grant.to, lag = t_h - t_a, the pending list
  equal to the CPU's pin_edge records in (t_a, t_h], no mark, and the four
  committed hashes after detach (where the CPU parked is reported);
- the B session --repeats times (default 5): each stop's snapshot.json
  byte-identical across the repeats and B's.
"""
import argparse
import hashlib
import html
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
LAYOUT = PROJ / "kicad/main/dial-me-spinner-main.kicad_pcb"
# The main board's layout as ADR-017 Amendment 3 measured it; each view draws every pad but the four
# paste apertures of U40 and U41 (on B.Paste only: no copper).
PCB_FOOTPRINTS, PCB_PADS, PCB_EXTRA, PCB_DRAWN_PADS = 209, 699, 8, 695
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
        shutil.copy(LAYOUT, work / f"proj-{fw}/kicad/main/")
    layouts = all((work / f"proj-{fw}/kicad/main" / LAYOUT.name).is_file() for fw in ELF)
    return len(sheets), layouts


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


# --- The layout (ADR-017 Amendment 3) ---------------------------------------------------------------


def pads_of(svg):
    """Every pad of a layout SVG, in file order: its attributes (id, data-pin, data-net, data-ref,
    data-pad, ...), unescaped."""
    return [{k: html.unescape(v) for k, v in re.findall(r' ([a-z][a-z-]*)="([^"]*)"', m.group(1))}
            for m in re.finditer(r'<g class="pad"([^>]*)>', svg)]


def net_named(board, short):
    """The board net whose name is <short> or ends in /<short>."""
    for n in board["nets"]:
        if n["net"] == short or n["net"].endswith("/" + short):
            return n["net"]
    return None


def scale_top(snap, board, b="main"):
    """The layout's voltage scale: the board's highest analog value at the snapshot, rounded up to
    0.5 V (at least 0.5 V), in uV."""
    nets = by(board["nets"], "net")
    hi = 0
    for v in snap["nets"]:
        n = nets.get(v["net"])
        if n and n["board"] == b and n["scope"] == "analog" and v["uv"] is not None and v["uv"] > hi:
            hi = v["uv"]
    return max(1, -(-hi // 500000)) * 500000


def vbin(uv, top):
    """A value's bin of the 13-step ramp (0 V and below the lightest)."""
    return 0 if uv <= 0 else min(12, uv * 13 // top)


def check_pcb_api(r, board):
    """G4 at reset: board.json's layout entry, both views served with the token and refused without
    it, the pads. Returns the top view's text."""
    b = next((x for x in board["boards"] if x["board"] == "main"), None)
    pcb = b and b.get("pcb")
    if not check(pcb is not None and pcb["drawn"] and not pcb["problems"],
                 "P1: board.json's layout of main is drawn, with no problem",
                 json.dumps(pcb and {k: pcb[k] for k in ("file", "drawn", "problems")})):
        return None
    views = [(v["side"], v["svg"]) for v in pcb["views"]]
    check(views == [("top", "pcb/main/top.svg"), ("bottom", "pcb/main/bottom.svg")],
          "P1: the layout's two views, top then bottom, with their routes", str(views))
    # The cross-check names a copper net that is no board net among its warnings: there is none.
    foreign = [w for w in pcb["warnings"] if "is not a board net" in w]
    check(not foreign, "P1: every copper net of the layout is a board net of main (no cross-check warning)",
          "; ".join(foreign[:4]))
    check(pcb["file"] == "kicad/main/" + LAYOUT.name and pcb["footprints"] == PCB_FOOTPRINTS
          and pcb["pads"] == PCB_PADS and len(pcb["extra_footprints"]) == PCB_EXTRA
          and pcb["layers"][:1] == ["F.Cu"] and pcb["layers"][-1:] == ["B.Cu"],
          f"P1: the layout {pcb['file']}: {pcb['footprints']} footprints, {pcb['pads']} pads, "
          f"{len(pcb['extra_footprints'])} footprints that are not parts ({', '.join(pcb['extra_footprints'])}), "
          f"copper layers {', '.join(pcb['layers'])}")
    port = int(r.url.split(":")[2].split("/")[0])
    tok = r.url.rstrip("/").rsplit("/", 1)[1]
    H = f"Host: 127.0.0.1:{port}\r\n\r\n"
    svgs = {}
    for side, route in views:
        st, head, data = http_raw(port, f"GET /{tok}/{route} HTTP/1.1\r\n{H}".encode(), timeout=30)
        body = data.split(b"\r\n\r\n", 1)[1] if b"\r\n\r\n" in data else b""
        good = (st == 200 and "content-type: image/svg+xml" in head.lower() and body.startswith(b"<svg")
                and f'data-side="{side}"'.encode() in body[:4096] and body.rstrip().endswith(b"</svg>"))
        check(good, f"P1: {route} is served with the token ({len(body)} bytes)", head.splitlines()[0] if head else "")
        svgs[side] = body.decode("utf-8", "replace")
    # E1 has the one board main, so base is an unknown board here; a board of the project without a
    # layout is the unit test inspect::tests::board_without_a_layout.
    for what, path in (("without the token", "/pcb/main/top.svg"), ("for an unknown side", f"/{tok}/pcb/main/left.svg"),
                       ("for an unknown board", f"/{tok}/pcb/base/top.svg")):
        st, _, _ = http_raw(port, f"GET {path} HTTP/1.1\r\n{H}".encode())
        check(st == 404, f"P1: a layout route {what} gives 404", f"got {st}")
    pin_ids = {p["id"] for p in board["pins"] if p["board"] == "main"}
    for side, svg in svgs.items():
        pads = pads_of(svg)
        ids = [p.get("id") for p in pads]
        linked = {p["data-pin"] for p in pads if p.get("data-pin")}
        check(len(pads) == PCB_DRAWN_PADS and len(set(ids)) == len(ids),
              f"P1: the {side} view draws {len(pads)} pads (all {PCB_PADS} but the paste apertures), each "
              "id once")
        missing, unknown = sorted(pin_ids - linked), sorted(linked - pin_ids)
        check(not missing and not unknown,
              f"P1: the {side} view has the pad of every one of the {len(pin_ids)} part pins, linked by data-pin",
              f"missing {missing[:5]}, unknown {unknown[:5]}")
    return svgs.get("top")


def sexp(text):
    """A KiCad S-expression as nested lists of strings (atoms, and quoted strings unquoted): the gate's
    own reader, independent of bb's."""
    stack, cur, i, n = [], [], 0, len(text)
    while i < n:
        c = text[i]
        if c == "(":
            stack.append(cur)
            cur = []
            i += 1
        elif c == ")":
            done, cur = cur, stack.pop()
            cur.append(done)
            i += 1
        elif c == '"':
            j, buf = i + 1, []
            while text[j] != '"':
                if text[j] == "\\":
                    j += 1
                buf.append(text[j])
                j += 1
            cur.append("".join(buf))
            i = j + 1
        elif c.isspace():
            i += 1
        else:
            j = i
            while j < n and text[j] not in '()" \t\r\n':
                j += 1
            cur.append(text[i:j])
            i = j
    return cur[0]


_LAYOUT_PADS = {}


def layout_pads(path=LAYOUT):
    """The layout's pads that are drawn (those on a copper layer), read from the .kicad_pcb itself:
    (reference, pad number) -> the sorted PCB net names of its pads ("" for a pad without a net). KiCad 10
    writes a pad's net as (net "name"), KiCad 6-9 as (net N "name")."""
    if path not in _LAYOUT_PADS:
        kids = lambda node, head: [x for x in node if isinstance(x, list) and x and x[0] == head]  # noqa: E731
        out = {}
        for fp in kids(sexp(path.read_text()), "footprint"):
            ref = next((p[2] for p in kids(fp, "property") if len(p) > 2 and p[1] == "Reference"), None)
            ref = next((t[2] for t in kids(fp, "fp_text") if len(t) > 2 and t[1] == "reference"), ref)
            for pad in kids(fp, "pad"):
                layers = [y for ly in kids(pad, "layers") for y in ly[1:]]
                if not any(isinstance(y, str) and y.endswith(".Cu") for y in layers):
                    continue
                net = next((x[-1] for x in kids(pad, "net") if len(x) > 1 and isinstance(x[-1], str)), "")
                out.setdefault((ref or "", pad[1]), []).append(net)
        _LAYOUT_PADS[path] = {k: sorted(v) for k, v in out.items()}
    return _LAYOUT_PADS[path]


def check_pcb_pads(tag, board, snap, svg, row, ref_name):
    """G4 at a stop: every pad of the layout on its PCB net (read from the .kicad_pcb by the gate's own
    reader: each drawn pad's data-net is that net, a net of main, or empty for a pad without a net), a
    part pin's pad on its pin's net, and every pad on an analog or digital-only net with the snapshot's
    value or level of its net; the analog values equal the reference's nets.csv at t_a where the net is a
    column."""
    if svg is None:
        return bad(f"{tag}: no layout SVG saved at the stop")
    nets, pins, nv = by(board["nets"], "net"), by(board["pins"], "id"), by(snap["nets"], "net")
    wrong, novalue, diff = [], [], []
    shown, valued = set(), 0
    pads = pads_of(svg)
    # Every drawn pad against the layout file: the same pads by reference and number, each on its PCB net,
    # and every PCB net of a pad a net of main (a single board: PCB names are board names).
    want = layout_pads()
    got = {}
    for p in pads:
        got.setdefault((p.get("data-ref", ""), p.get("data-pad", "")), []).append(p.get("data-net", ""))
    main_nets = {n["net"] for n in board["nets"] if n["board"] == "main"}
    outside = sorted({net for v in want.values() for net in v if net and net not in main_nets})
    off = [f"{r} pad {k}: {sorted(got.get((r, k), []))} against the file's {v}"
           for (r, k), v in sorted(want.items()) if sorted(got.get((r, k), [])) != v]
    off += [f"{r} pad {k}: drawn, not in the file" for (r, k) in sorted(set(got) - set(want))]
    with_net = sum(1 for p in pads if p.get("data-net"))
    file_net = sum(1 for v in want.values() for net in v if net)
    check(not outside and not off and with_net == file_net,
          f"{tag}: every drawn pad is on its net of the layout file ({with_net} pads with a net, "
          f"{sum(map(len, want.values())) - file_net} without), each a board net of main",
          "; ".join([f"PCB net {x!r} is no board net" for x in outside[:4]] + off[:4]
                    + ([f"{with_net} pads with a net against the file's {file_net}"] if with_net != file_net else [])))
    for p in pads:
        net, pin = p.get("data-net", ""), p.get("data-pin", "")
        if pin:
            q = pins.get(pin)
            if q is None or (q["net"] or "") != net:
                wrong.append(f"{p.get('id')}: on {net!r}, its pin {pin} on {q and q['net']!r}")
        if not net:
            continue
        n = nets[net] if net in main_nets else None
        if n is None:
            continue
        v = nv.get(net)
        if n["scope"] == "ground":
            valued += 1
        elif n["scope"] == "analog":
            if not v or v["uv"] is None:
                novalue.append(net)
                continue
            valued += 1
            shown.add(net)
            if row is not None and net in row and row[net] != v["uv"]:
                diff.append(f"{net}: {v['uv']} uV against {row[net]} uV")
        elif n["scope"] == "digital_only":
            if not v or v["level"] is None:
                novalue.append(net)
            else:
                valued += 1
                shown.add(net)
    check(not wrong, f"{tag}: every part pin's pad is on its pin's net", "; ".join(wrong[:4]))
    check(not novalue and not diff and valued > 0,
          f"{tag}: {valued} pads on {len(shown)} analog and digital-only nets (and ground) show the snapshot's "
          f"value at t_a {ms(snap['kernel']['t_fs'])}; the analog ones equal {ref_name}'s nets.csv to the uV",
          "; ".join(sorted(set(novalue))[:4] + diff[:4]))


def layout_svg(a, tag, stop):
    f = a.out / "snap" / f"{tag}.{stop}.pcb-main-top.svg"
    return f.read_text() if f.exists() else None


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
        check_pcb_api(r, board)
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
    # The layout (Amendment 3), as served at the first stop (it does not change).
    svg = layout_svg(a, tag, "stop1")
    check_pcb_pads(f"{tag}: stop1", board, s1, svg, rowR, "R")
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
    row2 = check_values(f"{tag}: stop2", s2, B.out, tag)
    check_pins(f"{tag}: stop2", board, s2, {n.rsplit("/", 1)[-1] for n in analog} - {"GND"})
    check_pcb_pads(f"{tag}: stop2", board, s2, svg, row2, tag)


# --- test: G5 -------------------------------------------------------------------------------------


def page_ok(a, r, tag):
    f = a.out / "page" / f"{r.name}.{tag}.page.json"
    if not f.exists():
        return bad(f"{r.name}: {tag}: the page check wrote no result")
    p = json.loads(f.read_text())
    c = p["counts"]
    # Both sides' layer switches, the hatch and the mode chosen while the layout loads ran (each
    # fails the page itself when it finds a fault).
    check(p["ok"] and c.get("switches", 0) >= 2 and c.get("hatched", 0) > 0 and c.get("raced", 0) > 0
          and c.get("hit", 0) > 0,
          f"{r.name}: {tag}: the page in Chromium: {c['slots']} labels equal the snapshot "
          f"({c['filled']} values, {c['why']} reasons), {c['pages']} sheets, no overlap, the legend's "
          f"colours; the layout in {c.get('views', 0)} views ({c.get('pads', 0)} pads equal to their pins' "
          f"labels, {c.get('copper', 0)} copper items in their colours, the back mirrored, every text upright, "
          f"{c.get('fitted', 0)} values each within its pad and none overlapping, {c.get('hit', 0)} values "
          f"hit-tested on their own pads ({c.get('samePin', 0)} under a pad of the same pin), the layer switches in "
          f"{c.get('switches', 0)} views, {c.get('hatched', 0)} items in the digital-only hatch, "
          f"a mode chosen while the layout loads {c.get('raced', 0)} time(s)); "
          f"no console error, no other origin; {len(c['screens'])} screenshots",
          "; ".join(p["problems"][:8]))
    return p


def pcb_net(page, board, short, mode, side="top"):
    """The page's layout summary of a net (its pads and copper with their paint classes)."""
    net = net_named(board, short)
    d = (((page or {}).get("pcb") or {}).get("main") or {}).get(side, {}).get(mode) or {}
    return net, (d.get("nets") or {}).get(net), d.get("scale_top_uv")


def check_pcb_colours(tag, page, board, short, mode, want, why):
    """G5: a net's pads and copper (tracks, vias, zones) on the layout's top view all take the paint
    class `want`; the page has already checked each item's colour against the legend."""
    net, x, _ = pcb_net(page, board, short, mode)
    good = (x is not None and x["pads"] > 0 and x["copper"] > 0 and x["pads_cls"] == [want]
            and x["copper_cls"] == [want])
    check(good, f"{tag}: on the layout ({mode}), {net}'s {x and x['pads']} pads and {x and x['copper']} copper "
          f"items are {want} ({why})", json.dumps(x))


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
    pages = {tag: page_ok(a, res["S"], tag) for tag in ("stop1", "stop2")}
    # The layout's colours (Amendment 3), from the page's own summary of what it drew.
    boardS = json.loads((a.out / "snap" / "S.stop1.board.json").read_bytes())
    _, sS1 = res["S"].snap("stop1")
    _, sS2 = res["S"].snap("stop2")
    if sS1 and sS2:
        check_pcb_colours("S: stop1", pages["stop1"], boardS, "+3V3", "status", "st-out",
                          "red: 3V3-RED, the deliberate violation")
        vled = net_named(boardS, "VLED")
        for tag, snap, rail in (("stop1", sS1, True), ("stop2", sS2, False)):
            uv = by(snap["nets"], "net").get(vled, {}).get("uv")
            top = scale_top(snap, boardS)
            k = vbin(uv, top) if uv is not None else None
            _, _, page_top = pcb_net(pages[tag], boardS, "VLED", "voltage")
            check(page_top == top, f"S: {tag}: the layout's voltage scale tops at {top / 1e6} V, the board's "
                  "highest value rounded up to 0.5 V", f"the page's {page_top}")
            check(k is not None and ((k > 0) if rail else (k == 0)),
                  f"S: {tag}: VLED at {uv} uV is in bin {k} of the ramp "
                  f"({'its rail value: the rail is on' if rail else 'the lightest: the rail has decayed'})")
            if k is not None:
                check_pcb_colours(f"S: {tag}", pages[tag], boardS, "VLED", "voltage", f"vb-{k}",
                                  f"VLED at {uv} uV, scale top {top} uV")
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
        pW = page_ok(a, res["W"], "stop2")
        check_pcb_colours("W", pW, boardW, "LED_DIN", "status", "st-out", "red: LSW-3 out")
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
    n, layouts = prepare(a.bb, a.work)
    check(n == 7 and layouts, f"the project copies in {a.work}, with the main board's {n} sheets and its layout")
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
