#!/usr/bin/env python3
"""Phase A item 2: window-ending edge densities from a run pair (research report section 8).

    edges.py <run_dir_defaults> <run_dir_reference | -> [--json out.json] [options]

Reads each run's events.jsonl (records: spec/event-stream.md; serialised by bbcore/src/event.rs),
bb's summary lines (stdout.txt from run_matrix.sh, or <run_dir>.log from the gate scripts) and the
bindings (the board file's *bb directives, or the project's bb.toml [[bind]] / [[device]] with the
bench's [analog] nets and [[action]] triggers; found through cmd.txt, or --netlist / --project and
--bench). Standard library only. See README.md next to this file for every output field.

What it computes:
  * the CPU's output pins that another engine consumes ("watched": glue into the analog deck,
    digital-only nets read by a device or another CPU, bench trigger edges, and every engine-internal
    '#' output the CPU reports: #oe, #smp, #run, #hfxo, #nvmc, #saadc, #pof*), against probe-only
    outputs;
  * from the reference run (or, with '-', the defaults run's own pin_edge records): every watched CPU
    output edge and every input crossing delivered to the CPU, per lattice cell;
  * from the defaults run's grant records, the class of each lattice cell: a quiet grant, split by
    its quiet set Q (bb's 'quiet sets' line; the CPU is promised only when it is in Q), a
    loop-capped one-cell grant, or a grant of an acyclic plan. A loop-capped one-cell cell is NOT
    necessarily an awake CPU: it is also the Query back-off tail after the CPU fell asleep, and a
    cell where another candidate (a device) could not promise;
  * where <cpu>.#run is in the records (or borrowed with --run-state-from from a run with identical
    grant records), the split of the one-cell cells into awake cells (#run high at some instant in
    the cell) and asleep (back-off) cells, and the awake stretches;
  * inside the loop-capped stretches and, where #run is known, inside the awake stretches: run
    lengths in cells between consecutive watched edges, rho;
  * for a single-CPU loop (plan 'CPU -> ngspice'), the Query back-off schedule reconstructed from
    the grant records (bbcore/src/scheduler.rs:884-915), checked against bb's Query count;
  * a simulated Algorithm S (report section 5.2) window count for each W, with and without also
    ending a window at each CPU input crossing, against the defaults run's grant count, with its
    rollbacks, over the loop-capped cells, over the awake cells (where #run is known) and over the
    whole run.
"""

import argparse
import bisect
import json
import math
import os
import re
import shlex
import statistics
import sys
import tomllib
from collections import Counter, OrderedDict

UNITS = {"fs": 1, "ps": 10**3, "ns": 10**6, "us": 10**9, "ms": 10**12, "s": 10**15}


def parse_time(s):
    """'10us' -> femtoseconds (int). Integer mantissa or a decimal one."""
    m = re.fullmatch(r"\s*([0-9]+(?:\.[0-9]+)?)\s*(fs|ps|ns|us|ms|s)\s*", s)
    if not m:
        raise ValueError(f"not a time: {s!r}")
    num, unit = m.groups()
    if "." in num:
        whole, frac = num.split(".")
        scale = UNITS[unit]
        return int(whole) * scale + int(frac.ljust(15, "0")[:15]) * scale // 10**15
    return int(num) * UNITS[unit]


def fmt_fs(t):
    for unit in ("s", "ms", "us", "ns", "ps"):
        if t % UNITS[unit] == 0 and t >= UNITS[unit]:
            return f"{t // UNITS[unit]}{unit}"
    return f"{t}fs"


# --------------------------------------------------------------------------------------------------
# Run directory contents


def read_events(run_dir):
    path = os.path.join(run_dir, "events.jsonl")
    grants, edges, logs, other = [], [], 0, Counter()
    with open(path) as f:
        for line in f:
            r = json.loads(line)
            t = r.get("type")
            if t == "grant":
                grants.append((r["t_fs"], r["until_fs"], r["limited_by"]))
            elif t == "pin_edge":
                edges.append((r["t_fs"], r["net"], r["driver"], r["level"]))
            else:
                other[t] += 1
    return grants, edges, other


def read_summary(run_dir):
    """bb run's summary lines: run_matrix.sh's stdout.txt (with its stderr.txt appended: bb writes the
    summary, the 'quiet sets' line included, to stdout, cli/src/main.rs:2089-2114, although ADR-014
    says stderr), else the gate scripts' <dir>.log."""
    so = os.path.join(run_dir, "stdout.txt")
    if os.path.exists(so):
        text = ""
        for q in (so, os.path.join(run_dir, "stderr.txt")):
            if os.path.exists(q):
                with open(q, errors="replace") as f:
                    text += f.read()
        return so, text
    q = run_dir.rstrip("/") + ".log"
    if os.path.exists(q):
        with open(q, errors="replace") as f:
            return q, f.read()
    return None, ""


def summary_fields(text):
    out = {}
    m = re.search(r"^bb run: simulated (\S+) in (\d+) grants \((.*)\)$", text, re.M)
    if m:
        out["simulated"] = m.group(1)
        out["grants"] = int(m.group(2))
        out["plan_line"] = m.group(3)
        out["cyclic"] = "feedback loop" in m.group(3)
        q = re.search(r"renode quantum (\S+?)[,)]", m.group(0))
        if q:
            out["lattice_fs"] = parse_time(q.group(1))
        q = re.search(r"max quantum (\S+?)[,)]", m.group(0))
        if q:
            out["max_quantum_fs"] = parse_time(q.group(1))
    m = re.search(r"^bb run: lookahead: (\d+) grants with a Query, (\d+) quiet grants, (\d+) promises broken",
                  text, re.M)
    if m:
        out["queried_grants"], out["quiet_grants"], out["promises_broken"] = map(int, m.groups())
    m = re.search(r"^bb run: lookahead: quiet sets: (.*)$", text, re.M)
    if m:
        out["quiet_sets"] = m.group(1)
        out["quiet_sets_parsed"] = parse_quiet_sets(m.group(1))
    out["lookahead_on"] = bool(re.search(r"^bb run: simulated .*lookahead on", text, re.M))
    return out


def parse_quiet_sets(text):
    """bb's 'quiet sets' line (cli/src/main.rs:1966-1981, printed to stdout at :2114):
    '{devices} 271 (0 with an early stop), {U10} 2 (2 with an early stop)'. Members are joined by
    '+'. 'with an early stop' counts the grants with a producer P that may stop early
    (`p.stop.is_some()`, cli/src/main.rs:1976; bbcore/src/scheduler.rs:700), not the grants that did
    stop early (those are the `stop:<P>` records)."""
    sets = []
    for m in re.finditer(r"\{([^}]*)\} (\d+) \((\d+) with an early stop\)", text):
        members = sorted(filter(None, m.group(1).split("+")))
        sets.append({"set": "{" + m.group(1) + "}", "members": members, "bb_grants": int(m.group(2)),
                     "bb_with_producer": int(m.group(3))})
    return sets


def read_cmd(run_dir):
    p = os.path.join(run_dir, "cmd.txt")
    if not os.path.exists(p):
        return None
    with open(p) as f:
        return shlex.split(f.read())


def cmd_opts(argv):
    """The bb run options this script needs, from a command line."""
    o = {"adc_push": "change", "lookahead": "on", "probes": [], "sample_rate": None}
    i = 0
    while argv and i < len(argv):
        a = argv[i]
        nxt = argv[i + 1] if i + 1 < len(argv) else None
        if a in ("--netlist", "--project", "--bench", "--target", "--max-quantum", "--renode-quantum",
                 "--adc-push", "--lookahead", "--sample-rate", "--for"):
            o[a[2:].replace("-", "_")] = nxt
            i += 2
            continue
        if a == "--probe":
            o["probes"].append(nxt)
            i += 2
            continue
        i += 1
    return o


# --------------------------------------------------------------------------------------------------
# Bindings


class Binding:
    def __init__(self, ref, pin, model, net, source):
        self.ref, self.pin, self.model, self.net, self.source = ref, pin, model, net, source

    @property
    def kernel_net(self):
        return f"{self.ref}.{self.pin}"


def strip_board(name):
    """'main:U10.P1.04' -> 'U10.P1.04' (the event stream's kernel net names carry no board)."""
    return name.split(":", 1)[1] if ":" in name else name


def bindings_from_board_file(path):
    binds, digital_only, parts = [], set(), {}
    with open(path) as f:
        for n, line in enumerate(f, 1):
            if not line.startswith("*bb "):
                continue
            tok = line.split()
            kind = tok[1] if len(tok) > 1 else ""
            kv = dict(t.split("=", 1) for t in tok[2:] if "=" in t)
            if kind == "pin" and len(tok) > 2:
                ref, pin = tok[2].split(".", 1)
                binds.append(Binding(ref, pin, kv.get("model", ""), kv.get("net"), f"{path}:{n}"))
            elif kind == "digital" and len(tok) > 2:
                digital_only.add(tok[2])
            elif kind == "part" and len(tok) > 2:
                parts[tok[2]] = kv
    # A net is in the analog scope (a digital_out on it gets glue; a digital_in on it is thresholded by
    # the analog engine) unless `*bb digital` makes it digital-only (ADR-014 D4).
    scope = lambda net: net is not None and net not in digital_only  # noqa: E731
    return {"kind": "board file", "path": path, "binds": binds, "parts": parts, "in_scope": scope,
            "digital_only": sorted(digital_only), "triggers": []}


def bindings_from_project(project, bench):
    with open(os.path.join(project, "bb.toml"), "rb") as f:
        toml = tomllib.load(f)
    binds, parts = [], {}
    for b in toml.get("bind", []):
        pin = strip_board(b["pin"])
        ref, p = pin.split(".", 1)
        net = strip_board(b["net"]) if "net" in b else None
        binds.append(Binding(ref, p, b.get("model", ""), net, "bb.toml [[bind]]"))
    for d in toml.get("device", []):
        ref = strip_board(d["ref"])
        parts[ref] = {"package": d.get("package", ""), "device": "1"}
        for b in d.get("bind", []):
            # A device pin's direction is in its package (pins.toml); here it is inferred from the
            # one-driver rule: on a net a CPU digital_out drives, the device reads; on a net a CPU
            # digital_in reads, the device drives (model "device", neither digital_in nor _out).
            binds.append(Binding(ref, b["pin"], "device", strip_board(b["net"]), "bb.toml [[device.bind]]"))
    analog_nets, triggers = None, []
    if bench:
        with open(bench, "rb") as f:
            bt = tomllib.load(f)
        if "analog" in bt and "nets" in bt["analog"]:
            analog_nets = {strip_board(n) for n in bt["analog"]["nets"]}
        for a in bt.get("action", []):
            if "after" in a and "edge" in a["after"]:
                triggers.append(strip_board(a["after"]["edge"]))
    # Without [analog] nets every bound net is in the analog scope (spec/project.md; ADR-014 D4).
    scope = (lambda net: net is not None) if analog_nets is None else (lambda net: net in analog_nets)
    return {"kind": "project", "path": project, "bench": bench, "binds": binds, "parts": parts,
            "in_scope": scope, "analog_nets": sorted(analog_nets) if analog_nets is not None else None,
            "triggers": triggers}


def is_device_part(b, ref, cpus):
    """A part with engine pins that is not the CPU is a device (board files bind only CPU and device
    pins with *bb pin; spec/package.md section 12). Projects mark their [[device]] parts."""
    if ref in cpus:
        return False
    return "device" in b["parts"].get(ref, {}) or any(x.ref == ref for x in b["binds"])


def same_net(a, c):
    # Circuit net names compare case-insensitively (cli/src/devices.rs direct_inputs, board.rs).
    return a is not None and c is not None and a.lower() == c.lower()


def classify_outputs(b, cpus, cpu_edges_by_net, overrides):
    """Every CPU output: watched (another engine consumes it) or probe-only."""
    rows = OrderedDict()
    binds = b["binds"]
    for x in binds:
        if x.ref not in cpus or x.model != "digital_out":
            continue
        consumers = []
        if x.net is not None and b["in_scope"](x.net):
            consumers.append("analog (glue on net %s)" % x.net)
        for y in binds:
            if y is x or not same_net(y.net, x.net) or y.model == "digital_out":
                continue
            if is_device_part(b, y.ref, cpus):
                # cli/src/devices.rs:42 direct_inputs: a device digital_in reads the CPU's kernel net.
                consumers.append(f"{y.ref}.{y.pin} (device input, direct route)")
            elif y.ref in cpus and y.model == "digital_in" and not b["in_scope"](y.net):
                consumers.append(f"{y.ref}.{y.pin} (CPU input, direct)")
        if any(same_net(t, x.kernel_net) or same_net(t, x.net) for t in b["triggers"]):
            consumers.append("bench [[action]] after.edge")
        rows[x.kernel_net] = {
            "net": x.kernel_net, "bound_net": x.net, "model": x.model, "binding": x.source,
            "class": "watched" if consumers else "probe_only",
            "consumers": consumers,
            "reason": "; ".join(consumers) if consumers else
            ("no net= (kernel net only)" if x.net is None else f"net {x.net} is digital-only and no other engine reads it"),
        }
    # Engine-internal outputs ('#'): they exist only when the analog side binds them (#oe: the pi
    # tristate glue, ADR-009 D5; #smp: the loading adc_in's pin_load view, ADR-008 D7; #run, #hfxo,
    # #nvmc, #saadc: the supply_load view, ADR-009 D4; #pof*: the POF comparator view, ADR-009 D6).
    for net in sorted(cpu_edges_by_net):
        if net in rows:
            continue
        if "#" in net:
            rows[net] = {"net": net, "bound_net": None, "model": "engine output " + net.split("#", 1)[1],
                         "binding": "pin_edge records", "class": "watched",
                         "consumers": ["analog (engine-internal output bound to a view)"],
                         "reason": "engine-internal '#' output, reported only when the analog side binds it"}
        else:
            rows[net] = {"net": net, "bound_net": None, "model": "?", "binding": "pin_edge records only",
                         "class": "unclassified", "consumers": [],
                         "reason": "a CPU-driven pin_edge net with no binding found (use --watched/--probe-only)"}
    for net, cls in overrides.items():
        row = rows.setdefault(net, {"net": net, "bound_net": None, "model": "?", "binding": "override",
                                    "consumers": []})
        row["class"] = cls
        row["reason"] = f"--{cls.replace('_', '-')} override"
    return rows


def cpu_inputs(b, cpus):
    """The nets on which a pin_edge record not driven by the CPU is an input delivered to it."""
    rows = []
    for x in b["binds"]:
        if x.ref not in cpus or x.model not in ("digital_in", "adc_in"):
            continue
        in_scope = b["in_scope"](x.net)
        nets, via = [], ""
        if x.model == "digital_in":
            dev = [y for y in b["binds"] if is_device_part(b, y.ref, cpus) and same_net(y.net, x.net)
                   and y.model != "digital_in"]
            if dev:
                # Read straight from the device's kernel net (cli/src/devices.rs:42 direct_inputs).
                nets, via = [f"{dev[0].ref}.{dev[0].pin}"], "device kernel net (direct route)"
            else:
                # The analog engine's threshold crossing (driver ngspice.<cpu>.<pin>), or a bench
                # [[playback]] / set into the pin (driver bench.<cpu>.<pin>): both on the pin's
                # kernel net (cli/src/elab.rs: the bench drives the MCU input's kernel net).
                nets, via = [x.kernel_net], "the pin's kernel net (analog threshold or bench)"
        else:
            via = "adc_in: pushes are not records"
        rows.append({"net": x.kernel_net, "bound_net": x.net, "model": x.model, "in_analog_scope": in_scope,
                     "record_nets": nets, "via": via})
    return rows


# --------------------------------------------------------------------------------------------------
# Statistics


def dist(values):
    if not values:
        return {"count": 0}
    v = sorted(values)
    n = len(v)
    p90 = v[max(0, math.ceil(0.9 * n) - 1)]
    return {"count": n, "min": v[0], "median": statistics.median(v), "p90": p90, "max": v[-1],
            "mean": round(sum(v) / n, 3)}


def hist(values):
    """Bins 0, 1, 2-3, 4-7, 8-15, ... (cells)."""
    c = Counter()
    for x in values:
        if x <= 0:
            c[(0, 0)] += 1
        else:
            lo = 1 << (x.bit_length() - 1)
            c[(lo, 2 * lo - 1)] += 1
    return [{"cells": f"{lo}" if lo == hi else f"{lo}-{hi}", "count": c[(lo, hi)]} for lo, hi in sorted(c)]


def cell_of(t, L):
    """Edge at t (fs) lies in cell m = (mL, (m+1)L]; None for t <= 0 (initial values)."""
    if t <= 0:
        return None
    return -(-t // L) - 1


# --------------------------------------------------------------------------------------------------
# Grant classification


def classify_grants(grants, L, cyclic, promisers):
    """Per grant: quiet | one_cell | acyclic (see README: the rules follow bbcore/src/scheduler.rs).
    'one_cell' is a loop-capped grant: awake CPU, back-off tail, or a candidate without a promise."""
    out = []
    for t0, t1, lim in grants:
        n = (t1 - t0) / L
        if not cyclic:
            cls = "acyclic"
        elif lim == "loop_quantum":
            cls = "one_cell"
        elif lim.startswith("stop:") or t1 - t0 > L:
            cls = "quiet"
        elif lim.startswith("engine:") and lim[len("engine:"):] in promisers:
            cls = "quiet"
        else:
            cls = "one_cell"
        out.append((t0, t1, lim, cls, n))
    return out


def stretches_of(classified, L):
    """Maximal runs of consecutive one-cell grants, as [first cell, end cell)."""
    spans, cur = [], None
    for t0, t1, _, cls, _ in classified:
        a, b = t0 // L, -(-t1 // L)
        if cls == "one_cell":
            if cur is not None and cur[1] == a:
                cur[1] = b
            else:
                cur = [a, b]
                spans.append(cur)
        else:
            cur = None
    return [tuple(s) for s in spans]


def runs_of(flags):
    """Maximal runs of true flags, as [a, b) cell spans."""
    spans, a = [], None
    for m, f in enumerate(flags):
        if f and a is None:
            a = m
        elif not f and a is not None:
            spans.append((a, m))
            a = None
    if a is not None:
        spans.append((a, len(flags)))
    return spans


# --------------------------------------------------------------------------------------------------
# Quiet sets


def attribute_quiet(quiet, sets, promisers):
    """Assign each quiet grant (index, limited_by) to one of bb's quiet sets, from the evidence in its
    record and the per-set counts. Evidence (README "Quiet sets"): `engine:<X>` with X a promising
    engine means X's promise bounded G, so X is in Q (the CPU, devices and bench have t_safe =
    Time::MAX: engines/cpu-renode/src/lib.rs:3529-3537, bbdev/src/engine.rs:341-343,
    bbbench/src/engine.rs:326-328; only ngspice's t_safe is finite); `stop:<X>` means X is the
    producer, outside Q, and the set has a producer. Then unit propagation: a set with no capacity
    left drops out; a set whose remaining capacity equals the number of unassigned grants that can
    still be in it takes them all (every set must be filled exactly when the totals agree).
    Returns ({index: set position}, {index: [candidate positions]} for the unresolved)."""
    n = len(sets)
    cand = {}
    for idx, lim in quiet:
        c = set(range(n))
        if lim.startswith("engine:") and lim[len("engine:"):] in promisers:
            c = {k for k in c if lim[len("engine:"):] in sets[k]["members"]}
        elif lim.startswith("stop:"):
            p = lim[len("stop:"):]
            c = {k for k in c if p not in sets[k]["members"] and sets[k]["bb_with_producer"] > 0}
        cand[idx] = c
    cap = [s["bb_grants"] for s in sets]
    pcap = [s["bb_with_producer"] for s in sets]
    stops = {idx for idx, lim in quiet if lim.startswith("stop:")}
    assign = {}
    exact = sum(cap) == len(quiet)

    def take(idx, k):
        assign[idx] = k
        cap[k] -= 1
        if idx in stops:
            pcap[k] -= 1

    changed = True
    while changed:
        changed = False
        for idx, _ in quiet:
            if idx in assign:
                continue
            c = {k for k in cand[idx] if cap[k] > 0 and (idx not in stops or pcap[k] > 0)}
            cand[idx] = c
            if len(c) == 1:
                take(idx, next(iter(c)))
                changed = True
        if exact and not changed:
            for k in range(n):
                if cap[k] <= 0:
                    continue
                can = [idx for idx, _ in quiet if idx not in assign and k in cand[idx]]
                if len(can) == cap[k]:
                    for idx in can:
                        take(idx, k)
                    changed = True
                    break
    return assign, {idx: sorted(cand[idx]) for idx, _ in quiet if idx not in assign}


# --------------------------------------------------------------------------------------------------
# The CPU's run state (#run)


def awake_flags(run_edges, ncells, L):
    """Cell m is awake if #run is 1 at some instant of (mL, (m+1)L]: the level carried in from the
    edges at t <= mL is 1, or an edge in the cell sets it to 1. The level before the first record is
    its complement (a trace's levels alternate: bbcore/src/scheduler.rs:1689 check_trace); #run is 1 out of
    reset (engines/cpu-renode/platforms/bb_nrf52_state.cs:30-33, :126)."""
    ev = sorted((t, lv) for t, lv in run_edges)
    lvl = 1 - ev[0][1] if ev else 1
    flags = bytearray(ncells)
    i, n = 0, len(ev)
    for m in range(ncells):
        lo, hi = m * L, (m + 1) * L
        while i < n and ev[i][0] <= lo:
            lvl = ev[i][1]
            i += 1
        a = lvl == 1
        while i < n and ev[i][0] <= hi:
            if ev[i][1] == 1:
                a = True
            lvl = ev[i][1]
            i += 1
        flags[m] = a
    return flags, (1 - ev[0][1] if ev else None)


# --------------------------------------------------------------------------------------------------
# Query back-off (ADR-003 D5.5), reconstructed from the grant records


def reconstruct_queries(cl, t_end):
    """For a single-candidate loop (the CPU is the only lookahead candidate: plan 'CPU -> ngspice';
    ngspice cannot be one, its Q = {ngspice} needs the CPU to stop early and Renode cannot,
    bbcore/src/engine.rs:257-259, bbcore/src/scheduler.rs:800-811): replay the Query back-off of
    bbcore/src/scheduler.rs:884-915. A grant is a Query opportunity when the loop cap binds
    (scheduler.rs:597-600: floor_L(g) > now + L); from the records that is every quiet grant (a quiet
    grant needs a Query) and every one-cell `loop_quantum` grant that does not end at t_end (a cap that
    ties with t_end is labelled loop_quantum by rank, scheduler.rs:1665-1680, but asks nothing). At an
    opportunity with skip > 0 the skip counts down; otherwise the CPU is queried: a quiet grant is a
    useful promise (misses = 0), a one-cell grant a miss (misses += 1, skip = min(2^misses, 64),
    scheduler.rs:139, 905-915). Not visible in the records: a loop_quantum grant whose non-loop bound
    lies in (now + L, now + 2L) (an ngspice breakpoint) asks nothing either; the count check against
    bb's 'grants with a Query' catches that. Returns (queries, [index of each failed Query],
    inconsistencies: quiet grants met while the replayed skip was > 0)."""
    misses = skip = 0
    queries, failed, bad = 0, [], 0
    for k, (t0, t1, lim, cls, _) in enumerate(cl):
        if cls == "quiet":
            if skip > 0:
                bad += 1
                skip = 0
            queries += 1
            misses = 0
            continue
        if cls != "one_cell" or lim != "loop_quantum" or t1 == t_end:
            continue
        if skip > 0:
            skip -= 1
            continue
        queries += 1
        failed.append(k)
        misses += 1
        skip = min(1 << min(misses, 31), 64)
    return queries, failed, bad


# --------------------------------------------------------------------------------------------------
# Stretch statistics


def stretch_stats(spans, w_cells, i_cells, ncells, max_list, L):
    """Run lengths between watched edges inside the given stretches ([a, b) cell spans)."""
    span_len = [b - a for a, b in spans]
    cells = sum(span_len)

    def in_spans(cs):
        out = []
        for m in cs:
            k = bisect.bisect_right(spans, (m, float("inf"))) - 1
            if k >= 0 and spans[k][0] <= m < spans[k][1]:
                out.append((k, m))
        return out

    w_in = in_spans(sorted(w_cells))
    i_in = in_spans(sorted(i_cells))
    gaps, leading, trailing, edge_free = [], [], [], []
    by_span = {}
    for k, m in w_in:
        by_span.setdefault(k, []).append(m)
    for k, (a, b) in enumerate(spans):
        ms = sorted(set(by_span.get(k, [])))  # distinct watched-edge cells of this stretch
        if not ms:
            edge_free.append(b - a)
            continue
        leading.append(ms[0] - a)
        trailing.append(b - 1 - ms[-1])
        gaps.extend(y - x for x, y in zip(ms, ms[1:]))
    distinct = len({m for _, m in w_in})
    i_by = Counter(k for k, _ in i_in)
    listed = [{"from_fs": a * L, "to_fs": b * L, "cells": b - a, "watched_edges": len(by_span.get(k, [])),
               "input_crossings": i_by.get(k, 0)} for k, (a, b) in enumerate(spans[:max_list])]
    stats = OrderedDict()
    stats["count"] = len(spans)
    stats["cells"] = cells
    stats["share_of_run"] = round(cells / ncells, 6) if ncells else None
    stats["length_cells"] = dist(span_len)
    stats["length_hist"] = hist(span_len)
    stats["watched_edges"] = len(w_in)
    stats["cells_with_watched_edge"] = distinct
    stats["rho_edges_per_cell"] = round(len(w_in) / cells, 6) if cells else None
    stats["rho_edge_cells_per_cell"] = round(distinct / cells, 6) if cells else None
    stats["input_crossings"] = len(i_in)
    stats["watched_edges_sharing_a_cell"] = len(w_in) - distinct
    stats["gaps_between_watched_edges"] = dist(gaps)
    stats["gaps_hist"] = hist(gaps)
    stats["leading_cells_before_first_edge"] = dist(leading)
    stats["trailing_cells_after_last_edge"] = dist(trailing)
    stats["edge_free_stretches"] = dist(edge_free)
    stats["first_stretches"] = listed
    return stats, [m for _, m in w_in], [m for _, m in i_in]


# --------------------------------------------------------------------------------------------------
# Algorithm S (report section 5.2), simulated on cells


def simulate_s(spans, W, edge_cells, input_cells):
    """Tile each span [a, b) with windows: a window from T0 ends at T0 + W, or at ceil_L of the first
    watched edge in it (cell m -> end m + 1: a rollback), or (input_cells given) at ceil_L of the first
    input crossing (no rollback), whichever is first."""
    ec = Counter(edge_cells)
    ecs = sorted(ec)
    ics = sorted(set(input_cells or ()))

    res = Counter()
    for a, b in spans:
        T0 = a
        while T0 < b:
            Te = min(T0 + W, b)
            i = bisect.bisect_left(ecs, T0)
            me = ecs[i] if i < len(ecs) and ecs[i] < Te else None
            j = bisect.bisect_left(ics, T0)
            mi = ics[j] if j < len(ics) and ics[j] < Te else None
            res["windows"] += 1
            if me is not None and (mi is None or me <= mi):
                Te = me + 1
                res["ended_by_edge"] += 1
                res["edges_inside"] += ec[me]
            elif mi is not None:
                Te = mi + 1
                res["ended_by_input"] += 1
            else:
                res["ended_at_W_or_span_end"] += 1
            T0 = Te
    return res


def simulate_hold(spans, W, edge_cells):
    """Section 5.2 as written: fixed windows of W; every distinct edge cell inside is a hold, a
    restore and a one-cell redo, not a window end."""
    cells = set(edge_cells)
    windows = sum(-(-(b - a) // W) for a, b in spans)
    holds = sum(1 for m in cells if any(a <= m < b for a, b in spans))
    return {"windows": windows, "holds_rollbacks": holds}


# --------------------------------------------------------------------------------------------------


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("defaults")
    ap.add_argument("reference", help="the one-cell reference run, or '-': take the edges from the defaults "
                                      "run (valid when its non-grant records match the reference's hashes)")
    ap.add_argument("--json", help="write the full result here")
    ap.add_argument("--netlist", help="the board file (default: from cmd.txt)")
    ap.add_argument("--project", help="the project directory (default: from cmd.txt)")
    ap.add_argument("--bench", help="the project's bench (default: from cmd.txt)")
    ap.add_argument("--cpu", action="append", help="the CPU engine's name (default: --target, or run.json)")
    ap.add_argument("--watched", default="", help="comma-separated kernel nets to force watched")
    ap.add_argument("--probe-only", default="", help="comma-separated kernel nets to force probe-only")
    ap.add_argument("--windows", default="1ms,10ms", help="Algorithm S window lengths W (default 1ms,10ms)")
    ap.add_argument("--lattice", help="the lattice L (default: bb's summary line, else 10us)")
    ap.add_argument("--max-stretches", type=int, default=20, help="stretches listed in the JSON (default 20)")
    ap.add_argument("--run-state-from", help="a run directory whose <cpu>.#run records give the awake split "
                                             "when the defaults run has none; its grant records must equal "
                                             "the defaults run's")
    a = ap.parse_args()

    no_ref = a.reference == "-"
    dg, de, dother = read_events(a.defaults)
    if no_ref:
        rg, re_, rother = [], de, dother
    else:
        rg, re_, rother = read_events(a.reference)
    dsum_path, dsum = read_summary(a.defaults)
    rsum_path, rsum = (None, "") if no_ref else read_summary(a.reference)
    ds, rs = summary_fields(dsum), summary_fields(rsum)
    argv = read_cmd(a.defaults) or (None if no_ref else read_cmd(a.reference)) or []
    co = cmd_opts(argv)
    rco = co if no_ref else cmd_opts(read_cmd(a.reference) or [])

    L = parse_time(a.lattice) if a.lattice else ds.get("lattice_fs") or rs.get("lattice_fs") or 10**10
    t_end = max([g[1] for g in dg] + [g[1] for g in rg])
    ncells = -(-t_end // L)
    warnings = []
    for g in dg + rg:
        if g[0] % L or (g[1] % L and g[1] != t_end):
            warnings.append(f"grant ({g[0]}, {g[1]}] is off the lattice {L}")
            break

    # Where the edges come from. With '-', the defaults run's own pin_edge records stand in for the
    # reference's: the gates require them equal (non-grant records byte-identical), and run_matrix's
    # hashcheck.txt (mode nongrant) shows this run's non-grant records equal the committed ones.
    ref_source = OrderedDict([("kind", "reference run"), ("dir", None if no_ref else os.path.abspath(a.reference))])
    if no_ref:
        ref_source["kind"] = "defaults run (no reference given)"
        hc = os.path.abspath(os.path.join(a.defaults, "hashcheck.txt"))
        if os.path.exists(hc):
            with open(hc) as f:
                lines = [ln.strip() for ln in f if ln.strip()]
            ok = [ln for ln in lines if ln.endswith(": OK")]
            # events.jsonl (hash mode all) or non-grant-records (mode nongrant) holds the pin_edge records.
            ref_source["hashcheck"] = {"file": hc, "lines": lines, "all_ok": bool(lines) and len(ok) == len(lines),
                                       "pin_edge_records_checked": any(ln in ("non-grant-records: OK", "events.jsonl: OK")
                                                                       for ln in ok)}
            if not (ref_source["hashcheck"]["all_ok"] and ref_source["hashcheck"]["pin_edge_records_checked"]):
                warnings.append(f"reference '-': {hc} does not show the pin_edge records equal to the committed ones")
        else:
            ref_source["hashcheck"] = None
            warnings.append("reference '-': no hashcheck.txt in the defaults run; its edges are not checked "
                            "against the committed reference")

    # --- bindings ------------------------------------------------------------------------------
    netlist = a.netlist or co.get("netlist")
    project = a.project or co.get("project")
    bench = a.bench or co.get("bench")
    if netlist:
        b = bindings_from_board_file(netlist)
    elif project:
        b = bindings_from_project(project, bench)
    else:
        sys.exit("edges.py: no bindings: give --netlist or --project/--bench (no cmd.txt in the run dirs)")
    cpus = a.cpu or ([co["target"]] if co.get("target") else [])
    if not cpus:
        rj = os.path.join(a.defaults, "run.json")
        if os.path.exists(rj):
            with open(rj) as f:
                cpus = [strip_board(t["instance"]) for t in json.load(f).get("targets", [])]
    if not cpus:
        sys.exit("edges.py: which engine is the CPU? give --cpu")
    cpus = set(cpus)
    cpu_prefixes = tuple(c + "." for c in cpus)

    overrides = {}
    for n in filter(None, a.watched.split(",")):
        overrides[n] = "watched"
    for n in filter(None, a.probe_only.split(",")):
        overrides[n] = "probe_only"

    cpu_edges = [e for e in re_ if e[2].startswith(cpu_prefixes)]
    cpu_edges_by_net = Counter(e[1] for e in cpu_edges)
    outs = classify_outputs(b, cpus, cpu_edges_by_net, overrides)
    for net, row in outs.items():
        row["edges_reference"] = cpu_edges_by_net.get(net, 0)
    watched = {n for n, r in outs.items() if r["class"] == "watched"}
    probe_only = {n for n, r in outs.items() if r["class"] == "probe_only"}
    unclassified = {n for n, r in outs.items() if r["class"] == "unclassified"}

    ins = cpu_inputs(b, cpus)
    input_nets = {n for r in ins for n in r["record_nets"]}
    input_edges = [e for e in re_ if e[1] in input_nets and not e[2].startswith(cpu_prefixes)]
    for r in ins:
        r["crossings_reference"] = sum(1 for e in input_edges if e[1] in r["record_nets"])

    # Engines that can make a lookahead promise: every engine but the analog one (ngspice keeps the
    # default quiet_until = now, bbcore/src/engine.rs:218; Renode, devices and bench override it).
    promisers = {lim[len("engine:"):] for _, _, lim in dg if lim.startswith("engine:")} - {"ngspice"}
    promisers |= cpus | {"devices", "bench"}

    # --- the reference run: edges and inputs per cell -------------------------------------------
    w_edges = [e for e in re_ if e[1] in watched and e[2].startswith(cpu_prefixes)]
    w_cells = [c for c in (cell_of(e[0], L) for e in w_edges) if c is not None]
    w_initial = sum(1 for e in w_edges if cell_of(e[0], L) is None)
    i_cells = [c for c in (cell_of(e[0], L) for e in input_edges) if c is not None]

    # The CPU's platform: Breadboard's nRF52840 or not (an STM32), from run.json's platform ids or the
    # board file's `*bb part <cpu>` line (package=nordic/... or platform=nrf52840).
    nrf = False
    rj = os.path.join(a.defaults, "run.json")
    if os.path.exists(rj):
        with open(rj) as f:
            nrf = any("nrf52840" in pl.get("id", "") for pl in json.load(f).get("platforms", []))
    for c in cpus:
        kv = b["parts"].get(c, {})
        if "nrf52840" in kv.get("platform", "") or kv.get("package", "").startswith(("nordic/", "raytac/")):
            nrf = True

    # ADC pushes are not records. --adc-push every pushes at every lattice point; at bb's default
    # (change) a push is at most one per lattice point where the value changes, which nets.csv shows
    # when the adc_in net is probed at the lattice rate.
    def adc_estimate(run_dir, opts):
        res = []
        adc = [r for r in ins if r["model"] == "adc_in" and r["bound_net"]]
        if not adc:
            return res
        path = os.path.join(run_dir, "nets.csv")
        header = None
        prev, changes, period, last_t = {}, Counter(), None, None
        if os.path.exists(path):
            with open(path) as f:
                header = f.readline().rstrip("\n").split(",")
                idx = {name: k for k, name in enumerate(header)}
                want = {r["bound_net"]: idx.get(r["bound_net"]) for r in adc}
                for line in f:
                    parts = line.rstrip("\n").split(",")
                    t = int(parts[0])
                    if last_t is not None and period is None:
                        period = t - last_t
                    last_t = t
                    for net, k in want.items():
                        if k is None:
                            continue
                        v = parts[k]
                        if net in prev and v != prev[net]:
                            changes[net] += 1
                        prev[net] = v
        for r in adc:
            e = {"pin": r["net"], "net": r["bound_net"], "adc_push": opts.get("adc_push") or "change"}
            if e["adc_push"] == "every":
                e["pushes"] = ncells
                e["pushes_per_cell"] = 1.0
                e["note"] = "--adc-push every: one push per lattice point"
            elif header is None or r["bound_net"] not in header:
                e["pushes"] = None
                e["note"] = ("not probed: pushes are not records; a probe of the adc_in net at the lattice "
                             "rate (--probe net:<net>, the default sample rate) lets this estimate them")
            elif period != L:
                e["pushes"] = None
                e["note"] = f"probed at {period} fs, not at the lattice: no estimate"
            else:
                # The push key (bbcore/src/pin.rs:99-113, engines/analog-ngspice/src/lib.rs:231-241):
                # nRF52840 SAADC pins push on any whole-microvolt change (cli/src/board.rs:1243-1249),
                # every other adc_in on a change of its 12-bit code (cli/src/board.rs:1272-1279).
                # nets.csv prints volts to 6 decimals at every lattice point (the default sample
                # rate), so its changes equal the uV pushes up to the [0, vref] clamp, and bound
                # the code pushes from above.
                n = changes[r["bound_net"]]
                e["value_changes_at_lattice_points"] = n
                e["push_key"] = "microvolts" if nrf else "code12"
                if nrf:
                    e["pushes"] = n
                    e["note"] = "nRF SAADC key (whole uV): pushes = lattice points where the probed value changed"
                else:
                    e["pushes"] = None
                    e["pushes_upper_bound"] = n
                    e["note"] = "12-bit code key: pushes <= lattice points where the probed value changed"
            res.append(e)
        return res

    # --- the defaults run: classify every grant and cell --------------------------------------------
    cyclic = ds.get("cyclic")
    cyclic_src = "bb summary line"
    if cyclic is None:
        cyclic = any(lim == "loop_quantum" or lim.startswith("stop:") for _, _, lim in dg + rg)
        cyclic_src = "records (a loop_quantum or stop: grant)"
    cl = classify_grants(dg, L, cyclic, promisers)
    classes = OrderedDict((k, {"grants": 0, "cells": 0}) for k in ("quiet", "one_cell", "acyclic"))
    for _, _, _, cls, n in cl:
        classes[cls]["grants"] += 1
        classes[cls]["cells"] += n
    for v in classes.values():
        v["cells"] = int(v["cells"]) if float(v["cells"]).is_integer() else v["cells"]
    classes["one_cell"]["label"] = "loop-capped one-cell grants (awake CPU or back-off; see loop_capped_stretches)"
    if "quiet_grants" in ds:
        classes["quiet"]["stdout_quiet_grants"] = ds["quiet_grants"]
        classes["quiet"]["matches_stdout"] = classes["quiet"]["grants"] == ds["quiet_grants"]
        if not classes["quiet"]["matches_stdout"]:
            warnings.append(f"quiet grants from records {classes['quiet']['grants']} != bb's {ds['quiet_grants']}")

    # Quiet grants by quiet set Q. The CPU is promised (asleep or idle, ADR-003 D5) only in a grant
    # whose Q holds it; with Q = {devices} the CPU runs unpromised (awake or not) through the grant.
    sets = [dict(s) for s in ds.get("quiet_sets_parsed", [])]
    quiet_idx = [(k, c[2]) for k, c in enumerate(cl) if c[3] == "quiet"]
    set_of = {}
    unresolved = {}
    if sets:
        set_of, unresolved = attribute_quiet(quiet_idx, sets, promisers)
    elif quiet_idx and cpus:
        warnings.append("quiet grants but no 'quiet sets' line in bb's summary: Q is not known per grant")
    for k, s in enumerate(sets):
        s["cpu_in_q"] = bool(cpus & set(s["members"]))
        s["label"] = ("CPU in Q: the CPU promised quiet outputs" if s["cpu_in_q"] else
                      "CPU not in Q: the CPU runs unpromised (awake or asleep) through the grant")
        mine = [i for i, kk in set_of.items() if kk == k]
        s["grants_attributed"] = len(mine)
        s["cells_attributed"] = int(sum(cl[i][4] for i in mine))
        s["stop_records"] = sum(1 for i in mine if cl[i][2].startswith("stop:"))
        s["limited_by"] = dict(sorted(Counter(cl[i][2] for i in mine).items()))
    amb = OrderedDict([("grants", len(unresolved)), ("cells", int(sum(cl[i][4] for i in unresolved))),
                       ("candidate_sets", dict(sorted(Counter(
                           "|".join(sets[k]["set"] for k in c) for c in unresolved.values()).items()))),
                       ("limited_by", dict(sorted(Counter(cl[i][2] for i in unresolved).items())))])
    if sets and sum(s["bb_grants"] for s in sets) != len(quiet_idx):
        warnings.append(f"bb's quiet sets count {sum(s['bb_grants'] for s in sets)} grants, the records "
                        f"{len(quiet_idx)}")
    classes["quiet"]["by_set"] = sets
    classes["quiet"]["unattributed"] = amb

    # Per cell: its grant's class, and for a quiet cell its set (position in `sets`, -1 unattributed).
    cell_cls = bytearray(ncells)   # 0 quiet, 1 one_cell, 2 acyclic
    cell_set = [None] * ncells if sets else None
    code = {"quiet": 0, "one_cell": 1, "acyclic": 2}
    for k, (t0, t1, _, cls, _) in enumerate(cl):
        a0, b0 = t0 // L, -(-t1 // L)
        for m in range(a0, min(b0, ncells)):
            cell_cls[m] = code[cls]
            if cell_set is not None and cls == "quiet":
                cell_set[m] = set_of.get(k, -1)

    spans = stretches_of(cl, L)

    # --- the CPU's run state (#run): awake and asleep cells ----------------------------------------
    run_src = None
    run_edges = []
    for cpu in sorted(cpus):
        ev = [(e[0], e[3]) for e in de if e[1] == f"{cpu}.#run"]
        if ev:
            run_src = OrderedDict([("cpu", cpu), ("source", "defaults run's pin_edge records"),
                                   ("dir", os.path.abspath(a.defaults))])
            run_edges = ev
            break
    if run_src is None and a.run_state_from:
        og, oe, _ = read_events(a.run_state_from)
        if og != dg:
            sys.exit(f"edges.py: --run-state-from {a.run_state_from}: its grant records differ from the "
                     f"defaults run's ({len(og)} against {len(dg)} grants): the run state cannot be borrowed")
        for cpu in sorted(cpus):
            ev = [(e[0], e[3]) for e in oe if e[1] == f"{cpu}.#run"]
            if ev:
                run_src = OrderedDict([("cpu", cpu), ("source", "borrowed: --run-state-from, grant records "
                                                                "identical to the defaults run's"),
                                       ("dir", os.path.abspath(a.run_state_from))])
                run_edges = ev
                break
        if run_src is None:
            sys.exit(f"edges.py: --run-state-from {a.run_state_from}: no <cpu>.#run records")

    run_state = None
    awake = None
    awake_spans = []
    asleep = None
    xtab = None
    if run_src is not None:
        awake, initial = awake_flags(run_edges, ncells, L)
        level, last, high = initial, 0, 0
        for t, lv in sorted(run_edges):
            if level:
                high += t - last
            level, last = lv, t
        if level:
            high += t_end - last
        run_state = OrderedDict(run_src)
        run_state.update({"edges": len(run_edges), "wakes": sum(1 for _, lv in run_edges if lv == 1),
                          "initial_level": initial, "fraction_high": round(high / t_end, 6),
                          "awake_cells": sum(awake), "awake_share": round(sum(awake) / ncells, 6)})
        one = [cell_cls[m] == 1 for m in range(ncells)]
        awake_spans = runs_of([one[m] and awake[m] for m in range(ncells)])
        # Asleep one-cell cells, by their place in their loop-capped stretch: before its first awake
        # cell, between awake cells (a sleep shorter than the back-off could use), or after its last
        # awake cell (the back-off tail before the Query that brings the next quiet grant).
        lead = mid = tail = 0
        tails = []
        for a0, b0 in spans:
            aw = [m for m in range(a0, b0) if awake[m]]
            if not aw:
                tail += b0 - a0
                tails.append(b0 - a0)
                continue
            lead += aw[0] - a0
            t_ = b0 - 1 - aw[-1]
            tail += t_
            tails.append(t_)
            mid += sum(1 for m in range(aw[0], aw[-1] + 1) if not awake[m])
        nsl = sum(1 for m in range(ncells) if one[m] and not awake[m])
        asleep = OrderedDict([("label", "asleep one-cell cells (#run 0 for the whole cell): the back-off "
                                        "tail, or a sleep the Query did not see"),
                              ("cells", nsl), ("share_of_run", round(nsl / ncells, 6)),
                              ("share_of_one_cell_cells", round(nsl / classes["one_cell"]["cells"], 6)
                               if classes["one_cell"]["cells"] else None),
                              ("before_first_awake_cell", lead), ("between_awake_cells", mid),
                              ("after_last_awake_cell", tail),
                              ("after_last_awake_cell_per_stretch", dist(tails)),
                              ("per_wake", round(nsl / run_state["wakes"], 3) if run_state["wakes"] else None)])
        # Cross-tab: cells by class (quiet by set) and #run.
        xtab = OrderedDict()

        def bump(key, aw_):
            row = xtab.setdefault(key, {"cells": 0, "awake": 0, "asleep": 0})
            row["cells"] += 1
            row["awake" if aw_ else "asleep"] += 1

        for m in range(ncells):
            c = cell_cls[m]
            if c == 0:
                k = cell_set[m] if cell_set is not None else None
                key = "quiet " + (sets[k]["set"] if k is not None and k >= 0 else "(set unattributed)")
            else:
                key = ("one_cell", "acyclic")[c - 1]
            bump(key, awake[m])

    # --- stretches ----------------------------------------------------------------------------------
    lc_stats, lc_w, lc_i = stretch_stats(spans, w_cells, i_cells, ncells, a.max_stretches, L)
    lc_stats = OrderedDict([("label", "loop-capped one-cell stretches (awake or back-off): maximal runs of "
                                      "consecutive one-cell grants; not the awake CPU")] + list(lc_stats.items()))
    aw_stats = aw_w = aw_i = None
    if run_state is not None:
        aw_stats, aw_w, aw_i = stretch_stats(awake_spans, w_cells, i_cells, ncells, a.max_stretches, L)
        aw_stats = OrderedDict([("label", "awake stretches: maximal runs of consecutive one-cell cells with "
                                          "#run 1 at some instant")] + list(aw_stats.items()))
    all_cells = sorted(set(w_cells))
    gaps_run = [y - x for x, y in zip(all_cells, all_cells[1:])]

    # --- Query back-off reconstruction --------------------------------------------------------------
    m_plan = re.search(r"plan (.*?)(, feedback loop)?, lookahead", ds.get("plan_line") or "")
    plan_engines = [s.strip() for s in m_plan.group(1).split("->")] if m_plan else []
    qrec = OrderedDict()
    single = cyclic and ds.get("lookahead_on") and len(cpus) == 1 and sorted(plan_engines) == sorted(
        list(cpus) + ["ngspice"])
    if not single:
        qrec["applicable"] = False
        qrec["why"] = ("needs a cyclic plan of exactly the CPU and ngspice with lookahead on (one lookahead "
                       f"candidate); plan engines {plan_engines}")
    else:
        nq, failed, bad = reconstruct_queries(cl, t_end)
        qrec["applicable"] = True
        qrec["queries_reconstructed"] = nq
        qrec["bb_grants_with_a_query"] = ds.get("queried_grants")
        qrec["matches_bb"] = nq == ds.get("queried_grants")
        qrec["quiet_grants_inside_a_replayed_skip"] = bad
        qrec["failed_queries"] = len(failed)
        if not qrec["matches_bb"] or bad:
            warnings.append(f"Query back-off replay: {nq} Queries against bb's {ds.get('queried_grants')}, "
                            f"{bad} inconsistencies: not used")
        else:
            fcells = sorted(cl[k][0] // L for k in failed)
            fset = set(fcells)
            tails = []
            for a0, b0 in spans:
                fs_ = [m for m in range(a0, b0) if m in fset]
                tails.append(b0 - a0 if not fs_ else b0 - 1 - fs_[-1])
            qrec["cells_after_last_failed_query"] = sum(tails)
            qrec["cells_after_last_failed_query_per_stretch"] = dist(tails)
            qrec["cells_up_to_last_failed_query"] = lc_stats["cells"] - sum(tails)
            qrec["note"] = ("a failed Query at the start of cell m means the CPU's promise ended before (m+1)L "
                            "(not useful: floor_L(q) <= mL, scheduler.rs:900-903): it is awake in cell m or wakes "
                            "in it (an inference; checked against #run where bound). So a stretch's back-off tail "
                            "lies after its last failed Query: back-off cells <= cells_after_last_failed_query, "
                            "and awake cells >= failed_queries")
            qrec["awake_cells_at_least"] = len(failed)
            qrec["backoff_cells_at_most"] = sum(tails)
            if run_state is not None:
                qrec["failed_query_cells_awake"] = sum(1 for m in fcells if awake[m])
                within = True
                for a0, b0 in spans:
                    fs_ = [m for m in range(a0, b0) if m in fset]
                    aw = [m for m in range(a0, b0) if awake[m]]
                    last_aw = aw[-1] if aw else a0 - 1
                    if fs_ and fs_[-1] > last_aw:
                        within = False
                qrec["backoff_tails_after_last_failed_query"] = within

    # --- Algorithm S --------------------------------------------------------------------------------
    one_cell_grants = classes["one_cell"]["grants"]
    s_rows = []
    scopes = [("loop_capped", spans, lc_w, lc_i, len(dg) - one_cell_grants)]
    if run_state is not None:
        # Every grant but the one-cell grants of awake cells stays as it is (quiet grants and the
        # asleep one-cell cells, which a back-off fix, not S, would remove).
        aw_cells = sum(b0 - a0 for a0, b0 in awake_spans)
        scopes.append(("awake", awake_spans, aw_w, aw_i, len(dg) - aw_cells))
    scopes.append(("whole_run", [(0, ncells)], w_cells, i_cells, 0))
    for wstr in filter(None, a.windows.split(",")):
        W = parse_time(wstr)
        Wc = max(1, W // L)
        for scope, sp, wc, ic, other in scopes:
            for with_inputs in (False, True):
                r = simulate_s(sp, Wc, wc, ic if with_inputs else None)
                total = r["windows"] + other
                s_rows.append({
                    "W": wstr, "W_cells": Wc, "scope": scope, "end_at_input_crossings": with_inputs,
                    "windows": r["windows"],
                    "rollbacks": r["ended_by_edge"],
                    "watched_edges_inside_windows": r["edges_inside"],
                    "windows_ended_by_input": r["ended_by_input"],
                    "windows_ended_at_W_or_span_end": r["ended_at_W_or_span_end"],
                    "other_grants_kept": other,
                    "grants_equivalent": total,
                    "attempts": total + r["ended_by_edge"],
                    "defaults_grants": len(dg),
                    "defaults_over_s": round(len(dg) / total, 3) if total else None,
                })
        for scope, sp, wc, ic, other in scopes:
            if scope == "whole_run":
                continue
            h = simulate_hold(sp, Wc, wc)
            s_rows.append({"W": wstr, "W_cells": Wc, "scope": scope, "variant": "hold (section 5.2 as written)",
                           "windows": h["windows"], "rollbacks": h["holds_rollbacks"], "other_grants_kept": other,
                           "grants_equivalent": h["windows"] + other,
                           "attempts": h["windows"] + other + h["holds_rollbacks"],
                           "defaults_grants": len(dg)})

    def key(e):
        return (e[0], e[1], e[2], e[3])

    result = OrderedDict()
    result["defaults_dir"] = os.path.abspath(a.defaults)
    result["reference_dir"] = None if no_ref else os.path.abspath(a.reference)
    result["edges_source"] = ref_source
    result["lattice_fs"] = L
    result["t_end_fs"] = t_end
    result["cells"] = ncells
    result["plan"] = {"cyclic": cyclic, "source": cyclic_src, "line": ds.get("plan_line"),
                      "engines": plan_engines, "quiet_sets": ds.get("quiet_sets"), "promisers": sorted(promisers)}
    result["cpu"] = sorted(cpus)
    result["bindings"] = {"kind": b["kind"], "path": b["path"], "bench": b.get("bench"),
                          "analog_nets": b.get("analog_nets"), "digital_only": b.get("digital_only"),
                          "bench_triggers": b["triggers"],
                          "outputs": list(outs.values()), "inputs": ins}
    result["watched_nets"] = sorted(watched)
    result["probe_only_nets"] = sorted(probe_only)
    result["unclassified_nets"] = sorted(unclassified)
    result["pin_edges_equal"] = None if no_ref else sorted(map(key, de)) == sorted(map(key, re_))
    result["reference"] = {
        "grants": None if no_ref else len(rg),
        "limited_by": None if no_ref else dict(sorted(Counter(g[2] for g in rg).items())),
        "watched_edges": {
            "total": len(w_edges), "at_t0": w_initial,
            "by_net": dict(sorted(Counter(e[1] for e in w_edges).items())),
            "rising": sum(1 for e in w_edges if e[3] == 1), "falling": sum(1 for e in w_edges if e[3] == 0),
            "cells_with_edge": len(set(w_cells)),
            "per_cell": round(len(w_cells) / ncells, 6) if ncells else None,
            "times_fs": [e[0] for e in w_edges],
        },
        "probe_only_edges": sum(1 for e in re_ if e[1] in probe_only and e[2].startswith(cpu_prefixes)),
        "input_crossings": {
            "total": len(input_edges), "by_net": dict(sorted(Counter(e[1] for e in input_edges).items())),
            "by_driver": dict(sorted(Counter(e[2] for e in input_edges).items())),
            "cells_with_crossing": len(set(i_cells)),
            "per_cell": round(len(i_cells) / ncells, 6) if ncells else None,
            "times_fs": [e[0] for e in input_edges],
        },
        "adc_pushes": adc_estimate(a.defaults if no_ref else a.reference, rco),
        "other_records": dict(sorted(rother.items())),
    }
    result["defaults"] = {
        "grants": len(dg), "summary": os.path.abspath(dsum_path) if dsum_path else None,
        "limited_by": dict(sorted(Counter(g[2] for g in dg).items())),
        "classes": classes,
        "adc_pushes": adc_estimate(a.defaults, co),
    }
    result["run_state"] = run_state
    result["cells_by_class_and_run_state"] = xtab
    result["loop_capped_stretches"] = lc_stats
    result["awake_stretches"] = aw_stats
    result["asleep_one_cell_cells"] = asleep
    result["query_backoff"] = qrec
    result["watched_edge_gaps_whole_run"] = {"cells": dist(gaps_run), "hist": hist(gaps_run)}
    result["algorithm_s"] = s_rows
    result["warnings"] = warnings

    # --- report ---------------------------------------------------------------------------------------
    p = print
    p(f"edges: L {fmt_fs(L)}, {ncells} cells ({fmt_fs(t_end)}), plan {'cyclic' if cyclic else 'acyclic'}"
      f" ({cyclic_src}), CPU {', '.join(sorted(cpus))}, bindings: {b['kind']} {b['path']}")
    if no_ref:
        hc = ref_source.get("hashcheck")
        p("edges: no reference run: edges from the defaults run" + (
            f" (hashcheck.txt all OK: {hc['all_ok']}, pin_edge records checked: {hc['pin_edge_records_checked']})"
            if hc else " (no hashcheck.txt: unchecked)"))
    for r in outs.values():
        p(f"edges:   output {r['net']:<20} {r['class']:<12} {r['edges_reference']:>7} edges  {r['reason']}")
    for r in ins:
        p(f"edges:   input  {r['net']:<20} {r['model']:<12} {r['crossings_reference']:>7} crossings"
          f"  (records on {', '.join(r['record_nets']) or '-'})")
    p(f"edges: {'defaults (as reference)' if no_ref else 'reference'}: "
      f"{'-' if no_ref else len(rg)} grants; watched edges {len(w_edges)} in {len(set(w_cells))} cells"
      f" ({result['reference']['watched_edges']['per_cell']} per cell); input crossings {len(input_edges)};"
      f" pin_edge records equal to the defaults run: {result['pin_edges_equal']}")
    for e in result["reference"]["adc_pushes"]:
        p(f"edges: reference adc_in {e['pin']}: pushes {e.get('pushes')} ({e['note']})")
    p("edges: defaults: %d grants: %s" % (len(dg), ", ".join(
        f"{k} {v['grants']} grants / {v['cells']} cells" for k, v in classes.items())))
    if "stdout_quiet_grants" in classes["quiet"]:
        p(f"edges:   quiet grants from records {classes['quiet']['grants']}, bb's summary"
          f" {classes['quiet']['stdout_quiet_grants']}")
    for s in sets:
        p(f"edges:   quiet set {s['set']:<14} bb {s['bb_grants']:>6} grants ({s['bb_with_producer']} with a producer);"
          f" attributed {s['grants_attributed']:>6} grants / {s['cells_attributed']:>7} cells"
          f" ({s['stop_records']} stop: records); {s['label']}")
    if amb["grants"]:
        p(f"edges:   quiet grants not attributable to one set: {amb['grants']} grants / {amb['cells']} cells,"
          f" candidates {amb['candidate_sets']}, limited_by {amb['limited_by']}")
    if run_state is not None:
        p(f"edges: run state {run_state['cpu']}.#run ({run_state['source']}): {run_state['wakes']} wakes, high"
          f" {run_state['fraction_high']:.4f} of the run, awake in {run_state['awake_cells']} cells"
          f" ({run_state['awake_share']} of the run)")
        for k_, v in xtab.items():
            p(f"edges:   cells {k_:<26} {v['cells']:>7}: awake {v['awake']:>7}, asleep {v['asleep']:>7}")
    else:
        p("edges: run state: no <cpu>.#run records (the awake split needs them; --run-state-from borrows them"
          " from a run with identical grant records)")
    o = lc_stats
    p(f"edges: loop-capped one-cell stretches (awake or back-off): {o['count']} ({o['cells']} cells,"
      f" {o['share_of_run']} of the run); watched edges {o['watched_edges']} in {o['cells_with_watched_edge']}"
      f" cells, rho {o['rho_edges_per_cell']}; input crossings {o['input_crossings']}")
    g = o["gaps_between_watched_edges"]
    if g["count"]:
        p(f"edges:   gaps between watched-edge cells inside them: n {g['count']}, min {g['min']},"
          f" median {g['median']}, p90 {g['p90']}, max {g['max']}; hist "
          + " ".join(f"{h['cells']}:{h['count']}" for h in o["gaps_hist"]))
    if aw_stats is not None:
        o = aw_stats
        p(f"edges: awake stretches: {o['count']} ({o['cells']} cells, {o['share_of_run']} of the run);"
          f" watched edges {o['watched_edges']} in {o['cells_with_watched_edge']} cells, rho"
          f" {o['rho_edges_per_cell']} (edge cells {o['rho_edge_cells_per_cell']}); input crossings"
          f" {o['input_crossings']}")
        g = o["gaps_between_watched_edges"]
        if g["count"]:
            p(f"edges:   gaps between watched-edge cells inside them: n {g['count']}, min {g['min']},"
              f" median {g['median']}, p90 {g['p90']}, max {g['max']}; hist "
              + " ".join(f"{h['cells']}:{h['count']}" for h in o["gaps_hist"]))
        s = asleep
        p(f"edges: asleep (back-off) one-cell cells: {s['cells']} ({s['share_of_one_cell_cells']} of the one-cell"
          f" cells, {s['per_wake']} per wake): before the first awake cell {s['before_first_awake_cell']},"
          f" between awake cells {s['between_awake_cells']}, after the last {s['after_last_awake_cell']}")
    if qrec.get("applicable"):
        p(f"edges: Query back-off replay: {qrec['queries_reconstructed']} Queries (bb {qrec['bb_grants_with_a_query']},"
          f" match {qrec['matches_bb']}), {qrec['failed_queries']} failed"
          + (f"; cells after each stretch's last failed Query {qrec['cells_after_last_failed_query']}"
             f" (bound on the back-off tails), up to it {qrec['cells_up_to_last_failed_query']}"
             if "cells_after_last_failed_query" in qrec else "")
          + (f"; failed-Query cells awake {qrec['failed_query_cells_awake']}/{qrec['failed_queries']},"
             f" back-off tails after the last failed Query: {qrec['backoff_tails_after_last_failed_query']}"
             if "failed_query_cells_awake" in qrec else ""))
    else:
        p(f"edges: Query back-off replay: not applicable ({qrec['why']})")
    g = result["watched_edge_gaps_whole_run"]["cells"]
    if g["count"]:
        p(f"edges: gaps between watched-edge cells, whole run: n {g['count']}, min {g['min']},"
          f" median {g['median']}, p90 {g['p90']}, max {g['max']}")
    for r in s_rows:
        tag = (f"{r['scope']} hold" if r.get("variant") else
               f"{r['scope']}{' +inputs' if r.get('end_at_input_crossings') else ''}")
        p(f"edges: S W={r['W']:<5} {tag:<20} windows {r['windows']:>7}, rollbacks {r['rollbacks']:>6},"
          f" + kept {r['other_grants_kept']:>6} = grants-equivalent {r['grants_equivalent']:>7}"
          f" (attempts {r['attempts']:>7}) vs defaults {r['defaults_grants']}")
    for w in warnings:
        p(f"edges: WARNING: {w}")

    if a.json:
        with open(a.json, "w") as f:
            json.dump(result, f, indent=1)
            f.write("\n")


if __name__ == "__main__":
    main()
